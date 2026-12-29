//! The player: the video over the whole screen with its controls and gestures, or a
//! bar at the bottom of the library once minimized.

mod controls;
mod level;
mod options;
mod queue;
mod tracks;

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::choices::{AudioChoice, Chosen, SubtitleChoice, TrackFile};
use common::history::{History, Progress};
use common::settings::{Repeat, Settings};
use common::state::State as AppState;
use common::track_choice::{self, DefaultSubtitles};
use engine::subtitles::TrackId;
use engine::{AudioTrackId, HwMode, Location, Look, Options, Player, State, VideoFrame};
use gpui::{
    App, AppContext as _, AppLifecyclePhase, Bounds, ContentMask, Context, Corners, Entity,
    EventEmitter, HardwareBufferFrame, ImageFrame, IntoElement, Pixels, Point, Render, RenderImage,
    ScrollAnchor, ScrollHandle, SharedString, Size, Subscription, Task, TouchDragEvent, TouchPhase,
    Window, canvas, div, prelude::*, px, rgb, size,
};
use log::{error, info, warn};

use crate::framing::{self, Framing, Placed};
use crate::library::{Address, RemotePath};
use crate::media_session::{Command, Session};
use crate::mobile::gesture::{self, DragKind, Gesture, Hold, Recognizer, Side};
use crate::mobile::java;
use crate::mobile::touch::{in_system_band, touch_area};
use crate::motion::Presence;
use crate::sharing::Sharing;
use crate::store::{self, Store};
use crate::subtitles::Subtitles;
use crate::track_sources::{self, Input, Media as MediaFile, SourcesEvent, TrackSources};
use crate::tracks::Selection;

use self::level::{Level, LevelKind};
pub use self::options::Page as OptionsPage;
pub use self::tracks::Tab;

/// How far playback goes before the position is saved again, in seconds. Android may
/// end the process at any time once the app is in the background.
const SAVE_EVERY: f64 = 5.0;
/// How long the controls stay after the last touch, while playing.
const CONTROLS_FOR: Duration = Duration::from_secs(4);
/// How long what a gesture changed stays, once the finger left: long enough to touch
/// the gauge.
const LEVEL_FOR: Duration = Duration::from_millis(1500);
/// How far a double tap seeks, in seconds.
const TAP_SEEK: f64 = 10.0;
/// What a drag over the whole height changes of the brightness or of the volume.
const LEVEL_PER_HEIGHT: f32 = 1.2;
/// How far down the video must be dragged to be minimized, in fraction of the height.
const MINIMIZE_AT: f32 = 0.15;
/// How far up the minimized player must be pulled to go over the whole window, in
/// fraction of the way.
const RAISE_AT: f32 = 0.15;
/// How far up the queue must be dragged to open, in fraction of the height.
const QUEUE_AT: f32 = 0.08;
/// The height of the player once minimized, above the bottom inset.
pub const MINI_HEIGHT: Pixels = px(84.0);
/// The picture of the minimized player, and its margin on the left.
const THUMBNAIL: Size<Pixels> = size(px(112.0), px(63.0));
const THUMBNAIL_LEFT: Pixels = px(12.0);
/// How far a finger may move and still tap.
const TAP_SLOP: f64 = 12.0;
/// Below how much of it shown the panel of the tracks closes when a finger lets go.
const PANEL_CLOSE_AT: f32 = 0.7;
/// How far from minimized the bar of the minimized player is gone, from 0 to 1.
const MINI_FADE: f32 = 0.15;
/// The same for the controls of the player, from over the whole window.
const FULL_FADE: f32 = 0.3;
/// What the minimized player has above its row: its border and its progress line.
const MINI_TOP: Pixels = px(3.0);
/// How often playback is looked at while the picture loads, paused.
const LOADING_POLL: Duration = Duration::from_millis(30);
/// Seeks while scrubbing are at least this far apart in time, not to flood the engine.
const SCRUB_SEEKS: Duration = Duration::from_millis(120);

/// Plays one media at a time.
pub struct PlayerView {
    state: Entity<Store<AppState>>,
    settings: Entity<Store<Settings>>,
    /// Keeps how far a media of another device was played, and what was chosen for it.
    sharing: Entity<Sharing>,
    /// What plays. `None` once closed.
    media: Option<Media>,
    opening: Option<Task<()>>,
    /// Why the last media could not be opened.
    message: Option<SharedString>,
    placement: Placement,
    /// The picture on screen, once decoded.
    picture: Option<Picture>,
    /// The next call to [`Self::tick`].
    timer: Option<Task<()>>,
    /// Subtitle files being read for the media.
    reading: Option<Task<()>>,
    /// Subtitles read from other files, or found on the internet.
    sources: Entity<TrackSources>,
    /// The list of the panel of the tracks, which scrolls to the search on the internet.
    tracks_scroll: ScrollHandle,
    /// The title of the online tracks, kept in place in that list.
    kept_row: tracks::KeptRow,
    /// The end of the media was told, not to tell it twice.
    ended: bool,
    /// What a video does the next time the app leaves the screen.
    away: Away,
    /// The position saved last in the history, in seconds.
    saved: f64,
    controls: Controls,
    /// Every gesture but a tap on the lock is ignored.
    locked: bool,
    /// The panel of the tracks, beside or below the video.
    panel: Option<Tab>,
    /// How much of the panel is shown, and its tab, kept while it slides away.
    panel_shown: Presence,
    /// The controls over the video, which fade in and out.
    controls_presence: Presence,
    /// While a finger slides the panel of the tracks away, how much of it is shown.
    panel_drag: Option<f32>,
    panel_tab: Tab,
    /// How far the player is from minimized to over the whole window.
    full: Presence,
    /// The window is a small one over the other apps, which shows only the video.
    picture_in_picture: bool,
    /// What the system was last told about entering picture in picture: whether it
    /// may, and the shape of the video.
    picture_in_picture_allowed: Option<(bool, Size<u32>)>,
    /// The menu of the options, and its page.
    menu: Option<OptionsPage>,
    queue_shown: bool,
    /// How much of the queue is shown, as it slides.
    queue_presence: Presence,
    /// While a finger pulls the queue, how much of it is shown, from 0 to 1.
    queue_drag: Option<f32>,
    /// The pictures of the media of the queue, for its cards.
    queue_thumbnails: HashMap<PathBuf, Arc<RenderImage>>,
    queue_thumbnailing: Option<Task<()>>,
    queue_scroll: ScrollHandle,
    gestures: Recognizer,
    /// Where the video was when the finger came down: the gesture is measured from
    /// there, though the video moves under it.
    gesture_origin: Point<Pixels>,
    /// Whether the video, the timeline and the handle of the queue follow the finger.
    pub(super) touches: Touches,
    /// The value of what a drag changes, when it started.
    drag_base: Option<f32>,
    /// Whether the controls show the time left rather than the position and the
    /// duration.
    time_left: bool,
    /// Whether the screen stays in its orientation while the player is over it, rather
    /// than turning with the phone.
    rotation_locked: bool,
    /// While the video is dragged down, how far it is from minimized: 1 over the
    /// whole window, 0 minimized.
    minimizing: Option<f32>,
    /// Where the finger on the video came down, and where it is, in the window.
    finger: (Pixels, Pixels),
    /// Whether the touch on the video or the minimized player started where the
    /// system takes swipes for itself.
    system_touch: bool,
    /// While the minimized player is pulled up, how far it is from minimized to over
    /// the whole window, from 0 to 1.
    raising: Option<f32>,
    /// The single tap waiting to know whether it is a double one.
    pending_tap: Option<Task<()>>,
    /// Makes the finger on the video held, if it stays still.
    pending_hold: Option<Task<()>>,
    /// Plays faster while the finger is held.
    faster: Option<Faster>,
    /// The brightness or the volume being changed, or the seeking of a double tap.
    level: Option<Level>,
    hide_level: Option<Task<()>>,
    scrub: Option<Scrub>,
    /// That of the window, chosen during this playback. `None` for that of the system.
    brightness: Option<f32>,
    /// What the media session shows.
    session: Option<Session>,
    /// The screen is kept on.
    awake: bool,
    /// What is over the video in full screen, as the window was last made for it.
    over: Over,
    _subscriptions: Vec<Subscription>,
}

/// What covers the video in full screen, which the window must make room for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    Nothing,
    /// The user types in a popup: the keyboard paints the background of a hidden
    /// status bar, a white band over the video.
    Keyboard,
    /// The page of the settings, an ordinary page of the app.
    Settings,
}

/// What a video does when the app leaves the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Away {
    /// It cannot be watched from there.
    #[default]
    Pause,
    /// The user left with the back button, as one closes a player and keeps the sound.
    KeepPlaying,
}

/// Where the player is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// Over the whole window.
    Full,
    /// A bar at the bottom of the library.
    Mini,
}

