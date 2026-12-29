//! The top of the window, and its borders when the system draws none.

use std::sync::{Arc, LazyLock};

use gpui::{
    AnyElement, Context, CursorStyle, Decorations, Div, Image, ImageFormat,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, ResizeEdge,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, img, point,
    prelude::FluentBuilder as _, px, relative, rgb,
};

use crate::controls::{self, BUTTON, bar, button, glyph};
use crate::icons::icon;
use crate::shell::{Command, Shell};
use crate::tooltip::tooltip;

/// Thickness of the invisible borders that resize the window.
const EDGE: Pixels = px(6.0);
/// Between the button of the menu and the menu.
const MENU_GAP: Pixels = px(8.0);

pub static LOGO: LazyLock<Arc<Image>> =
    LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::SVG, crate::ICON.to_vec())));

/// What opens the library beside the video.
pub enum PanelButton {
    /// The library already takes the whole window.
    Hidden,
    Shown {
        open: bool,
        /// Name of the folder of the media, if there is one.
        folder: Option<SharedString>,
    },
}

/// An icon and the name of the folder: both open and close the panel.
fn panel_buttons(
    open: bool,
    folder: Option<SharedString>,
    cx: &mut Context<Shell>,
) -> [AnyElement; 3] {
    let icon = if open {
        icon!("sidebar-active")
    } else {
        icon!("sidebar-left")
    };
    let sidebar = button("panel", icon, cx, |shell, window, cx| {
        shell.toggle_panel(window, cx);
    })
    .tooltip(tooltip("Library"));
    let divider = div()
        .flex_none()
        .w(px(1.0))
        .h(px(14.0))
        .mx_1()
        .bg(rgb(theme::BORDER));
    let folder = div()
        .id("folder")
        .min_w_0()
        .h(BUTTON)
        .pr_2()
        .flex()
        .items_center()
        .gap_1()
        .rounded(px(6.0))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(|shell, _, window, cx| shell.toggle_panel(window, cx)))
        .child(glyph(icon!("folder"), theme::INK))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(folder.unwrap_or_else(|| "Library".into())),
        );
    [
        sidebar.into_any_element(),
        divider.into_any_element(),
        folder.into_any_element(),
    ]
}

/// Tells the shell where it is, for the menu to open below.
fn menu_button(cx: &mut Context<Shell>) -> Div {
    let shell = cx.entity();
    div()
        .on_children_prepainted(move |bounds, _, cx| {
            if let Some(button) = bounds.first() {
                let below = button.bottom_left() + point(Pixels::ZERO, MENU_GAP);
                shell.update(cx, |shell, _| shell.set_menu_corner(below));
            }
        })
        .child(button("menu", icon!("more"), cx, Shell::show_menu).tooltip(tooltip("Menu")))
}

/// Whether we draw the borders and the buttons of the window ourselves.
pub fn owns_frame(window: &Window) -> bool {
    matches!(window.window_decorations(), Decorations::Client { .. }) && !window.is_fullscreen()
}

/// Our title bar. Where the system draws one, a toolbar below it.
pub fn title_bar(
    title: SharedString,
    panel: PanelButton,
    has_video: bool,
    window: &Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let owns_frame = owns_frame(window);
    let supported = window.window_controls();
    // Both sides are as wide, to centre the title.
    let side = || div().flex_1().min_w_0().flex().items_center().gap_2();
    // Not places to grab the window from.
    let buttons = || {
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    };
    bar("title")
        .h(px(32.0))
        .when(owns_frame, |bar| {
            bar.on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            })
        })
        .child(
            side()
                .child(img(LOGO.clone()).flex_none().size(px(18.0)).mx_1())
                .child(buttons().child(menu_button(cx)).map(|buttons| match panel {
                    PanelButton::Hidden => buttons,
                    PanelButton::Shown { open, folder } => {
                        buttons.children(panel_buttons(open, folder, cx))
                    }
                })),
        )
        .when(owns_frame, |bar| {
            bar.child(
                div()
                    .max_w(relative(0.5))
                    .px_2()
                    .flex()
                    .gap_1()
                    .child(div().min_w_0().truncate().child(title))
                    // To tell it apart from the windows of the other profiles.
                    .when_some(common::paths::profile(), |title, profile| {
                        title.child(
                            div()
                                .flex_none()
                                .text_color(rgb(theme::MUTED))
                                .child(format!("({profile})")),
                        )
                    }),
            )
        })
        .child(
            side().justify_end().child(
                buttons()
                    .when(has_video, |buttons| {
                        buttons.child(
                            button("pip", icon!("pip"), cx, |shell, window, cx| {
                                shell.run(Command::PictureInPicture, window, cx);
                            })
                            .tooltip(tooltip("Picture in Picture (I)")),
                        )
                    })
                    .when(owns_frame && supported.minimize, |buttons| {
                        buttons.child(
                            button("minimize", icon!("minimize"), cx, |_, window, _| {
                                window.minimize_window();
                            })
                            .tooltip(tooltip("Minimize")),
                        )
                    })
                    .when(owns_frame && supported.maximize, |buttons| {
                        buttons.child(
                            button("maximize", icon!("maximize"), cx, |_, window, _| {
                                window.zoom_window();
                            })
                            .tooltip(tooltip("Maximize")),
                        )
                    })
                    .child({
                        let (icon, name) = controls::fullscreen_icon(window);
                        button("fullscreen", icon, cx, |_, window, _| {
                            window.toggle_fullscreen()
                        })
                        .tooltip(tooltip(name))
                    })
                    .when(owns_frame, |buttons| {
                        buttons.child(
                            button("close", icon!("close"), cx, |_, window, _| {
                                window.remove_window();
                            })
                            .tooltip(tooltip("Close")),
                        )
                    }),
            ),
        )
        .into_any_element()
}

/// Invisible borders to resize the window with, when it has no real ones.
pub fn resize_borders() -> impl Iterator<Item = Div> {
    use ResizeEdge::*;
    // Corners last: they are above the sides.
    [
        (Top, CursorStyle::ResizeUpDown),
        (Bottom, CursorStyle::ResizeUpDown),
        (Left, CursorStyle::ResizeLeftRight),
        (Right, CursorStyle::ResizeLeftRight),
        (TopLeft, CursorStyle::ResizeUpLeftDownRight),
        (BottomRight, CursorStyle::ResizeUpLeftDownRight),
        (TopRight, CursorStyle::ResizeUpRightDownLeft),
        (BottomLeft, CursorStyle::ResizeUpRightDownLeft),
    ]
    .into_iter()
    .map(|(edge, cursor)| {
        let area = div().absolute().occlude().cursor(cursor).on_mouse_down(
            MouseButton::Left,
            move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge);
            },
        );
        match edge {
            Top => area.top_0().left_0().w_full().h(EDGE),
            Bottom => area.bottom_0().left_0().w_full().h(EDGE),
            Left => area.top_0().left_0().h_full().w(EDGE),
            Right => area.top_0().right_0().h_full().w(EDGE),
            TopLeft => area.top_0().left_0().size(EDGE * 2.0),
            TopRight => area.top_0().right_0().size(EDGE * 2.0),
            BottomLeft => area.bottom_0().left_0().size(EDGE * 2.0),
            BottomRight => area.bottom_0().right_0().size(EDGE * 2.0),
        }
    })
}
