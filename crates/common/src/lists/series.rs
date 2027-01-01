//! Finds the other episodes of a series by the names of the files.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use engine::MediaKind;
use log::warn;

use crate::library::{Address, RemotePath, media_in, natural};

/// The media that go with `media`, itself included, in the order to play them:
/// the episodes of the same series, or the songs of the same folder. Blocks.
pub fn siblings(media: &Path) -> Vec<PathBuf> {
    let alone = || vec![media.to_owned()];
    let (Some(kind), Some(folder)) = (MediaKind::of(media), media.parent()) else {
        return alone();
    };
    let title = title(media);
    if kind == MediaKind::Video && title.is_none() {
        return alone(); // a film
    }
    let mut found = match media_in(folder, kind) {
        Ok(found) => found,
        Err(e) => {
            warn!("cannot look for episodes in {}: {e}", folder.display());
            return alone();
        }
    };
    found.retain(|other| match kind {
        MediaKind::Audio => true,
        MediaKind::Video => self::title(other) == title,
    });
    if !found.iter().any(|other| other == media) {
        found.push(media.to_owned());
    }
    found.sort_by(|a, b| compare_paths(a, b));
    found
}

/// Whether the name of `media` is that of an episode of a series.
pub fn is_series(media: &Path) -> bool {
    MediaKind::of(media) == Some(MediaKind::Video) && title(media).is_some()
}

/// The media among `paths`, in the order to play them.
pub fn among(paths: &[PathBuf]) -> Vec<PathBuf> {
    let media = paths.iter().filter(|path| MediaKind::of(path).is_some());
    let mut media: Vec<_> = media.cloned().collect();
    media.sort_by(|a, b| compare_paths(a, b));
    media
}

/// The media of this machine, then device by device: see [`compare_paths`].
pub fn compare(a: &Address, b: &Address) -> Ordering {
    match (a, b) {
        (Address::Local(a), Address::Local(b)) => compare_paths(a, b),
        (Address::Remote(a), Address::Remote(b)) => (a.server.cmp(&b.server))
            .then_with(|| natural(&a.root.name, &b.root.name))
            .then_with(|| a.root.cmp(&b.root))
            .then_with(|| {
                let path = |remote: &RemotePath| PathBuf::from_iter(remote.path.names());
                compare_paths(&path(a), &path(b))
            }),
        (a, b) => a.cmp(b),
    }
}

