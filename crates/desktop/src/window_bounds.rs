//! Where to open the window: where it was closed.

pub use common::window_bounds::SavedBounds;
use gpui::{App, Bounds, Pixels, Size, Window, WindowBounds, point, px, size};

const USUAL: Size<Pixels> = size(px(1280.0), px(720.0));
/// The window cannot be smaller.
pub const SMALLEST: Size<Pixels> = size(px(640.0), px(360.0));

/// Where `bounds` are. Full screen is for a video: the window opens as it was before.
pub fn saved(bounds: WindowBounds) -> SavedBounds {
    let maximized = matches!(bounds, WindowBounds::Maximized(_));
    let Bounds { origin, size } = bounds.get_bounds();
    SavedBounds {
        x: origin.x.into(),
        y: origin.y.into(),
        width: size.width.into(),
        height: size.height.into(),
        maximized,
    }
}

/// Follows `window` in `saved`, except in full screen: it keeps where the window
/// was before, maximized or not, which full screen bounds do not say.
pub fn follow(saved: &mut SavedBounds, window: &Window) {
    if !window.is_fullscreen() {
        *saved = self::saved(window.window_bounds());
    }
}

/// What `saved` says, whether that screen is still there or not.
pub fn bounds(saved: SavedBounds) -> Bounds<Pixels> {
    Bounds::new(
        point(px(saved.x), px(saved.y)),
        size(px(saved.width), px(saved.height)),
    )
}

/// Where `saved` says. In the middle of the screen if nothing is saved, or if the screen
/// where the window was is not there anymore.
pub fn initial(saved: Option<SavedBounds>, cx: &App) -> WindowBounds {
    let Some(saved) = saved else {
        return WindowBounds::Windowed(Bounds::centered(None, USUAL, cx));
    };
    let mut bounds = bounds(saved);
    bounds.size = bounds.size.max(&SMALLEST);
    let is_visible = (cx.displays().iter()).any(|display| display.bounds().intersects(&bounds));
    if !is_visible {
        bounds = Bounds::centered(None, bounds.size, cx);
    }
    match saved.maximized {
        true => WindowBounds::Maximized(bounds),
        false => WindowBounds::Windowed(bounds),
    }
}
