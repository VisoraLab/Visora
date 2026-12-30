//! What a button does, shown when the mouse stays over it.

use gpui::{
    AnyView, App, AppContext as _, Context, Div, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div, px, rgb,
};

/// The text of a tooltip.
struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        bubble(self.0.clone())
    }
}

/// What a tooltip looks like, for one shown otherwise than by the mouse.
pub fn bubble(text: impl Into<SharedString>) -> Div {
    div()
        .max_w(px(320.0))
        .px_2()
        .py_1()
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_300))
        .text_xs()
        .text_color(rgb(theme::INK))
        .child(text.into())
}

/// For `.tooltip(…)` of an element.
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}
