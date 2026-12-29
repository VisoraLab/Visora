//! The library shared with other devices: what this one remembers of them, and
//! what its server shows of the folders.

pub mod catalog;
pub mod key;

use serde::{Deserialize, Serialize};
use share::EndpointId;

use crate::choices::Chosen;
use crate::history::Progress;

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
