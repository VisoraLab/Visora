//! The library shared with other devices (see the `share` crate).
//!
//! The network starts the first time it is needed, with the key of this device
//! from the keychain. Serving is the user's choice, in [`ServerWindow`], and
//! lasts while the app runs. The clients let in are remembered in the state.

mod key;
mod window;

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{AppContext as _, Context, Entity, SharedString, Subscription, Task};
use log::warn;
use serde::{Deserialize, Serialize};
use share::{Decision, EndpointId, Library, Node, ServerEvent};

pub use window::ServerWindow;

use crate::state::State;
use crate::store::{self, Store};

/// Another device, known by its key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: EndpointId,
    /// What it calls itself.
    pub name: String,
}

/// What the app remembers of the shared library.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SharingMemory {
    /// The clients let in, which are not asked about again.
    pub clients: Vec<Device>,
    /// The devices whose library the user added, to read it.
    pub servers: Vec<Device>,
}

/// This device on the network, and the clients of its library.
pub struct Sharing {
    state: Entity<Store<State>>,
    network: Network,
    /// The user wants the library shared. Applied once the network is on.
    serving: bool,
    /// Unknown clients that want in, the first first.
    asking: Vec<Device>,
    /// The clients in now, with the names they gave.
    connected: HashMap<EndpointId, String>,
    /// Those that wait for the network to start.
    waiting: Vec<async_channel::Sender<Result<Arc<Node>, SharedString>>>,
    _folders: Subscription,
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
        let folders = cx.observe(&state, |sharing, state, cx| {
            if let (true, Network::On { node, .. }) = (sharing.serving, &sharing.network) {
                node.set_roots(
                    state
                        .read(cx)
                        .data()
                        .folders
                        .iter()
                        .map(Into::into)
                        .collect(),
                );
            }
        });
        Self {
            state,
            network: Network::Off,
            serving: false,
            asking: Vec::new(),
            connected: HashMap::new(),
            waiting: Vec::new(),
            _folders: folders,
        }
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
        &self.asking
    }

    /// The clients let in, and whether each is connected now.
    pub fn clients<'a>(&'a self, cx: &'a gpui::App) -> impl Iterator<Item = (&'a Device, bool)> {
        let clients = &self.state.read(cx).data().sharing.clients;
        clients
            .iter()
            .map(|client| (client, self.connected.contains_key(&client.id)))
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
        self.asking.clear();
        self.connected.clear();
        cx.notify();
    }

    /// Lets the client in, now and next time.
    pub fn accept(&mut self, client: EndpointId, cx: &mut Context<Self>) {
        let Some(index) = self.asking.iter().position(|device| device.id == client) else {
            return;
        };
        let device = self.asking.remove(index);
        store::update(&self.state, cx, |state| {
            let clients = &mut state.sharing.clients;
            clients.retain(|known| known.id != client);
            clients.push(device);
        });
        self.answer(client, Decision::Accept);
        cx.notify();
    }

    pub fn refuse(&mut self, client: EndpointId, cx: &mut Context<Self>) {
        self.asking.retain(|device| device.id != client);
        self.answer(client, Decision::Refuse);
        cx.notify();
    }

    /// Lets the client out, to be asked about again if it comes back.
    pub fn forget(&mut self, client: EndpointId, cx: &mut Context<Self>) {
        store::update(&self.state, cx, |state| {
            state.sharing.clients.retain(|known| known.id != client);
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
    fn library(&self, cx: &gpui::App) -> Library {
        let state = self.state.read(cx).data();
        Library {
            name: device_name(),
            roots: state.folders.iter().map(Into::into).collect(),
            allowed: state
                .sharing
                .clients
                .iter()
                .map(|client| client.id)
                .collect(),
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        let started = cx.background_spawn(async {
            let key = key::load()?;
            anyhow::Ok(Node::start(key)?)
        });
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
        match event {
            ServerEvent::Asks { client, device } => {
                self.asking.retain(|asking| asking.id != client);
                self.asking.push(Device {
                    id: client,
                    name: device,
                });
            }
            ServerEvent::Connected { client, device } => {
                self.connected.insert(client, device);
            }
            ServerEvent::Disconnected { client } => {
                self.connected.remove(&client);
                self.asking.retain(|asking| asking.id != client);
            }
        }
        cx.notify();
    }
}

/// What this device calls itself, for the others: the name of the machine, and
/// the profile that runs.
pub fn device_name() -> String {
    let host = gethostname::gethostname().to_string_lossy().into_owned();
    match crate::paths::profile() {
        Some(profile) => format!("{host} ({profile})"),
        None => host,
    }
}
