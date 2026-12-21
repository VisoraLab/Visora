//! What a media says of its tracks.

use ffmpeg_next as ffmpeg;

/// What tells a track of a media from the others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Label {
    /// Code of the language, usually of three letters, e.g. `eng`.
    pub language: Option<String>,
    pub title: Option<String>,
}

impl Label {
    pub(crate) fn of(stream: &ffmpeg::Stream) -> Self {
        let metadata = stream.metadata();
        let tag = |name| {
            // Not always valid UTF-8, whatever the type says.
            let value = String::from_utf8_lossy(metadata.get(name)?.as_bytes());
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_owned())
        };
        Self {
            language: tag("language").filter(|code| code != "und"),
            title: tag("title"),
        }
    }
}
