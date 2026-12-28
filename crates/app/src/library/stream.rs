//! The Stream section of the library: the libraries that other devices share
//! with this one, browsed like the folders of a file server.

use std::collections::HashMap;
use std::str::FromStr;

use gpui::{
    AnyElement, AppContext as _, Context, Div, ElementId, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px, rgb,
};
use share::{ClientError, EndpointId, Entry, Kind, Peer, RelPath, Root, RootId};

use super::view::LINE;
use crate::controls::{button, glyph, unavailable};
use crate::icons::icon;
use crate::popup::{Emphasis, text_button};
use crate::sharing::{self, Device, Sharing};
use crate::state::State;
use crate::store::{self, Store};
use crate::text_field::{FieldEvent, TextField};
use crate::tooltip::tooltip;

/// A media of another device, to play.
#[derive(Debug, Clone)]
pub struct RemoteMedia {
    pub peer: Peer,
    pub root: RootId,
    pub path: RelPath,
    /// In bytes.
    pub size: u64,
}

pub enum StreamEvent {
    Play(RemoteMedia),
    /// The user does not want to type anymore: keys are shortcuts again.
    Typed,
}

/// Where the user is in the Stream section.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    /// The devices added.
    Devices,
    /// The folders that `server` shares.
    Roots(EndpointId),
    /// A folder of one of them.
    Folder {
        server: EndpointId,
        root: Root,
        path: RelPath,
    },
}

/// The connection to a device.
enum Link {
    /// Kept to finish. The first time, it waits for the user of the device to
    /// let this one in.
    Connecting {
        _connecting: Task<()>,
    },
    Connected(Peer),
    Failed(SharedString),
}

/// What the current place holds.
enum Listing {
    Nothing,
    /// Kept to finish: going elsewhere cancels it.
    Reading {
        _reading: Task<()>,
    },
    Roots(Vec<Root>),
    Entries(Vec<Entry>),
    Failed(SharedString),
}

pub struct Stream {
    sharing: Entity<Sharing>,
    state: Entity<Store<State>>,
    place: Place,
    /// Places to go back to: the next one is the last.
    back: Vec<Place>,
    links: HashMap<EndpointId, Link>,
    listing: Listing,
    /// Where the user pastes the id of a device to add.
    field: Entity<TextField>,
    /// What is wrong with what was typed there.
    invalid: Option<SharedString>,
    _field: Subscription,
}

impl EventEmitter<StreamEvent> for Stream {}

