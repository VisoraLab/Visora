//! What the application is, in the middle of the window.

use gpui::{
    ClipboardItem, Context, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, img, px,
    rgb,
};
use i18n::tr;
use ui::app_info::LOGO;
use ui::app_info::{LICENSE, REPOSITORY, description, issues_url, license_url};
use ui::controls::glyph;
use ui::icons::icon;

use crate::shell::Shell;

/// The card of the popup. `version` is the version, or what the shell says in its
/// place once it was copied.
pub fn card(version: Div, cx: &mut Context<Shell>) -> Div {
    let line_of_version = line("version")
        .on_click(cx.listener(|shell, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(ui::app_info::VERSION.into()));
            shell.version_copied.start(cx);
        }))
        .child(div().flex_1().child(tr!("version")))
        .child(version.text_right().text_color(rgb(theme::MUTED)));
    div()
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
                .child(div().text_xl().child(ui::app_info::NAME))
                .child(div().text_color(rgb(theme::MUTED)).child(description())),
        )
        .child(line_of_version)
        .child(link(
            tr!("license"),
            Some(LICENSE),
            license_url().into(),
            cx,
        ))
        .child(link(tr!("source-code"), None, REPOSITORY.into(), cx))
        .child(link(tr!("report-issue"), None, issues_url().into(), cx))
}

/// Opens `url` in the browser. `value` is shown before the icon.
fn link(
    name: String,
    value: Option<&'static str>,
    url: SharedString,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let name = SharedString::from(name);
    line(name.clone())
        .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
        .child(div().flex_1().child(name))
        .children(value.map(|value| div().text_color(rgb(theme::MUTED)).child(value)))
        .child(glyph(icon!("link"), theme::MUTED))
}

fn line(id: impl Into<ElementId>) -> gpui::Stateful<gpui::Div> {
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
