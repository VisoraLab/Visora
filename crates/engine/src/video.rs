//! Video decode thread: packets → frames → BGRA → timed `VideoFrame`s.
//!
//! Decoding runs on the GPU when possible. The CPU then reads its frames from
//! GPU memory and converts them like those it decodes itself, unless the
//! front-end wants them left there.

use crossbeam_channel::Sender;
use ffmpeg_next::{
    self as ffmpeg, Packet, Rational,
    codec::{self, decoder},
    format::Pixel,
    software::scaling::{self, Flags},
    util::frame,
};
use log::{debug, info, warn};

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::backward::BackwardReader;
use crate::color::Colors;
use crate::control::Control;
use crate::hw::{self, HwDevice, SurfaceReader};
use crate::look::Look;
use crate::pace::Direction;
use crate::packets::{Message, PacketRx};
use crate::present::{TOLERANCE, Timed};
#[cfg(target_os = "linux")]
use crate::surface::GpuSurface;
use crate::timeline::Timeline;
use crate::{Error, Location, Picture, VideoFrame, aspect, backward};

/// Lazily (re)built converter from the decoder's pixel format to BGRA.
///
/// Rebuilt whenever the input format, size or colours change, which some streams do
/// mid-way (resolution switches in adaptive streams, for instance).
pub(crate) struct Converter {
    key: (Pixel, u32, u32, Colors),
    /// First step for NV12, what GPUs output: split its interleaved U and V
    /// into separate planes. swscale has a fast path from YUV420P to BGRA but
    /// not from NV12, so two steps cost 40 % less than one. It also makes GPU
    /// and CPU pictures identical.
    planar: Option<Step>,
    bgra: Step,
}

impl Converter {
    pub(crate) fn convert(
        slot: &mut Option<Self>,
        input: &frame::Video,
        colors: Colors,
    ) -> Result<Vec<u8>, ffmpeg::Error> {
        let key = (input.format(), input.width(), input.height(), colors);
        let conv = match slot {
            Some(c) if c.key == key => c,
            _ => {
                let (format, w, h, _) = key;
                let planar = (format == Pixel::NV12)
                    .then(|| Step::new(format, Pixel::YUV420P, w, h))
                    .transpose()?;
                let format = if planar.is_some() {
                    Pixel::YUV420P
                } else {
                    format
                };
                let mut bgra = Step::new(format, Pixel::BGRA, w, h)?;
                colors.apply(&mut bgra.scaler);
                slot.insert(Converter { key, planar, bgra })
            }
        };
        let opaque = !has_alpha(input.format());
        let input = match &mut conv.planar {
            Some(step) => step.run(input)?,
            None => input,
        };
        Ok(pack(conv.bgra.run(input)?, opaque))
    }
}

/// One pixel format conversion, at constant size.
struct Step {
    scaler: scaling::Context,
    output: frame::Video,
}

impl Step {
    fn new(from: Pixel, to: Pixel, w: u32, h: u32) -> Result<Self, ffmpeg::Error> {
        Ok(Self {
            scaler: scaling::Context::get(from, w, h, to, w, h, Flags::BILINEAR)?,
            output: frame::Video::empty(),
        })
    }

    fn run(&mut self, input: &frame::Video) -> Result<&frame::Video, ffmpeg::Error> {
        self.scaler.run(input, &mut self.output)?;
        Ok(&self.output)
    }
}

/// Copies a BGRA frame without the padding FFmpeg adds after each row for
/// SIMD alignment: rows are `stride` bytes apart, which can be more than
/// `width * 4`.
pub(crate) fn pack(frame: &frame::Video, opaque: bool) -> Vec<u8> {
    let (w, h) = (frame.width() as usize, frame.height() as usize);
    let mut out = Vec::with_capacity(w * h * 4);
    for row in frame.data(0).chunks(frame.stride(0)).take(h) {
        out.extend_from_slice(&row[..w * 4]);
    }
    if !opaque {
        for pixel in out.as_chunks_mut::<4>().0 {
            pixel[3] = 0xFF;
        }
    }
    out
}

/// Whether pixels of this format can be transparent.
pub(crate) fn has_alpha(format: Pixel) -> bool {
    format == Pixel::PAL8 || format.descriptor().is_none_or(|d| d.nb_components() == 4)
}

