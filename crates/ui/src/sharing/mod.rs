//! The library of other devices, read through the network (see the `share`
//! crate). This device shares its own from another process, the server, which
//! [`Server`] starts and follows.
//!
//! The network starts the first time it is needed, with a key of this device
//! from the keychain. The devices whose library the user added are remembered
//! in the state, and connected to once the library or the player needs them.

mod add_device;
pub mod server;
pub mod view;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use gpui::{AppContext as _, Context, Entity, SharedString, Task};
use i18n::tr;
use log::warn;
use share::{ClientError, Connecting, EndpointId, Node, Peer};

pub use add_device::{AddDevice, AddDeviceEvent};
pub use server::Server;

use common::choices::Chosen;
use common::lists;
use common::sharing::host;
use common::sharing::key::Key;
pub use common::sharing::{Device, Remembered};
use common::state::State;

use crate::library::listing::Entry;
use crate::library::{Address, RemotePath};
use crate::store::{self, Store};

/// A request that changes what another device remembers, sent after those
/// before it.
type Write = Pin<Box<dyn Future<Output = ()> + Send>>;

/// This device on the network, as a reader of the library of others.
pub struct Sharing {
    state: Entity<Store<State>>,
    network: Network,
    /// Those that wait for the network to start.
    waiting: Vec<async_channel::Sender<Result<Arc<Node>, SharedString>>>,
    /// The connections to the devices whose library is read.
    links: HashMap<EndpointId, Link>,
    /// What this device tells others that it played, in order.
    writes: async_channel::Sender<Write>,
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
    On(Arc<Node>),
}

impl Sharing {
    pub fn new(state: Entity<Store<State>>, cx: &mut Context<Self>) -> Self {
        let (writes, to_write) = async_channel::unbounded::<Write>();
        let writing = cx.background_spawn(async move {
            while let Ok(write) = to_write.recv().await {
                write.await;
            }
        });
        Self {
            state,
            network: Network::Off,
            waiting: Vec::new(),
            links: HashMap::new(),
            writes,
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

    /// The media that go with `media`, itself included, in the order to play them,
    /// for the queue: found here, or by the device that shares it. `media` alone if
    /// that device cannot tell.
    pub fn siblings(&mut self, media: &Address, cx: &mut Context<Self>) -> Task<Vec<Address>> {
        let media = media.clone();
        let remote = match &media {
            Address::Local(path) => {
                let path = path.clone();
                return cx.background_spawn(async move {
                    (lists::siblings(&path).into_iter())
                        .map(Address::Local)
                        .collect()
                });
            }
            Address::Device(_) => return Task::ready(vec![media]),
            Address::Remote(remote) => remote.clone(),
        };
        let peer = self.peer(remote.server, cx);
        cx.background_spawn(async move {
            let Ok(Ok(peer)) = peer.recv().await else {
                return vec![media];
            };
            match peer.siblings(remote.root.id, remote.path.clone()).await {
                Ok(siblings) if siblings.contains(&remote.path) => (siblings.into_iter())
                    .map(|path| {
                        Address::Remote(RemotePath {
                            path,
                            ..remote.clone()
                        })
                    })
                    .collect(),
                Ok(_) => vec![media],
                Err(e) => {
                    warn!("cannot know what goes with {}: {e}", remote.path);
                    vec![media]
                }
            }
        })
    }

    /// The first of `media` that can still be played: a file that is gone, or that
    /// its device no longer shares, is skipped, like all those of a device that
    /// cannot be reached.
    pub fn first_there(
        &mut self,
        media: Vec<Address>,
        cx: &mut Context<Self>,
    ) -> Task<Option<Address>> {
        cx.spawn(async move |sharing, cx| {
            let mut unreachable = HashSet::new();
            for media in media {
                match &media {
                    Address::Local(path) => {
                        let path = path.clone();
                        let exists = cx.background_spawn(async move { path.exists() });
                        if exists.await {
                            return Some(media);
                        }
                    }
                    Address::Remote(remote) if !unreachable.contains(&remote.server) => {
                        let peer = (sharing)
                            .update(cx, |sharing, cx| sharing.peer(remote.server, cx))
                            .ok()?;
                        let Ok(Ok(peer)) = peer.recv().await else {
                            unreachable.insert(remote.server);
                            continue;
                        };
                        // Only answered for a file that is there.
                        let asked = peer.remembered(remote.root.id, remote.path.clone());
                        if asked.await.is_ok() {
                            return Some(media);
                        }
                    }
                    Address::Remote(_) | Address::Device(_) => {}
                }
            }
            None
        })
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

    /// The network, once it is on: started now if it is not. Awaited on any
    /// executor.
    pub fn node(
        &mut self,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<Arc<Node>, SharedString>> {
        let (send, receive) = async_channel::bounded(1);
        match &self.network {
            Network::On(node) => {
                let _ = send.try_send(Ok(node.clone()));
            }
            Network::Starting { .. } => self.waiting.push(send),
            Network::Off => {
                self.waiting.push(send);
                self.start(cx);
            }
        }
        receive
    }

    /// Closes the connections and the network, as the interface ends. The network starts
    /// again if something needs it after.
    pub fn close(&mut self) {
        self.links.clear();
        self.waiting.clear();
        self.network = Network::Off;
    }

    /// The devices whose library the user added.
    pub fn devices<'a>(&self, cx: &'a gpui::App) -> &'a [Device] {
        &self.state.read(cx).data().sharing.servers
    }

    /// Whether what is played of `media` is to be remembered: not once its device
    /// was removed, though it may still play.
    pub fn remembers(&self, media: &Address, cx: &gpui::App) -> bool {
        (media.server())
            .is_none_or(|server| self.devices(cx).iter().any(|known| known.id == server))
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

    /// Forgets a device, with its media that were played or are in the queue, and
    /// closes the connection to it.
    pub fn remove_device(&mut self, server: EndpointId, cx: &mut Context<Self>) {
        store::update(&self.state, cx, move |state| state.forget_server(server));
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
            LinkStatus::Connecting => Some(tr!("device-connecting").into()),
            LinkStatus::Waiting => Some(
                tr!(
                    "device-waiting",
                    device = self.device_name(server, cx).to_string()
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

    fn start(&mut self, cx: &mut Context<Self>) {
        let started = cx.background_spawn(async { host::start(Key::Reader) });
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
                // Tried again by the next one that needs it.
                self.network = Network::Off;
                cx.notify();
                return;
            }
        };
        for waiting in self.waiting.drain(..) {
            let _ = waiting.try_send(Ok(node.clone()));
        }
        self.network = Network::On(node);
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
