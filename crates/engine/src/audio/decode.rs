//! Audio decode thread: packets → frames → interleaved `f32` → ring buffer.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use crossbeam_channel::Receiver;
use ffmpeg_next::{self as ffmpeg, util::frame};
use log::{debug, warn};

use crate::audio::backward::BackwardSound;
use crate::audio::clock::Anchor;
use crate::audio::resample::{Resampler, name_speakers};
use crate::audio::stretch::Stretcher;
use crate::audio::track::Source;
use crate::audio::{Change, Sink};
use crate::control::Control;
use crate::pace::Direction;
use crate::packets::{Message, PacketRx};

/// How long to wait for the sound card when the ring buffer is full.
const RING_WAIT: Duration = Duration::from_millis(10);
/// PTS jumps smaller than this are rounding noise, not gaps.
const ANCHOR_SLACK: f64 = 0.002;

pub(crate) struct AudioDecoder {
    source: Source,
    sink: Sink,
    /// Applied at the next seek.
    changes: Receiver<Change>,
    control: Arc<Control>,
    generation: u64,
    /// Position where the sound must start: anything earlier is cut, and a
    /// late start is filled with silence.
    target: Option<f64>,
    /// Added to the times of the track.
    delay: f64,
    /// PTS following the last sample decoded.
    next_pts: Option<f64>,
    speed: f64,
    direction: Direction,
    /// `None` at normal speed, or if it cannot be opened.
    stretcher: Option<Stretcher>,
    /// Frames written before this generation.
    base: u64,
    /// Frames of this generation, before their speed was changed.
    fed: u64,
    /// Reads the current source. Opened the first time it is needed.
    backward: Option<BackwardSound>,
}

impl AudioDecoder {
    pub(crate) fn new(
        source: Source,
        sink: Sink,
        changes: Receiver<Change>,
        control: Arc<Control>,
    ) -> Self {
        Self {
            source,
            sink,
            changes,
            control,
            generation: 0,
            target: Some(0.0),
            delay: 0.0,
            next_pts: None,
            speed: 1.0,
            direction: Direction::Forward,
            stretcher: None,
            base: 0,
            fed: 0,
            backward: None,
        }
    }

    /// Decodes until the demuxer is gone, or there is no more sound card.
    pub(crate) fn run(mut self, messages: PacketRx) {
        let mut resampler = None;
        for (generation, message) in messages {
            if self.control.is_stale(generation) {
                continue; // from before a seek
            }
            match message {
                Message::Packet(packet) => {
                    if let Err(e) = self.source.decoder.send_packet(&packet) {
                        warn!("audio: decoder rejected a packet: {e}");
                    }
                    self.receive(&mut resampler);
                }
                Message::Seek { position, pace } => {
                    for change in self.changes.try_iter() {
                        match change {
                            Change::Card(sink) => self.sink = sink,
                            Change::Source(source) => {
                                self.source = source;
                                self.backward = None;
                            }
                            Change::Delay(delay) => self.delay = delay,
                            Change::Stop => return,
                        }
                    }
                    self.source.decoder.flush();
                    resampler = None;
                    self.generation = generation;
                    self.target = Some(position);
                    self.next_pts = None;
                    self.sink.shared.begin(generation);
                    self.direction = pace.direction;
                    // Newer than that of the seek, if it changed since.
                    self.set_speed(self.sink.shared.speed());
                }
                Message::Backward(position) => self.play_backward(position),
                Message::End => self.drain(&mut resampler),
            }
        }
    }

    /// Counts the frames from here: everything before was written.
    fn set_speed(&mut self, speed: f64) {
        self.speed = speed;
        self.base = self.sink.shared.written.load(Ordering::Relaxed);
        self.fed = 0;
        self.stretcher = None;
        if speed != 1.0 {
            self.stretcher = Stretcher::new(speed, self.sink.shared.format)
                .inspect_err(|e| warn!("audio: silent, cannot change the speed: {e}"))
                .ok();
        }
    }

    /// Number that the next frame has, or will have, once written.
    fn next_frame(&self) -> u64 {
        self.base + (self.fed as f64 / self.speed).round() as u64
    }

