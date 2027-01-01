//! The card of a popup over the window, and its buttons.

use gpui::{
    Context, Div, ElementId, SharedString, Stateful, Window, div, prelude::*, px, rems, rgb,
};

use crate::controls::{Reachable as _, button};
use crate::icons::icon;
use crate::menu::{self, MenuHost};
use crate::motion;

/// The card of a popup, with its title and a button that calls `close`.
pub fn card<V: 'static>(
    title: impl Into<SharedString>,
    cx: &mut Context<V>,
    close: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Div {
    let close = button("popup-close", icon!("close"), cx, close);
    div()
        .w(px(360.0))
        .p_5()
        .flex()
        .flex_col()
        .gap_3()
        .rounded(px(12.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .text_sm()
        .occlude()
        .child(
            div()
                .flex()
                .items_center()
                .child(div().flex_1().text_lg().child(title.into()))
                .child(close),
        )
}

/// A popup in the middle of the window, `shown` from 0 to 1. Once it is not `open`
/// anymore, it takes no click, and lets those around it through.
pub fn layer<V: MenuHost>(popup: Div, open: bool, shown: f32, cx: &mut Context<V>) -> Div {
    let area = match open {
        true => menu::backdrop(cx),
        false => div().absolute().inset_0(),
    };
    let popup = motion::risen(popup, shown).when(!open, |popup| {
        popup.child(div().absolute().inset_0().occlude())
    });
    (area.flex().items_center().justify_center()).child(popup)
}

/// The button that does what the popup is for, across its width.
pub fn wide_button(name: impl Into<SharedString>, enabled: bool) -> Stateful<Div> {
    let name = name.into();
    text_button(name.clone(), name, Emphasis::Primary, enabled)
}

/// How much a [`text_button`] stands out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emphasis {
    /// What the user most likely wants.
    Primary,
    Secondary,
}

/// A button that says what it does.
pub fn text_button(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    emphasis: Emphasis,
    enabled: bool,
) -> Stateful<Div> {
    let (color, text, hover) = match emphasis {
        Emphasis::Primary => (theme::BRAND, theme::ON_BRAND, theme::BRAND_STRONG),
        Emphasis::Secondary => (theme::SURFACE_300, theme::INK, theme::BORDER),
    };
    div()
        .id(id)
        // In rems: it grows with the text, larger on a phone.
        .h(rems(2.0))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .bg(rgb(color))
        .text_color(rgb(text))
        .when(enabled, |button| {
            button
                .reachable()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(hover)))
                .active(|style| style.bg(rgb(hover)))
        })
        .when(!enabled, |button| button.opacity(0.6))
        .child(name.into())
}
