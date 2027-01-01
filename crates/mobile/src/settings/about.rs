//! What the application is, and where it is made.

use gpui::{AnyElement, Context, SharedString, Window, div, img, prelude::*, px, rgb};
use ui::app_info::LOGO;
use ui::app_info::{DESCRIPTION, LICENSE, REPOSITORY, issues_url, license_url};
use ui::controls::glyph;
use ui::icons::icon;

use super::{SettingsPage, heading, row};
use crate::{java, size};

impl SettingsPage {
    pub(super) fn about(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let identity = div()
            .pt_8()
            .pb_4()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(img(LOGO.clone()).size(px(96.0)))
            .child(div().text_2xl().child(ui::app_info::NAME))
            .child(div().text_color(rgb(theme::MUTED)).child(DESCRIPTION))
            .into_any_element();
        vec![
            identity,
            heading("Application"),
            row("version")
                // Copied, for a bug report.
                .on_click(cx.listener(|page, _, _, cx| {
                    java::copy_text(ui::app_info::VERSION);
                    page.version_copied.start(cx);
                }))
                .child(div().flex_1().child("Version"))
                .child(
                    (self.version_copied)
                        .over(ui::app_info::VERSION, window, cx)
                        .text_right()
                        .text_color(rgb(theme::MUTED)),
                )
                .into_any_element(),
            link("License", Some(LICENSE), license_url().into()),
            heading("Project"),
            link("Source Code", None, REPOSITORY.into()),
            link("Report an Issue", None, issues_url().into()),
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
