//! The window where the user shares the library, and decides who comes in.

use common::sharing::server;
#[cfg(target_os = "linux")]
use gpui::WindowDecorations;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Div, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions, div,
    prelude::FluentBuilder as _, px, rgb, size,
};
use share::EndpointId;
use ui::controls::{Copied, button, glyph};
use ui::icons::icon;
use ui::popup::{Emphasis, text_button, wide_button};
use ui::tooltip::tooltip;

use common::sharing::server::Network;

use super::Device;
use super::server::{Server, Status};
use super::view::{device, id_code, row_id};
use crate::title_bar;

/// The root of the window.
pub struct ServerWindow {
    server: Entity<Server>,
    /// The id was copied: the window says so, for a moment.
    copied: Copied,
    /// Has the keys, for Escape to close the window.
    focus: FocusHandle,
    _server: Subscription,
    _focus_lost: Subscription,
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
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                Self {
                    _server: cx.observe(&server, |_, _, cx| cx.notify()),
                    // A button that had it is gone (Start Sharing, once started).
                    _focus_lost: cx.on_focus_lost(window, |this: &mut Self, window, cx| {
                        window.focus(&this.focus, cx);
                    }),
                    server,
                    copied: Copied::default(),
                    focus,
                }
            })
        })
    }

    fn copy(&mut self, id: EndpointId, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(id.to_string()));
        self.copied.start(|window| &mut window.copied, cx);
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
                section
                    .child(title("This device"))
                    .child(muted(
                        "On another device, open Stream in the library and add this id, \
                         or scan this code with the phone.",
                    ))
                    .children(id_code(id))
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
                                    .when(self.copied.shown(), |text| {
                                        text.text_color(rgb(theme::MUTED))
                                    })
                                    .child(self.copied.or(id.to_string())),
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
            .track_focus(&self.focus)
            .on_key_down(|event: &KeyDownEvent, window, _| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() {
                    window.remove_window();
                }
            })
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

fn title(text: &'static str) -> Div {
    div().text_base().child(text)
}

fn muted(text: impl Into<SharedString>) -> Div {
    div().text_color(rgb(theme::MUTED)).child(text.into())
}
