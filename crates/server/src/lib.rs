//! The server of the library: shares the folders of the library of a profile
//! with the devices let in, without any interface. On the desktop, the program
//! `visora-server` runs it; on Android, the `ShareService`, in a process of
//! its own. The app talks to it through its socket (`common::sharing::server`).
//!
//! It runs as a loop over what happens, one thing at a time, on the thread that
//! calls [`run`]. Each source of events has a thread that hands them to it.

use std::sync::mpsc::{self, Sender};
use std::thread;

use anyhow::{Context as _, bail};
use common::sharing::catalog::Change;
use common::sharing::host::{self, Host};
use common::sharing::key::Key;
use common::sharing::server::{self, Ask, Incoming, Network, Status};
use common::state::{self, State};
use common::store::{Access, Store};
use interprocess::local_socket::Stream;
use log::{info, warn};
use share::{Decision, EndpointId, Node, ServerEvent};

/// What shows the user that the library is shared, beside the app: the icon in
/// the tray, the notification of Android.
pub trait Show {
    /// Shows `status`, at once and each time it changes.
    fn show(&mut self, status: &Status);
}

/// What shows the server, and what the user chooses there, as the app would
/// ask it.
pub struct Indicator {
    pub show: Box<dyn Show>,
    pub asks: async_channel::Receiver<Ask>,
}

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
    /// Chosen by the user in what shows the server.
    Chosen(Ask),
}

/// The server and what it tells.
struct Server {
    state: Store<State>,
    host: Host,
    node: Option<Node>,
    status: Status,
    /// The connections of those that follow the status.
    followers: Vec<Stream>,
    show: Option<Box<dyn Show>>,
    /// What was shown last, not to show it again.
    shown: Option<Status>,
    /// What this device calls itself, for the others.
    name: String,
}

/// What the loop does next.
enum Next {
    Go,
    Stop,
}

/// Shares the library under `name` until asked to stop, shown by `indicator`
/// while it runs. Blocks.
pub fn run(name: String, indicator: Option<Indicator>) -> anyhow::Result<()> {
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
    let show = indicator.map(|Indicator { show, asks }| {
        forward(asks, &events, Event::Chosen);
        show
    });
    let mut server = Server {
        state,
        host,
        node: None,
        status: Status::default(),
        followers: Vec::new(),
        show,
        shown: None,
        name,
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
                node.serve(self.host.library(self.state.data(), self.name.clone()));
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
            Event::Asked(Incoming {
                ask,
                mut connection,
            }) => {
                let next = self.decide(&ask);
                if let Err(e) = server::tell(&mut connection, &self.status) {
                    warn!("cannot answer the app: {e}");
                } else if ask == Ask::Follow {
                    self.followers.push(connection);
                }
                return Ok(next);
            }
            Event::Chosen(ask) => return Ok(self.decide(&ask)),
        }
        Ok(Next::Go)
    }

    /// Does what the app or the user asks.
    fn decide(&mut self, ask: &Ask) -> Next {
        let next = match *ask {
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

    /// Tells those that follow, and what shows the server, what changed.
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
        let Some(show) = &mut self.show else {
            return;
        };
        if self.shown.as_ref() != Some(&self.status) {
            show.show(&self.status);
            self.shown = Some(self.status.clone());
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