/// Sent to the view that shows the player.
pub enum PlayerEvent {
    /// The user is done with the player: nothing plays any more.
    Closed,
    /// The player moved to `Placement`.
    Placed(Placement),
    /// The media played to its end: the next one may follow.
    Ended,
    /// The user picked this media in the queue.
    Play(PathBuf),
    /// The user asked for the next or the previous media.
    Next,
    Previous,
    /// The user asked for the settings.
    OpenSettings,
    /// The user wants to sign in to OpenSubtitles, or out.
    SignIn,
    /// Shows the popup to change the request of these sources.
    EditRequest(Entity<TrackSources>),
    /// The device that shares `media` was told how far it was played.
    Recorded {
        media: Address,
        progress: Option<Progress>,
    },
}

/// The media being played.
/// How the media played before a finger was held on it.
struct Faster {
    speed: f64,
    was_paused: bool,
}

struct Media {
    player: Player,
    /// A file of the phone, or of another device.
    source: MediaFile,
    title: SharedString,
    /// The name of its folder, or of the device that shares it.
    folder: SharedString,
    /// What the user chose for it, remembered for next time.
    chosen: Chosen,
}

/// How to play a media once opened.
struct Wanted {
    source: MediaFile,
    /// Where to start, in seconds. `None` for the start.
    position: Option<f64>,
    chosen: Chosen,
    /// Shown without playing.
    paused: bool,
}

/// A frame ready to be drawn by the GPU.
#[derive(Clone)]
struct Picture {
    source: Source,
    /// In pixels, once square: see [`VideoFrame::pixel_aspect`].
    size: Size<f32>,
}

/// Where the GPU finds a [`Picture`].
#[derive(Clone)]
enum Source {
    /// Copied to the GPU, which keeps it until [`Context::drop_image`].
    Image(Arc<RenderImage>),
    /// Left in GPU memory by the decoder. GPUI drops it once drawn.
    Surface(Arc<HardwareBufferFrame>),
}

/// Whether the controls are shown.
#[derive(Default)]
struct Controls {
    shown: bool,
    /// Hides them, once the time is up.
    hide: Option<Task<()>>,
}

/// Whether each area that takes drags follows a finger: GPUI gives every drag to all.
#[derive(Default, Clone)]
pub(super) struct Touches {
    video: Rc<Cell<bool>>,
    timeline: Rc<Cell<bool>>,
    queue: Rc<Cell<bool>>,
    mini: Rc<Cell<bool>>,
    gauge: Rc<Cell<bool>>,
    pub(super) tabs: Rc<Cell<bool>>,
}

/// The finger on the timeline, which moves the position from where it was.
#[derive(Debug, Clone, Copy)]
struct Scrub {
    /// The position when the finger came down, in seconds.
    from: f64,
    /// Where it came down.
    x: Pixels,
    /// The position it shows now.
    to: f64,
    /// When the engine was last asked to seek.
    sought: Option<Instant>,
}

impl PlayerView {
    pub fn new(
        state: Entity<Store<AppState>>,
        settings: Entity<Store<Settings>>,
        sharing: Entity<Sharing>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let view = cx.weak_entity();
        let lifecycle = cx.on_app_lifecycle(move |phase, cx| {
            if phase == AppLifecyclePhase::Background {
                let _ = view.update(cx, |view, cx| view.went_away(cx));
            }
        });
        let observed = cx.observe(&settings, |view, _, cx| view.apply_settings(cx));
        let tracks_scroll = ScrollHandle::new();
        let anchor = ScrollAnchor::for_handle(tracks_scroll.clone());
        let sources = cx.new(|_| TrackSources::new(settings.clone(), Input::Touch, anchor));
        let sources_events = cx.subscribe_in(&sources, window, Self::sources_event);
        let sources_changed = cx.observe(&sources, |_, _, cx| cx.notify());
        Self {
            state,
            settings,
            sharing,
            media: None,
            opening: None,
            message: None,
            placement: Placement::Full,
            picture: None,
            timer: None,
            reading: None,
            sources,
            tracks_scroll,
            kept_row: tracks::KeptRow::default(),
            ended: false,
            away: Away::default(),
            saved: 0.0,
            controls: Controls::default(),
            locked: false,
            panel: None,
            panel_shown: Presence::wide(false),
            controls_presence: Presence::quick(true),
            panel_drag: None,
            panel_tab: Tab::Subtitles,
            full: Presence::wide(false),
            picture_in_picture: false,
            picture_in_picture_allowed: None,
            menu: None,
            queue_shown: false,
            queue_presence: Presence::wide(false),
            queue_drag: None,
            queue_thumbnails: HashMap::new(),
            queue_thumbnailing: None,
            queue_scroll: ScrollHandle::new(),
            gestures: Recognizer::default(),
            gesture_origin: Point::default(),
            touches: Touches::default(),
            drag_base: None,
            minimizing: None,
            rotation_locked: false,
            time_left: false,
            finger: (px(0.0), px(0.0)),
            system_touch: false,
            raising: None,
            pending_tap: None,
            pending_hold: None,
            faster: None,
            level: None,
            hide_level: None,
            scrub: None,
            brightness: None,
            session: None,
            awake: false,
            over: Over::Nothing,
            _subscriptions: vec![lifecycle, observed, sources_events, sources_changed],
        }
    }

    /// Saves the position and removes the notification: the app quits.
    pub fn quit(&mut self, cx: &mut Context<Self>) {
        self.save_position(cx);
        java::end_session();
    }

    /// Writes where the media is, before the system replaces the app with its update.
    pub fn save_for_update(&mut self, cx: &mut Context<Self>) {
        self.save_position(cx);
    }

    /// The file of the phone that plays. `None` for that of another device.
    pub fn media(&self) -> Option<&Path> {
        match &self.media.as_ref()?.source {
            MediaFile::Local(path) => Some(path),
            MediaFile::Remote { .. } => None,
        }
    }

    /// There is something to show: a media, one being opened, or why it failed.
    pub fn is_active(&self) -> bool {
        self.media.is_some() || self.opening.is_some() || self.message.is_some()
    }

    pub fn placement(&self) -> Placement {
        self.placement
    }

    /// Plays `path`, from where it was left. `paused` opens it without playing, as
    /// when the app comes back.
    pub fn open(
        &mut self,
        path: PathBuf,
        paused: bool,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop(cx);
        self.message = None;
        let position = (self.settings.read(cx).data().history.resume)
            .then(|| self.state.read(cx).data().history.resume_at(&path))
            .flatten();
        let chosen = self.state.read(cx).data().choices.of(&path);
        info!("opening {}", path.display());
        let wanted = Wanted {
            source: MediaFile::Local(path.clone()),
            position,
            chosen,
            paused,
        };
        self.opening = Some(self.open_at(Location::File(path), wanted, window, cx));
        self.place(placement, window, cx);
        cx.notify();
    }

    /// Plays a media of another device, from where it was left there, with what was
    /// chosen for it there. Asks the device for it first.
    pub fn stream(
        &mut self,
        path: RemotePath,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop(cx);
        self.message = None;
        let resume = self.settings.read(cx).data().history.resume;
        let (peer, remembered) = (self.sharing).update(cx, |sharing, cx| {
            (sharing.peer(path.server, cx), sharing.remembered(&path, cx))
        });
        info!("opening {} of another device", path.path);
        self.opening = Some(cx.spawn_in(window, async move |view, cx| {
            let peer = match peer.recv().await {
                Ok(Ok(peer)) => peer,
                Ok(Err(message)) => {
                    let _ = view.update(cx, |view, cx| view.cannot_open(message, cx));
                    return;
                }
                Err(_) => return,
            };
            let remembered = remembered.await;
            let file = peer.open(path.root.id, path.path.clone()).await;
            let _ = view.update_in(cx, |view, window, cx| {
                let file = match file {
                    Ok(file) => file,
                    Err(e) => {
                        error!("cannot open {}: {e}", path.path);
                        let message = format!("cannot open this file: {e}");
                        view.cannot_open(message.into(), cx);
                        return;
                    }
                };
                let wanted = Wanted {
                    position: remembered
                        .progress
                        .filter(|_| resume)
                        .and_then(|progress| progress.resume_at()),
                    source: MediaFile::Remote { peer, path },
                    chosen: remembered.chosen,
                    paused: false,
                };
                // Replaces this task, which ends here.
                view.opening = Some(view.open_at(Location::Remote(file), wanted, window, cx));
            });
        }));
        self.place(placement, window, cx);
        cx.notify();
    }

