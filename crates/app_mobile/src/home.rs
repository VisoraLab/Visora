//! The screen shown when nothing plays: a button to pick a file.

use gpui::{
    App, ClickEvent, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px, rgb,
};

/// What happens when the button is tapped.
type OnOpen = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The screen shown at launch, or when the player was closed.
#[derive(IntoElement)]
pub struct Home {
    /// Said under the title: what is happening, or what went wrong.
    note: Option<Note>,
    on_open: Option<OnOpen>,
}

/// A line under the title.
#[derive(Clone)]
pub enum Note {
    /// Something is under way.
    Info(SharedString),
    Error(SharedString),
}

impl Home {
    pub fn new() -> Self {
        Self {
            note: None,
            on_open: None,
        }
    }

    pub fn note(mut self, note: Option<Note>) -> Self {
        self.note = note;
        self
    }

    /// Called when the user asks to open a file.
    pub fn on_open(
        mut self,
        on_open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open = Some(Box::new(on_open));
        self
    }
}

impl RenderOnce for Home {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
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
            .when_some(self.note, |this, note| {
                let (text, color) = match note {
                    Note::Info(text) => (text, theme::MUTED),
                    Note::Error(text) => (text, theme::DANGER),
                };
                this.child(
                    div()
                        .px_6()
                        .text_center()
                        .text_color(rgb(color))
                        .child(text),
                )
            })
            .child(
                div()
                    .id("open")
                    .px_6()
                    .py_3()
                    .rounded(px(24.))
                    .bg(rgb(theme::BRAND))
                    .active(|style| style.bg(rgb(theme::BRAND_STRONG)))
                    .text_color(rgb(theme::ON_BRAND))
                    .child("Open a file")
                    .when_some(self.on_open, |this, on_open| this.on_click(on_open)),
            )
    }
}
