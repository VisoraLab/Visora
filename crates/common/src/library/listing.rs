//! Reads what a folder holds.

use std::cmp::Ordering;
use std::fs::{self, DirEntry};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use engine::MediaKind;

use super::address::{Address, RemotePath};
use crate::history::{History, Progress};
use crate::settings::{Sort, SortBy};

/// A search stops there: nobody reads that many results.
const MAX_FOUND: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Media(MediaKind),
    /// Another device, which opens on the folders it shares.
    Device,
}

impl Kind {
    /// What a click opens in the library, rather than plays.
    pub fn is_folder(self) -> bool {
        match self {
            Self::Folder | Self::Device => true,
            Self::Media(_) => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub address: Address,
    pub name: Arc<str>,
    pub kind: Kind,
    pub modified: Option<SystemTime>,
    /// In bytes. 0 for a folder.
    pub size: u64,
    /// Who knows how far it was played: see [`Entry::progress`].
    pub played: Played,
}

/// Who knows how far a media was played.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Played {
    /// The history of this machine.
    InHistory,
    /// The device that shares it, which said this when it listed it.
    Told(Option<Progress>),
}

impl Entry {
    /// How far it was played.
    pub fn progress(&self, history: &History) -> Option<Progress> {
        match self.played {
            Played::InHistory => history.get(&self.address).copied(),
            Played::Told(progress) => progress,
        }
    }

    /// Keeps what the device that shares it would now say. Nothing to keep for
    /// one that the history of this machine knows.
    pub fn tell(&mut self, now: Option<Progress>) {
        if let Played::Told(progress) = &mut self.played {
            *progress = now;
        }
    }

    /// One of the folders of the user, without looking at the disk.
    pub fn folder(path: &Path) -> Self {
        Self {
            name: super::name(path),
            address: Address::Local(path.to_owned()),
            kind: Kind::Folder,
            modified: None,
            size: 0,
            played: Played::InHistory,
        }
    }

    /// A device that shares its library.
    pub fn device(server: share::EndpointId, name: Arc<str>) -> Self {
        Self {
            address: Address::Device(server),
            name,
            kind: Kind::Device,
            modified: None,
            size: 0,
            played: Played::InHistory,
        }
    }

    /// A folder that a device shares.
    pub fn shared_root(server: share::EndpointId, root: share::Root) -> Self {
        Self {
            name: root.name.clone().into(),
            address: Address::Remote(RemotePath::root(server, root)),
            kind: Kind::Folder,
            modified: None,
            size: 0,
            played: Played::InHistory,
        }
    }

    /// What a search found on a device.
    pub fn found(server: share::EndpointId, found: share::Found) -> Option<Self> {
        let share::Found { root, path, entry } = found;
        let folder = Address::Remote(RemotePath {
            server,
            root,
            path: path.parent()?,
        });
        Self::shared(&folder, entry)
    }

