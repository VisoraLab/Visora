//! The folders and the media the user wants at hand.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The last one added first.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Favorites(Vec<PathBuf>);

#[cfg_attr(
    not(target_os = "android"),
    allow(dead_code, reason = "only android shows them yet")
)]
impl Favorites {
    pub fn iter(&self) -> impl Iterator<Item = &Path> {
        self.0.iter().map(PathBuf::as_path)
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.iter().any(|known| known == path)
    }

    /// Those already there keep their place.
    pub fn add<'a>(&mut self, paths: impl IntoIterator<Item = &'a Path>) {
        for path in paths {
            if !self.contains(path) {
                self.0.insert(0, path.to_owned());
            }
        }
    }

    pub fn remove<'a>(&mut self, paths: impl IntoIterator<Item = &'a Path>) {
        for path in paths {
            self.0.retain(|known| known != path);
        }
    }
}