    /// End of file: gets everything out of the decoder and the resampler.
    fn drain(&mut self, resampler: &mut Option<Resampler>) {
        debug!("audio: draining decoder");
        if let Err(e) = self.source.decoder.send_eof() {
            warn!("audio: cannot flush decoder: {e}");
        }
        if !self.receive(resampler) || !self.flush(resampler) || !self.finish_stretching() {
            return;
        }
        if let Some(target) = self.target.take() {
            self.anchor(target); // no sound at all from there on
        }
        self.done();
    }

    /// Plays everything from `position` back to the start, unless another seek
    /// comes.
    fn play_backward(&mut self, position: f64) {
        let frame = self.next_frame();
        let anchor = Anchor {
            frame,
            pts: position,
            speed: self.speed,
        };
        self.sink.shared.push_anchor(anchor);
        let format = self.sink.shared.format;
        let reader = (self.backward.take())
            .filter(|reader| reader.format() == format)
            .map_or_else(
                || BackwardSound::open(&self.source, format, &self.control),
                Ok,
            );
        match reader {
            Ok(mut reader) => {
                let (generation, control) = (self.generation, self.control.clone());
                let result = reader.play(position - self.delay, generation, &control, |samples| {
                    self.push(samples)
                });
                if let Err(e) = result {
                    warn!("audio: silent, cannot play backward: {e}");
                }
                self.backward = Some(reader);
                // A late track has not started yet at the start of the media.
                let silence = self.delay.clamp(0.0, position);
                if !self.push_silence((silence * f64::from(format.rate)).round() as usize) {
                    return;
                }
            }
            Err(e) => warn!("audio: silent, cannot read the file again: {e}"),
        }
        if !self.control.is_stale(self.generation) && self.finish_stretching() {
            self.done();
        }
    }

    /// Everything of this generation was written.
    fn done(&self) {
        let shared = &self.sink.shared;
        shared.decoder_done.store(true, Ordering::Release);
        debug!(
            "audio: done, {} frames",
            shared.written.load(Ordering::Relaxed)
        );
    }

    /// Pulls every frame the decoder has ready. `false` means: a seek or
    /// a stop made this work useless.
    fn receive(&mut self, resampler: &mut Option<Resampler>) -> bool {
        let mut decoded = frame::Audio::empty();
        loop {
            match self.source.decoder.receive_frame(&mut decoded) {
                Ok(()) => {
                    if !self.resample(resampler, &mut decoded) {
                        return false;
                    }
                }
                Err(ffmpeg::Error::Other {
                    errno: ffmpeg::error::EAGAIN,
                })
                | Err(ffmpeg::Error::Eof) => {
                    return true;
                }
                Err(e) => {
                    warn!("audio: decode error: {e}");
                    return true;
                }
            }
        }
    }

    fn resample(&mut self, slot: &mut Option<Resampler>, input: &mut frame::Audio) -> bool {
        name_speakers(input);
        if slot.as_ref().is_none_or(|r| !r.accepts(input)) {
            if !self.flush(slot) {
                return false;
            }
            match Resampler::new(input, self.sink.shared.format) {
                Ok(r) => *slot = Some(r),
                Err(e) => {
                    warn!("audio: cannot convert the sound: {e}");
                    return true;
                }
            }
        }
        let Some(resampler) = slot else { return true };
        let (output, before) = match resampler.convert(input) {
            Ok(converted) => converted,
            Err(e) => {
                warn!("audio: conversion failed: {e}");
                return true;
            }
        };
        let late = self.delay - before;
        let pts = (input.timestamp()).map(|ts| self.source.timeline.seconds(ts) + late);
        self.output(&output, pts)
    }

    /// Gets the last samples out of the resampler.
    fn flush(&mut self, slot: &mut Option<Resampler>) -> bool {
        let Some(mut resampler) = slot.take() else {
            return true;
        };
        while let Some(output) = resampler.flush() {
            if !self.output(&output, None) {
                return false;
            }
        }
        true
    }

