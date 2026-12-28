//! Where an entry of the library is: on this machine, or on another device.

use std::path::{Path, PathBuf};

use gpui::SharedString;
use share::{EndpointId, RelPath, Root};

/// What an entry is, wherever it is: what opens it, what the library knows it
/// by. A folder or a file, told apart by the [`Kind`](super::listing::Kind)
/// of its entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Address {
    /// On this machine.
    Local(PathBuf),
    /// The top of what a device shares: the list of its folders.
    Device(EndpointId),
    /// Below one of the folders that a device shares.
    Remote(RemotePath),
}

/// A file or folder of the library of another device.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RemotePath {
    pub server: EndpointId,
    /// Its id to ask for it, its name for the breadcrumb.
    pub root: Root,
    /// Empty for the root itself.
    pub path: RelPath,
}

impl Address {
    /// The file of this machine: what the history, the queue, thumbnails and
    /// the file manager need. `None` elsewhere, where they do not apply.
    pub fn local(&self) -> Option<&Path> {
        match self {
            Self::Local(path) => Some(path),
            Self::Device(_) | Self::Remote(_) => None,
        }
    }

    pub fn into_local(self) -> Option<PathBuf> {
        match self {
            Self::Local(path) => Some(path),
            Self::Device(_) | Self::Remote(_) => None,
        }
    }

    /// The device it is on, `None` on this machine.
    pub fn server(&self) -> Option<EndpointId> {
        match self {
            Self::Local(_) => None,
            Self::Device(server) => Some(*server),
            Self::Remote(remote) => Some(remote.server),
        }
    }

    /// Its last name. A device has none of its own here: the state knows it.
    pub fn name(&self) -> SharedString {
        match self {
            Self::Local(path) => super::name(path),
            Self::Device(server) => server.fmt_short().to_string().into(),
            Self::Remote(remote) => remote.name().into(),
        }
    }

    /// The folder that holds it. A shared folder is held by its device, and a
    /// device by nothing.
    pub fn parent(&self) -> Option<Self> {
        match self {
            Self::Local(path) => path.parent().map(|parent| Self::Local(parent.to_owned())),
            Self::Device(_) => None,
            Self::Remote(remote) => Some(match remote.path.parent() {
                Some(path) => Self::Remote(RemotePath {
                    path,
                    ..remote.clone()
                }),
                None => Self::Device(remote.server),
            }),
        }
    }

    /// What the folder holds under `name`. `None` for a device, which holds
    /// its roots rather than names, and for a name that would lead out.
    pub fn join(&self, name: &str) -> Option<Self> {
        match self {
            Self::Local(path) => Some(Self::Local(path.join(name))),
            Self::Device(_) => None,
            Self::Remote(remote) => Some(Self::Remote(RemotePath {
                path: remote.path.join(name).ok()?,
                ..remote.clone()
            })),
        }
    }
}

impl RemotePath {
    /// A folder that a device shares, itself.
    pub fn root(server: EndpointId, root: Root) -> Self {
        Self {
            server,
            root,
            path: RelPath::root(),
        }
    }

    /// Its last name, that of its root for the root itself.
    pub fn name(&self) -> String {
        match self.path.name() {
            Some(name) => name.to_owned(),
            None => self.root.name.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_folder_goes_up_to_its_device_then_nowhere() {
        let server = share::SecretKey::generate().public();
        let root = Address::Remote(RemotePath::root(server, shared_root()));
        let film = root.join("Films").and_then(|films| films.join("film.mkv"));
        let film = film.expect("plain names");
        let ancestors: Vec<_> = std::iter::successors(Some(film), Address::parent)
            .map(|address| address.name().to_string())
            .collect();
        assert_eq!(ancestors[..3], ["film.mkv", "Films", "Videos"]);
        assert_eq!(ancestors.len(), 4, "then the device, which has no parent");
        assert_eq!(root.parent(), Some(Address::Device(server)));
        assert_eq!(root.join(".."), None);
    }

    /// The first folder of a device, as it would list it: only `share` makes
    /// their ids.
    fn shared_root() -> Root {
        serde_json::from_str(r#"{"id": 0, "name": "Videos"}"#).unwrap()
    }
}
