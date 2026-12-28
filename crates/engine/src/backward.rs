//! Reads a video from its end to its start.
//!
//! A video can only be decoded forward, from a key frame. So this goes back by
//! segments: decode one, keep its pictures, show them from the last to the
//! first, while the segment before is being decoded.

use std::collections::VecDeque;
use std::sync::Arc;
use std::thread;

use crossbeam_channel::bounded;
use ffmpeg_next::{self as ffmpeg, Packet, codec::decoder, format::context::Input, util::frame};
use log::{debug, warn};

use crate::color::Colors;
use crate::control::Control;
use crate::present::TOLERANCE;
use crate::timeline::Timeline;
use crate::video::Accel;
use crate::{Location, aspect, hw, streams};

/// Memory for the pictures of a segment, in bytes: 60 pictures in full HD, 15
/// in 4K. Up to three segments exist at once. Where key frames are further
/// apart than that, what is between them is decoded several times.
const SEGMENT_BYTES: usize = 192 * 1024 * 1024;
/// Whatever their size.
const MIN_PICTURES: usize = 4;
/// How far to look, in seconds, for an earlier key frame when the file does
/// not lead to one. Doubles each time.
const STEP_BACK: f64 = 1.0;

/// A picture in main memory, not converted yet.
pub(crate) struct Decoded {
    pub pixels: frame::Video,
    pub pts: f64,
    pub colors: Colors,
    pub pixel_aspect: f64,
    pub hardware: bool,
}

impl Decoded {
    fn size(&self) -> usize {
        (0..self.pixels.planes())
            .map(|plane| self.pixels.data(plane).len())
            .sum()
    }
}

/// What comes before a position.
#[derive(Debug, Clone, Copy)]
enum Until {
    Included(f64),
    Excluded(f64),
}

impl Until {
    fn contains(self, pts: f64) -> bool {
        match self {
            Self::Included(end) => pts <= end + TOLERANCE,
            Self::Excluded(end) => pts < end - TOLERANCE,
        }
    }

    fn position(self) -> f64 {
        let (Self::Included(end) | Self::Excluded(end)) = self;
        end
    }
}

/// Pictures too far from the end of a segment to be kept until there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Skip {
    /// Ignored as soon as decoded: getting them from the GPU is slow. A guess,
    /// from the average frame rate, that may leave nothing.
    Early,
    Nothing,
}

/// Has its own access to the file: the demuxer keeps the other one.
pub(crate) struct BackwardReader {
    input: Input,
    stream: usize,
    decoder: decoder::Video,
    accel: Accel,
    timeline: Timeline,
    pixel_aspect: Option<f64>,
}

impl BackwardReader {
    pub(crate) fn open(
        location: &Location,
        stream: usize,
        decoder: decoder::Video,
        accel: Accel,
        timeline: Timeline,
        pixel_aspect: Option<f64>,
        control: &Control,
    ) -> Result<Self, ffmpeg::Error> {
        let mut input = location.open(control)?;
        streams::read_only(&mut input, |index| index == stream);
        Ok(Self {
            input,
            stream,
            decoder,
            accel,
            timeline,
            pixel_aspect,
        })
    }

    /// Gives the pictures from `position` back to the start to `show`, with
    /// the position under which each is due, until it returns `false` or
    /// `generation` is over.
    pub(crate) fn play(
        &mut self,
        position: f64,
        generation: u64,
        control: &Arc<Control>,
        mut show: impl FnMut(&Decoded, f64) -> bool,
    ) -> std::io::Result<()> {
        thread::scope(|scope| {
            // No room: a finished segment waits here, not in the channel.
            let (tx, segments) = bounded(0);
            thread::Builder::new()
                .name("backward".into())
                .spawn_scoped(scope, move || {
                    let mut until = Until::Included(position);
                    while let Some(segment) = self.segment(until, generation, control) {
                        until = Until::Excluded(segment[0].pts);
                        if tx.send(segment).is_err() {
                            return;
                        }
                    }
                })?;
            // A picture is replaced by the one before it when the clock goes
            // under its own time.
            let mut due = position;
            for segment in segments {
                for picture in segment.iter().rev() {
                    if control.is_stale(generation) || !show(picture, due) {
                        return Ok(());
                    }
                    due = picture.pts;
                }
            }
            Ok(())
        })
    }

    /// The last pictures of `until`, in order. `None` if there are none, or if
    /// they are not wanted any more. Never empty.
    fn segment(
        &mut self,
        until: Until,
        generation: u64,
        control: &Control,
    ) -> Option<Vec<Decoded>> {
        let mut from = until.position();
        let mut step = STEP_BACK;
        loop {
            let mut pictures = self.decode(from, until, Skip::Early, generation, control);
            if pictures.as_ref().is_ok_and(VecDeque::is_empty) {
                pictures = self.decode(from, until, Skip::Nothing, generation, control);
            }
            if control.is_stale(generation) {
                return None;
            }
            match pictures {
                Ok(pictures) if !pictures.is_empty() => return Some(pictures.into()),
                Ok(_) => {}
                Err(e) => warn!("backward: cannot read before {from:.3} s: {e}"),
            }
            if from <= 0.0 {
                debug!("backward: start of the file");
                return None;
            }
            from = (from - step).max(0.0);
            step *= 2.0;
        }
    }

