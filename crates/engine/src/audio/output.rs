//! Sound card output through `cpal`.
//!
//! The `cpal` stream lives in its own thread: it is not `Send` on every
//! platform, and keeping it out of `Player` leaves `Player` free to move.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use cpal::ErrorKind;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender, bounded};
use log::{debug, info, warn};
use rtrb::Consumer;

use crate::audio::clock::{AudioShared, Snapshot, heard_frames};
use crate::audio::dynamics::{Limiter, NightMode};
use crate::audio::equalizer::Processor;
use crate::audio::stereo::{Mix, StereoMode};
use crate::audio::{self, Card, DeviceFormat, Sink};
use crate::control::Control;

/// Opens the default sound card and starts it, silent until sound is pushed.
pub(crate) fn open_default(control: &Arc<Control>) -> Result<Card, String> {
    let mut output = Output::open()?;
    let shared = AudioShared::new(output.format, control.clone());
    let (samples, consumer) = audio::ring(output.format);
    output.start(consumer, shared.clone())?;
    info!("audio output: {:?}", output.format);
    Ok(Card {
        sink: Sink { samples, shared },
        guard: Box::new(output),
    })
}

/// What the output thread needs to start playing.
struct Setup {
    samples: Consumer<f32>,
    shared: Arc<AudioShared>,
}

/// The default sound card, opened. Dropping it stops playback.
struct Output {
    format: DeviceFormat,
    setup: Option<Sender<Setup>>,
    started: Receiver<Result<(), String>>,
    /// Dropped to stop the thread.
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Output {
    /// Opens the default output device and reads its native format. Nothing
    /// plays until [`start`](Self::start).
    fn open() -> Result<Self, String> {
        let (format_tx, format_rx) = bounded(1);
        let (setup_tx, setup_rx) = bounded::<Setup>(1);
        let (started_tx, started_rx) = bounded(1);
        let (stop_tx, stop_rx) = bounded::<()>(0);

        let thread = thread::Builder::new()
            .name("audio-out".into())
            .spawn(move || run(format_tx, setup_rx, started_tx, stop_rx))
            .map_err(|e| format!("cannot spawn the audio thread: {e}"))?;

        let format = format_rx
            .recv()
            .map_err(|_| "the audio thread died".to_owned())??;
        Ok(Self {
            format,
            setup: Some(setup_tx),
            started: started_rx,
            stop: Some(stop_tx),
            thread: Some(thread),
        })
    }

    /// Starts playing `samples` (interleaved, in [`format`](Self::format)).
    fn start(&mut self, samples: Consumer<f32>, shared: Arc<AudioShared>) -> Result<(), String> {
        let setup = self.setup.take().ok_or("already started")?;
        setup
            .send(Setup { samples, shared })
            .map_err(|_| "the audio thread died".to_owned())?;
        self.started
            .recv()
            .map_err(|_| "the audio thread died".to_owned())?
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.setup = None;
        self.stop = None;
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("audio output thread panicked");
        }
    }
}

