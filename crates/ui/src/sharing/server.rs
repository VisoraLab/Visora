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
use log::{debug, warn};
use share::EndpointId;

use super::Device;
use crate::store::{self, Store};

/// How long a server that was just started has to listen.
const START_PATIENCE: Duration = Duration::from_secs(10);
/// Between two attempts to reach it.
const RETRY: Duration = Duration::from_millis(100);

/// The server of this profile, as the app knows it.
pub struct Server {
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
    status: Status,
    /// Follows the server while it runs.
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
    /// Follows the server, if one already runs.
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

    /// Hears the server each time it changes, until it ends. Tries to reach it
    /// for `patience`, as it may be starting.
    fn follow(&mut self, patience: Duration, cx: &mut Context<Self>) {
        let (heard, statuses) = async_channel::unbounded();
        // The connection blocks while the server runs: not on an executor.
        let spawned = thread::Builder::new()
            .name("server-follow".into())
            .spawn(move || {
                let deadline = Instant::now() + patience;
                let followed = loop {
                    match server::follow() {
                        Ok(followed) => break followed,
                        Err(e) if Instant::now() >= deadline => {
                            debug!("no server: {e:#}");
                            return;
                        }
                        Err(_) => thread::sleep(RETRY),
                    }
                };
                for status in followed {
                    if heard.send_blocking(status).is_err() {
                        return; // the app no longer follows
                    }
                }
            });
        if let Err(e) = spawned {
            warn!("cannot follow the server: {e}");
            return;
        }
        self._following = Some(cx.spawn(async move |server, cx| {
            while let Ok(status) = statuses.recv().await {
                let heard = server.update(cx, |server, cx| {
                    server.status = Status::Running(status);
                    cx.notify();
                });
                if heard.is_err() {
                    return;
                }
            }
            let _ = server.update(cx, |server, cx| {
                server.status = match &server.status {
                    Status::Running(server::Status {
                        network: Network::Failed(error),
                        ..
                    }) => Status::Failed(error.clone().into()),
                    Status::Starting => Status::Failed("The server did not start".into()),
                    Status::Off | Status::Running(_) | Status::Failed(_) => Status::Off,
                };
                cx.notify();
            });
        }));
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
