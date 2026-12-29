//! The window where the user shares the library, and decides who comes in.

use common::sharing::server;
#[cfg(target_os = "linux")]
use gpui::WindowDecorations;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Div, ElementId, Entity,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TitlebarOptions, Window,
    WindowBounds, WindowHandle, WindowOptions, div, prelude::FluentBuilder as _, px, rgb, size,
};
use share::EndpointId;
use ui::controls::COPIED_FOR;
use ui::controls::{button, glyph};
use ui::icons::icon;
use ui::popup::{Emphasis, text_button, wide_button};
use ui::qr_code::QrCode;
use ui::tooltip::tooltip;

use common::sharing::server::Network;

use super::Device;
use super::server::{Server, Status};
use crate::title_bar;

/// The root of the window.
pub struct ServerWindow {
    server: Entity<Server>,
    /// The id was copied: the window says so, for a moment.
    copied: Option<Task<()>>,
    _server: Subscription,
}

impl ServerWindow {
    /// Opens the window in the middle of the screen.
    pub fn open(server: Entity<Server>, cx: &mut App) -> Task<anyhow::Result<WindowHandle<Self>>> {
        let bounds = Bounds::centered(None, size(px(440.0), px(760.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(360.0), px(360.0))),
            titlebar: Some(TitlebarOptions {
                title: Some(format!("Sharing - {}", crate::window_title()).into()),
                ..Default::default()
            }),
            app_id: Some(ui::app_info::APP_ID.into()),
            icon: crate::window_icon(cx),
            #[cfg(target_os = "linux")]
            window_decorations: Some(WindowDecorations::Client),
            ..Default::default()
        };
        cx.open_window(options, move |_, cx| {
            cx.new(|cx| Self {
                _server: cx.observe(&server, |_, _, cx| cx.notify()),
                server,
                copied: None,
            })
        })
    }

