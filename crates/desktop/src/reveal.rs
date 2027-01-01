//! Showing a file or a folder in the file manager of the system.

use std::path::{Path, PathBuf};

use gpui::{App, AppContext as _};
use log::warn;

#[derive(Debug, PartialEq, Eq)]
enum Shown {
    /// A file, selected in the folder that contains it.
    Selected(PathBuf),
    /// A folder, opened on what it contains.
    Opened(PathBuf),
}

impl Shown {
    /// What can be shown for `path`: the closest folder still there when it is
    /// missing. `None` if its disk is missing too. Blocks.
    fn of(path: &Path) -> Option<Self> {
        let there = path.ancestors().find(|path| path.exists())?;
        Some(if there.is_dir() {
            Self::Opened(there.to_owned())
        } else {
            Self::Selected(there.to_owned())
        })
    }
}

/// Shows `path` in the file manager: a folder is opened, a file is selected in its
/// own. Opens the closest folder if it is missing.
pub fn reveal(path: PathBuf, cx: &mut App) {
    cx.spawn(async move |cx| {
        // A sleeping disk takes seconds to answer.
        let shown = cx.background_spawn(async move {
            let shown = Shown::of(&path);
            if shown.is_none() {
                warn!("cannot show {}: its disk is missing", path.display());
            }
            shown
        });
        let shown = shown.await;
        cx.update(|cx| match shown {
            Some(Shown::Selected(path)) => cx.reveal_path(&path),
            Some(Shown::Opened(folder)) => cx.open_with_system(&folder),
            None => {}
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_is_selected_in_its_folder() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
        let file = folder.join("Cargo.toml");
        let root = folder.ancestors().last().unwrap();
        let opened = |folder: &Path| Some(Shown::Opened(folder.to_owned()));
        assert_eq!(Shown::of(&file), Some(Shown::Selected(file.clone())));
        assert_eq!(Shown::of(folder), opened(folder));
        assert_eq!(Shown::of(root), opened(root));
        let missing = folder.join("missing").join("film.mkv");
        assert_eq!(Shown::of(&missing), opened(folder));
    }
}
