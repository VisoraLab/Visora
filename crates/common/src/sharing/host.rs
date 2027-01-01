//! This device as the server of its library, without any interface: what it
//! shares, the clients that ask or are in, and what they change. Driven by
//! the process `visora-server`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use share::{EndpointId, Library, Node, ServerEvent};

use super::Device;
use super::catalog::{Change, LibraryCatalog, Memory};
use super::key::{self, Key};
use crate::state::State;

/// What the server of this device reads and hears. The state stays with its
/// owner: it gives it to [`Host::library`] and [`Host::remember`], and writes
/// in it the [`Change`]s of [`Host::new`].
pub struct Host {
    /// What the server reads of the state, a copy kept up to date while the
    /// library is shared.
    memory: Arc<Mutex<Memory>>,
    /// What clients change of it, for the owner of the state.
    changes: async_channel::Sender<Change>,
    /// Unknown clients that want in, the first first.
    asking: Vec<Device>,
    /// The clients in now, with the names they gave.
    connected: HashMap<EndpointId, String>,
}

impl Host {
    /// With what the clients change, to be written in the state as it comes.
    pub fn new() -> (Self, async_channel::Receiver<Change>) {
        let (changes, changed) = async_channel::unbounded();
        let host = Self {
            memory: Arc::default(),
            changes,
            asking: Vec::new(),
            connected: HashMap::new(),
        };
        (host, changed)
    }

    /// What is shared: the folders of `state`, with the clients it let in,
    /// under `name`. Gives the server what `state` remembers now.
    pub fn library(&self, state: &State, name: String) -> Library {
        self.remember(state);
        Library {
            name,
            roots: roots(state),
            allowed: (state.sharing.clients.iter())
                .map(|client| client.id)
                .collect(),
            catalog: Arc::new(LibraryCatalog {
                memory: self.memory.clone(),
                changes: self.changes.clone(),
            }),
        }
    }

    /// Gives the server what `state` remembers now: to be called whenever it
    /// changes while the library is shared.
    pub fn remember(&self, state: &State) {
        let mut memory = self.memory.lock().unwrap_or_else(PoisonError::into_inner);
        *memory = Memory {
            history: state.history.clone(),
            choices: state.choices.clone(),
        };
    }

    /// Follows the clients from what the server tells.
    pub fn handle(&mut self, event: ServerEvent) {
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
    }

    /// Unknown clients that want in, the first first.
    pub fn asking(&self) -> &[Device] {
        &self.asking
    }

    pub fn is_connected(&self, client: EndpointId) -> bool {
        self.connected.contains_key(&client)
    }

    /// The names that the clients in now gave.
    pub fn connected(&self) -> impl Iterator<Item = &str> {
        self.connected.values().map(String::as_str)
    }

    /// Takes `client` out of those asking: `None` if it was not. The caller
    /// answers the node, and keeps it in the state (see
    /// [`SharingMemory::let_in`](super::SharingMemory::let_in)).
    pub fn take_asking(&mut self, client: EndpointId) -> Option<Device> {
        let index = self.asking.iter().position(|device| device.id == client)?;
        Some(self.asking.remove(index))
    }

    /// No client asks or is in anymore: the library is no longer shared.
    pub fn clear(&mut self) {
        self.asking.clear();
        self.connected.clear();
    }
}

impl Change {
    /// Keeps what a client changed in `state`.
    pub fn apply(&self, state: &mut State) {
        match self {
            Self::Record {
                media,
                position,
                duration,
            } => state
                .history
                .record(&media.as_path().into(), *position, *duration),
            Self::Choose { media, chosen } => state.choices.set(media, chosen.clone()),
        }
    }
}

/// The folders shared: those of the library.
pub fn roots(state: &State) -> Vec<PathBuf> {
    state.folders.iter().map(Into::into).collect()
}

/// Starts the network, with one of the keys of this device. Blocks.
pub fn start(key: Key) -> anyhow::Result<Node> {
    let key = key::load(key)?;
    Ok(Node::start(key)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(byte: u8) -> EndpointId {
        share::SecretKey::from_bytes(&[byte; 32]).public()
    }

    #[test]
    fn a_client_that_asks_again_is_asked_about_once() {
        let (mut host, _) = Host::new();
        for name in ["phone", "phone again"] {
            host.handle(ServerEvent::Asks {
                client: id(1),
                device: name.to_owned(),
            });
        }
        assert_eq!(host.asking().len(), 1);
        assert_eq!(host.asking()[0].name, "phone again");
        host.handle(ServerEvent::Disconnected { client: id(1) });
        assert!(host.asking().is_empty(), "gone before the answer");
        assert_eq!(host.take_asking(id(1)), None);
    }
}
