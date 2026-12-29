//! What the application remembers on this machine, in a single file.

use std::path::Path;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::choices::Choices;
use crate::history::History;
use crate::library::Folders;
use crate::lists::{Bookmarks, Queue};
use crate::paths;
use crate::sharing::SharingMemory;
use crate::store::{Access, Store};
use crate::window_bounds::SavedBounds;

/// Paths and such, which mean nothing on another machine: what the user would
/// want to find there belongs to the settings instead.
///
/// A field missing from the file, such as a new one, takes its default value.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub folders: Folders,
    pub history: History,
    pub choices: Choices,
    pub queue: Queue,
    pub bookmarks: Bookmarks,
    /// Where the window was when it was closed.
    pub window: Option<SavedBounds>,
    /// Where the window of the picture in picture was.
    pub pip: Option<SavedBounds>,
    /// Of the sound, from 0 to 1 or more.
    pub volume: Option<f32>,
    /// The OpenSubtitles account the user signed in to. Its password is in the
    /// keychain of the system.
    pub opensubtitles_user: Option<String>,
    pub updates: UpdateMemory,
    /// The devices that share their library with this one, or read it.
    pub sharing: SharingMemory,
}

/// What the application remembers of its updates.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateMemory {
    /// When it last found out whether a newer build exists, so as to look once
    /// a day.
    pub checked: Option<SystemTime>,
    /// The build the user put off with Later: no banner for it, only for a
    /// newer one.
    pub skipped: Option<updates::Build>,
}

impl State {
    /// Forgets that `media` was played, where the user stopped and what was chosen
    /// for it.
    pub fn forget_played(&mut self, media: &Path) {
        self.choices.forget(media);
        self.history.forget(media);
    }
}

/// Reads the state, or starts with the default one. Blocks.
pub fn open(access: Access) -> Store<State> {
    Store::open(paths::state().join("state.json"), access)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_change_is_found_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("new").join("state.json");
        let film = Path::new("film.mkv");

        let mut state = Store::<State>::open(file.clone(), Access::ReadWrite);
        state.update(|state| {
            for folder in Folders::default().iter() {
                state.folders.remove(folder);
            }
        });
        for position in [10.0, 20.0, 30.0] {
            state.update(move |state| state.history.record(film, position, 100.0));
        }
        drop(state);

        let mut other = Store::<State>::open(file.clone(), Access::ReadOnly);
        other.update(|state| state.history.forget(film));
        assert_eq!(other.data().history.resume_at(film), None);
        drop(other);

        let state = Store::<State>::open(file, Access::ReadWrite);
        let folders = &state.data().folders;
        assert_eq!(folders.iter().count(), 0, "the default does not come back");
        assert_eq!(state.data().history.resume_at(film), Some(30.0));
    }

    #[test]
    fn files_of_other_versions_are_understood() {
        let read = |json| serde_json::from_str::<State>(json).unwrap();
        let newer = read(r#"{ "folders": ["films"], "unknown": 1 }"#);
        assert!(newer.folders.contains(Path::new("films")));
        read("{}");
    }
}
