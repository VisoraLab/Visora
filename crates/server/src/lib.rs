//! The server of the library: shares the folders of the library of a profile
//! with the devices let in, without any interface. On the desktop, the program
//! `visora-server` runs it; on Android, the `ShareService`, in a process of
//! its own. The app talks to it through its socket (`common::sharing::server`).
//!
//! It runs as a loop over what happens, one thing at a time, on the thread that
//! calls [`run`]. Each source of events has a thread that hands them to it.
//!
//! It keeps the machine awake while a device is connected: let in, with its
//! connection open, which it keeps as long as its app runs and reaches this
//! machine, even when it reads nothing. Then for as long as
//! `sharing.awake_unread` says, also after sharing starts.

#[cfg(not(target_os = "android"))]
pub mod awake;
#[cfg(any(target_os = "linux", windows))]
pub mod screen;

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Instant, SystemTime};

use anyhow::{Context as _, bail};
use common::language::Language;
use common::settings::{self, Settings, SharingSettings};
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

    /// Writes its texts in the language of the settings (`None` for that of the system), before
    /// the first status and each time the user chooses another. Nothing on Android, whose system
    /// gives its own.
    fn speak(&mut self, _language: Option<Language>) {}
}

/// What keeps the machine from sleeping: the system on the desktop
/// ([`awake::System`]), the `ShareService` on Android.
pub trait Stay {
    /// Called each time what is wanted changes, and with [`Awake::Sleeps`] at the end.
    fn stay(&mut self, awake: Awake);
}

/// Whether the machine may sleep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Awake {
    Sleeps,
    Stays { lid: Lid, why: Why },
}

/// What closing the lid does while the machine stays awake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lid {
    /// It goes to sleep all the same.
    Sleeps,
    /// It stays awake, its session locked, its screen off.
    TurnsTheScreenOff,
}

/// Why the machine stays awake, told to the user by the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// The names of the devices connected, in order.
    Read { by: Vec<String> },
    /// None is: until then, or for as long as sharing goes on (`None`).
    Waits { until: Option<SystemTime> },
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
    /// The app wrote the settings.
    SettingsRefreshed,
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
    /// Only read, for what keeps the machine awake.
    settings: Store<Settings>,
    stay: Box<dyn Stay>,
    reading: Reading,
    /// What `stay` was told last.
    awake: Option<Awake>,
    /// When the machine may sleep, if nothing changes until then.
    sleeps_at: Option<Instant>,
}

/// Whether a device reads the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    Now,
    /// None has since then, or since sharing started.
    Not {
        since: Moment,
    },
}

/// A moment, on the clock that measures how long, and on the one that shows
/// the time to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Moment {
    instant: Instant,
    wall: SystemTime,
}

/// What the loop does next.
enum Next {
    Go,
    Stop,
}

