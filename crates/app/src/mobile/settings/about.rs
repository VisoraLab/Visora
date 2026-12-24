//! What the application is, and where it is made.

use gpui::{AnyElement, SharedString, div, img, prelude::*, px, rgb};

use super::{SettingsPage, heading, row};
use crate::controls::glyph;
use crate::icons::icon;
use crate::mobile::{java, size};
use crate::title_bar::LOGO;

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const LICENSE: &str = env!("CARGO_PKG_LICENSE");

impl SettingsPage {
    pub(super) fn about(&mut self) -> Vec<AnyElement> {
        let identity = div()
            .pt_8()
            .pb_4()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(img(LOGO.clone()).size(px(96.0)))
            .child(div().text_2xl().child(crate::NAME))
            .child(
                div()
                    .text_color(rgb(theme::MUTED))
                    .child("Play video and audio files"),
            )
            .into_any_element();
        vec![
            identity,
            heading("Application"),
            row("version")
                // Copied, for a bug report.
                .on_click(|_, _, _| java::copy_text(crate::VERSION))
                .child(div().flex_1().child("Version"))
                .child(div().text_color(rgb(theme::MUTED)).child(crate::VERSION))
                .into_any_element(),
            link(
                "License",
                Some(LICENSE),
                format!("{REPOSITORY}/blob/main/LICENSE").into(),
            ),
            heading("Project"),
            link("Source Code", None, REPOSITORY.into()),
            link(
                "Report an Issue",
                None,
                format!("{REPOSITORY}/issues").into(),
            ),
        ]
    }
}

/// Opens `url` in the browser. `value` is shown before the icon.
fn link(name: &'static str, value: Option<&'static str>, url: SharedString) -> AnyElement {
    row(name)
        .on_click(move |_, _, _| java::open_url(&url))
        .child(div().flex_1().child(name))
        .when_some(value, |row, value| {
            row.child(div().text_color(rgb(theme::MUTED)).child(value))
        })
        .child(glyph(icon!("link"), theme::MUTED).size(size::ROW_ICON))
        .into_any_element()
}
