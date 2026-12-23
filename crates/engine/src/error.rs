use std::path::PathBuf;

use crate::Location;

/// Errors reported by the engine, when opening a media or from
/// [`Player::error`](crate::Player::error) when playback had to stop.
///
/// Errors that playback survives (a corrupt packet, a decoder hiccup)
/// are not fatal: they are logged and the faulty data is skipped. Neither are
/// audio problems (no sound card, unsupported audio codec) when there is a
/// video to show: it plays without sound.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("failed to initialize FFmpeg: {0}")]
    Init(#[source] ffmpeg_next::Error),

    #[error("cannot open {location}: {source}")]
    Open {
        location: Location,
        #[source]
        source: ffmpeg_next::Error,
    },

    #[error("{0} has no video or audio stream")]
    NoPlayableStream(Location),

    #[error("{0} has no picture that can be decoded")]
    NoPicture(PathBuf),

    #[error("cannot open the video decoder: {0}")]
    Decoder(#[source] ffmpeg_next::Error),

    #[error("cannot play the audio: {0}")]
    Audio(String),

    #[error("cannot read the file any further: {0}")]
    Read(#[source] ffmpeg_next::Error),

    #[error("cannot move to {position:.1} s: {source}")]
    Seek {
        position: f64,
        #[source]
        source: ffmpeg_next::Error,
    },

    #[error("cannot read a picture from the GPU: {0}")]
    Surface(#[source] ffmpeg_next::Error),

    #[error("cannot read the subtitles {path}: {source}")]
    ReadSubtitles {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("{0} is not a subtitle file")]
    NotSubtitles(PathBuf),

    #[cfg(target_os = "android")]
    #[error("cannot share a picture of the GPU: {0}")]
    HardwareBuffer(#[source] ndk::media_error::MediaError),

    #[cfg(target_os = "android")]
    #[error("cannot let FFmpeg call Java: {0}")]
    Java(#[source] ffmpeg_next::Error),

    #[error("cannot spawn a thread: {0}")]
    Thread(#[source] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
