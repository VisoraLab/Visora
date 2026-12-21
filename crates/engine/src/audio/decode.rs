//! Audio decode thread: packets → frames → interleaved `f32` → ring buffer.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use crossbeam_channel::Receiver;
use ffmpeg_next::{
    self as ffmpeg, ChannelLayout,
    format::{Sample, sample::Type as SampleLayout},
    software::resampling,
    util::frame,
};
use log::{debug, warn};

use crate::audio::clock::{Anchor, AudioShared};
use crate::audio::track::Source;
use crate::audio::{Change, Sink};
use crate::control::Control;
use crate::packets::{Message, PacketRx};

/// How long to wait for the sound card when the ring buffer is full.
const RING_WAIT: Duration = Duration::from_millis(10);
/// PTS jumps smaller than this are rounding noise, not gaps.
const ANCHOR_SLACK: f64 = 0.002;

/// Input format of the resampler; it is rebuilt when this changes.
type SourceFormat = (Sample, u64, u16, u32);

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
    /// PTS following the last sample decoded.
    next_pts: Option<f64>,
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
            next_pts: None,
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
                Message::Seek(position) => {
                    for change in self.changes.try_iter() {
                        match change {
                            Change::Card(sink) => self.sink = sink,
                            Change::Source(source) => self.source = source,
                            Change::Stop => return,
                        }
                    }
                    self.source.decoder.flush();
                    resampler = None;
                    self.generation = generation;
                    self.target = Some(position);
                    self.next_pts = None;
                    self.sink.shared.begin(generation);
                }
                Message::End => self.drain(&mut resampler),
            }
        }
    }

    /// End of file: gets everything out of the decoder and the resampler.
    fn drain(&mut self, resampler: &mut Option<Resampler>) {
        debug!("audio: draining decoder");
        if let Err(e) = self.source.decoder.send_eof() {
            warn!("audio: cannot flush decoder: {e}");
        }
        if !self.receive(resampler) || !self.flush(resampler) {
            return;
        }
        if let Some(target) = self.target.take() {
            self.anchor(target); // no sound at all from there on
        }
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
        // Some files do not say which speaker each channel is for: assume the
        // usual layout for that number of channels. Set it on the frame too,
        // since swresample rejects frames that differ from its configuration.
        let layout = input.channel_layout();
        if layout.bits() == 0 {
            input.set_channel_layout(ChannelLayout::default(layout.channels()));
        }
        let source = source_format(input);
        if slot.as_ref().is_none_or(|r| r.source != source) {
            if !self.flush(slot) {
                return false;
            }
            match Resampler::new(source, input.channel_layout(), &self.sink.shared) {
                Ok(r) => *slot = Some(r),
                Err(e) => {
                    warn!("audio: cannot convert {source:?}: {e}");
                    return true;
                }
            }
        }
        let Some(resampler) = slot else { return true };

        // Samples still inside the resampler come out before this frame's.
        let pending = resampler.context.delay().map_or(0, |d| d.output);
        let rate = self.sink.shared.format.rate;
        let pts = input
            .timestamp()
            .map(|ts| self.source.timeline.seconds(ts) - pending as f64 / f64::from(rate));

        // Fresh output each time: `swr` fills at most the frame's capacity and
        // keeps the rest, so a too small buffer would let its backlog grow.
        let capacity = input.samples() as u64 * u64::from(rate) / u64::from(input.rate().max(1));
        let mut output = resampler.output_frame(capacity as usize + 256);
        if let Err(e) = resampler.context.run(input, &mut output) {
            warn!("audio: conversion failed: {e}");
            return true;
        }
        self.output(&output, pts)
    }

    /// Gets the last samples out of the resampler.
    fn flush(&mut self, slot: &mut Option<Resampler>) -> bool {
        let Some(mut resampler) = slot.take() else {
            return true;
        };
        loop {
            let mut output = resampler.output_frame(4096);
            match resampler.context.flush(&mut output) {
                Ok(_) if output.samples() == 0 => return true,
                Ok(_) => {
                    if !self.output(&output, None) {
                        return false;
                    }
                }
                Err(e) => {
                    debug!("audio: resampler flush: {e}");
                    return true;
                }
            }
        }
    }

    /// Records that the next sample pushed has presentation time `pts`,
    /// unless that is what continuity already implies.
    fn anchor(&self, pts: f64) {
        let frame = self.sink.shared.written.load(Ordering::Relaxed);
        let expected =
            self.sink.shared.last_anchor().map(|a| {
                a.pts + (frame - a.frame) as f64 / f64::from(self.sink.shared.format.rate)
            });
        if expected.is_none_or(|e| (e - pts).abs() > ANCHOR_SLACK) {
            debug!("audio: anchor at frame {frame}: pts {pts:.3}, expected {expected:?}");
            self.sink.shared.push_anchor(Anchor { frame, pts });
        }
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

    /// Writes to the ring buffer, waiting for room. `false` means that a seek
    /// or a stop made this work useless.
    fn push(&mut self, mut samples: &[f32]) -> bool {
        let channels = usize::from(self.sink.shared.format.channels).max(1);
        while !samples.is_empty() {
            if self.control.is_stale(self.generation) {
                return false;
            }
            let free = self.sink.samples.slots();
            let n = (free - free % channels).min(samples.len());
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

fn source_format(frame: &frame::Audio) -> SourceFormat {
    let layout = frame.channel_layout();
    (
        frame.format(),
        layout.bits(),
        layout.channels() as u16,
        frame.rate(),
    )
}

struct Resampler {
    source: SourceFormat,
    context: resampling::Context,
}

impl Resampler {
    fn new(
        source: SourceFormat,
        layout: ChannelLayout,
        shared: &AudioShared,
    ) -> Result<Self, ffmpeg::Error> {
        let (format, _, _, rate) = source;
        let context = resampling::Context::get(
            format,
            layout,
            rate,
            Sample::F32(SampleLayout::Packed),
            ChannelLayout::default(i32::from(shared.format.channels)),
            shared.format.rate,
        )?;
        debug!("audio: resampling {source:?} -> {:?}", shared.format);
        Ok(Self { source, context })
    }

    fn output_frame(&self, samples: usize) -> frame::Audio {
        let out = self.context.output();
        frame::Audio::new(out.format, samples, out.channel_layout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::DeviceFormat;
    use crate::packets::{self, QueuedBytes};
    use crate::timeline::Timeline;
    use ffmpeg_next::{Packet, codec, media};
    use std::path::Path;
    use std::process::Command;

    /// Decodes the audio of `path` to `format`, without any sound card.
    /// Returns the interleaved samples and the first anchor.
    fn decode_all(path: &Path, format: DeviceFormat) -> (Vec<f32>, Anchor) {
        ffmpeg::init().unwrap();
        let mut input = ffmpeg::format::input(path).unwrap();
        let stream = input.streams().best(media::Type::Audio).unwrap();
        let index = stream.index();
        let timeline = Timeline::new(stream.time_base(), 0.0, stream.avg_frame_rate());
        let decoder = codec::Context::from_parameters(stream.parameters())
            .unwrap()
            .decoder()
            .audio()
            .unwrap();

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
            Source { decoder, timeline },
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
        assert_eq!(anchor, Anchor { frame: 0, pts: 0.0 });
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
