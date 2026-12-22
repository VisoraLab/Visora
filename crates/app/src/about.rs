//! What the application is, in the middle of the window.

use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div, img, px,
    rgb,
};

use crate::shell::Shell;
use crate::title_bar::LOGO;
use crate::{menu, motion, theme};

/// Covers the window, until a click outside of the card.
pub fn overlay(cx: &mut Context<Shell>) -> impl IntoElement {
    let muted = |text: &'static str| div().text_color(rgb(theme::MUTED)).child(text);
    let card = div()
        .px_8()
        .py_6()
        .flex()
        .flex_col()
        .items_center()
        .gap_2()
        .rounded(px(12.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .text_sm()
        .occlude()
        .child(img(LOGO.clone()).size(px(64.0)))
        .child(div().text_xl().child(crate::NAME))
        .child(muted(concat!("Version ", env!("VISORA_FULL_VERSION"))))
        .child("Play video and audio files")
        .child(muted(concat!("License: ", env!("CARGO_PKG_LICENSE"))));
    menu::backdrop(cx)
        .flex()
        .items_center()
        .justify_center()
        .child(motion::rise("about-rises", card))
}
