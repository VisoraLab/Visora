//! Where the user is in the library.

use std::path::PathBuf;

use super::Address;

/// Where the user is in the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// The list of the folders that were added.
    Root,
    /// The videos played lately.
    Recent,
    /// The devices added, whose library is read.
    Devices,
    /// Any folder: of the disk, even out of the library, of a device, or a
    /// device itself.
    Folder(Address),
}

impl Place {
    /// A folder of this machine.
    pub fn local(path: PathBuf) -> Self {
        Self::Folder(Address::Local(path))
    }

    /// The place that holds it, for the menu of the place.
    pub fn parent(&self) -> Option<Self> {
        let Self::Folder(address) = self else {
            return None;
        };
        match address.parent() {
            Some(parent) => Some(Self::Folder(parent)),
            None => address.server().map(|_| Self::Devices),
        }
    }

    /// In the Stream section, rather than in the folders of this machine.
    pub fn is_remote(&self) -> bool {
        match self {
            Self::Root | Self::Recent => false,
            Self::Devices => true,
            Self::Folder(address) => address.server().is_some(),
        }
    }
}