/// Folder by folder, then as people sort names.
fn compare_paths(a: &Path, b: &Path) -> Ordering {
    let folder = |path: &Path| {
        path.parent()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    natural(&folder(a), &folder(b))
        .then_with(|| natural(&name(a), &name(b)))
        .then_with(|| a.cmp(b))
}

/// The title of the series that `media` is an episode of, to be compared with
/// others. Empty if the name only has a number. `None` for anything else.
fn title(media: &Path) -> Option<String> {
    let name = name(media);
    let bytes = name.as_bytes();
    let is_letter = |byte: u8| byte.is_ascii_alphanumeric() || !byte.is_ascii();
    let starts = || {
        // Only at the start of a word. Bytes that are not ASCII are letters.
        (0..name.len()).filter(|&at| at == 0 || !is_letter(bytes[at - 1]))
    };
    // From the most certain to the least.
    let at = (starts().find(|&at| is_episode(&bytes[at..])))
        .or_else(|| starts().find(|&at| is_dash_number(&bytes[at..])))
        .or_else(|| starts().find(|&at| is_last_number(&bytes[at..])));
    match at {
        Some(at) => Some(name[..at].trim_end_matches([' ', '-', '(', '[']).to_owned()),
        None => is_first_number(bytes).then(String::new),
    }
}

/// The name without its extension, however its words are separated.
fn name(media: &Path) -> String {
    let stem = media.file_stem().unwrap_or_default().to_string_lossy();
    let words = stem.to_lowercase().replace(['.', '_'], " ");
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What follows a number of `min` to `max` digits at the start of `text`.
fn number(text: &[u8], min: usize, max: usize) -> Option<&[u8]> {
    let digits = (text.iter())
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    (min..=max).contains(&digits).then(|| &text[digits..])
}

fn ends_word(rest: &[u8]) -> bool {
    !(rest.first()).is_some_and(|byte| byte.is_ascii_alphanumeric() || !byte.is_ascii())
}

/// `s01e02`, `s01 e02`, `1x02`, `e02`, `ep 2` or `episode 2`.
fn is_episode(text: &[u8]) -> bool {
    let after_e = |rest: &[u8]| {
        let rest = rest.strip_prefix(b" ").unwrap_or(rest);
        rest.strip_prefix(b"e")
            .is_some_and(|rest| number(rest, 1, 4).is_some())
    };
    let is_whole = |rest: Option<&[u8]>| rest.is_some_and(ends_word);
    if let Some(rest) = text.strip_prefix(b"s").and_then(|rest| number(rest, 1, 2)) {
        return after_e(rest); // then maybe a second episode, as in `e01e02`
    }
    if let Some(rest) = number(text, 1, 2).and_then(|rest| rest.strip_prefix(b"x")) {
        return is_whole(number(rest, 2, 3));
    }
    for word in [&b"episode"[..], b"ep"] {
        if let Some(rest) = text.strip_prefix(word) {
            let rest = rest.strip_prefix(b" ").unwrap_or(rest);
            return is_whole(number(rest, 1, 4));
        }
    }
    text.strip_prefix(b"e")
        .is_some_and(|rest| is_whole(number(rest, 1, 4)))
}

/// `- 02`, but not a year.
fn is_dash_number(text: &[u8]) -> bool {
    text.strip_prefix(b"- ")
        .and_then(|rest| number(rest, 1, 3))
        .is_some_and(ends_word)
}

/// `02` at the end, or before something in brackets. Not `2`: films have
/// sequels.
fn is_last_number(text: &[u8]) -> bool {
    number(text, 2, 3).is_some_and(|rest| {
        let rest = rest.trim_ascii_start();
        rest.is_empty() || matches!(rest[0], b'[' | b'(')
    })
}

/// `02 - …`
fn is_first_number(text: &[u8]) -> bool {
    number(text, 1, 3).is_some_and(|rest| rest.starts_with(b" - "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn recognizes_episodes() {
        let title = |name: &str| title(Path::new(name));
        for name in [
            "The Wand_S01E11.mp4",
            "the.wand.s1e2.1080p.x264.mkv",
            "The Wand - S01 E02 - Pilot.mkv",
            "The Wand 1x02.mkv",
            "The Wand (1x02).mkv",
            "The_Wand_E11.mkv",
            "The Wand Episode 3.mkv",
            "The Wand - 11 [1080p].mkv",
            "The Wand 05.mkv",
            "The Wand 05 [abcd].mkv",
        ] {
            assert_eq!(title(name).as_deref(), Some("the wand"), "{name}");
        }
        for name in ["S01E02 - Pilot.mkv", "02 - Pilot.mkv", "02.mkv"] {
            assert_eq!(title(name).as_deref(), Some(""), "{name}");
        }
        assert_eq!(title("24 - S01E02.mkv").as_deref(), Some("24"));
        assert_eq!(title("Été S01E02.mkv").as_deref(), Some("été"));
        for name in [
            "The Odyssey.mp4",
            "Rocky 2.mkv",
            "Blade Runner 2049.mkv",
            "Film - 2019.mkv",
            "Film 1920x1080.mkv",
            "12 Angry Men.mkv",
            "WALL-E 2008.mkv",
            "Se7en.mkv",
        ] {
            assert_eq!(title(name), None, "{name}");
        }
    }

    #[test]
    fn finds_only_the_same_series() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        for name in [
            "Wand S01E10.mkv",
            "wand.s01e02.mkv",
            "Wand S01E03.mkv",
            "Wand S01E03.srt",
            "Other S01E01.mkv",
            "Film.mkv",
            "b.mp3",
            "a.flac",
        ] {
            fs::write(path(name), "").unwrap();
        }
        let expected = ["wand.s01e02.mkv", "Wand S01E03.mkv", "Wand S01E10.mkv"];
        assert_eq!(siblings(&path("Wand S01E03.mkv")), expected.map(path));
        assert_eq!(siblings(&path("Film.mkv")), [path("Film.mkv")]);
        let album = ["a.flac", "b.mp3"].map(path);
        assert_eq!(siblings(&path("b.mp3")), album);
        // One that is gone, or in a folder that is.
        let gone = Path::new("/none/Wand S01E01.mkv");
        assert_eq!(siblings(gone), [gone]);
    }
}