/// Body of the output thread: owns the `cpal` stream.
fn run(
    format_tx: Sender<Result<DeviceFormat, String>>,
    setup: Receiver<Setup>,
    started: Sender<Result<(), String>>,
    stop: Receiver<()>,
) {
    let opened = (|| {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("no output device")?;
        let config = device
            .default_output_config()
            .map_err(|e| format!("no output format: {e}"))?;
        debug!("audio device default config: {config:?}");
        Ok((device, config))
    })();
    let (device, config) = match opened {
        Ok(ok) => ok,
        Err(e) => {
            let _ = format_tx.send(Err(e));
            return;
        }
    };
    let format = DeviceFormat {
        rate: config.sample_rate(),
        channels: config.channels(),
    };
    let _ = format_tx.send(Ok(format));

    let Ok(setup) = setup.recv() else { return };
    let stream_config = cpal::StreamConfig {
        channels: format.channels,
        sample_rate: format.rate,
        buffer_size: cpal::BufferSize::Default,
    };
    let failure = setup.shared.clone();
    // A failing stream reports at every turn of cpal's loop, hundreds of times
    // a second: only a new kind of error is worth a warning.
    let mut last_error: Option<ErrorKind> = None;
    let mut callback = Callback::new(setup.samples, setup.shared);
    let built = device
        .build_output_stream::<f32, _, _>(
            stream_config,
            move |data, info| {
                let at = Instant::now();
                let ts = info.timestamp();
                callback.fill(data, at, ts.playback.duration_since(ts.callback));
            },
            move |e| {
                // Only silence is played: nothing can be heard of it.
                let is_paused = failure.hold.load(Ordering::Acquire);
                if e.kind() == ErrorKind::Xrun && is_paused {
                    debug!("audio device, while paused: {e}");
                    return;
                }
                if last_error == Some(e.kind()) {
                    debug!("audio device, again: {e}");
                } else {
                    warn!("audio device: {e}");
                    last_error = Some(e.kind());
                }
                // The others are transient, or handled by cpal itself.
                if matches!(
                    e.kind(),
                    ErrorKind::DeviceNotAvailable
                        | ErrorKind::StreamInvalidated
                        | ErrorKind::HostUnavailable
                ) {
                    failure.failed.store(true, Ordering::Release);
                }
            },
            None,
        )
        .and_then(|stream| stream.play().map(|()| stream));
    let _stream = match built {
        Ok(stream) => {
            let _ = started.send(Ok(()));
            stream
        }
        Err(e) => {
            let _ = started.send(Err(format!("cannot start the audio stream: {e}")));
            return;
        }
    };
    // Sleep until the player drops its end; the stream stops with this thread.
    let _ = stop.recv();
}

/// The realtime side: called by the sound card every few milliseconds.
///
/// Must never allocate, block or do I/O, or the sound glitches.
struct Callback {
    samples: Consumer<f32>,
    shared: Arc<AudioShared>,
    channels: usize,
    /// Generation being played.
    generation: u64,
    /// Frames taken out of the ring buffer so far.
    consumed: u64,
    /// Number of the next frame to play. Ahead of `consumed` when silence
    /// after the end of the sound was counted.
    played: u64,
    /// Last snapshot made, published or not.
    last: Snapshot,
    /// Gain at the end of the previous buffer.
    gain: f32,
    /// The same for the stereo mode.
    mix: Mix,
    night_mode: NightMode,
    equalizer: Processor,
    limiter: Limiter,
}

impl Callback {
    fn new(samples: Consumer<f32>, shared: Arc<AudioShared>) -> Self {
        let channels = usize::from(shared.format.channels).max(1);
        let rate = shared.format.rate;
        Self {
            samples,
            night_mode: NightMode::new(rate, channels),
            equalizer: Processor::new(rate, channels),
            limiter: Limiter::new(rate, channels),
            gain: shared.control.gain.get(),
            mix: shared.control.stereo.get().mix(),
            shared,
            channels,
            generation: 0,
            consumed: 0,
            played: 0,
            last: Snapshot::default(),
        }
    }

    fn fill(&mut self, out: &mut [f32], at: Instant, latency: std::time::Duration) {
        self.shared.callbacks.fetch_add(1, Ordering::Relaxed);
        let ready = self.shared.ready.load(Ordering::Acquire);
        if self.shared.hold.load(Ordering::Acquire) || self.shared.control.is_stale(ready) {
            out.fill(0.0); // paused, or waiting for the sound of a new position
        } else {
            if ready != self.generation {
                self.follow_seek(ready, at, latency);
            }
            self.play(out, at, latency);
        }
        self.apply_mix(out);
        let control = &self.shared.control;
        (self.night_mode).apply(control.night_mode.load(Ordering::Relaxed), out);
        self.equalizer.apply(&control.equalizer, out);
        self.apply_gain(out);
        let is_louder =
            self.gain > 1.0 || self.equalizer.is_active() || self.night_mode.is_active();
        self.limiter.apply(is_louder, out);
        // If the clock is being read right now, skip. Published again even
        // when nothing changed, so a skipped update is never lost for good.
        if let Ok(mut snapshot) = self.shared.snapshot.try_lock() {
            *snapshot = self.last;
        }
    }

