//! The player: upright, the video in a box at the top with the queue under it; over
//! the whole screen with its controls and gestures; or a bar at the bottom of the
//! library once minimized.

mod controls;
mod level;
mod options;
mod queue;
mod tracks;

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::choices::{AudioChoice, Chosen, SubtitleChoice, TrackFile};
use common::history::{History, Progress};
use common::settings::{Repeat, Settings};
use common::state::State as AppState;
use common::track_choice::{self, DefaultSubtitles};
use engine::subtitles::TrackId;
use engine::{AudioTrackId, Bars, HwMode, Location, Look, Options, Player, State, VideoFrame};
use gpui::{
    App, AppContext as _, AppLifecyclePhase, Axis, Bounds, ContentMask, Context, Corners,
    DispatchPhase, Entity, EventEmitter, HardwareBufferFrame, HitboxBehavior, ImageFrame,
    IntoElement, Pixels, Point, Render, RenderImage, ScrollAnchor, ScrollEvent, ScrollHandle,
    ScrollSource, SharedString, Size, Subscription, Task, TouchDragEvent, TouchPhase, Window,
    canvas, div, point, prelude::*, px, rgb, size,
};
use log::{error, info, warn};
use ui::framing::{self, Framing, Placed};
use ui::library::{Address, RemotePath};
use ui::media_session::{Command, Session};
use ui::menu::Item;
use ui::motion::Presence;
use ui::sharing::Sharing;
use ui::sleep_timer::Sleep;
use ui::store::{self, Store};
use ui::subtitles::Subtitles;
use ui::track_sources::{self, Document, Input, Media as MediaFile, SourcesEvent, TrackSources};
use ui::tracks::Selection;

use crate::gesture::{self, DragKind, Gesture, Hold, Recognizer, Room, Side};
use crate::hint::Hint;
use crate::java;
use crate::swipe::{self, Speed};
use crate::touch::{
    Push, Pushed, Slide, in_system_band, long_press_area, push_area, slide_area, touch_area,
};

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
/// How far down the video must be dragged to shrink, in fraction of the height, unless
/// the finger went back up, or flung it.
const MINIMIZE_AT: f32 = 0.15;
/// How far a finger moves the video for it to swell all it does, as it goes to full
/// screen.
const ZOOM_WAY: Pixels = px(72.0);
/// How far it must let go for the video to go there: the screen turns, or the video
/// glides over the whole upright window.
const ZOOM_AT: Pixels = px(32.0);
/// How far a finger moves the video for it to shrink all it does, as it comes out of
/// full screen sideways. It goes down meanwhile, until `DROP_WAY`.
const SHRINK_WAY: Pixels = px(100.0);
const DROP_WAY: Pixels = px(200.0);
/// How far the shrunk video goes down, at most.
const DROP: Pixels = px(48.0);
/// How far it must let go for the video to go back into its box: the screen turns.
const SHRINK_AT: Pixels = px(56.0);
/// How much bigger the video swells toward full screen, in fraction of its size.
const SWELL: f32 = 0.2;
/// How much smaller it shrinks out of full screen sideways.
const SHRINK: f32 = 0.1;
/// How far the video must be moved from its box toward the whole upright window to go
/// over the whole screen, or back, in fraction of the way.
const GROW_AT: f32 = 0.15;
/// How far up a finger moves the video over the whole upright window for the panel of the
/// tracks under it to be gone.
const PANEL_WAY: Pixels = px(200.0);
/// When, in the time of the way to or from minimized, what the player leaves is gone
/// under black: the queue on the way down, the library on the way up.
const LEFT_GONE: f32 = 0.12;
/// When, in the same time, what it goes to starts to show: soon after `LEFT_GONE`, for
/// a little black between the two.
const REACHED_FROM: f32 = 0.14;
/// When it is all shown, before the video arrives.
const REACHED_SHOWN: f32 = 0.85;
/// How much of the height under the status bar the box of the video takes at most,
/// for a video taller than wide.
const BOX_TALLEST: f32 = 0.6;
/// The shape of the box of the video at least, as of most videos: 16:9.
const BOX_SHAPE: f32 = 9.0 / 16.0;
/// How far up the minimized player must be pulled to go over the whole window, in
/// fraction of the way, unless the finger went back down, or flung it.
const RAISE_AT: f32 = 0.15;
/// How far up the queue must be dragged to open, in fraction of the height.
const QUEUE_AT: f32 = 0.08;
/// The height of the player once minimized, above the bottom inset.
pub const MINI_HEIGHT: Pixels = px(84.0);
/// The picture of the minimized player, and its margin on the left.
const THUMBNAIL: Size<Pixels> = size(px(112.0), px(63.0));
const THUMBNAIL_LEFT: Pixels = px(12.0);
/// How far away a finger must slide the panel of the tracks for it to close when it
/// lets go, in fraction of its width or height, unless it went back, or flung it.
const PANEL_CLOSE_AT: f32 = 0.3;
/// How far from minimized the bar of the minimized player is gone, from 0 to 1.
const MINI_FADE: f32 = 0.15;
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
    /// A finger scrolling the list of the panel, which pushes it away.
    panel_push: Push,
    panel_tab: Tab,
    /// How far the player is from minimized to over the whole window.
    full: Presence,
    /// The window is a small one over the other apps, which shows only the video.
    picture_in_picture: bool,
    /// What the system was last told about entering picture in picture: whether it
    /// may, and the shape of the video.
    picture_in_picture_allowed: Option<(bool, Size<u32>)>,
    /// The page of the tab of the options, in the panel of the tracks.
    options_page: OptionsPage,
    /// The tooltip of an option, shown by a finger held on it.
    hint: Hint,
    queue_shown: bool,
    /// How much of the queue is shown, as it slides.
    queue_presence: Presence,
    /// While a finger pulls the queue, how much of it is shown, from 0 to 1.
    queue_drag: Option<f32>,
    /// A finger scrolling the queue, which pushes it down.
    queue_push: Push,
    /// The pictures of the media of the queue, `None` for those that have none: they
    /// are not made again.
    queue_thumbnails: HashMap<Address, Option<Arc<RenderImage>>>,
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
    /// Full screen was left while the window was sideways: it turns upright, and goes
    /// back to full screen only once it did.
    turning_upright: bool,
    /// Full screen sideways was asked from the box while the window was upright: the
    /// page is still drawn until the window turned sideways.
    turning_sideways: bool,
    /// How far a finger swelled the video in its box, in fraction of `ZOOM_WAY`, or
    /// shrank it over the whole screen, in fraction of `DROP_WAY`: it goes back once
    /// the finger let go.
    swell: Presence,
    /// While a finger swells or shrinks the video, how far.
    swelling: Option<f32>,
    /// Where a finger let the swelled or shrunk video go, toward a place for which the
    /// window turns: it stays there until the window turned, for the screen to turn
    /// with that picture rather than with the video back where it was.
    held_swell: Option<f32>,
    /// How far the video is from its box, 0, to over the whole upright window, 1.
    expanded: Presence,
    /// While a finger moves the video between its box and the whole upright window,
    /// how far it is, from 0 to 1.
    expanding: Option<f32>,
    /// While a finger pulls the queue down, how far the bottom of the video is from that
    /// of its box: above it, negative, if the video was pushed up before.
    pulling: Option<Pixels>,
    /// How far up the page scrolled the bottom of the video, whose box is then smaller:
    /// see [`Self::video_pushed`].
    pushed: Pixels,
    /// What the scroll under way, or its fling, started on.
    page_scrolled: Option<Page>,
    /// Whether the finger on the panel of the tracks came down above its list, on the tabs:
    /// GPUI does not scroll the list with it.
    above_list: bool,
    /// Whether the finger that drags the video out of full screen went down first:
    /// it then only counts down, not to come back past where it started.
    drag_down: Option<bool>,
    /// The player glides down to minimized, still drawn raised: it is minimized once
    /// there.
    leaving: bool,
    /// Which way the player last started to go between minimized and raised: what it
    /// leaves fades out first, whichever way it then turns.
    heading: Heading,
    /// While the video is dragged down, how far it is from minimized: 1 over the
    /// whole window, 0 minimized.
    minimizing: Option<f32>,
    /// Where the finger on the video came down, and where it is, in the window.
    finger: (Pixels, Pixels),
    /// How fast that finger goes, or the one on the minimized player or on the shade of
    /// the queue.
    finger_speed: Speed,
    /// How fast a finger pulls the queue down, growing the video.
    pull_speed: Speed,
    /// Whether the touch on the video or the minimized player started where the
    /// system takes swipes for itself.
    system_touch: bool,
    /// While the minimized player is pulled up, how far it is from minimized to over
    /// the whole window, from 0 to 1.
    raising: Option<f32>,
    /// After a single tap, which showed or hid the controls at once, whether they were
    /// shown before it, until it is too late for a second tap to make it a double one.
    pending_tap: Option<(bool, Task<()>)>,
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
    sleep: Sleep,
    /// Pauses once the timer is over.
    sleeping: Option<Task<()>>,
    /// What is over the video in full screen, as the window was last made for it.
    over: Over,
    _subscriptions: Vec<Subscription>,
}

/// Which way the player goes between minimized and raised.
#[derive(Clone, Copy)]
enum Heading {
    Down,
    Up,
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
    /// Over the whole window, immersive.
    Full(Turn),
    /// Upright over the whole window: the video in a box at the top, the queue under
    /// it, below the status bar.
    Watch,
    /// A bar at the bottom of the library.
    Mini,
}

