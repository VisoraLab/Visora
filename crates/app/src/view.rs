//! The player: shows the video and turns clicks and keys into commands.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use engine::subtitles::{self as engine_subtitles, SubtitleFile, TrackId};
use engine::{Chapter, Options, Player, State, VideoFrame};
use gpui::{
    AnyElement, AppContext as _, Context, Corners, EventEmitter, ImageFrame,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Point, Render, RenderImage, ScrollDelta,
    ScrollEvent, SharedString, Size, StatefulInteractiveElement as _, Styled as _, Task, Window,
    canvas, div, prelude::FluentBuilder as _, px, rgb, rgba, size,
};
use log::{error, info, warn};

use crate::awake::Awake;
use crate::controls::{self, Slider, Status, glyph};
use crate::dialog::{self, Wanted};
use crate::icons::icon;
use crate::tracks::{self, Selection, Tab, Tracks};
use crate::{layout, subtitles, theme};

/// The cursor, and in full screen the bar, disappear after that long without a move.
const HIDE_AFTER: Duration = Duration::from_secs(3);
/// How far playback goes, in seconds, before its position is sent again.
const REPORT_EVERY: f64 = 5.0;
/// Volume change for one notch of the mouse wheel.
const WHEEL_STEP: f32 = 0.05;
/// How many pixels of a touchpad are worth one notch.
const WHEEL_PIXELS: f32 = 40.0;
/// Space between the video and the edges of the window.
const FRAME: Pixels = px(6.0);
/// Radius of the corners of the video.
const CORNER: Pixels = px(8.0);
const MINI_WIDTH: Pixels = px(292.0);
/// At least the height of the card of [`Placement::Mini`], with its margins.
pub const MINI_HEIGHT: Pixels = px(270.0);

/// The picture on screen.
#[derive(Clone)]
struct Picture {
    source: Source,
    /// Its proportions once displayed.
    size: Size<f32>,
}

#[derive(Clone)]
enum Source {
    /// In main memory, copied to the GPU once.
    Image(Arc<RenderImage>),
    /// Decoded by the GPU, and never copied.
    #[cfg(target_os = "linux")]
    Surface(Arc<gpui::DmaBufFrame>),
}

/// How the player is displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// The main content of the window.
    Main,
    /// A small card, above the library.
    Mini,
}

#[derive(Debug, Clone)]
pub enum PlayerEvent {
    /// Another media was opened, or it was closed: see [`PlayerView::media`].
    MediaChanged,
    /// Playback moved on: sent from time to time, and when it stops.
    Progress(Position),
    /// The user wants to leave [`Placement::Mini`].
    Expand,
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
    title: SharedString,
    /// Name of the folder of the file.
    folder: Option<SharedString>,
    picture: Option<Picture>,
    /// The file being opened. Opening another one cancels it.
    opening: Option<Task<()>>,
    /// Subtitle files being read for the current media.
    reading: Vec<Task<()>>,
    /// What the panel of tracks shows, if it is open.
    tracks_open: Option<Tab>,
    /// An error to show, until the next click or key.
    message: Option<SharedString>,
    volume: f32,
    muted: bool,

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
    /// The user only wants the video, without anything around it.
    hides_ui: bool,
    /// The mouse is over the video, and not over something that covers it.
    over_video: bool,
    hide: Option<Task<()>>,
    mouse: Point<Pixels>,
    dragged: Option<Slider>,
    scrub: Option<Scrub>,
}

