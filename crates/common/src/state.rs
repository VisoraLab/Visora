//! What the application remembers on this machine, in a single file.

use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use share::EndpointId;

use crate::choices::Choices;
use crate::history::History;
use crate::library::{Address, Folders};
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
    /// Where the window of the picture in picture was. Its size only tells in which corner.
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
    pub fn forget_played(&mut self, media: &Address) {
        // For one of another device, that device keeps it.
        if let Some(path) = media.local() {
            self.choices.forget(path);
        }
        self.history.forget(media);
    }

    /// Forgets how far all media were played, and what was chosen for them.
    pub fn forget_all_played(&mut self) {
        self.choices.clear();
        self.history.clear();
    }

    /// Forgets a device whose library was read, with its media that were played
    /// or are in the queue.
    pub fn forget_server(&mut self, server: EndpointId) {
        self.sharing.remove_server(server);
        self.history.forget_device(server);
        self.queue.remove_device(server);
    }
}

/// Reads the state, or starts with the default one. Blocks.
pub fn open(access: Access) -> Store<State> {
    Store::open(paths::state().join("state.json"), access)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::history::Progress;
    use crate::library::RemotePath;

    #[test]
    fn every_change_is_found_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("new").join("state.json");
        let film: &'static Address = Box::leak(Box::new(Path::new("film.mkv").into()));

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

        let older = read(
            r#"{
                "history": {
                    "film.mkv": { "position": 30.0, "duration": 100.0, "last_played": 1 }
                },
                "queue": {
                    "entries": [{ "path": "film.mkv", "origin": "user" }],
                    "cursor": { "at": 0 }
                }
            }"#,
        );
        let film = Address::from(Path::new("film.mkv"));
        assert_eq!(older.history.resume_at(&film), Some(30.0));
        assert_eq!(older.queue.current(), Some(&film));
    }

    #[test]
    fn media_of_a_device_are_kept_until_it_is_forgotten() {
        let server = share::SecretKey::from_bytes(&[1; 32]).public();
        let root = r#"{ "id": 18446744073709551615, "name": "Videos" }"#;
        let folder = RemotePath::root(server, serde_json::from_str(root).unwrap());
        let shared = Address::Remote(folder).join("film.mkv").unwrap();
        let file = Address::from(Path::new("film.mkv"));
        let mut state = State::default();
        for media in [&file, &shared] {
            state.queue.add(media.clone());
            state.history.record(media, 30.0, 100.0);
        }
        state.queue.select(&shared);

        let json = serde_json::to_string(&state).unwrap();
        let mut read: State = serde_json::from_str(&json).unwrap();
        assert_eq!(read.queue.current(), Some(&shared));
        assert_eq!(
            read.history.get(&shared).and_then(Progress::resume_at),
            Some(30.0)
        );

        // An older version still reads the file, with one that is gone.
        let raw: serde_json::Value = serde_json::from_str(&json).unwrap();
        let entries = raw["queue"]["entries"].as_array().unwrap();
        assert!(entries.iter().all(|entry| entry["path"].is_string()));

        read.forget_server(server);
        assert_eq!(read.history.recent(), [&file]);
        let left: Vec<_> = (read.queue.entries().iter())
            .map(|entry| &entry.media)
            .collect();
        assert_eq!(left, [&file]);
    }
}
