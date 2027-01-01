//! What the server shows of the folders: what the library shows of them here,
//! with how far each media was played and what was chosen for it, and the
//! subtitles kept with them.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};

use engine::MediaKind;
use log::warn;
use opensubtitles::Downloaded;
use share::{Catalog, Kept, Listed, Remembered};

use crate::choices::{Choices, Chosen};
use crate::history::History;
use crate::library::Address;
use crate::library::listing::{self, Entry, Kind};
use crate::{library, lists, online_subtitles, subtitle_files};

/// A copy of what the state remembers of the media, which the server reads
/// away from the UI thread. The `Sharing` of the app keeps it up to
/// date.
#[derive(Debug, Default)]
pub struct Memory {
    pub history: History,
    pub choices: Choices,
}

/// What a client changed, for the `Sharing` of the app to write in the state.
#[derive(Debug)]
pub enum Change {
    Record {
        media: PathBuf,
        position: f64,
        duration: f64,
    },
    Choose {
        media: PathBuf,
        chosen: Chosen,
    },
}

/// Reads the folders with [`listing`], as the library does, and keeps what is
/// played as the player does.
pub struct LibraryCatalog {
    pub memory: Arc<Mutex<Memory>>,
    pub changes: async_channel::Sender<Change>,
}

impl LibraryCatalog {
    fn memory(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn listed(&self, entries: Vec<Entry>) -> Vec<Listed> {
        let memory = self.memory();
        (entries.into_iter())
            .filter_map(|entry| listed(entry, &memory.history))
            .collect()
    }
}

impl Catalog for LibraryCatalog {
    fn list(&self, folder: &Path) -> io::Result<Vec<Listed>> {
        Ok(self.listed(listing::read(folder)?))
    }

    fn search(&self, folders: &[PathBuf], query: &str, cancelled: &AtomicBool) -> Vec<Listed> {
        self.listed(listing::search(folders, query, cancelled))
    }

    fn thumbnail(&self, media: &Path) -> Option<Vec<u8>> {
        library::thumbnail_jpeg(media)
    }

    fn remembered(&self, media: &Path) -> Remembered {
        let memory = self.memory();
        let chosen = Some(memory.choices.of(media)).filter(|chosen| *chosen != Chosen::default());
        Remembered {
            progress: (memory.history.get(&media.into())).copied().map(Into::into),
            chosen: chosen.and_then(|chosen| {
                let json = serde_json::to_string(&chosen.named());
                json.inspect_err(|e| warn!("cannot tell what was chosen: {e}"))
                    .ok()
                    .map(share::Chosen)
            }),
        }
    }

    fn record(&self, media: &Path, position: f64, duration: f64) {
        let address = Address::from(media);
        if !History::accepts(&address) {
            return;
        }
        // Seen at once by the next request, before the state is written.
        (self.memory().history).record(&address, position, duration);
        let media = media.to_owned();
        let _ = self.changes.try_send(Change::Record {
            media,
            position,
            duration,
        });
    }

    fn choose(&self, media: &Path, chosen: share::Chosen) {
        if !History::accepts(&media.into()) {
            return;
        }
        let chosen: Chosen = match serde_json::from_str(&chosen.0) {
            Ok(chosen) => chosen,
            Err(e) => {
                warn!("ignoring what a client chose: {e}");
                return;
            }
        };
        let chosen = chosen.found(&self.subtitles(media));
        (self.memory().choices).set(media, chosen.clone());
        let media = media.to_owned();
        let _ = self.changes.try_send(Change::Choose { media, chosen });
    }

    fn subtitles(&self, video: &Path) -> Vec<PathBuf> {
        subtitle_files::found_with(video, &subtitle_files::cache())
    }

    fn siblings(&self, media: &Path) -> Vec<PathBuf> {
        lists::siblings(media)
    }

    fn keep_subtitles(&self, video: &Path, kept: Kept, bytes: &[u8]) -> io::Result<PathBuf> {
        let cache = subtitle_files::cache();
        match kept {
            Kept::Chosen { name } => subtitle_files::keep_bytes(&name, bytes, video, &cache),
            Kept::Downloaded { name, language } => {
                let downloaded = Downloaded {
                    name,
                    bytes: bytes.to_vec(),
                    remaining: None,
                };
                online_subtitles::save(&downloaded, language.as_deref(), video, &cache)
            }
        }
    }
}

/// `None` for what is not on this machine, which a listing never gives.
fn listed(entry: Entry, history: &History) -> Option<Listed> {
    let kind = match entry.kind {
        Kind::Folder => share::Kind::Folder,
        Kind::Media(MediaKind::Video) => share::Kind::Video,
        Kind::Media(MediaKind::Audio) => share::Kind::Audio,
        Kind::Device => return None,
    };
    let progress = entry.progress(history).map(Into::into);
    Some(Listed {
        path: entry.address.into_local()?,
        kind,
        size: entry.size,
        modified: entry.modified,
        progress,
    })
}
