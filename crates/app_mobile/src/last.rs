//! The media played last and where it was, opened again at launch.
//!
//! Kept in a file of the private folder of the app: the kind of location on the first
//! line (`file` or `url`), the position in seconds on the second, then the path or the
//! address.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use engine::Location;
use log::warn;

const FILE_NAME: &str = "last-media";

/// A media, and the position to play it from.
#[derive(Debug, Clone)]
pub struct Last {
    pub location: Location,
    /// In seconds from the start.
    pub position: f64,
}

/// What is saved in `folder`, if anything.
pub fn load(folder: &Path) -> Option<Last> {
    let path = folder.join(FILE_NAME);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            warn!("cannot read {}: {e}", path.display());
            return None;
        }
    };
    let mut lines = text.splitn(3, '\n');
    let (Some(kind), Some(position), Some(target)) = (lines.next(), lines.next(), lines.next())
    else {
        warn!("cannot understand {}", path.display());
        return None;
    };
    let location = match kind {
        "file" => Location::File(PathBuf::from(target)),
        "url" => Location::Url(target.to_owned()),
        _ => {
            warn!("cannot understand {}: unknown kind {kind}", path.display());
            return None;
        }
    };
    let position = position.parse().unwrap_or_else(|_| {
        warn!("cannot understand the position in {}", path.display());
        0.0
    });
    Some(Last { location, position })
}

/// Saves `last` in `folder`, replacing what was there. Writes to the disk: not on the
/// thread of the interface, unless the app is quitting.
pub fn save(folder: &Path, last: &Last) {
    let Last { location, position } = last;
    let text = match location {
        Location::File(path) => match path.to_str() {
            Some(path) => format!("file\n{position}\n{path}"),
            None => {
                warn!("cannot remember {}: not UTF-8", path.display());
                return;
            }
        },
        Location::Url(url) => format!("url\n{position}\n{url}"),
    };
    let path = folder.join(FILE_NAME);
    if let Err(e) = fs::write(&path, text) {
        warn!("cannot write {}: {e}", path.display());
    }
}