    /// Decodes from the key frame before `from`.
    fn decode(
        &mut self,
        from: f64,
        until: Until,
        skip: Skip,
        generation: u64,
        control: &Control,
    ) -> Result<VecDeque<Decoded>, ffmpeg::Error> {
        self.decoder.flush();
        let ts = self.timeline.container_time(from);
        (self.input.seek(ts, ..ts)).or_else(|_| self.input.seek(ts, ..))?;

        let mut kept = Kept::new(until, skip);
        while !control.is_stale(generation) {
            let mut packet = Packet::empty();
            match packet.read(&mut self.input) {
                Ok(()) if packet.stream() != self.stream => continue,
                Ok(()) => {}
                Err(ffmpeg::Error::InvalidData) => continue,
                Err(ffmpeg::Error::Eof) => break,
                Err(e) => return Err(e),
            }
            if kept.first.is_none() {
                if !packet.is_key() {
                    continue;
                }
                kept.first = Some(
                    packet
                        .pts()
                        .map_or(f64::MIN, |ts| self.timeline.seconds(ts)),
                );
            }
            // Pictures are displayed after they are decoded: all those that
            // follow are too late.
            let time = packet.dts().or(packet.pts());
            if time.is_some_and(|ts| !until.contains(self.timeline.seconds(ts))) {
                break;
            }
            if let Err(e) = self.decoder.send_packet(&packet) {
                debug!("backward: decoder rejected a packet: {e}");
            }
            self.receive(&mut kept);
        }
        let _ = self.decoder.send_eof(); // fails if nothing was sent
        self.receive(&mut kept);
        Ok(kept.pictures)
    }

    fn receive(&mut self, kept: &mut Kept) {
        let mut picture = frame::Video::empty();
        // An error ends it like a lack of data: the next packet may be better.
        while self.decoder.receive_frame(&mut picture).is_ok() {
            let pts = match (picture.timestamp(), kept.last) {
                (Some(ts), _) => self.timeline.seconds(ts),
                (None, Some(last)) => last + self.timeline.frame_duration,
                (None, None) => continue,
            };
            kept.last = Some(pts);
            // Before the key frame: depends on pictures that were not decoded.
            if !kept.until.contains(pts) || kept.first.is_some_and(|first| pts < first - TOLERANCE)
            {
                continue;
            }
            if kept.skip == Skip::Early {
                let most = most_pictures(&picture) as f64;
                if pts < kept.until.position() - (most + 1.0) * self.timeline.frame_duration {
                    continue;
                }
            }
            let colors = Colors::of(&picture);
            let pixel_aspect = aspect::of_frame(&picture, self.pixel_aspect);
            let hardware = self.accel.decoded_on_gpu(&picture);
            let taken = std::mem::replace(&mut picture, frame::Video::empty());
            let pixels = if hw::is_surface(&taken) {
                // The decoder needs its surfaces back.
                match hw::download(&taken) {
                    Ok(pixels) => pixels,
                    Err(e) => {
                        warn!("backward: cannot read a frame from the GPU, dropping it: {e}");
                        continue;
                    }
                }
            } else {
                taken
            };
            kept.push(Decoded {
                pixels,
                pts,
                colors,
                pixel_aspect,
                hardware,
            });
        }
    }
}

/// How many pictures like this one a segment can have, at most.
fn most_pictures(picture: &frame::Video) -> usize {
    // At least 12 bits per pixel, in all usual formats.
    let size = picture.width() as usize * picture.height() as usize * 3 / 2;
    (SEGMENT_BYTES / size.max(1)).max(MIN_PICTURES)
}

/// The last pictures of a segment being decoded, as many as memory allows.
struct Kept {
    until: Until,
    skip: Skip,
    /// Time of the key frame it starts from.
    first: Option<f64>,
    /// Time of the last picture decoded, kept or not.
    last: Option<f64>,
    pictures: VecDeque<Decoded>,
    bytes: usize,
}

impl Kept {
    fn new(until: Until, skip: Skip) -> Self {
        Self {
            until,
            skip,
            first: None,
            last: None,
            pictures: VecDeque::new(),
            bytes: 0,
        }
    }

    fn push(&mut self, picture: Decoded) {
        self.bytes += picture.size();
        self.pictures.push_back(picture);
        while self.bytes > SEGMENT_BYTES && self.pictures.len() > MIN_PICTURES {
            if let Some(old) = self.pictures.pop_front() {
                self.bytes -= old.size();
            }
        }
    }
}
