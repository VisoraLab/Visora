//! The messages between two devices, and how they travel.
//!
//! Every exchange has a bidirectional QUIC stream of its own: the client writes
//! one [`Request`] and finishes its side, the server answers on the other. A
//! message is its length (`u32`, big endian) then its `postcard` encoding. A
//! [`Request::Read`] answer is followed by the raw bytes of the file, up to its
//! end or until the client stops the stream.

use std::fmt;
use std::path::Path;

use iroh::endpoint::{ReadExactError, RecvStream, SendStream, WriteError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The protocol, said by both sides when they connect. A change that the
/// previous version cannot read is a new version.
pub const ALPN: &[u8] = b"visora/share/1";

/// A listing of a very large folder fits; anything larger is an attack or a bug.
const MAX_MESSAGE: u32 = 16 * 1024 * 1024;

/// What a client asks for.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Request {
    /// The first request of a connection: who asks. Answered by [`Access`]:
    /// for a client it does not know, `Waiting` at once, then what its user
    /// decides.
    Hello { device: String },
    /// The folders of the library. Answered by `Response<Vec<Root>>`.
    Roots,
    /// What a folder holds. Answered by `Response<Vec<Entry>>`.
    List { root: RootId, path: RelPath },
    /// The folders and media whose name has every word of `query`, below a
    /// folder, or below all of them without `root`. Answered by
    /// `Response<Vec<Found>>`, at most 1000.
    Search {
        root: Option<RootId>,
        path: RelPath,
        query: String,
    },
    /// The bytes of a file from `offset`. Answered by `Response<u64>`, its
    /// length, then the bytes.
    Read {
        root: RootId,
        path: RelPath,
        offset: u64,
    },
    /// The picture of a media, a JPEG. Answered by `Response<Option<Vec<u8>>>`:
    /// `None` if it has none.
    Thumbnail { root: RootId, path: RelPath },
    /// How far a media was played, and what was chosen for it. Answered by
    /// `Response<Remembered>`.
    Remembered { root: RootId, path: RelPath },
    /// Playback of a media moved on. Answered by `Response<()>`.
    Record {
        root: RootId,
        path: RelPath,
        position: f64,
        duration: f64,
    },
    /// All that is now chosen for a media. Answered by `Response<()>`.
    Choose {
        root: RootId,
        path: RelPath,
        chosen: Chosen,
    },
    /// The names of the subtitle files that go with a video, found as the
    /// server finds them for itself. Answered by `Response<Vec<String>>`.
    Subtitles { root: RootId, path: RelPath },
    /// One of those. Answered by `Response<Vec<u8>>`.
    ReadSubtitles {
        root: RootId,
        path: RelPath,
        name: String,
    },
    /// Keeps a subtitle file with a video, where the server would keep it for
    /// itself. Answered by `Response<String>`: the name it was given.
    KeepSubtitles {
        root: RootId,
        path: RelPath,
        kept: Kept,
        bytes: Vec<u8>,
    },
    /// The media that go with one, itself included, in the order to play them:
    /// the episodes of its series, or the songs of its folder. Answered by
    /// `Response<Vec<RelPath>>`, from the same root.
    Siblings { root: RootId, path: RelPath },
}

/// How far a media was played, as the history of the server says.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    /// In seconds, like `duration`.
    pub position: f64,
    pub duration: f64,
    /// Seconds since the Unix epoch.
    pub last_played: u64,
    /// Its user said so, however far it was really played.
    pub watched: bool,
}

/// What the application chose for a media (tracks, delays, framing), as it
/// writes it, in JSON: only it reads it, and an older one ignores what it
/// does not know. Subtitle files are named by their name alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chosen(pub String);

/// The answer to [`Request::Remembered`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Remembered {
    pub progress: Option<Progress>,
    pub chosen: Option<Chosen>,
}

/// Where a subtitle file kept for a video comes from, which names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kept {
    /// A file that the user chose, named `name`.
    Chosen { name: String },
    /// Downloaded from OpenSubtitles, which named it `name`, in `language`.
    Downloaded {
        name: Option<String>,
        language: Option<String>,
    },
}

/// The answer to [`Request::Hello`].
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Access {
    /// The user of the server is asked; the decision follows.
    Waiting,
    /// `server` is the name of the device that serves.
    Granted {
        server: String,
    },
    Refused,
}

/// The answer to any other request.
pub(crate) type Response<T> = Result<T, Refusal>;

/// Why the server does not answer a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum Refusal {
    #[error("the server does not let this device in")]
    Forbidden,
    #[error("the file is not there anymore")]
    NotFound,
    #[error("the server cannot read the file")]
    Unreadable,
    #[error("the server cannot write the file")]
    Unwritable,
}

/// One of the folders of the library of the server. Stays the same whatever
/// other folders it has, for a client to remember what it played.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RootId(u64);

