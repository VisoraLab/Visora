//! The player: shows the video and turns clicks and keys into commands.

use std::cell::Cell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::choices::{AudioChoice, Chosen, SubtitleChoice, TrackFile};
use common::settings::{PlaybackSettings, Settings, SleepTimer, Visualizer, Wheel};
use common::track_choice::{self, DefaultSubtitles};
use engine::subtitles::{self as engine_subtitles, Timing, TrackId};
use engine::{Bars, Chapter, HwMode, Location, Look, Options, Player, State, VideoFrame};
use gpui::{
    AnyElement, App, AppContext as _, ContentMask, Context, Corners, Div, Entity, EventEmitter,
    FocusHandle, HoverListenerMode, ImageFrame, InteractiveElement as _, IntoElement, KeyDownEvent,
    KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Point,
    Render, RenderImage, ScrollDelta, ScrollEvent, SharedString, Size,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, canvas, deferred,
    div, prelude::FluentBuilder as _, px, rgb, rgba, size,
};
use i18n::tr;
use log::{error, info, warn};
use ui::command::Command;
use ui::controls::{self, Drags, glyph};
use ui::framing::{self, Framing, FramingChange, Placed, Zoom};
use ui::icons::icon;
use ui::media_session::Session;
use ui::menu::{Item, Origin, Shortcut};
use ui::motion::{self, Glide, Presence};
use ui::online_subtitles::{Known, Rows};
use ui::options::{self, Form};
use ui::page::Page;
use ui::sleep_timer::Sleep;
use ui::speed::{parse_speed, speed_at, speed_name, stepped_speed};
use ui::store::{self, Store};
use ui::subtitles::Subtitles;
use ui::tab::{SettingsTab, Tab, TracksTab};
use ui::text_field::{FieldEvent, TextField};
use ui::track_sources::{self, Input, Media, SourcesEvent, TrackSources};
use ui::tracks::{Selection, Tracks};
use ui::{layout, statistics};

use crate::audio_options::AudioOptions;
use crate::awake::Awake;
use crate::library::{Address, RemotePath};
use crate::notice::{Change, Notice};
use crate::on_screen;
use crate::panel::{self, Content};
use crate::playback::Playback;
use crate::player_controls::{self, Slider, Status};
use crate::player_options::{self, Typed, Typing};
use crate::speed_key::SpeedKey;
use crate::subtitle_options::{Edit, SubtitleOptions};
use crate::title_bar::Grab;
use crate::video_options::{ColorField, VideoOptions};
use crate::visualizer::Drawing;

/// How far playback goes, in seconds, before its position is sent again.
const REPORT_EVERY: f64 = 5.0;
/// How long after the last change of its look a cover is drawn again, which cuts
/// the sound.
const SETTLED_AFTER: Duration = Duration::from_millis(300);
/// How many pixels of a touchpad are worth one notch.
const WHEEL_PIXELS: f32 = 40.0;
/// How long Space or the button is held before the speed changes.
const HOLD_AFTER: Duration = Duration::from_millis(300);
/// Marks of subtitles closer than that, for a timeline of 1, are not told apart.
const MARKS_GAP: f32 = 0.0005;
/// Space between the video and what is beside it.
const FRAME: Pixels = px(6.0);
/// How far around the video what rounds its corners goes: enough to cover
/// them.
const CORNER_COVER: Pixels = px(4.0);
const MINI_WIDTH: Pixels = px(292.0);
/// The subtitles of the card are read beside its title: as small as in a
/// window of that size, they would look tiny.
const MINI_SUBTITLES: f32 = 1.3;
/// At least the height of the card of [`Placement::Mini`], with its margins.
pub const MINI_HEIGHT: Pixels = px(270.0);

/// The picture on screen.
#[derive(Clone)]
struct Picture {
    source: Source,
    /// In pixels, once square and oriented.
    size: Size<f32>,
}

#[derive(Clone)]
enum Source {
    /// In main memory, copied to the GPU once.
    Image(Arc<RenderImage>),
    /// Decoded by the GPU, and never copied.
    #[cfg(any(target_os = "linux", target_os = "android", windows))]
    Surface(Arc<ui::surface::Frame>),
}

/// What was asked to be opened.
enum Opened {
    File(PathBuf),
    /// A media of another device, which calls itself `device`.
    Remote {
        path: RemotePath,
        peer: share::Peer,
    },
}

/// How the player is displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// The main content of the window.
    Main,
    /// A small card, above the library.
    Mini,
    /// Alone in a small window, above the other windows.
    Pip,
}

#[derive(Debug, Clone)]
pub enum PlayerEvent {
    /// Another media was opened, or it was closed: see [`PlayerView::media`].
    MediaChanged,
    /// The user is done with the media, or with the one offered: the queue goes too.
    Closed,
    /// Playback moved on: sent from time to time, and when it stops.
    Progress(Position),
    /// The user chose something for this media only: all that is now chosen.
    Chosen {
        media: Address,
        chosen: Chosen,
    },
    /// The user wants to leave [`Placement::Mini`].
    Expand,
    /// The user wants to leave [`Placement::Pip`].
    LeavePip,
    /// The media was played to its end.
    Ended,
    /// The user wants to play, but there is no media.
    Resume,
    Previous,
    Next,
    /// The user wants to see the lists beside the video, or not anymore.
    ToggleLists,
    /// The user wants the menu of the player, where the mouse is.
    Menu,
    /// The user chooses one of those, in a menu there.
    Choose {
        items: Vec<Item>,
        at: Origin,
    },
    /// The user is done typing: keys are shortcuts again.
    Typed,
    /// The user wants the settings that are not in the panel.
    MoreSettings(Page),
    /// The user wants to sign in to OpenSubtitles, or out.
    SignIn,
    /// Shows the popup to change the request of these sources.
    EditRequest(Entity<TrackSources>),
}

/// How far a media was played, in seconds.
#[derive(Debug, Clone)]
pub struct Position {
    pub media: Address,
    pub position: f64,
    pub duration: f64,
}

/// Space or the left button, held down over the video.
enum Hold {
    /// Not for long enough yet.
    Pressed {
        /// Released now, it plays or pauses.
        toggles: bool,
        /// Changes the speed once it fires.
        _timer: Task<()>,
    },
    /// Plays at the speed of a hold until released, then as before.
    Held {
        was_paused: bool,
        /// The speed was not already the one of a hold.
        changed: bool,
    },
}

/// The timeline being dragged.
struct Scrub {
    /// Where the mouse is, in seconds.
    target: f64,
    /// The last position asked to the player.
    asked: f64,
    /// Play again when the mouse is released.
    resume: bool,
}

pub struct PlayerView {
    placement: Placement,
    player: Option<Player>,
    /// The file being played.
    media: Option<PathBuf>,
    /// Where it is, also for a media of another device.
    address: Option<Address>,
    /// Without a media, the title is that of what the user may resume.
    can_resume: bool,
    /// The picture of what the user may resume, from the library. Kept while it
    /// opens, until its first picture.
    cover: Option<Arc<RenderImage>>,
    /// What the user may resume, whose picture is [`Self::cover`].
    offered: Option<Address>,
    /// How much of it was played, from 0 to 1, if it is known.
    offered_done: Option<f32>,
    /// Reads it. Playing something else cancels it.
    covering: Option<Task<()>>,
    title: SharedString,
    /// Name of the folder of the file.
    folder: Option<SharedString>,
    picture: Option<Picture>,
    /// For the current media.
    chosen: Chosen,
    /// When the look of pictures was changed, if the one on screen is older.
    outdated: Option<Instant>,
    /// The file being opened. Opening another one cancels it.
    opening: Option<Task<()>>,
    /// Subtitle files being read for the current media.
    reading: Vec<Task<()>>,
    /// Around the panel: what Tab goes through while it is open.
    panel_area: FocusHandle,
    /// Subtitles read from other files, or found on the internet.
    sources: Entity<TrackSources>,
    /// What the panel over the video shows, if it is open.
    panel_open: Option<Tab>,
    panel_memory: panel::Memory,
    /// An error to show, until the next click or key.
    message: Option<SharedString>,
    /// What a key just changed.
    notice: Notice,
    volume: f32,
    muted: bool,
    settings: Entity<Store<Settings>>,
    /// Of every media until the user changes it.
    speed: f64,
    /// Shown while the user types a value.
    field: Entity<TextField>,
    _events: [Subscription; 5],
    /// The last one typed: see [`Self::typing`].
    typed: Typed,
    sleep: Sleep,
    /// Pauses once the timer is over.
    sleeping: Option<Task<()>>,
    /// Of the sound.
    drawing: Drawing,

    /// Wakes up for the next picture.
    timer: Option<Task<()>>,
    /// Space or the button, held to change the speed.
    hold: Option<Hold>,
    /// The end or an error was already handled.
    stopped: bool,
    awake: Option<Awake>,
    /// Position last displayed, in quarters of seconds: without video, only
    /// this makes the window change.
    shown_quarter: i64,
    /// The last one sent with [`PlayerEvent::Progress`].
    reported: f64,

