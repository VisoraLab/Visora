//! Where the inside of the window is on the screen.

use gpui::{App, Pixels, Point, Window, point};

/// Where the top left corner of what the window draws is, in pixels of the
/// desktop. Wayland never tells where a window is: it is then supposed to be in
/// the middle of its screen, where compositors open it.
pub fn content_origin(window: &Window, cx: &App) -> Point<Pixels> {
    let inside = window.viewport_size();
    if cx.compositor_name() == "Wayland" {
        let screen = window.display(cx).map(|display| display.bounds());
        return screen.map_or(Point::default(), |screen| {
            let margin = (screen.size - inside) / 2.0;
            screen.origin + point(margin.width, margin.height)
        });
    }
    // The frame around: a border on each side, and a title bar at the top.
    let outer = window.bounds();
    let frame = outer.size - inside;
    let border = frame.width / 2.0;
    outer.origin + point(border, frame.height - border)
}