/// Consecutive GPU failures after which the CPU takes over.
const MAX_HW_FAILURES: u32 = 5;

/// What is needed to open a decoder, again if necessary.
pub(crate) struct Source {
    /// To read the file again: see [`BackwardReader`].
    pub location: Location,
    /// The index of the stream in it.
    pub stream: usize,
    pub parameters: codec::Parameters,
    pub time_base: Rational,
    /// See [`aspect::of_stream`].
    pub pixel_aspect: Option<f64>,
}

impl Source {
    fn open(
        &self,
        device: Option<&HwDevice>,
        keep_surfaces: bool,
    ) -> Result<decoder::Video, ffmpeg::Error> {
        let mut ctx = codec::Context::from_parameters(self.parameters.clone())?;
        // Let FFmpeg decode several frames in parallel (count 0 = one thread per core).
        ctx.set_threading(codec::threading::Config::kind(
            codec::threading::Type::Frame,
        ));
        if let Some(device) = device {
            device.attach(&mut ctx, keep_surfaces)?;
        }
        let mut decoder = ctx.decoder();
        // Tells the decoder the unit of packet timestamps, so the timestamps it
        // puts on frames are in the same unit.
        decoder.set_packet_time_base(self.time_base);
        decoder.video()
    }

    /// The GPU, if it may be able to decode this stream.
    fn device(&self) -> Option<HwDevice> {
        let codec = decoder::find(self.parameters.id())?;
        if !hw::supports(&codec) {
            debug!("video: no VAAPI support in decoder {}", codec.name());
            return None;
        }
        HwDevice::open()
            .inspect_err(|e| info!("video: no usable GPU decoder: {e}"))
            .ok()
    }
}

pub(crate) struct VideoDecoder {
    decoder: decoder::Video,
    source: Source,
    timeline: Timeline,
    /// The decoder was given a GPU. It may still decode on the CPU.
    hardware: bool,
    /// GPU failures since the last good frame.
    failures: u32,
    control: Arc<Control>,
    /// Drop packets until the next key frame: a new decoder cannot start from
    /// a frame that depends on earlier ones.
    wait_for_key: bool,
    /// Opened the first time it is needed.
    backward: Option<BackwardReader>,
}

impl VideoDecoder {
    pub(crate) fn open(
        source: Source,
        timeline: Timeline,
        hardware: bool,
        control: Arc<Control>,
    ) -> Result<Self, ffmpeg::Error> {
        let on_gpu = hardware
            .then(|| source.device())
            .flatten()
            .and_then(|device| {
                source
                    .open(Some(&device), control.gpu_pictures.load(Ordering::Relaxed))
                    .inspect_err(|e| warn!("video: cannot decode on the GPU: {e}"))
                    .ok()
            });
        let hardware = on_gpu.is_some();
        let decoder = match on_gpu {
            Some(decoder) => decoder,
            None => source.open(None, false)?,
        };
        Ok(Self {
            decoder,
            source,
            timeline,
            hardware,
            failures: 0,
            control,
            wait_for_key: false,
            backward: None,
        })
    }

    pub(crate) fn decoder(&self) -> &decoder::Video {
        &self.decoder
    }

    /// Decodes until the demuxer is gone.
    pub(crate) fn run(mut self, messages: PacketRx, frames: Sender<Output>) {
        let mut state = State::new(frames, self.control.clone(), self.source.pixel_aspect);
        for (generation, message) in messages {
            if self.control.is_stale(generation) {
                continue; // from before a seek
            }
            state.generation = generation;
            let connected = match message {
                Message::Packet(packet) => self.decode(&packet, &mut state),
                Message::Seek { position, .. } => {
                    self.decoder.flush();
                    state.seek(position);
                    true
                }
                Message::Backward(position) => self.play_backward(position, &mut state),
                Message::End => self.drain(&mut state),
            };
            if !connected {
                return;
            }
            if self.hardware && self.failures >= MAX_HW_FAILURES {
                self.fall_back_to_cpu();
            }
        }
        debug!("video: done");
    }

