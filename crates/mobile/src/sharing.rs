//! The page where the user shares the library of the phone, over the whole screen, as
//! the window of sharing of the desktop: start or stop, the id to give the others, and
//! the devices that ask to come in or were let in. The server runs in the process of
//! the `ShareService`, which the page follows through [`Server`].

use common::sharing::server::{self, Network};
use gpui::{
    AnyElement, Context, Div, Entity, EventEmitter, IntoElement, Render, SharedString, Window, div,
    prelude::*, px, rgb,
};
use i18n::tr;
use share::EndpointId;
use ui::controls::Copied;
use ui::popup::{Emphasis, text_button, wide_button};
use ui::sharing::Device;
use ui::sharing::server::{Server, Status};
use ui::sharing::view::{device, id_code, row_id};

use crate::{java, page};

/// Sent to the view that shows the page.
pub enum SharingEvent {
    Closed,
}

pub struct SharingPage {
    server: Entity<Server>,
    /// The id was copied: the page says so, for a moment.
    copied: Copied,
}

impl SharingPage {
    pub fn new(server: Entity<Server>, cx: &mut Context<Self>) -> Self {
        cx.observe(&server, |_, _, cx| cx.notify()).detach();
        Self {
            server,
            copied: Copied::default(),
        }
    }

    fn copy(&mut self, id: EndpointId, cx: &mut Context<Self>) {
        java::copy_text(&id.to_string());
        self.copied.start(cx);
    }

    /// Starting or stopping, and the id to give to the others.
    fn server(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let status = self.server.read(cx).status().clone();
        let start = || {
            wide_button(tr!("sharing-start"), true).on_click(cx.listener(|page, _, _, cx| {
                page.server.update(cx, Server::serve);
            }))
        };
        let section = div().flex().flex_col().gap_3();
        let failed = |section: Div, error: SharedString| {
            section
                .child(div().text_color(rgb(theme::DANGER)).child(error))
                .child(start())
        };
        match status {
            Status::Off => section.child(start()),
            Status::Starting
            | Status::Running(server::Status {
                network: Network::Starting,
                ..
            }) => section
                .child(muted(tr!("sharing-starting")))
                .child(wide_button(tr!("sharing-start"), false)),
            Status::Failed(error) => failed(section, error),
            Status::Running(server::Status {
                network: Network::Failed(error),
                ..
            }) => failed(section, error.into()),
            Status::Running(server::Status {
                network: Network::On(id),
                ..
            }) => section
                .child(title(tr!("this-device")))
                .child(muted(tr!("this-device-about-phone")))
                .children(id_code(id))
                .child(
                    div()
                        .id("id")
                        .p_3()
                        .rounded(px(8.0))
                        .bg(rgb(theme::SURFACE_200))
                        .active(|style| style.bg(rgb(theme::SURFACE_300)))
                        .on_click(cx.listener(move |page, _, _, cx| page.copy(id, cx)))
                        .child(self.copied.over(id.to_string(), window, cx)),
                )
                .child(muted(tr!("tap-to-copy-id")))
                .child(wide_button(tr!("sharing-stop"), true).on_click(cx.listener(
                    |page, _, _, cx| {
                        page.server
                            .update(cx, |server, cx| server.stop(cx).detach());
                    },
                ))),
        }
    }

    /// The devices that wait for the user to let them in.
    fn asking(&self, cx: &mut Context<Self>) -> Option<Div> {
        let asking = self.server.read(cx).asking().to_vec();
        if asking.is_empty() {
            return None;
        }
        let rows = asking.into_iter().map(|Device { id, name }| {
            let refuse = text_button(
                row_id("refuse", id),
                tr!("device-refuse"),
                Emphasis::Secondary,
                true,
            )
            .on_click(cx.listener(move |page, _, _, cx| {
                page.server.update(cx, |server, cx| server.refuse(id, cx));
            }));
            let accept = text_button(
                row_id("accept", id),
                tr!("device-accept"),
                Emphasis::Primary,
                true,
            )
            .on_click(cx.listener(move |page, _, _, cx| {
                page.server.update(cx, |server, cx| server.accept(id, cx));
            }));
            device(name, id, None)
                .child(div().flex().gap_2().child(refuse).child(accept))
                .into_any_element()
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(title(tr!("devices-asking")))
                .children(rows),
        )
    }

    /// The devices let in before, which come in without asking.
    fn clients(&self, cx: &mut Context<Self>) -> Div {
        let clients: Vec<(Device, bool)> = (self.server.read(cx).clients(cx))
            .map(|(client, connected)| (client.clone(), connected))
            .collect();
        let rows: Vec<AnyElement> = clients
            .into_iter()
            .map(|(Device { id, name }, connected)| {
                let forget = text_button(
                    row_id("forget", id),
                    tr!("device-forget"),
                    Emphasis::Secondary,
                    true,
                )
                .on_click(cx.listener(move |page, _, _, cx| {
                    page.server.update(cx, |server, cx| server.forget(id, cx));
                }));
                device(name, id, Some(connected))
                    .child(forget)
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(title(tr!("devices-let-in")))
            .child(muted(match rows.is_empty() {
                true => tr!("devices-let-in-none"),
                false => tr!("devices-let-in-about"),
            }))
            .children(rows)
    }
}

impl EventEmitter<SharingEvent> for SharingPage {}

impl Render for SharingPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let safe = window.insets().safe_area;
        div()
            .id("sharing")
            .occlude()
            .size_full()
            .flex()
            .flex_col()
            .pt(safe.top)
            .pb(safe.bottom)
            .pl(safe.left)
            .pr(safe.right)
            .bg(rgb(theme::SURFACE_100))
            .text_color(rgb(theme::INK))
            .child(page::bar(
                tr!("sharing"),
                cx.listener(|_, _, _, cx| cx.emit(SharingEvent::Closed)),
            ))
            .child(
                div()
                    .id("sharing-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_4()
                    .pb_6()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(muted(tr!("sharing-about-phone")))
                    .child(self.server(window, cx))
                    .children(self.asking(cx))
                    .child(self.clients(cx)),
            )
    }
}

fn title(text: String) -> Div {
    div().text_lg().child(text)
}

fn muted(text: impl Into<SharedString>) -> Div {
    div().text_color(rgb(theme::MUTED)).child(text.into())
}
