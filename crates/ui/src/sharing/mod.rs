//! The library shared with other devices (see the `share` crate).
//!
//! The network starts the first time it is needed, with the key of this device
//! from the keychain. Serving is the user's choice, in the window of the desktop, and
//! lasts while the app runs. The clients let in are remembered in the state,
//! as the devices whose library the user added, which it connects to once
//! the library or the player needs them.

mod add_device;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use gpui::{AppContext as _, Context, Entity, SharedString, Subscription, Task};
use log::warn;
use share::{ClientError, Connecting, Decision, EndpointId, Node, Peer, ServerEvent};

pub use add_device::{AddDevice, AddDeviceEvent};

use common::choices::Chosen;
use common::sharing::catalog::Change;
use common::sharing::host::{self, Host};
pub use common::sharing::{Device, Remembered};
use common::state::State;

use crate::library::RemotePath;
use crate::library::listing::Entry;
use crate::store::{self, Store};

/// A request that changes what another device remembers, sent after those
/// before it.
type Write = Pin<Box<dyn Future<Output = ()> + Send>>;

/// This device on the network, and the clients of its library.
pub struct Sharing {
    state: Entity<Store<State>>,
    network: Network,
    /// The user wants the library shared. Applied once the network is on.
    serving: bool,
    /// What the server reads, and the clients that ask or are in.
    host: Host,
    /// Those that wait for the network to start.
    waiting: Vec<async_channel::Sender<Result<Arc<Node>, SharedString>>>,
    /// The connections to the devices whose library is read.
    links: HashMap<EndpointId, Link>,
    /// What this device tells others that it played, in order.
    writes: async_channel::Sender<Write>,
    _state: Subscription,
    _changes: Task<()>,
    _writes: Task<()>,
}

/// The connection to a device whose library is read.
struct Link {
    status: LinkStatus,
    /// Those that wait for it to be connected.
    waiting: Vec<async_channel::Sender<Result<Peer, SharedString>>>,
    /// Kept to finish while it connects.
    _connecting: Option<Task<()>>,
}

/// Where the connection to a device is, for the library to say it.
#[derive(Debug, Clone)]
pub enum LinkStatus {
    Connecting,
    /// Its user is asked to let this device in.
    Waiting,
    Connected(Peer),
    /// Its reason was said to those that waited.
    Failed,
}

/// Where the network is.
enum Network {
    Off,
    /// Kept to finish: dropping it would cancel the start.
    Starting {
        _started: Task<()>,
    },
    On {
        node: Arc<Node>,
        _events: Task<()>,
    },
    Failed(SharedString),
}

/// What [`ServerWindow`] shows of the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Off,
    Starting,
    /// Shared, with the id that others dial.
    Serving(EndpointId),
    Failed(SharedString),
}

impl Sharing {
    pub fn new(state: Entity<Store<State>>, cx: &mut Context<Self>) -> Self {
        let observed = cx.observe(&state, |sharing, state, cx| {
            if let (true, Network::On { node, .. }) = (sharing.serving, &sharing.network) {
                let state = state.read(cx).data();
                node.set_roots(host::roots(state));
                sharing.host.remember(state);
            }
        });
        let (host, changed) = Host::new();
        let applying = cx.spawn(async move |sharing, cx| {
            while let Ok(change) = changed.recv().await {
                let applied = sharing.update(cx, |sharing, cx| sharing.apply(change, cx));
                if applied.is_err() {
                    break;
                }
            }
        });
        let (writes, to_write) = async_channel::unbounded::<Write>();
        let writing = cx.background_spawn(async move {
            while let Ok(write) = to_write.recv().await {
                write.await;
            }
        });
        Self {
            state,
            network: Network::Off,
            serving: false,
            host,
            waiting: Vec::new(),
            links: HashMap::new(),
            writes,
            _state: observed,
            _changes: applying,
            _writes: writing,
        }
    }

