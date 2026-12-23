//! The player: shows the video and turns clicks and keys into commands.

use std::cell::Cell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use engine::subtitles::{self as engine_subtitles, SubtitleFile, Timing, TrackId};
use engine::{Chapter, HwMode, Look, Options, Player, State, VideoFrame};
use gpui::{
    AnyElement, App, AppContext as _, ContentMask, Context, Corners, Entity, EventEmitter,
    ImageFrame, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Point, Render, RenderImage, ScrollDelta,
    ScrollEvent, SharedString, Size, StatefulInteractiveElement as _, Styled as _, Subscription,
    Task, Window, canvas, div, prelude::FluentBuilder as _, px, rgb, rgba, size,
};
use log::{error, info, warn};
use opensubtitles::FileId;

use crate::audio_options::AudioOptions;
use crate::awake::Awake;
use crate::choices::{AudioChoice, Chosen, SubtitleChoice};
use crate::controls::{self, Drags, Slider, Status, glyph};
use crate::dialog::{self, Wanted};
use crate::framing::{Framing, FramingChange, Placed, Zoom};
use crate::icons::icon;
use crate::menu::Item;
use crate::motion::{self, Glide, Presence};
use crate::on_screen;
use crate::online_subtitles::{self, Answer, Online, Request, Rows};
use crate::options::{self, Form, Typed, Typing};
use crate::panel::{self, Content, SettingsTab, Tab, TracksTab};
use crate::playback::{Playback, Sleep, SleepTimer, parse_speed, speed_at, speed_name};
use crate::preferences::Page;
use crate::settings::{PlaybackSettings, Settings, Visualizer, Wheel};
use crate::shell::Command;
use crate::store::{self, Store};
use crate::subtitle_options::{Edit, SubtitleOptions};
use crate::subtitles::Subtitles;
use crate::text_field::{FieldEvent, TextField};
use crate::track_choice::{self, DefaultSubtitles};
use crate::tracks::{Selection, Tracks};
use crate::video_options::{ColorField, VideoOptions};
use crate::visualizer::Drawing;
use crate::{layout, statistics};

/// How far playback goes, in seconds, before its position is sent again.
const REPORT_EVERY: f64 = 5.0;
/// How long after the last change of its look a cover is drawn again, which cuts
/// the sound.
const SETTLED_AFTER: Duration = Duration::from_millis(300);
/// How many pixels of a touchpad are worth one notch.
const WHEEL_PIXELS: f32 = 40.0;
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
    #[cfg(any(target_os = "linux", target_os = "android"))]
    Surface(Arc<crate::surface::Frame>),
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
    /// Playback moved on: sent from time to time, and when it stops.
    Progress(Position),
    /// The user chose something for this media only: all that is now chosen.
    Chosen {
        media: PathBuf,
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
    /// The user chooses one of those, in a menu with its corner there.
    Choose {
        items: Vec<Item>,
        at: Point<Pixels>,
    },
    /// The user is done typing: keys are shortcuts again.
    Typed,
    /// The user wants the settings that are not in the panel.
    MoreSettings(Page),
    /// The user wants to sign in to OpenSubtitles, or out.
    SignIn,
}

/// How far a media was played, in seconds.
#[derive(Debug, Clone)]
pub struct Position {
    pub media: PathBuf,
    pub position: f64,
    pub duration: f64,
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
    /// Without a media, the title is that of what the user may resume.
    can_resume: bool,
    /// The picture of what the user may resume, from the library.
    cover: Option<Arc<RenderImage>>,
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
    /// How many times the subtitle files were looked for again, to show it.
    subtitle_refreshes: usize,
    /// Subtitles looked for on the internet, while the panel shows them.
    online: Option<Online>,
    /// How many more subtitles can be downloaded today, once it is known.
    downloads_left: Option<u32>,
    /// What the panel over the video shows, if it is open.
    panel_open: Option<Tab>,
    panel_memory: panel::Memory,
    /// An error to show, until the next click or key.
    message: Option<SharedString>,
    volume: f32,
    muted: bool,
    settings: Entity<Store<Settings>>,
    /// Of every media until the user changes it.
    speed: f64,
    /// Shown while the user types a value.
    field: Entity<TextField>,
    _events: [Subscription; 3],
    /// The last one typed: see [`Self::typing`].
    typed: Typed,
    sleep: Option<Sleep>,
    /// Of the sound.
    drawing: Drawing,