impl RootId {
    /// That of `folder`: a hash of its path that never changes, unlike the one of
    /// the standard library.
    pub(crate) fn of(folder: &Path) -> Self {
        // FNV-1a.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in folder.as_os_str().as_encoded_bytes() {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        Self(hash)
    }
}

/// A folder of the library of the server.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Root {
    pub id: RootId,
    pub name: String,
}

/// What a folder holds: a folder, or a file that the server shares.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    /// In bytes. 0 for a folder.
    pub size: u64,
    /// Seconds since the Unix epoch, when the server knows.
    pub modified: Option<u64>,
    /// For a media played before.
    pub progress: Option<Progress>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Folder,
    Video,
    Audio,
}

/// What a search found, and where.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub root: Root,
    /// From the root, its name last.
    pub path: RelPath,
    pub entry: Entry,
}

/// A path below a [`Root`], by its names. Never absolute, never `..`: a
/// client cannot name anything out of the library. Checked when it is made,
/// and again when it is read from a message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "Vec<String>", into = "Vec<String>")]
pub struct RelPath(Vec<String>);

/// A name that cannot be part of a [`RelPath`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("cannot use {0:?} as a name in a shared folder")]
pub struct InvalidName(String);

/// Why a stream did not carry a whole message.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Broken {
    #[error("cannot send: {0}")]
    Write(#[from] WriteError),
    #[error("cannot receive: {0}")]
    Read(#[from] ReadExactError),
    #[error("a message of {0} bytes is too large")]
    TooLarge(u32),
    #[error("cannot read a message: {0}")]
    Decode(#[from] postcard::Error),
}

impl RelPath {
    /// The root itself.
    pub fn root() -> Self {
        Self::default()
    }

    /// The names from the root, the last one being that of the file.
    pub fn names(&self) -> &[String] {
        &self.0
    }

    /// The last name, `None` for the root.
    pub fn name(&self) -> Option<&str> {
        self.0.last().map(String::as_str)
    }

    pub fn join(&self, name: &str) -> Result<Self, InvalidName> {
        check(name)?;
        let mut names = self.0.clone();
        names.push(name.to_owned());
        Ok(Self(names))
    }

    /// The folder that holds it, `None` for the root.
    pub fn parent(&self) -> Option<Self> {
        let (_, parent) = self.0.split_last()?;
        Some(Self(parent.to_vec()))
    }
}

impl TryFrom<Vec<String>> for RelPath {
    type Error = InvalidName;

    fn try_from(names: Vec<String>) -> Result<Self, Self::Error> {
        names.iter().try_for_each(|name| check(name))?;
        Ok(Self(names))
    }
}

impl From<RelPath> for Vec<String> {
    fn from(path: RelPath) -> Self {
        path.0
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "/{}", self.0.join("/"))
    }
}

/// Writes `message` on `stream`.
pub(crate) async fn send<T: Serialize>(stream: &mut SendStream, message: &T) -> Result<(), Broken> {
    let bytes = postcard::to_stdvec(message)?;
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    if len > MAX_MESSAGE {
        return Err(Broken::TooLarge(len));
    }
    stream.write_all(&len.to_be_bytes()).await?;
    stream.write_all(&bytes).await?;
    Ok(())
}

/// Reads the next message of `stream`.
pub(crate) async fn receive<T: DeserializeOwned>(stream: &mut RecvStream) -> Result<T, Broken> {
    let mut len = [0; 4];
    stream.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len);
    if len > MAX_MESSAGE {
        return Err(Broken::TooLarge(len));
    }
    let mut bytes = vec![0; len as usize];
    stream.read_exact(&mut bytes).await?;
    Ok(postcard::from_bytes(&bytes)?)
}

/// A name of a single file or folder, that leads nowhere else.
fn check(name: &str) -> Result<(), InvalidName> {
    let invalid = name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0'])
        // A drive or a prefix on Windows (`C:`), which a join would jump to.
        || Path::new(name).components().count() != 1;
    match invalid {
        true => Err(InvalidName(name.to_owned())),
        false => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_cannot_leave_its_root() {
        let names = |names: &[&str]| {
            names
                .iter()
                .map(|&name| name.to_owned())
                .collect::<Vec<_>>()
        };
        for bad in [
            &[".."][..],
            &["a", ".."],
            &["/etc"],
            &["a/b"],
            &["a\\b"],
            &[""],
            &["."],
        ] {
            assert!(RelPath::try_from(names(bad)).is_err(), "{bad:?}");
        }
        assert!(RelPath::try_from(names(&["Films", "a..b.mkv"])).is_ok());
    }

    #[test]
    fn a_message_cannot_smuggle_a_path_out() {
        let request = Request::List {
            root: RootId(0),
            path: RelPath(vec!["..".into(), "secret".into()]),
        };
        let bytes = postcard::to_stdvec(&request).unwrap();
        assert!(postcard::from_bytes::<Request>(&bytes).is_err());
    }
}
