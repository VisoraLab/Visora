//! Reads the sound of a media from its end to its start.
//!
//! Like for [pictures](crate::backward): decodes a segment forward, plays it
//! from its last sample to its first, then goes on with the one before.

use std::sync::Arc;
use std::thread;

use crossbeam_channel::bounded;
use ffmpeg_next::{self as ffmpeg, Packet, format::context::Input, media, util::frame};
use log::{debug, warn};

use crate::audio::DeviceFormat;
use crate::audio::resample::{Resampler, name_speakers};
use crate::audio::track::Source;
use crate::control::Control;
use crate::streams;

/// How long a segment is at least, in seconds. It then goes back to where the
/// file can be read from: what is between is not read twice.
const SEGMENT: f64 = 2.0;
/// And at most, for files that cannot be read from many places.
const LONGEST: f64 = 30.0;
/// Decoders need that long, in seconds, to be right after a jump.
const WARM_UP: f64 = 0.1;
/// Times that differ less than this, in seconds, from what precedes are
/// rounded, and not a gap.
const SLACK: f64 = 0.002;

/// Has its own access to the file, and its own decoder.
pub(crate) struct BackwardSound {
    input: Input,
    source: Source,
    format: DeviceFormat,
}

/// Interleaved samples, and the number of their first frame from the start of
/// the media.
struct Block {
    at: i64,
    samples: Vec<f32>,
    /// The same number according to the file, which often rounds it.
    said: Option<f64>,
}

impl BackwardSound {
    /// `source` is the track to read, which is left alone.
    pub(crate) fn open(
        source: &Source,
        format: DeviceFormat,
        control: &Control,
    ) -> Result<Self, ffmpeg::Error> {
        let mut input = source.location().open(control)?;
        // Many files can only be searched by their pictures.
        let video = input.streams().best(media::Type::Video);
        let video = video.map(|stream| stream.index());
        let stream = source.stream();
        streams::read_only(&mut input, |index| index == stream || Some(index) == video);
        Ok(Self {
            input,
            source: source.reopen()?,
            format,
        })
    }

    pub(crate) fn format(&self) -> DeviceFormat {
        self.format
    }

    /// Gives all the samples from `position` back to the start to `play`, with
    /// silence where there is none, until it returns `false` or `generation`
    /// is over.
    pub(crate) fn play(
        &mut self,
        position: f64,
        generation: u64,
        control: &Arc<Control>,
        mut play: impl FnMut(&[f32]) -> bool,
    ) -> std::io::Result<()> {
        let channels = self.channels();
        thread::scope(|scope| {
            // No room: a finished segment waits here, not in the channel.
            let (tx, segments) = bounded(0);
            thread::Builder::new()
                .name("backward-sound".into())
                .spawn_scoped(scope, move || {
                    let mut end = self.frames(position);
                    while end > 0 && !control.is_stale(generation) {
                        let mut segment = self.segment(end, generation, control);
                        end = segment.at;
                        reverse(&mut segment.samples, channels);
                        if tx.send(segment.samples).is_err() {
                            return;
                        }
                    }
                })?;
            for segment in segments {
                if control.is_stale(generation) || !play(&segment) {
                    break;
                }
            }
            Ok(())
        })
    }

    fn channels(&self) -> usize {
        usize::from(self.format.channels).max(1)
    }

    fn frames(&self, seconds: f64) -> i64 {
        (seconds * f64::from(self.format.rate)).round() as i64
    }

