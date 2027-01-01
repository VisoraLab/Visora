//! The video alone, in a small window above the others (picture in picture).

#[cfg(target_os = "linux")]
use gpui::WindowDecorations;
use gpui::{
    App, AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Size, Styled as _, Subscription, Task, TitlebarOptions,
    Window, WindowBounds, WindowHandle, WindowOptions, div, point, prelude::FluentBuilder as _, px,
    size,
};

use crate::shell::Shell;
use crate::title_bar;
use crate::view::PlayerView;
use crate::window_bounds::{self, SavedBounds};

/// Of the window the first time it opens.
const FIRST_WIDTH: Pixels = px(480.0);
const SMALLEST: Size<Pixels> = size(px(200.0), px(112.0));
/// Between the window and the corner of the screen, the first time.
const MARGIN: Pixels = px(32.0);

/// How the main window was when the picture in picture opened, to open it so
/// again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainWindow {
    Windowed,
    Fullscreen,
}

/// The root of the window. Keeps the shell, whose own window is closed
/// meanwhile, and gives it the keys.
pub struct Pip {
    shell: Entity<Shell>,
    player: Entity<PlayerView>,
    bounds: SavedBounds,
    _bounds: Subscription,
    main: MainWindow,
}

impl Pip {
    /// Opens the window where it was and as large, or in a corner. It always has the
    /// proportions of the video, `aspect` being its width divided by its height.
    pub fn open(
        shell: Entity<Shell>,
        player: Entity<PlayerView>,
        saved: Option<SavedBounds>,
        aspect: f32,
        main: MainWindow,
        cx: &mut App,
    ) -> Task<anyhow::Result<WindowHandle<Self>>> {
        let aspect = aspect.max(0.1);
        let bounds = saved
            .and_then(|saved| again(saved, aspect, cx))
            .unwrap_or_else(|| corner(size(FIRST_WIDTH, FIRST_WIDTH / aspect), cx));
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(SMALLEST),
            titlebar: Some(TitlebarOptions {
                title: Some(crate::window_title().into()),
                // Only the video: the system draws nothing above it.
                appears_transparent: true,
                ..Default::default()
            }),
            app_id: Some(ui::app_info::APP_ID.into()),
            icon: crate::window_icon(cx),
            always_on_top: true,
            #[cfg(target_os = "linux")]
            window_decorations: Some(WindowDecorations::Client),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| Self::new(shell, player, main, window, cx))
        })
    }

    fn new(
        shell: Entity<Shell>,
        player: Entity<PlayerView>,
        main: MainWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Closed by the system: the video goes back to the main window.
        let weak = shell.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = weak.update(cx, Shell::leave_pip);
            false
        });
        Self {
            shell,
            player,
            bounds: window_bounds::saved(window.window_bounds()),
            _bounds: cx.observe_window_bounds(window, |pip, window, _| {
                window_bounds::follow(&mut pip.bounds, window);
            }),
            main,
        }
    }

    /// Where the window is and its size, to open it so the next time.
    pub fn bounds(&self) -> SavedBounds {
        self.bounds
    }

    pub fn main(&self) -> MainWindow {
        self.main
    }
}

impl Render for Pip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.shell.read(cx).focus_handle();
        div()
            .track_focus(&focus)
            .size_full()
            .relative()
            .on_key_down(cx.listener(|pip, event, window, cx| {
                (pip.shell).update(cx, |shell, cx| shell.key_pressed(event, window, cx));
            }))
            .on_key_up(cx.listener(|pip, event, window, cx| {
                (pip.shell).update(cx, |shell, cx| shell.key_released(event, window, cx));
            }))
            .on_mouse_move(cx.listener(|pip, event, window, cx| {
                (pip.player).update(cx, |player, cx| player.mouse_moved(event, window, cx));
            }))
            .child(self.player.clone())
            .when(title_bar::needs_borders(window), |root| {
                root.children(title_bar::resize_borders())
            })
    }
}

/// Where the window was, as large. `None` if that screen is not there anymore.
fn again(saved: SavedBounds, aspect: f32, cx: &App) -> Option<Bounds<Pixels>> {
    let was = window_bounds::bounds(saved);
    let displays = cx.displays();
    let screen = (displays.iter().map(|display| display.bounds()))
        .find(|screen| screen.contains(&was.center()))?;
    Some(aligned(
        was,
        as_large(was.size, aspect, screen.size),
        screen,
    ))
}

/// The size with the proportions `aspect` that covers as much of the screen as `was`: the
/// same one for the same video, and a likely one for a video of another shape.
fn as_large(was: Size<Pixels>, aspect: f32, screen: Size<Pixels>) -> Size<Pixels> {
    let width = (f32::from(was.width) * f32::from(was.height) * aspect).sqrt();
    let width = px(width)
        .max(SMALLEST.width)
        .max(SMALLEST.height * aspect)
        .min(screen.width)
        .min(screen.height * aspect);
    size(width, width / aspect)
}

/// Bounds of `size` on the sides of `was` that are the closest to those of `screen`: a
/// window left in a corner opens again in that corner.
fn aligned(was: Bounds<Pixels>, size: Size<Pixels>, screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let (middle, center) = (was.center(), screen.center());
    let x = match middle.x > center.x {
        true => was.right() - size.width,
        false => was.left(),
    };
    let y = match middle.y > center.y {
        true => was.bottom() - size.height,
        false => was.top(),
    };
    Bounds::new(point(x, y), size)
}

/// In the bottom right corner of the main screen.
fn corner(size: Size<Pixels>, cx: &App) -> Bounds<Pixels> {
    let Some(display) = cx.primary_display() else {
        return Bounds::centered(None, size, cx);
    };
    let screen = display.bounds();
    let origin = screen.bottom_right() - point(size.width + MARGIN, size.height + MARGIN);
    Bounds::new(origin, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_as_large_as_it_was() {
        let screen = size(px(1920.0), px(1080.0));
        let sized = |w, h, aspect| {
            let Size { width, height } = as_large(size(px(w), px(h)), aspect, screen);
            (f32::from(width).round(), f32::from(height).round())
        };
        assert_eq!(sized(800.0, 400.0, 2.0), (800.0, 400.0));
        assert_eq!(sized(800.0, 400.0, 0.5), (400.0, 800.0));
        assert_eq!(sized(400.0, 800.0, 2.0), (800.0, 400.0));
        assert_eq!(sized(200.0, 112.0, 0.5), (200.0, 400.0), "the smallest");
        assert_eq!(sized(1900.0, 950.0, 0.5), (540.0, 1080.0), "the screen");
    }

    #[test]
    fn stays_in_its_corner_with_another_size() {
        let area = |x, y, w, h| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let screen = area(0.0, 0.0, 1920.0, 1080.0);
        let usual = size(px(480.0), px(270.0));
        let bottom_right = area(1080.0, 600.0, 800.0, 450.0);
        assert_eq!(
            aligned(bottom_right, usual, screen),
            area(1400.0, 780.0, 480.0, 270.0)
        );
        let top_left = area(20.0, 30.0, 800.0, 450.0);
        assert_eq!(
            aligned(top_left, usual, screen),
            area(20.0, 30.0, 480.0, 270.0)
        );
    }
}