impl Stream {
    pub fn new(
        sharing: Entity<Sharing>,
        state: Entity<Store<State>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| TextField::new("Id of a device that shares its library", cx));
        let field_events = cx.subscribe(&field, |stream, _, event, cx| match event {
            FieldEvent::Changed => {
                stream.invalid = None;
                cx.notify();
            }
            FieldEvent::Confirmed => stream.add_typed(cx),
            FieldEvent::Left => cx.emit(StreamEvent::Typed),
        });
        Self {
            sharing,
            state,
            place: Place::Devices,
            back: Vec::new(),
            links: HashMap::new(),
            listing: Listing::Nothing,
            field,
            invalid: None,
            _field: field_events,
        }
    }

    /// Goes back to the devices, as when the section is entered.
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.back.clear();
        self.move_to(Place::Devices, cx);
    }

    /// Reads the current place again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.read(cx);
    }

    fn go(&mut self, place: Place, cx: &mut Context<Self>) {
        if place != self.place {
            self.back.push(self.place.clone());
            self.move_to(place, cx);
        }
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(place) = self.back.pop() {
            self.move_to(place, cx);
        }
    }

    fn move_to(&mut self, place: Place, cx: &mut Context<Self>) {
        self.place = place;
        self.read(cx);
    }

    fn server(&self) -> Option<EndpointId> {
        match &self.place {
            Place::Devices => None,
            Place::Roots(server) | Place::Folder { server, .. } => Some(*server),
        }
    }

    /// Reads what the current place holds, connecting first if needed.
    fn read(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(server) = self.server() else {
            self.listing = Listing::Nothing;
            return;
        };
        let peer = match self.links.get(&server) {
            Some(Link::Connected(peer)) if !peer.is_closed() => peer.clone(),
            Some(Link::Connecting { .. }) => {
                self.listing = Listing::Nothing;
                return;
            }
            _ => {
                self.listing = Listing::Nothing;
                self.connect(server, cx);
                return;
            }
        };
        let place = self.place.clone();
        let reading = cx.spawn(async move |stream, cx| {
            let listing = match &place {
                Place::Devices => Listing::Nothing,
                Place::Roots(_) => match peer.roots().await {
                    Ok(roots) => Listing::Roots(roots),
                    Err(e) => Listing::Failed(e.to_string().into()),
                },
                Place::Folder { root, path, .. } => match peer.list(root.id, path.clone()).await {
                    Ok(mut entries) => {
                        sort(&mut entries);
                        Listing::Entries(entries)
                    }
                    Err(e) => Listing::Failed(e.to_string().into()),
                },
            };
            let _ = stream.update(cx, |stream, cx| {
                if stream.place == place {
                    stream.listing = listing;
                    cx.notify();
                }
            });
        });
        self.listing = Listing::Reading { _reading: reading };
    }

    /// Connects to `server`, then reads the current place if it is there.
    fn connect(&mut self, server: EndpointId, cx: &mut Context<Self>) {
        let node = self.sharing.update(cx, |sharing, cx| sharing.node(cx));
        let connecting = cx.spawn(async move |stream, cx| {
            let connected = match node.recv().await {
                Ok(Ok(node)) => node.connect(server, sharing::device_name()).await,
                Ok(Err(error)) => Err(ClientError::Connect(error.to_string())),
                Err(_) => Err(ClientError::Cancelled),
            };
            let _ = stream.update(cx, |stream, cx| stream.connected(server, connected, cx));
        });
        self.links.insert(
            server,
            Link::Connecting {
                _connecting: connecting,
            },
        );
        cx.notify();
    }

    fn connected(
        &mut self,
        server: EndpointId,
        connected: Result<Peer, ClientError>,
        cx: &mut Context<Self>,
    ) {
        let link = match connected {
            Ok(peer) => {
                let name = peer.name().to_owned();
                store::update(&self.state, cx, |state| {
                    let servers = &mut state.sharing.servers;
                    if let Some(known) = servers.iter_mut().find(|known| known.id == server) {
                        known.name = name;
                    }
                });
                Link::Connected(peer)
            }
            Err(e) => Link::Failed(e.to_string().into()),
        };
        self.links.insert(server, link);
        if self.server() == Some(server) {
            self.read(cx);
        }
        cx.notify();
    }

    /// Adds the device whose id was typed, and goes to its library.
    fn add_typed(&mut self, cx: &mut Context<Self>) {
        let typed = self.field.read(cx).text().trim().to_owned();
        let Ok(server) = EndpointId::from_str(&typed) else {
            self.invalid = Some("This is not the id of a device".into());
            cx.notify();
            return;
        };
        store::update(&self.state, cx, |state| {
            let servers = &mut state.sharing.servers;
            if !servers.iter().any(|known| known.id == server) {
                let name = server.fmt_short().to_string();
                servers.push(Device { id: server, name });
            }
        });
        self.field.update(cx, TextField::clear);
        self.links.remove(&server);
        self.go(Place::Roots(server), cx);
    }

    fn remove(&mut self, server: EndpointId, cx: &mut Context<Self>) {
        store::update(&self.state, cx, |state| {
            state.sharing.servers.retain(|known| known.id != server);
        });
        self.links.remove(&server);
        cx.notify();
    }

    /// Opens the device again, after a failure: tries to connect again.
    fn open_device(&mut self, server: EndpointId, cx: &mut Context<Self>) {
        if let Some(Link::Failed(_)) = self.links.get(&server) {
            self.links.remove(&server);
        }
        self.go(Place::Roots(server), cx);
    }

    fn open_root(&mut self, root: Root, cx: &mut Context<Self>) {
        let Some(server) = self.server() else { return };
        let path = RelPath::root();
        self.go(Place::Folder { server, root, path }, cx);
    }

    fn open_entry(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        let Place::Folder { server, root, path } = &self.place else {
            return;
        };
        let Ok(path) = path.join(&entry.name) else {
            return;
        };
        match entry.kind {
            Kind::Folder => {
                let (server, root) = (*server, root.clone());
                self.go(Place::Folder { server, root, path }, cx);
            }
            Kind::Video | Kind::Audio => {
                let Some(Link::Connected(peer)) = self.links.get(server) else {
                    return;
                };
                cx.emit(StreamEvent::Play(RemoteMedia {
                    peer: peer.clone(),
                    root: root.id,
                    path,
                    size: entry.size,
                }));
            }
            Kind::Subtitles => {}
        }
    }

    // Elements.

    fn name_of(&self, server: EndpointId, cx: &gpui::App) -> SharedString {
        let servers = &self.state.read(cx).data().sharing.servers;
        match servers.iter().find(|known| known.id == server) {
            Some(known) => known.name.clone().into(),
            None => server.fmt_short().to_string().into(),
        }
    }

    fn title(&self, cx: &gpui::App) -> SharedString {
        match &self.place {
            Place::Devices => "Devices".into(),
            Place::Roots(server) => self.name_of(*server, cx),
            Place::Folder { server, root, path } => {
                let names = path.names().iter().map(String::as_str);
                let trail: Vec<&str> = std::iter::once(root.name.as_str()).chain(names).collect();
                format!("{} › {}", self.name_of(*server, cx), trail.join(" › ")).into()
            }
        }
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let back = match self.back.is_empty() {
            true => unavailable(icon!("arrow-left")).into_any_element(),
            false => button("stream-back", icon!("arrow-left"), cx, |stream, _, cx| {
                stream.go_back(cx);
            })
            .tooltip(tooltip("Back"))
            .into_any_element(),
        };
        div()
            .flex_none()
            .py_2()
            .flex()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .text_color(rgb(theme::MUTED))
            .child(back)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(theme::INK))
                    .child(self.title(cx)),
            )
            .when(self.server().is_some(), |header| {
                header.child(button(
                    "stream-refresh",
                    icon!("refresh"),
                    cx,
                    |stream, _, cx| {
                        stream.refresh(cx);
                    },
                ))
            })
    }

    /// The devices added, and the field to add another.
    fn devices(&self, cx: &mut Context<Self>) -> Div {
        let add = text_button("stream-add", "Add", Emphasis::Primary, true)
            .on_click(cx.listener(|stream, _, _, cx| stream.add_typed(cx)));
        let field = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(32.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded(px(6.0))
                    .bg(rgb(theme::SURFACE_200))
                    .child(self.field.clone()),
            )
            .child(add);
        let servers = self.state.read(cx).data().sharing.servers.clone();
        let rows: Vec<AnyElement> = servers
            .into_iter()
            .map(|Device { id, name }| {
                let status = match self.links.get(&id) {
                    None => None,
                    Some(Link::Connecting { .. }) => Some(("Connecting…".into(), theme::MUTED)),
                    Some(Link::Connected(_)) => Some(("Connected".into(), theme::GREEN)),
                    Some(Link::Failed(error)) => Some((error.clone(), theme::DANGER)),
                };
                let remove = button(
                    row_id("remove", id),
                    icon!("remove"),
                    cx,
                    move |stream, _, cx| {
                        stream.remove(id, cx);
                    },
                )
                .tooltip(tooltip("Remove"));
                line(row_id("device", id), icon!("streaming"), name.into())
                    .on_click(cx.listener(move |stream, _, _, cx| stream.open_device(id, cx)))
                    .when_some(status, |line, (status, color)| {
                        line.child(
                            div()
                                .flex_none()
                                .max_w(px(220.0))
                                .truncate()
                                .text_xs()
                                .text_color(rgb(color))
                                .child(status),
                        )
                    })
                    .child(remove)
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(field)
            .when_some(self.invalid.clone(), |devices, invalid| {
                devices.child(div().text_color(rgb(theme::DANGER)).child(invalid))
            })
            .when(rows.is_empty(), |devices| {
                devices.child(note(
                    "On the device that shares its library, open the menu, choose \
                     Share the Library…, and copy its id here.",
                ))
            })
            .children(rows)
    }

    /// What a device shares at the current place.
    fn shared(&self, cx: &mut Context<Self>) -> Div {
        let list = div().flex().flex_col();
        let server = self.server();
        let link = server.and_then(|server| self.links.get(&server));
        match (link, &self.listing) {
            (Some(Link::Connecting { .. }), _) => list.child(note(
                "Connecting… The first time, the other device must let this one in.",
            )),
            (Some(Link::Failed(error)), _) | (_, Listing::Failed(error)) => {
                list.child(div().text_color(rgb(theme::DANGER)).child(error.clone()))
            }
            (_, Listing::Nothing | Listing::Reading { .. }) => list,
            (_, Listing::Roots(roots)) if roots.is_empty() => {
                list.child(note("This device shares no folder"))
            }
            (_, Listing::Roots(roots)) => {
                list.children(roots.iter().enumerate().map(|(i, root)| {
                    let root = root.clone();
                    line(("root", i), icon!("folder"), root.name.clone().into()).on_click(
                        cx.listener(move |stream, _, _, cx| {
                            stream.open_root(root.clone(), cx);
                        }),
                    )
                }))
            }
            (_, Listing::Entries(entries)) if entries.is_empty() => {
                list.child(note("Nothing to play here"))
            }
            (_, Listing::Entries(entries)) => {
                list.children(entries.iter().enumerate().map(|(i, entry)| {
                    let opened = entry.clone();
                    line(
                        ("remote-entry", i),
                        kind_icon(entry.kind),
                        entry.name.clone().into(),
                    )
                    .when(entry.kind == Kind::Subtitles, |line| {
                        line.text_color(rgb(theme::MUTED))
                    })
                    .on_click(cx.listener(move |stream, _, _, cx| {
                        stream.open_entry(&opened, cx);
                    }))
                }))
            }
        }
    }
}

impl Render for Stream {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.place {
            Place::Devices => self.devices(cx),
            Place::Roots(_) | Place::Folder { .. } => self.shared(cx),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.header(cx))
            .child(
                div()
                    .id("stream")
                    .flex_1()
                    .min_h_0()
                    .pt_2()
                    .overflow_y_scroll()
                    .child(content),
            )
    }
}

/// Folders first, then by name as a person reads it.
fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        let folder = |entry: &Entry| entry.kind != Kind::Folder;
        (folder(a).cmp(&folder(b))).then_with(|| super::natural(&a.name, &b.name))
    });
}

fn kind_icon(kind: Kind) -> &'static [u8] {
    match kind {
        Kind::Folder => icon!("folder"),
        Kind::Video => icon!("video"),
        Kind::Audio => icon!("music"),
        Kind::Subtitles => icon!("subtitles"),
    }
}

/// A line of the list, which opens something.
fn line(id: impl Into<ElementId>, icon: &'static [u8], name: SharedString) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .h(LINE)
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(6.0))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
        .child(glyph(icon, theme::MUTED))
        .child(div().flex_1().min_w_0().truncate().child(name))
}

fn row_id(name: &str, id: EndpointId) -> ElementId {
    ElementId::Name(format!("{name}-{id}").into())
}

fn note(text: &'static str) -> Div {
    div().py_3().text_color(rgb(theme::MUTED)).child(text)
}
