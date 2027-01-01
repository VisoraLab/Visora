//! The server of the library seen from the app: started when the user shares,
//! followed while it runs, and told who comes in. It runs on once the app is
//! closed, and the next app finds it. On the desktop, it is the program
//! `visora-server`; on Android, the `ShareService`, in a process of its own.

use std::thread;
use std::time::{Duration, Instant};

use common::settings::Settings;
use common::sharing::server::{self, Ask, Network};
use common::state::State;
use gpui::{App, AppContext as _, Context, Entity, SharedString, Task};
use i18n::tr;
use log::warn;
use share::EndpointId;

use super::Device;
use crate::store::{self, Store};

/// How long a server that was just started has to listen.
const START_PATIENCE: Duration = Duration::from_secs(10);
/// Between two attempts to reach it.
const RETRY: Duration = Duration::from_millis(100);
/// Between two looks for a server that something else may start: the tile of
/// Android, the launcher of the server on the desktop.
const WATCH: Duration = Duration::from_secs(1);

/// The server of this profile, as the app knows it.
pub struct Server {
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
    status: Status,
    /// Follows the server, or waits for one.
    _following: Option<Task<()>>,
}

/// What the window of sharing shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Off,
    /// Started, not heard yet.
    Starting,
    Running(server::Status),
    Failed(SharedString),
}

