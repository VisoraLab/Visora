//! This device on the network: one endpoint, which serves and connects.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iroh::endpoint::presets;
use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey};
use log::warn;
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

use crate::client::{Connecting, Peer, Pending};
use crate::protocol::ALPN;
use crate::server::{Decision, Library, Server, ServerEvent};

/// How long closing waits for the last messages to leave.
const CLOSING: Duration = Duration::from_secs(1);

/// Why the node could not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("cannot start the network runtime: {0}")]
    Runtime(#[source] std::io::Error),
    #[error("cannot open the network endpoint: {0}")]
    Bind(String),
}

/// Where the endpoint can be reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Network {
    /// Anywhere, found by its id through the address lookup of iroh.
    Internet,
    /// This machine only, by its address, for tests.
    #[cfg(test)]
    Local,
}

/// This device, known to others by its [`id`](Self::id). Shares its library
/// once asked to [`serve`](Self::serve), and connects to the library of others.
///
/// Runs iroh on a runtime of its own. Its methods return at once; those that
/// wait return a [`Pending`], to await on any executor.
pub struct Node {
    runtime: Runtime,
    endpoint: Endpoint,
    server: Arc<Server>,
    events: async_channel::Receiver<ServerEvent>,
    accepting: JoinHandle<()>,
}

impl Node {
    /// Starts the node with its key: the same key gives the same id. Blocks
    /// while the endpoint opens.
    pub fn start(key: SecretKey) -> Result<Self, StartError> {
        Self::start_on(key, Network::Internet)
    }

    pub(crate) fn start_on(key: SecretKey, network: Network) -> Result<Self, StartError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("share")
            .enable_all()
            .build()
            .map_err(StartError::Runtime)?;
        let builder = match network {
            Network::Internet => Endpoint::builder(presets::N0),
            #[cfg(test)]
            Network::Local => Endpoint::builder(presets::Minimal)
                .relay_mode(iroh::RelayMode::Disabled)
                .bind_addr("127.0.0.1:0")
                .map_err(|e| StartError::Bind(e.to_string()))?,
        };
        let endpoint = runtime
            .block_on(builder.secret_key(key).bind())
            .map_err(|e| StartError::Bind(e.to_string()))?;
        let (send, events) = async_channel::unbounded();
        let server = Arc::new(Server::new(send));
        let accepting = runtime.spawn({
            let (endpoint, server) = (endpoint.clone(), server.clone());
            async move {
                while let Some(incoming) = endpoint.accept().await {
                    tokio::spawn(server.clone().handle(incoming));
                }
            }
        });
        Ok(Self {
            runtime,
            endpoint,
            server,
            events,
            accepting,
        })
    }

    /// What others dial to reach this device.
    pub fn id(&self) -> EndpointId {
        self.endpoint.id()
    }

    /// Shares `library`, until [`stop_serving`](Self::stop_serving).
    pub fn serve(&self, library: Library) {
        self.server.serve(library);
        self.endpoint.set_alpns(vec![ALPN.to_vec()]);
    }

    /// Closes the connections of the clients, and refuses new ones.
    pub fn stop_serving(&self) {
        self.endpoint.set_alpns(Vec::new());
        self.server.stop();
    }

    pub fn is_serving(&self) -> bool {
        self.server.is_serving()
    }

    /// The folders shared change.
    pub fn set_roots(&self, roots: Vec<PathBuf>) {
        self.server.set_roots(roots);
    }

    /// Answers [`ServerEvent::Asks`].
    pub fn answer(&self, client: EndpointId, decision: Decision) {
        self.server.answer(client, decision);
    }

    /// Lets `client` out, and asks again if it comes back.
    pub fn forget(&self, client: EndpointId) {
        self.server.forget(client);
    }

    /// What happens on the server. There is a single receiver: every event
    /// goes to one of its clones.
    pub fn events(&self) -> async_channel::Receiver<ServerEvent> {
        self.events.clone()
    }

    /// Connects to `server`, introduced as `device`. The first time, it waits
    /// until the user of the server decides.
    pub fn connect(&self, server: impl Into<EndpointAddr>, device: String) -> Connecting {
        let (endpoint, server) = (self.endpoint.clone(), server.into());
        let (told, waiting) = async_channel::bounded(1);
        let peer = Peer::connect(endpoint, server, device, told);
        Connecting {
            waiting,
            peer: Pending::new(self.runtime.spawn(peer)),
        }
    }

    /// Where this node can be reached right now, for tests that have no lookup.
    #[cfg(test)]
    pub(crate) fn addr(&self) -> EndpointAddr {
        let addrs = self.endpoint.bound_sockets();
        EndpointAddr::new(self.id()).with_addrs(addrs.into_iter().map(iroh::TransportAddr::Ip))
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.accepting.abort();
        let endpoint = self.endpoint.clone();
        let closed = self
            .runtime
            .block_on(async { tokio::time::timeout(CLOSING, endpoint.close()).await });
        if closed.is_err() {
            warn!("the network endpoint did not close in time");
        }
    }
}