    /// Opens `location` in the background, then plays it as `wanted`.
    fn open_at(
        &mut self,
        location: Location,
        wanted: Wanted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let hw = match self.settings.read(cx).data().video.hardware {
            true => HwMode::Auto,
            false => HwMode::Disabled,
        };
        // Pictures decoded by MediaCodec stay in GPU memory: see `surface.rs`.
        let options = Options {
            hw,
            gpu_pictures: true,
            ..Options::default()
        };
        let opening = cx.background_spawn(async move { Player::open_with(location, options) });
        cx.spawn_in(window, async move |view, cx| {
            let result = opening.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.opening = None;
                match result {
                    Ok(player) => view.start(player, wanted, window, cx),
                    Err(e) => {
                        let named = wanted.source.named();
                        error!("cannot open {}: {e}", named.display());
                        view.message = Some(format!("cannot open this file: {e}").into());
                    }
                }
                cx.notify();
            });
        })
    }

    /// Says why the media could not be opened, in place of the player.
    fn cannot_open(&mut self, message: SharedString, cx: &mut Context<Self>) {
        self.opening = None;
        self.message = Some(message);
        cx.notify();
    }

    /// Stops playback and forgets the media: nothing is shown any more.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop(cx);
        self.opening = None;
        self.message = None;
        self.show_picture(None, window, cx);
        self.queue_thumbnailing = None;
        for (_, image) in self.queue_thumbnails.drain() {
            cx.drop_image(image, Some(window));
        }
        self.leave_screen();
        cx.emit(PlayerEvent::Closed);
        cx.notify();
    }

    /// Goes to `placement`, and makes the window fit for it.
    pub fn place(&mut self, placement: Placement, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.placement != placement;
        self.placement = placement;
        match placement {
            Placement::Full => {
                java::set_immersive(true);
                self.over = Over::Nothing;
                if let Some(brightness) = self.brightness {
                    java::set_brightness(Some(brightness));
                }
                self.show_controls(window, cx);
            }
            Placement::Mini => {
                self.menu = None;
                self.panel = None;
                self.queue_shown = false;
                self.minimizing = None;
                self.leave_screen();
            }
        }
        self.allow_picture_in_picture();
        java::set_rotation(self.rotation());
        if changed {
            cx.emit(PlayerEvent::Placed(placement));
        }
        cx.notify();
    }

    /// Answers the back button. `false` if there was nothing to close, and the
    /// player is to be minimized.
    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = if self.menu.is_some() {
            self.menu = None;
            true
        } else if self.panel.is_some() {
            self.panel = None;
            true
        } else if self.queue_shown {
            self.queue_shown = false;
            true
        } else {
            false
        };
        cx.notify();
        closed
    }

    /// Answers a button of the notification or of the lock screen.
    pub fn command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Play => self.set_playing(true, window, cx),
            Command::Pause => self.set_playing(false, window, cx),
            Command::Toggle => self.toggle_play(window, cx),
            Command::Seek(position) => self.seek_to(position, window, cx),
            Command::SeekBy(delta) => self.seek_by(delta, window, cx),
            Command::Stop => self.close(window, cx),
            Command::Next => cx.emit(PlayerEvent::Next),
            Command::Previous => cx.emit(PlayerEvent::Previous),
            Command::Show => {
                if self.is_active() {
                    self.place(Placement::Full, window, cx);
                }
            }
        }
    }

    /// Keeps a video playing when the app leaves the screen next, as the back button does.
    pub fn keep_playing_away(&mut self) {
        self.away = Away::KeepPlaying;
    }

    /// The window became a small one over the other apps, or came back.
    pub fn set_picture_in_picture(
        &mut self,
        picture_in_picture: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.picture_in_picture = picture_in_picture;
        if picture_in_picture {
            self.controls.shown = false;
            self.menu = None;
            self.queue_shown = false;
            self.level = None;
        } else if self.placement == Placement::Full {
            self.show_controls(window, cx);
        }
        cx.notify();
    }

    pub fn toggle_play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let playing = self.is_playing();
        self.set_playing(!playing, window, cx);
    }

    /// Starts the media again, from the start.
    pub fn replay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.seek_to(0.0, window, cx);
        self.set_playing(true, window, cx);
    }

    fn set_playing(&mut self, playing: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(media) = &mut self.media else {
            return;
        };
        if playing {
            media.player.play(); // from the start after the end
            self.ended = false;
        } else {
            media.player.pause();
            self.save_position(cx);
        }
        self.session = None; // shown again at once
        self.show_controls(window, cx);
        self.tick(window, cx);
    }

    fn seek_to(&mut self, position: f64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(media) = &mut self.media else {
            return;
        };
        let duration = media.player.info().duration.unwrap_or(f64::MAX);
        media.player.seek(position.clamp(0.0, duration));
        self.ended = false;
        self.session = None;
        self.tick(window, cx);
    }

    fn seek_by(&mut self, delta: f64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(position) = self.position() else {
            return;
        };
        self.seek_to(position + delta, window, cx);
    }

    fn is_playing(&self) -> bool {
        self.media.as_ref().is_some_and(|media| {
            !media.player.is_paused()
                && !matches!(media.player.state(), State::Ended | State::Failed)
        })
    }

    /// Where playback is, in seconds.
    fn position(&self) -> Option<f64> {
        let media = self.media.as_ref()?;
        Some(media.player.position(Instant::now()))
    }

    fn duration(&self) -> Option<f64> {
        self.media.as_ref()?.player.info().duration
    }

    fn start(
        &mut self,
        mut player: Player,
        wanted: Wanted,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Wanted {
            source,
            position,
            chosen,
            paused,
        } = wanted;
        if let Some(position) = position {
            player.seek(position);
        }
        if paused {
            player.pause();
        }
        let settings = self.settings.read(cx).data().clone();
        if let Some(track) = track_choice::audio(settings.audio.language, &player) {
            player.select_audio(Some(track));
        }
        if let Some(audio) = chosen.audio {
            audio.apply(&mut player);
        }
        player.set_audio_delay(chosen.audio_delay);
        player.set_subtitle_timing(chosen.subtitle_timing);
        player.set_speed(settings.playback.speed);
        player.set_stereo_mode(settings.audio.stereo.mode());
        player.set_night_mode(settings.audio.night_mode);
        player.set_equalizer(settings.audio.equalizer.applied());
        let look = Look {
            orientation: chosen.framing.orientation,
            colors: settings.picture.change(),
        };
        if look != Look::default() {
            player.set_look(look);
            player.refresh();
        }
        self.saved = position.unwrap_or(0.0);
        self.ended = false;
        let (title, folder) = match &source {
            MediaFile::Local(path) => (
                crate::library::name(path),
                (path.parent())
                    .map(crate::library::name)
                    .unwrap_or_default(),
            ),
            MediaFile::Remote { peer, path } => (path.name().into(), peer.name().to_owned().into()),
        };
        self.media = Some(Media {
            player,
            source: source.clone(),
            title,
            folder,
            chosen,
        });
        (self.sources).update(cx, |sources, cx| {
            sources.media_changed(Some(source.clone()), cx)
        });
        self.choose_subtitles(source, &settings, window, cx);
        self.show_picture(None, window, cx);
        self.show_controls(window, cx);
        self.tick(window, cx);
    }

    /// Shows the subtitles chosen for `media`, or those in the language the user
    /// wants, and adds the files found with it.
    fn choose_subtitles(
        &mut self,
        media: MediaFile,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Media { player, chosen, .. }) = &mut self.media else {
            return;
        };
        let subtitles = &settings.subtitles;
        // The languages in which only a file may have subtitles, the preferred first.
        let mut wanted = Vec::new();
        if subtitles.enabled {
            let plan = track_choice::subtitles(subtitles.language, player);
            match plan.embedded {
                DefaultSubtitles::Show(track) => player.select_subtitles(Some(track)),
                DefaultSubtitles::Hide => player.select_subtitles(None),
                DefaultSubtitles::Unknown => {}
            }
            wanted = plan.files;
        } else {
            player.select_subtitles(None);
        }
        let mut wanted_file = None;
        match &chosen.subtitles {
            Some(SubtitleChoice::Off) => {
                player.select_subtitles(None);
                wanted.clear();
            }
            Some(SubtitleChoice::Embedded(index)) => {
                let track = (player.subtitle_tracks())
                    .find(|track| track.id.index() == *index && track.supported)
                    .map(|track| track.id);
                if track.is_some() {
                    player.select_subtitles(track);
                    wanted.clear();
                }
            }
            Some(choice @ (SubtitleChoice::File(_) | SubtitleChoice::Given(_))) => {
                wanted_file = choice.file();
            }
            None => {}
        }
        let load_files = subtitles.load_files;
        if !load_files && wanted_file.is_none() {
            return;
        }
        let before = player.subtitle_track();
        let named = media.named();
        let files = cx.background_spawn(media.files(load_files, wanted_file.clone()));
        self.reading = Some(cx.spawn_in(window, async move |view, cx| {
            let files = files.await;
            let _ = view.update(cx, |view, cx| {
                let Some(media) = &mut view.media else {
                    return;
                };
                let player = &mut media.player;
                let (mut chosen, mut in_language) = (None, Vec::new());
                for file in files {
                    let read = TrackFile::of(file.origin());
                    let is_chosen = read.is_some() && wanted_file == read;
                    let rank = (read.as_ref())
                        .and_then(|read| track_choice::file_rank(read.as_path(), &named, &wanted));
                    let track = player.add_subtitles(file);
                    if is_chosen {
                        chosen = Some(track);
                    }
                    in_language.extend(rank.map(|rank| (rank, track)));
                }
                let best = in_language.into_iter().min_by_key(|(rank, _)| *rank);
                let track = chosen.or(best.map(|(_, track)| track));
                // Unless the user chose something in the meantime.
                if track.is_some() && player.subtitle_track() == before {
                    player.select_subtitles(track);
                }
                cx.notify();
            });
        }));
    }

    /// Plays this audio track, and remembers it for the media.
    fn select_audio(
        &mut self,
        track: Option<AudioTrackId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(media) = &mut self.media else {
            return;
        };
        media.player.select_audio(track);
        // It may not be possible.
        if media.player.audio_track() == track {
            self.choose(cx, |chosen| chosen.audio = Some(AudioChoice::of(track)));
        }
        self.tick(window, cx);
    }

    /// Does what the entity that finds subtitles tells.
    fn sources_event(
        &mut self,
        _: &Entity<TrackSources>,
        event: &SourcesEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What went wrong with a file no longer holds once another one is shown.
        if self.media.is_some() && matches!(event, SourcesEvent::Read | SourcesEvent::Select(_)) {
            self.message = None;
        }
        match event {
            SourcesEvent::Read => {
                let read = (self.sources).update(cx, |sources, _| sources.take_read());
                let Some(media) = &mut self.media else {
                    return;
                };
                let mut shown = None;
                for read in read {
                    shown = track_sources::add_files(&mut media.player, read).or(shown);
                }
                if shown.is_some() {
                    self.select_subtitles(shown, window, cx);
                }
                cx.notify();
            }
            SourcesEvent::Select(Selection::Audio(track)) => self.select_audio(*track, window, cx),
            SourcesEvent::Select(Selection::Subtitles(track)) => {
                self.select_subtitles(*track, window, cx);
            }
            SourcesEvent::Downloaded { file, at } => {
                self.choose(cx, |chosen| chosen.remember_download(*file, at.clone()));
            }
            SourcesEvent::Failed(message) => {
                error!("{message}");
                self.message = Some(message.clone());
                cx.notify();
            }
            SourcesEvent::SignIn => cx.emit(PlayerEvent::SignIn),
            SourcesEvent::EditRequest => cx.emit(PlayerEvent::EditRequest(self.sources.clone())),
            SourcesEvent::TrackMenu { .. } => {}
        }
    }

    /// Makes the window fit for what is over the video, in full screen only: the
    /// system bars come back over anything, and the brightness of the system over
    /// the settings.
    pub fn set_over(&mut self, over: Over) {
        let over = match self.placement {
            Placement::Full => over,
            Placement::Mini => Over::Nothing,
        };
        if self.over == over {
            return;
        }
        java::set_immersive(over == Over::Nothing);
        let settings_changed = (self.over == Over::Settings) != (over == Over::Settings);
        // Out of full screen, the brightness is already that of the system.
        if settings_changed && self.placement == Placement::Full {
            java::set_brightness(match over {
                Over::Settings => None,
                Over::Nothing | Over::Keyboard => self.brightness,
            });
        }
        self.over = over;
    }

    /// Shows these subtitles, and remembers them for the media.
    fn select_subtitles(
        &mut self,
        track: Option<TrackId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(media) = &mut self.media else {
            return;
        };
        media.player.select_subtitles(track);
        if media.player.subtitle_track() == track {
            let choice = SubtitleChoice::of(track, &media.player);
            self.choose(cx, |chosen| chosen.subtitles = choice);
        }
        self.tick(window, cx);
    }

    /// Changes what is chosen for the media, and remembers it.
    fn choose(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Chosen)) {
        let Some(media) = &mut self.media else {
            return;
        };
        let before = media.chosen.clone();
        change(&mut media.chosen);
        if media.chosen == before {
            return;
        }
        match &media.source {
            MediaFile::Local(path) => {
                let (path, chosen) = (path.clone(), media.chosen.clone());
                store::update(&self.state, cx, |state| state.choices.set(&path, chosen));
            }
            MediaFile::Remote { path, .. } if self.settings.read(cx).data().history.remember => {
                let (path, chosen) = (path.clone(), media.chosen.clone());
                (self.sharing).update(cx, |sharing, cx| sharing.choose(&path, &chosen, cx));
            }
            MediaFile::Remote { .. } => {}
        }
    }

    /// Changes how the picture is placed, for this media.
    fn change_framing(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Framing)) {
        self.choose(cx, |chosen| change(&mut chosen.framing));
        cx.notify();
    }

    /// Applies the settings that playback follows at once.
    fn apply_settings(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings.read(cx).data();
        if let Some(media) = &mut self.media {
            media.player.set_stereo_mode(settings.audio.stereo.mode());
            media.player.set_night_mode(settings.audio.night_mode);
            media
                .player
                .set_equalizer(settings.audio.equalizer.applied());
        }
        self.keep_awake(cx);
        cx.notify();
    }

    /// The app went to the background: Android may end it at any time.
    fn went_away(&mut self, cx: &mut Context<Self>) {
        self.save_position(cx);
        // A drag the system took without saying so goes back to where it started.
        self.gestures = Recognizer::default();
        self.drag_base = None;
        if let Some(full) = self.raising.take() {
            self.full.release(false, full);
        }
        if let Some(full) = self.minimizing.take() {
            self.full.release(true, full);
        }
        if let Some(shown) = self.queue_drag.take() {
            self.queue_presence.release(self.queue_shown, shown);
        }
        if let Some(shown) = self.panel_drag.take() {
            self.panel_shown.release(self.panel.is_some(), shown);
        }
        cx.notify();
        // A video cannot be watched from there, unless the user wants to hear it; music can
        // still be heard.
        let away = std::mem::take(&mut self.away);
        if let Some(media) = &mut self.media
            && media.player.has_motion()
            && away == Away::Pause
        {
            media.player.pause();
            self.session = None;
            cx.notify();
        }
    }

    /// Writes the position of the media in the history, or tells it to the device that
    /// shares it.
    fn save_position(&mut self, cx: &mut Context<Self>) {
        let Some(media) = &self.media else {
            return;
        };
        let position = media.player.position(Instant::now());
        self.saved = position;
        let (Some(duration), true) = (
            media.player.info().duration,
            self.settings.read(cx).data().history.remember,
        ) else {
            return;
        };
        match &media.source {
            MediaFile::Local(path) if History::accepts(path) => {
                let path = path.clone();
                store::update(&self.state, cx, |state| {
                    state.history.record(&path, position, duration)
                });
            }
            MediaFile::Local(_) => {}
            MediaFile::Remote { path, .. } => {
                let path = path.clone();
                (self.sharing).update(cx, |sharing, cx| {
                    sharing.record(&path, position, duration, cx)
                });
                cx.emit(PlayerEvent::Recorded {
                    media: Address::Remote(path),
                    progress: Progress::played(position, duration),
                });
            }
        }
    }

    /// Saves the position, and drops the media.
    fn stop(&mut self, cx: &mut Context<Self>) {
        self.save_position(cx);
        self.media = None;
        self.timer = None;
        self.reading = None;
        (self.sources).update(cx, |sources, cx| sources.media_changed(None, cx));
        self.scrub = None;
        self.panel = None;
        self.menu = None;
        self.queue_shown = false;
        self.locked = false;
        self.brightness = None;
        if self.session.take().is_some() {
            java::end_session();
        }
        if self.awake {
            self.awake = false;
            java::set_keep_screen_on(false);
        }
    }

    /// Gives the system bars and the brightness back to the system.
    fn leave_screen(&self) {
        java::set_immersive(false);
        java::set_brightness(None);
    }

    /// Advances playback, and plans the next call. To be called after every command
    /// given to the player, which is how they take effect.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let Some(media) = &mut self.media else {
            self.timer = None;
            return;
        };
        let poll = media.player.poll(now);
        let (changed, deadline, ended, position, subtitles_changed) = (
            poll.changed,
            poll.next_deadline,
            poll.ended,
            poll.position,
            poll.subtitles_changed,
        );
        if ended && let Some(e) = media.player.error() {
            error!("playback stopped: {e}");
        }
        if changed && let Some(frame) = media.player.take_frame() {
            let picture = self.picture(frame, window);
            let presented = self.present_alone(picture.as_ref(), window, cx);
            self.show_picture(picture, window, cx);
            if !presented {
                cx.notify();
            }
        }
        if subtitles_changed {
            cx.notify();
        }
        if (position - self.saved).abs() >= SAVE_EVERY
            && self
                .media
                .as_ref()
                .is_some_and(|media| media.player.state() != State::Loading)
        {
            self.save_position(cx);
            cx.notify(); // the time shown
        }
        self.update_session(position);
        self.keep_awake(cx);
        self.allow_picture_in_picture();
        if ended && !self.ended {
            self.ended = true;
            self.save_position(cx);
            self.show_controls(window, cx);
            if self.settings.read(cx).data().repeat == Repeat::One {
                self.replay(window, cx);
                return;
            }
            cx.emit(PlayerEvent::Ended);
        }
        // Paused, the engine asks for no other poll, even before the first picture.
        let loading = self
            .media
            .as_ref()
            .is_some_and(|media| media.player.state() == State::Loading);
        let deadline = deadline.or_else(|| loading.then(|| now + LOADING_POLL));
        self.timer = deadline.map(|deadline| {
            let wait = deadline.saturating_duration_since(now);
            cx.spawn_in(window, async move |view, cx| {
                cx.background_executor().timer(wait).await;
                let _ = view.update_in(cx, |view, window, cx| view.tick(window, cx));
            })
        });
    }

    /// Tells the system what plays, when that changed.
    fn update_session(&mut self, position: f64) {
        let Some(media) = &self.media else {
            return;
        };
        let session = Session {
            title: media.title.to_string(),
            subtitle: media.folder.to_string(),
            duration: media.player.info().duration.unwrap_or(0.0),
            position,
            playing: self.is_playing(),
            speed: media.player.speed(),
        };
        // The system moves the position on by itself while playing.
        let same = self.session.as_ref().is_some_and(|shown| {
            shown.title == session.title
                && shown.playing == session.playing
                && shown.speed == session.speed
                && shown.duration == session.duration
        });
        if !same {
            java::update_session(&session);
            self.session = Some(session);
        }
    }

    /// Lets the system shrink the window over the other apps when the user leaves it,
    /// while a video plays over the whole window.
    fn allow_picture_in_picture(&mut self) {
        let allowed = self.placement == Placement::Full && self.is_playing() && !self.locked;
        let shape = match &self.picture {
            Some(picture) => size(
                picture.size.width.round() as u32,
                picture.size.height.round() as u32,
            ),
            None => size(16, 9),
        };
        let wanted = (allowed && self.picture.is_some(), shape);
        if self.picture_in_picture_allowed != Some(wanted) {
            self.picture_in_picture_allowed = Some(wanted);
            java::allow_picture_in_picture(wanted.0, wanted.1);
        }
    }

    /// Keeps the screen on while a video plays, if the user wants it.
    fn keep_awake(&mut self, cx: &mut Context<Self>) {
        let wanted = self.settings.read(cx).data().video.keep_screen_on
            && self.is_playing()
            && self
                .media
                .as_ref()
                .is_some_and(|media| media.player.has_motion());
        if wanted != self.awake {
            self.awake = wanted;
            java::set_keep_screen_on(wanted);
        }
    }

    /// Shows `picture` without drawing the window again, when the compositor shows the
    /// video itself and nothing else on screen follows the picture or the position:
    /// most of the time while watching. Returns whether it did.
    fn present_alone(&self, picture: Option<&Picture>, window: &Window, cx: &App) -> bool {
        let Some(Picture {
            source: Source::Surface(frame),
            size,
        }) = picture
        else {
            return false;
        };
        // Of another size, the picture takes another place.
        let same_size = matches!(
            &self.picture,
            Some(Picture { source: Source::Surface(_), size: shown }) if shown == size
        );
        let shows_progress = self.placement == Placement::Mini
            || self.controls.shown
            || self.settings.read(cx).data().playback.statistics;
        same_size && !shows_progress && window.present_surface_frame(frame)
    }

    /// Replaces the picture on screen, and frees the memory of the old one.
    fn show_picture(
        &mut self,
        picture: Option<Picture>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Picture {
            source: Source::Image(image),
            size: _,
        }) = std::mem::replace(&mut self.picture, picture)
        {
            cx.drop_image(image, Some(window));
        }
    }

    /// Makes `frame` ready to be drawn. `None` if that is not possible.
    fn picture(&mut self, frame: VideoFrame, window: &Window) -> Option<Picture> {
        let VideoFrame {
            width,
            height,
            pixel_aspect,
            picture,
            pts: _,
            hardware: _,
        } = frame;
        let size = size(width as f32 * pixel_aspect as f32, height as f32);
        let pixels = match picture {
            engine::Picture::Pixels(pixels) => pixels,
            engine::Picture::Surface(surface) => {
                match crate::surface::share(&surface) {
                    Ok(shared) if window.prepare_surface(&shared) => {
                        return Some(Picture {
                            source: Source::Surface(shared),
                            size,
                        });
                    }
                    Ok(_) => info!("the GPU cannot draw the decoder's pictures, copying them"),
                    Err(e) => warn!("cannot share a picture with the GPU, copying them: {e}"),
                }
                // From the current position, with a decoder that copies them.
                if let Some(media) = &mut self.media {
                    media.player.stop_gpu_pictures();
                }
                return None;
            }
        };
        match ImageFrame::from_bgra(width, height, pixels, Duration::ZERO) {
            Ok(image) => Some(Picture {
                source: Source::Image(Arc::new(RenderImage::from_frames([image]))),
                size,
            }),
            Err(e) => {
                info!("cannot show a picture: {e:#}");
                None
            }
        }
    }

    /// Shows the controls, and plans to hide them while playing.
    fn show_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.controls.shown = true;
        self.plan_hiding(window, cx);
        cx.notify();
    }

    fn plan_hiding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.controls.hide = Some(cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(CONTROLS_FOR).await;
            let _ = view.update(cx, |view, cx| {
                let busy = view.menu.is_some() || view.scrub.is_some();
                if view.is_playing() && !busy {
                    view.controls.shown = false;
                    cx.notify();
                }
            });
        }));
    }

    fn toggle_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.controls.shown {
            self.controls.shown = false;
            self.controls.hide = None;
            self.menu = None;
            cx.notify();
        } else {
            self.show_controls(window, cx);
        }
    }

    fn toggle_lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.locked = !self.locked;
        if self.locked {
            self.menu = None;
            self.panel = None;
            self.queue_shown = false;
        }
        self.show_controls(window, cx);
    }

    /// How the screen turns while the player is over it: with the phone, or not at
    /// all. Minimized, the system decides.
    fn rotation(&self) -> java::Rotation {
        match (self.placement, self.rotation_locked) {
            (Placement::Mini, _) => java::Rotation::System,
            (Placement::Full, false) => java::Rotation::Free,
            (Placement::Full, true) => java::Rotation::Locked,
        }
    }

    pub(super) fn toggle_rotation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rotation_locked = !self.rotation_locked;
        java::set_rotation(self.rotation());
        self.show_controls(window, cx);
    }

    fn toggle_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = match self.panel {
            Some(_) => None,
            None => Some(Tab::Subtitles),
        };
        self.menu = None;
        self.show_controls(window, cx);
    }

    fn toggle_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = match self.menu {
            Some(_) => None,
            None => Some(OptionsPage::Main),
        };
        self.show_controls(window, cx);
    }

    /// A drag of the video, from GPUI. `bounds` are those of the video.
    fn touched(
        &mut self,
        event: &TouchDragEvent,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.system_touch(event, window) {
            return;
        }
        if event.phase == TouchPhase::Started {
            self.gesture_origin = bounds.origin;
        }
        self.finger = (event.start_position.y, event.position.y);
        let at = event.position - self.gesture_origin;
        let gesture = match event.phase {
            TouchPhase::Started => {
                self.gestures
                    .start(event.start_position - self.gesture_origin);
                self.pending_hold = Some(cx.spawn_in(window, async move |view, cx| {
                    cx.background_executor().timer(gesture::HOLD_AFTER).await;
                    let _ = view.update_in(cx, |view, window, cx| {
                        view.pending_hold = None;
                        if let Some(gesture) = view.gestures.hold() {
                            view.gesture(gesture, window, cx);
                        }
                    });
                }));
                None
            }
            TouchPhase::Moved => self.gestures.moved(at, bounds.size),
            TouchPhase::Ended => {
                self.pending_hold = None;
                self.gestures.ended(at, bounds.size, Instant::now())
            }
            TouchPhase::Cancelled => {
                self.pending_hold = None;
                self.gestures.cancelled(at, bounds.size)
            }
        };
        if let Some(gesture) = gesture {
            self.gesture(gesture, window, cx);
        }
    }

    fn gesture(&mut self, gesture: Gesture, window: &mut Window, cx: &mut Context<Self>) {
        match gesture {
            Gesture::Hold(Hold::Started)
                if self.locked || self.menu.is_some() || self.queue_shown => {}
            Gesture::Hold(Hold::Started) => self.play_faster(window, cx),
            Gesture::Hold(Hold::Ended) => self.stop_faster(window, cx),
            Gesture::Tap { .. } if self.locked => self.toggle_controls(window, cx),
            // A tap beside the menu or the queue closes it. The panel of the tracks
            // stays: the video beside it is still to be watched and touched.
            Gesture::Tap { .. } if self.menu.is_some() || self.queue_shown => {
                self.menu = None;
                self.hide_queue(cx);
            }
            Gesture::Tap { count: 1, .. } => {
                // Unless a second tap makes it a double one.
                self.pending_tap = Some(cx.spawn_in(window, async move |view, cx| {
                    cx.background_executor().timer(gesture::MULTI_TAP).await;
                    let _ = view.update_in(cx, |view, window, cx| {
                        view.pending_tap = None;
                        view.toggle_controls(window, cx);
                    });
                }));
            }
            Gesture::Tap { side, count } => {
                self.pending_tap = None;
                let sign = if side == Side::Left { -1.0 } else { 1.0 };
                self.seek_by(sign * TAP_SEEK, window, cx);
                let seconds = (count - 1) as f64 * TAP_SEEK;
                self.show_level(Level::seek(side, seconds), window, cx);
            }
            // The queue takes the touches while it is open.
            Gesture::Drag { .. } if self.locked || self.queue_shown => {}
            Gesture::Drag {
                kind,
                travel,
                phase,
            } => self.dragged(kind, travel, phase, window, cx),
        }
    }

    /// Plays at the speed of a hold, also if the media was paused.
    fn play_faster(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let controls = self.settings.read(cx).data().controls;
        let was_paused = !self.is_playing();
        let Some(media) = &mut self.media else {
            return;
        };
        if !controls.hold_faster {
            return;
        }
        self.faster = Some(Faster {
            speed: media.player.speed(),
            was_paused,
        });
        media.player.set_speed(controls.hold_speed);
        if was_paused {
            self.set_playing(true, window, cx);
        }
        cx.notify();
    }

    /// Plays as before the hold.
    fn stop_faster(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Faster { speed, was_paused }) = self.faster.take() else {
            return;
        };
        if let Some(media) = &mut self.media {
            media.player.set_speed(speed);
        }
        if was_paused && self.is_playing() {
            self.set_playing(false, window, cx);
        }
        cx.notify();
    }

    fn dragged(
        &mut self,
        kind: DragKind,
        travel: f32,
        phase: gesture::Phase,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let done = phase != gesture::Phase::Moved;
        match kind {
            DragKind::Brightness | DragKind::Volume => {
                let base = *self.drag_base.get_or_insert_with(|| match kind {
                    DragKind::Brightness => {
                        self.brightness.or_else(java::brightness).unwrap_or(0.5)
                    }
                    _ => java::volume().unwrap_or(0.5),
                });
                let value = (base + travel * LEVEL_PER_HEIGHT).clamp(0.0, 1.0);
                let level = match kind {
                    DragKind::Brightness => LevelKind::Brightness,
                    _ => LevelKind::Volume,
                };
                self.set_level(level, value, done, window, cx);
            }
            DragKind::Minimize => {
                let down = (-travel).max(0.0);
                let (start, now) = self.finger;
                let full = self.full_under(start, now, window);
                self.minimizing = Some(full);
                if done {
                    self.minimizing = None;
                    // On from where the finger left the video.
                    if phase == gesture::Phase::Ended && down > MINIMIZE_AT {
                        self.full.release(false, full);
                        self.place(Placement::Mini, window, cx);
                    } else {
                        self.full.release(true, full);
                    }
                }
            }
            DragKind::Queue => {
                let viewport = window.viewport_size();
                let height = queue::height(viewport);
                let shown = (travel * f32::from(viewport.height) / f32::from(height).max(1.0))
                    .clamp(0.0, 1.0);
                match phase {
                    gesture::Phase::Moved => {
                        if self.queue_drag.is_none() {
                            self.load_queue_thumbnails(cx);
                        }
                        self.queue_drag = Some(shown);
                    }
                    gesture::Phase::Ended if travel > QUEUE_AT => {
                        self.queue_drag = None;
                        self.queue_presence.release(true, shown);
                        self.show_queue(cx);
                    }
                    gesture::Phase::Ended | gesture::Phase::Cancelled => {
                        self.queue_drag = None;
                        self.queue_presence.release(false, shown);
                    }
                }
            }
        }
        if done {
            self.drag_base = None;
        }
        cx.notify();
    }

    /// Sets the brightness or the volume, from 0 to 1, and shows its gauge, until a
    /// moment after the finger is `done`.
    pub(super) fn set_level(
        &mut self,
        kind: LevelKind,
        value: f32,
        done: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            LevelKind::Brightness => {
                self.brightness = Some(value);
                java::set_brightness(Some(value));
            }
            LevelKind::Volume => java::set_volume(value),
        }
        let level = Level::new(kind, value);
        if done {
            self.show_level(level, window, cx);
        } else {
            // Stays while the finger is on it.
            self.level = Some(level);
            self.hide_level = None;
            cx.notify();
        }
    }

    /// Shows `level` over the video for a moment.
    fn show_level(&mut self, level: Level, window: &mut Window, cx: &mut Context<Self>) {
        self.level = Some(level);
        self.hide_level = Some(cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(LEVEL_FOR).await;
            let _ = view.update(cx, |view, cx| {
                view.level = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// A drag of the timeline, which moves the position from where it was.
    fn scrubbed(
        &mut self,
        event: &TouchDragEvent,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(position), Some(duration)) = (self.position(), self.duration()) else {
            return;
        };
        let scrub = self.scrub.get_or_insert(Scrub {
            from: position,
            x: event.start_position.x,
            to: position,
            sought: None,
        });
        let moved = f32::from(event.position.x - scrub.x) / f32::from(bounds.size.width).max(1.0);
        scrub.to = (scrub.from + f64::from(moved) * duration).clamp(0.0, duration);
        let to = scrub.to;
        match event.phase {
            TouchPhase::Started => {}
            TouchPhase::Moved => {
                let now = Instant::now();
                if scrub.sought.is_none_or(|at| now - at >= SCRUB_SEEKS) {
                    scrub.sought = Some(now);
                    self.seek_to(to, window, cx);
                }
            }
            TouchPhase::Ended => {
                self.scrub = None;
                self.seek_to(to, window, cx);
                self.plan_hiding(window, cx);
            }
            TouchPhase::Cancelled => {
                let from = scrub.from;
                self.scrub = None;
                self.seek_to(from, window, cx);
            }
        }
        cx.notify();
    }

    /// A drag of the handle of the queue, which follows the finger: down closes it.
    pub(super) fn queue_dragged(
        &mut self,
        event: &TouchDragEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let viewport = window.viewport_size();
        let height = queue::height(viewport);
        let down = event.position.y - event.start_position.y;
        let shown = (1.0 - down.max(px(0.0)) / height).clamp(0.0, 1.0);
        match event.phase {
            TouchPhase::Started | TouchPhase::Moved => self.queue_drag = Some(shown),
            TouchPhase::Ended => {
                self.queue_drag = None;
                // A tap on the handle closes it too.
                let close = down > px(24.0) || down.abs() < px(12.0);
                self.queue_presence.release(!close, shown);
                if close {
                    self.queue_shown = false;
                }
            }
            TouchPhase::Cancelled => {
                self.queue_drag = None;
                self.queue_presence.release(true, shown);
            }
        }
        cx.notify();
    }

    /// A finger on the minimized player: the video follows it up, and goes over the
    /// whole window if it went far enough. A tap raises it too.
    fn raised(&mut self, event: &TouchDragEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.system_touch(event, window) {
            return;
        }
        let up = event.start_position.y - event.position.y;
        let raised = self.full_raised(event.start_position.y, event.position.y, window);
        match event.phase {
            TouchPhase::Started => {}
            TouchPhase::Moved => {
                if self.raising.is_some() || up.abs() > px(12.0) {
                    self.raising = Some(raised);
                }
            }
            TouchPhase::Ended => {
                let dragged = self.raising.take().is_some();
                if !dragged || raised > RAISE_AT {
                    self.full.release(true, raised);
                    self.place(Placement::Full, window, cx);
                } else {
                    self.full.release(false, raised);
                }
            }
            TouchPhase::Cancelled => {
                self.raising = None;
                self.full.release(false, raised);
            }
        }
        cx.notify();
    }

    /// Whether `event` belongs to a touch that started where the system takes swipes,
    /// which the player leaves alone.
    fn system_touch(&mut self, event: &TouchDragEvent, window: &Window) -> bool {
        if event.phase == TouchPhase::Started {
            self.system_touch = in_system_band(event.start_position, window);
        }
        let system = self.system_touch;
        if matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.system_touch = false;
        }
        system
    }

    /// A finger on the tabs of the panel of the tracks, whose `bounds` they are: a tap
    /// opens a tab, a slide toward the right in landscape or down in portrait takes the
    /// panel away under the finger.
    pub(super) fn tabs_touched(
        &mut self,
        event: &TouchDragEvent,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewport = window.viewport_size();
        let landscape = viewport.width > viewport.height;
        let moved = event.position - event.start_position;
        let along = match landscape {
            true => moved.x,
            false => moved.y,
        };
        let shown = (1.0 - along.max(px(0.0)) / tracks::extent(landscape, viewport).max(px(1.0)))
            .clamp(0.0, 1.0);
        match event.phase {
            TouchPhase::Started => {}
            TouchPhase::Moved => {
                if self.panel_drag.is_some() || moved.magnitude() >= TAP_SLOP {
                    self.panel_drag = Some(shown);
                }
            }
            TouchPhase::Ended => match self.panel_drag.take() {
                Some(_) => {
                    let close = shown < PANEL_CLOSE_AT;
                    if close {
                        self.panel = None;
                    }
                    self.panel_shown.release(!close, shown);
                }
                None => {
                    let across =
                        (event.position.x - bounds.origin.x) / bounds.size.width.max(px(1.0));
                    self.panel = Some(match across < 0.5 {
                        true => Tab::Audio,
                        false => Tab::Subtitles,
                    });
                }
            },
            TouchPhase::Cancelled => {
                if let Some(shown) = self.panel_drag.take() {
                    self.panel_shown.release(true, shown);
                }
            }
        }
        cx.notify();
    }

    /// Opens the queue, on the media that plays.
    fn show_queue(&mut self, cx: &mut Context<Self>) {
        self.queue_shown = true;
        self.menu = None;
        self.load_queue_thumbnails(cx);
        if let Some(current) = self.state.read(cx).data().queue.current_index() {
            self.queue_scroll.scroll_to_item(current);
        }
        cx.notify();
    }

    /// Closes the queue, which slides down.
    pub(super) fn hide_queue(&mut self, cx: &mut Context<Self>) {
        self.queue_shown = false;
        self.queue_drag = None;
        cx.notify();
    }

    /// Makes the pictures of the media of the queue that have none yet, one at a time.
    fn load_queue_thumbnails(&mut self, cx: &mut Context<Self>) {
        let missing: Vec<PathBuf> = (self.state.read(cx).data().queue.entries().iter())
            .map(|entry| entry.path.clone())
            .filter(|path| !self.queue_thumbnails.contains_key(path))
            .collect();
        if missing.is_empty() {
            return;
        }
        self.queue_thumbnailing = Some(cx.spawn(async move |view, cx| {
            for path in missing {
                let image = cx
                    .background_spawn({
                        let path = path.clone();
                        async move { crate::library::thumbnail(&path) }
                    })
                    .await;
                let Some(image) = image else {
                    continue;
                };
                let kept = view.update(cx, |view, cx| {
                    view.queue_thumbnails.insert(path, image);
                    cx.notify();
                });
                if kept.is_err() {
                    break;
                }
            }
        }));
    }

    /// Where the picture of the minimized player is, in the window.
    fn thumbnail_bounds(&self, window: &Window) -> Bounds<Pixels> {
        let viewport = window.viewport_size();
        let top = viewport.height - self.mini_height(window) + MINI_TOP;
        let row = MINI_HEIGHT - MINI_TOP;
        Bounds::new(
            gpui::point(THUMBNAIL_LEFT, top + (row - THUMBNAIL.height) / 2.0),
            THUMBNAIL,
        )
    }

    /// How far the player is from minimized, 1 over the whole window and 0 minimized,
    /// for the point of the video that was under a finger at `start` to be under it at
    /// `now`, both heights in the window: the video goes as fast as the finger.
    fn full_under(&self, start: Pixels, now: Pixels, window: &Window) -> f32 {
        let height = window.viewport_size().height;
        let small = self.thumbnail_bounds(window);
        // The same point of the video, once in the picture of the minimized player.
        let share = start / height.max(px(1.0));
        let end = small.origin.y + small.size.height * share;
        let way = end - start;
        if way <= px(1.0) {
            return 1.0;
        }
        (1.0 - (now - start) / way).clamp(0.0, 1.0)
    }

    /// The same, for a finger that came down at `start` on the minimized player and
    /// pulls it up.
    fn full_raised(&self, start: Pixels, now: Pixels, window: &Window) -> f32 {
        let height = window.viewport_size().height;
        let small = self.thumbnail_bounds(window);
        let share = ((start - small.origin.y) / small.size.height.max(px(1.0))).clamp(0.0, 1.0);
        // Where that point of the video is, over the whole window.
        let end = height * share;
        let way = start - end;
        if way <= px(1.0) {
            return 1.0;
        }
        ((start - now) / way).clamp(0.0, 1.0)
    }

    /// The video on its way between the whole window, `full` 1, and the picture of the
    /// minimized player, 0. Placed in the coordinates of the window.
    /// `panel` is how far the panel of the tracks is open, which leaves the video less
    /// room over the whole window.
    fn gliding_video(&self, full: f32, panel: f32, window: &Window) -> gpui::Div {
        let viewport = video_area(window.viewport_size(), panel);
        let small = self.thumbnail_bounds(window);
        let between = |from: Pixels, to: Pixels| from + (to - from) * full;
        let framing = (self.media.as_ref())
            .map(|media| media.chosen.framing)
            .unwrap_or_default();
        div()
            .absolute()
            .left(between(small.origin.x, px(0.0)))
            .top(between(small.origin.y, px(0.0)))
            .w(between(small.size.width, viewport.width))
            .h(between(small.size.height, viewport.height))
            .rounded(px(4.0) * (1.0 - full))
            .overflow_hidden()
            .bg(rgb(theme::VIDEO_BACKDROP))
            .child(video(self.picture.clone(), framing))
    }

    /// The height of the player once minimized, with the bar of the system under it.
    fn mini_height(&self, window: &Window) -> Pixels {
        MINI_HEIGHT + window.insets().safe_area.bottom
    }

    /// `full`, from 0 to 1, raises it from where it is minimized.
    fn render_full(
        &mut self,
        full: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let viewport = window.viewport_size();
        if self.picture_in_picture {
            let framing = (self.media.as_ref())
                .map(|media| media.chosen.framing)
                .unwrap_or_default();
            let cues = (self.media.as_ref()).map_or(&[][..], |media| media.player.subtitles());
            let subtitle_settings = &self.settings.read(cx).data().subtitles;
            return div()
                .id("player")
                .relative()
                .size_full()
                .overflow_hidden()
                .bg(rgb(theme::VIDEO_BACKDROP))
                .child(video(self.picture.clone(), framing))
                .when(!cues.is_empty(), |area| {
                    area.child(Subtitles::new(cues, subtitle_settings, viewport.height))
                });
        }
        let landscape = viewport.width > viewport.height;
        if let Some(tab) = self.panel {
            self.panel_tab = tab;
        }
        let panel_shown = match self.panel_drag {
            Some(shown) => shown,
            None => (self.panel_shown).follow(self.panel.is_some(), window, cx),
        };
        let panel_tab = self.panel_tab;
        let controls_shown = (self.controls_presence).follow(self.controls.shown, window, cx);
        let queue_shown = match self.queue_drag {
            Some(shown) => shown,
            None => (self.queue_presence).follow(self.queue_shown, window, cx),
        };
        let view = cx.entity();
        let touches = self.touches.clone();
        let framing = self
            .media
            .as_ref()
            .map(|media| media.chosen.framing)
            .unwrap_or_default();
        // On its way to or from minimized, the video glides, the rest fades.
        let gliding = full < 1.0;
        let cues = (self.media.as_ref())
            .map(|media| media.player.subtitles().to_vec())
            .unwrap_or_default();
        let subtitle_settings = self.settings.read(cx).data().subtitles.clone();
        let safe = window.insets().safe_area;
        let statistics = (self.media.as_ref())
            .filter(|_| self.settings.read(cx).data().playback.statistics)
            .map(|media| &media.player);
        // Where the picture ends in the area of the video, which the panel shrinks.
        let area = video_area(viewport, panel_shown);
        let picture_bottom = self.picture.as_ref().map(|picture| {
            let bounds = Bounds::new(Point::default(), area);
            let placed = framing::place(&framing, picture.size, bounds, window.scale_factor());
            placed.visible.bottom()
        });
        let video_area = div()
            .id("video-area")
            .relative()
            .flex_1()
            .overflow_hidden()
            .when(!gliding, |area| {
                area.child(video(self.picture.clone(), framing))
            })
            .child(
                div().absolute().inset_0().child(
                    Subtitles::new(
                        &cues,
                        &subtitle_settings,
                        // The short side: as big upright as sideways.
                        viewport.width.min(viewport.height),
                    )
                    .raised(match self.controls.shown {
                        true => px(64.0),
                        false => Pixels::ZERO,
                    })
                    .when_some(picture_bottom, |subtitles, bottom| {
                        subtitles.under_picture(bottom, area.height)
                    }),
                ),
            )
            .child(
                touch_area(touches.video, {
                    let view = view.clone();
                    move |event, bounds, window, cx| {
                        view.update(cx, |view, cx| view.touched(event, bounds, window, cx));
                    }
                })
                .absolute()
                .inset_0(),
            )
            .when_some(self.message.clone(), |area, message| {
                area.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px_8()
                        .text_center()
                        .text_color(rgb(theme::DANGER))
                        .child(message),
                )
            })
            .when(controls_shown > 0.0, |area| {
                area.child(controls::overlay(self, window, cx).opacity(controls_shown))
            })
            .when_some(self.level, |area, level| {
                area.child(level.render(touches.gauge.clone(), view.clone()))
            })
            // The codecs and what the engine does, below the top of the controls.
            .when_some(statistics, |area, player| {
                area.child(
                    div()
                        .absolute()
                        .top(safe.top + px(72.0))
                        .left(safe.left)
                        .child(crate::statistics::overlay(player)),
                )
            })
            .when(queue_shown > 0.0, |area| {
                area.child(queue::shade(queue_shown, cx))
                    .child(queue::sheet(
                        self,
                        touches.queue.clone(),
                        queue_shown,
                        window,
                        cx,
                    ))
            });
        let player = div()
            .id("player")
            .size_full()
            .relative()
            // While gliding, over the video, whose background is drawn under it.
            .when(!gliding, |this| this.bg(rgb(theme::VIDEO_BACKDROP)))
            .flex()
            .map(|this| match landscape {
                true => this.flex_row(),
                false => this.flex_col(),
            })
            .child(video_area)
            // Kept while a finger slides it, for the finger to let go of it.
            .when(panel_shown > 0.0 || self.panel_drag.is_some(), |this| {
                this.child(tracks::panel(
                    self,
                    panel_tab,
                    landscape,
                    panel_shown,
                    window,
                    cx,
                ))
            })
            // Under the menu: a tap beside it only closes it.
            .when(self.menu.is_some(), |this| {
                this.child(
                    div()
                        .id("options-shade")
                        .occlude()
                        .absolute()
                        .inset_0()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.menu = None;
                            cx.notify();
                        })),
                )
            })
            .when_some(self.menu, |this, page| {
                this.child(options::menu(self, page, window, cx))
            });
        if !gliding {
            return player;
        }
        div()
            .id("player-gliding")
            .size_full()
            .relative()
            .child(
                self.mini_bar(full, window, cx)
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .w_full(),
            )
            // The background darkens the library all the way; the controls are gone
            // as soon as the player starts to shrink, and back only at the end.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgb(theme::VIDEO_BACKDROP))
                    .opacity(full),
            )
            .child(self.gliding_video(full, panel_shown, window))
            // The controls stay over the video while they fade.
            .child(player.opacity(((full - (1.0 - FULL_FADE)) / FULL_FADE).clamp(0.0, 1.0)))
    }

    /// `full`, from 0 to 1: the video still goes down to it.
    fn render_mini(
        &mut self,
        full: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let viewport = window.viewport_size();
        let rise = viewport.height - self.mini_height(window);
        // Closed while minimized: it closes as the video glides down.
        let panel = self.panel_shown.follow(self.panel.is_some(), window, cx);
        div()
            .id("mini-player")
            .relative()
            .w_full()
            .h(self.mini_height(window))
            .child(self.mini_bar(full, window, cx).absolute().inset_0())
            // Over the library, from the top of the window: the video on its way to
            // or from its picture, and the background of the player fading.
            .when(full > 0.0, |mini| {
                mini.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(-rise)
                        .w_full()
                        .h(viewport.height)
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .bg(rgb(theme::VIDEO_BACKDROP))
                                .opacity(full),
                        )
                        .child(self.gliding_video(full, panel, window)),
                )
            })
    }

    /// The bar of the minimized player, which fades out as soon as the player starts
    /// to grow, `full` from 0 to 1, and back in only at the end.
    fn mini_bar(
        &mut self,
        full: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let bottom = window.insets().safe_area.bottom;
        let (title, folder) = match (&self.media, &self.message) {
            (Some(media), _) => (media.title.clone(), media.folder.clone()),
            (None, Some(message)) => ("Cannot play".into(), message.clone()),
            (None, None) => ("Opening…".into(), SharedString::default()),
        };
        let framing = self
            .media
            .as_ref()
            .map(|media| media.chosen.framing)
            .unwrap_or_default();
        let done = self
            .position()
            .zip(self.duration())
            .map(|(position, duration)| {
                (position / duration.max(f64::EPSILON)).clamp(0.0, 1.0) as f32
            });
        div()
            .id("mini-bar")
            .opacity((1.0 - full / MINI_FADE).clamp(0.0, 1.0))
            .w_full()
            .h(MINI_HEIGHT + bottom)
            .pb(bottom)
            .flex()
            .flex_col()
            .bg(rgb(theme::SURFACE_200))
            .border_t_1()
            .border_color(rgb(theme::BORDER))
            // Under the buttons, which keep their taps.
            .child(
                touch_area(self.touches.mini.clone(), {
                    let view = cx.entity();
                    move |event, _, window, cx| {
                        view.update(cx, |view, cx| view.raised(event, window, cx));
                    }
                })
                .absolute()
                .inset_0(),
            )
            .child(div().h(px(2.0)).w_full().when_some(done, |line, done| {
                line.child(div().h_full().w(gpui::relative(done)).bg(rgb(theme::BRAND)))
            }))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px(THUMBNAIL_LEFT)
                    .child(
                        div()
                            .w(THUMBNAIL.width)
                            .h(THUMBNAIL.height)
                            .rounded(px(4.0))
                            .overflow_hidden()
                            .bg(rgb(theme::VIDEO_BACKDROP))
                            // The same picture is drawn once: by the video on its way.
                            .when(full == 0.0, |thumbnail| {
                                thumbnail.child(video(self.picture.clone(), framing))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().text_color(rgb(theme::INK)).child(title))
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .text_color(rgb(theme::MUTED))
                                    .child(folder),
                            ),
                    )
                    .child(controls::round_button(
                        "mini-play",
                        if self.is_playing() {
                            crate::icons::icon!("pause")
                        } else {
                            crate::icons::icon!("play")
                        },
                        controls::BUTTON,
                        cx,
                        |view, window, cx| view.toggle_play(window, cx),
                    ))
                    .child(controls::round_button(
                        "mini-close",
                        crate::icons::icon!("close"),
                        controls::BUTTON,
                        cx,
                        |view, window, cx| view.close(window, cx),
                    )),
            )
    }
}

