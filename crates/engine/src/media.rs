//! Recognizes media files by their name, without opening them.

use std::path::Path;

const VIDEO: [&str; 25] = [
    "3g2", "3gp", "asf", "avi", "divx", "f4v", "flv", "m2ts", "m2v", "m4v", "mkv", "mov", "mp4",
    "mpeg", "mpg", "mts", "mxf", "ogm", "ogv", "rm", "rmvb", "ts", "vob", "webm", "wmv",
];
const AUDIO: [&str; 18] = [
    "aac", "ac3", "aif", "aiff", "alac", "ape", "dts", "flac", "m4a", "m4b", "mka", "mp3", "oga",
    "ogg", "opus", "wav", "wma", "wv",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Video,
    Audio,
}

impl MediaKind {
    /// What a file holds, judging by its extension. `None` if it does not look
    /// like a media: [`Player`](crate::Player) may still be able to play it.
    pub fn of(path: &Path) -> Option<Self> {
        if has_extension(path, &VIDEO) {
            Some(Self::Video)
        } else if has_extension(path, &AUDIO) {
            Some(Self::Audio)
        } else {
            None
        }
    }
}

pub(crate) fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension().is_some_and(|ext| {
        extensions
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
    })
}