    bars_visible: bool,
    /// How much of the bottom bar is over the video, in full screen, or of the
    /// controls in [`Placement::Pip`].
    bar: Presence,
    /// A menu is open above the video.
    menu_open: bool,
    /// Where the picture was last drawn, in the window.
    drawn: Rc<Cell<Option<Placed>>>,
    /// The picture is on its way to its place in another [`Placement`], or in
    /// the window that enters or leaves the full screen.
    glide: Option<Glide<Placed>>,
    /// Whether the window was in full screen, and where its inside was on the
    /// screen, when its bounds last changed.
    was_fullscreen: bool,
    content_origin: Point<Pixels>,
    /// The user only wants the video, without anything around it.
    hides_ui: bool,
    /// Whether the bars show the time left rather than the position.
    time_left: bool,
    /// The mouse is over the video, and not over something that covers it.
    over_video: bool,
    /// Of the window of the picture in picture, by the video.
    grab: Grab,
    hide: Option<Task<()>>,
    mouse: Point<Pixels>,
    dragged: Option<Slider>,
    /// The delay of the sound being chosen, applied once released.
    audio_delay: Option<f64>,
    scrub: Option<Scrub>,
}

impl PlayerView {
    pub fn new(
        settings: Entity<Store<Settings>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let panel_memory = panel::Memory::default();
        let anchor = panel_memory.online_anchor();
        let sources =
            cx.new(|_| TrackSources::new(settings.clone(), Input::KeyboardAndMouse, anchor));
        Self::build(settings, panel_memory, sources, window, cx)
    }