    /// What a folder of a device holds, as `folder` lists it. `None` for a
    /// name that would lead out of it.
    pub fn shared(folder: &Address, entry: share::Entry) -> Option<Self> {
        let kind = match entry.kind {
            share::Kind::Folder => Kind::Folder,
            share::Kind::Video => Kind::Media(MediaKind::Video),
            share::Kind::Audio => Kind::Media(MediaKind::Audio),
        };
        Some(Self {
            address: folder.join(&entry.name)?,
            name: entry.name.into(),
            kind,
            modified: (entry.modified).map(|seconds| UNIX_EPOCH + Duration::from_secs(seconds)),
            size: entry.size,
            played: Played::Told(entry.progress.map(Into::into)),
        })
    }
}

/// The folders and the media of `folder`, in any order. Blocks.
pub fn read(folder: &Path) -> io::Result<Vec<Entry>> {
    let entries = fs::read_dir(folder)?;
    Ok(entries
        .filter_map(|entry| recognize(&entry.ok()?))
        .collect())
}

/// The media of `folder` of this kind, in any order. Blocks.
pub fn media_in(folder: &Path, kind: MediaKind) -> io::Result<Vec<PathBuf>> {
    let mut entries = read(folder)?;
    entries.retain(|entry| entry.kind == Kind::Media(kind));
    Ok(entries
        .into_iter()
        .filter_map(|entry| entry.address.into_local())
        .collect())
}

/// The folders and the media below `roots` whose name has every word of
/// `query`, in any order. Stops early once `cancelled`. Blocks.
pub fn search(roots: &[PathBuf], query: &str, cancelled: &AtomicBool) -> Vec<Entry> {
    let query = query.to_lowercase();
    let mut found = Vec::new();
    // Not twice a folder added with one of its parents.
    let mut to_read: Vec<_> = (roots.iter())
        .filter(|root| !(roots.iter()).any(|other| *root != other && root.starts_with(other)))
        .cloned()
        .collect();
    while let Some(folder) = to_read.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for file in entries.flatten() {
            if cancelled.load(Relaxed) || found.len() == MAX_FOUND {
                return found;
            }
            let Some(entry) = recognize(&file) else {
                continue;
            };
            // Links are not followed: they may lead back here.
            let is_link = file.file_type().is_ok_and(|kind| kind.is_symlink());
            if entry.kind == Kind::Folder && !is_link {
                to_read.push(file.path());
            }
            if has_words(&entry.name, &query) {
                found.push(entry);
            }
        }
    }
    found
}

/// Those of `videos` that are still there and whose name has every word of
/// `query`, in the same order. One of another device is taken as there, without
/// asking it. Stops early once `cancelled`. Blocks.
pub fn existing(videos: Vec<Address>, query: &str, cancelled: &AtomicBool) -> Vec<Entry> {
    let query = query.to_lowercase();
    (videos.into_iter())
        .take_while(|_| !cancelled.load(Relaxed))
        .filter(|video| has_words(&video.name(), &query))
        // Its extension may not say that it is one: it was played anyway.
        .filter_map(|video| match video {
            Address::Local(path) => describe(path, Some(MediaKind::Video)),
            Address::Remote(_) => Some(Entry {
                name: video.name(),
                address: video,
                kind: Kind::Media(MediaKind::Video),
                modified: None,
                size: 0,
                played: Played::InHistory,
            }),
            Address::Device(_) => None,
        })
        .filter(|entry| entry.kind != Kind::Folder)
        .collect()
}

/// The media of `folder` and of those it holds, in the order the library shows
/// them: those of a folder before those of the folders it holds. Blocks.
#[cfg_attr(
    not(target_os = "android"),
    allow(dead_code, reason = "only android adds folders to the queue yet")
)]
pub fn media_below(folder: &Path, order: Sort) -> Vec<PathBuf> {
    let Ok(mut entries) = read(folder) else {
        return Vec::new();
    };
    sort(&mut entries, order);
    let (folders, media): (Vec<_>, Vec<_>) =
        (entries.into_iter()).partition(|entry| entry.kind == Kind::Folder);
    let mut found: Vec<_> = (media.into_iter())
        .filter_map(|entry| entry.address.into_local())
        .collect();
    for folder in folders
        .into_iter()
        .filter_map(|entry| entry.address.into_local())
    {
        // Links are not followed: they may lead back here.
        if !(fs::symlink_metadata(&folder)).is_ok_and(|data| data.is_symlink()) {
            found.extend(media_below(&folder, order));
        }
    }
    found
}

/// `query` is in lowercase.
fn has_words(name: &str, query: &str) -> bool {
    let name = name.to_lowercase();
    query.split_whitespace().all(|word| name.contains(word))
}

