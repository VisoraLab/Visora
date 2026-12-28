//! The card of a popup over the window, and its buttons.

use gpui::{Context, Div, SharedString, Stateful, Window, div, prelude::*, px, rems, rgb};

use crate::controls::{Reachable as _, button};
use crate::icons::icon;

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

/// The button that does what the popup is for, across its width.
pub fn wide_button(name: &'static str, enabled: bool) -> Stateful<Div> {
    div()
        .id(name)
        // In rems: it grows with the text, larger on a phone.
        .h(rems(2.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .bg(rgb(theme::BRAND))
        .text_color(rgb(theme::ON_BRAND))
        .when(enabled, |button| {
            button
                .reachable()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::BRAND_STRONG)))
                .active(|style| style.bg(rgb(theme::BRAND_STRONG)))
        })
        .when(!enabled, |button| button.opacity(0.6))
        .child(name)
}
