//! Where the entries of a place come from: the disk, or another device.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use gpui::SharedString;
use log::warn;
use share::{Peer, RelPath};

use super::address::Address;
use super::listing::{self, Entry};
use crate::settings::Sort;

/// What to read for a place.
pub enum Source {
    Folder(PathBuf),
    /// Searches these folders, and those they hold.
    Below(Vec<PathBuf>),
    /// Only these videos.
    Played(Vec<PathBuf>),
    /// What a device shares at this address, a device or one of its folders,
    /// once connected.
    Shared {
        peer: async_channel::Receiver<Result<Peer, SharedString>>,
        at: Address,
    },
}

/// Reads the entries, in the order to show them. Blocks on the disk, or waits
/// for the network. Stops early once `cancelled`. The error is said to the
/// user.
pub async fn read(
    source: Source,
    query: &str,
    sort: Sort,
    cancelled: &AtomicBool,
) -> Result<Vec<Entry>, SharedString> {
    let mut entries = match source {
        Source::Folder(folder) => listing::read(&folder).map_err(|e| {
            warn!("cannot read {}: {e}", folder.display());
            SharedString::from(format!("Cannot read the folder: {e}"))
        })?,
        Source::Below(roots) => listing::search(&roots, query, cancelled),
        // Already in order.
        Source::Played(videos) => return Ok(listing::existing(videos, query, cancelled)),
        Source::Shared { peer, at } => {
            let peer = (peer.recv().await).map_err(|_| SharedString::from("Cancelled"))??;
            shared(&peer, &at, query).await.map_err(|e| {
                warn!("cannot read {at:?}: {e}");
                SharedString::from(format!("Cannot read the library of the device: {e}"))
            })?
        }
    };
    listing::sort(&mut entries, sort);
    Ok(entries)
}

/// What the device has at `at`, or below it whose name has every word of
/// `query`: the device searches, as this machine does.
async fn shared(peer: &Peer, at: &Address, query: &str) -> Result<Vec<Entry>, share::ClientError> {
    if !query.is_empty() {
        let (root, path) = match at {
            Address::Remote(remote) => (Some(remote.root.id), remote.path.clone()),
            Address::Device(_) | Address::Local(_) => (None, RelPath::root()),
        };
        let found = peer.search(root, path, query.to_owned()).await?;
        let server = peer.id();
        return Ok(found
            .into_iter()
            .filter_map(|found| Entry::found(server, found))
            .collect());
    }
    Ok(match at {
        Address::Local(_) => Vec::new(),
        Address::Device(server) => (peer.roots().await?.into_iter())
            .map(|root| Entry::shared_root(*server, root))
            .collect(),
        Address::Remote(remote) => {
            let listed = peer.list(remote.root.id, remote.path.clone()).await?;
            (listed.into_iter())
                .filter_map(|entry| Entry::shared(at, entry))
                .collect()
        }
    })
}
