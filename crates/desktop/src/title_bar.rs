//! The top of the window, and its borders when the system draws none.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, CursorStyle, Decorations, DispatchPhase, Div, InteractiveElement,
    IntoElement, MouseButton, MouseMoveEvent, ParentElement, Pixels, Point, ResizeEdge,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window,
    WindowControlArea, canvas, div, img, point, prelude::FluentBuilder as _, px, relative, rems,
    rgb,
};
use i18n::tr;
use ui::app_info::LOGO;
use ui::command::Command;
use ui::controls::{BUTTON, bar, button, glyph};
use ui::icons::icon;
use ui::popup::{Emphasis, text_button};
use ui::tooltip::tooltip_below;

use crate::shell::Shell;

/// What shows the library, beside the video or in place of it.
pub enum LibraryButton {
    /// The library already takes the whole window.
    Hidden,
    Shown {
        /// Name of the folder of the media, if there is one.
        folder: Option<SharedString>,
    },
}

/// Thickness of the invisible borders that resize the window.
const EDGE: Pixels = px(6.0);

/// How far the mouse goes with its button down before it moves the window, in pixels.
const PULLED_AFTER: f64 = 4.0;

/// Between the button of the menu and the menu.
const MENU_GAP: Pixels = px(8.0);

/// Height of the title bar.
const HEIGHT: Pixels = px(32.0);

/// Width of a button of the window, as those that Windows draws.
const WINDOW_BUTTON: Pixels = px(46.0);

/// The left side of the title bar is never narrower: the logo, its buttons and the icon
/// of the folder, whose name is cut.
const LEFT_SIDE: Pixels = px(150.0);

/// An icon that opens the library beside the video, or closes it, and the name of the
/// folder, which shows it in the whole window.
fn library_buttons(folder: Option<SharedString>, cx: &mut Context<Shell>) -> [AnyElement; 3] {
    let library = button("library", icon!("sidebar-left"), cx, Shell::toggle_panel)
        .tooltip(tooltip_below(HEIGHT, tr!("library-beside-key")));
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
        .on_click(cx.listener(|shell, _, window, cx| shell.show_library(window, cx)))
        .tooltip(tooltip_below(HEIGHT, tr!("library-key")))
        .child(glyph(icon!("folder"), theme::INK))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(folder.unwrap_or_else(|| tr!("library").into())),
        );
    [
        library.into_any_element(),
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
        .child(
            button("menu", icon!("more"), cx, Shell::show_menu)
                .tooltip(tooltip_below(HEIGHT, tr!("menu"))),
        )
}

/// Whether we draw the top of the window ourselves, with its buttons. Windows is
/// asked for it when the window opens (`appears_transparent`).
pub fn owns_frame(window: &Window) -> bool {
    let is_ours =
        cfg!(windows) || matches!(window.window_decorations(), Decorations::Client { .. });
    is_ours && !window.is_fullscreen()
}

/// Whether the window needs [`resize_borders`]. Windows keeps its own, even where
/// we draw the top of the window.
pub fn needs_borders(window: &Window) -> bool {
    cfg!(not(windows)) && owns_frame(window) && !window.is_maximized()
}

/// Where the button of the mouse went down to move a window, until the mouse pulls it.
/// Kept by the view, as what it draws lasts for one frame.
#[derive(Clone, Default)]
pub struct Grab(Rc<Cell<Option<Point<Pixels>>>>);

impl Grab {
    /// Makes `area` move the window once the mouse pulls it. Not as soon as the button is
    /// down: Windows then waits for the mouse to move, for up to half a second, and
    /// nothing is drawn meanwhile. `on_move` is called just before: the system then keeps
    /// the release of the button.
    pub fn moves_window<E: InteractiveElement + ParentElement>(
        &self,
        area: E,
        on_move: impl Fn(&mut App) + 'static,
    ) -> E {
        let (pressed, pulled) = (self.0.clone(), self.0.clone());
        area.on_mouse_down(MouseButton::Left, move |event, _, _| {
            pressed.set(Some(event.position));
        })
        // Over the whole window: a quick move leaves `area` at once.
        .child(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let Some(from) = pulled.get() else {
                            return;
                        };
                        if event.pressed_button != Some(MouseButton::Left) {
                            pulled.set(None);
                        } else if (event.position - from).magnitude() >= PULLED_AFTER {
                            pulled.set(None);
                            on_move(cx);
                            window.start_window_move();
                        }
                    });
                },
            )
            .absolute(),
        )
    }

    /// The button is held for something else: the mouse does not move the window anymore.
    pub fn let_go(&self) {
        self.0.set(None);
    }
}

