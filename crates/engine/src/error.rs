use std::path::PathBuf;

/// Errors reported by the engine when opening a media.
///
/// Errors that happen during playback (a corrupt packet, a decoder hiccup)
/// are not fatal: they are logged and the faulty data is skipped.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to initialize FFmpeg: {0}")]
    Init(#[source] ffmpeg_next::Error),

    #[error("cannot open {path}: {source}")]
    Open {
        path: PathBuf,
        #[source]
        source: ffmpeg_next::Error,
    },

    #[error("{0} has no video stream")]
    NoVideoStream(PathBuf),

    #[error("cannot open the video decoder: {0}")]
    Decoder(#[source] ffmpeg_next::Error),

    #[error("cannot set up pixel format conversion: {0}")]
    Scaler(#[source] ffmpeg_next::Error),

    #[error("cannot spawn a thread: {0}")]
    Thread(#[source] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
