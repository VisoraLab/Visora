//! Video decode thread: packets → frames → BGRA → timed `VideoFrame`s.
//!
//! Decoding runs on the GPU when possible. The CPU then reads its frames from
//! GPU memory and converts them like those it decodes itself, unless the
//! front-end wants them left there.

use crossbeam_channel::Sender;
use ffmpeg_next::{
    self as ffmpeg, Codec, Packet, Rational,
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
#[cfg(not(target_os = "android"))]
use crate::hw::HwDevice;
use crate::hw::{self, SurfaceReader};
use crate::look::Look;
#[cfg(target_os = "android")]
use crate::mediacodec;
use crate::pace::Direction;
use crate::packets::{Message, PacketRx};
use crate::present::{TOLERANCE, Timed};
#[cfg(windows)]
use crate::surface::Exporter;
#[cfg(target_os = "linux")]
use crate::surface::GpuSurface;
#[cfg(target_os = "android")]
use crate::surface::Images;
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
    /// Opens FFmpeg's usual decoder, on the CPU.
    fn open_on_cpu(&self) -> Result<decoder::Video, ffmpeg::Error> {
        self.open(threaded(self.context()?), None)
    }

    /// Opens a decoder that uses the GPU, if it may decode this stream.
    /// `keep_surfaces`: its pictures will stay in GPU memory until displayed.
    #[cfg(not(target_os = "android"))]
    fn open_on_gpu(&self, keep_surfaces: bool) -> Option<(decoder::Video, Accel)> {
        let codec = decoder::find(self.parameters.id())?;
        if !hw::supports(&codec) {
            debug!("video: no {} support in decoder {}", hw::API, codec.name());
            return None;
        }
        let device = HwDevice::open()
            .inspect_err(|e| info!("video: no usable GPU decoder: {e}"))
            .ok()?;
        let decoder = self
            .open_with_device(&device, keep_surfaces)
            .inspect_err(|e| warn!("video: cannot decode on the GPU: {e}"))
            .ok()?;
        Some((decoder, Accel::Device))
    }

    /// Opens the MediaCodec decoder of this stream, if there is one.
    #[cfg(target_os = "android")]
    fn open_on_gpu(&self, _keep_surfaces: bool) -> Option<(decoder::Video, Accel)> {
        let id = self.parameters.id();
        let Some(codec) = mediacodec::decoder(id) else {
            debug!("video: no MediaCodec decoder for {id:?}");
            return None;
        };
        // MediaCodec does not use FFmpeg's threads.
        let decoder = (self.context())
            .and_then(|context| self.open(context, Some(codec)))
            .inspect_err(|e| warn!("video: cannot decode with {}: {e}", codec.name()))
            .ok()?;
        Some((decoder, Accel::MediaCodec))
    }

    /// Opens the MediaCodec decoder of this stream so that its pictures stay in
    /// GPU memory, if there is one and the phone allows it.
    #[cfg(target_os = "android")]
    fn open_drawing(&self) -> Option<(decoder::Video, Arc<Images>)> {
        let id = self.parameters.id();
        let codec = mediacodec::decoder(id)?;
        let context = self.context().ok()?;
        mediacodec::open_drawing(context, codec, self.time_base)
            .inspect_err(|e| info!("video: pictures cannot stay in GPU memory: {e}"))
            .ok()
    }

    #[cfg(not(target_os = "android"))]
    fn open_with_device(
        &self,
        device: &HwDevice,
        keep_surfaces: bool,
    ) -> Result<decoder::Video, ffmpeg::Error> {
        let mut context = threaded(self.context()?);
        device.attach(&mut context, keep_surfaces)?;
        self.open(context, None)
    }

    fn context(&self) -> Result<codec::Context, ffmpeg::Error> {
        codec::Context::from_parameters(self.parameters.clone())
    }

    /// Opens `context` with `codec`, or else FFmpeg's usual decoder.
    fn open(
        &self,
        context: codec::Context,
        codec: Option<Codec>,
    ) -> Result<decoder::Video, ffmpeg::Error> {
        let mut decoder = context.decoder();
        // Tells the decoder the unit of packet timestamps, so the timestamps it
        // puts on frames are in the same unit.
        decoder.set_packet_time_base(self.time_base);
        match codec {
            Some(codec) => decoder.open_as(codec)?.video(),
            None => decoder.video(),
        }
    }
}

/// How a decoder uses the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Accel {
    /// It does not: it decodes on the CPU.
    None,
    /// FFmpeg's usual decoder, given a device of [`hw::API`]. Its frames are
    /// GPU surfaces, unless FFmpeg decodes this stream on the CPU after all.
    #[cfg(not(target_os = "android"))]
    Device,
    /// A decoder of its own, run by the phone, that gives its frames in main
    /// memory: see [`mediacodec`].
    #[cfg(target_os = "android")]
    MediaCodec,
}