    /// Moves to the wanted stereo mode over the buffer, for the same reason as
    /// the gain.
    fn apply_mix(&mut self, out: &mut [f32]) {
        let target = self.shared.control.stereo.get().mix();
        let nothing = StereoMode::Stereo.mix();
        if self.channels < 2 || self.mix == nothing && target == nothing {
            return;
        }
        let frames = (out.len() / self.channels).max(1) as f32;
        for (i, frame) in out.chunks_exact_mut(self.channels).enumerate() {
            let done = (i + 1) as f32 / frames;
            let (left, right) = (frame[0], frame[1]);
            for (speaker, sample) in frame.iter_mut().take(2).enumerate() {
                let part = |channel: usize| {
                    let (from, to) = (self.mix[speaker][channel], target[speaker][channel]);
                    from + (to - from) * done
                };
                *sample = left * part(0) + right * part(1);
            }
        }
        self.mix = target;
    }

    /// Moves to the wanted gain over the buffer: jumping there would click.
    fn apply_gain(&mut self, out: &mut [f32]) {
        let target = self.shared.control.gain.get();
        if self.gain == 1.0 && target == 1.0 {
            return;
        }
        let frames = (out.len() / self.channels).max(1) as f32;
        let step = (target - self.gain) / frames;
        for (i, frame) in out.chunks_mut(self.channels).enumerate() {
            let gain = self.gain + step * (i + 1) as f32;
            frame.iter_mut().for_each(|sample| *sample *= gain);
        }
        self.gain = target;
    }

    /// Throws away the sound of the previous generation.
    fn follow_seek(&mut self, generation: u64, at: Instant, latency: std::time::Duration) {
        let start = self.shared.start.load(Ordering::Acquire);
        let obsolete = (start - self.consumed) as usize * self.channels;
        if let Ok(chunk) = self.samples.read_chunk(obsolete) {
            chunk.commit_all();
        }
        self.consumed = start;
        self.played = start;
        self.generation = generation;
        self.last = Snapshot {
            generation,
            frames_before: start,
            frames: 0,
            at: Some(at),
            latency,
            floor: start as f64,
        };
    }

    fn play(&mut self, out: &mut [f32], at: Instant, latency: std::time::Duration) {
        // Read before `slots`: if the decoder is done, all its samples are
        // then visible, and what is missing is really the end.
        let done = self.shared.decoder_done.load(Ordering::Acquire);
        // Whole frames only, to keep channels aligned.
        let available = self.samples.slots().min(out.len());
        let n = available - available % self.channels;
        if let Ok(chunk) = self.samples.read_chunk(n) {
            let (a, b) = chunk.as_slices();
            out[..a.len()].copy_from_slice(a);
            out[a.len()..n].copy_from_slice(b);
            chunk.commit_all();
        }
        out[n..].fill(0.0); // underrun, or after the end: silence
        self.consumed += (n / self.channels) as u64;

        let counted = if done { out.len() } else { n };
        let frames = (counted / self.channels) as u64;
        if frames > 0 {
            self.last = Snapshot {
                generation: self.generation,
                frames_before: self.played,
                frames,
                at: Some(at),
                latency,
                floor: heard_frames(&self.last, self.shared.format.rate, at),
            };
        }
        self.played += frames;
    }
}

