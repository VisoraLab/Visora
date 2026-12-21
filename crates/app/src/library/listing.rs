//! Reads what a folder holds.

use std::cmp::Ordering;
use std::fs::{self, DirEntry};
use std::io;
use std::path::{Path, PathBuf};

use engine::MediaKind;
use gpui::SharedString;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Media(MediaKind),
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub name: SharedString,
    pub kind: Kind,
}

impl Entry {
    pub fn folder(path: &Path) -> Self {
        Self {
            name: super::name(path),
            path: path.to_owned(),
            kind: Kind::Folder,
        }
    }
}

/// The folders then the media of `folder`, each sorted by name. Blocks.
pub fn read(folder: &Path) -> io::Result<Vec<Entry>> {
    let mut entries: Vec<_> = fs::read_dir(folder)?
        .filter_map(|entry| recognize(&entry.ok()?))
        .collect();
    entries.sort_by(|a, b| {
        let is_media = |entry: &Entry| entry.kind != Kind::Folder;
        is_media(a)
            .cmp(&is_media(b))
            .then_with(|| natural(&a.name, &b.name))
    });
    Ok(entries)
}

/// `None` if there is no reason to show it.
fn recognize(entry: &DirEntry) -> Option<Entry> {
    if is_hidden(entry) {
        return None;
    }
    let path = entry.path();
    let mut kind = entry.file_type().ok()?;
    if kind.is_symlink() {
        kind = fs::metadata(&path).ok()?.file_type();
    }
    let kind = if kind.is_dir() {
        Kind::Folder
    } else {
        Kind::Media(MediaKind::of(&path)?)
    };
    Some(Entry {
        name: super::name(&path),
        path,
        kind,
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
fn natural(a: &str, b: &str) -> Ordering {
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
        let entries = read(dir.path()).unwrap();
        let found: Vec<_> = entries.iter().map(|e| (e.name.as_ref(), e.kind)).collect();
        let expected = [
            ("season.mp4", Kind::Folder),
            ("z", Kind::Folder),
            ("a.mp3", Kind::Media(MediaKind::Audio)),
            ("b.MKV", Kind::Media(MediaKind::Video)),
        ];
        assert_eq!(found, expected);
    }
}