    /// The player without a media, which shows the search of `sources` where
    /// `panel_memory` says.
    fn build(
        settings: Entity<Store<Settings>>,
        panel_memory: panel::Memory,
        sources: Entity<TrackSources>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| TextField::new(String::new, cx));
        let events = Self::events(&field, &settings, &sources, window, cx);
        Self {
            speed: 1.0,
            settings,
            field,
            _events: events,
            typed: Typed::Speed,
            sleep: Sleep::default(),
            sleeping: None,
            drawing: Drawing::default(),
            placement: Placement::Main,
            player: None,
            media: None,
            address: None,
            can_resume: false,
            cover: None,
            offered: None,
            offered_done: None,
            covering: None,
            title: ui::app_info::NAME.into(),
            folder: None,
            picture: None,
            chosen: Chosen::default(),
            outdated: None,
            opening: None,
            reading: Vec::new(),
            sources,
            panel_open: None,
            panel_area: cx.focus_handle(),
            panel_memory,
            message: None,
            notice: Notice::default(),
            volume: 1.0,
            muted: false,
            timer: None,
            hold: None,
            stopped: false,
            awake: None,
            shown_quarter: 0,
            reported: 0.0,
            bars_visible: true,
            bar: Presence::new(true),
            menu_open: false,
            drawn: Rc::default(),
            glide: None,
            was_fullscreen: window.is_fullscreen(),
            content_origin: on_screen::content_origin(window, cx),
            hides_ui: false,
            time_left: false,
            over_video: false,
            grab: Grab::default(),
            hide: None,
            mouse: Point::default(),
            dragged: None,
            audio_delay: None,
            scrub: None,
        }
    }

    /// What the player follows, in `window`.
    fn events(
        field: &Entity<TextField>,
        settings: &Entity<Store<Settings>>,
        sources: &Entity<TrackSources>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Subscription; 5] {
        [
            cx.subscribe_in(field, window, Self::value_typed),
            cx.subscribe_in(sources, window, Self::sources_event),
            cx.observe(sources, |_, _, cx| cx.notify()),
            cx.observe_in(settings, window, |view, _, window, cx| {
                view.settings_changed(window, cx);
            }),
            cx.observe_window_bounds(window, Self::bounds_changed),
        ]
    }

    /// The file played, `None` for a media of another device.
    pub fn media(&self) -> Option<&Path> {
        self.media.as_deref()
    }

    /// Something is open, from this machine or another.
    pub fn has_media(&self) -> bool {
        self.player.is_some()
    }

    /// What is played, wherever it is.
    pub fn address(&self) -> Option<&Address> {
        self.address.as_ref()
    }

    pub fn title(&self) -> SharedString {
        self.title.clone()
    }

    /// Name of the folder of the media.
    pub fn folder(&self) -> Option<SharedString> {
        self.folder.clone()
    }

    /// `None` without a media, or if it does not say how long it is.
    pub fn position(&self) -> Option<Position> {
        let player = self.player.as_ref()?;
        Some(Position {
            media: self.address.clone()?,
            position: player.position(Instant::now()),
            duration: player.info().duration?,
        })
    }

    /// What the system shows of the media, `None` without one.
    pub fn session(&self) -> Option<Session> {
        let player = self.player.as_ref()?;
        Some(Session {
            title: self.title.to_string(),
            subtitle: self
                .folder
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            duration: player.info().duration.unwrap_or(0.0),
            position: player.position(Instant::now()),
            playing: self.is_playing(),
            speed: player.speed(),
        })
    }

    /// Where playback is, in seconds. `None` without a media.
    pub fn time(&self) -> Option<f64> {
        (self.player.as_ref()).map(|player| player.position(Instant::now()))
    }

    /// There is no media, but [`Self::offer`] offered one.
    pub fn can_resume(&self) -> bool {
        self.can_resume
    }

    pub fn chapters(&self) -> &[Chapter] {
        (self.player.as_ref()).map_or(&[], |player| &player.info().chapters)
    }

    /// Without a media, offers to play `media`, of which `done` was played
    /// (from 0 to 1): [`PlayerEvent::Resume`] follows if the user accepts. `device`
    /// is the name of the one that shares it, which is not asked for its picture.
    pub fn offer(
        &mut self,
        media: &Address,
        device: Option<SharedString>,
        done: Option<f32>,
        cx: &mut Context<Self>,
    ) {
        if self.player.is_none() && self.opening.is_none() {
            self.can_resume = true;
            self.offered_done = done;
            self.drop_cover(cx);
            self.offered = Some(media.clone());
            match media.local() {
                Some(path) => self.set_names(path),
                None => {
                    self.title = media.name().into();
                    self.folder = device;
                }
            }
            let reading = crate::library::picture(media.clone(), None, cx);
            self.covering = Some(cx.spawn(async move |view, cx| {
                let cover = reading.await;
                let _ = view.update(cx, |view, cx| {
                    view.cover = cover;
                    view.covering = None;
                    cx.notify();
                });
            }));
            cx.notify();
        }
    }

    /// Forgets the picture of what the user could resume, and frees it.
    fn drop_cover(&mut self, cx: &mut Context<Self>) {
        self.covering = None;
        self.offered = None;
        if let Some(cover) = self.cover.take() {
            cx.drop_image(cover, None);
        }
    }

    fn set_names(&mut self, path: &Path) {
        self.title = crate::library::name(path);
        self.folder = (path.parent())
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned().into());
    }

    /// Tells where playback is, for it to be remembered.
    fn report(&mut self, cx: &mut Context<Self>) {
        if let Some(position) = self.position() {
            self.reported = position.position;
            cx.emit(PlayerEvent::Progress(position));
        }
    }

    /// There is something to show in [`Placement::Mini`].
    pub fn is_active(&self) -> bool {
        self.player.is_some() || self.message.is_some() || self.can_resume
    }

    /// Whether to show the bottom bar, which hides in full screen.
    pub fn shows_bottom_bar(&self, window: &Window) -> bool {
        !self.hides_ui && (!window.is_fullscreen() || self.bars_visible || self.picture.is_none())
    }

    /// How much of the bottom bar to draw, from 0 to 1. It only slides over the
    /// video.
    pub fn bottom_bar(&mut self, window: &Window, cx: &App) -> f32 {
        let shown = self.shows_bottom_bar(window);
        if !window.is_fullscreen() || self.hides_ui {
            self.bar.jump(shown);
        }
        self.bar.follow(shown, window, cx)
    }

    /// Whether only the video is to be shown. Never in [`Placement::Mini`].
    pub fn hides_ui(&self) -> bool {
        self.hides_ui
    }

    pub fn toggle_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hides_ui = !self.hides_ui;
        self.show_panel(None, window, cx);
    }

    /// The same, with `key`.
    pub fn toggle_ui_by_key(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_ui(window, cx);
        let change = match self.hides_ui {
            true => Change::UiHidden,
            false => Change::UiShown,
        };
        self.announce(change, key, cx);
    }

    /// Says over the video what `key` changed. Nothing in [`Placement::Mini`],
    /// too small for it.
    fn announce(&mut self, change: Change, key: &'static str, cx: &mut Context<Self>) {
        if self.placement != Placement::Mini {
            self.notice.show(change, Shortcut::Key(key), cx);
        }
    }

    pub fn hide_notice(&mut self, cx: &mut Context<Self>) {
        self.notice.hide();
        cx.notify();
    }

    pub fn set_placement(&mut self, placement: Placement, cx: &mut Context<Self>) {
        // From one window to another, the picture would come from elsewhere.
        let same_window = ![placement, self.placement].contains(&Placement::Pip);
        let has_picture = self.picture.is_some() || self.cover.is_some();
        if placement != self.placement && has_picture && same_window {
            self.glide = self.drawn.get().map(Glide::new);
        }
        self.placement = placement;
        self.notice = Notice::default();
        match placement {
            Placement::Main => {}
            Placement::Mini | Placement::Pip => {
                self.panel_open = None;
                self.hides_ui = false;
            }
        }
        if placement == Placement::Pip {
            self.bar.jump(false); // they appear in a window of their own
        }
        cx.notify();
    }

    /// The picture glides from where it was seen on the screen to its place in
    /// the window that entered or left the full screen, however it did.
    fn bounds_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fullscreen = window.is_fullscreen();
        let origin = on_screen::content_origin(window, cx);
        if fullscreen != self.was_fullscreen
            && self.picture.is_some()
            && let Some(drawn) = self.drawn.get()
        {
            let seen = drawn.shifted(self.content_origin - origin);
            self.drawn.set(Some(seen)); // where a change of placement starts too
            self.glide = Some(Glide::new(seen));
            cx.notify();
        }
        // Without a move of the mouse, nothing would hide the bars.
        if fullscreen && !self.was_fullscreen {
            self.show_bars(window, cx);
        }
        self.was_fullscreen = fullscreen;
        self.content_origin = origin;
    }

    /// The width of what is shown of the video, divided by its height. `None` without a picture.
    pub fn aspect(&self) -> Option<f32> {
        let size = self.picture.as_ref()?.size;
        framing::shown_ratio(&self.chosen.framing, size, self.black_bars())
    }

    /// Goes on in `window`, where it is now shown: what waited in another one
    /// would never happen.
    pub fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._events = Self::events(&self.field, &self.settings, &self.sources, window, cx);
        self.drawn.set(None); // in another window
        self.was_fullscreen = window.is_fullscreen();
        self.content_origin = on_screen::content_origin(window, cx);
        self.plan_sleep(window, cx);
        #[cfg(any(target_os = "linux", target_os = "android", windows))]
        if let Some(Picture {
            source: Source::Surface(frame),
            ..
        }) = &self.picture
            && !window.prepare_surface(frame)
            && let Some(player) = &mut self.player
        {
            player.refresh(); // a picture that this window can draw
        }
        self.show_bars(window, cx);
        self.tick(window, cx);
    }

    /// Shows an error, until the next click or key.
    pub fn show_error(&mut self, message: SharedString, cx: &mut Context<Self>) {
        self.message = Some(message);
        cx.notify();
    }

    /// Stops playback and forgets the media.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.report(cx);
        self.show_picture(None, window, cx);
        self.drop_cover(cx);
        self.sleep.follow(None, false);
        *self = Self {
            placement: self.placement,
            volume: self.volume,
            muted: self.muted,
            speed: self.speed,
            sleep: std::mem::take(&mut self.sleep),
            ..Self::build(
                self.settings.clone(),
                self.panel_memory.clone(),
                self.sources.clone(),
                window,
                cx,
            )
        };
        self.plan_sleep(window, cx);
        (self.sources).update(cx, |sources, cx| sources.media_changed(None, cx));
        window.set_window_title(&crate::window_title());
        cx.emit(PlayerEvent::MediaChanged);
        cx.emit(PlayerEvent::Closed);
        cx.notify();
    }

    /// Opens `path` in the background, then replaces what is playing. Starts
    /// from `position`, in seconds, with what was `chosen` for it.
    pub fn open(
        &mut self,
        path: PathBuf,
        position: Option<f64>,
        chosen: Chosen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let location = Location::File(path.clone());
        self.open_at(location, Opened::File(path), position, chosen, window, cx);
    }

    /// Plays a media of another device, as [`Self::open`] does. Asks the
    /// device for it first.
    pub fn stream(
        &mut self,
        peer: share::Peer,
        path: RemotePath,
        position: Option<f64>,
        chosen: Chosen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.message = None;
        let file = peer.open(path.root.id, path.path.clone());
        self.opening = Some(cx.spawn_in(window, async move |view, cx| {
            let file = file.await;
            let _ = view.update_in(cx, |view, window, cx| match file {
                Ok(file) => {
                    let opened = Opened::Remote { path, peer };
                    let location = Location::Remote(file);
                    view.open_at(location, opened, position, chosen, window, cx);
                }
                Err(e) => {
                    error!("cannot open {}: {e}", path.path);
                    view.message = Some(tr!("cannot-open-media", error = e.to_string()).into());
                    view.opening = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn open_at(
        &mut self,
        location: Location,
        opened: Opened,
        position: Option<f64>,
        chosen: Chosen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.message = None;
        self.can_resume = false;
        // Shown until its first picture, to glide from the small card to there.
        let resumed = match (&opened, &self.offered) {
            (Opened::File(path), Some(Address::Local(offered))) => path == offered,
            (Opened::Remote { path, .. }, Some(Address::Remote(offered))) => path == offered,
            _ => false,
        };
        if !resumed {
            self.drop_cover(cx);
        }
        let hw = match self.settings.read(cx).data().video.hardware {
            true => HwMode::Auto,
            false => HwMode::Disabled,
        };
        let known_bars = chosen.bars;
        let opening = cx.background_spawn({
            let location = location.clone();
            async move {
                let options = Options {
                    hw,
                    gpu_pictures: true,
                    known_bars,
                    ..Options::default()
                };
                Player::open_with(location, options)
            }
        });
        self.opening = Some(cx.spawn_in(window, async move |view, cx| {
            let result = opening.await;
            let _ = view.update_in(cx, |view, window, cx| {
                match result {
                    Ok(mut player) => {
                        if let Some(position) = position {
                            player.seek(position);
                        }
                        view.start(player, opened, chosen, window, cx);
                    }
                    Err(e) => {
                        error!("cannot open {location}: {e}");
                        view.message = Some(e.to_string().into());
                        view.drop_cover(cx);
                    }
                }
                view.opening = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn start(
        &mut self,
        mut player: Player,
        opened: Opened,
        chosen: Chosen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.report(cx); // of the previous media
        player.set_volume(self.volume);
        player.set_muted(self.muted);
        player.set_speed(self.speed);
        let settings = self.settings.read(cx).data();
        let audio = settings.audio;
        // Not between two media: the user may have left it in the meantime.
        if settings.window.fullscreen
            && self.player.is_none()
            && self.placement == Placement::Main
            && player.has_motion()
            && !window.is_fullscreen()
        {
            window.toggle_fullscreen();
        }
        let track = track_choice::audio(audio.language, &player);
        if let Some(track) = track {
            player.select_audio(Some(track));
        }
        if let Some(audio) = chosen.audio {
            audio.apply(&mut player);
        }
        player.set_audio_delay(chosen.audio_delay);
        player.set_subtitle_timing(chosen.subtitle_timing);
        self.chosen = chosen;
        self.outdated = None;
        let look = self.look(cx);
        if look != Look::default() {
            player.set_look(look);
            player.refresh();
        }
        self.reported = player.position(Instant::now());
        self.player = Some(player);
        self.update_sound(cx);
        self.show_picture(None, window, cx);
        self.scrub = None;
        self.dragged = None;
        self.audio_delay = None;
        self.reading.clear(); // meant for the previous media
        let media = match opened {
            Opened::File(path) => {
                let media = std::path::absolute(&path).unwrap_or(path);
                self.set_names(&media);
                self.address = Some(Address::Local(media.clone()));
                self.media = Some(media.clone());
                Media::Local(media)
            }
            Opened::Remote { path, peer } => {
                self.title = path.name().into();
                self.folder = Some(peer.name().to_owned().into());
                self.address = Some(Address::Remote(path.clone()));
                self.media = None;
                Media::Remote { peer, path }
            }
        };
        (self.sources).update(cx, |sources, cx| {
            sources.media_changed(Some(media.clone()), cx)
        });
        self.choose_subtitles(media, window, cx);
        cx.emit(PlayerEvent::MediaChanged);
        window.set_window_title(&format!("{} - {}", self.title, crate::window_title()));
        self.show_bars(window, cx);
        self.tick(window, cx);
    }

    /// Shows the subtitles that were chosen for `media`, or those in the language
    /// that the user wants, if there are some. Lists the files that go with it.
    fn choose_subtitles(&mut self, media: Media, window: &mut Window, cx: &mut Context<Self>) {
        let settings = &self.settings.read(cx).data().subtitles;
        let (enabled, load_files) = (settings.enabled, settings.load_files);
        let language = settings.language;
        if let Some(player) = &mut self.player
            && !enabled
        {
            player.select_subtitles(None);
        }
        // The languages in which only a file may have subtitles, the preferred
        // first.
        let mut wanted = Vec::new();
        if let Some(player) = &mut self.player
            && enabled
        {
            let plan = track_choice::subtitles(language, player);
            match plan.embedded {
                DefaultSubtitles::Show(track) => player.select_subtitles(Some(track)),
                DefaultSubtitles::Hide => player.select_subtitles(None),
                DefaultSubtitles::Unknown => {}
            }
            wanted = plan.files;
        }
        let mut wanted_file = None;
        if let Some(player) = &mut self.player {
            match &self.chosen.subtitles {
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
        }
        if !load_files && wanted_file.is_none() {
            return;
        }
        let before = self.player.as_ref().and_then(Player::subtitle_track);
        let named = media.named();
        let files = cx.background_spawn(media.files(load_files, wanted_file.clone()));
        self.reading
            .push(cx.spawn_in(window, async move |view, cx| {
                let files = files.await;
                let _ = view.update(cx, |view, cx| {
                    if let Some(player) = &mut view.player {
                        let (mut chosen, mut in_language) = (None, Vec::new());
                        for file in files {
                            let read = TrackFile::of(file.origin());
                            let is_chosen = read.is_some() && wanted_file == read;
                            let rank = (read.as_ref()).and_then(|read| {
                                track_choice::file_rank(read.as_path(), &named, &wanted)
                            });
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
                    }
                });
            }));
    }

    /// Moves the file of a track to the trash of the system, then takes the
    /// track away.
    pub fn trash_subtitles(&mut self, track: TrackId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = &self.player else {
            return;
        };
        let path = player
            .subtitle_tracks()
            .find_map(|known| match &known.origin {
                engine_subtitles::Origin::File(path) if known.id == track => Some(path.clone()),
                _ => None,
            });
        let Some(path) = path else {
            return;
        };
        let trashed = cx.background_spawn({
            let path = path.clone();
            async move { crate::trash::move_to_trash(&path).await }
        });
        self.reading
            .push(cx.spawn_in(window, async move |view, cx| {
                let trashed = trashed.await;
                let _ = view.update_in(cx, |view, window, cx| match trashed {
                    Ok(()) => view.forget_track(track, &path, window, cx),
                    Err(e) => warn!("cannot move {} to the trash: {e}", path.display()),
                });
            }));
    }

    /// Stops showing a track whose file, `path`, is gone, and takes it out of
    /// the list.
    fn forget_track(
        &mut self,
        track: TrackId,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown =
            (self.player.as_ref()).is_some_and(|player| player.subtitle_track() == Some(track));
        if shown {
            self.select_subtitles(None, window, cx);
        }
        if let Some(player) = &mut self.player {
            player.remove_subtitles(track);
        }
        self.choose(cx, |chosen| {
            chosen.forget_download(&TrackFile::Path(path.to_owned()))
        });
        cx.notify();
    }

    pub fn audio(&self) -> Tracks {
        Tracks::audio(self.player.as_ref())
    }

    pub fn subtitles(&self, cx: &App) -> Tracks {
        Tracks::subtitles(
            self.player.as_ref(),
            self.sources.read(cx).refreshes(),
            None,
        )
    }

    /// Reads a subtitle file and shows it.
    pub fn open_subtitles(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        (self.sources).update(cx, |sources, cx| sources.open(path, cx));
    }

    /// Does what the entity that finds subtitles tells.
    fn sources_event(
        &mut self,
        _: &Entity<TrackSources>,
        event: &SourcesEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SourcesEvent::Read => {
                let read = (self.sources).update(cx, |sources, _| sources.take_read());
                let Some(player) = &mut self.player else {
                    return;
                };
                let mut shown = None;
                for read in read {
                    shown = track_sources::add_files(player, read).or(shown);
                }
                if shown.is_some() {
                    self.select_subtitles(shown, window, cx);
                }
                cx.notify();
            }
            SourcesEvent::Select(selection) => self.select(*selection, window, cx),
            SourcesEvent::Downloaded { file, at } => {
                self.choose(cx, |chosen| chosen.remember_download(*file, at.clone()));
            }
            SourcesEvent::Failed(message) => {
                error!("{message}");
                self.show_error(message.clone(), cx);
            }
            SourcesEvent::TrackMenu { track, at } => {
                let items = vec![Item::new(
                    tr!("move-to-trash"),
                    Command::TrashSubtitles(*track),
                )];
                cx.emit(PlayerEvent::Choose {
                    items,
                    at: (*at).into(),
                });
            }
            SourcesEvent::SignIn => cx.emit(PlayerEvent::SignIn),
            SourcesEvent::EditRequest => cx.emit(PlayerEvent::EditRequest(self.sources.clone())),
        }
    }

    /// Plays these tracks, and remembers them for the media.
    pub fn select(&mut self, selection: Selection, window: &mut Window, cx: &mut Context<Self>) {
        match selection {
            Selection::Audio(track) => {
                self.command(window, cx, |player| player.select_audio(track));
                // It may not be possible.
                if (self.player.as_ref()).is_some_and(|player| player.audio_track() == track) {
                    self.choose(cx, |chosen| chosen.audio = Some(AudioChoice::of(track)));
                }
            }
            Selection::Subtitles(track) => self.select_subtitles(track, window, cx),
        }
    }

    /// Lets the user choose a subtitle file, then shows it.
    pub fn ask_subtitles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.sources).update(cx, |sources, cx| sources.ask_file(window, cx));
    }

    /// What the panel shows, if it is open.
    fn panel_content(&self, window: &Window, cx: &App) -> Option<(Tab, Content)> {
        let player = self.player.as_ref();
        let tab = self.panel_open?;
        let content = match tab {
            Tab::Settings(SettingsTab::Playback) => Content::Playback(Playback {
                settings: self.settings(cx),
                sleep_timer: self.settings.read(cx).data().sleep_timer,
                reversed: player.is_some_and(Player::is_reversed),
                can_reverse: player.is_some_and(Player::can_reverse),
                speed: self.speed,
                typing: self.typing(window, cx),
            }),
            Tab::Settings(SettingsTab::Video) => Content::VideoOptions(VideoOptions {
                framing: (player.filter(|player| player.info().video.is_some()))
                    .map(|_| self.chosen.framing),
                picture: self.settings.read(cx).data().picture,
                typing: self.typing(window, cx),
            }),
            Tab::Settings(SettingsTab::Audio) => Content::AudioOptions(AudioOptions {
                settings: self.settings.read(cx).data().audio,
                delay: (player.filter(|player| player.can_delay_audio()))
                    .map(|player| self.audio_delay.unwrap_or(player.audio_delay())),
                typing: self.typing(window, cx),
            }),
            Tab::Settings(SettingsTab::Subtitles) => Content::SubtitleOptions(SubtitleOptions {
                settings: self.settings.read(cx).data().subtitles.clone(),
                timing: player.map(Player::subtitle_timing),
                typing: self.typing(window, cx),
            }),
            Tab::Tracks(TracksTab::Video) => {
                Content::Video(player.and_then(|p| p.info().video.clone()))
            }
            Tab::Tracks(TracksTab::Audio) => Content::Tracks(self.audio(), self.sources.clone()),
            Tab::Tracks(TracksTab::Subtitles) => {
                let tracks = track_sources::files(player);
                let known = Known::new(&self.chosen.downloaded, &tracks);
                let sources = self.sources.read(cx);
                let online = Rows::new(sources, known, cx).map(Box::new);
                let tracks = Tracks::subtitles(player, sources.refreshes(), online);
                Content::Tracks(tracks, self.sources.clone())
            }
        };
        Some((tab, content))
    }

    fn select_subtitles(
        &mut self,
        track: Option<TrackId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.command(window, cx, |player| player.select_subtitles(track));
        if let Some(player) = &self.player
            && player.subtitle_track() == track
        {
            let choice = SubtitleChoice::of(track, player);
            self.choose(cx, |chosen| chosen.subtitles = choice);
        }
    }

    /// Changes what is chosen for this media, and tells it for it to be
    /// remembered.
    fn choose(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Chosen)) {
        let before = self.chosen.clone();
        change(&mut self.chosen);
        // Sliders often stay on the same value.
        if let Some(media) = &self.address
            && self.chosen != before
        {
            cx.emit(PlayerEvent::Chosen {
                media: media.clone(),
                chosen: self.chosen.clone(),
            });
        }
    }

    /// Opens the panel on a tab, or closes it.
    pub fn show_panel(&mut self, tab: Option<Tab>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = tab {
            self.panel_memory.opened(tab);
        } else if self.panel_area.contains_focused(window, cx) {
            cx.emit(PlayerEvent::Typed); // what has the keys disappears
        }
        self.panel_open = tab;
        self.stop_typing(window, cx);
        self.show_bars(window, cx);
        cx.notify();
    }

    /// A click on what surrounds the video closes the panel, as one on the video.
    pub fn pressed_around(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel_open.is_some() {
            // Once the click gave the focus to a field, which keeps it.
            cx.defer_in(window, |view, window, cx| view.show_panel(None, window, cx));
        }
    }

    /// Shows the time left in the bars instead of the position, or back.
    pub fn toggle_time_left(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.time_left = !self.time_left;
        cx.notify();
    }

    /// Opens the panel on a tab, or closes it if it shows that tab.
    pub fn toggle_panel(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let tab = (self.panel_open != Some(tab)).then_some(tab);
        self.show_panel(tab, window, cx);
    }

    /// Replaces the picture on screen, and frees the memory of the old one.
    fn show_picture(
        &mut self,
        picture: Option<Picture>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if picture.is_some() {
            self.drop_cover(cx); // the media shows itself
        }
        if let Some(old) = std::mem::replace(&mut self.picture, picture) {
            match old.source {
                Source::Image(image) => cx.drop_image(image, Some(window)),
                #[cfg(any(target_os = "linux", target_os = "android", windows))]
                Source::Surface(_) => {} // GPUI knows when it is done with it
            }
        }
    }

    /// Makes a frame ready to be drawn. `None` if that is not possible.
    fn picture(
        &mut self,
        frame: VideoFrame,
        // Only GPU surfaces, which exist on Linux, Windows and Android, are drawn through it.
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "android", windows)),
            expect(unused_variables)
        )]
        window: &Window,
    ) -> Option<Picture> {
        let (width, height) = (frame.width, frame.height);
        // Typed here: elsewhere, no arm gives the error type.
        let pixels: engine::Result<Vec<u8>> = match frame.picture {
            engine::Picture::Pixels(pixels) => Ok(pixels),
            #[cfg(any(target_os = "linux", target_os = "android", windows))]
            engine::Picture::Surface(surface) => {
                match ui::surface::share(&surface) {
                    Ok(shared) if window.prepare_surface(&shared) => {
                        return Some(Picture {
                            source: Source::Surface(shared),
                            size: display_size(width, height, frame.pixel_aspect),
                        });
                    }
                    Ok(_) => info!("this window cannot draw the decoder's pictures, copying them"),
                    Err(e) => warn!("cannot share a picture with the window, copying them: {e}"),
                }
                if let Some(player) = &mut self.player {
                    player.stop_gpu_pictures();
                }
                // MediaCodec cannot give the pixels of this one: the next ones are.
                #[cfg(target_os = "android")]
                return None;
                #[cfg(any(target_os = "linux", windows))]
                surface.read()
            }
        };
        let image = pixels
            .map_err(anyhow::Error::from)
            .and_then(|pixels| ImageFrame::from_bgra(width, height, pixels, Duration::ZERO));
        match image {
            Ok(image) => Some(Picture {
                source: Source::Image(Arc::new(RenderImage::from_frames([image]))),
                size: display_size(width, height, frame.pixel_aspect),
            }),
            Err(e) => {
                warn!("cannot show a picture: {e:#}");
                None
            }
        }
    }

    /// Advances playback, and plans the next call. To be called after every
    /// command given to the player, which is how they take effect.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let Some(player) = &mut self.player else {
            return;
        };
        // Finish a seek before starting the next one: that shows pictures
        // along the way, however fast the mouse moves.
        if let Some(scrub) = &mut self.scrub
            && player.state() != State::Loading
            && scrub.asked != scrub.target
        {
            scrub.asked = scrub.target;
            player.seek(scrub.target);
        }
        if let Some(changed) = self.outdated
            && self.scrub.is_none()
            && player.state() != State::Loading
        {
            let moves = !player.is_paused()
                && !matches!(player.state(), State::Ended | State::Failed)
                && player.has_motion();
            // The next pictures are right. A cover has none, and replacing it cuts
            // the sound: only once the user is done.
            if moves {
                self.outdated = None;
            } else if player.is_paused() || changed.elapsed() >= SETTLED_AFTER {
                self.outdated = None;
                player.refresh();
            }
        }

        let settings = self.settings.read(cx).data();
        let marks_cues = settings.playback.subtitle_timeline;
        let sleep_timer = settings.sleep_timer;
        if marks_cues {
            player.load_all_cues();
        }

        let poll = player.poll(now);
        let (changed, mut deadline, ended) = (poll.changed, poll.next_deadline, poll.ended);
        let bars_found = poll.bars_found;
        if poll.subtitles_changed || poll.cues_changed && marks_cues || bars_found.is_some() {
            cx.notify();
        }
        let position = poll.position;
        let quarter = (position * 4.0) as i64;
        let frame = if changed { player.take_frame() } else { None };
        let has_video = player.info().video.is_some();
        let still = player.is_paused() || ended;
        let seeking = self.scrub.is_some() || player.state() == State::Loading;
        if self.scrub.as_ref().is_some_and(|s| s.asked != s.target) {
            deadline = Some(now); // the seek is over: go on with the next one
        }

        if ended && !self.stopped {
            if let Some(e) = player.error() {
                error!("playback stopped: {e}");
                self.message = Some(e.to_string().into());
            } else {
                info!("end, {} late pictures dropped", player.dropped_frames());
                // Not when the user only looks at the end, or is back at the start.
                if self.scrub.is_none() && !player.is_paused() && !player.is_reversed() {
                    if self.sleep.ends_with_media() {
                        self.sleep.finish();
                    } else {
                        cx.emit(PlayerEvent::Ended);
                    }
                }
            }
            self.show_bars(window, cx);
        }
        self.stopped = ended;

        // At the end, the next media may follow: the timer goes on.
        if !ended && self.sleep.follow(sleep_timer, self.is_playing()) {
            self.plan_sleep(window, cx);
        }

        if !(has_video && self.is_playing()) {
            self.awake = None;
        } else if self.awake.is_none() {
            self.awake = Awake::new();
        }

        if let Some(frame) = frame {
            if let Some(picture) = self.picture(frame, window) {
                self.show_picture(Some(picture), window, cx);
                cx.notify();
            }
        } else if !has_video && quarter != self.shown_quarter {
            cx.notify();
        }
        self.shown_quarter = quarter;
        if let Some(bars) = bars_found {
            self.choose(cx, |chosen| chosen.bars = Some(bars));
        }
        let moved = (position - self.reported).abs();
        if !seeking && (moved >= REPORT_EVERY || still && moved > 0.0) {
            self.report(cx);
        }

        self.timer = deadline.map(|deadline| {
            let wait = deadline.saturating_duration_since(now);
            cx.spawn_in(window, async move |view, cx| {
                cx.background_executor().timer(wait).await;
                let _ = view.update_in(cx, |view, window, cx| view.tick(window, cx));
            })
        });
    }

    /// Gives a command to the player, if there is one.
    fn command(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        command: impl FnOnce(&mut Player),
    ) {
        if let Some(player) = &mut self.player {
            command(player);
            self.show_bars(window, cx);
            self.tick(window, cx);
            cx.notify();
        }
    }

    fn is_playing(&self) -> bool {
        self.player.as_ref().is_some_and(|player| {
            !player.is_paused() && !matches!(player.state(), State::Ended | State::Failed)
        })
    }

    /// Without a media, playing resumes what the user may resume.
    pub fn set_playing(&mut self, playing: bool, window: &mut Window, cx: &mut Context<Self>) {
        if playing != self.is_playing() {
            self.toggle_play(window, cx);
        }
    }

    pub fn toggle_play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.player.is_none() && self.opening.is_none() {
            cx.emit(PlayerEvent::Resume);
            return;
        }
        let playing = self.is_playing();
        self.command(window, cx, |player| {
            if playing {
                player.pause();
            } else {
                player.play(); // from the start after the end
            }
        });
    }

    /// Goes to `position`, in seconds.
    pub fn seek_to(&mut self, position: f64, window: &mut Window, cx: &mut Context<Self>) {
        self.command(window, cx, |player| player.seek(position));
    }

    /// Goes forward by `delta` seconds, or back.
    pub fn seek_by(&mut self, delta: f64, window: &mut Window, cx: &mut Context<Self>) {
        self.command(window, cx, |player| {
            player.seek(player.position(Instant::now()) + delta);
        });
    }

    pub fn toggle_mute(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_volume(self.volume, !self.muted, window, cx);
    }

    /// From 0 to 1, or more if the user allowed it.
    pub fn volume(&self) -> f32 {
        self.volume
    }

    /// As heard: 0 when muted.
    pub fn heard_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
    }

    pub fn set_volume(
        &mut self,
        volume: f32,
        muted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.volume = volume.clamp(0.0, self.max_volume(cx));
        self.muted = muted;
        if let Some(player) = &mut self.player {
            player.set_volume(self.volume);
            player.set_muted(muted);
        }
        self.show_bars(window, cx);
        cx.notify();
    }

    /// Louder by `steps` of the step chosen in the settings, or softer, and
    /// heard again.
    pub fn change_volume(&mut self, steps: f32, window: &mut Window, cx: &mut Context<Self>) {
        let step = self.settings.read(cx).data().audio.volume_step as f32 / 100.0;
        self.set_volume(self.volume + steps * step, false, window, cx);
    }

    fn max_volume(&self, cx: &App) -> f32 {
        self.settings.read(cx).data().audio.max_volume as f32 / 100.0
    }

    // The options of playback.

    /// Whoever changed them, here or in the preferences.
    fn settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_sound(cx);
        let max = self.max_volume(cx);
        if self.volume > max {
            self.set_volume(max, self.muted, window, cx);
        }
        self.update_look(window, cx);
        self.tick(window, cx); // it depends on some of them
        cx.notify();
    }

    fn update_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let look = self.look(cx);
        if (self.player.as_ref()).is_some_and(|player| player.look() != look) {
            self.outdated = Some(Instant::now());
            self.command(window, cx, |player| player.set_look(look));
        }
    }

    /// Gives the player the options of the sound, which it applies at once.
    fn update_sound(&mut self, cx: &App) {
        let audio = self.settings.read(cx).data().audio;
        if let Some(player) = &mut self.player {
            player.set_stereo_mode(audio.stereo.mode());
            player.set_night_mode(audio.night_mode);
            player.set_equalizer(audio.equalizer.applied());
        }
    }

    fn settings(&self, cx: &App) -> PlaybackSettings {
        self.settings.read(cx).data().playback
    }

    pub fn change_settings(
        &mut self,
        cx: &mut Context<Self>,
        change: impl Fn(&mut PlaybackSettings) + Send + Sync + 'static,
    ) {
        store::update(&self.settings, cx, move |settings| {
            change(&mut settings.playback)
        });
    }

    pub fn toggle_reversed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.command(window, cx, |player| {
            player.set_reversed(!player.is_reversed());
        });
    }

    /// Puts back everything that a tab of the panel shows, except the track.
    pub fn reset(&mut self, tab: SettingsTab, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_typing(window, cx);
        store::update(&self.settings, cx, move |settings| tab.reset(settings));
        match tab {
            SettingsTab::Playback => {
                self.sleep.finish();
                self.plan_sleep(window, cx);
                self.tick(window, cx); // that of the settings
                if self.player.as_ref().is_some_and(Player::is_reversed) {
                    self.toggle_reversed(window, cx);
                }
                if self.speed != 1.0 {
                    self.set_speed(1.0, window, cx);
                }
            }
            SettingsTab::Video => {
                self.choose(cx, |chosen| chosen.framing = Framing::default());
                self.update_look(window, cx);
            }
            SettingsTab::Audio => self.set_audio_delay(0.0, window, cx),
            SettingsTab::Subtitles => {
                let timing = Timing::default();
                self.command(window, cx, |player| player.set_subtitle_timing(timing));
                self.choose(cx, |chosen| chosen.subtitle_timing = timing);
            }
        }
        cx.notify();
    }

    /// To the next speed offered in the menus, the one before, or the normal one.
    pub fn speed_key_pressed(
        &mut self,
        key: SpeedKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let speed = match key {
            SpeedKey::Slower => stepped_speed(self.speed, false),
            SpeedKey::Faster => stepped_speed(self.speed, true),
            SpeedKey::Normal => 1.0,
        };
        self.set_speed(speed, window, cx);
        self.announce(Change::Speed(speed), key.name(), cx);
        self.show_bars(window, cx);
    }

    /// Also applies to the next media.
    pub fn set_speed(&mut self, speed: f64, window: &mut Window, cx: &mut Context<Self>) {
        self.speed = speed;
        self.command(window, cx, |player| player.set_speed(speed));
        cx.notify();
    }

    /// How the user wants the pictures of the current media.
    fn look(&self, cx: &App) -> Look {
        Look {
            orientation: self.chosen.framing.orientation,
            colors: self.settings.read(cx).data().picture.change(),
        }
    }

    /// Only for this media.
    pub fn change_framing(
        &mut self,
        change: FramingChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.player.is_none() {
            return;
        }
        self.choose(cx, |chosen| change.apply(&mut chosen.framing));
        self.update_look(window, cx);
        cx.notify();
    }

    /// Changes a colour setting, for all media.
    fn set_color(&mut self, field: ColorField, value: f64, cx: &mut Context<Self>) {
        let current = self.settings.read(cx).data().picture;
        let mut changed = current;
        field.set(&mut changed, value);
        // Sliders often stay on the same value.
        if changed != current {
            store::update(&self.settings, cx, move |settings| {
                settings.picture = changed
            });
        }
    }

    /// Only for this media.
    fn set_audio_delay(&mut self, delay: f64, window: &mut Window, cx: &mut Context<Self>) {
        self.command(window, cx, |player| player.set_audio_delay(delay));
        if let Some(player) = &self.player
            && player.can_delay_audio()
        {
            let delay = player.audio_delay();
            self.choose(cx, |chosen| chosen.audio_delay = delay);
        }
        cx.notify();
    }

    /// Changes an option of subtitles, for this media or for all of them.
    fn edit_subtitles(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        match edit {
            Edit::Timing(change) => {
                self.command(window, cx, |player| {
                    player.set_subtitle_timing(change.apply(player.subtitle_timing()));
                });
                if let Some(timing) = self.player.as_ref().map(Player::subtitle_timing) {
                    self.choose(cx, |chosen| chosen.subtitle_timing = timing);
                }
            }
            Edit::Settings(change) => {
                let current = &self.settings.read(cx).data().subtitles;
                let mut changed = current.clone();
                change.apply(&mut changed);
                // Sliders often stay on the same value.
                if changed != *current {
                    store::update(&self.settings, cx, move |settings| {
                        settings.subtitles = changed.clone()
                    });
                    cx.notify();
                }
            }
        }
    }

    /// Space or the button was released.
    pub fn key_released(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "space" {
            self.release(window, cx);
        }
    }

    /// Space or the button went down: `toggles` plays or pauses once released,
    /// unless it was held long enough to change the speed.
    fn press(&mut self, toggles: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A release may have been missed, the window being left meanwhile.
        if let Some(Hold::Held { .. }) = self.hold {
            self.release(window, cx);
        }
        if self.player.is_none() {
            if toggles {
                self.toggle_play(window, cx);
            }
            return;
        }
        let timer = cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(HOLD_AFTER).await;
            let _ = view.update_in(cx, |view, window, cx| view.play_held(window, cx));
        });
        self.hold = Some(Hold::Pressed {
            toggles,
            _timer: timer,
        });
    }

    /// The button moves the window of the picture in picture: it does not change the speed.
    fn forget_press(&mut self) {
        if let Some(Hold::Pressed { toggles: false, .. }) = self.hold {
            self.hold = None;
        }
    }

    fn play_held(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A hand that shakes must not move the window, which would end the hold.
        self.grab.let_go();
        let speed = self.settings.read(cx).data().controls.hold_speed;
        let was_paused = !self.is_playing();
        let changed = speed != self.speed;
        if changed {
            self.set_held_speed(speed, window, cx);
        }
        if was_paused {
            self.toggle_play(window, cx);
        }
        self.hold = Some(Hold::Held {
            was_paused,
            changed,
        });
    }

    /// Without showing the bars: they would cover what the user watches meanwhile.
    fn set_held_speed(&mut self, speed: f64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(player) = &mut self.player {
            player.set_speed(speed);
            self.tick(window, cx);
            cx.notify();
        }
    }

    fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.hold.take() {
            None | Some(Hold::Pressed { toggles: false, .. }) => {}
            Some(Hold::Pressed { toggles: true, .. }) => self.toggle_play(window, cx),
            Some(Hold::Held {
                was_paused,
                changed,
            }) => {
                if changed {
                    self.set_held_speed(self.speed, window, cx);
                }
                if was_paused && self.is_playing() {
                    self.toggle_play(window, cx);
                }
            }
        }
    }

    /// What Tab goes through, if the panel is open.
    pub fn panel_area(&self) -> Option<&FocusHandle> {
        self.panel_open.map(|_| &self.panel_area)
    }

    /// A message or the panel is over the video: Escape closes it first.
    pub fn has_overlay(&self) -> bool {
        self.message.is_some() || self.panel_open.is_some()
    }

    /// The user is typing: letters are not shortcuts.
    pub fn is_typing(&self, window: &Window, cx: &App) -> bool {
        self.field.read(cx).is_focused(window)
    }

    fn typing(&self, window: &Window, cx: &App) -> Option<Typing> {
        self.is_typing(window, cx).then(|| Typing {
            typed: self.typed,
            field: self.field.clone(),
        })
    }

    fn stop_typing(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.is_typing(window, cx) {
            cx.emit(PlayerEvent::Typed);
        }
    }

    fn value_typed(
        &mut self,
        field: &Entity<TextField>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Changed => return,
            FieldEvent::Confirmed => {
                let text = field.read(cx).text();
                match self.typed {
                    Typed::Speed => {
                        if let Some(speed) = parse_speed(text) {
                            self.set_speed(speed, window, cx);
                        }
                    }
                    Typed::AudioDelay => {
                        if let Some(delay) = options::number(text) {
                            self.set_audio_delay(delay, window, cx);
                        }
                    }
                    Typed::Color(color) => {
                        if let Some(value) = color.parse(text) {
                            self.set_color(color, value, cx);
                        }
                    }
                    Typed::Subtitles(value) => {
                        if let Some(edit) = value.parse(text) {
                            self.edit_subtitles(edit, window, cx);
                        }
                    }
                }
            }
            FieldEvent::Left => {} // not applied
        }
        self.stop_typing(window, cx);
    }

    /// Until Visora quits, instead of that of the settings. `None` for no timer.
    pub fn set_sleep_timer(
        &mut self,
        timer: Option<SleepTimer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sleep.choose(timer);
        self.plan_sleep(window, cx);
    }

    /// Pauses in time, or not any more. To be called once the timer changed.
    fn plan_sleep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sleeping = self.sleep.left().map(|left| {
            cx.spawn_in(window, async move |view, cx| {
                cx.background_executor().timer(left).await;
                let _ = view.update_in(cx, |view, window, cx| view.sleep(window, cx));
            })
        });
        cx.notify();
    }

    fn sleep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        info!("the sleep timer pauses playback");
        self.sleep.finish();
        self.opening = None; // it would play
        self.command(window, cx, Player::pause);
        cx.notify();
    }

    /// Where to mark subtitles on the timeline, from 0 to 1.
    pub fn cue_marks(&self, cx: &App) -> Vec<Range<f32>> {
        let player = self.player.as_ref();
        let duration = player.and_then(|player| player.info().duration);
        match (player, duration) {
            (Some(player), Some(duration))
                if duration > 0.0 && self.settings(cx).subtitle_timeline =>
            {
                let place = |at: f64| (at / duration).clamp(0.0, 1.0) as f32;
                let cues = player.cue_times();
                layout::join(cues.map(|cue| place(cue.start)..place(cue.end)), MARKS_GAP)
            }
            _ => Vec::new(),
        }
    }

    // Bars and cursor.

    fn show_bars(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.bars_visible {
            self.bars_visible = true;
            cx.notify();
        }
        let delay = self.settings.read(cx).data().window.hide_after;
        let delay = Duration::from_secs(delay.into());
        self.hide = Some(cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(delay).await;
            let _ = view.update_in(cx, |view, window, cx| view.hide_bars(window, cx));
        }));
    }

    /// Says whether a menu is open above the video.
    pub fn set_menu_open(&mut self, open: bool) {
        self.menu_open = open;
    }

    fn hide_bars(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_picture = self.picture.is_some();
        // GPUI believes the mouse is in the top left corner until it enters.
        let elsewhere = !self.over_video && window.is_window_hovered();
        let busy =
            elsewhere || self.menu_open || self.panel_open.is_some() || self.dragged.is_some();
        let is_big = matches!(self.placement, Placement::Main | Placement::Pip);
        if is_big && has_picture && self.is_playing() && !busy {
            self.bars_visible = false;
            cx.hide_cursor_until_mouse_moves();
            cx.notify();
        }
    }

    // Events.

    /// To be called for any move in the window.
    pub fn mouse_moved(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Some systems repeat the position without any move.
        if event.position != self.mouse {
            self.mouse = event.position;
            // The hand that holds the button always moves a little.
            let holds = matches!(self.hold, Some(Hold::Held { .. }))
                && event.pressed_button == Some(MouseButton::Left);
            if !holds {
                self.show_bars(window, cx);
            }
        }
    }

    fn clicked(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.message.take().is_some() || self.panel_open.take().is_some() {
            cx.notify();
            return;
        }
        let controls = self.settings.read(cx).data().controls;
        // Two clicks are first seen as one: the second one undoes it. The count goes on
        // with quick clicks: each pair of them is a double click.
        self.press(controls.click_plays, window, cx);
        if event.click_count.is_multiple_of(2) {
            window.toggle_fullscreen();
        }
    }

    fn scrolled(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let notches = match event.delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(pixels) => pixels.y / px(WHEEL_PIXELS),
        };
        if notches == 0.0 {
            return;
        }
        let settings = self.settings.read(cx).data();
        let controls = settings.controls;
        let notches = if controls.wheel_reversed {
            -notches
        } else {
            notches
        };
        match controls.wheel {
            Wheel::Volume => self.change_volume(notches, window, cx),
            Wheel::Position => {
                let skip = f64::from(notches) * f64::from(controls.short_skip);
                self.seek_by(skip, window, cx);
            }
            Wheel::Nothing => {}
        }
    }

    /// Handles a key pressed without Ctrl or any other modifier.
    pub fn key_pressed(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_message = self.message.take().is_some();
        if had_message {
            cx.notify();
        }
        let controls = self.settings.read(cx).data().controls;
        let short = f64::from(controls.short_skip);
        match event.keystroke.key.as_str() {
            "left" => self.seek_by(-short, window, cx),
            "right" => self.seek_by(short, window, cx),
            "down" => self.change_volume(-1.0, window, cx),
            "up" => self.change_volume(1.0, window, cx),
            "home" => self.command(window, cx, |player| player.seek(0.0)),
            _ if event.is_held => {}
            "space" => self.press(true, window, cx),
            "m" => {
                self.toggle_mute(window, cx);
                let change = match self.muted {
                    true => Change::Muted,
                    false => Change::Unmuted(self.volume),
                };
                self.announce(change, "M", cx);
            }
            "f" => window.toggle_fullscreen(),
            "a" => self.toggle_panel(Tab::Tracks(TracksTab::Audio), window, cx),
            "s" => self.toggle_panel(Tab::Tracks(TracksTab::Subtitles), window, cx),
            "," => {
                let tab = Tab::Settings(self.panel_memory.settings);
                self.toggle_panel(tab, window, cx);
            }
            "escape" if self.panel_open.is_some() && !had_message => {
                self.show_panel(None, window, cx);
            }
            "escape" if window.is_fullscreen() && !had_message => window.toggle_fullscreen(),
            "escape" if self.hides_ui && !had_message => self.toggle_ui_by_key("Esc", window, cx),
            _ => {}
        }
    }

    pub fn status(&self, cx: &App) -> Status {
        let player = self.player.as_ref();
        Status {
            playing: match &self.scrub {
                Some(scrub) => scrub.resume,
                None => self.is_playing(),
            },
            position: match &self.scrub {
                Some(scrub) => Some(scrub.target),
                None => player.map(|p| p.position(Instant::now())),
            },
            duration: player.and_then(|p| p.info().duration),
            time_left: self.time_left,
            volume: self.volume,
            max_volume: self.max_volume(cx),
            muted: self.muted,
            panel_open: self.panel_open,
            settings_tab: self.panel_memory.settings,
        }
    }
}