impl EventEmitter<PlayerEvent> for PlayerView {}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let full = match (self.placement, self.raising, self.minimizing) {
            (Placement::Mini, Some(raised), _) => raised,
            (Placement::Full, _, Some(full)) => full,
            _ => (self.full).follow(self.placement == Placement::Full, window, cx),
        };
        match self.placement {
            Placement::Full => self.render_full(full, window, cx).into_any_element(),
            Placement::Mini => self.render_mini(full, window, cx).into_any_element(),
        }
    }
}

/// Draws the picture in the space there is, as `framing` says.
/// The room of the video in the whole window, of that size, when the panel of the
/// tracks is that far open, from 0 to 1: beside it sideways, under it upright.
fn video_area(mut viewport: Size<Pixels>, panel: f32) -> Size<Pixels> {
    let landscape = viewport.width > viewport.height;
    let taken = tracks::extent(landscape, viewport) * panel;
    match landscape {
        true => viewport.width -= taken,
        false => viewport.height -= taken,
    }
    viewport
}

fn video(picture: Option<Picture>, framing: Framing) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let Some(Picture { source, size }) = picture else {
                return;
            };
            let Placed {
                picture: area,
                visible,
            } = framing::place(&framing, size, bounds, window.scale_factor());
            let mask = ContentMask { bounds: visible };
            window.with_content_mask(Some(mask), |window| match source {
                Source::Image(image) => {
                    if let Err(e) =
                        window.paint_image(area, area, Corners::default(), image, 0, false)
                    {
                        warn!("cannot draw the picture: {e:#}");
                    }
                }
                Source::Surface(frame) => window.paint_surface(area, frame),
            });
        },
    )
    .size_full()
}