impl Accel {
    /// Whether `frame`, from a decoder of this kind, was decoded by the GPU.
    pub(crate) fn decoded_on_gpu(
        self,
        #[cfg_attr(target_os = "android", allow(unused_variables))] frame: &frame::Video,
    ) -> bool {
        match self {
            Self::None => false,
            #[cfg(not(target_os = "android"))]
            Self::Device => hw::is_surface(frame),
            #[cfg(target_os = "android")]
            Self::MediaCodec => true,
        }
    }

    /// What decodes a frame for which [`Self::decoded_on_gpu`] says `on_gpu`,
    /// for the logs.
    fn place(self, on_gpu: bool) -> &'static str {
        if !on_gpu {
            return "CPU";
        }
        match self {
            Self::None => "CPU",
            #[cfg(windows)]
            Self::Device => "GPU (D3D11VA)",
            #[cfg(not(any(windows, target_os = "android")))]
            Self::Device => "GPU (VAAPI)",
            #[cfg(target_os = "android")]
            Self::MediaCodec => "GPU (MediaCodec)",
        }
    }
}

pub(crate) struct VideoDecoder {
    decoder: decoder::Video,
    source: Source,
    timeline: Timeline,
    /// How the decoder uses the GPU, if at all.
    accel: Accel,
    /// GPU failures since the last good frame.
    failures: u32,
    control: Arc<Control>,
    /// Drop packets until the next key frame: a new decoder cannot start from
    /// a frame that depends on earlier ones.
    wait_for_key: bool,
    /// Opened the first time it is needed.
    backward: Option<BackwardReader>,
    /// Where the decoder draws its pictures, when they stay in GPU memory.
    #[cfg(target_os = "android")]
    images: Option<Arc<Images>>,
}

impl VideoDecoder {
    pub(crate) fn open(
        source: Source,
        timeline: Timeline,
        hardware: bool,
        control: Arc<Control>,
    ) -> Result<Self, ffmpeg::Error> {
        let gpu_pictures = control.gpu_pictures.load(Ordering::Relaxed);
        #[cfg(target_os = "android")]
        let drawing = (hardware && gpu_pictures)
            .then(|| source.open_drawing())
            .flatten();
        #[cfg(target_os = "android")]
        let (on_gpu, images) = match drawing {
            Some((decoder, images)) => (Some((decoder, Accel::MediaCodec)), Some(images)),
            None => (hardware.then(|| source.open_on_gpu(false)).flatten(), None),
        };
        #[cfg(not(target_os = "android"))]
        let on_gpu = {
            // Not shared elsewhere: they are copied at once.
            let keep_surfaces = gpu_pictures && cfg!(any(target_os = "linux", windows));
            hardware
                .then(|| source.open_on_gpu(keep_surfaces))
                .flatten()
        };
        let (decoder, accel) = match on_gpu {
            Some(on_gpu) => on_gpu,
            None => (source.open_on_cpu()?, Accel::None),
        };
        Ok(Self {
            decoder,
            source,
            timeline,
            accel,
            failures: 0,
            control,
            wait_for_key: false,
            backward: None,
            #[cfg(target_os = "android")]
            images,
        })
    }

    pub(crate) fn decoder(&self) -> &decoder::Video {
        &self.decoder
    }

