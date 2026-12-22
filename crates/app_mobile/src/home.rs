//! The first screen. For now, it only checks that drawing, text and touch work.

use gpui::{Context, IntoElement, Render, Window, div, prelude::*, px, rgb};

/// The screen shown at launch.
pub struct Home {
    taps: u32,
}

impl Home {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self { taps: 0 }
    }
}

impl Render for Home {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Keep clear of the status bar, the navigation bar and the camera.
        let safe_area = window.insets().safe_area;
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_6()
            .pt(safe_area.top)
            .pb(safe_area.bottom)
            .pl(safe_area.left)
            .pr(safe_area.right)
            .bg(rgb(theme::SURFACE_100))
            .text_color(rgb(theme::INK))
            .child(div().text_3xl().child("Visora"))
            .child(
                div()
                    .text_color(rgb(theme::MUTED))
                    .child(format!("Taps: {}", self.taps)),
            )
            .child(
                div()
                    .id("tap")
                    .px_6()
                    .py_3()
                    .rounded(px(24.))
                    .bg(rgb(theme::BRAND))
                    .active(|style| style.bg(rgb(theme::BRAND_STRONG)))
                    .text_color(rgb(theme::ON_BRAND))
                    .child("Tap me")
                    .on_click(cx.listener(|home, _, _, cx| {
                        home.taps += 1;
                        cx.notify();
                    })),
            )
    }
}
