//! A menu of commands, above everything else in the window.

use gpui::{
    Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Point,
    StatefulInteractiveElement as _, Styled as _, anchored, div, px, rgb,
};

use crate::shell::{Command, Shell};
use crate::theme;

pub struct Menu {
    /// Where its corner is, in the window.
    pub position: Point<Pixels>,
    pub items: Vec<(&'static str, Command)>,
}

/// Covers the window: a click outside of the menu only closes it.
pub fn overlay(menu: &Menu, cx: &mut Context<Shell>) -> impl IntoElement {
    let rows = menu.items.iter().enumerate().map(|(i, (name, command))| {
        let command = command.clone();
        div()
            .id(("menu-item", i))
            .h(px(28.0))
            .px_3()
            .flex()
            .items_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_300)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.close_menu(cx);
                shell.run(command.clone(), window, cx);
            }))
            .child(*name)
    });
    let list = div()
        .min_w(px(180.0))
        .p_1()
        .rounded(px(8.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .text_sm()
        .occlude()
        .children(rows);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|shell, _, _, cx| shell.close_menu(cx)),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|shell, _, _, cx| shell.close_menu(cx)),
        )
        .child(
            anchored()
                .position(menu.position)
                .snap_to_window_with_margin(px(8.0))
                .child(list),
        )
}