    /// Shows everything from `position` back to the start, unless another seek
    /// comes. Returns `false` when the thread must stop.
    fn play_backward(&mut self, position: f64, state: &mut State) -> bool {
        let mut reader = match self
            .backward
            .take()
            .map_or_else(|| self.open_backward(), Ok)
        {
            Ok(reader) => reader,
            Err(source) => {
                let location = self.source.location.clone();
                let error = Error::Open { location, source };
                self.control.fail(state.generation, error);
                return state.finish();
            }
        };
        let mut connected = true;
        let result = reader.play(position, state.generation, &self.control, |picture, due| {
            connected = !matches!(
                state.show_backward(picture, Direction::Backward.progress(due)),
                Emit::Closed
            );
            connected
        });
        if let Err(e) = result {
            self.control.fail(state.generation, Error::Thread(e));
        }
        self.backward = Some(reader);
        connected && (self.control.is_stale(state.generation) || state.finish())
    }

    fn open_backward(&self) -> Result<BackwardReader, ffmpeg::Error> {
        let device = self.hardware.then(|| self.source.device()).flatten();
        let decoder = match device {
            Some(device) => (self.source.open(Some(&device), false))
                .or_else(|_| self.source.open(None, false))?,
            None => self.source.open(None, false)?,
        };
        BackwardReader::open(
            &self.source.location,
            self.source.stream,
            decoder,
            self.timeline,
            self.source.pixel_aspect,
        )
    }

    /// End of file: the decoder still holds frames (reordering for B frames,
    /// frame threading). Collects them. Returns `false` when the thread must
    /// stop.
    fn drain(&mut self, state: &mut State) -> bool {
        debug!("video: draining decoder");
        if let Err(e) = self.decoder.send_eof() {
            warn!("video: cannot flush decoder: {e}");
        }
        self.receive(state) && state.finish()
    }

    /// Decodes one packet. Returns `false` when the thread must stop.
    fn decode(&mut self, packet: &Packet, state: &mut State) -> bool {
        if self.wait_for_key && !packet.is_key() {
            return true;
        }
        self.wait_for_key = false;
        if let Err(e) = self.decoder.send_packet(packet) {
            warn!("video: decoder rejected a packet: {e}");
            self.failures += 1;
        }
        self.receive(state)
    }

    /// Pulls every frame the decoder has ready. Returns `false` when the
    /// player is gone and the thread must stop.
    fn receive(&mut self, state: &mut State) -> bool {
        let mut decoded = frame::Video::empty();
        while !self.control.is_stale(state.generation) {
            match self.decoder.receive_frame(&mut decoded) {
                Ok(()) => match state.emit(&mut decoded, &self.timeline) {
                    Emit::Sent => self.failures = 0,
                    Emit::Failed => self.failures += 1,
                    Emit::Closed => return false,
                },
                // EAGAIN: needs more input. Eof: fully drained.
                Err(ffmpeg::Error::Other {
                    errno: ffmpeg::error::EAGAIN,
                })
                | Err(ffmpeg::Error::Eof) => {
                    return true;
                }
                Err(e) => {
                    warn!("video: decode error: {e}");
                    self.failures += 1;
                    return true;
                }
            }
        }
        true
    }

    /// Replaces the decoder by one that does not use the GPU.
    fn fall_back_to_cpu(&mut self) {
        warn!("video: the GPU keeps failing, decoding on the CPU from the next key frame");
        self.hardware = false; // try only once, even if this fails
        self.failures = 0;
        match self.source.open(None, false) {
            Ok(decoder) => {
                self.decoder = decoder;
                self.wait_for_key = true;
            }
            Err(e) => warn!("video: cannot open the CPU decoder: {e}"),
        }
    }
}

/// What became of a decoded frame.
enum Emit {
    Sent,
    /// Could not be read or converted; dropped.
    Failed,
    /// The player is gone.
    Closed,
}

/// What the decoder sends to the player, with its generation. `None` means
/// that all the frames have been sent.
pub(crate) type Output = (u64, Option<Queued>);

/// A frame that waits to be shown.
pub(crate) struct Queued {
    /// When to show it: a [`Direction::progress`].
    /// Forward, that of its PTS.
    pub due: f64,
    pub frame: VideoFrame,
}

impl Timed for Queued {
    fn pts(&self) -> f64 {
        self.due
    }
}