/// Height of the picture in the card of [`Placement::Mini`], for a 16:9 video.
fn mini_picture_height() -> Pixels {
    (MINI_WIDTH - FRAME * 2.0) * (9.0 / 16.0)
}

/// Size of a picture once its pixels are square.
fn display_size(width: u32, height: u32, pixel_aspect: f64) -> Size<f32> {
    size(width as f32 * pixel_aspect as f32, height as f32)
}

/// Draws the picture in the space there is, or on its way there: it is then over
/// what surrounds it. `drawn` is told where.
fn video(
    picture: Option<Picture>,
    framing: Framing,
    bars: Option<Bars>,
    glide: Option<Glide<Placed>>,
    drawn: Rc<Cell<Option<Placed>>>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let Some(Picture { source, size }) = picture else {
                drawn.set(None);
                return;
            };
            let place = framing::place(&framing, size, bars, bounds, window.scale_factor());
            let placed = glide.map_or(place, |glide| glide.toward(place));
            drawn.set(Some(placed));
            let Placed {
                picture: area,
                visible,
            } = placed;
            let mask = ContentMask { bounds: visible };
            window.with_content_mask(Some(mask), |window| match source {
                Source::Image(image) => {
                    if let Err(e) =
                        window.paint_image(area, area, Corners::default(), image, 0, false)
                    {
                        warn!("cannot draw the picture: {e:#}");
                    }
                }
                #[cfg(any(target_os = "linux", target_os = "android", windows))]
                Source::Surface(frame) => window.paint_surface(area, frame),
            });
        },
    )
    .size_full()
}

