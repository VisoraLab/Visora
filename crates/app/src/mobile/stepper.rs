//! A value between − and +, which a finger changes one step at a time.

use gpui::{Context, Div, IntoElement, Window, div, prelude::*, px, rgb};

/// `value` between two round buttons. `step` is called with -1 or 1; nothing is
/// tapped unless `enabled`, which the caller shows.
pub fn stepper<V: 'static>(
    id: &'static str,
    value: impl IntoElement,
    enabled: bool,
    cx: &mut Context<V>,
    step: impl Fn(&mut V, f64, &mut Window, &mut Context<V>) + Clone + 'static,
) -> Div {
    let button = |label: &'static str, sign: f64, cx: &mut Context<V>| {
        let step = step.clone();
        div()
            .id((id, usize::from(sign > 0.0)))
            .size(px(48.0))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .text_lg()
            .bg(rgb(theme::SURFACE_300))
            .when(enabled, |button| {
                button
                    .active(|style| style.bg(rgb(theme::BORDER)))
                    .on_click(cx.listener(move |view, _, window, cx| step(view, sign, window, cx)))
            })
            .child(label)
    };
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(button("−", -1.0, cx))
        .child(div().w(px(72.0)).text_center().child(value))
        .child(button("+", 1.0, cx))
}