    /// Wakes up for the next picture.
    timer: Option<Task<()>>,
    /// The end or an error was already handled.
    stopped: bool,
    awake: Option<Awake>,
    /// Position last displayed, in quarters of seconds: without video, only
    /// this makes the window change.
    shown_quarter: i64,
    /// The last one sent with [`PlayerEvent::Progress`].
    reported: f64,

    bars_visible: bool,
    /// How much of the bottom bar is over the video, in full screen.
    bar: Presence,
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
    /// The mouse is over the video, and not over something that covers it.
    over_video: bool,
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
        let field = cx.new(|cx| TextField::new("", cx));
        let events = [
            cx.subscribe_in(&field, window, Self::value_typed),
            cx.observe_in(&settings, window, |view, _, window, cx| {
                view.settings_changed(window, cx);
            }),
            cx.observe_window_bounds(window, Self::bounds_changed),
        ];
        Self {
            speed: settings.read(cx).data().playback.speed,
            settings,
            field,
            _events: events,
            typed: Typed::Speed,
            sleep: None,
            drawing: Drawing::default(),
            placement: Placement::Main,
            player: None,
            media: None,
            can_resume: false,
            cover: None,
            offered_done: None,
            covering: None,
            title: crate::NAME.into(),
            folder: None,
            picture: None,
            chosen: Chosen::default(),
            outdated: None,
            opening: None,
            reading: Vec::new(),
            subtitle_refreshes: 0,
            online: None,
            downloads_left: None,
            panel_open: None,
            panel_memory: panel::Memory::default(),
            message: None,
            volume: 1.0,
            muted: false,
            timer: None,
            stopped: false,
            awake: None,
            shown_quarter: 0,
            reported: 0.0,
            bars_visible: true,
            bar: Presence::new(true),
            drawn: Rc::default(),
            glide: None,
            was_fullscreen: window.is_fullscreen(),
            content_origin: on_screen::content_origin(window, cx),
            hides_ui: false,
            over_video: false,
            hide: None,
            mouse: Point::default(),
            dragged: None,
            audio_delay: None,
            scrub: None,
        }
    }

    pub fn media(&self) -> Option<&Path> {
        self.media.as_deref()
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
            media: self.media.clone()?,
            position: player.position(Instant::now()),
            duration: player.info().duration?,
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

    /// Without a media, offers to play `path`, of which `done` was played
    /// (from 0 to 1): [`PlayerEvent::Resume`] follows if the user accepts.
    pub fn offer(&mut self, path: &Path, done: Option<f32>, cx: &mut Context<Self>) {
        if self.player.is_none() && self.opening.is_none() {
            self.can_resume = true;
            self.offered_done = done;
            self.set_names(path);
            self.drop_cover(cx);
            let path = path.to_owned();
            let reading = cx.background_spawn(async move { crate::library::thumbnail(&path) });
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

    pub fn set_placement(&mut self, placement: Placement, cx: &mut Context<Self>) {
        // From one window to another, the picture would come from elsewhere.
        let same_window = ![placement, self.placement].contains(&Placement::Pip);
        if placement != self.placement && self.picture.is_some() && same_window {
            self.glide = self.drawn.get().map(Glide::new);
        }
        self.placement = placement;
        match placement {
            Placement::Main => {}
            Placement::Mini | Placement::Pip => {
                self.panel_open = None;
                self.hides_ui = false;
            }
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
        self.was_fullscreen = fullscreen;
        self.content_origin = origin;
    }

    /// The width of the video divided by its height. `None` without a picture.
    pub fn aspect(&self) -> Option<f32> {
        let size = self.picture.as_ref()?.size;
        (size.height > 0.0).then(|| size.width / size.height)
    }

    /// Goes on in `window`, where it is now shown: what waited in another one
    /// would never happen.
    pub fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._events = [
            cx.subscribe_in(&self.field, window, Self::value_typed),
            cx.observe_in(&self.settings, window, |view, _, window, cx| {
                view.settings_changed(window, cx);
            }),
            cx.observe_window_bounds(window, Self::bounds_changed),
        ];
        self.drawn.set(None); // in another window
        self.was_fullscreen = window.is_fullscreen();
        self.content_origin = on_screen::content_origin(window, cx);
        if let Some(sleep) = &mut self.sleep
            && let Some(duration) = sleep.timer.duration()
        {
            let left = duration.saturating_sub(sleep.started.elapsed());
            sleep._task = Some(Self::sleep_after(left, window, cx));
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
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
        *self = Self {
            placement: self.placement,
            volume: self.volume,
            muted: self.muted,
            speed: self.speed,
            sleep: self.sleep.take(),
            panel_memory: self.panel_memory.clone(),
            ..Self::new(self.settings.clone(), window, cx)
        };
        window.set_window_title(crate::NAME);
        cx.emit(PlayerEvent::MediaChanged);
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
        self.message = None;
        self.can_resume = false;
        self.drop_cover(cx);
        let hw = match self.settings.read(cx).data().video.hardware {
            true => HwMode::Auto,
            false => HwMode::Disabled,
        };
        let opening = cx.background_spawn({
            let path = path.clone();
            async move {
                let options = Options {
                    hw,
                    gpu_pictures: true,
                    ..Options::default()
                };
                Player::open_with(&path, options)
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
                        view.start(player, &path, chosen, window, cx);
                    }
                    Err(e) => {
                        error!("cannot open {}: {e}", path.display());
                        view.message = Some(e.to_string().into());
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
        path: &Path,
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
        let media = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        self.online = Some(Online::new(Request::guess(&media)));
        self.choose_subtitles(&media, window, cx);
        self.set_names(&media);
        self.media = Some(media);
        cx.emit(PlayerEvent::MediaChanged);
        window.set_window_title(&format!("{} - {}", self.title, crate::NAME));
        self.show_bars(window, cx);
        self.tick(window, cx);
    }

    /// Shows the subtitles that were chosen for `media`, or those in the language
    /// that the user wants, if there are some. Lists the files that go with it.
    fn choose_subtitles(&mut self, media: &Path, window: &mut Window, cx: &mut Context<Self>) {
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
                Some(SubtitleChoice::File(path)) => wanted_file = Some(path.clone()),
                None => {}
            }
        }
        if !load_files && wanted_file.is_none() {
            return;
        }
        let before = self.player.as_ref().and_then(Player::subtitle_track);
        let media = media.to_owned();
        let files = cx.background_spawn({
            let (media, wanted_file) = (media.clone(), wanted_file.clone());
            async move {
                let open = |path: PathBuf| {
                    SubtitleFile::open(&path)
                        .inspect_err(|e| warn!("ignoring subtitles: {e}"))
                        .ok()
                };
                let mut found = match load_files {
                    true => engine_subtitles::beside(&media),
                    false => Vec::new(),
                };
                // The user may have found it anywhere.
                found.extend(wanted_file.filter(|file| !found.contains(file)));
                found.into_iter().filter_map(open).collect::<Vec<_>>()
            }
        });
        self.reading
            .push(cx.spawn_in(window, async move |view, cx| {
                let files = files.await;
                let _ = view.update(cx, |view, cx| {
                    if let Some(player) = &mut view.player {
                        let (mut chosen, mut in_language) = (None, Vec::new());
                        for file in files {
                            let is_chosen = wanted_file.as_deref() == Some(file.path());
                            let rank = track_choice::file_rank(file.path(), &media, &wanted);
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

    /// Reads a subtitle file and shows it.
    pub fn open_subtitles(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let path = crate::library::absolute(&path); // to find it again next time
        if let Some(track) = self.file_track(&path) {
            self.select_subtitles(Some(track), window, cx);
            return;
        }
        let file = cx.background_spawn(async move { SubtitleFile::open(path) });
        self.reading
            .push(cx.spawn_in(window, async move |view, cx| {
                let result = file.await;
                let _ = view.update_in(cx, |view, window, cx| match result {
                    Ok(file) => {
                        // It may have been opened twice meanwhile.
                        let track = match view.file_track(file.path()) {
                            Some(track) => Some(track),
                            None => (view.player.as_mut()).map(|player| player.add_subtitles(file)),
                        };
                        view.select_subtitles(track, window, cx);
                    }
                    Err(e) => {
                        error!("{e}");
                        view.message = Some(e.to_string().into());
                        cx.notify();
                    }
                });
            }));
    }

    /// The track of the subtitles of this file, if it is one.
    fn file_track(&self, path: &Path) -> Option<TrackId> {
        let player = self.player.as_ref()?;
        let mut tracks = player.subtitle_tracks();
        let track = tracks.find(|track| match &track.origin {
            engine_subtitles::Origin::File(file) => file == path,
            engine_subtitles::Origin::Embedded(_) => false,
        });
        track.map(|track| track.id)
    }

    /// Looks again for the subtitle files that go with the media, and lists
    /// those that are not yet. The others are left as they are.
    pub fn refresh_subtitles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(media), Some(player)) = (self.media.clone(), &self.player) else {
            return;
        };
        let known: Vec<PathBuf> = (player.subtitle_tracks())
            .filter_map(|track| match &track.origin {
                engine_subtitles::Origin::File(path) => Some(path.clone()),
                engine_subtitles::Origin::Embedded(_) => None,
            })
            .collect();
        let files = cx.background_spawn(async move {
            let found = engine_subtitles::beside(&media);
            (found.into_iter())
                .filter(|path| !known.contains(path))
                .filter_map(|path| {
                    SubtitleFile::open(&path)
                        .inspect_err(|e| warn!("ignoring subtitles: {e}"))
                        .ok()
                })
                .collect::<Vec<_>>()
        });
        self.reading
            .push(cx.spawn_in(window, async move |view, cx| {
                let files = files.await;
                let _ = view.update(cx, |view, cx| {
                    if let Some(player) = &mut view.player {
                        for file in files {
                            player.add_subtitles(file);
                        }
                        view.subtitle_refreshes += 1;
                        cx.notify();
                    }
                });
            }));
    }

    /// Looks for subtitles of the media on the internet, as the request says.
    /// The answer is shown below the tracks.
    pub fn search_subtitles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(online), Some(media)) = (&mut self.online, self.media.clone()) else {
            return;
        };
        let request = online.request.clone();
        let languages = (self.settings.read(cx).data().subtitles.search_languages).clone();
        let found = cx.background_spawn(async move {
            let found = online_subtitles::search(&media, &request, &languages);
            // Free, unlike a download: shown below the results.
            let left = online_subtitles::account::remaining()
                .inspect_err(|e| log::warn!("{e}"))
                .ok()
                .flatten();
            (found, left)
        });
        online.answer = Some(Answer::Pending);
        online.failure = None;
        online.searching = Some(cx.spawn_in(window, async move |view, cx| {
            let (result, left) = found.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.panel_memory.online_anchor().scroll_to(window, cx);
                view.downloads_left = left.or(view.downloads_left);
                if let Some(online) = &mut view.online {
                    online.answer = Some(match result {
                        Ok(found) => Answer::Found(found.into()),
                        Err(message) => Answer::Failed(message),
                    });
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    /// What can be done with a track read from a file, in a menu at `at`.
    pub fn show_track_menu(&mut self, track: TrackId, at: Point<Pixels>, cx: &mut Context<Self>) {
        let items = vec![Item::new("Move to Trash", Command::TrashSubtitles(track))];
        cx.emit(PlayerEvent::Choose { items, at });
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
        self.choose(cx, |chosen| chosen.forget_download(path));
        cx.notify();
    }

    pub fn sign_in(&mut self, cx: &mut Context<Self>) {
        cx.emit(PlayerEvent::SignIn);
    }

    /// Shows the request to be changed, and scrolls to it, or hides it.
    pub fn toggle_request_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change_request(cx, |online| online.edits = !online.edits);
        if self.online.as_ref().is_some_and(|online| online.edits) {
            self.panel_memory.online_anchor().scroll_to(window, cx);
        }
    }

    /// Asks for subtitles made for this very file too, or not.
    pub fn toggle_search_by_hash(&mut self, cx: &mut Context<Self>) {
        self.change_request(cx, |online| {
            online.request.by_hash = !online.request.by_hash
        });
    }

    fn change_request(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Online)) {
        if let Some(online) = &mut self.online {
            change(online);
            cx.notify();
        }
    }

    /// Downloads subtitles found on the internet, then shows them.
    pub fn download_subtitles(
        &mut self,
        file: FileId,
        language: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let known = self.chosen.downloaded(file).map(Path::to_owned);
        // Already a track: nothing to download, nor to read.
        if let Some(track) = known.as_deref().and_then(|path| self.file_track(path)) {
            self.select_subtitles(Some(track), window, cx);
            return;
        }
        let (Some(online), Some(media)) = (&mut self.online, self.media.clone()) else {
            return;
        };
        if online.downloading.is_some() {
            return;
        }
        let downloaded = cx.background_spawn(async move {
            online_subtitles::download(file, language.as_deref(), &media, known)
        });
        online.downloading = Some(file);
        online.failure = None;
        online.download = Some(cx.spawn_in(window, async move |view, cx| {
            let result = downloaded.await;
            let _ = view.update_in(cx, |view, window, cx| match result {
                Ok((path, left)) => {
                    view.downloads_left = left.or(view.downloads_left);
                    if let Some(online) = &mut view.online {
                        online.downloading = None;
                    }
                    view.choose(cx, |chosen| chosen.remember_download(file, path.clone()));
                    view.open_subtitles(path, window, cx);
                    cx.notify();
                }
                Err(message) => {
                    if let Some(online) = &mut view.online {
                        online.downloading = None;
                        online.failure = Some(message);
                    }
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub fn audio(&self) -> Tracks {
        Tracks::audio(self.player.as_ref())
    }

    pub fn subtitles(&self) -> Tracks {
        Tracks::subtitles(self.player.as_ref(), self.subtitle_refreshes, None)
    }

    /// What the panel shows, if it is open.
    fn panel_content(&self, window: &Window, cx: &App) -> Option<(Tab, Content)> {
        let player = self.player.as_ref();
        let tab = self.panel_open?;
        let content = match tab {
            Tab::Settings(SettingsTab::Playback) => Content::Playback(Playback {
                settings: self.settings(cx),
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
            Tab::Tracks(TracksTab::Audio) => Content::Tracks(self.audio()),
            Tab::Tracks(TracksTab::Subtitles) => {
                let typing = self.typing(window, cx);
                let downloaded = self
                    .chosen
                    .downloaded
                    .iter()
                    .map(|known| known.file)
                    .collect();
                let settings = &self.settings.read(cx).data().subtitles;
                let online = (self.online.as_ref()).map(|online| {
                    Box::new(Rows::new(
                        online,
                        settings,
                        downloaded,
                        self.downloads_left,
                        typing,
                        self.panel_memory.online_anchor(),
                    ))
                });
                Content::Tracks(Tracks::subtitles(player, self.subtitle_refreshes, online))
            }
        };
        Some((tab, content))
    }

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
        if let Some(media) = &self.media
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
        }
        self.panel_open = tab;
        self.stop_typing(window, cx);
        self.show_bars(window, cx);
        cx.notify();
    }

    /// Replaces the picture on screen, and frees the memory of the old one.
    fn show_picture(
        &mut self,
        picture: Option<Picture>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = std::mem::replace(&mut self.picture, picture) {
            match old.source {
                Source::Image(image) => cx.drop_image(image, Some(window)),
                #[cfg(any(target_os = "linux", target_os = "android"))]
                Source::Surface(_) => {} // GPUI knows when it is done with it
            }
        }
    }

    /// Makes a frame ready to be drawn. `None` if that is not possible.
    fn picture(
        &mut self,
        frame: VideoFrame,
        // Only GPU surfaces, which exist on Linux and Android, are drawn through it.
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "android")),
            expect(unused_variables)
        )]
        window: &Window,
    ) -> Option<Picture> {
        let (width, height) = (frame.width, frame.height);
        // Typed here: elsewhere, no arm gives the error type.
        let pixels: engine::Result<Vec<u8>> = match frame.picture {
            engine::Picture::Pixels(pixels) => Ok(pixels),
            #[cfg(any(target_os = "linux", target_os = "android"))]
            engine::Picture::Surface(surface) => {
                match crate::surface::share(&surface) {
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
                #[cfg(target_os = "linux")]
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
        let keep_screen_on = settings.video.keep_screen_on;
        if marks_cues {
            player.load_all_cues();
        }

        let poll = player.poll(now);
        let (changed, mut deadline, ended) = (poll.changed, poll.next_deadline, poll.ended);
        if poll.subtitles_changed || poll.cues_changed && marks_cues {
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
                    let timer = self.sleep.as_ref().map(|sleep| sleep.timer);
                    if timer == Some(SleepTimer::EndOfMedia) {
                        self.sleep = None;
                    } else {
                        cx.emit(PlayerEvent::Ended);
                    }
                }
            }
            self.show_bars(window, cx);
        }
        self.stopped = ended;

        if !(has_video && keep_screen_on && self.is_playing()) {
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

    fn max_volume(&self, cx: &App) -> f32 {
        self.settings.read(cx).data().audio.max_volume as f32 / 100.0
    }

    /// Lets the user choose a subtitle file.
    pub fn ask_subtitles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choice = dialog::ask(Wanted::File, cx);
        cx.spawn_in(window, async move |view, cx| {
            let result = choice.await;
            let _ = view.update_in(cx, |view, window, cx| match result {
                Ok(Some(path)) => view.open_subtitles(path, window, cx),
                Ok(None) => {}
                Err(message) => view.show_error(message, cx),
            });
        })
        .detach();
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
        change: impl FnOnce(&mut PlaybackSettings),
    ) {
        store::update(&self.settings, cx, |settings| {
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
        store::update(&self.settings, cx, |settings| tab.reset(settings));
        match tab {
            SettingsTab::Playback => {
                self.set_sleep_timer(None, window, cx);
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

    /// Also applies to the next media.
    fn set_speed(&mut self, speed: f64, window: &mut Window, cx: &mut Context<Self>) {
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
            store::update(&self.settings, cx, |settings| settings.picture = changed);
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
                    store::update(&self.settings, cx, |settings| settings.subtitles = changed);
                    cx.notify();
                }
            }
        }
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
                    Typed::Online(field) => {
                        let text = text.to_owned();
                        self.change_request(cx, |online| online.request.set(field, &text));
                    }
                }
            }
            FieldEvent::Cancelled => {}
        }
        self.stop_typing(window, cx);
    }

    /// `None` cancels the current one.
    pub fn set_sleep_timer(
        &mut self,
        timer: Option<SleepTimer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sleep = timer.map(|timer| Sleep {
            timer,
            started: Instant::now(),
            _task: (timer.duration()).map(|duration| Self::sleep_after(duration, window, cx)),
        });
        cx.notify();
    }

    fn sleep_after(duration: Duration, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(duration).await;
            let _ = view.update_in(cx, |view, window, cx| view.sleep(window, cx));
        })
    }

    fn sleep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        info!("the sleep timer pauses playback");
        self.sleep = None;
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

    fn hide_bars(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_picture = self.picture.is_some();
        // GPUI believes the mouse is in the top left corner until it enters.
        let elsewhere = !self.over_video && window.is_window_hovered();
        let busy = elsewhere || self.panel_open.is_some() || self.dragged.is_some();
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
            self.show_bars(window, cx);
        }
    }

    fn clicked(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.message.take().is_some() || self.panel_open.take().is_some() {
            cx.notify();
            return;
        }
        let controls = self.settings.read(cx).data().controls;
        // Two clicks are first seen as one: the second one undoes it.
        if controls.click_plays && event.click_count <= 2 {
            self.toggle_play(window, cx);
        }
        if controls.double_click_fullscreen && event.click_count == 2 {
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
            Wheel::Volume => {
                let step = settings.audio.volume_step as f32 / 100.0;
                self.set_volume(self.volume + notches * step, false, window, cx);
            }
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
        let [short, long] = [controls.short_skip, controls.long_skip].map(f64::from);
        match event.keystroke.key.as_str() {
            "left" => self.seek_by(-short, window, cx),
            "right" => self.seek_by(short, window, cx),
            "down" => self.seek_by(-long, window, cx),
            "up" => self.seek_by(long, window, cx),
            "home" => self.command(window, cx, |player| player.seek(0.0)),
            _ if event.is_held => {}
            "space" => self.toggle_play(window, cx),
            "m" => self.toggle_mute(window, cx),
            "f" => window.toggle_fullscreen(),
            "escape" if self.panel_open.is_some() && !had_message => {
                self.show_panel(None, window, cx);
            }
            "escape" if window.is_fullscreen() && !had_message => window.toggle_fullscreen(),
            "escape" if self.hides_ui && !had_message => self.toggle_ui(window, cx),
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
            volume: self.volume,
            max_volume: self.max_volume(cx),
            muted: self.muted,
            panel_open: self.panel_open,
            settings_tab: self.panel_memory.settings,
        }
    }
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
            let place = framing.place(size, bounds, window.scale_factor());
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
                #[cfg(any(target_os = "linux", target_os = "android"))]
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
                options::delay_text(self.player.as_ref().map_or(0.0, Player::audio_delay))
            }
            Typed::Color(field) => field.text(&self.settings.read(cx).data().picture),
            Typed::Subtitles(value) => {
                let timing = self.player.as_ref().map(Player::subtitle_timing);
                let settings = &self.settings.read(cx).data().subtitles;
                value.text(settings, timing.unwrap_or_default())
            }
            Typed::Online(field) => (self.online.as_ref())
                .map(|online| online.request.text(field))
                .unwrap_or_default(),
        };
        self.typed = typed;
        self.field.update(cx, |field, cx| {
            field.set_text(current, cx);
            field.focus(window, cx);
        });
        cx.notify();
    }

    fn choose(&mut self, items: Vec<Item>, at: Point<Pixels>, cx: &mut Context<Self>) {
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
                self.audio_delay = Some(options::delay_at(to));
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
            (None, None) => Some(("Drop a file here, or press Ctrl+O".into(), theme::INK)),
            (None, Some(_)) if self.picture.is_none() => Some((self.title.clone(), theme::INK)),
            _ => None,
        };
        let fullscreen = window.is_fullscreen();
        // The bar covers the bottom of the video.
        let raised = if fullscreen {
            controls::BAR_OVER_VIDEO * self.bottom_bar(window, cx)
        } else {
            Pixels::ZERO
        };
        let cues = self.player.as_ref().map_or(&[][..], Player::subtitles);
        let looks = &self.settings.read(cx).data().subtitles;
        let panel = self.panel_content(window, cx);
        let statistics = self.player.as_ref().filter(|_| settings.statistics);

        div()
            .id("video")
            .relative()
            .size_full()
            .on_hover(cx.listener(|view, over: &bool, _, _| view.over_video = *over))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::clicked))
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
                    .bg(rgb(theme::SURFACE_100))
                    .child(video(
                        self.picture.clone(),
                        self.chosen.framing,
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
                            area.pb(controls::BAR_OVER_VIDEO + px(12.0))
                        })
                        .child(panel::panel(
                            tab,
                            &content,
                            &self.panel_memory,
                            self.sleep.as_ref(),
                            cx,
                        )),
                )
            })
            .into_any_element()
    }

    /// The video over the whole window, which it moves. Its controls are over
    /// it while the mouse moves there.
    fn render_pip(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let shows_controls = self.bars_visible && window.is_window_hovered();
        let status = self.status(cx);
        let marks = self.cue_marks(cx);
        let controls = shows_controls.then(|| controls::pip_controls(&status, marks, window, cx));
        let cues = self.player.as_ref().map_or(&[][..], Player::subtitles);
        let looks = &self.settings.read(cx).data().subtitles;
        let height = window.viewport_size().height;
        // Above the bar that covers the bottom of the video.
        let raised = match shows_controls {
            true => controls::BAR_OVER_VIDEO,
            false => Pixels::ZERO,
        };
        let subtitles =
            (!cues.is_empty()).then(|| Subtitles::new(cues, looks, height).raised(raised));
        div()
            .id("video")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(theme::SURFACE_100))
            .on_hover(cx.listener(|view, over: &bool, _, _| view.over_video = *over))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            // Where the system offers to keep it above the others, on Wayland.
            .on_mouse_down(MouseButton::Right, |event, window, _| {
                window.show_window_menu(event.position);
            })
            .on_scroll(cx.listener(Self::scrolled))
            .child(video(
                self.picture.clone(),
                self.chosen.framing,
                None,
                self.drawn.clone(),
            ))
            .children(subtitles)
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
    fn cover(&self) -> Option<Picture> {
        let image = self.cover.clone()?;
        let size = image.size(0);
        Some(Picture {
            size: Size::new(size.width.0 as f32, size.height.0 as f32),
            source: Source::Image(image),
        })
    }

    /// The video, how far it is, and its name. A click goes back to it.
    fn render_mini(&self, cx: &mut Context<Self>) -> AnyElement {
        let (name, color) = match &self.message {
            Some(message) => (message.clone(), theme::DANGER),
            None => (self.title.clone(), theme::INK),
        };
        // Fades in over the picture, which comes from above.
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
        let height = (MINI_WIDTH - FRAME * 2.0) * (9.0 / 16.0);
        let cues = self.player.as_ref().map_or(&[][..], Player::subtitles);
        let looks = &self.settings.read(cx).data().subtitles;
        div()
            .id("mini")
            .group("mini")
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
            .occlude()
            .cursor_pointer()
            .on_click(cx.listener(|_, _, _, cx| cx.emit(PlayerEvent::Expand)))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(height)
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(theme::SURFACE_100))
                    .map(|area| match self.picture.clone().or_else(|| self.cover()) {
                        Some(picture) => {
                            let framing = Framing {
                                zoom: Zoom::Fit,
                                ..self.chosen.framing
                            };
                            area.child(video(
                                Some(picture),
                                framing,
                                self.glide,
                                self.drawn.clone(),
                            ))
                        }
                        None => area.child(glyph(icon!("music"), theme::MUTED).size(px(40.0))),
                    })
                    // They wait for the picture to be in place.
                    .when(!cues.is_empty() && self.glide.is_none(), |area| {
                        area.child(Subtitles::new(cues, looks, height).scaled(MINI_SUBTITLES))
                    })
                    .child(
                        div()
                            .absolute()
                            .top_1()
                            .right_1()
                            .rounded(px(6.0))
                            .bg(rgba(theme::PANEL))
                            .invisible()
                            .group_hover("mini", |style| style.visible())
                            .child(
                                div()
                                    .id("close-media")
                                    .child(glyph(icon!("close"), theme::INK))
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        cx.stop_propagation();
                                        view.close(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(motion::appear("mini-appears", about))
            .into_any_element()
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.glide = self.glide.filter(|glide| !glide.is_over(cx));
        if self.glide.is_some() {
            window.request_animation_frame();
        }
        match self.placement {
            Placement::Main => self.render_main(window, cx),
            Placement::Mini => self.render_mini(cx),
            Placement::Pip => self.render_pip(window, cx),
        }
    }
}