/// Makes `area` a place to grab the window from, or to maximize it with two clicks. On
/// Windows, a right click opens its menu. What is not to be grabbed in it, such as a
/// button, must block the mouse.
pub fn grabs_window<E: InteractiveElement + ParentElement>(area: E, grab: &Grab) -> E {
    let area =
        grab.moves_window(area, |_| {})
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count.is_multiple_of(2) && window.window_controls().maximize {
                    window.zoom_window();
                }
            });
    if cfg!(not(windows)) {
        return area;
    }
    area.on_mouse_up(MouseButton::Right, |event, window, _| {
        window.show_window_menu(event.position);
    })
}

/// Gives `button` the look of those of the window: as high as its bar and without round
/// corners, for the mouse to reach it from the very edge. Goes in [`window_buttons`].
pub fn fill_bar(button: Stateful<Div>) -> Stateful<Div> {
    button.w(WINDOW_BUTTON).h_full().rounded_none()
}

/// Where the buttons of the window are, side by side up to its right edge: over the
/// padding of their bar, which must be `px_3`.
pub fn window_buttons() -> Div {
    div().flex_none().h_full().flex().mr(rems(-0.75)).occlude()
}

/// A button of the window. Windows acts itself on a click there, and offers its
/// layouts over the one that maximizes: `run` is for the others.
fn window_button(
    id: &'static str,
    icon: &'static [u8],
    area: WindowControlArea,
    cx: &mut Context<Shell>,
    run: fn(&mut Window),
) -> Stateful<Div> {
    fill_bar(button(id, icon, cx, move |_, window, _| {
        if cfg!(not(windows)) {
            run(window);
        }
    }))
    .window_control_area(area)
}

/// Our title bar. Where the system draws one, a toolbar below it. With `has_update`, a
/// button tells of the update found.
pub fn title_bar(
    title: SharedString,
    panel: LibraryButton,
    has_update: bool,
    has_video: bool,
    grab: &Grab,
    window: &Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let owns_frame = owns_frame(window);
    let supported = window.window_controls();
    // Both sides are as wide, to centre the title, as long as their buttons have room:
    // in a small window, the title gives them its own.
    let side = || div().flex_1().flex().items_center().gap_2();
    // Not places to grab the window from.
    let buttons = || div().flex().items_center().gap_2().occlude();
    bar("title")
        .h(HEIGHT)
        .when(owns_frame, |bar| grabs_window(bar, grab))
        .child(
            side()
                .min_w(LEFT_SIDE)
                .child(img(LOGO.clone()).flex_none().size(px(18.0)).mx_1())
                .child(
                    buttons()
                        .min_w_0()
                        .child(menu_button(cx))
                        .map(|buttons| match panel {
                            LibraryButton::Hidden => buttons,
                            LibraryButton::Shown { folder } => {
                                buttons.children(library_buttons(folder, cx))
                            }
                        }),
                ),
        )
        .when(owns_frame, |bar| {
            bar.child(
                div()
                    .min_w_0()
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
            side()
                .h_full()
                .justify_end()
                .child(
                    buttons()
                        .flex_none()
                        .when(has_update, |buttons| {
                            buttons.child(
                                text_button("update", tr!("update"), Emphasis::Primary, true)
                                    .h(px(22.0))
                                    .on_click(cx.listener(|shell, _, _, cx| shell.show_update(cx)))
                                    .tooltip(tooltip_below(HEIGHT, tr!("update-whats-new"))),
                            )
                        })
                        .when(has_video, |buttons| {
                            buttons.child(
                                button("pip", icon!("pip"), cx, |shell, window, cx| {
                                    shell.run(Command::PictureInPicture, window, cx);
                                })
                                .tooltip(tooltip_below(HEIGHT, tr!("pip-key"))),
                            )
                        }),
                )
                .when(owns_frame, |side| {
                    side.child(
                        window_buttons()
                            .when(supported.minimize, |buttons| {
                                let (icon, area) = (icon!("minimize"), WindowControlArea::Min);
                                buttons.child(
                                    window_button("minimize", icon, area, cx, |window| {
                                        window.minimize_window();
                                    })
                                    .tooltip(tooltip_below(HEIGHT, tr!("minimize"))),
                                )
                            })
                            .when(supported.maximize, |buttons| {
                                let (icon, area) = (icon!("maximize"), WindowControlArea::Max);
                                buttons.child(
                                    window_button("maximize", icon, area, cx, |window| {
                                        window.zoom_window();
                                    })
                                    .tooltip(tooltip_below(HEIGHT, tr!("maximize"))),
                                )
                            })
                            .child(
                                window_button(
                                    "close",
                                    icon!("close"),
                                    WindowControlArea::Close,
                                    cx,
                                    |window| window.remove_window(),
                                )
                                .tooltip(tooltip_below(HEIGHT, tr!("close"))),
                            ),
                    )
                }),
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