impl Server {
    /// Follows the server, if one already runs, or once one does.
    pub fn new(
        state: Entity<Store<State>>,
        settings: Entity<Store<Settings>>,
        cx: &mut Context<Self>,
    ) -> Self {
        // The devices let in are in the state, which the server writes.
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let mut server = Self {
            state,
            settings,
            status: Status::Off,
            _following: None,
        };
        server.follow(Duration::ZERO, cx);
        server
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// The library is shared, or about to be.
    pub fn is_serving(&self) -> bool {
        match &self.status {
            Status::Starting => true,
            Status::Running(status) => !matches!(status.network, Network::Failed(_)),
            Status::Off | Status::Failed(_) => false,
        }
    }

    /// Unknown devices that want in, the first first.
    pub fn asking(&self) -> &[Device] {
        match &self.status {
            Status::Running(status) => &status.asking,
            Status::Off | Status::Starting | Status::Failed(_) => &[],
        }
    }

    /// The devices let in, and whether each reads the library now.
    pub fn clients<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = (&'a Device, bool)> {
        let connected: &[EndpointId] = match &self.status {
            Status::Running(status) => &status.connected,
            Status::Off | Status::Starting | Status::Failed(_) => &[],
        };
        let clients = &self.state.read(cx).data().sharing.clients;
        clients
            .iter()
            .map(move |client| (client, connected.contains(&client.id)))
    }

    /// Starts the server, unless it runs.
    pub fn serve(&mut self, cx: &mut Context<Self>) {
        if self.is_serving() {
            return;
        }
        if let Err(e) = launch(self.settings.read(cx).data()) {
            warn!("{e:#}");
            self.status = Status::Failed(format!("{e:#}").into());
            cx.notify();
            return;
        }
        self.status = Status::Starting;
        self.follow(START_PATIENCE, cx);
        cx.notify();
    }

    /// Stops sharing: the server ends. Awaited on any executor.
    pub fn stop(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.ask(Ask::Stop, cx)
    }

    /// Lets the device in, now and next time.
    pub fn accept(&mut self, client: EndpointId, cx: &mut Context<Self>) {
        self.ask(Ask::Accept(client), cx).detach();
    }

    pub fn refuse(&mut self, client: EndpointId, cx: &mut Context<Self>) {
        self.ask(Ask::Refuse(client), cx).detach();
    }

    /// Lets the device out, to be asked about again if it comes back. Written
    /// here too, as no server may run; one that runs lets in those of the state
    /// it started with, and is told to close the connection.
    pub fn forget(&mut self, client: EndpointId, cx: &mut Context<Self>) {
        store::update(&self.state, cx, move |state| {
            state.sharing.forget_client(client)
        });
        match self.status {
            Status::Starting | Status::Running(_) => self.ask(Ask::Forget(client), cx).detach(),
            Status::Off | Status::Failed(_) => {}
        }
    }

    /// Sends `ask` to the server. What changes comes back by [`Self::follow`].
    fn ask(&mut self, ask: Ask, cx: &mut Context<Self>) -> Task<()> {
        cx.background_spawn(async move {
            if let Err(e) = server::ask(&ask) {
                warn!("cannot ask the server {ask:?}: {e:#}");
            }
        })
    }

    /// Hears the server each time it changes, and the next one once it ends,
    /// whatever starts it. Gives one that is starting `patience` to be heard.
    fn follow(&mut self, patience: Duration, cx: &mut Context<Self>) {
        let (heard, statuses) = async_channel::unbounded();
        // The connection blocks while the server runs: not on an executor.
        let spawned = thread::Builder::new()
            .name("server-follow".into())
            .spawn(move || watch(server::follow, patience, WATCH, &heard));
        if let Err(e) = spawned {
            warn!("cannot follow the server: {e}");
            return;
        }
        self._following = Some(cx.spawn(async move |server, cx| {
            while let Ok(status) = statuses.recv().await {
                let heard = server.update(cx, |server, cx| {
                    let status = match status {
                        Some(status) => Status::Running(status),
                        None => server.status.ended(),
                    };
                    if server.status != status {
                        server.status = status;
                        cx.notify();
                    }
                });
                if heard.is_err() {
                    return;
                }
            }
        }));
    }
}

impl Status {
    /// What it becomes once no server is heard.
    fn ended(&self) -> Self {
        match self {
            Self::Running(server::Status {
                network: Network::Failed(error),
                ..
            }) => Self::Failed(error.clone().into()),
            Self::Starting => Self::Failed(tr!("server-not-started").into()),
            Self::Off | Self::Running(_) | Self::Failed(_) => Self::Off,
        }
    }
}

/// Sends what each server says, then `None` once it ends, or once `patience` is
/// over without any. Looks for the next one every `rest`, until nobody listens.
fn watch<S: Iterator<Item = server::Status>>(
    mut follow: impl FnMut() -> anyhow::Result<S>,
    patience: Duration,
    rest: Duration,
    heard: &async_channel::Sender<Option<server::Status>>,
) {
    // Until when a server is expected.
    let mut expected = Some(Instant::now() + patience);
    while !heard.is_closed() {
        // One that just stopped may still take the connection, and say nothing.
        let mut spoke = false;
        for status in follow().into_iter().flatten() {
            spoke = true;
            if heard.send_blocking(Some(status)).is_err() {
                return; // the app no longer follows
            }
        }
        if spoke || expected.is_some_and(|deadline| Instant::now() >= deadline) {
            expected = None;
            if heard.send_blocking(None).is_err() {
                return;
            }
        }
        thread::sleep(if expected.is_some() { RETRY } else { rest });
    }
}

/// Starts the program of the server, beside the app, with an icon in the tray
/// if the user wants it.
#[cfg(not(target_os = "android"))]
fn launch(settings: &Settings) -> anyhow::Result<()> {
    use common::launch::{self, Program};

    let args: Vec<std::ffi::OsString> = match settings.sharing.tray_icon {
        true => vec!["--tray".into()],
        false => Vec::new(),
    };
    launch::start(Program::Server, &args, &[])
}

/// Starts the service of the server, with its notification.
#[cfg(target_os = "android")]
fn launch(_: &Settings) -> anyhow::Result<()> {
    crate::phone::share()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_started_by_something_else_is_heard() {
        let (heard, statuses) = async_channel::unbounded();
        let status = server::Status::default();
        let mut servers = vec![
            Ok(vec![status.clone()]),
            Ok(Vec::new()), // stopped, its socket still there
            Err(anyhow::anyhow!("no server runs")),
        ];
        let watching = thread::spawn(move || {
            let follow = || match servers.pop() {
                Some(server) => server.map(Vec::into_iter),
                None => anyhow::bail!("no server runs"),
            };
            watch(follow, Duration::ZERO, Duration::ZERO, &heard);
        });
        assert_eq!(statuses.recv_blocking(), Ok(None));
        assert_eq!(statuses.recv_blocking(), Ok(Some(status)));
        assert_eq!(statuses.recv_blocking(), Ok(None));
        drop(statuses);
        watching.join().unwrap();
    }
}