impl EventEmitter<PlayerEvent> for PlayerView {}

impl Form for PlayerView {
    type Typed = Typed;

    fn type_value(&mut self, typed: Typed, window: &mut Window, cx: &mut Context<Self>) {
        let current = match typed {
            Typed::Speed => speed_name(self.speed),
            Typed::AudioDelay => {
                player_options::delay_text(self.player.as_ref().map_or(0.0, Player::audio_delay))
            }
            Typed::Color(field) => field.text(&self.settings.read(cx).data().picture),
            Typed::Subtitles(value) => {
                let timing = self.player.as_ref().map(Player::subtitle_timing);
                let settings = &self.settings.read(cx).data().subtitles;
                value.text(settings, timing.unwrap_or_default())
            }
        };
        self.typed = typed;
        self.field.update(cx, |field, cx| {
            field.set_text(current, cx);
            field.focus(window, cx);
        });
        cx.notify();
    }

    fn choose(&mut self, items: Vec<Item>, at: Origin, cx: &mut Context<Self>) {
        cx.emit(PlayerEvent::Choose { items, at });
    }
}

impl Drags for PlayerView {
    type Slider = Slider;

    fn dragged(&self) -> Option<Slider> {
        self.dragged
    }

    fn start_drag(&mut self, slider: Slider, to: f32, window: &mut Window, cx: &mut Context<Self>) {
        if slider == Slider::Timeline {
            let resume = self.is_playing();
            let Some(player) = &mut self.player else {
                return;
            };
            if player.info().duration.is_none() {
                return;
            }
            // No bits of sound while looking for a scene.
            player.pause();
            self.scrub = Some(Scrub {
                target: f64::NAN,
                asked: f64::NAN,
                resume,
            });
        }
        self.stop_typing(window, cx);
        self.dragged = Some(slider);
        self.drag_to(to, window, cx);
    }

