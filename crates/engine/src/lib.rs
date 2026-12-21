//! VLC2 playback engine.
//!
//! Opens a media file, demuxes and decodes it on background threads, and
//! hands out timed frames to a front-end. Knows nothing about windows or UI.
//!
//! ```no_run
//! let mut player = engine::Player::open("movie.webm")?;
//! loop {
//!     let poll = player.poll(std::time::Instant::now());
//!     if let Some(frame) = poll.frame { /* draw frame.data */ }
//!     if poll.ended { break; }
//!     // sleep until poll.next_deadline
//! }
//! # Ok::<(), engine::Error>(())
//! ```

mod clock;
mod demux;
mod error;
pub mod present;
mod video;

use std::collections::VecDeque;
use std::path::Path;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, TryRecvError, bounded};
use ffmpeg_next::{self as ffmpeg, codec, media};
use log::{debug, info};

pub use clock::{Clock, WallClock};
pub use error::{Error, Result};

/// Packets buffered between the demuxer and the video decoder.
const PACKET_QUEUE: usize = 64;
/// Decoded frames buffered ahead of presentation. Small on purpose: a 4K
/// BGRA frame weighs about 33 MB.
const FRAME_QUEUE: usize = 4;
/// How long to wait before polling again when the decoder is behind.
const STARVED_RETRY: Duration = Duration::from_millis(5);

/// A decoded, converted video frame.
#[derive(Debug, Clone)]
pub struct VideoFrame {
    /// Presentation time, in seconds from the start of the stream.
    pub pts: f64,
    pub width: u32,
    pub height: u32,
    /// `width * height` pixels, row by row, each `0x00RRGGBB`.
    pub data: Vec<u32>,
}

impl present::Timed for VideoFrame {
    fn pts(&self) -> f64 {
        self.pts
    }
}

/// Static facts about the opened media.
#[derive(Debug, Clone)]
pub struct MediaInfo {
    pub width: u32,
    pub height: u32,
    /// Name of the video codec, e.g. `vp9`.
    pub codec: String,
    /// Duration in seconds, if the container knows it.
    pub duration: Option<f64>,
}

/// What the front-end should do after a call to [`Player::poll`].
#[derive(Debug)]
pub struct Poll<'a> {
    /// The frame to have on screen now (`None` until the first one is decoded).
    pub frame: Option<&'a VideoFrame>,
    /// `true` if `frame` changed since the previous poll: redraw needed.
    pub changed: bool,
    /// When to poll again. `None` once playback has ended.
    pub next_deadline: Option<Instant>,
    /// No more frames will come.
    pub ended: bool,
    /// The next frame is not decoded yet: `next_deadline` is only a short
    /// retry delay, not the time of a frame.
    pub starved: bool,
}

/// A media being played.
///
/// Dropping it stops and joins the background threads.
pub struct Player {
    info: MediaInfo,
    frames: Option<Receiver<VideoFrame>>,
    queue: VecDeque<VideoFrame>,
    current: Option<VideoFrame>,
    clock: Option<WallClock>,
    decoder_done: bool,
    dropped: u64,
    threads: Vec<JoinHandle<()>>,
}

impl Player {
    /// Opens `path` and starts demuxing and decoding its video stream.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        ffmpeg::init().map_err(Error::Init)?;

        let input = ffmpeg::format::input(path).map_err(|source| Error::Open {
            path: path.to_owned(),
            source,
        })?;

        let stream = input
            .streams()
            .best(media::Type::Video)
            .ok_or_else(|| Error::NoVideoStream(path.to_owned()))?;
        let stream_index = stream.index();
        let timeline = video::Timeline::new(
            stream.time_base(),
            stream.start_time(),
            stream.avg_frame_rate(),
        );

        let mut ctx =
            codec::Context::from_parameters(stream.parameters()).map_err(Error::Decoder)?;
        // Let FFmpeg decode several frames in parallel (count 0 = one thread per core).
        ctx.set_threading(codec::threading::Config::kind(
            codec::threading::Type::Frame,
        ));
        let mut decoder = ctx.decoder();
        // Tells the decoder the unit of packet timestamps, so the timestamps
        // it puts on frames are in the same unit.
        decoder.set_packet_time_base(stream.time_base());
        let decoder = decoder.video().map_err(Error::Decoder)?;