    /// What is just before frame `end`, up to it. Never empty.
    fn segment(&mut self, end: i64, generation: u64, control: &Control) -> Block {
        let channels = self.channels();
        let wanted = (end - self.frames(SEGMENT)).max(0);
        let oldest = (end - self.frames(LONGEST)).max(0);
        let from = (wanted - self.frames(WARM_UP)).max(0);
        let blocks = match self.decode(from, oldest, end, generation, control) {
            Ok(mut blocks) => {
                straighten(&mut blocks, channels);
                blocks
            }
            Err(e) => {
                let at = from as f64 / f64::from(self.format.rate);
                warn!("audio: cannot read backward from {at:.3} s: {e}");
                Vec::new()
            }
        };
        // Also where the sound started late: silence comes before it.
        let at = if from == 0 {
            0
        } else {
            let first = blocks.first().map_or(wanted, |block| block.at);
            (first + self.frames(WARM_UP)).clamp(oldest, wanted)
        };
        let mut samples = vec![0.0; (end - at) as usize * channels];
        for block in blocks {
            let count = (block.samples.len() / channels) as i64;
            let (first, last) = (block.at.max(at), (block.at + count).min(end));
            if first < last {
                let taken = |from: i64| {
                    (first - from) as usize * channels..(last - from) as usize * channels
                };
                samples[taken(at)].copy_from_slice(&block.samples[taken(block.at)]);
            }
        }
        Block {
            at,
            samples,
            said: None,
        }
    }

    /// Decodes from `from`, or where the file can be read from before it, to
    /// `end`. Forgets what is before `oldest`.
    fn decode(
        &mut self,
        from: i64,
        oldest: i64,
        end: i64,
        generation: u64,
        control: &Control,
    ) -> Result<Vec<Block>, ffmpeg::Error> {
        self.source.decoder.flush();
        let position = from as f64 / f64::from(self.format.rate);
        let ts = self.source.timeline.container_time(position);
        (self.input.seek(ts, ..ts)).or_else(|_| self.input.seek(ts, ..))?;

        let mut decoded = Vec::new();
        let mut resampler = None;
        // Blocks may move a little afterwards.
        let beyond = end + self.frames(SLACK);
        let done = |blocks: &[Block]| blocks.last().is_some_and(|last| last.at >= beyond);
        loop {
            if control.is_stale(generation) {
                return Ok(decoded);
            }
            let mut packet = Packet::empty();
            match packet.read(&mut self.input) {
                Ok(()) if packet.stream() != self.source.stream() => continue,
                Ok(()) => {}
                Err(ffmpeg::Error::InvalidData) => continue,
                Err(ffmpeg::Error::Eof) => break,
                Err(e) => return Err(e),
            }
            if let Err(e) = self.source.decoder.send_packet(&packet) {
                debug!("audio: decoder rejected a packet: {e}");
            }
            self.receive(&mut resampler, &mut decoded);
            if done(&decoded) {
                return Ok(decoded);
            }
            let old = |block: &Block| {
                block.at + (block.samples.len() / usize::from(self.format.channels).max(1)) as i64
                    <= oldest
            };
            if decoded.first().is_some_and(old) {
                decoded.remove(0);
            }
        }
        let _ = self.source.decoder.send_eof(); // fails if nothing was sent
        self.receive(&mut resampler, &mut decoded);
        while let Some(last) = resampler.as_mut().and_then(Resampler::flush) {
            self.push(&last, None, &mut decoded);
        }
        Ok(decoded)
    }

    fn receive(&mut self, resampler: &mut Option<Resampler>, blocks: &mut Vec<Block>) {
        let mut input = frame::Audio::empty();
        // An error ends it like a lack of data: the next packet may be better.
        while self.source.decoder.receive_frame(&mut input).is_ok() {
            name_speakers(&mut input);
            if resampler.as_ref().is_none_or(|r| !r.accepts(&input)) {
                *resampler = Resampler::new(&input, self.format)
                    .inspect_err(|e| warn!("audio: cannot convert the sound: {e}"))
                    .ok();
            }
            let Some(resampler) = resampler else { continue };
            match resampler.convert(&input) {
                Ok((output, before)) => {
                    let pts = input.timestamp().map(|ts| self.source.timeline.seconds(ts));
                    self.push(&output, pts.map(|pts| pts - before), blocks);
                }
                Err(e) => warn!("audio: conversion failed: {e}"),
            }
        }
    }