    /// Asks the device that shares `media` how far it was played and what was
    /// chosen for it: nothing if it cannot tell. Awaited on any executor.
    pub fn remembered(
        &mut self,
        media: &RemotePath,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = Remembered> + use<> {
        let peer = self.peer(media.server, cx);
        let media = media.clone();
        async move {
            let Ok(Ok(peer)) = peer.recv().await else {
                return Remembered::default();
            };
            let told = match peer.remembered(media.root.id, media.path).await {
                Ok(told) => told,
                Err(e) => {
                    warn!("cannot know what {} remembers: {e}", peer.name());
                    return Remembered::default();
                }
            };
            let chosen = told.chosen.and_then(|chosen| {
                (serde_json::from_str(&chosen.0))
                    .inspect_err(|e| warn!("ignoring what {} chose: {e}", peer.name()))
                    .ok()
            });
            Remembered {
                progress: told.progress.map(Into::into),
                chosen: chosen.unwrap_or_default(),
            }
        }
    }

    /// Tells the device that shares `media` how far it was played.
    pub fn record(
        &mut self,
        media: &RemotePath,
        position: f64,
        duration: f64,
        cx: &mut Context<Self>,
    ) {
        self.write(media, cx, move |peer, media| {
            peer.record(media.root.id, media.path, position, duration)
        });
    }

    /// Tells the device that shares `media` all that is now chosen for it.
    pub fn choose(&mut self, media: &RemotePath, chosen: &Chosen, cx: &mut Context<Self>) {
        let json = match serde_json::to_string(chosen) {
            Ok(json) => share::Chosen(json),
            Err(e) => {
                warn!("cannot tell what was chosen: {e}");
                return;
            }
        };
        self.write(media, cx, move |peer, media| {
            peer.choose(media.root.id, media.path, json)
        });
    }

    /// Sends what `ask` makes to the device of `media`, once those before it
    /// are sent.
    fn write(
        &mut self,
        media: &RemotePath,
        cx: &mut Context<Self>,
        ask: impl FnOnce(Peer, RemotePath) -> share::Pending<()> + Send + 'static,
    ) {
        let peer = self.peer(media.server, cx);
        let media = media.clone();
        let _ = self.writes.try_send(Box::pin(async move {
            let Ok(Ok(peer)) = peer.recv().await else {
                return;
            };
            let name = peer.name().to_owned();
            if let Err(e) = ask(peer, media).await {
                warn!("cannot tell {name} what was played: {e}");
            }
        }));
    }

    /// Keeps what a client changed in the state.
    fn apply(&mut self, change: Change, cx: &mut Context<Self>) {
        store::update(&self.state, cx, move |state| change.apply(state));
        cx.notify(); // the library shows how far it was played
    }

    /// The user wants the library shared, even while the network starts.
    pub fn is_serving(&self) -> bool {
        self.serving
    }

    pub fn status(&self) -> Status {
        match (&self.network, self.serving) {
            (Network::Failed(error), _) => Status::Failed(error.clone()),
            (Network::Starting { .. }, true) => Status::Starting,
            (Network::On { node, .. }, true) => Status::Serving(node.id()),
            (_, _) => Status::Off,
        }
    }

    pub fn asking(&self) -> &[Device] {
        self.host.asking()
    }

    /// The clients let in, and whether each is connected now.
    pub fn clients<'a>(&'a self, cx: &'a gpui::App) -> impl Iterator<Item = (&'a Device, bool)> {
        let clients = &self.state.read(cx).data().sharing.clients;
        clients
            .iter()
            .map(|client| (client, self.host.is_connected(client.id)))
    }

