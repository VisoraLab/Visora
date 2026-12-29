//! The video alone, in a small window above the others (picture in picture).

#[cfg(target_os = "linux")]
use gpui::WindowDecorations;
use gpui::{
    App, AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Size, Styled as _, Subscription, Task, TitlebarOptions,
    Window, WindowHandle, WindowOptions, div, point, prelude::FluentBuilder as _, px, size,
};

use crate::shell::Shell;
use crate::title_bar;
use crate::view::PlayerView;
use crate::window_bounds::{self, SavedBounds};

/// Of the window, the first time.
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
    /// Opens the window where it was, or in a corner with the proportions of
    /// the video, `aspect` being its width divided by its height.
    pub fn open(
        shell: Entity<Shell>,
        player: Entity<PlayerView>,
        saved: Option<SavedBounds>,
        aspect: f32,
        main: MainWindow,
        cx: &mut App,
    ) -> Task<anyhow::Result<WindowHandle<Self>>> {
        let first = size(FIRST_WIDTH, FIRST_WIDTH / aspect.max(0.1));
        let bounds = window_bounds::restore(saved, SMALLEST, corner(first, cx), corner, cx);
        let options = WindowOptions {
            window_bounds: Some(bounds),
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

    /// Where the window is, to open it there the next time.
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
            .when(
                title_bar::owns_frame(window) && !window.is_maximized(),
                |root| root.children(title_bar::resize_borders()),
            )
    }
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
