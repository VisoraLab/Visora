//! What the server shows of the folders: what the library shows of them here.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use engine::MediaKind;
use share::{Catalog, Listed};

use crate::library::listing::{self, Entry, Kind};

/// Reads the folders with [`listing`], as the library does.
pub struct LibraryCatalog;

impl Catalog for LibraryCatalog {
    fn list(&self, folder: &Path) -> io::Result<Vec<Listed>> {
        let entries = listing::read(folder)?;
        Ok(entries.into_iter().filter_map(listed).collect())
    }

    fn search(&self, folders: &[PathBuf], query: &str, cancelled: &AtomicBool) -> Vec<Listed> {
        let found = listing::search(folders, query, cancelled);
        found.into_iter().filter_map(listed).collect()
    }
}

/// `None` for what is not on this machine, which a listing never gives.
fn listed(entry: Entry) -> Option<Listed> {
    let kind = match entry.kind {
        Kind::Folder => share::Kind::Folder,
        Kind::Media(MediaKind::Video) => share::Kind::Video,
        Kind::Media(MediaKind::Audio) => share::Kind::Audio,
        Kind::Device => return None,
    };
    Some(Listed {
        path: entry.address.into_local()?,
        kind,
        size: entry.size,
        modified: entry.modified,
    })
}
