//! The playback engine.
//!
//! Opens a media file, demuxes and decodes it on background threads, and
//! hands out timed frames to a front-end. Knows nothing about windows or UI.
//!
//! ```no_run
//! let mut player = engine::Player::open("movie.webm")?;
//! loop {
//!     let poll = player.poll(std::time::Instant::now());
//!     if let Some(frame) = poll.frame { /* draw frame.picture */ }
//!     if poll.ended { break; }
//!     // sleep until poll.next_deadline
//! }
//! # Ok::<(), engine::Error>(())
//! ```

#[cfg(target_os = "android")]
pub mod android;
mod aspect;
mod audio;
mod backward;
mod bars;
mod chapters;
mod clock;
mod color;
mod control;
mod demux;
mod error;
mod ffmpeg_log;
mod hw;
mod label;
mod location;
mod look;
mod media;
#[cfg(target_os = "android")]
mod mediacodec;
mod pace;
mod packets;
mod player;
pub mod present;
mod spectrum;
mod streams;
pub mod subtitles;
#[cfg(any(target_os = "linux", target_os = "android", windows))]
mod surface;
mod thumbnail;
mod timeline;
mod video;

use std::time::Instant;

pub use audio::equalizer::{Curve, Equalizer};
pub use audio::stereo::StereoMode;
pub use audio::track::{AudioTrack, AudioTrackId};
pub use bars::Bars;
pub use chapters::Chapter;
pub use error::{Error, Result};
pub use ffmpeg_log::follow_log;
pub use label::Label;
pub use location::{Location, Remote, RemoteFile, RemoteReader};
pub use look::{ColorChange, Flip, Look, Orientation, Rotation};
pub use media::{MediaKind, duration};
pub use pace::{MAX_SPEED, MIN_SPEED};
pub use player::{MAX_VOLUME, Player, Stats};
pub use spectrum::Sound;
#[cfg(any(target_os = "linux", target_os = "android", windows))]
pub use surface::GpuSurface;
#[cfg(target_os = "linux")]
pub use surface::Plane;
#[cfg(any(target_os = "linux", windows))]
pub use surface::SurfaceFormat;
pub use thumbnail::Thumbnail;

/// The pixels of a [`VideoFrame`].
#[derive(Debug, Clone)]
pub enum Picture {
    /// `width * height` opaque pixels, row by row, each the bytes B, G, R, A.
    Pixels(Vec<u8>),
    /// Still in GPU memory. Only with [`Options::gpu_pictures`].
    #[cfg(any(target_os = "linux", target_os = "android", windows))]
    Surface(std::sync::Arc<GpuSurface>),
}

/// A decoded video frame.
#[derive(Debug, Clone)]
pub struct VideoFrame {
    /// Presentation time, in seconds from the start of the media.
    pub pts: f64,
    /// As displayed: see [`Orientation`].
    pub width: u32,
    pub height: u32,
    /// Decoded by the GPU rather than the CPU.
    pub hardware: bool,
    /// Width of a pixel divided by its height. Not 1 for some videos, such as
    /// those of DVDs: they must be stretched when displayed.
    pub pixel_aspect: f64,
    pub picture: Picture,
}

impl VideoFrame {
    /// The pixels, if they are in main memory.
    pub fn pixels(&self) -> Option<&[u8]> {
        match &self.picture {
            Picture::Pixels(pixels) => Some(pixels),
            #[cfg(any(target_os = "linux", target_os = "android", windows))]
            Picture::Surface(_) => None,
        }
    }
}

/// Whether to play sound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AudioMode {
    /// Default sound card. Falls back to no sound if it cannot be opened.
    #[default]
    Device,
    /// Ignore audio streams; video follows the wall clock.
    Disabled,
}

/// Whether to decode video on the GPU.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HwMode {
    /// Use the GPU if it can decode the video, the CPU otherwise.
    #[default]
    Auto,
    /// Always decode on the CPU.
    Disabled,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    pub audio: AudioMode,
    pub hw: HwMode,
    /// Leave the pictures decoded by the GPU in its memory, which saves most
    /// of the CPU work: see [`Picture::Surface`]. Others are not affected.
    /// Linux, Windows and Android only for now, ignored elsewhere.
    pub gpu_pictures: bool,
    /// The black bars of the media, if [`Poll::bars_found`] already told them:
    /// they are not looked for again.
    pub known_bars: Option<Bars>,
}

/// Which clock drives playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockKind {
    /// What the sound card has played.
    Audio,
    /// The system's monotonic time.
    Wall,
}

#[derive(Debug, Clone)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    /// Name of the codec, e.g. `vp9`.
    pub codec: String,
    /// Average number of frames per second, if the container says it.
    pub frame_rate: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct AudioInfo {
    /// Name of the codec, e.g. `opus`.
    pub codec: String,
    pub rate: u32,
    pub channels: u16,
}

/// Static facts about the opened media.
#[derive(Debug, Clone)]
pub struct MediaInfo {
    /// The video stream being played, if any.
    pub video: Option<VideoInfo>,
    /// The audio stream being played, if any.
    pub audio: Option<AudioInfo>,
    /// Duration in seconds, if the container knows it.
    pub duration: Option<f64>,
    /// Average size of a second, in bits, everything included.
    pub bit_rate: Option<u64>,
    /// In the order they are played. Most media have none.
    pub chapters: Vec<Chapter>,
    pub clock: ClockKind,
}

/// What the front-end should do after a call to [`Player::poll`].
#[derive(Debug)]
pub struct Poll<'a> {
    /// The frame to have on screen now (`None` until the first one is
    /// decoded, or if there is no video).
    pub frame: Option<&'a VideoFrame>,
    /// `true` if `frame` changed since the previous poll: redraw needed.
    pub changed: bool,
    /// When to poll again. `None` if nothing will change until the next
    /// command: playback is paused or has ended.
    pub next_deadline: Option<Instant>,
    /// Everything has been shown and heard. Seeking starts playback again.
    pub ended: bool,
    /// The next frame is not decoded yet: `next_deadline` is only a short
    /// retry delay, not the time of a frame.
    pub starved: bool,
    /// Current position of the master clock, in seconds.
    pub position: f64,
    /// [`Player::subtitles`] changed since the previous poll.
    pub subtitles_changed: bool,
    /// [`Player::cue_times`] may have more than at the previous poll.
    pub cues_changed: bool,
    /// The black bars of the pictures, as decoded, once they are found: there
    /// may be none. Told once, to be kept for [`Options::known_bars`].
    /// [`Player::black_bars`] then has them, as shown.
    pub bars_found: Option<Bars>,
}

/// What a [`Player`] is doing, as of the last [`Player::poll`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Opening or seeking: the picture at the new position is not ready.
    Loading,
    Playing,
    Paused,
    /// Everything has been shown and heard.
    Ended,
    /// Playback had to stop: see [`Player::error`].
    Failed,
}