    /// The network, once it is on: started now if it is not. Awaited on any
    /// executor.
    pub fn node(
        &mut self,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<Arc<Node>, SharedString>> {
        let (send, receive) = async_channel::bounded(1);
        match &self.network {
            Network::On { node, .. } => {
                let _ = send.try_send(Ok(node.clone()));
            }
            Network::Starting { .. } => self.waiting.push(send),
            Network::Off | Network::Failed(_) => {
                self.waiting.push(send);
                self.start(cx);
            }
        }
        receive
    }

    /// The devices whose library the user added.
    pub fn devices<'a>(&self, cx: &'a gpui::App) -> &'a [Device] {
        &self.state.read(cx).data().sharing.servers
    }

    /// What a device calls itself, or the start of its id before it said it.
    pub fn device_name(&self, server: EndpointId, cx: &gpui::App) -> SharedString {
        match self.devices(cx).iter().find(|known| known.id == server) {
            Some(known) => known.name.clone().into(),
            None => server.fmt_short().to_string().into(),
        }
    }

    /// Adds a device to read its library, under the start of its id until it
    /// tells its name.
    pub fn add_device(&mut self, server: EndpointId, cx: &mut Context<Self>) {
        store::update(&self.state, cx, move |state| {
            state.sharing.add_server(server)
        });
        cx.notify();
    }

    /// Forgets a device, and closes the connection to it.
    pub fn remove_device(&mut self, server: EndpointId, cx: &mut Context<Self>) {
        store::update(&self.state, cx, move |state| {
            state.sharing.remove_server(server)
        });
        self.links.remove(&server);
        cx.notify();
    }

    pub fn link(&self, server: EndpointId) -> Option<&LinkStatus> {
        self.links.get(&server).map(|link| &link.status)
    }

    /// The devices added, as entries of the library.
    pub fn device_entries(&self, cx: &gpui::App) -> Vec<Entry> {
        (self.devices(cx).iter())
            .map(|device| Entry::device(device.id, device.name.clone().into()))
            .collect()
    }

    /// How the connection to `server` goes, while it holds back what the
    /// device shares.
    pub fn link_note(&self, server: EndpointId, cx: &gpui::App) -> Option<SharedString> {
        match self.link(server)? {
            LinkStatus::Connecting => Some("Connecting…".into()),
            LinkStatus::Waiting => Some(
                format!(
                    "Waiting for {} to let this device in…",
                    self.device_name(server, cx)
                )
                .into(),
            ),
            LinkStatus::Connected(_) | LinkStatus::Failed => None,
        }
    }

    /// The connection to `server`, opened if there is none, or if it failed or
    /// closed. Awaited on any executor; the error is said to the user.
    pub fn peer(
        &mut self,
        server: EndpointId,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<Peer, SharedString>> {
        let (send, receive) = async_channel::bounded(1);
        match self.links.get_mut(&server) {
            Some(Link {
                status: LinkStatus::Connected(peer),
                ..
            }) if !peer.is_closed() => {
                let _ = send.try_send(Ok(peer.clone()));
            }
            Some(Link {
                status: LinkStatus::Connecting | LinkStatus::Waiting,
                waiting,
                ..
            }) => waiting.push(send),
            _ => self.connect(server, send, cx),
        }
        receive
    }

    fn connect(
        &mut self,
        server: EndpointId,
        waiting: async_channel::Sender<Result<Peer, SharedString>>,
        cx: &mut Context<Self>,
    ) {
        let node = self.node(cx);
        let connecting = cx.spawn(async move |sharing, cx| {
            let node = match node.recv().await {
                Ok(Ok(node)) => node,
                Ok(Err(error)) => {
                    let failed = Err(ClientError::Connect(error.to_string()));
                    let _ = sharing.update(cx, |sharing, cx| sharing.connected(server, failed, cx));
                    return;
                }
                Err(_) => return,
            };
            let Connecting { waiting, peer } = node.connect(server, device_name());
            let told = cx.spawn({
                let sharing = sharing.clone();
                async move |cx| {
                    if waiting.recv().await.is_ok() {
                        let _ = sharing.update(cx, |sharing, cx| {
                            if let Some(link) = sharing.links.get_mut(&server) {
                                link.status = LinkStatus::Waiting;
                                cx.notify();
                            }
                        });
                    }
                }
            });
            let connected = peer.await;
            drop(told);
            let _ = sharing.update(cx, |sharing, cx| sharing.connected(server, connected, cx));
        });
        let link = Link {
            status: LinkStatus::Connecting,
            waiting: vec![waiting],
            _connecting: Some(connecting),
        };
        self.links.insert(server, link);
        cx.notify();
    }

    /// The device answered: its name is kept, for the library to show it.
    fn connected(
        &mut self,
        server: EndpointId,
        connected: Result<Peer, ClientError>,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.links.get_mut(&server) else {
            return; // removed meanwhile
        };
        let answer = connected.map_err(|e| SharedString::from(capitalized(&e.to_string())));
        for waiting in link.waiting.drain(..) {
            let _ = waiting.try_send(answer.clone());
        }
        link._connecting = None;
        link.status = match answer {
            Ok(peer) => {
                let name = peer.name().to_owned();
                store::update(&self.state, cx, move |state| {
                    state.sharing.rename_server(server, name.clone());
                });
                LinkStatus::Connected(peer)
            }
            Err(_) => LinkStatus::Failed,
        };
        cx.notify();
    }

    /// Shares the library, starting the network if needed.
    pub fn serve(&mut self, cx: &mut Context<Self>) {
        self.serving = true;
        match &self.network {
            Network::On { node, .. } => node.serve(self.library(cx)),
            Network::Off | Network::Failed(_) => self.start(cx),
            Network::Starting { .. } => {}
        }
        cx.notify();
    }

    /// Lets every client go. The network stays on, for the library of others.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.serving = false;
        if let Network::On { node, .. } = &self.network {
            node.stop_serving();
        }
        self.host.clear();
        cx.notify();
    }

    /// Lets the client in, now and next time.
    pub fn accept(&mut self, client: EndpointId, cx: &mut Context<Self>) {
        let Some(device) = self.host.take_asking(client) else {
            return;
        };
        store::update(&self.state, cx, move |state| {
            state.sharing.let_in(device.clone())
        });
        self.answer(client, Decision::Accept);
        cx.notify();
    }

    pub fn refuse(&mut self, client: EndpointId, cx: &mut Context<Self>) {
        self.host.take_asking(client);
        self.answer(client, Decision::Refuse);
        cx.notify();
    }

    /// Lets the client out, to be asked about again if it comes back.
    pub fn forget(&mut self, client: EndpointId, cx: &mut Context<Self>) {
        store::update(&self.state, cx, move |state| {
            state.sharing.forget_client(client)
        });
        if let Network::On { node, .. } = &self.network {
            node.forget(client);
        }
        cx.notify();
    }

    fn answer(&self, client: EndpointId, decision: Decision) {
        if let Network::On { node, .. } = &self.network {
            node.answer(client, decision);
        }
    }

    /// What is shared: the folders of the library, with the clients let in.
    fn library(&self, cx: &gpui::App) -> share::Library {
        self.host.library(self.state.read(cx).data(), device_name())
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let started = cx.background_spawn(async { host::start() });
        let started = cx.spawn(async move |sharing, cx| {
            let started = started.await;
            let _ = sharing.update(cx, |sharing, cx| sharing.started(started, cx));
        });
        self.network = Network::Starting { _started: started };
    }

    fn started(&mut self, started: anyhow::Result<Node>, cx: &mut Context<Self>) {
        let node = match started {
            Ok(node) => Arc::new(node),
            Err(e) => {
                warn!("cannot start the network: {e:#}");
                let error: SharedString = format!("{e:#}").into();
                for waiting in self.waiting.drain(..) {
                    let _ = waiting.try_send(Err(error.clone()));
                }
                self.network = Network::Failed(error);
                self.serving = false;
                cx.notify();
                return;
            }
        };
        for waiting in self.waiting.drain(..) {
            let _ = waiting.try_send(Ok(node.clone()));
        }
        let events = node.events();
        let events = cx.spawn(async move |sharing, cx| {
            while let Ok(event) = events.recv().await {
                let handled = sharing.update(cx, |sharing, cx| sharing.handle(event, cx));
                if handled.is_err() {
                    return;
                }
            }
        });
        if self.serving {
            node.serve(self.library(cx));
        }
        self.network = Network::On {
            node,
            _events: events,
        };
        cx.notify();
    }

    fn handle(&mut self, event: ServerEvent, cx: &mut Context<Self>) {
        self.host.handle(event);
        cx.notify();
    }
}

/// Errors are written as `cannot …`, sentences start with a capital.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// What this device calls itself, for the others (see
/// [`common::sharing::device_name`]). On Android, the name that the user gave
/// the phone.
pub fn device_name() -> String {
    #[cfg(target_os = "android")]
    let host = crate::phone::device_name().unwrap_or_else(|| "Android".to_owned());
    #[cfg(not(target_os = "android"))]
    let host = common::sharing::machine_name();
    common::sharing::device_name(host)
}
