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

mod audio;
mod clock;
mod demux;
mod error;
mod hw;
mod packets;
pub mod present;
mod timeline;
mod video;

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, TryRecvError, bounded};
use ffmpeg_next::{self as ffmpeg, codec, media};
use log::{debug, info, warn};

use audio::clock::{AudioClock, AudioShared};
use audio::decode::AudioDecoder;
use audio::output::Output;
use demux::Route;
use packets::QueuedBytes;
use timeline::Timeline;

pub use clock::{Clock, WallClock};
pub use error::{Error, Result};

/// Decoded frames buffered ahead of presentation. Small on purpose: a 4K
/// BGRA frame weighs about 33 MB.
const FRAME_QUEUE: usize = 4;
/// How long to wait before polling again when the decoder is behind.
const STARVED_RETRY: Duration = Duration::from_millis(5);
/// Poll period when only the end of the audio is awaited.
const AUDIO_ONLY_POLL: Duration = Duration::from_millis(50);

/// A decoded, converted video frame.
#[derive(Debug, Clone)]
pub struct VideoFrame {
    /// Presentation time, in seconds from the start of the media.
    pub pts: f64,
    pub width: u32,
    pub height: u32,
    /// Decoded by the GPU rather than the CPU.
    pub hardware: bool,
    /// `width * height` pixels, row by row, each `0x00RRGGBB`.
    pub data: Vec<u32>,
}

impl present::Timed for VideoFrame {
    fn pts(&self) -> f64 {
        self.pts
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
    /// When to poll again. `None` once playback has ended.
    pub next_deadline: Option<Instant>,
    /// Everything has been shown and heard.
    pub ended: bool,
    /// The next frame is not decoded yet: `next_deadline` is only a short
    /// retry delay, not the time of a frame.
    pub starved: bool,
    /// Current position of the master clock, in seconds.
    pub position: Option<f64>,
}

/// The clock everything is synchronized to.
enum Master {
    /// Starts with the first video frame.
    Wall(Option<WallClock>),
    Audio(AudioClock),
}

impl Clock for Master {
    fn position(&self, now: Instant) -> Option<f64> {
        match self {
            Master::Wall(clock) => clock.as_ref()?.position(now),
            Master::Audio(clock) => clock.position(now),
        }
    }

    fn deadline(&self, target: f64, now: Instant) -> Instant {
        match self {
            Master::Wall(Some(clock)) => clock.deadline(target, now),
            Master::Wall(None) => now + STARVED_RETRY,
            Master::Audio(clock) => clock.deadline(target, now),
        }
    }
}

/// A media being played.
///
/// Dropping it stops the sound and joins the background threads.
pub struct Player {
    info: MediaInfo,
    /// Frames from the video decoder; `None` without video.
    frames: Option<Receiver<VideoFrame>>,
    queue: VecDeque<VideoFrame>,
    current: Option<VideoFrame>,
    master: Master,
    video_done: bool,
    dropped: u64,
    /// The sound card; dropped first to stop the sound at once.
    output: Option<Output>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

/// An audio stream ready to be played.
struct AudioSetup {
    stream: usize,
    decoder: AudioDecoder,
    output: Output,
    clock: AudioClock,
    info: AudioInfo,
}

impl Player {
    /// Opens `path` and starts playing it, with sound if possible.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(path, Options::default())
    }

    /// Like [`open`](Self::open), with options.
    pub fn open_with(path: impl AsRef<Path>, options: Options) -> Result<Self> {
        let path = path.as_ref();
        ffmpeg::init().map_err(Error::Init)?;
        let input = ffmpeg::format::input(path).map_err(|source| Error::Open {
            path: path.to_owned(),
            source,
        })?;

        let video_stream = input.streams().best(media::Type::Video);
        let audio_stream = input.streams().best(media::Type::Audio);
        if video_stream.is_none() && audio_stream.is_none() {
            return Err(Error::NoPlayableStream(path.to_owned()));
        }
        // Media time 0 is where the earliest stream starts.
        let origin = [&video_stream, &audio_stream]
            .into_iter()
            .flatten()
            .filter_map(timeline::start_seconds)
            .reduce(f64::min)
            .unwrap_or(0.0);

        let stop = Arc::new(AtomicBool::new(false));

        let video = video_stream
            .map(|s| open_video(&s, origin, options.hw))
            .transpose()?;
        let audio = match (&audio_stream, options.audio) {
            (Some(stream), AudioMode::Device) => match open_audio(stream, origin, &stop) {
                Ok(audio) => Some(audio),
                Err(e) if video.is_some() => {
                    warn!("playing without sound: {e}");
                    None
                }
                Err(e) => return Err(e),
            },
            _ => None,
        };

        let duration = (input.duration() > 0)
            .then(|| input.duration() as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE));
        let info = MediaInfo {
            video: video.as_ref().map(|(_, _, info)| info.clone()),
            audio: audio.as_ref().map(|a| a.info.clone()),
            duration,
            clock: if audio.is_some() {
                ClockKind::Audio
            } else {
                ClockKind::Wall
            },
        };
        info!("opened {}: {info:?}", path.display());

        let queued = QueuedBytes::default();
        let mut routes = Vec::new();
        // Built before spawning anything, so an error leaves no thread behind
        // that `Drop` does not know about.
        let mut player = Self {
            info,
            frames: None,
            queue: VecDeque::new(),
            current: None,
            master: Master::Wall(None),
            video_done: video.is_none(),
            dropped: 0,
            output: None,
            stop: stop.clone(),
            threads: Vec::new(),
        };

