//! What can be known of a media file without playing it.

use std::path::Path;

use ffmpeg_next::{self as ffmpeg, format::context::Input};

use crate::{Error, Result};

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

/// How long the media at `path` is, in seconds. `None` if it does not say.
/// Nothing is decoded, but this reads the disk: it blocks.
pub fn duration(path: impl AsRef<Path>) -> Result<Option<f64>> {
    let path = path.as_ref();
    ffmpeg::init().map_err(Error::Init)?;
    let input = ffmpeg::format::input(path).map_err(|source| Error::Open {
        location: path.into(),
        source,
    })?;
    Ok(duration_of(&input))
}

pub(crate) fn duration_of(input: &Input) -> Option<f64> {
    let duration = input.duration(); // not positive if unknown
    (duration > 0).then(|| duration as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE))
}

pub(crate) fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension().is_some_and(|ext| {
        extensions
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
    })
}
