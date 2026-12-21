//! Video decode thread: packets → frames → BGRA → timed `VideoFrame`s.

use crossbeam_channel::{Receiver, Sender};
use ffmpeg_next::{
    self as ffmpeg, Packet, Rational,
    codec::decoder,
    format::Pixel,
    software::scaling::{self, Flags},
    util::frame,
};
use log::{debug, warn};

use crate::VideoFrame;

/// Converts stream timestamps (integer ticks of `time_base`) into seconds
/// relative to the start of the stream.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timeline {
    /// Seconds per tick (the stream's `time_base` as a float).
    pub seconds_per_tick: f64,
    /// Timestamp of the first frame, in ticks; subtracted so playback starts at 0.
    pub start: i64,
    /// Expected duration of one frame, used when a frame carries no timestamp.
    pub frame_duration: f64,
}

impl Timeline {
    pub fn new(time_base: Rational, start_time: i64, frame_rate: Rational) -> Self {
        let seconds_per_tick = f64::from(time_base);
        let start = if start_time == ffmpeg::ffi::AV_NOPTS_VALUE {
            0
        } else {
            start_time
        };
        let fps = f64::from(frame_rate);
        let frame_duration = if fps.is_finite() && fps > 0.0 {
            1.0 / fps
        } else {
            1.0 / 25.0
        };
        Self {
            seconds_per_tick,
            start,
            frame_duration,
        }
    }

    pub fn seconds(&self, ticks: i64) -> f64 {
        (ticks - self.start) as f64 * self.seconds_per_tick
    }
}

/// Lazily (re)built converter from the decoder's pixel format to BGRA.
///
/// Rebuilt whenever the input format or size changes, which some streams do
/// mid-way (resolution switches in adaptive streams, for instance).
struct Converter {
    key: (Pixel, u32, u32),
    scaler: scaling::Context,
    output: frame::Video,
}

impl Converter {
    fn convert(slot: &mut Option<Self>, input: &frame::Video) -> Result<Vec<u32>, ffmpeg::Error> {
        let key = (input.format(), input.width(), input.height());
        let conv = match slot {
            Some(c) if c.key == key => c,
            _ => {
                let (fmt, w, h) = key;
                // Same size: swscale only converts the pixel format (YUV → BGRA).
                let scaler = scaling::Context::get(fmt, w, h, Pixel::BGRA, w, h, Flags::BILINEAR)?;
                slot.insert(Converter {
                    key,
                    scaler,
                    output: frame::Video::empty(),
                })
            }
        };
        conv.scaler.run(input, &mut conv.output)?;
        Ok(to_0rgb(&conv.output))
    }
}

/// Packs a BGRA frame into one `u32` per pixel, `0x00RRGGBB`.
///
/// BGRA in memory is the bytes B, G, R, A; read as a little-endian `u32` that
/// is `0xAARRGGBB`. Masking out the alpha byte gives the `0RGB` layout that
/// `softbuffer` expects. Rows are `stride` bytes apart, which can be more than
/// `width * 4` because FFmpeg pads rows for SIMD alignment.
fn to_0rgb(frame: &frame::Video) -> Vec<u32> {
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    let stride = frame.stride(0);
    let data = frame.data(0);
    let mut out = Vec::with_capacity(w * h);
    for row in data.chunks(stride).take(h) {
        out.extend(
            row[..w * 4]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&p| u32::from_le_bytes(p) & 0x00FF_FFFF),
        );
    }
    out
}

pub(crate) struct VideoDecoder {
    pub decoder: decoder::Video,
    pub timeline: Timeline,
}

impl VideoDecoder {
    /// Decodes until the packet channel closes, then drains the decoder.
    pub(crate) fn run(mut self, packets: Receiver<Packet>, frames: Sender<VideoFrame>) {
        let mut state = State {
            converter: None,
            last_pts: None,
            frames,
        };
        for packet in packets {
            if let Err(e) = self.decoder.send_packet(&packet) {
                warn!("video: decoder rejected a packet: {e}");
            }
            if !self.receive(&mut state) {
                return;
            }
        }
        // End of stream: the decoder still holds frames (reordering for B
        // frames, frame threading). Signal EOF and collect them.
        debug!("video: draining decoder");
        if let Err(e) = self.decoder.send_eof() {
            warn!("video: cannot flush decoder: {e}");
        }
        self.receive(&mut state);
        debug!("video: done");
    }

    /// Pulls every frame the decoder has ready. Returns `false` when the
    /// player is gone and the thread must stop.
    fn receive(&mut self, state: &mut State) -> bool {
        let mut decoded = frame::Video::empty();
        loop {
            match self.decoder.receive_frame(&mut decoded) {
                Ok(()) => {
                    if !state.emit(&decoded, &self.timeline) {
                        return false;
                    }
                }
                // EAGAIN: needs more input. Eof: fully drained.
                Err(ffmpeg::Error::Other {
                    errno: ffmpeg::error::EAGAIN,
                })
                | Err(ffmpeg::Error::Eof) => {
                    return true;
                }
                Err(e) => {
                    warn!("video: decode error: {e}");
                    return true;
                }
            }
        }
    }
}

struct State {
    converter: Option<Converter>,
    last_pts: Option<f64>,
    frames: Sender<VideoFrame>,
}

impl State {
    fn emit(&mut self, decoded: &frame::Video, timeline: &Timeline) -> bool {
        // `timestamp()` is FFmpeg's best-effort timestamp: the PTS when it is
        // sane, otherwise a guess from the DTS. Without any, extrapolate.
        let pts = match decoded.timestamp() {
            Some(ts) => timeline.seconds(ts),
            None => self.last_pts.map_or(0.0, |p| p + timeline.frame_duration),
        };
        self.last_pts = Some(pts);

        let data = match Converter::convert(&mut self.converter, decoded) {
            Ok(data) => data,
            Err(e) => {
                warn!("video: pixel conversion failed, dropping frame: {e}");
                return true;
            }
        };
        let frame = VideoFrame {
            pts,
            width: decoded.width(),
            height: decoded.height(),
            data,
        };
        // Blocks while the frame queue is full (back-pressure).
        self.frames.send(frame).is_ok()
    }
}
