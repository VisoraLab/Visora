//! The folders added to the library.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where Android shows the storage of the phone to the user.
#[cfg(target_os = "android")]
pub const SHARED_STORAGE: &str = "/storage/emulated/0";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Folders(Vec<PathBuf>);

/// The videos of the user. On Android, also the downloads, which the system's folder
/// picker refuses to give.
impl Default for Folders {
    fn default() -> Self {
        // `dirs` knows no folder on Android: those of the shared storage.
        #[cfg(target_os = "android")]
        let folders = ["Movies", "Download"]
            .map(|name| PathBuf::from(SHARED_STORAGE).join(name))
            .to_vec();
        #[cfg(not(target_os = "android"))]
        let folders = dirs::video_dir().into_iter().collect();
        Self(folders)
    }
}

impl Folders {
    pub fn iter(&self) -> impl Iterator<Item = &Path> {
        self.0.iter().map(PathBuf::as_path)
    }

    /// Whether this very folder was added.
    pub fn contains(&self, folder: &Path) -> bool {
        self.iter().any(|known| known == folder)
    }

    /// Does nothing if it is already there.
    pub fn add(&mut self, folder: PathBuf) {
        if !self.contains(&folder) {
            self.0.push(folder);
        }
    }

    /// Those the library starts with that the user removed, to add again: the
    /// system's folder picker cannot give some of them.
    pub fn removed_defaults(&self) -> Vec<PathBuf> {
        (Self::default().0.into_iter())
            .filter(|folder| !self.contains(folder))
            .collect()
    }

    /// Forgets a folder. The disk is not touched.
    pub fn remove(&mut self, folder: &Path) {
        self.0.retain(|known| known != folder);
    }

    /// The folders that lead to `folder`, itself included, from the one that
    /// was added. `None` if it is not in the library.
    pub fn trail<'a>(&self, folder: &'a Path) -> Option<Vec<&'a Path>> {
        let mut trail: Vec<_> = folder.ancestors().collect();
        trail.reverse();
        let start = trail.iter().position(|path| self.contains(path))?;
        Some(trail.split_off(start))
    }
}

/// `path` from the root of the disk, without `..`. Blocks.
pub fn absolute(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let has_parent = (absolute.components()).any(|part| part == std::path::Component::ParentDir);
    if has_parent {
        absolute.canonicalize().unwrap_or(absolute)
    } else {
        // Drops the separator at the end, if any.
        absolute.components().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trail_starts_at_the_outermost_added_folder() {
        let [videos, shows, wand] = ["/videos", "/videos/shows", "/videos/shows/wand"];
        let folders = Folders(vec![videos.into(), shows.into()]);
        let trail = folders.trail(Path::new(wand)).unwrap();
        assert_eq!(trail, [videos, shows, wand].map(Path::new));
        assert_eq!(folders.trail(Path::new("/videos2")), None);
    }
}