/// Folders first, then by `sort`, then by name.
pub fn sort(entries: &mut [Entry], sort: Sort) {
    entries.sort_by(|a, b| {
        let is_media = |entry: &Entry| !entry.kind.is_folder();
        let by_name = || natural(&a.name, &b.name);
        let order = match sort.by {
            SortBy::Name => by_name(),
            SortBy::Modified => b.modified.cmp(&a.modified),
            SortBy::Size => b.size.cmp(&a.size),
        };
        let order = if sort.reversed {
            order.reverse()
        } else {
            order
        };
        is_media(a)
            .cmp(&is_media(b))
            .then(order)
            .then_with(by_name)
            .then_with(|| a.address.local().cmp(&b.address.local()))
    });
}

/// `None` if there is no reason to show it.
fn recognize(entry: &DirEntry) -> Option<Entry> {
    if is_hidden(entry) {
        return None;
    }
    let path = entry.path();
    let media = MediaKind::of(&path);
    let kind = entry.file_type().ok()?;
    if media.is_none() && kind.is_file() {
        return None; // the most common case: do not look any further
    }
    describe(path, media)
}

/// Looks at what is at `path`: a folder, or this kind of media. Blocks.
fn describe(path: PathBuf, media: Option<MediaKind>) -> Option<Entry> {
    let data = fs::metadata(&path).ok()?; // follows links
    let kind = if data.is_dir() {
        Kind::Folder
    } else {
        Kind::Media(media?)
    };
    Some(Entry {
        name: super::name(&path),
        address: Address::Local(path),
        modified: data.modified().ok(),
        // That of a folder says nothing of what it holds.
        size: if kind == Kind::Folder { 0 } else { data.len() },
        kind,
        played: Played::InHistory,
    })
}

fn is_hidden(entry: &DirEntry) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const HIDDEN: u32 = 0x2;
        if (entry.metadata()).is_ok_and(|data| data.file_attributes() & HIDDEN != 0) {
            return true;
        }
    }
    entry.file_name().as_encoded_bytes().starts_with(b".")
}

/// Compares names as people do: without case, and `E2` before `E10`.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a, b);
    loop {
        let (Some(l), Some(r)) = (left.chars().next(), right.chars().next()) else {
            // Then anything that tells them apart, for the order to be stable.
            return left.len().cmp(&right.len()).then_with(|| a.cmp(b));
        };
        let order = if l.is_ascii_digit() && r.is_ascii_digit() {
            let (x, y) = (take_number(&mut left), take_number(&mut right));
            x.len().cmp(&y.len()).then_with(|| x.cmp(y))
        } else {
            left = &left[l.len_utf8()..];
            right = &right[r.len_utf8()..];
            l.to_lowercase().cmp(r.to_lowercase())
        };
        if order.is_ne() {
            return order;
        }
    }
}

