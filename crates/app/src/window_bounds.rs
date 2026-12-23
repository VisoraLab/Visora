//! Where to open the window: where it was closed.

use gpui::{App, Bounds, Pixels, Size, Window, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};

const USUAL: Size<Pixels> = size(px(1280.0), px(720.0));
/// The window cannot be smaller.
pub const SMALLEST: Size<Pixels> = size(px(640.0), px(360.0));

/// The bounds of a window, in pixels of the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedBounds {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    maximized: bool,
}

impl SavedBounds {
    /// Full screen is for a video: the window opens as it was before.
    pub fn of(bounds: WindowBounds) -> Self {
        let maximized = matches!(bounds, WindowBounds::Maximized(_));
        let Bounds { origin, size } = bounds.get_bounds();
        Self {
            x: origin.x.into(),
            y: origin.y.into(),
            width: size.width.into(),
            height: size.height.into(),
            maximized,
        }
    }

    /// Follows the window, except in full screen: it keeps where the window was
    /// before, maximized or not, which full screen bounds do not say.
    pub fn follow(&mut self, window: &Window) {
        if !window.is_fullscreen() {
            *self = Self::of(window.window_bounds());
        }
    }
}

/// In the middle of the screen if nothing is saved, or if the screen where the
/// window was is not there anymore.
pub fn initial(saved: Option<SavedBounds>, cx: &App) -> WindowBounds {
    let centered = |size, cx: &App| Bounds::centered(None, size, cx);
    restore(saved, SMALLEST, centered(USUAL, cx), centered, cx)
}

/// Where `saved` says, at least `smallest`. Else at `first`, or placed by
/// `elsewhere` if the screen where the window was is not there anymore.
pub fn restore(
    saved: Option<SavedBounds>,
    smallest: Size<Pixels>,
    first: Bounds<Pixels>,
    elsewhere: impl FnOnce(Size<Pixels>, &App) -> Bounds<Pixels>,
    cx: &App,
) -> WindowBounds {
    let Some(saved) = saved else {
        return WindowBounds::Windowed(first);
    };
    let bounds = Bounds::new(
        point(px(saved.x), px(saved.y)),
        size(px(saved.width), px(saved.height)).max(&smallest),
    );
    let is_visible = (cx.displays().iter()).any(|display| display.bounds().intersects(&bounds));
    let bounds = match is_visible {
        true => bounds,
        false => elsewhere(bounds.size, cx),
    };
    match saved.maximized {
        true => WindowBounds::Maximized(bounds),
        false => WindowBounds::Windowed(bounds),
    }
}