    /// Decodes until the demuxer is gone.
    pub(crate) fn run(mut self, messages: PacketRx, frames: Sender<Output>) {
        let mut state = State::new(frames, self.control.clone(), self.source.pixel_aspect);
        #[cfg(target_os = "android")]
        {
            state.images = self.images.clone();
        }
        for (generation, message) in messages {
            if self.control.is_stale(generation) {
                continue; // from before a seek
            }
            state.generation = generation;
            let connected = match message {
                Message::Packet(packet) => self.decode(&packet, &mut state),
                Message::Seek { position, .. } => {
                    #[cfg(target_os = "android")]
                    self.stop_drawing_if_unwanted(&mut state);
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
            if self.accel != Accel::None && self.failures >= MAX_HW_FAILURES {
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
                return state.finish(self.accel);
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
        connected && (self.control.is_stale(state.generation) || state.finish(self.accel))
    }

    fn open_backward(&self) -> Result<BackwardReader, ffmpeg::Error> {
        let on_gpu = (self.accel != Accel::None)
            .then(|| self.source.open_on_gpu(false))
            .flatten();
        let (decoder, accel) = match on_gpu {
            Some(on_gpu) => on_gpu,
            None => (self.source.open_on_cpu()?, Accel::None),
        };
        BackwardReader::open(
            &self.source.location,
            self.source.stream,
            decoder,
            accel,
            self.timeline,
            self.source.pixel_aspect,
            &self.control,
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
        self.receive(state) && state.finish(self.accel)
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
                Ok(()) => match state.emit(&mut decoded, &self.timeline, self.accel) {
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

    /// Replaces a decoder that leaves its pictures in GPU memory by one that
    /// copies them, once the front-end no longer wants them there. The player
    /// seeks after saying so: the new decoder starts there.
    #[cfg(target_os = "android")]
    fn stop_drawing_if_unwanted(&mut self, state: &mut State) {
        if self.images.is_none() || self.control.gpu_pictures.load(Ordering::Relaxed) {
            return;
        }
        info!("video: copying the pictures of the GPU to main memory from now on");
        self.images = None;
        state.images = None;
        let (decoder, accel) = match self.source.open_on_gpu(false) {
            Some(on_gpu) => on_gpu,
            None => match self.source.open_on_cpu() {
                Ok(decoder) => (decoder, Accel::None),
                Err(e) => {
                    warn!("video: cannot open another decoder: {e}");
                    return;
                }
            },
        };
        self.decoder = decoder;
        self.accel = accel;
        self.failures = 0;
    }

    /// Replaces the decoder by one that does not use the GPU.
    fn fall_back_to_cpu(&mut self) {
        warn!("video: the GPU keeps failing, decoding on the CPU from the next key frame");
        self.accel = Accel::None; // try only once, even if this fails
        self.failures = 0;
        #[cfg(target_os = "android")]
        {
            self.images = None;
        }
        match self.source.open_on_cpu() {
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
    #[cfg(any(target_os = "linux", windows))]
    cannot_export: bool,
    #[cfg(windows)]
    exporter: Exporter,
    surfaces: SurfaceReader,
    /// Where the decoder draws its pictures, when they stay in GPU memory.
    #[cfg(target_os = "android")]
    images: Option<Arc<Images>>,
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
            #[cfg(any(target_os = "linux", windows))]
            cannot_export: false,
            #[cfg(windows)]
            exporter: Exporter::default(),
            surfaces: SurfaceReader::default(),
            #[cfg(target_os = "android")]
            images: None,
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
    fn finish(&mut self, accel: Accel) -> bool {
        // The target is at or after the last frame: show that one.
        self.target = None;
        if let Some((frame, pts)) = self.held.take()
            && matches!(self.show(&frame, pts, accel), Emit::Closed)
        {
            return false;
        }
        self.frames.send((self.generation, None)).is_ok()
    }

    /// `accel`: that of the decoder of `decoded`.
    fn emit(&mut self, decoded: &mut frame::Video, timeline: &Timeline, accel: Accel) -> Emit {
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
                && matches!(self.show(&frame, pts, accel), Emit::Closed)
            {
                return Emit::Closed;
            }
        }
        self.show(decoded, pts, accel)
    }

    /// Sends a frame to the player.
    fn show(&mut self, decoded: &frame::Video, pts: f64, accel: Accel) -> Emit {
        let hardware = accel.decoded_on_gpu(decoded);
        if self.last_hardware != Some(hardware) {
            info!("video: decoding on the {}", accel.place(hardware));
            self.last_hardware = Some(hardware);
        }
        let look = self.control.look();
        let (width, height) = look.size(decoded.width(), decoded.height());
        let picture = match self.export(decoded, look) {
            Some(picture) => picture,
            None => match self.convert(decoded) {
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
    #[cfg(any(target_os = "linux", windows))]
    fn export(&mut self, decoded: &frame::Video, look: Look) -> Option<Picture> {
        let wanted = self.control.gpu_pictures.load(Ordering::Relaxed);
        if !hw::is_surface(decoded) || !wanted || self.cannot_export {
            return None;
        }
        #[cfg(target_os = "linux")]
        let exported = GpuSurface::export(decoded, look);
        #[cfg(windows)]
        let exported = self.exporter.export(decoded, look);
        match exported {
            Ok(surface) => Some(Picture::Surface(Arc::new(surface))),
            Err(e) => {
                info!("video: cannot share GPU surfaces, copying them instead: {e}");
                self.cannot_export = true;
                None
            }
        }
    }

    /// Reads back the picture of a decoder that draws them, as it is.
    ///
    /// Done even when the front-end no longer wants them: the decoder cannot
    /// give pixels, and is replaced at the seek that follows.
    #[cfg(target_os = "android")]
    fn export(&mut self, decoded: &frame::Video, look: Look) -> Option<Picture> {
        let images = self.images.as_ref()?;
        match images.render(decoded, look) {
            Ok(surface) => Some(Picture::Surface(Arc::new(surface))),
            Err(e) => {
                warn!("video: cannot read a picture back from MediaCodec, dropping it: {e}");
                None
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
    fn export(&mut self, _: &frame::Video, _: Look) -> Option<Picture> {
        None
    }

    /// Converts a frame to BGRA pixels in main memory.
    fn convert(&mut self, decoded: &frame::Video) -> Option<Vec<u8>> {
        let mapped;
        let pixels = if hw::is_surface(decoded) {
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

/// Lets FFmpeg decode several frames in parallel (count 0 = one thread per
/// core).
fn threaded(mut context: codec::Context) -> codec::Context {
    context.set_threading(codec::threading::Config::kind(
        codec::threading::Type::Frame,
    ));
    context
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
