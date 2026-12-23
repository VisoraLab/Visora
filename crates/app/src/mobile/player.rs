//! The player: the video over the whole screen. A tap pauses or resumes, and the back
//! button closes it.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use engine::{Location, Player, State, VideoFrame};
use gpui::{
    AppContext as _, AppLifecyclePhase, Bounds, Context, Corners, EventEmitter, FocusHandle,
    HardwareBufferFrame, ImageFrame, IntoElement, Render, RenderImage, Size, Subscription, Task,
    Window, actions, canvas, div, point, prelude::*, rgb, size,
};
use log::{error, info, warn};

use crate::mobile::last::{self, Last};

/// How far playback goes before the position is saved again, in seconds. Android may
/// end the process at any time once the app is in the background.
const SAVE_EVERY: f64 = 5.0;
/// The key context of the player, where the back button closes it.
pub const KEY_CONTEXT: &str = "Player";

actions!(player, [Close]);

/// Plays one media.
pub struct PlayerView {
    player: Player,
    /// The picture on screen, once decoded.
    picture: Option<Picture>,
    /// The next call to [`Self::tick`].
    timer: Option<Task<()>>,
    memory: Memory,
    focus: FocusHandle,
    _lifecycle: Subscription,
    _quit: Subscription,
}

/// Sent to the view that shows the player.
pub enum PlayerEvent {
    /// The user is done with the player.
    Closed,
}

/// A frame ready to be drawn by the GPU.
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

/// Keeps the media and the position in the private folder of the app, so that the
/// next launch plays on from there.
struct Memory {
    /// `None` if Android gave the app no folder: nothing is kept.
    folder: Option<PathBuf>,
    location: Location,
    /// The position saved last, in seconds.
    saved: f64,
}

impl PlayerView {
    /// Shows `player`, which plays `location`, from `position` in seconds if any.
    pub fn new(
        mut player: Player,
        location: Location,
        position: Option<f64>,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(position) = position {
            player.seek(position);
        }
        let memory = Memory {
            folder,
            location,
            saved: position.unwrap_or(0.0),
        };
        memory.save(cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let view = cx.weak_entity();
        let lifecycle = cx.on_app_lifecycle(move |phase, cx| {
            if phase == AppLifecyclePhase::Background {
                let _ = view.update(cx, |view, cx| view.save_position(cx));
            }
        });
        // The process is killed right after: no time for a thread to write.
        let quit = cx.on_app_quit(|view, _| {
            view.memory.saved = view.player.position(Instant::now());
            view.memory.save_now();
            async {}
        });
        cx.defer_in(window, |view, window, cx| view.tick(window, cx));
        Self {
            player,
            picture: None,
            timer: None,
            memory,
            focus,
            _lifecycle: lifecycle,
            _quit: quit,
        }
    }

    /// Saves the position and frees the picture. The view is not to be shown again.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_position(cx);
        self.timer = None;
        self.show_picture(None, window, cx);
    }

    fn toggle_play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let playing = !self.player.is_paused()
            && !matches!(self.player.state(), State::Ended | State::Failed);
        if playing {
            self.player.pause();
            self.save_position(cx);
        } else {
            self.player.play(); // from the start after the end
        }
        self.tick(window, cx);
    }

    fn save_position(&mut self, cx: &mut Context<Self>) {
        self.memory.saved = self.player.position(Instant::now());
        self.memory.save(cx);
    }

    /// Advances playback, and plans the next call. To be called after every command
    /// given to the player, which is how they take effect.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let poll = self.player.poll(now);
        let (changed, deadline, ended, position) =
            (poll.changed, poll.next_deadline, poll.ended, poll.position);
        if ended && let Some(e) = self.player.error() {
            error!("playback stopped: {e}");
        }
        if changed && let Some(frame) = self.player.take_frame() {
            let picture = self.picture(frame, window);
            self.show_picture(picture, window, cx);
            cx.notify();
        }
        if self.player.state() != State::Loading
            && (position - self.memory.saved).abs() >= SAVE_EVERY
        {
            self.memory.saved = position;
            self.memory.save(cx);
        }
        self.timer = deadline.map(|deadline| {
            let wait = deadline.saturating_duration_since(now);
            cx.spawn_in(window, async move |view, cx| {
                cx.background_executor().timer(wait).await;
                let _ = view.update_in(cx, |view, window, cx| view.tick(window, cx));
            })
        });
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
                self.player.stop_gpu_pictures();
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
}

impl Memory {
    /// Writes the media and [`Self::saved`], from a thread.
    fn save(&self, cx: &mut Context<PlayerView>) {
        let Some((folder, last)) = self.last() else {
            return;
        };
        cx.background_spawn(async move { last::save(&folder, &last) })
            .detach();
    }

    /// Writes the media and [`Self::saved`] before returning, which blocks the thread.
    fn save_now(&self) {
        if let Some((folder, last)) = self.last() {
            last::save(&folder, &last);
        }
    }

    /// What to write, and where.
    fn last(&self) -> Option<(PathBuf, Last)> {
        let folder = self.folder.clone()?;
        let last = Last {
            location: self.location.clone(),
            position: self.saved,
        };
        Some((folder, last))
    }
}

impl EventEmitter<PlayerEvent> for PlayerView {}

impl Render for PlayerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let picture = self
            .picture
            .as_ref()
            .map(|picture| (picture.source.clone(), picture.size));
        div()
            .id("player")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .bg(rgb(theme::SURFACE_100))
            .on_action(cx.listener(|_, _: &Close, _, cx| cx.emit(PlayerEvent::Closed)))
            .on_click(cx.listener(|view, _, window, cx| view.toggle_play(window, cx)))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| {
                        let Some((source, picture)) = picture else {
                            return;
                        };
                        let area = fit(picture, bounds);
                        match source {
                            Source::Image(image) => {
                                if let Err(e) = window.paint_image(
                                    area,
                                    area,
                                    Corners::default(),
                                    image,
                                    0,
                                    false,
                                ) {
                                    warn!("cannot draw the picture: {e:#}");
                                }
                            }
                            Source::Surface(frame) => window.paint_surface(area, frame),
                        }
                    },
                )
                .size_full(),
            )
    }
}

/// The largest area of the shape of `picture`, centered in `bounds`.
fn fit(picture: Size<f32>, bounds: Bounds<gpui::Pixels>) -> Bounds<gpui::Pixels> {
    let scale = (f32::from(bounds.size.width) / picture.width)
        .min(f32::from(bounds.size.height) / picture.height);
    let fitted = size(picture.width * scale, picture.height * scale).map(gpui::px);
    let origin = bounds.origin
        + point(
            (bounds.size.width - fitted.width) / 2.,
            (bounds.size.height - fitted.height) / 2.,
        );
    Bounds::new(origin, fitted)
}
