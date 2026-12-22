//! The window and its event loop, the same on the desktop and on Android.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use engine::{Player, State};
use log::{debug, error, info};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, KeyEvent, Touch, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

use crate::draw;

/// Window size when there is no video, or no media at all.
const AUDIO_ONLY_SIZE: PhysicalSize<u32> = PhysicalSize::new(640, 360);
/// How often the A/V offset is logged (at debug level).
const STATS_PERIOD: Duration = Duration::from_secs(1);
/// How far a finger can move, in pixels, and still tap rather than slide.
const TAP_SLOP: f64 = 40.0;

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

struct App {
    /// `None` when there is nothing to play: the window stays black.
    player: Option<Player>,
    title: String,
    /// Only between `resumed` and `suspended`: Android destroys the surface of
    /// the window when the application goes to the background.
    window: Option<(Rc<Window>, Surface)>,
    /// The finger on the screen and where it started, until it is lifted.
    touch: Option<(u64, PhysicalPosition<f64>)>,
    ended_reported: bool,
    last_stats: Instant,
    /// First fatal error from the event loop, reported by [`run`].
    error: Option<anyhow::Error>,
}

impl App {
    fn create_window(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let video = self.player.as_ref().and_then(|p| p.info().video.as_ref());
        let size = match video {
            Some(v) => PhysicalSize::new(v.width.max(1), v.height.max(1)),
            None => AUDIO_ONLY_SIZE,
        };
        let attrs = Window::default_attributes()
            .with_title(&self.title)
            .with_inner_size(size);
        let window = Rc::new(
            event_loop
                .create_window(attrs)
                .context("cannot create window")?,
        );
        let context =
            softbuffer::Context::new(window.clone()).map_err(|e| anyhow!("softbuffer: {e}"))?;
        let surface =
            Surface::new(&context, window.clone()).map_err(|e| anyhow!("softbuffer: {e}"))?;
        self.window = Some((window, surface));
        Ok(())
    }

    fn redraw(&mut self) -> Result<()> {
        let Some((window, surface)) = &mut self.window else {
            return Ok(());
        };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(()); // minimized
        };
        surface
            .resize(w, h)
            .map_err(|e| anyhow!("softbuffer resize: {e}"))?;
        let mut buffer = surface
            .buffer_mut()
            .map_err(|e| anyhow!("softbuffer buffer: {e}"))?;
        draw::fit(
            &mut buffer,
            size.width,
            size.height,
            self.player.as_ref().and_then(Player::current_frame),
        );
        buffer
            .present()
            .map_err(|e| anyhow!("softbuffer present: {e}"))?;
        Ok(())
    }

    fn key_pressed(&mut self, key: NamedKey, repeat: bool) {
        let Some(player) = &mut self.player else {
            return;
        };
        match key {
            NamedKey::Space if repeat => {}
            NamedKey::Space => toggle_pause(player),
            NamedKey::ArrowLeft => seek_by(player, -10.0),
            NamedKey::ArrowRight => seek_by(player, 10.0),
            NamedKey::ArrowDown => seek_by(player, -60.0),
            NamedKey::ArrowUp => seek_by(player, 60.0),
            NamedKey::Home => player.seek(0.0),
            _ => {}
        }
    }

    /// A tap on the left third goes back 10 s, on the right third forward
    /// 10 s, and in the middle plays or pauses. A slide does nothing.
    fn touched(&mut self, touch: Touch) {
        let Touch {
            phase,
            location,
            id,
            ..
        } = touch;
        match phase {
            TouchPhase::Started => self.touch = Some((id, location)),
            TouchPhase::Moved => {}
            TouchPhase::Cancelled => self.touch = None,
            TouchPhase::Ended => {
                let Some((start_id, start)) = self.touch.take() else {
                    return;
                };
                let (Some((window, _)), Some(player)) = (&self.window, &mut self.player) else {
                    return;
                };
                let moved = (location.x - start.x).hypot(location.y - start.y);
                if start_id != id || moved > TAP_SLOP {
                    return;
                }
                let third = f64::from(window.inner_size().width) / 3.0;
                if location.x < third {
                    seek_by(player, -10.0);
                } else if location.x > 2.0 * third {
                    seek_by(player, 10.0);
                } else {
                    toggle_pause(player);
                }
            }
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, err: anyhow::Error) {
        self.error.get_or_insert(err);
        event_loop.exit();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none()
            && let Err(e) = self.create_window(event_loop)
        {
            self.fail(event_loop, e);
        }
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        self.window = None;
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            // The back button of Android is `BrowserBack`.
            WindowEvent::CloseRequested
            | WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(NamedKey::Escape | NamedKey::BrowserBack),
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => event_loop.exit(),
            // `about_to_wait` runs next and polls, which applies the command.
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(key),
                        state: ElementState::Pressed,
                        repeat,
                        ..
                    },
                ..
            } => self.key_pressed(key, repeat),
            WindowEvent::Touch(touch) => self.touched(touch),
            WindowEvent::Resized(_) => {
                if let Some((window, _)) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(e) = self.redraw() {
                    self.fail(event_loop, e);
                }
            }
            _ => {}
        }
    }

    /// Called when the event loop is about to sleep: advance playback and
    /// decide when to wake up next.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(player) = &mut self.player else {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        };
        let now = Instant::now();
        let poll = player.poll(now);
        if poll.changed
            && now.duration_since(self.last_stats) >= STATS_PERIOD
            && let Some(frame) = poll.frame
        {
            // How late the picture is, compared to the clock (sound).
            debug!(
                "clock {:.3} s, video - clock = {:+.1} ms",
                poll.position,
                (frame.pts - poll.position) * 1e3
            );
            self.last_stats = now;
        }
        if poll.changed
            && let Some((window, _)) = &self.window
        {
            window.request_redraw();
        }
        let ended = poll.ended;
        match poll.next_deadline {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            // Paused or ended: sleep until the next key press.
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
        if ended && !self.ended_reported {
            let dropped = player.dropped_frames();
            match player.error() {
                Some(e) => error!("playback stopped: {e}"),
                None => info!("end of stream ({dropped} late frames dropped)"),
            }
        }
        self.ended_reported = ended;
    }
}

/// Shows `player` in a window titled `title` until it is closed. Without a
/// player, the window stays black.
pub fn run(event_loop: EventLoop<()>, player: Option<Player>, title: String) -> Result<()> {
    let mut app = App {
        player,
        title,
        window: None,
        touch: None,
        ended_reported: false,
        last_stats: Instant::now(),
        error: None,
    };
    event_loop.run_app(&mut app).context("event loop failed")?;
    match app.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn toggle_pause(player: &mut Player) {
    // `play` starts again from the beginning after the end.
    let stopped = matches!(player.state(), State::Ended | State::Failed);
    if player.is_paused() || stopped {
        player.play();
    } else {
        player.pause();
    }
}

/// Moves by `delta` seconds from the current position.
fn seek_by(player: &mut Player, delta: f64) {
    let target = player.position(Instant::now()) + delta;
    player.seek(target);
}