    fn drag_to(&mut self, to: f32, window: &mut Window, cx: &mut Context<Self>) {
        match self.dragged {
            Some(Slider::Volume) => {
                self.set_volume(to * self.max_volume(cx), false, window, cx);
            }
            Some(Slider::Speed) => {
                self.speed = speed_at(to); // applied once released
                cx.notify();
            }
            // Applied once released: each change cuts the sound.
            Some(Slider::AudioDelay) => {
                self.audio_delay = Some(player_options::delay_at(to));
                cx.notify();
            }
            Some(Slider::Color(field)) => self.set_color(field, field.at(to), cx),
            Some(Slider::Subtitles(slider)) => self.edit_subtitles(slider.at(to), window, cx),
            Some(Slider::Timeline) => {
                let duration = self.player.as_ref().and_then(|p| p.info().duration);
                if let (Some(scrub), Some(duration)) = (&mut self.scrub, duration) {
                    scrub.target = f64::from(to) * duration;
                    self.show_bars(window, cx);
                    self.tick(window, cx);
                    cx.notify();
                }
            }
            None => {}
        }
    }

    fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragged.take() == Some(Slider::Speed) {
            self.set_speed(self.speed, window, cx);
        }
        if let Some(delay) = self.audio_delay.take() {
            self.set_audio_delay(delay, window, cx);
        }
        if let Some(scrub) = self.scrub.take() {
            self.command(window, cx, |player| {
                if scrub.asked != scrub.target {
                    player.seek(scrub.target);
                }
                if scrub.resume && player.state() != State::Ended {
                    player.play();
                }
            });
        }
        self.show_bars(window, cx);
        cx.notify();
    }
}

