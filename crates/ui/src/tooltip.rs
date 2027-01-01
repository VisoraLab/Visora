//! What a button does, shown when the mouse stays over it.

use gpui::{
    AnyView, App, AppContext as _, Context, Div, IntoElement, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, Window, div, px, rgb,
};

/// Between a bar and the tooltips below it.
const GAP: Pixels = px(4.0);

/// From the point of the mouse to a tooltip, for the cursor not to be covered.
const CURSOR: Pixels = px(20.0);

struct Tooltip {
    text: SharedString,
    /// Left empty above the text, from the mouse, where GPUI puts a tooltip.
    above: Pixels,
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pt(self.above).child(bubble(self.text.clone()))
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
    move |_, cx| {
        let text = text.clone();
        cx.new(|_| Tooltip {
            text,
            above: CURSOR,
        })
        .into()
    }
}

/// The same for a button of a bar at the top of the window: shown below the bar, which
/// ends at `bottom`, rather than over its buttons.
pub fn tooltip_below(
    bottom: Pixels,
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |window, cx| {
        let text = text.clone();
        let above = (bottom + GAP - window.mouse_position().y).max(CURSOR);
        cx.new(|_| Tooltip { text, above }).into()
    }
}
