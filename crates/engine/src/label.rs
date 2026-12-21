//! What a media says of its tracks.

use ffmpeg_next::format::stream::Disposition;
use ffmpeg_next::{self as ffmpeg, DictionaryRef};

/// What tells a track of a media from the others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Label {
    /// Code of the language, usually of three letters, e.g. `eng`.
    pub language: Option<String>,
    pub title: Option<String>,
    /// The file says it is in the language the media was made in.
    pub original: bool,
    /// The file says it is only for what is not in the language of the sound,
    /// such as signs or a foreign speaker.
    pub forced: bool,
}

impl Label {
    pub(crate) fn of(stream: &ffmpeg::Stream) -> Self {
        let metadata = stream.metadata();
        let disposition = stream.disposition();
        Self {
            language: tag(&metadata, "language").filter(|code| code != "und"),
            title: tag(&metadata, "title"),
            original: disposition.contains(Disposition::ORIGINAL),
            forced: disposition.contains(Disposition::FORCED),
        }
    }
}

/// The text called `name`, unless it is blank.
pub(crate) fn tag(metadata: &DictionaryRef, name: &str) -> Option<String> {
    // Not always valid UTF-8, whatever the type says.
    let value = String::from_utf8_lossy(metadata.get(name)?.as_bytes());
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}
