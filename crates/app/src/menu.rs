//! A menu of commands, above everything else in the window.

use gpui::{
    Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Point,
    StatefulInteractiveElement as _, Styled as _, anchored, div, prelude::FluentBuilder as _, px,
    rgb,
};

use crate::controls::glyph;
use crate::icons::icon;
use crate::shell::{Command, Shell};
use crate::theme;

#[derive(Debug, Clone)]
pub struct Item {
    name: &'static str,
    command: Command,
    checked: bool,
}

impl Item {
    pub fn new(name: &'static str, command: Command) -> Self {
        Self {
            name,
            command,
            checked: false,
        }
    }

    /// Marks what is chosen or active.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

pub struct Menu {
    /// Where its corner is, in the window.
    pub position: Point<Pixels>,
    pub items: Vec<Item>,
}

/// Covers the window: a click outside of the menu only closes it.
pub fn overlay(menu: &Menu, cx: &mut Context<Shell>) -> impl IntoElement {
    let rows = menu.items.iter().enumerate().map(|(i, item)| {
        let command = item.command.clone();
        div()
            .id(("menu-item", i))
            .h(px(28.0))
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_300)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.close_menu(cx);
                shell.run(command.clone(), window, cx);
            }))
            .child(item.name)
            .when(item.checked, |row| {
                row.child(div().flex_1())
                    .child(glyph(icon!("check-active"), theme::BRAND))
            })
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