        if let Some((stream, decoder, _)) = video {
            let (queue, packets) = packets::queue(&queued);
            routes.push(Route { stream, queue });
            let (frame_tx, frame_rx) = bounded(FRAME_QUEUE);
            player.frames = Some(frame_rx);
            player.spawn("vlc2-video", move || decoder.run(packets, frame_tx))?;
        }
        if let Some(audio) = audio {
            let (queue, packets) = packets::queue(&queued);
            routes.push(Route {
                stream: audio.stream,
                queue,
            });
            player.output = Some(audio.output);
            player.master = Master::Audio(audio.clock);
            let decoder = audio.decoder;
            player.spawn("vlc2-audio", move || decoder.run(packets))?;
        }
        player.spawn("vlc2-demux", move || {
            demux::run(input, routes, queued, stop)
        })?;
        Ok(player)
    }

    fn spawn(&mut self, name: &str, body: impl FnOnce() + Send + 'static) -> Result<()> {
        let handle = thread::Builder::new()
            .name(name.into())
            .spawn(body)
            .map_err(Error::Thread)?;
        self.threads.push(handle);
        Ok(())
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

        let position = self.master.position(now);
        let mut changed = false;
        if let Some(position) = position {
            let sel = present::select(self.queue.make_contiguous(), position);
            if let Some(show) = sel.show {
                self.dropped += show as u64;
                self.current = self.queue.drain(..sel.consumed).next_back();
                changed = true;
            }
        }
        // Do not wait for the sound to start to show the first picture.
        if self.current.is_none()
            && let Some(first) = self.queue.pop_front()
        {
            self.current = Some(first);
            changed = true;
        }

        let video_done = self.video_done && self.queue.is_empty();
        let audio_done = match &self.master {
            Master::Audio(clock) => clock.finished(now),
            Master::Wall(_) => true,
        };
        let ended = video_done && audio_done;
        let (next_deadline, starved) = if ended {
            (None, false)
        } else if let Some(next) = self.queue.front() {
            (Some(self.master.deadline(next.pts, now)), false)
        } else if !self.video_done {
            // The decoder has not produced the next frame yet.
            (Some(now + STARVED_RETRY), true)
        } else {
            (Some(now + AUDIO_ONLY_POLL), false)
        };

        Poll {
            frame: self.current.as_ref(),
            changed,
            next_deadline,
            ended,
            starved,
            position,
        }
    }

    /// Pulls frames from the decoder until one lies in the future.
    ///
    /// Not pulling further keeps the bounded channel full, which is what
    /// pauses the decoder instead of letting it race ahead.
    fn fill_queue(&mut self, now: Instant) {
        let Some(rx) = &self.frames else { return };
        loop {
            // With no position yet, one frame is enough: the first picture.
            let have_enough = match (self.queue.back(), self.master.position(now)) {
                (Some(last), Some(position)) => last.pts > position,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if have_enough {
                return;
            }
            match rx.try_recv() {
                Ok(frame) => {
                    if let Master::Wall(clock @ None) = &mut self.master {
                        // Start the clock on the first frame, not at open():
                        // the time spent opening the decoder must not make
                        // the first frames late.
                        debug!("first frame at pts {:.3}", frame.pts);
                        *clock = Some(WallClock::start(now, frame.pts));
                    }
                    self.queue.push_back(frame);
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.video_done = true;
                    return;
                }
            }
        }
    }
}

type VideoSetup = (usize, video::VideoDecoder, VideoInfo);

fn open_video(stream: &ffmpeg::Stream, origin: f64, hw: HwMode) -> Result<VideoSetup> {
    let source = video::Source {
        // A deep copy: the original belongs to the file, which the demuxer
        // will be reading from another thread.
        parameters: stream.parameters().clone(),
        time_base: stream.time_base(),
    };
    let timeline = Timeline::new(stream.time_base(), origin, stream.avg_frame_rate());
    let video =
        video::VideoDecoder::open(source, timeline, hw == HwMode::Auto).map_err(Error::Decoder)?;
    let decoder = video.decoder();
    let info = VideoInfo {
        width: decoder.width(),
        height: decoder.height(),
        codec: decoder.id().name().to_owned(),
    };
    Ok((stream.index(), video, info))
}

fn open_audio(stream: &ffmpeg::Stream, origin: f64, stop: &Arc<AtomicBool>) -> Result<AudioSetup> {
    let mut decoder = codec::Context::from_parameters(stream.parameters())
        .map_err(Error::Decoder)?
        .decoder();
    decoder.set_packet_time_base(stream.time_base());
    let decoder = decoder.audio().map_err(Error::Decoder)?;
    let info = AudioInfo {
        codec: decoder.id().name().to_owned(),
        rate: decoder.rate(),
        channels: decoder.channels(),
    };

    let mut output = Output::open().map_err(Error::Audio)?;
    let shared = AudioShared::new(output.format);
    let (samples_tx, samples_rx) = audio::ring(output.format);
    output
        .start(samples_rx, shared.clone())
        .map_err(Error::Audio)?;
    info!("audio output: {:?}", output.format);

    Ok(AudioSetup {
        stream: stream.index(),
        decoder: AudioDecoder {
            decoder,
            timeline: Timeline::new(stream.time_base(), origin, stream.avg_frame_rate()),
            samples: samples_tx,
            shared: shared.clone(),
            stop: stop.clone(),
        },
        output,
        clock: AudioClock::new(shared),
        info,
    })
}

impl Drop for Player {
    fn drop(&mut self) {
        // Silence first, then unblock every thread: `stop` for the demuxer
        // and the audio decoder, the closed frame channel for the video
        // decoder. Queues close as threads exit, which stops the others.
        self.output = None;
        self.stop.store(true, Ordering::Relaxed);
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