/// Shares the library under `name` until asked to stop, shown by `indicator`
/// while it runs, the machine kept awake by `stay`. Blocks.
pub fn run(name: String, indicator: Option<Indicator>, stay: Box<dyn Stay>) -> anyhow::Result<()> {
    let Some(_lock) = server::claim()? else {
        bail!("the library of this profile is already shared");
    };
    let incoming = server::listen().context("cannot listen to the app")?;
    let state = state::open(Access::ReadWrite);
    // Written: only its thread follows what the app writes.
    let settings = settings::open(Access::ReadWrite);
    let (host, changes) = Host::new();
    let (events, received) = mpsc::channel();
    forward(incoming, &events, Event::Asked);
    forward(changes, &events, Event::Changed);
    forward(state.refreshed(), &events, |()| Event::Refreshed);
    forward(settings.refreshed(), &events, |()| Event::SettingsRefreshed);
    let started = events.clone();
    thread::Builder::new()
        .name("network".into())
        .spawn(move || {
            let _ = started.send(Event::Started(host::start(Key::Server)));
        })?;
    let show = indicator.map(|Indicator { show, asks }| {
        forward(asks, &events, Event::Chosen);
        let mut show = show;
        show.speak(settings.data().window.language);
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
        settings,
        stay,
        reading: Reading::Not {
            since: Moment::now(),
        },
        awake: None,
        sleeps_at: None,
    };
    server.show();
    server.keep_awake();
    info!("starting the network");
    let mut result = Ok(());
    loop {
        let event = match server.sleeps_at {
            Some(at) => match received.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => {
                    server.keep_awake();
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match received.recv() {
                Ok(event) => event,
                Err(_) => break,
            },
        };
        let handled = server.handle(event, &events);
        server.keep_awake();
        match handled {
            Ok(Next::Go) => {}
            Ok(Next::Stop) => break,
            Err(e) => {
                result = Err(e);
                break;
            }
        }
    }
    info!("the library is no longer shared");
    server.stay.stay(Awake::Sleeps);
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
            Event::SettingsRefreshed => {
                let before = self.settings.data().window.language;
                self.settings.refresh();
                let language = self.settings.data().window.language;
                if let Some(show) = &mut self.show
                    && language != before
                {
                    show.speak(language);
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

    /// Tells `stay` whether the machine may sleep now, and when it may if
    /// nothing changes.
    fn keep_awake(&mut self) {
        let now = Moment::now();
        let mut names: Vec<_> = self.host.connected().map(ToOwned::to_owned).collect();
        names.sort();
        self.reading = self.reading.next(!names.is_empty(), now);
        let sharing = &self.settings.data().sharing;
        let (awake, sleeps_at) = self.reading.awake(sharing, names, now.instant);
        self.sleeps_at = sleeps_at;
        if self.awake.as_ref() != Some(&awake) {
            self.awake = Some(awake.clone());
            self.stay.stay(awake);
        }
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

impl Reading {
    /// Now that a device is `connected` or not.
    fn next(self, connected: bool, now: Moment) -> Self {
        match (self, connected) {
            (_, true) => Self::Now,
            (Self::Now, false) => Self::Not { since: now },
            (not, false) => not,
        }
    }

    /// Whether the machine may sleep `now`, and when it may if nothing changes,
    /// with the `names` of the devices connected.
    fn awake(
        self,
        sharing: &SharingSettings,
        names: Vec<String>,
        now: Instant,
    ) -> (Awake, Option<Instant>) {
        let lid = match sharing.awake_lid_closed {
            true => Lid::TurnsTheScreenOff,
            false => Lid::Sleeps,
        };
        let stays = |why| Awake::Stays { lid, why };
        let Self::Not { since } = self else {
            return (stays(Why::Read { by: names }), None);
        };
        match sharing.awake_unread.duration() {
            None => (stays(Why::Waits { until: None }), None),
            Some(awake) if now < since.instant + awake => {
                let until = Some(since.wall + awake);
                (stays(Why::Waits { until }), Some(since.instant + awake))
            }
            Some(_) => (Awake::Sleeps, None),
        }
    }
}

impl Moment {
    fn now() -> Self {
        Self {
            instant: Instant::now(),
            wall: SystemTime::now(),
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use common::settings::AwakeUnread;

    use super::*;

    /// The delay starts again each time the last device leaves, and the
    /// machine sleeps once it has passed.
    #[test]
    fn stays_awake_for_a_while_after_the_last_device() {
        let sharing = SharingSettings {
            awake_unread: AwakeUnread::Minutes(5),
            ..SharingSettings::default()
        };
        let start = Moment::now();
        let minutes = |n: u64| Moment {
            instant: start.instant + Duration::from_secs(n * 60),
            wall: start.wall + Duration::from_secs(n * 60),
        };
        let waits = |until: u64| Awake::Stays {
            lid: Lid::Sleeps,
            why: Why::Waits {
                until: Some(minutes(until).wall),
            },
        };
        let reading = Reading::Not { since: start };
        let at = |reading: Reading, n| reading.awake(&sharing, Vec::new(), minutes(n).instant);
        assert_eq!(at(reading, 4), (waits(5), Some(minutes(5).instant)));
        let reading = reading.next(true, minutes(4));
        let by = vec!["Pixel".to_owned()];
        let read = Awake::Stays {
            lid: Lid::Sleeps,
            why: Why::Read { by: by.clone() },
        };
        assert_eq!(
            reading.awake(&sharing, by, minutes(20).instant),
            (read, None)
        );
        let reading = reading.next(false, minutes(20)).next(false, minutes(22));
        assert_eq!(at(reading, 24), (waits(25), Some(minutes(25).instant)));
        assert_eq!(at(reading, 25), (Awake::Sleeps, None));
    }
}
