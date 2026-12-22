//! Where a media is read from.

use std::fmt;
use std::path::{Path, PathBuf};

use ffmpeg_next::{self as ffmpeg, format::context::Input};

/// Where a media is read from. Every thread that reads the media opens it
/// again from here.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    /// A file of the file system.
    File(PathBuf),
    /// An address that FFmpeg opens itself, such as the `content://` URI that
    /// Android gives to the app chosen to open a document.
    Url(String),
}

impl Location {
    /// The file, if it is one: what lies beside it (subtitles, the next
    /// episodes) only makes sense for a file.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::File(path) => Some(path),
            Self::Url(_) => None,
        }
    }

    /// Opens the media for demuxing.
    pub(crate) fn open(&self) -> Result<Input, ffmpeg::Error> {
        match self {
            Self::File(path) => ffmpeg::format::input(path),
            Self::Url(url) => ffmpeg::format::input(url),
        }
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(path) => path.display().fmt(f),
            Self::Url(url) => url.fmt(f),
        }
    }
}

impl From<PathBuf> for Location {
    fn from(path: PathBuf) -> Self {
        Self::File(path)
    }
}

impl From<&Path> for Location {
    fn from(path: &Path) -> Self {
        Self::File(path.to_owned())
    }
}

impl From<&PathBuf> for Location {
    fn from(path: &PathBuf) -> Self {
        Self::File(path.clone())
    }
}

/// A path, as `Player::open("movie.webm")` reads.
impl From<&str> for Location {
    fn from(path: &str) -> Self {
        Self::File(path.into())
    }
}