    /// Records that the next sample pushed has presentation time `pts`,
    /// unless that is what continuity already implies.
    fn anchor(&self, pts: f64) {
        let frame = self.next_frame();
        let rate = self.sink.shared.format.rate;
        let expected =
            (self.sink.shared.last_anchor()).map(|a| a.pts_at(frame as f64, rate, self.direction));
        if expected.is_none_or(|e| (e - pts).abs() > ANCHOR_SLACK) {
            debug!("audio: anchor at frame {frame}: pts {pts:.3}, expected {expected:?}");
            let speed = self.speed;
            self.sink.shared.push_anchor(Anchor { frame, pts, speed });
        }
    }

    /// Plays at another speed from here, where the sound goes on: what is
    /// already in the ring buffer is heard first, at the old one.
    fn change_speed(&mut self, speed: f64) -> bool {
        if !self.finish_stretching() {
            return false;
        }
        let shared = &self.sink.shared;
        let frame = shared.written.load(Ordering::Relaxed);
        let rate = shared.format.rate;
        let pts = (shared.last_anchor()).map(|a| a.pts_at(frame as f64, rate, self.direction));
        self.set_speed(speed);
        if let Some(pts) = pts {
            debug!("audio: speed {speed} from frame {frame}, pts {pts:.3}");
            self.sink.shared.push_anchor(Anchor { frame, pts, speed });
        }
        true
    }

    /// Sends converted samples to the card, from the target position on.
    fn output(&mut self, output: &frame::Audio, pts: Option<f64>) -> bool {
        let count = output.samples();
        if count == 0 {
            return true;
        }
        let rate = f64::from(self.sink.shared.format.rate);
        let channels = usize::from(self.sink.shared.format.channels).max(1);
        let pts = pts.or(self.next_pts);
        self.next_pts = pts.map(|p| p + count as f64 / rate);

        let mut skip = 0;
        if let Some(target) = self.target {
            // Frames between the start of this block and the target.
            let ahead = pts.map_or(0.0, |p| (target - p) * rate).round();
            if ahead >= count as f64 {
                return true; // entirely before the target
            }
            self.target = None;
            if ahead > 0.0 {
                skip = ahead as usize;
            } else if ahead < -ANCHOR_SLACK * rate {
                self.anchor(target);
                if !self.push_silence(-ahead as usize) {
                    return false;
                }
            }
        }
        if let Some(pts) = pts {
            self.anchor(pts + skip as f64 / rate);
        }
        self.push(&output.plane(0)[skip * channels..])
    }

    fn push_silence(&mut self, mut frames: usize) -> bool {
        const BLOCK: usize = 1024;
        let channels = usize::from(self.sink.shared.format.channels).max(1);
        let silence = vec![0.0; BLOCK * channels];
        while frames > 0 {
            let n = frames.min(BLOCK);
            if !self.push(&silence[..n * channels]) {
                return false;
            }
            frames -= n;
        }
        true
    }

    /// Plays samples at the current speed. `false` means that a seek or a stop
    /// made this work useless.
    fn push(&mut self, samples: &[f32]) -> bool {
        let speed = self.sink.shared.speed();
        if speed != self.speed && !self.change_speed(speed) {
            return false;
        }
        let channels = usize::from(self.sink.shared.format.channels).max(1);
        let before = self.next_frame();
        self.fed += (samples.len() / channels) as u64;
        if self.speed == 1.0 {
            return self.write(samples);
        }
        let Some(stretcher) = &mut self.stretcher else {
            let frames = (self.next_frame() - before) as usize;
            return self.write(&vec![0.0; frames * channels]);
        };
        if let Err(e) = stretcher.feed(samples) {
            warn!("audio: cannot change the speed: {e}");
        }
        self.write_stretched()
    }

    fn finish_stretching(&mut self) -> bool {
        if let Some(stretcher) = &mut self.stretcher
            && let Err(e) = stretcher.finish()
        {
            warn!("audio: cannot change the speed of the end: {e}");
        }
        self.write_stretched()
    }

    fn write_stretched(&mut self) -> bool {
        while let Some(samples) = self.stretcher.as_mut().and_then(Stretcher::next) {
            if !self.write(&samples) {
                return false;
            }
        }
        true
    }

