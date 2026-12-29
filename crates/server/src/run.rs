//! The server running: a loop over what happens, one thing at a time, on the
//! main thread. Each source of events has a thread that hands them to it.

use std::sync::mpsc::{self, Sender};
use std::thread;

use anyhow::{Context as _, bail};
#[cfg(target_os = "linux")]
use common::launch::{self, Program};
use common::sharing::catalog::Change;
use common::sharing::host::{self, Host};
use common::sharing::key::Key;
use common::sharing::server::{self, Ask, Incoming, Network, Status};
use common::state::{self, State};
use common::store::{Access, Store};
use interprocess::local_socket::Stream;
use log::{info, warn};
use share::{Decision, EndpointId, Node, ServerEvent};

#[cfg(target_os = "linux")]
use crate::tray::{self, Click, Tray};

/// What the loop handles.
enum Event {
    /// The network started, or could not.
    Started(anyhow::Result<Node>),
    Server(ServerEvent),
    /// What a client changed, to keep in the state.
    Changed(Change),
    /// The app wrote the state.
    Refreshed,
    Asked(Incoming),
    #[cfg(target_os = "linux")]
    Tray(Click),
}

/// The server and what it tells.
struct Server {
    state: Store<State>,
    host: Host,
    node: Option<Node>,
    status: Status,
    /// The connections of those that follow the status.
    followers: Vec<Stream>,
    #[cfg(target_os = "linux")]
    tray: Option<Tray>,
}

/// What the loop does next.
enum Next {
    Go,
    Stop,
}

/// Shares the library until asked to stop. With `tray`, shows an icon in the
/// tray while it runs. Blocks.
pub fn run(tray: bool) -> anyhow::Result<()> {
    let Some(_lock) = server::claim()? else {
        bail!("the library of this profile is already shared");
    };
    let incoming = server::listen().context("cannot listen to the app")?;
    let state = state::open(Access::ReadWrite);
    let (host, changes) = Host::new();
    let (events, received) = mpsc::channel();
    forward(incoming, &events, Event::Asked);
    forward(changes, &events, Event::Changed);
    forward(state.refreshed(), &events, |()| Event::Refreshed);
    let started = events.clone();
    thread::Builder::new()
        .name("network".into())
        .spawn(move || {
            let _ = started.send(Event::Started(host::start(Key::Server)));
        })?;
    #[cfg(target_os = "linux")]
    let tray = tray.then(|| {
        let (tray, clicks) = Tray::start();
        forward(clicks, &events, Event::Tray);
        tray
    });
    #[cfg(not(target_os = "linux"))]
    if tray {
        warn!("the icon in the tray is only shown under Linux");
    }
    let mut server = Server {
        state,
        host,
        node: None,
        status: Status::default(),
        followers: Vec::new(),
        #[cfg(target_os = "linux")]
        tray,
    };
    server.show();
    info!("starting the network");
    let mut result = Ok(());
    for event in received {
        match server.handle(event, &events) {
            Ok(Next::Go) => {}
            Ok(Next::Stop) => break,
            Err(e) => {
                result = Err(e);
                break;
            }
        }
    }
    info!("the library is no longer shared");
    server.state.close();
    result
}

impl Server {
    fn handle(&mut self, event: Event, events: &Sender<Event>) -> anyhow::Result<Next> {
        match event {
            Event::Started(Ok(node)) => {
                let id = node.id();
                info!("sharing the library as {id}");
                forward(node.events(), events, Event::Server);
                node.serve(self.host.library(self.state.data(), device_name()));
                self.node = Some(node);
                self.status.network = Network::On(id);
                self.tell();
            }
            Event::Started(Err(e)) => {
                self.status.network = Network::Failed(format!("{e:#}"));
                self.tell();
                return Err(e.context("cannot start the network"));
            }
            Event::Server(event) => {
                self.host.handle(event);
                self.tell();
            }
            Event::Changed(change) => {
                self.state.update(move |state| change.apply(state));
                self.host.remember(self.state.data());
            }
            Event::Refreshed => {
                if self.state.refresh() {
                    self.state_changed();
                }
            }
            Event::Asked(Incoming { ask, connection }) => return Ok(self.asked(ask, connection)),
            #[cfg(target_os = "linux")]
            Event::Tray(Click::Open { activation_token }) => {
                let env: Vec<_> = (activation_token.into_iter())
                    .map(|token| ("XDG_ACTIVATION_TOKEN", token))
                    .collect();
                if let Err(e) = launch::start(Program::App, &[], &env) {
                    warn!("{e:#}");
                }
            }
            #[cfg(target_os = "linux")]
            Event::Tray(Click::StopSharing) => return Ok(Next::Stop),
        }
        Ok(Next::Go)
    }

    fn asked(&mut self, ask: Ask, mut connection: Stream) -> Next {
        let next = match ask {
            Ask::Status | Ask::Follow => Next::Go,
            Ask::Accept(client) => {
                self.accept(client);
                Next::Go
            }
            Ask::Refuse(client) => {
                self.host.take_asking(client);
                self.answer(client, Decision::Refuse);
                Next::Go
            }
            Ask::Forget(client) => {
                self.state
                    .update(move |state| state.sharing.forget_client(client));
                if let Some(node) = &self.node {
                    node.forget(client);
                }
                Next::Go
            }
            Ask::Stop => Next::Stop,
        };
        if let Err(e) = server::tell(&mut connection, &self.status) {
            warn!("cannot answer the app: {e}");
        } else if ask == Ask::Follow {
            self.followers.push(connection);
        }
        if !matches!(ask, Ask::Status | Ask::Follow | Ask::Stop) {
            self.tell();
        }
        next
    }

    /// Lets the client in, now and next time.
    fn accept(&mut self, client: EndpointId) {
        let Some(device) = self.host.take_asking(client) else {
            return;
        };
        self.state
            .update(move |state| state.sharing.let_in(device.clone()));
        self.answer(client, Decision::Accept);
    }

    fn answer(&self, client: EndpointId, decision: Decision) {
        if let Some(node) = &self.node {
            node.answer(client, decision);
        }
    }

    /// The folders of the library, or what the server reads, changed.
    fn state_changed(&self) {
        let state = self.state.data();
        if let Some(node) = &self.node {
            node.set_roots(host::roots(state));
        }
        self.host.remember(state);
    }

    /// Tells those that follow, and the tray, what changed.
    fn tell(&mut self) {
        self.status.asking = self.host.asking().to_vec();
        self.status.connected = (self.state.data().sharing.clients.iter())
            .map(|client| client.id)
            .filter(|client| self.host.is_connected(*client))
            .collect();
        let status = &self.status;
        self.followers
            .retain_mut(|follower| server::tell(follower, status).is_ok());
        self.show();
    }

    fn show(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(tray) = &mut self.tray {
            tray.show(tray::Shown {
                connected: self.status.connected.len(),
            });
        }
    }
}

/// Hands what comes on `receiver` to the loop, from a thread of its own.
fn forward<T: Send + 'static>(
    receiver: async_channel::Receiver<T>,
    events: &Sender<Event>,
    event: impl Fn(T) -> Event + Send + 'static,
) {
    let events = events.clone();
    let spawned = thread::Builder::new()
        .name("server-events".into())
        .spawn(move || {
            while let Ok(value) = receiver.recv_blocking() {
                if events.send(event(value)).is_err() {
                    return; // the loop ended
                }
            }
        });
    if let Err(e) = spawned {
        warn!("cannot follow the events of the server: {e}");
    }
}

/// What this device calls itself, for the others.
fn device_name() -> String {
    common::sharing::device_name(common::sharing::machine_name())
}
