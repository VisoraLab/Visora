//! Audio decode thread: packets → frames → interleaved `f32` → ring buffer.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use ffmpeg_next::{
    self as ffmpeg, ChannelLayout,
    codec::decoder,
    format::{Sample, sample::Type as SampleLayout},
    software::resampling,
    util::frame,
};
use log::{debug, warn};
use rtrb::Producer;

use crate::audio::clock::{Anchor, AudioShared};
use crate::packets::PacketRx;
use crate::timeline::Timeline;

/// How long to wait for the sound card when the ring buffer is full.
const RING_WAIT: Duration = Duration::from_millis(10);
/// PTS jumps smaller than this are rounding noise, not gaps.
const ANCHOR_SLACK: f64 = 0.002;

/// Input format of the resampler; it is rebuilt when this changes.
type SourceFormat = (Sample, u64, u16, u32);

pub(crate) struct AudioDecoder {
    pub decoder: decoder::Audio,
    pub timeline: Timeline,
    pub samples: Producer<f32>,
    pub shared: Arc<AudioShared>,
    pub stop: Arc<AtomicBool>,
}

impl AudioDecoder {
    /// Decodes until the packet queue closes, then drains the decoder and
    /// the resampler.
    pub(crate) fn run(mut self, packets: PacketRx) {
        let mut resampler = None;
        for packet in packets {
            if let Err(e) = self.decoder.send_packet(&packet) {
                warn!("audio: decoder rejected a packet: {e}");
            }
            if !self.receive(&mut resampler) {
                return;
            }
        }
        debug!("audio: draining decoder");
        if let Err(e) = self.decoder.send_eof() {
            warn!("audio: cannot flush decoder: {e}");
        }
        if self.receive(&mut resampler) {
            self.flush(&mut resampler);
        }
        self.shared.decoder_done.store(true, Ordering::Release);
        debug!(
            "audio: done, {} frames",
            self.shared.written.load(Ordering::Relaxed)
        );
    }

    /// Pulls every frame the decoder has ready. `false` means: stop now.
    fn receive(&mut self, resampler: &mut Option<Resampler>) -> bool {
        let mut decoded = frame::Audio::empty();
        loop {
            match self.decoder.receive_frame(&mut decoded) {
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
            match Resampler::new(source, input.channel_layout(), &self.shared) {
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
        let rate = self.shared.format.rate;
        if let Some(ts) = input.timestamp() {
            self.anchor(self.timeline.seconds(ts) - pending as f64 / f64::from(rate));
        }

        // Fresh output each time: `swr` fills at most the frame's capacity and
        // keeps the rest, so a too small buffer would let its backlog grow.
        let capacity = input.samples() as u64 * u64::from(rate) / u64::from(input.rate().max(1));
        let mut output = resampler.output_frame(capacity as usize + 256);
        if let Err(e) = resampler.context.run(input, &mut output) {
            warn!("audio: conversion failed: {e}");
            return true;
        }
        self.push(&output)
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
                    if !self.push(&output) {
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
        let frame = self.shared.written.load(Ordering::Relaxed);
        let expected = self
            .shared
            .last_anchor()
            .map(|a| a.pts + (frame - a.frame) as f64 / f64::from(self.shared.format.rate));
        if expected.is_none_or(|e| (e - pts).abs() > ANCHOR_SLACK) {
            debug!("audio: anchor at frame {frame}: pts {pts:.3}, expected {expected:?}");
            self.shared.push_anchor(Anchor { frame, pts });
        }
    }

    /// Writes to the ring buffer, waiting for room. `false` means: stop now.
    fn push(&mut self, output: &frame::Audio) -> bool {
        let channels = usize::from(self.shared.format.channels).max(1);
        if output.samples() == 0 {
            return true;
        }
        let mut rest: &[f32] = output.plane(0);
        while !rest.is_empty() {
            if self.stop.load(Ordering::Relaxed) {
                return false;
            }
            let free = self.samples.slots();
            let n = (free - free % channels).min(rest.len());
            if n == 0 || self.samples.push_entire_slice(&rest[..n]).is_err() {
                thread::sleep(RING_WAIT);
                continue;
            }
            self.shared
                .written
                .fetch_add((n / channels) as u64, Ordering::Release);
            rest = &rest[n..];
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
                Ok(()) if packet.stream() == index => tx.send(packet).ok().unwrap(),
                Ok(()) => {}
                Err(_) => break,
            }
        }
        drop(tx);

        let shared = AudioShared::new(format);
        // Large enough for the whole file: nothing reads it meanwhile.
        let (samples, mut ring) = rtrb::RingBuffer::new(4_000_000);
        AudioDecoder {
            decoder,
            timeline,
            samples,
            shared: shared.clone(),
            stop: Arc::default(),
        }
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
