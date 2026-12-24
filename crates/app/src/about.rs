//! What the application is, in the middle of the window.

use gpui::{
    ClipboardItem, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, img, px, rgb,
};

use crate::controls::glyph;
use crate::icons::icon;
use crate::shell::Shell;
use crate::title_bar::LOGO;
use crate::tooltip::tooltip;
use crate::{menu, motion};

/// Where the application is made.
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
pub const LICENSE: &str = env!("CARGO_PKG_LICENSE");
/// What the application does, in a few words.
pub const DESCRIPTION: &str = "Play video and audio files";

/// The text of the license, on the web.
pub fn license_url() -> String {
    format!("{REPOSITORY}/blob/main/LICENSE")
}

/// Where the user reports a bug.
pub fn issues_url() -> String {
    format!("{REPOSITORY}/issues")
}

/// Covers the window, until a click outside of the card. `copied` once the
/// version was copied, a moment ago.
pub fn overlay(copied: bool, cx: &mut Context<Shell>) -> impl IntoElement {
    let version = line("version")
        .on_click(cx.listener(|shell, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(crate::VERSION.into()));
            shell.version_copied(cx);
        }))
        .child(div().flex_1().child("Version"))
        .child(div().text_color(rgb(theme::MUTED)).child(if copied {
            "Copied"
        } else {
            crate::VERSION
        }))
        .tooltip(tooltip("Click to Copy"));
    let card = div()
        .w(px(360.0))
        .px_6()
        .pt_6()
        .pb_4()
        .flex()
        .flex_col()
        .rounded(px(12.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .text_sm()
        .occlude()
        .child(
            div()
                .pb_4()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .child(img(LOGO.clone()).size(px(64.0)))
                .child(div().text_xl().child(crate::NAME))
                .child(div().text_color(rgb(theme::MUTED)).child(DESCRIPTION)),
        )
        .child(version)
        .child(link("License", Some(LICENSE), license_url().into(), cx))
        .child(link("Source Code", None, REPOSITORY.into(), cx))
        .child(link("Report an Issue", None, issues_url().into(), cx));
    menu::backdrop(cx)
        .flex()
        .items_center()
        .justify_center()
        .child(motion::rise("about-rises", card))
}

/// Opens `url` in the browser. `value` is shown before the icon.
fn link(
    name: &'static str,
    value: Option<&'static str>,
    url: SharedString,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    line(name)
        .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
        .child(div().flex_1().child(name))
        .children(value.map(|value| div().text_color(rgb(theme::MUTED)).child(value)))
        .child(glyph(icon!("link"), theme::MUTED))
}

fn line(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(36.0))
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(6.0))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
}