struct State {
    control: Arc<Control>,
    /// What the container says of it.
    pixel_aspect: Option<f64>,
    /// Surfaces cannot be shared on this GPU: do not try again.
    #[cfg(target_os = "linux")]
    cannot_export: bool,
    surfaces: SurfaceReader,
    converter: Option<Converter>,
    last_pts: Option<f64>,
    /// Where the last frame was decoded, to log changes.
    last_hardware: Option<bool>,
    generation: u64,
    /// Position to reach before showing anything.
    target: Option<f64>,
    /// While seeking, the last frame decoded and its PTS: the one to show if
    /// the next is after the target.
    held: Option<(frame::Video, f64)>,
    frames: Sender<Output>,
}

impl State {
    fn new(frames: Sender<Output>, control: Arc<Control>, pixel_aspect: Option<f64>) -> Self {
        Self {
            control,
            pixel_aspect,
            #[cfg(target_os = "linux")]
            cannot_export: false,
            surfaces: SurfaceReader::default(),
            converter: None,
            last_pts: None,
            last_hardware: None,
            generation: 0,
            target: None,
            held: None,
            frames,
        }
    }

    /// Decoding resumes from a key frame before `target`.
    fn seek(&mut self, target: f64) {
        self.last_pts = None;
        self.target = Some(target);
        self.held = None;
    }

    /// All the frames have been decoded. Returns `false` if the player is gone.
    fn finish(&mut self) -> bool {
        // The target is at or after the last frame: show that one.
        self.target = None;
        if let Some((frame, pts)) = self.held.take()
            && matches!(self.show(&frame, pts), Emit::Closed)
        {
            return false;
        }
        self.frames.send((self.generation, None)).is_ok()
    }

    fn emit(&mut self, decoded: &mut frame::Video, timeline: &Timeline) -> Emit {
        // `timestamp()` is FFmpeg's best-effort timestamp: the PTS when it is
        // sane, otherwise a guess from the DTS. Without any, extrapolate.
        let pts = match decoded.timestamp() {
            Some(ts) => timeline.seconds(ts),
            None => self.last_pts.map_or(0.0, |p| p + timeline.frame_duration),
        };
        self.last_pts = Some(pts);

        if let Some(target) = self.target {
            // The frame visible at the target is the last one starting at or
            // before it, known only once the next one is decoded.
            if pts <= target + TOLERANCE {
                let frame = std::mem::replace(decoded, frame::Video::empty());
                self.held = Some((frame, pts));
                return Emit::Sent;
            }
            self.target = None;
            if let Some((frame, pts)) = self.held.take()
                && matches!(self.show(&frame, pts), Emit::Closed)
            {
                return Emit::Closed;
            }
        }
        self.show(decoded, pts)
    }

    /// Sends a frame to the player.
    fn show(&mut self, decoded: &frame::Video, pts: f64) -> Emit {
        let hardware = hw::is_surface(decoded);
        if self.last_hardware != Some(hardware) {
            let place = if hardware { "GPU (VAAPI)" } else { "CPU" };
            info!("video: decoding on the {place}");
            self.last_hardware = Some(hardware);
        }
        let look = self.control.look();
        let (width, height) = look.size(decoded.width(), decoded.height());
        let picture = match self.export(decoded, hardware, look) {
            Some(picture) => picture,
            None => match self.convert(decoded, hardware) {
                Some(pixels) => {
                    Picture::Pixels(look.apply(pixels, decoded.width(), decoded.height()))
                }
                None => return Emit::Failed,
            },
        };
        let frame = VideoFrame {
            pts,
            width,
            height,
            hardware,
            pixel_aspect: look.pixel_aspect(aspect::of_frame(decoded, self.pixel_aspect)),
            picture,
        };
        self.send(frame, pts)
    }

    fn show_backward(&mut self, picture: &backward::Decoded, due: f64) -> Emit {
        let backward::Decoded {
            pixels,
            pts,
            colors,
            pixel_aspect,
            hardware,
        } = picture;
        let bytes = match Converter::convert(&mut self.converter, pixels, *colors) {
            Ok(bytes) => bytes,
            Err(e) => {
                warn!("video: pixel conversion failed, dropping frame: {e}");
                return Emit::Failed;
            }
        };
        let look = self.control.look();
        let (width, height) = look.size(pixels.width(), pixels.height());
        let frame = VideoFrame {
            pts: *pts,
            width,
            height,
            hardware: *hardware,
            pixel_aspect: look.pixel_aspect(*pixel_aspect),
            picture: Picture::Pixels(look.apply(bytes, pixels.width(), pixels.height())),
        };
        self.send(frame, due)
    }