/// A simulated sound card, to test playback in real time without sound.
#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    /// High, but less than that of Bluetooth headphones.
    pub(crate) const LATENCY: Duration = Duration::from_millis(150);
    const PERIOD: Duration = Duration::from_millis(10);
    const FORMAT: DeviceFormat = DeviceFormat {
        rate: 48_000,
        channels: 1,
    };

    /// What the test and the simulated card share.
    #[derive(Default)]
    pub(crate) struct Room {
        /// Everything played, one entry per 10 ms: the loudest sample.
        pub peaks: Mutex<Vec<f32>>,
        /// Set to unplug the card. Reset when it happens.
        pub unplug: AtomicBool,
        /// No card can be opened.
        pub empty: AtomicBool,
    }

    struct Guard(Arc<AtomicBool>, Option<JoinHandle<()>>);

    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
            self.1.take().map(JoinHandle::join);
        }
    }

    pub(crate) fn open(room: &Arc<Room>, control: &Arc<Control>) -> Result<Card, String> {
        if room.empty.load(Ordering::Relaxed) {
            return Err("no card in the room".into());
        }
        let shared = AudioShared::new(FORMAT, control.clone());
        let (samples, consumer) = audio::ring(FORMAT);
        let mut callback = Callback::new(consumer, shared.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let (room, stopped, failure) = (room.clone(), stop.clone(), shared.clone());
        let thread = thread::spawn(move || {
            let mut at = Instant::now();
            let mut out = [0.0; 480];
            while !stopped.load(Ordering::Relaxed) {
                if room.unplug.swap(false, Ordering::Relaxed) {
                    failure.failed.store(true, Ordering::Release);
                    return;
                }
                callback.fill(&mut out, at, LATENCY);
                let peak = out.iter().fold(0f32, |m, s| m.max(s.abs()));
                room.peaks.lock().unwrap().push(peak);
                at += PERIOD;
                thread::sleep(at.saturating_duration_since(Instant::now()));
            }
        });
        Ok(Card {
            sink: Sink { samples, shared },
            guard: Box::new(Guard(stop, Some(thread))),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn fills_with_silence_on_underrun() {
        let format = DeviceFormat {
            rate: 48_000,
            channels: 2,
        };
        let shared = AudioShared::new(format, Arc::default());
        let (mut tx, rx) = rtrb::RingBuffer::new(16);
        tx.push_entire_slice(&[1.0, 2.0, 3.0, 4.0]).unwrap();
        let mut callback = Callback::new(rx, shared.clone());

        let mut out = [9.0; 8];
        callback.fill(&mut out, Instant::now(), Duration::from_millis(5));
        assert_eq!(out, [1.0, 2.0, 3.0, 4.0, 0.0, 0.0, 0.0, 0.0]);
        let snapshot = *shared.snapshot.lock().unwrap();
        assert_eq!((snapshot.frames_before, snapshot.frames), (0, 2));

        callback.fill(&mut out, Instant::now(), Duration::ZERO);
        assert_eq!(out, [0.0; 8]);
    }

    /// Simulates a card with 10 ms callbacks and 30 ms of latency.
    #[test]
    fn clock_survives_silence() {
        const MS: Duration = Duration::from_millis(1);
        let format = DeviceFormat {
            rate: 48_000,
            channels: 1,
        };
        let shared = AudioShared::new(format, Arc::default());
        let (mut tx, rx) = rtrb::RingBuffer::new(4800);
        let mut callback = Callback::new(rx, shared.clone());
        let mut out = [0.0; 480];
        let t = Instant::now();
        let mut heard = Vec::new();
        for i in 0..20u32 {
            // Sound for 0-20 ms, a gap, sound again at 100-110 ms, then the end.
            if i == 0 || i == 1 || i == 10 {
                tx.push_entire_slice(&[0.5; 480]).unwrap();
            }
            let at = t + i * 10 * MS;
            callback.fill(&mut out, at, 30 * MS);
            heard.push(heard_frames(
                &shared.snapshot.lock().unwrap(),
                48_000,
                at + 5 * MS,
            ));
        }
        assert!(heard.is_sorted(), "the clock went back: {heard:?}");
        assert_eq!(heard[9], 960.0, "the first 20 ms were heard before the gap");
        assert_eq!(heard[10], 960.0, "the new sound is not heard yet");
        assert_eq!(heard[19], 1440.0, "the end is reached during silence");
    }

    #[test]
    fn seek_discards_old_sound_and_end_keeps_the_clock_going() {
        const MS: Duration = Duration::from_millis(1);
        let format = DeviceFormat {
            rate: 1000,
            channels: 1,
        };
        let shared = AudioShared::new(format, Arc::default());
        let (mut tx, rx) = rtrb::RingBuffer::new(100);
        let mut callback = Callback::new(rx, shared.clone());
        let mut push = |value: f32, n: usize| {
            tx.push_entire_slice(&vec![value; n]).unwrap();
            shared.written.fetch_add(n as u64, Ordering::Release);
        };
        let mut out = [9.0; 10];
        let t = Instant::now();

        push(1.0, 30);
        callback.fill(&mut out, t, Duration::ZERO);
        assert_eq!(out, [1.0; 10]);

        // The player seeks; the decoder has not followed yet.
        let generation = shared.control.next_generation();
        callback.fill(&mut out, t + 10 * MS, Duration::ZERO);
        assert_eq!(out, [0.0; 10], "the old position is silent at once");

        shared.begin(generation);
        push(2.0, 5);
        shared.decoder_done.store(true, Ordering::Release);
        callback.fill(&mut out, t + 20 * MS, Duration::ZERO);
        assert_eq!(out[..5], [2.0; 5], "none of the 20 old samples left");
        assert_eq!(out[5..], [0.0; 5]);
        callback.fill(&mut out, t + 30 * MS, Duration::ZERO);

        // Frames 30 to 34 were sound; the clock went on with silence.
        let snapshot = *shared.snapshot.lock().unwrap();
        assert_eq!(snapshot.generation, generation);
        assert_eq!((snapshot.frames_before, snapshot.frames), (40, 10));

        // Seeking again from there works, although more frames were counted
        // than pushed.
        let generation = shared.control.next_generation();
        shared.begin(generation);
        push(3.0, 10);
        callback.fill(&mut out, t + 40 * MS, Duration::ZERO);
        assert_eq!(out, [3.0; 10]);
    }

    #[test]
    fn stereo_modes_change_without_a_jump() {
        let format = DeviceFormat {
            rate: 1000,
            channels: 3,
        };
        let shared = AudioShared::new(format, Arc::default());
        let (mut tx, rx) = rtrb::RingBuffer::new(100);
        let mut callback = Callback::new(rx, shared.clone());
        let mut play = || {
            tx.push_entire_slice(&[1.0, 0.0, 0.7].repeat(4)).unwrap();
            let mut out = [9.0; 12];
            callback.fill(&mut out, Instant::now(), Duration::ZERO);
            out.as_chunks::<3>().0.to_vec()
        };
        assert_eq!(play(), [[1.0, 0.0, 0.7]; 4]);
        shared.control.stereo.set(StereoMode::Swapped);
        let changing = [
            [0.75, 0.25, 0.7],
            [0.5, 0.5, 0.7],
            [0.25, 0.75, 0.7],
            [0.0, 1.0, 0.7],
        ];
        assert_eq!(play(), changing);
        assert_eq!(play(), [[0.0, 1.0, 0.7]; 4]);
        shared.control.stereo.set(StereoMode::Mono);
        play();
        assert_eq!(play(), [[0.5, 0.5, 0.7]; 4]);
    }

    #[test]
    fn hold_is_silent_and_loses_nothing() {
        let format = DeviceFormat {
            rate: 1000,
            channels: 1,
        };
        let shared = AudioShared::new(format, Arc::default());
        let (mut tx, rx) = rtrb::RingBuffer::new(100);
        let mut callback = Callback::new(rx, shared.clone());
        tx.push_entire_slice(&[1.0; 10]).unwrap();
        let mut out = [9.0; 10];
        shared.hold.store(true, Ordering::Release);
        callback.fill(&mut out, Instant::now(), Duration::ZERO);
        assert_eq!(out, [0.0; 10]);
        shared.hold.store(false, Ordering::Release);
        callback.fill(&mut out, Instant::now(), Duration::ZERO);
        assert_eq!(out, [1.0; 10]);
    }
}