impl PlayerView {
    pub fn new() -> Self {
        Self {
            placement: Placement::Main,
            player: None,
            media: None,
            can_resume: false,
            title: crate::NAME.into(),
            folder: None,
            picture: None,
            opening: None,
            reading: Vec::new(),
            tracks_open: None,
            message: None,
            volume: 1.0,
            muted: false,
            timer: None,
            stopped: false,
            awake: None,
            shown_quarter: 0,
            reported: 0.0,
            bars_visible: true,
            hides_ui: false,
            over_video: false,
            hide: None,
            mouse: Point::default(),
            dragged: None,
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

    pub fn chapters(&self) -> &[Chapter] {
        (self.player.as_ref()).map_or(&[], |player| &player.info().chapters)
    }

    /// Without a media, offers to play `path`: [`PlayerEvent::Resume`] follows
    /// if the user accepts.
    pub fn offer(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.player.is_none() && self.opening.is_none() {
            self.can_resume = true;
            self.set_names(path);
            cx.notify();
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

    /// Whether only the video is to be shown. Never in [`Placement::Mini`].
    pub fn hides_ui(&self) -> bool {
        self.hides_ui
    }

    pub fn toggle_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hides_ui = !self.hides_ui;
        self.show_tracks(None, window, cx);
    }

    pub fn set_placement(&mut self, placement: Placement, cx: &mut Context<Self>) {
        self.placement = placement;
        if placement == Placement::Mini {
            self.tracks_open = None;
            self.hides_ui = false;
        }
        cx.notify();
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
        *self = Self {
            placement: self.placement,
            volume: self.volume,
            muted: self.muted,
            ..Self::new()
        };
        window.set_window_title(crate::NAME);
        cx.emit(PlayerEvent::MediaChanged);
        cx.notify();
    }

    /// Opens `path` in the background, then replaces what is playing. Starts
    /// from `position`, in seconds.
    pub fn open(
        &mut self,
        path: PathBuf,
        position: Option<f64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.message = None;
        self.can_resume = false;
        let opening = cx.background_spawn({
            let path = path.clone();
            async move {
                let options = Options {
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
                        view.start(player, &path, window, cx);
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.report(cx); // of the previous media
        player.set_volume(self.volume);
        player.set_muted(self.muted);
        self.reported = player.position(Instant::now());
        self.player = Some(player);
        self.show_picture(None, window, cx);
        self.scrub = None;
        self.dragged = None;
        self.reading.clear(); // meant for the previous media
        self.find_subtitles(path, window, cx);
        let media = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        self.set_names(&media);
        self.media = Some(media);
        cx.emit(PlayerEvent::MediaChanged);
        window.set_window_title(&format!("{} - {}", self.title, crate::NAME));
        self.show_bars(window, cx);
        self.tick(window, cx);
    }

    /// Lists the subtitle files that go with `media`, without showing them.
    fn find_subtitles(&mut self, media: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let media = media.to_owned();
        let files = cx.background_spawn(async move {
            let open = |path: PathBuf| {
                SubtitleFile::open(&path)
                    .inspect_err(|e| warn!("ignoring subtitles: {e}"))
                    .ok()
            };
            let found = engine_subtitles::beside(&media).into_iter();
            found.filter_map(open).collect::<Vec<_>>()
        });
        self.reading
            .push(cx.spawn_in(window, async move |view, cx| {
                let files = files.await;
                let _ = view.update(cx, |view, cx| {
                    if let Some(player) = &mut view.player {
                        for file in files {
                            player.add_subtitles(file);
                        }
                        cx.notify();
                    }
                });
            }));
    }

    /// Reads a subtitle file and shows it.
    pub fn open_subtitles(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let file = cx.background_spawn(async move { SubtitleFile::open(path) });
        self.reading
            .push(cx.spawn_in(window, async move |view, cx| {
                let result = file.await;
                let _ = view.update_in(cx, |view, window, cx| match result {
                    Ok(file) => {
                        let track = view
                            .player
                            .as_mut()
                            .map(|player| player.add_subtitles(file));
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

    /// The tracks of the media, for one of the tabs.
    pub fn tracks(&self, tab: Tab) -> Tracks {
        Tracks::new(tab, self.player.as_ref())
    }

    pub fn select(&mut self, selection: Selection, window: &mut Window, cx: &mut Context<Self>) {
        match selection {
            Selection::Audio(track) => {
                self.command(window, cx, |player| player.select_audio(track));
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
    }

    /// Shows `tab` in the panel of tracks, or closes it if it already does.
    pub fn toggle_tracks(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.tracks_open != Some(tab);
        self.show_tracks(open.then_some(tab), window, cx);
    }

    /// Opens the panel of tracks on a tab, or closes it.
    pub fn show_tracks(&mut self, tab: Option<Tab>, window: &mut Window, cx: &mut Context<Self>) {
        self.tracks_open = tab;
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
                #[cfg(target_os = "linux")]
                Source::Surface(_) => {} // GPUI knows when it is done with it
            }
        }
    }

    /// Makes a frame ready to be drawn. `None` if that is not possible.
    fn picture(&mut self, frame: VideoFrame, window: &Window) -> Option<Picture> {
        let (width, height) = (frame.width, frame.height);
        let pixels = match frame.picture {
            engine::Picture::Pixels(pixels) => Ok(pixels),
            #[cfg(target_os = "linux")]
            engine::Picture::Surface(surface) => {
                match crate::surface::share(&surface, width, height) {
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

        let poll = player.poll(now);
        let (changed, mut deadline, ended) = (poll.changed, poll.next_deadline, poll.ended);
        if poll.subtitles_changed {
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
                // Not when the user only looks at the end.
                if self.scrub.is_none() && !player.is_paused() {
                    cx.emit(PlayerEvent::Ended);
                }
            }
            self.show_bars(window, cx);
        }
        self.stopped = ended;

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

    fn set_volume(
        &mut self,
        volume: f32,
        muted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.volume = volume.clamp(0.0, 1.0);
        self.muted = muted;
        if let Some(player) = &mut self.player {
            player.set_volume(self.volume);
            player.set_muted(muted);
        }
        self.show_bars(window, cx);
        cx.notify();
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

    // Sliders.

    pub fn dragged(&self) -> Option<Slider> {
        self.dragged
    }

    pub fn start_drag(
        &mut self,
        slider: Slider,
        to: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        self.dragged = Some(slider);
        self.drag_to(to, window, cx);
    }

    pub fn drag_to(&mut self, to: f32, window: &mut Window, cx: &mut Context<Self>) {
        match self.dragged {
            Some(Slider::Volume) => self.set_volume(to, false, window, cx),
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

    pub fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dragged = None;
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

    // Bars and cursor.

    fn show_bars(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.bars_visible {
            self.bars_visible = true;
            cx.notify();
        }
        self.hide = Some(cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(HIDE_AFTER).await;
            let _ = view.update_in(cx, |view, window, cx| view.hide_bars(window, cx));
        }));
    }

    fn hide_bars(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_picture = self.picture.is_some();
        // GPUI believes the mouse is in the top left corner until it enters.
        let elsewhere = !self.over_video && window.is_window_hovered();
        let busy = elsewhere || self.tracks_open.is_some() || self.dragged.is_some();
        if self.placement == Placement::Main && has_picture && self.is_playing() && !busy {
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
        if self.message.take().is_some() || self.tracks_open.take().is_some() {
            cx.notify();
        } else if event.click_count == 2 {
            window.toggle_fullscreen();
        }
    }

    fn scrolled(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let notches = match event.delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(pixels) => pixels.y / px(WHEEL_PIXELS),
        };
        if notches != 0.0 {
            self.set_volume(self.volume + notches * WHEEL_STEP, false, window, cx);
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
        match event.keystroke.key.as_str() {
            "left" => self.seek_by(-10.0, window, cx),
            "right" => self.seek_by(10.0, window, cx),
            "down" => self.seek_by(-60.0, window, cx),
            "up" => self.seek_by(60.0, window, cx),
            "home" => self.command(window, cx, |player| player.seek(0.0)),
            _ if event.is_held => {}
            "space" => self.toggle_play(window, cx),
            "m" => self.toggle_mute(window, cx),
            "f" => window.toggle_fullscreen(),
            "escape" if self.tracks_open.is_some() && !had_message => {
                self.show_tracks(None, window, cx);
            }
            "escape" if window.is_fullscreen() && !had_message => window.toggle_fullscreen(),
            "escape" if self.hides_ui && !had_message => self.toggle_ui(window, cx),
            _ => {}
        }
    }

    pub fn status(&self) -> Status {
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
            muted: self.muted,
            tracks_open: self.tracks_open,
        }
    }
}

/// Proportions of a picture once displayed.
fn display_size(width: u32, height: u32, pixel_aspect: f64) -> Size<f32> {
    size(width as f32 * pixel_aspect as f32, height as f32)
}

/// Draws a picture as large as possible, in the middle.
fn video(picture: Option<Picture>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let Some(Picture { source, size }) = picture else {
                return;
            };
            let area = layout::fit(size, bounds);
            match source {
                Source::Image(image) => {
                    if let Err(e) =
                        window.paint_image(area, area, Corners::default(), image, 0, false)
                    {
                        warn!("cannot draw the picture: {e:#}");
                    }
                }
                #[cfg(target_os = "linux")]
                Source::Surface(frame) => window.paint_surface(area, frame),
            }
        },
    )
    .size_full()
}

impl EventEmitter<PlayerEvent> for PlayerView {}

impl PlayerView {
    fn render_main(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let note = match (&self.message, &self.player) {
            (Some(message), _) => Some((message.clone(), theme::DANGER)),
            (None, _) if self.opening.is_some() => None,
            (None, None) => Some(("Drop a file here, or press Ctrl+O".into(), theme::INK)),
            (None, Some(_)) if self.picture.is_none() => Some((self.title.clone(), theme::INK)),
            _ => None,
        };
        let cues = self.player.as_ref().map_or(&[][..], Player::subtitles);
        let tracks = self.tracks_open.map(|tab| self.tracks(tab));
        let fullscreen = window.is_fullscreen();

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
                    .inset(if fullscreen { Pixels::ZERO } else { FRAME })
                    .bg(rgb(theme::SURFACE_100))
                    .child(video(self.picture.clone())),
            )
            .when(!fullscreen, |area| {
                // Pictures have square corners: this covers them.
                area.child(
                    div()
                        .absolute()
                        .size_full()
                        .border(FRAME)
                        .rounded(FRAME + CORNER)
                        .border_color(rgb(theme::SURFACE_200)),
                )
            })
            .when(!cues.is_empty(), |area| {
                // The bar covers the bottom of the video.
                let raised = if fullscreen && self.shows_bottom_bar(window) {
                    controls::BAR_OVER_VIDEO
                } else {
                    Pixels::ZERO
                };
                let height = window.viewport_size().height;
                area.child(subtitles::overlay(cues, height, raised))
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
                        .child(
                            div()
                                .px_4()
                                .py_2()
                                .rounded(px(12.0))
                                .bg(rgba(theme::PANEL))
                                .text_color(rgb(color))
                                .child(note),
                        ),
                )
            })
            .when_some(tracks, |area, tracks| {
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
                        .child(tracks::panel(&tracks, cx)),
                )
            })
            .into_any_element()
    }

    /// The video, how far it is, and its name. A click goes back to it.
    fn render_mini(&self, cx: &mut Context<Self>) -> AnyElement {
        let (name, color) = match &self.message {
            Some(message) => (message.clone(), theme::DANGER),
            None => (self.title.clone(), theme::INK),
        };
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
            .on_click(cx.listener(|view, _, _, cx| {
                cx.emit(PlayerEvent::Expand);
                if view.can_resume {
                    cx.emit(PlayerEvent::Resume);
                }
            }))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h((MINI_WIDTH - FRAME * 2.0) * (9.0 / 16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(theme::SURFACE_100))
                    .map(|area| match &self.picture {
                        Some(picture) => area.child(video(Some(picture.clone()))),
                        None => area.child(glyph(icon!("music"), theme::MUTED).size(px(40.0))),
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
            .child(controls::progress(self.status().done()).h(px(6.0)))
            .child(div().px_1().truncate().text_color(rgb(color)).child(name))
            .when_some(self.folder.clone(), |card, folder| {
                card.child(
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
            })
            .into_any_element()
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.placement {
            Placement::Main => self.render_main(window, cx),
            Placement::Mini => self.render_mini(cx),
        }
    }
}