    /// Blocks while the frame queue is full (back-pressure).
    fn send(&mut self, frame: VideoFrame, due: f64) -> Emit {
        match (self.frames).send((self.generation, Some(Queued { due, frame }))) {
            Ok(()) => Emit::Sent,
            Err(_) => Emit::Closed,
        }
    }

    /// Shares a surface as is, if the front-end wants that and the GPU can.
    #[cfg(target_os = "linux")]
    fn export(&mut self, decoded: &frame::Video, hardware: bool, look: Look) -> Option<Picture> {
        let wanted = self.control.gpu_pictures.load(Ordering::Relaxed);
        if !hardware || !wanted || self.cannot_export {
            return None;
        }
        match GpuSurface::export(decoded, look) {
            Ok(surface) => Some(Picture::Surface(Arc::new(surface))),
            Err(e) => {
                info!("video: cannot share GPU surfaces, copying them instead: {e}");
                self.cannot_export = true;
                None
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn export(&mut self, _: &frame::Video, _: bool, _: Look) -> Option<Picture> {
        None
    }

    /// Converts a frame to BGRA pixels in main memory.
    fn convert(&mut self, decoded: &frame::Video, hardware: bool) -> Option<Vec<u8>> {
        let mapped;
        let pixels = if hardware {
            match self.surfaces.read(decoded) {
                Ok(pixels) => {
                    mapped = pixels;
                    &mapped
                }
                Err(e) => {
                    warn!("video: cannot read a frame from the GPU, dropping it: {e}");
                    return None;
                }
            }
        } else {
            decoded
        };

        Converter::convert(&mut self.converter, pixels, Colors::of(decoded))
            .inspect_err(|e| warn!("video: pixel conversion failed, dropping frame: {e}"))
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ffmpeg_next::media;
    use std::process::Command;

    /// Switches decoder in the middle of a stream, as after GPU failures.
    #[test]
    fn falls_back_to_the_cpu_at_the_next_key_frame() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys.webm");
        // 20 frames at 10 fps, a key frame every 5.
        let status = Command::new("ffmpeg")
            .args(["-loglevel", "error", "-f", "lavfi"])
            .args(["-i", "testsrc=size=320x240:rate=10:duration=2"])
            .args(["-pix_fmt", "yuv420p", "-c:v", "libvpx-vp9"])
            .args(["-deadline", "realtime", "-lag-in-frames", "0", "-g", "5"])
            .arg(&path)
            .status();
        match status {
            Ok(status) => assert!(status.success()),
            Err(e) => {
                eprintln!("skipping: cannot run ffmpeg ({e})");
                return;
            }
        }

        ffmpeg::init().unwrap();
        let mut input = ffmpeg::format::input(&path).unwrap();
        let stream = input.streams().best(media::Type::Video).unwrap();
        let source = Source {
            location: path.clone().into(),
            stream: stream.index(),
            parameters: stream.parameters().clone(),
            time_base: stream.time_base(),
            pixel_aspect: None,
        };
        let timeline = Timeline::new(stream.time_base(), 0.0, stream.avg_frame_rate());
        let mut video = VideoDecoder::open(source, timeline, true, Arc::default()).unwrap();
        let (frames, decoded) = crossbeam_channel::unbounded();
        let mut state = State::new(frames, Arc::default(), None);

        let mut switched_at = 0;
        for i in 0.. {
            let mut packet = Packet::empty();
            if packet.read(&mut input).is_err() {
                break;
            }
            // Fail between two key frames (packets 5 and 10).
            if i == 7 {
                switched_at = decoded.len();
                video.fall_back_to_cpu();
            }
            assert!(video.decode(&packet, &mut state));
        }
        video.decoder.send_eof().unwrap();
        assert!(video.receive(&mut state));

        let after: Vec<_> = decoded
            .try_iter()
            .skip(switched_at)
            .filter_map(|(_, queued)| Some(queued?.frame))
            .collect();
        assert!(after.iter().all(|f| !f.hardware));
        let pts: Vec<_> = after
            .iter()
            .map(|f| (f.pts * 10.0).round() as i32)
            .collect();
        assert_eq!(pts, (10..20).collect::<Vec<_>>(), "resumes at a key frame");
    }
}
