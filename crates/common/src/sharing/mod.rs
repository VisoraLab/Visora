//! The library shared with other devices: what this one remembers of them, and
//! what its server shows of the folders.

pub mod catalog;
pub mod host;
pub mod key;
pub mod server;

use serde::{Deserialize, Serialize};
use share::EndpointId;

use crate::choices::Chosen;
use crate::history::Progress;
use crate::paths;
use crate::variant::VARIANT;

/// What the device that shares a media remembers of it.
#[derive(Debug, Clone, Default)]
pub struct Remembered {
    pub progress: Option<Progress>,
    pub chosen: Chosen,
}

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

impl SharingMemory {
    /// Lets `client` in, now and next time, under the name it gave last.
    pub fn let_in(&mut self, client: Device) {
        self.clients.retain(|known| known.id != client.id);
        self.clients.push(client);
    }

    /// Lets `client` out: it is asked about again if it comes back.
    pub fn forget_client(&mut self, client: EndpointId) {
        self.clients.retain(|known| known.id != client);
    }

    /// Adds a device to read its library, under the start of its id until it
    /// tells its name.
    pub fn add_server(&mut self, server: EndpointId) {
        if !self.servers.iter().any(|known| known.id == server) {
            let name = server.fmt_short().to_string();
            self.servers.push(Device { id: server, name });
        }
    }

    pub fn remove_server(&mut self, server: EndpointId) {
        self.servers.retain(|known| known.id != server);
    }

    /// Keeps the name that `server` gave.
    pub fn rename_server(&mut self, server: EndpointId, name: String) {
        if let Some(known) = self.servers.iter_mut().find(|known| known.id == server) {
            known.name = name;
        }
    }
}

/// What this device calls itself, for the others: `host`, the name of the
/// machine, then the variant and the profile that run, if not the release's
/// own: `laptop (Nightly, b)`.
pub fn device_name(host: String) -> String {
    let profile = paths::profile().map(|profile| profile.to_string());
    let what: Vec<&str> = [VARIANT.tag(), profile.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    match what.is_empty() {
        true => host,
        false => format!("{host} ({})", what.join(", ")),
    }
}

/// The name of the machine. Not on Android, whose host name is `localhost`:
/// the name of the phone comes from Java.
#[cfg(not(target_os = "android"))]
pub fn machine_name() -> String {
    gethostname::gethostname().to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_let_in_twice_is_kept_once_under_its_last_name() {
        let client = share::SecretKey::from_bytes(&[1; 32]).public();
        let mut memory = SharingMemory::default();
        for name in ["phone", "new phone"] {
            memory.let_in(Device {
                id: client,
                name: name.to_owned(),
            });
        }
        assert_eq!(memory.clients.len(), 1);
        assert_eq!(memory.clients[0].name, "new phone");
    }
}
