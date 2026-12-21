//! What the application remembers on this machine, in a single file.

use std::env;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use zconf::{ConfigManager, Json};

use crate::library::Folders;

/// The state and its file. It can only be changed with `update_with_err`,
/// which also writes it. That blocks: not for what changes all the time.
pub type StateFile = ConfigManager<State, Json>;

/// Paths and such, which mean nothing on another machine: what the user would
/// want to find there belongs to the settings instead.
///
/// A field missing from the file, such as a new one, takes its default value.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub folders: Folders,
}

/// Reads the state, or starts with the default one. Blocks.
pub fn open() -> StateFile {
    StateFile::new(dir().join("state.json"))
}

fn dir() -> PathBuf {
    if cfg!(debug_assertions) {
        // At the root of the repository, not to touch the installed player.
        return [env!("CARGO_MANIFEST_DIR"), "..", "..", "state"]
            .iter()
            .collect();
    }
    dirs::state_dir() // only Linux has one
        .or_else(dirs::data_local_dir)
        .unwrap_or_else(env::temp_dir)
        .join("visora")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[test]
    fn remembers_that_every_folder_was_removed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("new").join("state.json");
        let mut state = StateFile::new(&file);
        state
            .update_with_err(|state| {
                state.folders = Folders::default();
                state.folders.add("films".into());
            })
            .unwrap();
        assert!(
            StateFile::new(&file)
                .data()
                .folders
                .contains(Path::new("films"))
        );

        let empty = r#"{ "folders": [] }"#;
        fs::write(&file, empty).unwrap();
        let state = StateFile::new(&file);
        assert_eq!(
            state.data().folders.iter().count(),
            0,
            "the default does not come back"
        );
    }

    #[test]
    fn files_of_other_versions_are_understood() {
        let read = |json| serde_json::from_str::<State>(json).unwrap();
        let newer = read(r#"{ "folders": ["films"], "unknown": 1 }"#);
        assert!(newer.folders.contains(Path::new("films")));
        read("{}");
    }
}
