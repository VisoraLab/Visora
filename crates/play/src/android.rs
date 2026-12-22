//! Entry point on Android: for now, only a window painted with one color, to
//! check that the application builds, installs and starts on a phone.

use std::num::NonZeroU32;
use std::rc::Rc;

use anyhow::{Context as _, Result, anyhow};
use log::{LevelFilter, error, info};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::android::EventLoopBuilderExtAndroid as _;
use winit::platform::android::activity::AndroidApp;
use winit::window::{Window, WindowId};

/// Painted over the whole window, as `0x00RRGGBB`.
const COLOR: u32 = 0x0020_6080;

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

#[derive(Default)]
struct App {
    /// Only between `resumed` and `suspended`: Android destroys the surface of
    /// the window when the application goes to the background.
    window: Option<(Rc<Window>, Surface)>,
    /// First fatal error from the event loop, reported by `android_main`.
    error: Option<anyhow::Error>,
}

impl App {
    fn create_window(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let window = Rc::new(
            event_loop
                .create_window(Window::default_attributes())
                .context("cannot create window")?,
        );
        let context =
            softbuffer::Context::new(window.clone()).map_err(|e| anyhow!("softbuffer: {e}"))?;
        let surface =
            Surface::new(&context, window.clone()).map_err(|e| anyhow!("softbuffer: {e}"))?;
        info!("window of {:?}", window.inner_size());
        self.window = Some((window, surface));
        Ok(())
    }

    fn redraw(&mut self) -> Result<()> {
        let Some((window, surface)) = &mut self.window else {
            return Ok(());
        };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(());
        };
        surface
            .resize(w, h)
            .map_err(|e| anyhow!("softbuffer resize: {e}"))?;
        let mut buffer = surface
            .buffer_mut()
            .map_err(|e| anyhow!("softbuffer buffer: {e}"))?;
        buffer.fill(COLOR);
        buffer
            .present()
            .map_err(|e| anyhow!("softbuffer present: {e}"))?;
        Ok(())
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
            WindowEvent::CloseRequested => event_loop.exit(),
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
}

/// Called by Android, through `android-activity`, on a thread of its own.
#[allow(unsafe_code)]
// SAFETY: `android-activity` looks this symbol up by name and calls it once;
// nothing else in the program is named `android_main`.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(LevelFilter::Info)
            .with_tag("play"),
    );
    if let Err(e) = run(app) {
        error!("{e:#}");
    }
}

fn run(app: AndroidApp) -> Result<()> {
    let event_loop = EventLoop::builder()
        .with_android_app(app)
        .build()
        .context("cannot create the event loop")?;
    let mut handler = App::default();
    event_loop
        .run_app(&mut handler)
        .context("event loop failed")?;
    handler.error.map_or(Ok(()), Err)
}
