//! One small picture of a media, without playing it.

use std::path::Path;

use ffmpeg_next::{
    self as ffmpeg, Packet,
    codec::{self, threading},
    decoder,
    format::{Pixel, context::Input, stream::Disposition},
    media,
    software::scaling::{self, Flags},
    util::frame,
};
use log::debug;

use crate::color::Colors;
use crate::video::{has_alpha, pack};
use crate::{Error, Result, aspect, timeline};

/// Where to take the picture, as a share of the duration: the very start is
/// often black.
const POSITION: f64 = 0.1;
/// Key frames to try before giving up on a damaged file.
const MAX_ATTEMPTS: usize = 5;
/// Packets of the video to read in search of them.
const MAX_PACKETS: usize = 2000;

#[derive(Debug, Clone)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    /// `width * height` opaque pixels, row by row, each the bytes B, G, R, A.
    pub pixels: Vec<u8>,
}

impl Thumbnail {
    /// Decodes a picture of a video, or the cover of an audio file, reduced to
    /// fit in `width` by `height`. Uses a single core of the CPU, and blocks.
    pub fn of(path: impl AsRef<Path>, width: u32, height: u32) -> Result<Self> {
        let path = path.as_ref();
        ffmpeg::init().map_err(Error::Init)?;
        let mut input = ffmpeg::format::input(path).map_err(|source| Error::Open {
            location: path.into(),
            source,
        })?;
        let no_picture = || Error::NoPicture(path.to_owned());
        let stream = (input.streams().best(media::Type::Video)).ok_or_else(no_picture)?;
        let index = stream.index();
        let is_cover = stream.disposition().contains(Disposition::ATTACHED_PIC);
        let pixel_aspect = aspect::of_stream(&stream);
        let origin = timeline::start_seconds(&stream).unwrap_or(0.0);
        let mut context =
            codec::Context::from_parameters(stream.parameters()).map_err(Error::Decoder)?;
        context.set_threading(threading::Config::count(1));
        let mut decoder = context.decoder().video().map_err(Error::Decoder)?;

        if !is_cover {
            skip_start(&mut input, origin);
        }
        let frame = key_frame(&mut input, index, &mut decoder).ok_or_else(no_picture)?;
        let pixel_aspect = aspect::of_frame(&frame, pixel_aspect);
        reduce(&frame, pixel_aspect, width, height).map_err(Error::Decoder)
    }
}

/// Moves to the key frame before [`POSITION`], or stays at the start, `origin`
/// in seconds.
fn skip_start(input: &mut Input, origin: f64) {
    let duration = input.duration(); // in units of AV_TIME_BASE
    if duration <= 0 {
        return;
    }
    let origin = origin * f64::from(ffmpeg::ffi::AV_TIME_BASE);
    let position = (origin + duration as f64 * POSITION) as i64;
    if let Err(e) = input.seek(position, ..position) {
        debug!("thumbnail: cannot seek, using the start: {e}");
    }
}

/// Decodes the first key frame that can be. Leaves `decoder` at the end of its
/// stream: flush it before giving it more.
pub(crate) fn key_frame(
    input: &mut Input,
    stream: usize,
    decoder: &mut decoder::Video,
) -> Option<frame::Video> {
    let mut packet = Packet::empty();
    let (mut packets, mut attempts) = (0, 0);
    while packets < MAX_PACKETS && attempts < MAX_ATTEMPTS {
        match packet.read(input) {
            Ok(()) => {}
            Err(ffmpeg::Error::Eof) => return None,
            Err(e) => {
                debug!("cannot read a packet: {e}");
                packets += 1;
                continue;
            }
        }
        if packet.stream() != stream {
            continue;
        }
        packets += 1;
        if !packet.is_key() {
            continue;
        }
        attempts += 1;
        // Told that nothing follows, the decoder gives its frame at once
        // rather than wait for those that could come before it.
        let sent = decoder
            .send_packet(&packet)
            .and_then(|()| decoder.send_eof());
        let mut frame = frame::Video::empty();
        match sent.and_then(|()| decoder.receive_frame(&mut frame)) {
            Ok(()) => return Some(frame),
            Err(e) => debug!("cannot decode a key frame: {e}"),
        }
        decoder.flush();
    }
    None
}

/// Converts and reduces `frame` in one step, with its displayed proportions.
fn reduce(
    frame: &frame::Video,
    pixel_aspect: f64,
    width: u32,
    height: u32,
) -> std::result::Result<Thumbnail, ffmpeg::Error> {
    let shown = (
        f64::from(frame.width()) * pixel_aspect,
        f64::from(frame.height()),
    );
    let scale = (f64::from(width) / shown.0)
        .min(f64::from(height) / shown.1)
        .min(1.0);
    let side = |length: f64| ((length * scale).round() as u32).max(1);
    let (width, height) = (side(shown.0), side(shown.1));
    let mut scaler = scaling::Context::get(
        frame.format(),
        frame.width(),
        frame.height(),
        Pixel::BGRA,
        width,
        height,
        Flags::AREA, // the average of the pixels: does not flicker or alias
    )?;
    Colors::of(frame).apply(&mut scaler);
    let mut output = frame::Video::empty();
    scaler.run(frame, &mut output)?;
    Ok(Thumbnail {
        width,
        height,
        pixels: pack(&output, !has_alpha(frame.format())),
    })
}