        let duration = (input.duration() > 0)
            .then(|| input.duration() as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE));
        let info = MediaInfo {
            width: decoder.width(),
            height: decoder.height(),
            codec: decoder.id().name().to_owned(),
            duration,
        };
        info!(
            "opened {}: {} {}x{}, {:?} s, time_base {}",
            path.display(),
            info.codec,
            info.width,
            info.height,
            info.duration,
            stream.time_base()
        );

        let (packet_tx, packet_rx) = bounded(PACKET_QUEUE);
        let (frame_tx, frame_rx) = bounded(FRAME_QUEUE);

        let demux = thread::Builder::new()
            .name("vlc2-demux".into())
            .spawn(move || demux::run(input, stream_index, packet_tx))
            .map_err(Error::Thread)?;
        let video = video::VideoDecoder { decoder, timeline };
        let decode = thread::Builder::new()
            .name("vlc2-video".into())
            .spawn(move || video.run(packet_rx, frame_tx))
            .map_err(Error::Thread)?;

        Ok(Self {
            info,
            frames: Some(frame_rx),
            queue: VecDeque::new(),
            current: None,
            clock: None,
            decoder_done: false,
            dropped: 0,
            threads: vec![demux, decode],
        })
    }

    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    /// The frame that should currently be on screen, as of the last [`poll`](Self::poll).
    pub fn current_frame(&self) -> Option<&VideoFrame> {
        self.current.as_ref()
    }

    /// Number of frames dropped because they were late.
    pub fn dropped_frames(&self) -> u64 {
        self.dropped
    }

    /// Advances playback to `now` and says which frame to show.
    pub fn poll(&mut self, now: Instant) -> Poll<'_> {
        self.fill_queue(now);

        let mut changed = false;
        if let Some(clock) = &self.clock {
            let position = clock.position(now);
            let sel = present::select(self.queue.make_contiguous(), position);
            if let Some(show) = sel.show {
                self.dropped += show as u64;
                self.current = self.queue.drain(..sel.consumed).next_back();
                changed = true;
            }
        }

        let ended = self.decoder_done && self.queue.is_empty();
        let (next_deadline, starved) = match (self.queue.front(), &self.clock) {
            (Some(next), Some(clock)) => (Some(clock.instant_at(next.pts)), false),
            _ if ended => (None, false),
            // The decoder has not produced the next frame yet.
            _ => (Some(now + STARVED_RETRY), true),
        };

        Poll {
            frame: self.current.as_ref(),
            changed,
            next_deadline,
            ended,
            starved,
        }
    }

    /// Pulls frames from the decoder until one lies in the future.
    ///
    /// Not pulling further keeps the bounded channel full, which is what
    /// pauses the decoder instead of letting it race ahead.
    fn fill_queue(&mut self, now: Instant) {
        let Some(rx) = &self.frames else { return };
        loop {
            let position = self.clock.as_ref().map(|c| c.position(now));
            let have_future =
                matches!((self.queue.back(), position), (Some(last), Some(p)) if last.pts > p);
            if have_future {
                return;
            }
            match rx.try_recv() {
                Ok(frame) => {
                    if self.clock.is_none() {
                        // Start the clock on the first frame, not at open():
                        // the time spent opening the decoder must not make
                        // the first frames late.
                        debug!("first frame at pts {:.3}", frame.pts);
                        self.clock = Some(WallClock::start(now, frame.pts));
                    }
                    self.queue.push_back(frame);
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.decoder_done = true;
                    return;
                }
            }
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // Closing the frame channel makes the decoder's next send fail; the
        // decoder then exits, closing the packet channel, which stops the
        // demuxer in turn.
        self.frames = None;
        self.queue.clear();
        for handle in self.threads.drain(..) {
            let name = handle.thread().name().unwrap_or("?").to_owned();
            if handle.join().is_err() {
                log::error!("thread {name} panicked");
            }
        }
    }
}