/// How the screen turns in full screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// Upright, either way up: the video is taller than wide.
    Upright,
    /// Sideways, either way.
    Sideways,
    /// As the system says: the window turned sideways by itself, and full screen ends
    /// when it turns upright again.
    System,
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
    Play(Address),
    /// Shows these commands there.
    Menu {
        items: Vec<Item>,
        at: Point<Pixels>,
    },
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
    /// On the buttons over the video.
    buttons: Rc<Cell<Slide>>,
    timeline: Rc<Cell<Slide>>,
    queue: Rc<Cell<bool>>,
    mini: Rc<Cell<bool>>,
    gauge: Rc<Cell<bool>>,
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

/// What scrolls under the box of the video, and pushes it up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    /// The title and the queue.
    Queue,
    /// The panel of the tracks and the options, over the queue.
    Panel,
}

/// Where the video goes as it grows from its box over the whole upright window.
#[derive(Debug, Clone, Copy)]
struct Way {
    from: Bounds<Pixels>,
    to: Bounds<Pixels>,
    /// How far it is on it, from 0 to 1.
    amount: f32,
}

/// How the player moves, in one picture of it.
#[derive(Debug, Clone, Copy)]
struct Motion {
    /// From 0 minimized to 1 raised: below 1, the video glides to or from the
    /// minimized player.
    full: f32,
    /// How far a finger swelled the video in its box, in fraction of `ZOOM_WAY`, or
    /// shrank it over the whole screen, in fraction of `DROP_WAY`.
    swelled: f32,
    /// From the box of the video, 0, to the whole upright window, 1.
    expansion: f32,
    /// How much of what is around the video is drawn: going down to minimized, it
    /// fades to black first, then the black fades over the library; coming up, the
    /// other way.
    content: f32,
    /// How much of the black under the player is drawn over the library.
    black: f32,
}

impl Motion {
    /// Raised, the video in its box, nothing moving.
    const STILL: Self = Self {
        full: 1.0,
        swelled: 0.0,
        expansion: 0.0,
        content: 1.0,
        black: 1.0,
    };

    fn gliding(self) -> bool {
        self.full < 1.0
    }

    /// The video moves: the controls and the subtitles are not drawn.
    fn moving(self) -> bool {
        self.gliding()
            || self.swelled > 0.0
            || (self.expansion > 0.0 && self.expansion < 1.0)
            || self.content < 1.0
    }

    /// How far the video swelled in its box, from 0 to 1.
    fn zoomed(self) -> f32 {
        self.swelled
    }

    /// How far the video shrank over the whole screen, from 0 to 1: sooner than it
    /// went down.
    fn shrunk(self) -> f32 {
        (self.swelled * (DROP_WAY / SHRINK_WAY)).min(1.0)
    }

