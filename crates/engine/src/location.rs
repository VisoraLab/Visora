//! Where a media is read from.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ffmpeg_next::{
    self as ffmpeg,
    format::context::{Input, StreamIo},
};

use crate::control::Control;

/// How much FFmpeg asks of a remote file at once. Larger than its default
/// (32 KiB): every read can cross the network.
const REMOTE_BUFFER: usize = 256 * 1024;

/// Where a media is read from. Every thread that reads the media opens it
/// again from here.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    /// A file of the file system.
    File(PathBuf),
    /// An address that FFmpeg opens itself, such as the `content://` URI that
    /// Android gives to the app chosen to open a document.
    Url(String),
    /// A file that the engine reads through the front-end, such as a file of
    /// another machine.
    Remote(Remote),
}

/// A file read through [`RemoteFile`], known by an identity of its own.
#[derive(Clone)]
pub struct Remote {
    /// Tells this file from any other: two remotes are the same file when
    /// their ids are equal.
    pub id: String,
    /// What the user calls it, in messages.
    pub name: String,
    pub file: Arc<dyn RemoteFile>,
}

/// The bytes of a file that the engine does not open itself, readable from
/// any thread.
pub trait RemoteFile: Send + Sync {
    /// A new reader, at the start of the file, with a position of its own:
    /// each thread that reads the media has one.
    ///
    /// A reader must not block for long: while waiting for bytes, its `read`
    /// returns [`Interrupted`](std::io::ErrorKind::Interrupted) at least
    /// every 100 ms, which lets FFmpeg give up when the player stops. FFmpeg
    /// then calls it again.
    fn reader(&self) -> Box<dyn RemoteReader>;
}

/// What [`RemoteFile::reader`] gives.
pub trait RemoteReader: Read + Seek + Send {}

impl<T: Read + Seek + Send> RemoteReader for T {}

impl Location {
    /// The file, if it is one: what lies beside it (subtitles, the next
    /// episodes) only makes sense for a file.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::File(path) => Some(path),
            Self::Url(_) | Self::Remote(_) => None,
        }
    }

    /// Opens the media for demuxing. A read waiting for a slow source gives up
    /// once the player is stopped.
    pub(crate) fn open(&self, control: &Control) -> Result<Input, ffmpeg::Error> {
        let stopped = control.stop_flag();
        let interrupt = move || stopped.is_set();
        match self {
            Self::File(path) => ffmpeg::format::input_with_interrupt(path, interrupt),
            Self::Url(url) => ffmpeg::format::input_with_interrupt(url, interrupt),
            Self::Remote(remote) => {
                let reader = remote.file.reader();
                let io = StreamIo::from_read_seek_with_capacity(reader, REMOTE_BUFFER)?;
                // The name helps FFmpeg guess the format, by its extension.
                let name = remote.name.replace('\0', "");
                ffmpeg::format::input_from_stream_with_interrupt(io, Some(&name), None, interrupt)
            }
        }
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(path) => path.display().fmt(f),
            Self::Url(url) => url.fmt(f),
            Self::Remote(remote) => remote.name.fmt(f),
        }
    }
}

impl fmt::Debug for Remote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Remote")
            .field("id", &self.id)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Remote {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Remote {}

impl Hash for Remote {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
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
