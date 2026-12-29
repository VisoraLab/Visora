//! What the pages over the whole screen share: the settings, the sharing.

use gpui::{App, ClickEvent, Div, SharedString, Window, div, prelude::*, rgb};
use ui::controls::glyph;
use ui::icons::icon;

use crate::size;

/// The bar at the top of a page: the button that goes back, then its title.
pub fn bar(
    title: impl Into<SharedString>,
    on_back: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .h(size::BAR)
        .px_1()
        .child(
            div()
                .id("back")
                .size(size::TOUCH)
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .active(|style| style.bg(rgb(theme::SURFACE_300)))
                .on_click(on_back)
                .child(glyph(icon!("arrow-left"), theme::INK).size(size::ICON)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_xl()
                .child(title.into()),
        )
}
