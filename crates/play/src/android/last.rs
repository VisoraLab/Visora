//! The media played last, opened again when the app is launched from its icon.
//!
//! Kept in a file of the private folder of the app: its kind on the first
//! line (`file` or `url`), then the path or the address.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use engine::Location;
use log::warn;

const FILE_NAME: &str = "last-media";

/// The media saved in `folder`, if any.
pub fn load(folder: &Path) -> Option<Location> {
    let path = folder.join(FILE_NAME);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            warn!("cannot read {}: {e}", path.display());
            return None;
        }
    };
    let location = match text.split_once('\n') {
        Some(("file", path)) => Location::File(PathBuf::from(path)),
        Some(("url", url)) => Location::Url(url.to_owned()),
        _ => {
            warn!("cannot understand {}", path.display());
            return None;
        }
    };
    Some(location)
}

/// Saves `location` in `folder`, replacing the previous one.
pub fn save(folder: &Path, location: &Location) {
    let text = match location {
        Location::File(path) => match path.to_str() {
            Some(path) => format!("file\n{path}"),
            None => {
                warn!("cannot remember {}: not UTF-8", path.display());
                return;
            }
        },
        Location::Url(url) => format!("url\n{url}"),
    };
    let path = folder.join(FILE_NAME);
    if let Err(e) = fs::write(&path, text) {
        warn!("cannot write {}: {e}", path.display());
    }
}