impl PlayerView {
    fn render_main(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let settings = self.settings(cx);
        self.drawing
            .update(settings.visualizer, self.player.as_ref());
        if settings.visualizer != Visualizer::Disabled && self.is_playing() {
            window.request_animation_frame();
        }

        let note = match (&self.message, &self.player) {
            (Some(message), _) => Some((message.clone(), theme::DANGER)),
            (None, _) if self.opening.is_some() => None,
            // About to open: its file is being looked for.
            (None, None) if self.can_resume => None,
            (None, None) => Some((tr!("drop-file").into(), theme::INK)),
            // A video has no picture either until its first one is decoded.
            (None, Some(player)) if player.info().video.is_none() => {
                Some((self.title.clone(), theme::INK))
            }
            _ => None,
        };
        let fullscreen = window.is_fullscreen();
        // The bar covers the bottom of the video.
        let raised = if fullscreen {
            player_controls::BAR_OVER_VIDEO * self.bottom_bar(window, cx)
        } else {
            Pixels::ZERO
        };
        let cues = self.player.as_ref().map_or(&[][..], Player::subtitles);
        let looks = &self.settings.read(cx).data().subtitles;
        let panel = self.panel_content(window, cx);
        let notice = self.notice.overlay(px(16.0), window, cx);
        let statistics = self.player.as_ref().filter(|_| settings.statistics);

        div()
            .id("video")
            .relative()
            .size_full()
            // A key, such as the one that enters full screen, keeps the mouse there.
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(|view, over: &bool, _, _| view.over_video = *over))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::clicked))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| view.release(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| view.release(window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_, _, _, cx| cx.emit(PlayerEvent::Menu)),
            )
            .on_scroll(cx.listener(Self::scrolled))
            .child(
                div()
                    .absolute()
                    // As high as the library and the lists beside it.
                    .top_0()
                    .bottom_0()
                    .left(if fullscreen { Pixels::ZERO } else { FRAME })
                    .right(if fullscreen { Pixels::ZERO } else { FRAME })
                    .bg(rgb(theme::VIDEO_BACKDROP))
                    .child(video(
                        self.picture.clone().or_else(|| self.cover()),
                        self.chosen.framing,
                        self.black_bars(),
                        self.glide,
                        self.drawn.clone(),
                    )),
            )
            .when(!fullscreen, |area| {
                // Pictures have square corners: this covers them, in the
                // colour of the window around.
                area.child(
                    div()
                        .absolute()
                        .top(-CORNER_COVER)
                        .bottom(-CORNER_COVER)
                        .left(FRAME - CORNER_COVER)
                        .right(FRAME - CORNER_COVER)
                        .border(CORNER_COVER)
                        .rounded(theme::CORNER + CORNER_COVER)
                        .border_color(rgb(theme::SURFACE_200)),
                )
            })
            .children(self.drawing.overlay(settings.visualizer, raised))
            // They wait for the picture to be in place.
            .when(!cues.is_empty() && self.glide.is_none(), |area| {
                let height = window.viewport_size().height;
                area.child(Subtitles::new(cues, looks, height).raised(raised))
            })
            .when_some(note, |area, (note, color)| {
                area.child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_8()
                        .child(motion::appear(
                            "note-appears",
                            div()
                                .px_4()
                                .py_2()
                                .rounded(px(12.0))
                                .bg(rgba(theme::PANEL))
                                .text_color(rgb(color))
                                .child(note),
                        )),
                )
            })
            .children(statistics.map(statistics::overlay))
            .children(notice)
            .when_some(panel, |area, (tab, content)| {
                area.child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .items_end()
                        .justify_end()
                        .p_3()
                        .when(fullscreen, |area| {
                            area.pb(player_controls::BAR_OVER_VIDEO + px(12.0))
                        })
                        .child(div().track_focus(&self.panel_area).tab_group().child(
                            panel::panel(tab, &content, &self.panel_memory, &self.sleep, cx),
                        )),
                )
            })
            .into_any_element()
    }

    /// The video over the whole window, which it moves. Its controls are over
    /// it while the mouse moves there.
    fn render_pip(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        // Kept with Shift, to leave no bar around the video.
        window.set_resize_aspect_ratio(self.aspect());
        let shows_controls = self.bars_visible && window.is_window_hovered();
        let shown = self.bar.follow(shows_controls, window, cx);
        // Below the button in the same corner.
        let top = px(16.0) + px(36.0) * shown;
        let notice = self.notice.overlay(top, window, cx);
        let status = self.status(cx);
        let marks = self.cue_marks(cx);
        let controls = (shown > 0.0)
            .then(|| player_controls::pip_controls(&status, marks, window, cx).opacity(shown));
        let cues = self.player.as_ref().map_or(&[][..], Player::subtitles);
        let looks = &self.settings.read(cx).data().subtitles;
        let height = window.viewport_size().height;
        // Above the bar that covers the bottom of the video.
        let raised = player_controls::BAR_OVER_VIDEO * shown;
        let subtitles =
            (!cues.is_empty()).then(|| Subtitles::new(cues, looks, height).raised(raised));
        div()
            .id("video")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(theme::VIDEO_BACKDROP))
            // A key, such as the one that enters full screen, keeps the mouse there.
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(|view, over: &bool, _, _| view.over_video = *over))
            .map(|video| {
                let view = cx.entity().downgrade();
                self.grab.moves_window(video, move |cx| {
                    let _ = view.update(cx, |view, _| view.forget_press());
                })
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| view.press(false, window, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| view.release(window, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| view.release(window, cx)),
            )
            // Where the system offers to keep it above the others, on Wayland.
            .on_mouse_down(MouseButton::Right, |event, window, _| {
                window.show_window_menu(event.position);
            })
            .on_scroll(cx.listener(Self::scrolled))
            .child(video(
                self.picture.clone(),
                self.chosen.framing,
                self.black_bars(),
                None,
                self.drawn.clone(),
            ))
            .children(subtitles)
            .children(notice)
            .children(controls)
            .into_any_element()
    }

    /// How much was played of what the card shows, from 0 to 1.
    fn done(&self, cx: &App) -> Option<f32> {
        match self.can_resume {
            true => self.offered_done,
            false => self.status(cx).done(),
        }
    }

    /// What [`Self::cover`] shows, with its size.
    /// Those written in the pictures of the video, that the framing can leave out.
    fn black_bars(&self) -> Option<Bars> {
        self.player.as_ref().and_then(Player::black_bars)
    }

    fn cover(&self) -> Option<Picture> {
        let image = self.cover.clone()?;
        let size = image.size(0);
        Some(Picture {
            size: Size::new(size.width.0 as f32, size.height.0 as f32),
            source: Source::Image(image),
        })
    }

    /// The frame of the card of [`Placement::Mini`] around `picture`, with how far
    /// the media is and its name.
    fn mini_card(&self, picture: Div, cx: &App) -> Div {
        let (name, color) = match &self.message {
            Some(message) => (message.clone(), theme::DANGER),
            None => (self.title.clone(), theme::INK),
        };
        let about = div()
            .flex()
            .flex_col()
            .gap(FRAME)
            .child(controls::progress(self.done(cx)).h(px(6.0)))
            .child(div().px_1().truncate().text_color(rgb(color)).child(name))
            .when_some(self.folder.clone(), |about, folder| {
                about.child(
                    div()
                        .px_1()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(glyph(icon!("folder"), theme::MUTED))
                        .child(div().min_w_0().truncate().child(folder)),
                )
            });
        div()
            .w(MINI_WIDTH)
            .p(FRAME)
            .flex()
            .flex_col()
            .gap(FRAME)
            .rounded(px(12.0))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::SURFACE_200))
            .text_sm()
            .child(
                picture
                    .relative()
                    .w_full()
                    .h(mini_picture_height())
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(theme::VIDEO_BACKDROP)),
            )
            .child(about)
    }

    /// The video, how far it is, and its name. A click goes back to it.
    fn render_mini(&self, cx: &mut Context<Self>) -> AnyElement {
        let height = mini_picture_height();
        let cues = self.player.as_ref().map_or(&[][..], Player::subtitles);
        let looks = &self.settings.read(cx).data().subtitles;
        let picture = div()
            .map(|area| match self.picture.clone().or_else(|| self.cover()) {
                Some(picture) => {
                    let framing = Framing {
                        zoom: Zoom::Fit,
                        ..self.chosen.framing
                    };
                    let bars = self.black_bars();
                    let video = video(Some(picture), framing, bars, self.glide, self.drawn.clone());
                    // On its way, it comes from outside the card, over the rest.
                    match self.glide {
                        Some(_) => area.child(deferred(video)),
                        None => area.child(video),
                    }
                }
                None => area.child(glyph(icon!("music"), theme::MUTED).size(px(40.0))),
            })
            // They wait for the picture to be in place.
            .when(!cues.is_empty() && self.glide.is_none(), |area| {
                area.child(Subtitles::new(cues, looks, height).scaled(MINI_SUBTITLES))
            })
            .child(
                div()
                    .id("close-corner") // only what has an id fades
                    .absolute()
                    .top_1()
                    .right_1()
                    .rounded(px(6.0))
                    .bg(rgba(theme::PANEL))
                    .opacity(0.0)
                    .group_hover("mini", |style| style.opacity(1.0))
                    .child(
                        div()
                            .id("close-media")
                            .child(glyph(icon!("close"), theme::INK))
                            .on_click(cx.listener(|view, _, window, cx| {
                                cx.stop_propagation();
                                view.close(window, cx);
                            })),
                    ),
            );
        self.mini_card(picture, cx)
            .id("mini")
            .group("mini")
            .occlude()
            .cursor_pointer()
            .on_click(cx.listener(|_, _, _, cx| cx.emit(PlayerEvent::Expand)))
            // Fades in under the picture, which glides into it.
            .map(|card| motion::appear("mini-appears", card))
            .into_any_element()
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.glide = self.glide.and_then(|glide| glide.follow(window, cx));
        match self.placement {
            Placement::Main => self.render_main(window, cx),
            Placement::Mini => self.render_mini(cx),
            Placement::Pip => self.render_pip(window, cx),
        }
    }
}