/// Removes the digits at the start of `text`, and returns them without the
/// zeros in front.
fn take_number<'a>(text: &mut &'a str) -> &'a str {
    let end = (text.find(|c: char| !c.is_ascii_digit())).unwrap_or(text.len());
    let (digits, rest) = text.split_at(end);
    *text = rest;
    digits.trim_start_matches('0')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_names_as_people_do() {
        let sorted = [
            "a",
            "B",
            "Show E1",
            "show E02",
            "Show E2 bis",
            "Show E10",
            "Show E100",
            "é",
        ];
        for (i, a) in sorted.iter().enumerate() {
            for (j, b) in sorted.iter().enumerate() {
                assert_eq!(natural(a, b), i.cmp(&j), "{a} and {b}");
            }
        }
    }

    #[test]
    fn lists_folders_and_media_only() {
        let dir = tempfile::tempdir().unwrap();
        for file in ["b.MKV", "a.mp3", "notes.txt", ".hidden.mp4", "a.srt"] {
            fs::write(dir.path().join(file), "").unwrap();
        }
        for folder in ["z", ".cache", "season.mp4"] {
            fs::create_dir(dir.path().join(folder)).unwrap();
        }
        let mut entries = read(dir.path()).unwrap();
        sort(&mut entries, Sort::default());
        let found: Vec<_> = entries.iter().map(|e| (e.name.as_ref(), e.kind)).collect();
        let expected = [
            ("season.mp4", Kind::Folder),
            ("z", Kind::Folder),
            ("a.mp3", Kind::Media(MediaKind::Audio)),
            ("b.MKV", Kind::Media(MediaKind::Video)),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn sorts_by_size_after_the_folders() {
        let dir = tempfile::tempdir().unwrap();
        for (file, size) in [("a.mp4", 1), ("b.mp4", 9), ("c.mp4", 9), ("d.mp4", 5)] {
            fs::write(dir.path().join(file), vec![0; size]).unwrap();
        }
        fs::create_dir(dir.path().join("z")).unwrap();
        let mut entries = read(dir.path()).unwrap();
        let mut names = |reversed| {
            let by = SortBy::Size;
            sort(&mut entries, Sort { by, reversed });
            entries
                .iter()
                .map(|e| e.name.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(false), ["z", "b.mp4", "c.mp4", "d.mp4", "a.mp4"]);
        assert_eq!(names(true), ["z", "a.mp4", "d.mp4", "b.mp4", "c.mp4"]);
    }

    #[test]
    fn searches_every_word_in_every_folder() {
        let dir = tempfile::tempdir().unwrap();
        let season = dir.path().join("The Wand").join("S01");
        fs::create_dir_all(&season).unwrap();
        for file in ["The_Wand_E04.mp4", "The_Wand_E05.mp4", "wand e04.txt"] {
            fs::write(season.join(file), "").unwrap();
        }
        let search = |query| {
            // The second root is in the first: nothing is found twice.
            let roots = [dir.path().to_owned(), season.clone()];
            let mut found = search(&roots, query, &AtomicBool::new(false));
            sort(&mut found, Sort::default());
            let names = found.iter().map(|e| e.name.to_string());
            names.collect::<Vec<_>>()
        };
        assert_eq!(search("e04 WAND"), ["The_Wand_E04.mp4"]);
        let all = ["The Wand", "The_Wand_E04.mp4", "The_Wand_E05.mp4"];
        assert_eq!(search("wand"), all);
        assert!(search("wand e06").is_empty());
    }

    #[test]
    fn only_existing_files_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        for file in ["b film.mkv", "a film", "other.mkv"] {
            fs::write(dir.path().join(file), "").unwrap();
        }
        fs::create_dir(dir.path().join("film.mkv")).unwrap();
        let played = [
            "b film.mkv",
            "gone film.mkv",
            "film.mkv",
            "a film",
            "other.mkv",
        ]
        .map(|file| Address::from(dir.path().join(file)));
        let existing = |query| {
            let found = existing(played.to_vec(), query, &AtomicBool::new(false));
            let names = found.iter().map(|e| e.name.to_string());
            names.collect::<Vec<_>>()
        };
        assert_eq!(existing(""), ["b film.mkv", "a film", "other.mkv"]);
        assert_eq!(existing("FILM"), ["b film.mkv", "a film"]);
    }

    #[test]
    fn queues_a_folder_before_those_it_holds() {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["Season 2", "Season 1"] {
            fs::create_dir(dir.path().join(folder)).unwrap();
        }
        for file in [
            "Season 2/E1.mkv",
            "Season 1/E2.mkv",
            "Season 1/E1.mkv",
            "Pilot.mkv",
        ] {
            fs::write(dir.path().join(file), "").unwrap();
        }
        let found = media_below(dir.path(), Sort::default());
        let names: Vec<_> = (found.iter())
            .map(|path| path.strip_prefix(dir.path()).unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "Pilot.mkv",
                "Season 1/E1.mkv",
                "Season 1/E2.mkv",
                "Season 2/E1.mkv"
            ]
            .map(Path::new)
        );
    }
}