    /// Writes to the ring buffer, waiting for room. `false` as in
    /// [`push`](Self::push).
    fn write(&mut self, mut samples: &[f32]) -> bool {
        let channels = usize::from(self.sink.shared.format.channels).max(1);
        while !samples.is_empty() {
            if self.control.is_stale(self.generation) {
                return false;
            }
            let free = self.sink.samples.slots();
            let n = (free - free % channels).min(samples.len());
            let written = self.sink.shared.written.load(Ordering::Relaxed);
            for (frame, samples) in (written..).zip(samples[..n].chunks(channels)) {
                let mono = samples.iter().sum::<f32>() / channels as f32;
                self.sink.shared.tap.set(frame, mono);
            }
            if n == 0 || self.sink.samples.push_entire_slice(&samples[..n]).is_err() {
                thread::sleep(RING_WAIT);
                continue;
            }
            self.sink
                .shared
                .written
                .fetch_add((n / channels) as u64, Ordering::Release);
            samples = &samples[n..];
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::DeviceFormat;
    use crate::audio::clock::AudioShared;
    use crate::audio::track::AudioTracks;
    use crate::packets::{self, QueuedBytes};
    use ffmpeg_next::{Packet, media};
    use std::path::Path;
    use std::process::Command;

    /// Decodes the audio of `path` to `format`, without any sound card.
    /// Returns the interleaved samples and the first anchor.
    fn decode_all(path: &Path, format: DeviceFormat) -> (Vec<f32>, Anchor) {
        ffmpeg::init().unwrap();
        let mut input = ffmpeg::format::input(path).unwrap();
        let stream = input.streams().best(media::Type::Audio).unwrap();
        let index = stream.index();
        let tracks = AudioTracks::list(&path.into(), &input, 0.0);
        let source = tracks.open(tracks.default(index).unwrap());

        let (tx, rx) = packets::queue(&QueuedBytes::default());
        loop {
            let mut packet = Packet::empty();
            match packet.read(&mut input) {
                Ok(()) if packet.stream() == index => {
                    tx.send(0, Message::Packet(packet)).ok().unwrap()
                }
                Ok(()) => {}
                Err(_) => break,
            }
        }
        tx.send(0, Message::End).ok().unwrap();
        drop(tx);

        let shared = AudioShared::new(format, Arc::default());
        // Large enough for the whole file: nothing reads it meanwhile.
        let (samples, mut ring) = rtrb::RingBuffer::new(4_000_000);
        let sink = Sink {
            samples,
            shared: shared.clone(),
        };
        AudioDecoder::new(
            source.unwrap().unwrap(),
            sink,
            crossbeam_channel::never(),
            Arc::default(),
        )
        .run(rx);

        assert!(shared.decoder_done.load(Ordering::Acquire));
        let mut out = vec![0.0; ring.slots()];
        ring.pop_entire_slice(&mut out).unwrap();
        assert_eq!(
            shared.written.load(Ordering::Acquire) as usize * usize::from(format.channels),
            out.len()
        );
        // Only one anchor: the stream has no gap.
        (out, shared.last_anchor().unwrap())
    }

    #[test]
    fn resamples_to_the_device_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        // Mono 44.1 kHz 16-bit, 0.5 s.
        let status = Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=44100:duration=0.5",
            ])
            .arg(&path)
            .status();
        match status {
            Ok(status) => assert!(status.success()),
            Err(e) => {
                eprintln!("skipping: cannot run ffmpeg ({e})");
                return;
            }
        }

        let (samples, anchor) = decode_all(
            &path,
            DeviceFormat {
                rate: 48_000,
                channels: 2,
            },
        );
        let speed = 1.0;
        assert_eq!(
            anchor,
            Anchor {
                frame: 0,
                pts: 0.0,
                speed
            }
        );
        let frames = samples.len() / 2;
        // 0.5 s at 48 kHz, give or take the resampler's filter length.
        assert!((23_950..=24_050).contains(&frames), "{frames} frames");
        // Mono is copied to both channels, and it is a tone, not silence.
        assert!(
            samples
                .as_chunks::<2>()
                .0
                .iter()
                .all(|[l, r]| (l - r).abs() < 1e-3)
        );
        let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.05 && peak <= 1.0, "peak {peak}");
        // 440 Hz for 0.5 s: 220 periods, so about 220 upward zero crossings.
        let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
        let crossings = left
            .windows(2)
            .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
            .count();
        assert!((215..=225).contains(&crossings), "{crossings} periods");
    }
}