    /// Adds `output` after the others, or at `pts` if there is a gap.
    fn push(&self, output: &frame::Audio, pts: Option<f64>, blocks: &mut Vec<Block>) {
        if output.samples() == 0 {
            return;
        }
        let channels = self.channels();
        let next = blocks
            .last()
            .map(|last| last.at + (last.samples.len() / channels) as i64);
        let said = pts.map(|pts| pts * f64::from(self.format.rate));
        let at = match (said.map(|said| said.round() as i64), next) {
            (Some(at), Some(next)) if (at - next).abs() <= self.frames(SLACK) => next,
            (Some(at), _) => at,
            (None, Some(next)) => next,
            (None, None) => return, // nobody knows where it goes
        };
        blocks.push(Block {
            at,
            samples: output.plane(0).to_vec(),
            said,
        });
    }
}

/// Moves the blocks that follow each other to where the file says they are, on
/// average. Some containers round times to the millisecond: the first one alone
/// would be too far off, and the joint between two segments would be heard.
fn straighten(blocks: &mut [Block], channels: usize) {
    let follows = |a: &Block, b: &Block| a.at + (a.samples.len() / channels) as i64 == b.at;
    for run in blocks.chunk_by_mut(follows) {
        let errors = || run.iter().filter_map(|b| Some(b.said? - b.at as f64));
        let shift = (errors().sum::<f64>() / errors().count().max(1) as f64).round() as i64;
        for block in run {
            block.at += shift;
        }
    }
}

/// Puts the last frame first. The channels of a frame keep their order.
fn reverse(samples: &mut [f32], channels: usize) {
    samples.reverse();
    for frame in samples.chunks_mut(channels) {
        frame.reverse();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::track::AudioTracks;
    use std::process::Command;

    /// The joints between segments must not be heard.
    #[test]
    fn is_the_exact_reverse() {
        ffmpeg::init().unwrap();
        let dir = tempfile::tempdir().unwrap();
        // Each instant has its own pitch and each channel its own volume. A
        // key frame every 1.5 s, and a lossy codec that needs what precedes.
        let path = dir.path().join("sweep.mkv");
        let sweep = "sin(2*PI*(200*t+40*t*t))";
        let sound = format!("aevalsrc='0.5*{sweep}|0.25*{sweep}':s=44100:d=7");
        let status = Command::new("ffmpeg")
            .args(["-loglevel", "error", "-f", "lavfi"])
            .args(["-i", "testsrc=size=160x120:rate=10:duration=7"])
            .args(["-f", "lavfi", "-i", &sound])
            .args(["-pix_fmt", "yuv420p", "-c:v", "libvpx-vp9", "-g", "15"])
            .args(["-deadline", "realtime", "-c:a", "aac", "-b:a", "192k"])
            .arg(&path)
            .status();
        match status {
            Ok(status) => assert!(status.success()),
            Err(e) => {
                eprintln!("skipping: cannot run ffmpeg ({e})");
                return;
            }
        }
        let input = ffmpeg::format::input(&path).unwrap();
        let tracks = AudioTracks::list(&path.clone().into(), &input, 0.0);
        let track = tracks.iter().next().unwrap().id;
        let source = tracks.open(track).unwrap().unwrap();
        let format = DeviceFormat {
            rate: 48_000,
            channels: 2,
        };
        let control = Arc::default();
        let mut reader = BackwardSound::open(&source, format, &control).unwrap();
        let mut result = Vec::new();
        reader
            .play(6.5, 0, &control, |samples| {
                result.extend_from_slice(samples);
                true
            })
            .unwrap();
        assert_eq!(result.len(), 6 * 96_000 + 48_000, "6.5 s");
        reverse(&mut result, 2);
        for (i, frame) in result.as_chunks::<2>().0.iter().enumerate().skip(24_000) {
            let t = i as f64 / 48_000.0;
            let phase = std::f64::consts::TAU * (200.0 * t + 40.0 * t * t);
            for (sample, volume) in frame.iter().zip([0.5, 0.25]) {
                let expected = volume * phase.sin();
                let error = (f64::from(*sample) - expected).abs();
                // About one sample too early or too late.
                assert!(error < 0.06, "{sample} for {expected:.3} at {t:.4} s");
            }
        }
    }
}