    fn copy(&mut self, id: EndpointId, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(id.to_string()));
        self.copied = Some(cx.spawn(async |window, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = window.update(cx, |window, cx| {
                window.copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Starting or stopping, and the id to give to the others.
    fn server(&self, cx: &mut Context<Self>) -> Div {
        let status = self.server.read(cx).status().clone();
        let start = || {
            wide_button("Start Sharing", true).on_click(cx.listener(|window, _, _, cx| {
                window.server.update(cx, Server::serve);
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
                .child(muted("Starting…"))
                .child(wide_button("Start Sharing", false)),
            Status::Failed(error) => failed(section, error),
            Status::Running(server::Status {
                network: Network::Failed(error),
                ..
            }) => failed(section, error.into()),
            Status::Running(server::Status {
                network: Network::On(id),
                ..
            }) => {
                let copied = self.copied.is_some();
                section
                    .child(title("This device"))
                    .child(muted(
                        "On another device, open Stream in the library and add this id, \
                         or scan this code with the phone.",
                    ))
                    .children(qr_code(id))
                    // Copied by a click, as the version in About.
                    .child(
                        div()
                            .id("id")
                            .p_2()
                            .rounded(px(6.0))
                            .bg(rgb(theme::SURFACE_200))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                            .on_click(cx.listener(move |window, _, _, cx| window.copy(id, cx)))
                            .tooltip(tooltip("Click to Copy"))
                            .child(
                                div()
                                    .truncate()
                                    .when(copied, |text| text.text_color(rgb(theme::MUTED)))
                                    .child(match copied {
                                        true => SharedString::from("Copied"),
                                        false => id.to_string().into(),
                                    }),
                            ),
                    )
                    .child(wide_button("Stop Sharing", true).on_click(cx.listener(
                        |window, _, _, cx| {
                            window
                                .server
                                .update(cx, |server, cx| server.stop(cx).detach());
                        },
                    )))
            }
        }
    }

    /// The devices that wait for the user to let them in.
    fn asking(&self, cx: &mut Context<Self>) -> Option<Div> {
        let asking = self.server.read(cx).asking().to_vec();
        if asking.is_empty() {
            return None;
        }
        let rows = asking.into_iter().map(|Device { id, name }| {
            let refuse = text_button(row_id("refuse", id), "Refuse", Emphasis::Secondary, true)
                .on_click(cx.listener(move |window, _, _, cx| {
                    window.server.update(cx, |server, cx| server.refuse(id, cx));
                }));
            let accept = text_button(row_id("accept", id), "Accept", Emphasis::Primary, true)
                .on_click(cx.listener(move |window, _, _, cx| {
                    window.server.update(cx, |server, cx| server.accept(id, cx));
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
                .child(title("Asking to Connect"))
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
                let forget = button(
                    row_id("forget", id),
                    icon!("remove"),
                    cx,
                    move |window, _, cx| {
                        window.server.update(cx, |server, cx| server.forget(id, cx));
                    },
                )
                .tooltip(tooltip("Forget: it will have to ask again"));
                device(name, id, Some(connected))
                    .child(forget)
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(title("Devices Let In"))
            .when(rows.is_empty(), |section| {
                section.child(muted("None yet. A device asks the first time it connects."))
            })
            .children(rows)
    }
}

impl Render for ServerWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owns_frame = title_bar::owns_frame(window);
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(theme::SURFACE_100))
            .text_color(rgb(theme::INK))
            .text_sm()
            .when(owns_frame, |root| root.child(header(cx)))
            .child(
                div()
                    .id("sharing")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .child(muted(
                        "Share the folders of your library with your other devices. \
                         The connection is encrypted, and only the devices you let in can read them.",
                    ))
                    .child(self.server(cx))
                    .children(self.asking(cx))
                    .child(self.clients(cx)),
            )
            .when(owns_frame && !window.is_maximized(), |root| {
                root.children(title_bar::resize_borders())
            })
    }
}

/// Where the system draws no title bar: one to move and close the window.
fn header(cx: &mut Context<ServerWindow>) -> Div {
    div()
        .flex_none()
        .h(px(40.0))
        .px_3()
        .flex()
        .items_center()
        .gap_2()
        .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
        .child(glyph(icon!("streaming"), theme::INK))
        .child(div().flex_1().child("Sharing"))
        .child(
            div()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    button("close", icon!("close"), cx, |_, window, _| {
                        window.remove_window()
                    })
                    .tooltip(tooltip("Close")),
                ),
        )
}

/// A device, by its name and the start of its id. `connected` says whether it
/// is there now, when that means something.
fn device(name: String, id: EndpointId, connected: Option<bool>) -> Div {
    let details = match connected {
        Some(true) => format!("Connected · {}", short(id)),
        Some(false) => short(id).to_string(),
        None => short(id).to_string(),
    };
    div()
        .flex()
        .items_center()
        .gap_3()
        .p_2()
        .rounded(px(6.0))
        .bg(rgb(theme::SURFACE_200))
        .when_some(connected, |row, connected| {
            let color = if connected {
                theme::GREEN
            } else {
                theme::MUTED
            };
            row.child(div().flex_none().size_2().rounded_full().bg(rgb(color)))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().truncate().child(name))
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(details),
                ),
        )
}

/// The id as a QR code, which the phone scans instead of typing it.
fn qr_code(id: EndpointId) -> Option<Div> {
    let code = QrCode::new(&id.to_string(), px(200.0))
        .inspect_err(|e| log::error!("cannot draw the id as a qr code: {e}"))
        .ok()?;
    Some(div().flex().justify_center().child(code))
}

/// The id of a button of the row of a device.
fn row_id(name: &str, id: EndpointId) -> ElementId {
    ElementId::Name(format!("{name}-{id}").into())
}

/// Enough of an id to tell two devices apart.
fn short(id: EndpointId) -> SharedString {
    id.fmt_short().to_string().into()
}

fn title(text: &'static str) -> Div {
    div().text_base().child(text)
}

fn muted(text: impl Into<SharedString>) -> Div {
    div().text_color(rgb(theme::MUTED)).child(text.into())
}
