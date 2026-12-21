//! Dev player: opens a media file and shows its video in a bare window.
//!
//! Usage: `play [--no-hw] <media file>`; `--no-hw` decodes on the CPU.
//!
//! No UI at all, only keys: Space plays and pauses, Left and Right move by
//! 10 s, Down and Up by 1 min, Home goes back to the start. Escape or closing
//! the window quits.
//! Logs go to stderr; set `RUST_LOG=debug` for more.

mod draw;

use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use engine::{HwMode, Options, Player, State};
use log::{debug, error, info};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

/// Window size when there is no video.
const AUDIO_ONLY_SIZE: PhysicalSize<u32> = PhysicalSize::new(640, 360);
/// How often the A/V offset is logged (at debug level).
const STATS_PERIOD: Duration = Duration::from_secs(1);

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

struct App {
    player: Player,
    title: String,
    window: Option<(Rc<Window>, Surface)>,
    ended_reported: bool,
    last_stats: Instant,
    /// First fatal error from the event loop, reported by `main`.
    error: Option<anyhow::Error>,
}

impl App {
    fn create_window(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let size = match &self.player.info().video {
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
            self.player.current_frame(),
        );
        buffer
            .present()
            .map_err(|e| anyhow!("softbuffer present: {e}"))?;
        Ok(())
    }

    fn key_pressed(&mut self, key: NamedKey, repeat: bool) {
        let target = |delta: f64| self.player.position(Instant::now()) + delta;
        match key {
            NamedKey::Space if repeat => {}
            NamedKey::Space => {
                // `play` starts again from the beginning after the end.
                let stopped = matches!(self.player.state(), State::Ended | State::Failed);
                if self.player.is_paused() || stopped {
                    self.player.play();
                } else {
                    self.player.pause();
                }
            }
            NamedKey::ArrowLeft => self.player.seek(target(-10.0)),
            NamedKey::ArrowRight => self.player.seek(target(10.0)),
            NamedKey::ArrowDown => self.player.seek(target(-60.0)),
            NamedKey::ArrowUp => self.player.seek(target(60.0)),
            NamedKey::Home => self.player.seek(0.0),
            _ => {}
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

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested
            | WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key: Key::Named(NamedKey::Escape),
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
        let now = Instant::now();
        let poll = self.player.poll(now);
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
            let dropped = self.player.dropped_frames();
            match self.player.error() {
                Some(e) => error!("playback stopped: {e}"),
                None => info!("end of stream ({dropped} late frames dropped)"),
            }
        }
        self.ended_reported = ended;
    }
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let mut options = Options::default();
    let mut path = None;
    for arg in std::env::args_os().skip(1) {
        if arg == "--no-hw" {
            options.hw = HwMode::Disabled;
        } else {
            path = Some(PathBuf::from(arg));
        }
    }
    let path = path.ok_or_else(|| anyhow!("usage: play [--no-hw] <media file>"))?;

    let player = Player::open_with(&path, options)?;
    let title = format!(
        "play — {}",
        path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned()
        )
    );

    let event_loop = EventLoop::new().context("cannot create the event loop")?;
    let mut app = App {
        player,
        title,
        window: None,
        ended_reported: false,
        last_stats: Instant::now(),
        error: None,
    };
    event_loop.run_app(&mut app).context("event loop failed")?;

    if let Some(e) = app.error {
        error!("{e:#}");
        return Err(e);
    }
    Ok(())
}