    /// How far the shrunk video went down.
    fn drop(self) -> Pixels {
        DROP * self.swelled
    }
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
        // The queue under the video shows the pictures of what was added to it.
        let queue_changed = cx.observe(&state, |view, _, cx| {
            if view.placement == Placement::Watch || view.queue_shown {
                view.load_queue_thumbnails(cx);
            }
        });
        let tracks_scroll = ScrollHandle::new();
        let anchor = ScrollAnchor::for_handle(tracks_scroll.clone());
        let sources = cx.new(|_| TrackSources::new(settings.clone(), Input::Touch, anchor));
        let sources_events = cx.subscribe_in(&sources, window, Self::sources_event);
        let sources_changed = cx.observe(&sources, |_, _, cx| cx.notify());
        let turned =
            cx.observe_window_bounds(window, |view, window, cx| view.window_turned(window, cx));
        Self {
            state,
            settings,
            sharing,
            media: None,
            opening: None,
            message: None,
            placement: Placement::Mini,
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
            controls_presence: Presence::fade(true),
            panel_drag: None,
            panel_push: Push::default(),
            panel_tab: Tab::Subtitles,
            full: Presence::slow(false),
            picture_in_picture: false,
            picture_in_picture_allowed: None,
            options_page: OptionsPage::Main,
            hint: Hint::default(),
            queue_shown: false,
            queue_presence: Presence::wide(false),
            queue_drag: None,
            queue_push: Push::default(),
            queue_thumbnails: HashMap::new(),
            queue_thumbnailing: None,
            queue_scroll: ScrollHandle::new(),
            gestures: Recognizer::default(),
            gesture_origin: Point::default(),
            touches: Touches::default(),
            drag_base: None,
            minimizing: None,
            turning_upright: false,
            turning_sideways: false,
            swell: Presence::quick(false),
            swelling: None,
            held_swell: None,
            expanded: Presence::wide(false).hiding_evenly(),
            expanding: None,
            pulling: None,
            pushed: Pixels::ZERO,
            page_scrolled: None,
            above_list: false,
            drag_down: None,
            leaving: false,
            heading: Heading::Up,
            time_left: false,
            finger: (px(0.0), px(0.0)),
            finger_speed: Speed::default(),
            pull_speed: Speed::default(),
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
            sleep: Sleep::default(),
            sleeping: None,
            over: Over::Nothing,
            _subscriptions: vec![
                lifecycle,
                observed,
                queue_changed,
                sources_events,
                sources_changed,
                turned,
            ],
        }
    }

    /// Saves the position, stops playback and removes the notification: the app quits.
    pub fn quit(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        java::end_session();
    }

    /// Writes where the media is, before the system replaces the app with its update.
    pub fn save_for_update(&mut self, cx: &mut Context<Self>) {
        self.save_position(cx);
    }

    /// There is something to show: a media, one being opened, or why it failed.
    pub fn is_active(&self) -> bool {
        self.media.is_some() || self.opening.is_some() || self.message.is_some()
    }

    pub fn placement(&self) -> Placement {
        self.placement
    }

    /// Plays `media`, from where it was left. `paused` opens it without playing, as
    /// when the app comes back.
    pub fn play(
        &mut self,
        media: Address,
        paused: bool,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match media {
            Address::Local(path) => self.open(path, paused, placement, window, cx),
            Address::Remote(path) => self.stream(path, paused, placement, window, cx),
            Address::Device(_) => {} // opened as a folder
        }
    }

    /// Plays a document of another app from its start, in its box: nothing is remembered
    /// of it, as its URI may not open it another time.
    pub fn play_document(
        &mut self,
        document: Document,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop(cx);
        self.message = None;
        info!("opening a document of another app");
        let location = Location::Url(document.uri.clone());
        let wanted = Wanted {
            source: MediaFile::Document(document),
            position: None,
            chosen: Chosen::default(),
            paused: false,
        };
        self.opening = Some(self.open_at(location, wanted, window, cx));
        self.place(Placement::Watch, window, cx);
        self.scroll_page_to_current(cx);
        cx.notify();
    }

    /// Plays a file of the phone: see [`Self::play`].
    fn open(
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
            .then(|| {
                self.state
                    .read(cx)
                    .data()
                    .history
                    .resume_at(&path.as_path().into())
            })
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
        self.scroll_page_to_current(cx);
        cx.notify();
    }

    /// Plays a media of another device, from where it was left there, with what was
    /// chosen for it there. Asks the device for it first. See [`Self::play`].
    fn stream(
        &mut self,
        path: RemotePath,
        paused: bool,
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
                    paused,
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
            known_bars: wanted.chosen.bars,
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
        if self.sleep.follow(None, false) {
            self.plan_sleep(window, cx);
        }
        self.opening = None;
        self.message = None;
        self.show_picture(None, window, cx);
        self.queue_thumbnailing = None;
        for image in self.queue_thumbnails.drain().filter_map(|(_, image)| image) {
            cx.drop_image(image, Some(window));
        }
        self.leave_screen();
        cx.emit(PlayerEvent::Closed);
        cx.notify();
    }

    /// Goes to `placement`, and makes the window fit for it. Sideways, the box of the
    /// video is full screen: there is no room under it.
    pub fn place(&mut self, placement: Placement, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.placement;
        let placement = match (before, placement) {
            // The window turns upright, after it.
            (Placement::Full(_), Placement::Watch) => Placement::Watch,
            (_, Placement::Watch) if is_sideways(window) => Placement::Full(Turn::System),
            (_, placement) => placement,
        };
        let changed = before != placement;
        self.placement = placement;
        self.leaving = false;
        if before == Placement::Mini {
            // Raised as it was minimized: over the whole screen, or in its box.
            self.expanded
                .jump(placement == Placement::Full(Turn::Upright));
        }
        self.turning_upright = match placement {
            Placement::Watch => matches!(before, Placement::Full(_)) && is_sideways(window),
            Placement::Full(_) | Placement::Mini => false,
        };
        self.turning_sideways = placement == Placement::Full(Turn::Sideways)
            && before == Placement::Watch
            && !is_sideways(window);
        match placement {
            Placement::Full(_) => {
                java::set_immersive(true);
                self.over = Over::Nothing;
                if let Some(brightness) = self.brightness {
                    java::set_brightness(Some(brightness));
                }
                if !self.is_playing() {
                    self.show_controls(window, cx);
                }
            }
            Placement::Watch => {
                self.queue_shown = false;
                self.queue_drag = None;
                self.minimizing = None;
                self.leave_screen();
                self.over = Over::Nothing;
                self.load_queue_thumbnails(cx);
                // Out of full screen upright, the finger already sees it come up.
                if changed && before != Placement::Full(Turn::Upright) {
                    self.scroll_page_to_current(cx);
                }
                if !self.is_playing() {
                    self.show_controls(window, cx);
                }
            }
            Placement::Mini => {
                self.panel = None;
                self.queue_shown = false;
                self.minimizing = None;
                self.swelling = None;
                self.held_swell = None;
                self.expanding = None;
                self.pulling = None;
                self.pushed = Pixels::ZERO;
                self.leave_screen();
            }
        }
        self.allow_picture_in_picture();
        if changed {
            java::set_rotation(rotation(before, placement, is_sideways(window)));
            cx.emit(PlayerEvent::Placed(placement));
        }
        cx.notify();
    }

    /// The chevron at the top of the controls: minimizes the player, the screen kept
    /// as it is turned.
    pub(super) fn put_away(&mut self, cx: &mut Context<Self>) {
        self.minimize(cx);
    }

    /// Makes the player glide down to minimized, from where it is drawn: it is placed
    /// there at the end, in `render`.
    fn minimize(&mut self, cx: &mut Context<Self>) {
        self.hide_controls_at_once();
        self.panel = None;
        self.queue_shown = false;
        self.leaving = true;
        self.heading = Heading::Down;
        cx.notify();
    }

    /// Raises the minimized player in its box, or over the whole screen if the window
    /// is sideways.
    fn raise(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.heading = Heading::Up;
        self.place(raised_to(window), window, cx);
    }

    /// The finger let go of the video `expansion` of the way from its box, 0, to the
    /// whole upright window, 1: it goes on over the whole screen, or back into its box.
    fn let_expansion_go(
        &mut self,
        expansion: f32,
        full: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.expanding = None;
        self.expanded.release(full, expansion);
        let placement = match full {
            true => Placement::Full(Turn::Upright),
            false => Placement::Watch,
        };
        self.place(placement, window, cx);
    }

    /// A finger moved the video from over the whole upright window `expansion` of the
    /// way back to its box: it follows, and goes back there if it let go past
    /// `GROW_AT`, or over the whole screen if it did not. `speed` is that of the finger
    /// toward the box, in pixels per second.
    fn shrink_with(
        &mut self,
        expansion: f32,
        speed: f32,
        phase: gesture::Phase,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_controls_at_once();
        let expansion = expansion.clamp(0.0, 1.0);
        self.expanding = Some(expansion);
        let back = swipe::goes_on(1.0 - expansion, GROW_AT, speed);
        match phase {
            gesture::Phase::Moved => cx.notify(),
            gesture::Phase::Ended => self.let_expansion_go(expansion, !back, window, cx),
            gesture::Phase::Cancelled => self.let_expansion_go(expansion, true, window, cx),
        }
    }

    /// How far the queue goes down for the video to grow from its box over the whole
    /// upright window: the height under the box.
    fn growth_way(&self, window: &Window) -> Pixels {
        (window.viewport_size().height - self.video_box(window).bottom()).max(px(1.0))
    }

    /// The finger let go of the video swelled or shrunk `swelled` of its way: it goes to
    /// `placement`, the screen turning, or back to how it was.
    fn let_go(
        &mut self,
        swelled: f32,
        placement: Option<Placement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.swelling = None;
        match placement {
            Some(placement) => {
                self.place(placement, window, cx);
                match self.turning_upright || self.turning_sideways {
                    // What was drawn stays until the window turned.
                    true => self.held_swell = Some(swelled),
                    // It glides on from there over the whole upright window.
                    false if placement == Placement::Full(Turn::Upright) => {
                        self.swell.release(false, swelled)
                    }
                    false => self.swell.jump(false),
                }
            }
            None => self.swell.release(false, swelled),
        }
        cx.notify();
    }

    /// A finger moved `moved` toward `to`, from where it came down: the video swells,
    /// or shrinks, with it, all it does `way` from there, and goes there once it let go
    /// further than `at`.
    #[allow(clippy::too_many_arguments)]
    fn swell_with(
        &mut self,
        moved: Pixels,
        speed: f32,
        way: Pixels,
        at: Pixels,
        to: Placement,
        phase: gesture::Phase,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_controls_at_once();
        let swelled = (moved / way).clamp(0.0, 1.0);
        self.swelling = Some(swelled);
        match phase {
            gesture::Phase::Moved => cx.notify(),
            gesture::Phase::Ended => {
                let far = swipe::goes_on(f32::from(moved), f32::from(at), speed);
                let to = far.then_some(to);
                self.let_go(swelled, to, window, cx);
            }
            gesture::Phase::Cancelled => self.let_go(swelled, None, window, cx),
        }
    }

    /// Whether a finger moves the video, even back where it was: the controls stay
    /// hidden until it lets go.
    fn held_by_finger(&self) -> bool {
        self.swelling.is_some()
            || self.expanding.is_some()
            || self.minimizing.is_some()
            || self.raising.is_some()
    }

    /// Hides the controls without fading them while the video is moved. They are
    /// back once it is still and let go, unless their time ran out meanwhile.
    fn hide_controls_at_once(&mut self) {
        self.controls_presence.jump(false);
    }

    /// Goes a step down: from full screen to the box, from the box to minimized.
    pub fn shrink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.placement {
            Placement::Full(_) => self.place(Placement::Watch, window, cx),
            Placement::Watch => self.minimize(cx),
            Placement::Mini => {}
        }
    }

    /// Puts the video over the whole screen, upright if it is taller than wide, or back
    /// in its box.
    pub(super) fn toggle_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placement = match self.placement {
            Placement::Full(_) => Placement::Watch,
            Placement::Watch | Placement::Mini => Placement::Full(self.full_screen_turn()),
        };
        self.place(placement, window, cx);
    }

    /// How the screen turns for the video in full screen.
    fn full_screen_turn(&self) -> Turn {
        let shape = self.shape();
        match shape.height > shape.width {
            true => Turn::Upright,
            false => Turn::Sideways,
        }
    }

    /// The shape of the video: that of its picture, or of its stream before the first
    /// one; 16:9 without any.
    fn shape(&self) -> Size<f32> {
        if let Some(picture) = &self.picture {
            return picture.size;
        }
        (self.media.as_ref())
            .and_then(|media| media.player.info().video.as_ref())
            .map(|video| size(video.width as f32, video.height as f32))
            .filter(|shape| shape.width > 0.0 && shape.height > 0.0)
            .unwrap_or(size(16.0, 9.0))
    }

    /// The window turned, or changed size: the box of the video becomes full screen
    /// sideways, and full screen that came with the system turning ends upright.
    fn window_turned(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_active() || self.picture_in_picture {
            return;
        }
        let sideways = is_sideways(window);
        match sideways {
            true => self.turning_sideways = false,
            false => self.turning_upright = false,
        }
        if !self.turning_upright && !self.turning_sideways && self.held_swell.take().is_some() {
            self.swell.jump(false);
        }
        match self.placement {
            Placement::Watch if sideways && !self.turning_upright => {
                self.place(Placement::Full(Turn::System), window, cx)
            }
            Placement::Full(Turn::System) if !sideways => self.place(Placement::Watch, window, cx),
            Placement::Watch | Placement::Full(_) | Placement::Mini => cx.notify(),
        }
    }

    /// Answers the back button. `false` if there was nothing to close, and the
    /// player is to be minimized.
    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = if self.panel == Some(Tab::Playback) && self.options_page != OptionsPage::Main
        {
            self.options_page = OptionsPage::Main;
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
                if self.is_active() && self.placement == Placement::Mini {
                    self.raise(window, cx);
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
            self.queue_shown = false;
            self.level = None;
        } else {
            if self.placement != Placement::Mini {
                self.show_controls(window, cx);
            }
            // The window may have turned while it was small.
            self.window_turned(window, cx);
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
                ui::library::name(path),
                (path.parent()).map(ui::library::name).unwrap_or_default(),
            ),
            MediaFile::Remote { peer, path } => (path.name().into(), peer.name().to_owned().into()),
            MediaFile::Document(document) => {
                (document.name.clone().into(), SharedString::default())
            }
        };
        self.media = Some(Media {
            player,
            source: source.clone(),
            title,
            folder,
            chosen,
        });
        // Its title may be taller than what was there while it opened.
        if !is_sideways(window) {
            self.scroll_page_to_current(cx);
        }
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
            Placement::Full(_) => over,
            Placement::Watch | Placement::Mini => Over::Nothing,
        };
        if self.over == over {
            return;
        }
        java::set_immersive(over == Over::Nothing);
        let settings_changed = (self.over == Over::Settings) != (over == Over::Settings);
        // Out of full screen, the brightness is already that of the system.
        if settings_changed && matches!(self.placement, Placement::Full(_)) {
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
                store::update(&self.state, cx, move |state| {
                    state.choices.set(&path, chosen.clone())
                });
            }
            MediaFile::Remote { path, .. } => {
                let (path, chosen) = (path.clone(), media.chosen.clone());
                (self.sharing).update(cx, |sharing, cx| sharing.choose(&path, &chosen, cx));
            }
            MediaFile::Document(_) => {}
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
        self.queue_push.stop();
        self.pulling = None;
        if let Some(swelled) = self.swelling.take() {
            self.swell.release(false, swelled);
        }
        if let Some(expansion) = self.expanding.take() {
            let full_screen = self.placement == Placement::Full(Turn::Upright);
            self.expanded.release(full_screen, expansion);
        }
        if let Some(shown) = self.panel_drag.take() {
            self.panel_shown.release(self.panel.is_some(), shown);
        }
        self.panel_push.stop();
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

    /// Writes the position of the media in the history, and tells it to the device that
    /// shares it, if another one does.
    fn save_position(&mut self, cx: &mut Context<Self>) {
        let Some(media) = &self.media else {
            return;
        };
        let position = media.player.position(Instant::now());
        self.saved = position;
        let Some(duration) = media.player.info().duration else {
            return;
        };
        let address = match &media.source {
            MediaFile::Local(path) => Address::Local(path.clone()),
            MediaFile::Remote { path, .. } => Address::Remote(path.clone()),
            MediaFile::Document(_) => return,
        };
        if History::accepts(&address) && self.sharing.read(cx).remembers(&address, cx) {
            let address = address.clone();
            store::update(&self.state, cx, move |state| {
                state.history.record(&address, position, duration)
            });
        }
        if let Address::Remote(path) = &address {
            (self.sharing).update(cx, |sharing, cx| {
                sharing.record(path, position, duration, cx)
            });
            cx.emit(PlayerEvent::Recorded {
                media: address,
                progress: Progress::played(position, duration),
            });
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
        let (changed, deadline, ended, position) =
            (poll.changed, poll.next_deadline, poll.ended, poll.position);
        let bars_found = poll.bars_found;
        // Found bars move the picture: the window must be drawn again.
        let redraw = poll.subtitles_changed || bars_found.is_some();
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
        if redraw {
            cx.notify();
        }
        if let Some(bars) = bars_found {
            self.choose(cx, |chosen| chosen.bars = Some(bars));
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
        self.keep_awake();
        // At the end, the next media may follow: the timer goes on.
        let sleep_timer = self.settings.read(cx).data().sleep_timer;
        if !ended && self.sleep.follow(sleep_timer, self.is_playing()) {
            self.plan_sleep(window, cx);
        }
        self.allow_picture_in_picture();
        if ended && !self.ended {
            self.ended = true;
            self.save_position(cx);
            self.show_controls(window, cx);
            if self.sleep.ends_with_media() {
                self.sleep.finish();
                return;
            }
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

    /// Pauses in time, or not any more. To be called once the sleep timer changed.
    fn plan_sleep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sleeping = self.sleep.left().map(|left| {
            cx.spawn_in(window, async move |view, cx| {
                cx.background_executor().timer(left).await;
                let _ = view.update_in(cx, |view, window, cx| {
                    info!("the sleep timer pauses playback");
                    view.sleep.finish();
                    view.opening = None; // it would play
                    view.set_playing(false, window, cx);
                    cx.notify();
                });
            })
        });
        cx.notify();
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
    /// while a video plays, not minimized.
    fn allow_picture_in_picture(&mut self) {
        let allowed = self.placement != Placement::Mini && self.is_playing() && !self.locked;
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

    /// Keeps the screen on while a video plays.
    fn keep_awake(&mut self) {
        let wanted = self.is_playing()
            && self
                .media
                .as_ref()
                .is_some_and(|media| media.player.has_motion());
        if wanted != self.awake {
            self.awake = wanted;
            java::set_keep_screen_on(wanted);
        }
    }

    /// Those written in the pictures of the video, that the framing can leave out.
    fn black_bars(&self) -> Option<Bars> {
        (self.media.as_ref()).and_then(|media| media.player.black_bars())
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
                match ui::surface::share(&surface) {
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
                if view.is_playing() && view.scrub.is_none() {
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
            cx.notify();
        } else {
            self.show_controls(window, cx);
        }
    }

    fn toggle_lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.locked = !self.locked;
        if self.locked {
            self.panel = None;
            self.queue_shown = false;
        }
        self.show_controls(window, cx);
    }

    /// A button of the panel of the tracks: closes it if it is open on a tab of that
    /// button, as `tab` is, or opens it there.
    fn toggle_panel(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        match self.panel {
            Some(open) if open.is_tracks() == tab.is_tracks() => self.panel = None,
            Some(_) | None => self.open_tab(tab),
        }
        self.show_controls(window, cx);
    }

    /// Opens the panel of the tracks on `tab`, the options on their first page.
    fn open_tab(&mut self, tab: Tab) {
        if self.panel != Some(tab) && tab == Tab::Playback {
            self.options_page = OptionsPage::Main;
        }
        self.panel = Some(tab);
    }

    /// A drag of the video, from GPUI. `bounds` are those of the video, and `slop` how
    /// far the finger moves before it drags: see [`Recognizer::start`].
    fn touched(
        &mut self,
        event: &TouchDragEvent,
        bounds: Bounds<Pixels>,
        slop: f32,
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
        self.follow_speed(event);
        let at = event.position - self.gesture_origin;
        let gesture = match event.phase {
            TouchPhase::Started => {
                let room = match self.placement {
                    Placement::Watch => Room::Box,
                    Placement::Full(_) | Placement::Mini if is_sideways(window) => Room::Screen,
                    Placement::Full(_) | Placement::Mini => Room::UprightScreen,
                };
                (self.gestures).start(event.start_position - self.gesture_origin, room, slop);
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

    /// Over the buttons of the controls: a finger that slides up or down from one drags the
    /// video, as it would beside them. Always there, as the controls hide on the way.
    fn slides_on_buttons(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        slide_area(
            self.touches.buttons.clone(),
            Axis::Vertical,
            move |event, bounds, window, cx| {
                view.update(cx, |view, cx| {
                    view.touched(event, bounds, gesture::NO_SLOP, window, cx)
                });
            },
        )
        .absolute()
        .inset_0()
    }

    fn gesture(&mut self, gesture: Gesture, window: &mut Window, cx: &mut Context<Self>) {
        match gesture {
            Gesture::Hold(Hold::Started) if self.locked || self.queue_shown => {}
            Gesture::Hold(Hold::Started) => self.play_faster(window, cx),
            Gesture::Hold(Hold::Ended) => self.stop_faster(window, cx),
            Gesture::Tap { .. } if self.locked => self.toggle_controls(window, cx),
            // A tap beside the queue closes it. The panel of the tracks stays: the
            // video beside it is still to be watched and touched.
            Gesture::Tap { .. } if self.queue_shown => self.hide_queue(cx),
            Gesture::Tap { count: 1, .. } => {
                // At once: a second tap, making it a double one, puts them back.
                let before = self.controls.shown;
                self.toggle_controls(window, cx);
                let forget = cx.spawn_in(window, async move |view, cx| {
                    cx.background_executor().timer(gesture::MULTI_TAP).await;
                    let _ = view.update(cx, |view, _| view.pending_tap = None);
                });
                self.pending_tap = Some((before, forget));
            }
            Gesture::Tap { side, count } => {
                // Back as before the first tap, fading.
                if let Some((before, _)) = self.pending_tap.take()
                    && before != self.controls.shown
                {
                    self.toggle_controls(window, cx);
                }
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
        // Down from the box, or from full screen upright, the player glides to
        // minimized with the finger.
        let (start, now) = self.finger;
        let first_down =
            (kind == DragKind::Shrink).then(|| *self.drag_down.get_or_insert(now > start));
        let to_mini = match self.placement {
            Placement::Watch => true,
            Placement::Full(Turn::Upright) => first_down == Some(true),
            Placement::Full(_) | Placement::Mini => false,
        };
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
            DragKind::Shrink if to_mini => {
                self.hide_controls_at_once();
                let down = (-travel).max(0.0);
                let (start, now) = self.finger;
                let full = self.full_under(start, now, window);
                self.minimizing = Some(full);
                self.heading = Heading::Down;
                if done {
                    self.minimizing = None;
                    // On from where the finger left the video.
                    let speed = self.speed_down();
                    if phase == gesture::Phase::Ended && swipe::goes_on(down, MINIMIZE_AT, speed) {
                        self.full.release(false, full);
                        self.minimize(cx);
                    } else {
                        self.full.release(true, full);
                    }
                }
            }
            // Out of full screen, the way the finger went first, and only that way:
            // down sideways, up upright.
            DragKind::Shrink => {
                let (moved, speed) = match first_down == Some(true) {
                    true => (now - start, self.speed_down()),
                    false => (start - now, -self.speed_down()),
                };
                let moved = moved.max(Pixels::ZERO);
                if is_sideways(window) {
                    // The video shrinks a little, then goes down a little.
                    let to = Placement::Watch;
                    self.swell_with(moved, speed, DROP_WAY, SHRINK_AT, to, phase, window, cx);
                } else if self.panel.is_some() {
                    // The panel of the tracks goes away first, the video taking the
                    // whole screen back: in its box, it would look the same.
                    self.hide_controls_at_once();
                    let shown = (1.0 - moved / PANEL_WAY).clamp(0.0, 1.0);
                    match phase {
                        gesture::Phase::Moved => self.panel_drag = Some(shown),
                        gesture::Phase::Ended => {
                            self.panel_drag = None;
                            let close = swipe::goes_on(1.0 - shown, GROW_AT, speed);
                            if close {
                                self.panel = None;
                            }
                            self.panel_shown.release(!close, shown);
                        }
                        gesture::Phase::Cancelled => {
                            self.panel_drag = None;
                            self.panel_shown.release(true, shown);
                        }
                    }
                } else {
                    // Back into its box, the queue coming up under it as fast as the
                    // finger.
                    let expansion = 1.0 - moved / self.growth_way(window);
                    self.shrink_with(expansion, speed, phase, window, cx);
                }
            }
            // Into full screen, upright for a video taller than wide: the video swells a
            // little, upward.
            DragKind::Grow => {
                let (start, now) = self.finger;
                let to = Placement::Full(self.full_screen_turn());
                let moved = start - now;
                let speed = -self.speed_down();
                self.swell_with(moved, speed, ZOOM_WAY, ZOOM_AT, to, phase, window, cx);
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
                            self.scroll_queue_to_current(window, cx);
                        }
                        self.queue_drag = Some(shown);
                    }
                    gesture::Phase::Ended
                        if swipe::goes_on(travel, QUEUE_AT, -self.speed_down()) =>
                    {
                        self.queue_drag = None;
                        self.queue_presence.release(true, shown);
                        self.show_queue(window, cx);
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
            self.drag_down = None;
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

    /// A finger on the shade over the video while the queue is open: the queue follows
    /// it down, and closes past `queue::CLOSE_AT`, or at a tap.
    pub(super) fn queue_dragged(
        &mut self,
        event: &TouchDragEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let viewport = window.viewport_size();
        let height = queue::height(viewport);
        self.follow_speed(event);
        let down = event.position.y - event.start_position.y;
        let shown = (1.0 - down.max(px(0.0)) / height).clamp(0.0, 1.0);
        match event.phase {
            TouchPhase::Started | TouchPhase::Moved => self.queue_drag = Some(shown),
            TouchPhase::Ended => {
                self.queue_drag = None;
                let moved = event.position - event.start_position;
                let tapped = moved.x.abs() < px(12.0) && moved.y.abs() < px(12.0);
                let close =
                    swipe::goes_on(1.0 - shown, queue::CLOSE_AT, self.speed_down()) || tapped;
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

    /// A finger scrolling the queue, `inside` if it came down there: once it slides down, at
    /// the top of the list upright, it pushes the queue down instead. Says whether it
    /// took the scroll.
    pub(super) fn queue_pushed(
        &mut self,
        event: &ScrollEvent,
        inside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let delta = event.delta.pixel_delta(window.line_height());
        let height = queue::height(window.viewport_size());
        let shown = |pushed: Pixels| (1.0 - pushed.max(px(0.0)) / height).clamp(0.0, 1.0);
        let at_top = is_sideways(window) || self.queue_scroll.offset().y >= px(-1.0);
        let may_start = self.queue_shown && at_top && inside;
        let pushed = self
            .queue_push
            .follow(event.touch_phase, delta.y, delta.x, may_start);
        let Some(pushed) = pushed else {
            return false;
        };
        match pushed {
            Pushed::Moved(pushed) => self.queue_drag = Some(shown(pushed)),
            Pushed::Released(pushed, speed) => {
                self.queue_drag = None;
                let close = swipe::goes_on(1.0 - shown(pushed), queue::CLOSE_AT, speed);
                self.queue_presence.release(!close, shown(pushed));
                if close {
                    self.queue_shown = false;
                }
            }
            Pushed::Cancelled(pushed) => {
                self.queue_drag = None;
                self.queue_presence.release(true, shown(pushed));
            }
        }
        cx.notify();
        true
    }

    /// A finger sliding over what is under the box of the video, `inside` if it came down
    /// there: pulled down from the top of the queue, the queue goes down with it, the
    /// video grows over the whole window, and stays there, upright, if the finger let
    /// go far enough. A video that the page pushed up gets its box back on the way.
    /// Returns whether it took it, for the queue not to scroll.
    fn pulled(
        &mut self,
        event: &ScrollEvent,
        inside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.source != ScrollSource::Touch {
            return false;
        }
        let delta = event.delta.pixel_delta(window.line_height());
        match (self.pulling, event.touch_phase) {
            (_, TouchPhase::Started) => {
                self.pulling = None;
                let at_top = self.queue_scroll.offset().y >= px(-1.0);
                let free = self.placement == Placement::Watch
                    && !self.locked
                    && self.panel.is_none()
                    && !is_sideways(window);
                let down = delta.x == Pixels::ZERO && delta.y > Pixels::ZERO;
                if !(free && at_top && down && inside) {
                    return false;
                }
                self.hide_controls_at_once();
                let pulled = delta.y - self.video_pushed(window);
                self.pulling = Some(pulled);
                self.pull_speed.clear();
                (self.pull_speed).record(Instant::now(), point(px(0.0), pulled));
                self.expanding = Some(self.pull_to(pulled, window));
            }
            (Some(pulled), TouchPhase::Moved) => {
                let pulled = pulled + delta.y;
                self.pulling = Some(pulled);
                (self.pull_speed).record(Instant::now(), point(px(0.0), pulled));
                self.expanding = Some(self.pull_to(pulled, window));
            }
            (Some(pulled), TouchPhase::Ended) => {
                self.pulling = None;
                let expansion = self.pull_to(pulled + delta.y, window);
                let speed = self.pull_speed.per_second(Instant::now()).y;
                let far = swipe::goes_on(expansion, GROW_AT, speed);
                self.let_expansion_go(expansion, far, window, cx);
            }
            (Some(pulled), TouchPhase::Cancelled) => {
                self.pulling = None;
                let expansion = self.pull_to(pulled, window);
                self.let_expansion_go(expansion, false, window, cx);
            }
            (None, _) => return false,
        }
        cx.notify();
        true
    }

    /// Puts the bottom of the video `pulled` under that of its box, or above it if
    /// negative. Returns how far the video then is toward the whole upright window.
    fn pull_to(&mut self, pulled: Pixels, window: &Window) -> f32 {
        self.pushed = (-pulled).clamp(Pixels::ZERO, self.pushable(window));
        (pulled / self.growth_way(window)).clamp(0.0, 1.0)
    }

    /// A finger scrolling the `page` under the video, `inside` if it came down there, or
    /// the fling after it: up, it first pushes the video up, as far as its box may be
    /// smaller; down, it gives its box back once the list is at its top. Returns whether
    /// it took the scroll: the list is then already scrolled by the rest.
    pub(super) fn page_pushed(
        &mut self,
        page: Page,
        event: &ScrollEvent,
        inside: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.source != ScrollSource::Touch {
            return false;
        }
        if event.touch_phase == TouchPhase::Started {
            // The other page sees this finger too.
            if inside {
                self.page_scrolled = Some(page);
            } else if self.page_scrolled == Some(page) {
                self.page_scrolled = None;
            }
        }
        // The panel makes the video as small in full screen upright as in its box.
        let (on_top, scroll) = match (page, self.placement) {
            (Page::Queue, Placement::Watch) => (self.panel.is_none(), &self.queue_scroll),
            (Page::Panel, Placement::Watch | Placement::Full(Turn::Upright)) => {
                (self.panel.is_some(), &self.tracks_scroll)
            }
            (Page::Queue | Page::Panel, Placement::Full(_) | Placement::Mini) => return false,
        };
        let free = !self.leaving && on_top && !is_sideways(window);
        if !(self.page_scrolled == Some(page) && free) {
            return false;
        }
        let delta = event.delta.pixel_delta(window.line_height());
        let before = self.video_pushed(window);
        let offset = scroll.offset();
        let (pushed, scrolled) =
            swipe::share_scroll(delta.y, before, self.pushable(window), -offset.y);
        let by_hand = page == Page::Panel && self.above_list;
        if pushed == before && !by_hand {
            return false;
        }
        scroll.set_offset(point(offset.x, -scrolled));
        self.pushed = pushed;
        cx.notify();
        true
    }

    /// Follows how fast the finger of `event` goes, from where it really is: not once
    /// it left, where GPUI guesses it would be.
    fn follow_speed(&mut self, event: &TouchDragEvent) {
        match event.phase {
            TouchPhase::Started => {
                self.finger_speed.clear();
                (self.finger_speed).record(Instant::now(), event.position);
            }
            TouchPhase::Moved => (self.finger_speed).record(Instant::now(), event.position),
            TouchPhase::Ended | TouchPhase::Cancelled => {}
        }
    }

    /// How fast the finger followed by [`Self::follow_speed`] goes down, in pixels per
    /// second.
    fn speed_down(&self) -> f32 {
        self.finger_speed.per_second(Instant::now()).y
    }

    /// A finger on the minimized player: the video follows it up, and goes over the
    /// whole window if it went far enough. A tap raises it too.
    fn raised(&mut self, event: &TouchDragEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.system_touch(event, window) {
            return;
        }
        self.follow_speed(event);
        let up = event.start_position.y - event.position.y;
        let raised = self.full_raised(event.start_position.y, event.position.y, window);
        match event.phase {
            TouchPhase::Started => {}
            TouchPhase::Moved => {
                if self.raising.is_some() || up.abs() > px(12.0) {
                    self.raising = Some(raised);
                    self.heading = Heading::Up;
                }
            }
            TouchPhase::Ended => {
                let dragged = self.raising.take().is_some();
                let speed = -self.speed_down();
                if !dragged || swipe::goes_on(raised, RAISE_AT, speed) {
                    self.full.release(true, raised);
                    self.raise(window, cx);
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

    /// A finger sliding over the panel of the tracks, `inside` if it came down there: once
    /// it slides toward the right in landscape, or in portrait down from the top of the
    /// list or from what is above it, as the tabs, it pushes the panel away instead of
    /// scrolling the list. Says whether it took the scroll.
    pub(super) fn tracks_pushed(
        &mut self,
        event: &ScrollEvent,
        inside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.touch_phase == TouchPhase::Started {
            self.above_list = inside && !self.tracks_scroll.bounds().contains(&event.position);
        }
        let delta = event.delta.pixel_delta(window.line_height());
        let place = self.panel_place(window);
        let (along, across, at_top) = match place {
            tracks::Place::Beside(_) => (delta.x, delta.y, true),
            tracks::Place::Under(_) => {
                let at_top = self.tracks_scroll.offset().y >= px(-1.0);
                (delta.y, delta.x, at_top || self.above_list)
            }
        };
        let extent = place.extent().max(px(1.0));
        let shown = |pushed: Pixels| (1.0 - pushed.max(px(0.0)) / extent).clamp(0.0, 1.0);
        let may_start = self.panel.is_some() && at_top && inside;
        let pushed = self
            .panel_push
            .follow(event.touch_phase, along, across, may_start);
        let Some(pushed) = pushed else {
            return false;
        };
        match pushed {
            Pushed::Moved(pushed) => self.panel_drag = Some(shown(pushed)),
            Pushed::Released(pushed, speed) => {
                self.panel_drag = None;
                let close = swipe::goes_on(1.0 - shown(pushed), PANEL_CLOSE_AT, speed);
                if close {
                    self.panel = None;
                }
                self.panel_shown.release(!close, shown(pushed));
            }
            Pushed::Cancelled(pushed) => {
                self.panel_drag = None;
                self.panel_shown.release(true, shown(pushed));
            }
        }
        cx.notify();
        true
    }

    /// Where the panel of the tracks is: beside the video in full screen sideways,
    /// otherwise under where its box ends, as high in full screen upright as under the
    /// box.
    fn panel_place(&self, window: &Window) -> tracks::Place {
        let viewport = window.viewport_size();
        let under = tracks::Place::Under(viewport.height - self.video_box(window).bottom());
        match self.placement {
            Placement::Watch => under,
            Placement::Full(_) | Placement::Mini => match is_sideways(window) {
                true => tracks::Place::beside(viewport),
                false => under,
            },
        }
    }

    /// Opens the queue, on the media that plays.
    fn show_queue(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.queue_shown = true;
        self.load_queue_thumbnails(cx);
        self.scroll_queue_to_current(window, cx);
        cx.notify();
    }

    /// Scrolls the page under the video to the card of the media that plays. To be called
    /// when its place in the queue changes. One of another device or of another app is
    /// not in the queue: its title stays in sight.
    pub fn scroll_page_to_current(&self, cx: &App) {
        let title_only = self.media.as_ref().is_some_and(|media| match media.source {
            MediaFile::Remote { .. } | MediaFile::Document(_) => true,
            MediaFile::Local(_) => false,
        });
        let current = match title_only {
            true => Some(0),
            false => self.state.read(cx).data().queue.current_index(),
        };
        if let Some(current) = current {
            queue::scroll_under_title(&self.queue_scroll, current);
        }
    }

    /// Scrolls the queue to the media that plays.
    fn scroll_queue_to_current(&self, window: &Window, cx: &Context<Self>) {
        if let Some(current) = self.state.read(cx).data().queue.current_index() {
            queue::scroll_to(&self.queue_scroll, current, is_sideways(window));
        }
    }

    /// Closes the queue, which slides down.
    pub(super) fn hide_queue(&mut self, cx: &mut Context<Self>) {
        self.queue_shown = false;
        self.queue_drag = None;
        self.queue_push.stop();
        cx.notify();
    }

    /// Makes the pictures of the media of the queue that have none yet, one at a time,
    /// then those added to it meanwhile.
    fn load_queue_thumbnails(&mut self, cx: &mut Context<Self>) {
        if self.queue_thumbnailing.is_some() {
            return;
        }
        let mut missing: Vec<Address> = (self.state.read(cx).data().queue.entries().iter())
            .map(|entry| entry.media.clone())
            .filter(|media| !self.queue_thumbnails.contains_key(media))
            .collect();
        // Those of a device that does not answer do not hold back the others.
        missing.sort_by_key(|media| media.local().is_none());
        if missing.is_empty() {
            return;
        }
        self.queue_thumbnailing = Some(cx.spawn(async move |view, cx| {
            for media in missing {
                let making = view.update(cx, |view, cx| {
                    ui::library::picture(media.clone(), Some(&view.sharing), cx)
                });
                let Ok(making) = making else {
                    return;
                };
                let image = making.await;
                let kept = view.update(cx, |view, cx| {
                    view.queue_thumbnails.insert(media, image);
                    cx.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
            let _ = view.update(cx, |view, cx| {
                view.queue_thumbnailing = None;
                view.load_queue_thumbnails(cx);
            });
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

    /// Where the video is once raised from minimized: in its box upright, or on its way
    /// from there to the whole window, as `motion` says, or in full screen. `panel` is
    /// how far the panel of the tracks is open, which leaves the video less room out of
    /// its box.
    fn raised_bounds(&self, motion: Motion, panel: f32, window: &Window) -> Bounds<Pixels> {
        let full_screen = self.full_bounds(panel, window);
        match self.placement {
            Placement::Full(_) | Placement::Watch if self.in_page(motion, window) => {
                between(self.video_box(window), full_screen, motion.expansion)
            }
            Placement::Full(_) | Placement::Watch => full_screen,
            // Raised as the window is turned.
            Placement::Mini => match raised_to(window) {
                Placement::Full(_) | Placement::Mini => full_screen,
                Placement::Watch => self.video_box(window),
            },
        }
    }

    /// Where the video is in full screen, the panel of the tracks open by `panel`.
    fn full_bounds(&self, panel: f32, window: &Window) -> Bounds<Pixels> {
        let area = video_area(window.viewport_size(), self.panel_place(window), panel);
        Bounds::new(Point::default(), area)
    }

    /// How the player is when nothing moves it: over the whole upright window in full
    /// screen upright, in its box otherwise.
    fn resting(&self) -> Motion {
        let expansion = match self.placement == Placement::Full(Turn::Upright) {
            true => 1.0,
            false => 0.0,
        };
        Motion {
            expansion,
            ..Motion::STILL
        }
    }

    /// Whether the player is drawn as a page, with the video in its box, or on its way
    /// from there to the whole upright window, as `motion` says, or from minimized to
    /// its box; also on its way to full screen sideways, until the window turned.
    fn in_page(&self, motion: Motion, window: &Window) -> bool {
        let growing = self.placement == Placement::Full(Turn::Upright) && motion.expansion < 1.0;
        !is_sideways(window)
            && (self.placement == Placement::Watch
                || growing
                || self.turning_sideways
                || self.rises_to_page(window))
    }

    /// Whether the minimized player, pulled up or falling back, is drawn on its way to
    /// or from its box, with the queue under it.
    fn rises_to_page(&self, window: &Window) -> bool {
        self.placement == Placement::Mini && raised_to(window) == Placement::Watch
    }

    /// The box of the video, upright: under the status bar, as wide as the window, and
    /// as high as the video wants, between 16:9 and most of the window, less what the page
    /// pushed it up.
    fn video_box(&self, window: &Window) -> Bounds<Pixels> {
        let viewport = window.viewport_size();
        let top = window.insets().safe_area.top;
        let height = viewport.width * BOX_SHAPE + self.pushable(window) - self.video_pushed(window);
        Bounds::new(gpui::point(px(0.0), top), size(viewport.width, height))
    }

    /// How far up the page may push the bottom of the video: until its box is in 16:9.
    /// Nothing for a video that is not taller than that.
    fn pushable(&self, window: &Window) -> Pixels {
        let viewport = window.viewport_size();
        let width = viewport.width;
        let shortest = width * BOX_SHAPE;
        let tallest =
            ((viewport.height - window.insets().safe_area.top) * BOX_TALLEST).max(shortest);
        let shape = self.shape();
        let wanted = width * (shape.height / shape.width.max(1.0));
        wanted.clamp(shortest, tallest) - shortest
    }

    /// How far up the page pushed the bottom of the video, as far as this one goes: the
    /// one before may have been taller.
    fn video_pushed(&self, window: &Window) -> Pixels {
        self.pushed.min(self.pushable(window))
    }

    /// How far the player is from minimized, 1 raised and 0 minimized, for the point of
    /// the video that was under a finger at `start` to be under it at `now`, both
    /// heights in the window: the video goes as fast as the finger.
    fn full_under(&self, start: Pixels, now: Pixels, window: &Window) -> f32 {
        let big = self.raised_bounds(self.resting(), 0.0, window);
        let small = self.thumbnail_bounds(window);
        // The same point of the video, once in the picture of the minimized player.
        let share = ((start - big.top()) / big.size.height.max(px(1.0))).clamp(0.0, 1.0);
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
        let big = self.raised_bounds(self.resting(), 0.0, window);
        let small = self.thumbnail_bounds(window);
        let share = ((start - small.origin.y) / small.size.height.max(px(1.0))).clamp(0.0, 1.0);
        // Where that point of the video is, once raised.
        let end = big.top() + big.size.height * share;
        let way = start - end;
        if way <= px(1.0) {
            return 1.0;
        }
        ((start - now) / way).clamp(0.0, 1.0)
    }

    /// The video on its way between where it is raised, `full` 1, and the picture of
    /// the minimized player, 0. Placed in the coordinates of the window.
    /// `panel` is how far the panel of the tracks is open, which leaves the video less
    /// room in full screen.
    fn gliding_video(&self, motion: Motion, panel: f32, window: &Window) -> gpui::Div {
        let big = self.raised_bounds(motion, panel, window);
        let small = self.thumbnail_bounds(window);
        let full = motion.full;
        let bounds = between(small, big, full);
        let framing = (self.media.as_ref())
            .map(|media| media.chosen.framing)
            .unwrap_or_default();
        div()
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .rounded(px(4.0) * (1.0 - full))
            .overflow_hidden()
            .bg(rgb(theme::VIDEO_BACKDROP))
            .child(video(self.picture.clone(), framing, self.black_bars()))
    }

    /// The height of the player once minimized, with the bar of the system under it.
    fn mini_height(&self, window: &Window) -> Pixels {
        MINI_HEIGHT + window.insets().safe_area.bottom
    }

    /// The player raised: in full screen, or upright with its box. `full`, from 0 to 1,
    /// raises it from where it is minimized.
    fn render_raised(
        &mut self,
        full: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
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
                .child(video(self.picture.clone(), framing, self.black_bars()))
                .when(!cues.is_empty(), |area| {
                    area.child(Subtitles::new(cues, subtitle_settings, viewport.height))
                });
        }
        let swelled = match self.swelling.or(self.held_swell) {
            Some(swelled) => swelled,
            None => self.swell.follow(false, window, cx),
        };
        let expansion = match self.expanding {
            Some(expansion) => expansion,
            None => {
                let upright = self.placement == Placement::Full(Turn::Upright);
                self.expanded.follow(upright, window, cx)
            }
        };
        // Over the whole window, without the panel of the tracks, which keeps it pushed up:
        // it comes back in its whole box.
        if expansion >= 1.0 && self.panel.is_none() && self.panel_shown.paced() <= 0.0 {
            self.pushed = Pixels::ZERO;
        }
        // How far raised it is, in time: as the finger goes, or at the pace of the
        // animation rather than that of its ease.
        let raised = match self.minimizing.or(self.raising) {
            Some(_) => full,
            None => self.full.paced(),
        };
        // How far it went since it left where it was.
        let went = match self.heading {
            Heading::Down => 1.0 - raised,
            Heading::Up => raised,
        };
        let left = (went / LEFT_GONE).clamp(0.0, 1.0);
        let reached = ((went - REACHED_FROM) / (REACHED_SHOWN - REACHED_FROM)).clamp(0.0, 1.0);
        let (content, black) = match self.heading {
            Heading::Down => (1.0 - left, 1.0 - reached),
            Heading::Up => (reached, left),
        };
        let motion = Motion {
            full,
            swelled,
            expansion,
            content,
            black,
        };
        // The controls fade in once the video is still, and the finger let it go.
        if motion.moving() || self.held_by_finger() {
            self.controls_presence.jump(false);
        }
        let page = self.in_page(motion, window);
        let (player, panel_shown) = match page {
            // It draws its own background, which fades.
            true => (self.watch_page(motion, window, cx), 0.0),
            false => {
                let (player, panel_shown) = self.full_screen(motion, window, cx);
                // Once raised, the video it draws does not fade in.
                match motion.gliding() {
                    true => (player.opacity(motion.content), panel_shown),
                    false => (player, panel_shown),
                }
            }
        };
        if !motion.gliding() {
            return player;
        }
        // On its way to or from minimized, the video glides; what is around it fades
        // to black, then the black fades over the library.
        div()
            .id("player-gliding")
            .size_full()
            .relative()
            // Minimized, it draws its own bar.
            .when(self.placement != Placement::Mini, |this| {
                this.child(
                    self.mini_bar(full, window, cx)
                        .absolute()
                        .left_0()
                        .bottom_0()
                        .w_full(),
                )
            })
            .when(!page, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(rgb(theme::VIDEO_BACKDROP))
                        .opacity(motion.black),
                )
            })
            .child(player)
            .child(self.gliding_video(motion, panel_shown, window))
    }

    /// The video over the whole window, with the panel of the tracks beside or under
    /// it, and how far that panel is open, as `motion` moves it: shrunk by a finger,
    /// then a little down.
    fn full_screen(
        &mut self,
        motion: Motion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (gpui::Stateful<gpui::Div>, f32) {
        let viewport = window.viewport_size();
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
        // Also while a finger holds it all the way down: what follows the finger must
        // see it let go.
        let queue_drawn = queue_shown > 0.0 || self.queue_drag.is_some();
        let view = cx.entity();
        let touches = self.touches.clone();
        let framing = self
            .media
            .as_ref()
            .map(|media| media.chosen.framing)
            .unwrap_or_default();
        let cues = (self.media.as_ref())
            .map(|media| media.player.subtitles().to_vec())
            .unwrap_or_default();
        let subtitle_settings = self.settings.read(cx).data().subtitles.clone();
        let safe = window.insets().safe_area;
        let statistics = (self.media.as_ref())
            .filter(|_| self.settings.read(cx).data().playback.statistics)
            .map(|media| &media.player);
        // Where the picture ends in the area of the video, which the panel shrinks.
        let area = video_area(viewport, self.panel_place(window), panel_shown);
        let picture_bottom = self.picture.as_ref().map(|picture| {
            let bounds = Bounds::new(Point::default(), area);
            let placed = framing::place(
                &framing,
                picture.size,
                self.black_bars(),
                bounds,
                window.scale_factor(),
            );
            placed.visible.bottom()
        });
        let (gliding, moving) = (motion.gliding(), motion.moving());
        let shrunk = scaled(
            Bounds::new(Point::default(), area),
            1.0 - SHRINK * motion.shrunk(),
        );
        let video_area = div()
            .id("video-area")
            .relative()
            .flex_1()
            .overflow_hidden()
            .when(!gliding, |this| {
                this.child(
                    div()
                        .absolute()
                        .left(shrunk.origin.x)
                        .top(shrunk.origin.y + motion.drop())
                        .w(shrunk.size.width)
                        .h(shrunk.size.height)
                        .child(video(self.picture.clone(), framing, self.black_bars())),
                )
            })
            .when(!moving, |this| {
                this.child(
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
            })
            .child(
                touch_area(touches.video, {
                    let view = view.clone();
                    move |event, bounds, window, cx| {
                        view.update(cx, |view, cx| {
                            view.touched(event, bounds, gesture::SLOP, window, cx)
                        });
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
            // Under the queue, which keeps only the title of the controls over it. The
            // buttons are gone as soon as it starts to rise, and back only at the end.
            .when(controls_shown > 0.0, |area| {
                let buttons = 1.0 - (queue_shown / queue::BUTTONS_GONE).clamp(0.0, 1.0);
                let shown = controls_shown * buttons;
                let title = !queue_drawn;
                area.child(controls::overlay(self, Room::Screen, title, window, cx).opacity(shown))
            })
            .child(self.slides_on_buttons(cx))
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
                        .child(ui::statistics::overlay(player)),
                )
            })
            .when(queue_drawn, |area| {
                area.child(queue::shade(queue_shown, touches.queue.clone(), cx))
                    .child(queue::sheet(self, queue_shown, window, cx))
                    .child(
                        controls::title_bar(self, Room::Screen, window, cx)
                            .opacity(controls_shown.max(queue_shown)),
                    )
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
                    self.panel_place(window),
                    panel_shown,
                    window,
                    cx,
                ))
            });
        (player, panel_shown)
    }

    /// Upright: the video in its box under the status bar, then its title and the
    /// queue, or the panel of the tracks over them, as `motion` moves them: the video
    /// swelled upward, or growing over the whole window as the queue goes
    /// down, or the queue going down as it fades, minimized.
    fn watch_page(
        &mut self,
        motion: Motion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (gliding, moving, expansion) = (motion.gliding(), motion.moving(), motion.expansion);
        let viewport = window.viewport_size();
        let video_box = self.video_box(window);
        if let Some(tab) = self.panel {
            self.panel_tab = tab;
        }
        let panel_shown = match self.panel_drag {
            Some(shown) => shown,
            None => (self.panel_shown).follow(self.panel.is_some(), window, cx),
        };
        let panel_tab = self.panel_tab;
        // Out of its box, the video leaves the panel of the tracks its room.
        let swell = 1.0 + SWELL * motion.zoomed();
        let video_bounds = swelled_up(self.raised_bounds(motion, panel_shown, window), swell);
        let way = Way {
            from: swelled_up(video_box, swell),
            to: swelled_up(self.full_bounds(panel_shown, window), swell),
            amount: expansion,
        };
        let under_height = viewport.height - video_box.bottom();
        // On its way to or from minimized, the queue stays under the video.
        let under_top = match gliding {
            true => {
                let raised = self.raised_bounds(motion, 0.0, window);
                between(self.thumbnail_bounds(window), raised, motion.full).bottom()
            }
            false => video_box.bottom() + under_height * expansion,
        };
        // The panel of the tracks does not go down with the queue as the video grows:
        // the video keeps out of it.
        let panel_top = match gliding {
            true => under_top,
            false => video_box.bottom(),
        };
        let controls_shown = (self.controls_presence).follow(self.controls.shown, window, cx);
        let view = cx.entity();
        let touches = self.touches.clone();
        let framing = (self.media.as_ref())
            .map(|media| media.chosen.framing)
            .unwrap_or_default();
        let cues = (self.media.as_ref())
            .map(|media| media.player.subtitles().to_vec())
            .unwrap_or_default();
        let subtitle_settings = self.settings.read(cx).data().subtitles.clone();
        let statistics = (self.media.as_ref())
            .filter(|_| self.settings.read(cx).data().playback.statistics)
            .map(|media| &media.player);
        let area = video_bounds.size;
        let picture_bottom = self.picture.as_ref().map(|picture| {
            let bounds = Bounds::new(Point::default(), area);
            let placed = framing::place(
                &framing,
                picture.size,
                self.black_bars(),
                bounds,
                window.scale_factor(),
            );
            placed.visible.bottom()
        });
        let video_area = div()
            .id("video-area")
            .absolute()
            .left(video_bounds.origin.x)
            .top(video_bounds.origin.y)
            .w(area.width)
            .h(area.height)
            .overflow_hidden()
            .when(!gliding, |area| {
                area.bg(rgb(theme::VIDEO_BACKDROP)).child(video_on_way(
                    self.picture.clone(),
                    framing,
                    self.black_bars(),
                    way,
                ))
            })
            .when(!moving, |this| {
                this.child(
                    div().absolute().inset_0().child(
                        Subtitles::new(&cues, &subtitle_settings, area.height)
                            .raised(match self.controls.shown {
                                true => px(40.0),
                                false => Pixels::ZERO,
                            })
                            .when_some(picture_bottom, |subtitles, bottom| {
                                subtitles.under_picture(bottom, area.height)
                            }),
                    ),
                )
            })
            .child(
                touch_area(touches.video, {
                    let view = view.clone();
                    move |event, bounds, window, cx| {
                        view.update(cx, |view, cx| {
                            view.touched(event, bounds, gesture::SLOP, window, cx)
                        });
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
                area.child(
                    controls::overlay(self, Room::Box, true, window, cx).opacity(controls_shown),
                )
            })
            .child(self.slides_on_buttons(cx))
            .when_some(self.level, |area, level| {
                area.child(level.render(touches.gauge.clone(), view.clone()))
            })
            .when_some(statistics, |area, player| {
                area.child(
                    div()
                        .absolute()
                        .top(px(56.0))
                        .left_0()
                        .child(ui::statistics::overlay(player)),
                )
            });
        let pulled_by = cx.entity().downgrade();
        div()
            .id("player")
            .size_full()
            .relative()
            // As dark as the video, and over the library on its way to or from it.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgb(theme::VIDEO_BACKDROP))
                    .opacity(motion.black),
            )
            // The page under the status bar, which darkens as the video grows over it,
            // and fades to black on its way down.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(video_box.top())
                    .w_full()
                    .bottom_0()
                    .bg(rgb(theme::SURFACE_100))
                    .opacity(motion.content * (1.0 - expansion)),
            )
            .child(
                div()
                    .id("under-video")
                    .absolute()
                    .left_0()
                    .top(under_top)
                    .w_full()
                    .h(under_height)
                    .opacity(motion.content * (1.0 - expansion))
                    .flex()
                    .flex_col()
                    // Before the queue, which would scroll.
                    .child(
                        canvas(
                            |bounds, window, _| {
                                window.insert_hitbox(bounds, HitboxBehavior::Normal)
                            },
                            move |_, hitbox, window, _| {
                                let view = pulled_by.clone();
                                window.on_mouse_event(
                                    move |event: &ScrollEvent, phase, window, cx| {
                                        if phase != DispatchPhase::Capture {
                                            return;
                                        }
                                        // Not under what covers the player.
                                        let inside = hitbox.should_handle_scroll(window);
                                        let _ = view.update(cx, |view, cx| {
                                            if view.pulled(event, inside, window, cx) {
                                                cx.stop_propagation();
                                                // What the finger pulled does not fling.
                                                if event.touch_phase == TouchPhase::Ended {
                                                    window.prevent_default();
                                                }
                                            } else if view.page_pushed(
                                                Page::Queue,
                                                event,
                                                inside,
                                                window,
                                                cx,
                                            ) {
                                                // It flings on, to the list.
                                                cx.stop_propagation();
                                            }
                                        });
                                    },
                                );
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        queue::list(
                            self,
                            false,
                            Some(self.watch_title(cx).into_any_element()),
                            window,
                            cx,
                        )
                        .pb(window.insets().safe_area.bottom + px(16.0)),
                    ),
            )
            // Kept while a finger slides it, for the finger to let go of it.
            .when(panel_shown > 0.0 || self.panel_drag.is_some(), |this| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(panel_top)
                        .w_full()
                        .h(under_height)
                        .opacity(motion.content)
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .bottom_0()
                                .w_full()
                                .child(tracks::panel(
                                    self,
                                    panel_tab,
                                    self.panel_place(window),
                                    panel_shown,
                                    window,
                                    cx,
                                )),
                        ),
                )
            })
            .child(video_area)
    }

    /// The title of the media and its folder, under its box, at the top of the queue. A
    /// finger held on it copies the title, to search for it.
    fn watch_title(&self, cx: &mut Context<Self>) -> gpui::Div {
        let (title, folder) = match (&self.media, &self.message) {
            (Some(media), _) => (media.title.clone(), media.folder.clone()),
            (None, Some(_)) => ("Cannot play".into(), SharedString::default()),
            (None, None) => ("Opening…".into(), SharedString::default()),
        };
        let player = cx.entity().downgrade();
        let copied = title.clone();
        div()
            .relative()
            .flex_none()
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_1()
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .line_clamp(2)
                    .text_lg()
                    .text_color(rgb(theme::INK))
                    .child(title),
            )
            .when(!folder.is_empty(), |header| {
                header.child(
                    div()
                        .truncate()
                        .text_sm()
                        .text_color(rgb(theme::MUTED))
                        .child(folder),
                )
            })
            .child(
                long_press_area(move |window, cx| {
                    java::copy_text(&copied);
                    let _ = player.update(cx, |view, cx| view.show_controls(window, cx));
                })
                .absolute()
                .inset_0(),
            )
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
        // On its way to its box, the page with the queue comes up around the video.
        let page = (full > 0.0 && self.rises_to_page(window))
            .then(|| self.render_raised(full, window, cx));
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
                        .map(|this| match page {
                            Some(page) => this.child(page),
                            None => this
                                .child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .bg(rgb(theme::VIDEO_BACKDROP))
                                        .opacity(full),
                                )
                                .child(self.gliding_video(
                                    Motion {
                                        full,
                                        ..Motion::STILL
                                    },
                                    panel,
                                    window,
                                )),
                        }),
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
                                thumbnail.child(video(
                                    self.picture.clone(),
                                    framing,
                                    self.black_bars(),
                                ))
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
                            ui::icons::icon!("pause")
                        } else {
                            ui::icons::icon!("play")
                        },
                        controls::BUTTON,
                        cx,
                        |view, window, cx| view.toggle_play(window, cx),
                    ))
                    .child(controls::round_button(
                        "mini-close",
                        ui::icons::icon!("close"),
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
            (Placement::Watch | Placement::Full(_), _, Some(full)) => full,
            _ => {
                let raised = self.placement != Placement::Mini && !self.leaving;
                (self.full).follow(raised, window, cx)
            }
        };
        if self.leaving && full <= 0.0 {
            // Down where it is drawn minimized.
            cx.defer_in(window, |view, window, cx| {
                if view.leaving {
                    view.place(Placement::Mini, window, cx);
                }
            });
        }
        match self.placement {
            Placement::Full(_) | Placement::Watch => {
                self.render_raised(full, window, cx).into_any_element()
            }
            Placement::Mini => self.render_mini(full, window, cx).into_any_element(),
        }
    }
}

/// Where the minimized player goes once raised: as the window is turned now, in full
/// screen sideways, in its box upright.
fn raised_to(window: &Window) -> Placement {
    match is_sideways(window) {
        true => Placement::Full(Turn::Sideways),
        false => Placement::Watch,
    }
}

/// How the screen turns in `placement`, coming from `before`, the window `sideways` or
/// not: upright out of full screen until the phone is too, and minimized as it was.
fn rotation(before: Placement, placement: Placement, sideways: bool) -> java::Rotation {
    match (before, placement) {
        (_, Placement::Mini) if sideways => java::Rotation::SidewaysUntilUpright,
        (Placement::Full(_), Placement::Watch) => java::Rotation::UprightUntilHeld,
        (_, Placement::Full(Turn::Upright)) => java::Rotation::Upright,
        (_, Placement::Full(Turn::Sideways)) => java::Rotation::Sideways,
        (_, Placement::Full(Turn::System) | Placement::Watch | Placement::Mini) => {
            java::Rotation::System
        }
    }
}

/// `bounds` made `factor` times as big, around their middle.
fn scaled(bounds: Bounds<Pixels>, factor: f32) -> Bounds<Pixels> {
    let grown = size(bounds.size.width * factor, bounds.size.height * factor);
    let origin = bounds.origin
        - gpui::point(
            (grown.width - bounds.size.width) / 2.0,
            (grown.height - bounds.size.height) / 2.0,
        );
    Bounds::new(origin, grown)
}

/// `bounds` grown by `factor` upward and on both sides, its bottom where it was: the
/// video swells toward full screen over the status bar, not over the queue.
fn swelled_up(bounds: Bounds<Pixels>, factor: f32) -> Bounds<Pixels> {
    let grown = scaled(bounds, factor);
    let origin = gpui::point(grown.origin.x, bounds.bottom() - grown.size.height);
    Bounds::new(origin, grown.size)
}

/// The bounds `amount` of the way from `from`, 0, to `to`, 1.
fn between(from: Bounds<Pixels>, to: Bounds<Pixels>, amount: f32) -> Bounds<Pixels> {
    let at = |from: Pixels, to: Pixels| from + (to - from) * amount;
    Bounds::new(
        gpui::point(
            at(from.origin.x, to.origin.x),
            at(from.origin.y, to.origin.y),
        ),
        size(
            at(from.size.width, to.size.width),
            at(from.size.height, to.size.height),
        ),
    )
}

fn is_sideways(window: &Window) -> bool {
    let viewport = window.viewport_size();
    viewport.width > viewport.height
}

/// The room of the video in the whole window, of that size, when the panel of the
/// tracks at `place` is that far open, from 0 to 1.
fn video_area(mut viewport: Size<Pixels>, place: tracks::Place, panel: f32) -> Size<Pixels> {
    match place {
        tracks::Place::Beside(width) => viewport.width -= width * panel,
        tracks::Place::Under(height) => viewport.height -= height * panel,
    }
    viewport
}

/// Draws the picture in the space there is, as `framing` says, which can leave out
/// the black `bars` written in it.
fn video(picture: Option<Picture>, framing: Framing, bars: Option<Bars>) -> impl IntoElement {
    placed_video(picture, move |size, bounds, scale| {
        framing::place(&framing, size, bars, bounds, scale)
    })
}

/// The same, on its `way`, in the window: the picture itself moves and grows evenly from
/// one end to the other. Placed in the space there is at each step, it would first move
/// without changing size, until its sides and no longer its height are what fits.
fn video_on_way(
    picture: Option<Picture>,
    framing: Framing,
    bars: Option<Bars>,
    way: Way,
) -> impl IntoElement {
    placed_video(picture, move |size, _, scale| {
        let place = |bounds| framing::place(&framing, size, bars, bounds, scale);
        let (from, to) = (place(way.from), place(way.to));
        Placed {
            picture: between(from.picture, to.picture, way.amount),
            visible: between(from.visible, to.visible, way.amount),
        }
    })
}

/// Draws the picture where `place` says, from its size, the space there is and the scale
/// of the window.
fn placed_video(
    picture: Option<Picture>,
    place: impl FnOnce(Size<f32>, Bounds<Pixels>, f32) -> Placed + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let Some(Picture { source, size }) = picture else {
                return;
            };
            let Placed {
                picture: area,
                visible,
            } = place(size, bounds, window.scale_factor());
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
