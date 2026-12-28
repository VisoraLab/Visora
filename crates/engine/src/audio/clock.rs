//! The audio master clock.
//!
//! The sound card consumes samples at its own pace. The device callback
//! publishes a [`Snapshot`] of how many frames it has handed out and when
//! they will be heard; the decoder publishes [`Anchor`]s telling which PTS a
//! given frame number has. Together they give the PTS being heard right now.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::audio::DeviceFormat;
use crate::clock::{Clock, RECHECK};
use crate::control::Control;
use crate::pace::{Direction, Pace};

/// Published by the device callback.
///
/// Describes the last callback that handed out decoded frames. Callbacks that
/// only output silence publish it unchanged: the frames handed out
/// earlier are still on their way to the speakers, on the same schedule.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Snapshot {
    /// Generation of the sound being played (see `Control`).
    pub generation: u64,
    /// Decoded frames handed to the card before this callback.
    pub frames_before: u64,
    /// Decoded frames handed over by this callback. The rest of the buffer
    /// was filled with silence (underrun).
    pub frames: u64,
    /// When the callback ran.
    pub at: Option<Instant>,
    /// Delay between the callback and the moment its first sample is heard.
    pub latency: Duration,
    /// Frames already heard when the callback ran. The clock never goes back
    /// below it, e.g. when sound resumes after an underrun.
    pub floor: f64,
}

/// "Frame number `frame` has presentation time `pts`, and the frames after it
/// play `speed` seconds of media per second."
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Anchor {
    pub frame: u64,
    pub pts: f64,
    pub speed: f64,
}

/// State shared by the decoder thread, the device callback and the clock.
#[derive(Debug)]
pub(crate) struct AudioShared {
    pub format: DeviceFormat,
    pub control: Arc<Control>,
    /// Set by the player: play silence and do not advance.
    pub hold: AtomicBool,
    /// Generation of the samples now being pushed. While it is not the
    /// current one, the callback plays silence.
    pub ready: AtomicU64,
    /// Number of the first frame of that generation. The callback throws away
    /// everything before it.
    pub start: AtomicU64,
    /// Set by the output when the card is gone.
    pub failed: AtomicBool,
    /// Incremented by every callback: shows that the card is alive.
    pub callbacks: AtomicU64,
    /// Written by the callback with `try_lock` only: it must never block.
    pub snapshot: Mutex<Snapshot>,
    /// Written by the decoder; pruned by the clock.
    anchors: Mutex<VecDeque<Anchor>>,
    /// Bits of the speed wanted by the player, which the decoder follows
    /// between two blocks of sound, without a seek.
    speed: AtomicU64,
    /// Total frames pushed into the ring buffer by the decoder.
    pub written: AtomicU64,
    /// The decoder has pushed its last frame of this generation. From then
    /// on silence counts as sound, so that the clock keeps going for a video
    /// longer than its audio.
    pub decoder_done: AtomicBool,
    pub tap: Tap,
}

/// The last seconds given to the sound card, in mono, to draw them. Longer
/// than what waits to be heard.
#[derive(Debug)]
pub(crate) struct Tap(Box<[AtomicU32]>);

impl Tap {
    const SECONDS: usize = 2;

    fn new(rate: u32) -> Self {
        let len = (rate as usize * Self::SECONDS).max(1);
        Self((0..len).map(|_| AtomicU32::new(0)).collect())
    }

    fn slot(&self, frame: u64) -> &AtomicU32 {
        &self.0[(frame % self.0.len() as u64) as usize]
    }

    pub(crate) fn set(&self, frame: u64, sample: f32) {
        self.slot(frame).store(sample.to_bits(), Ordering::Relaxed);
    }

    fn get(&self, frame: u64) -> f32 {
        f32::from_bits(self.slot(frame).load(Ordering::Relaxed))
    }
}

impl AudioShared {
    pub(crate) fn new(format: DeviceFormat, control: Arc<Control>) -> Arc<Self> {
        Arc::new(Self {
            tap: Tap::new(format.rate),
            format,
            control,
            hold: AtomicBool::new(false),
            ready: AtomicU64::new(0),
            start: AtomicU64::new(0),
            failed: AtomicBool::new(false),
            callbacks: AtomicU64::new(0),
            snapshot: Mutex::default(),
            anchors: Mutex::default(),
            speed: AtomicU64::new(1.0_f64.to_bits()),
            written: AtomicU64::new(0),
            decoder_done: AtomicBool::new(false),
        })
    }

    /// Called by the decoder: the frames pushed from now on belong to
    /// `generation`, and those already in the ring buffer are obsolete.
    pub(crate) fn begin(&self, generation: u64) {
        self.anchors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.decoder_done.store(false, Ordering::Release);
        self.start
            .store(self.written.load(Ordering::Relaxed), Ordering::Release);
        // Last: tells the callback that the rest is up to date.
        self.ready.store(generation, Ordering::Release);
    }

    pub(crate) fn speed(&self) -> f64 {
        f64::from_bits(self.speed.load(Ordering::Acquire))
    }

    fn set_speed(&self, speed: f64) {
        self.speed.store(speed.to_bits(), Ordering::Release);
    }

    pub(crate) fn push_anchor(&self, anchor: Anchor) {
        self.anchors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(anchor);
    }

    pub(crate) fn last_anchor(&self) -> Option<Anchor> {
        self.anchors
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .back()
            .copied()
    }

    fn snapshot(&self) -> Snapshot {
        *self.snapshot.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Number of decoded frames heard at `now`, fractional.
///
/// Extrapolates from the last callback, so the clock advances smoothly
/// between callbacks. Never goes past the last decoded frame handed out:
/// during an underrun the clock stops instead of counting silence.
pub(crate) fn heard_frames(s: &Snapshot, rate: u32, now: Instant) -> f64 {
    let Some(at) = s.at else { return 0.0 };
    // The first frame of this callback is heard at `at + latency`.
    let since_callback = now.saturating_duration_since(at).as_secs_f64();
    let frames =
        s.frames_before as f64 + (since_callback - s.latency.as_secs_f64()) * f64::from(rate);
    frames.clamp(s.floor, (s.frames_before + s.frames) as f64)
}

impl Anchor {
    /// PTS of frame number `frame`, if nothing changes after this anchor.
    pub(crate) fn pts_at(&self, frame: f64, rate: u32, direction: Direction) -> f64 {
        let seconds = (frame - self.frame as f64) / f64::from(rate) * self.speed;
        self.pts + direction.progress(seconds)
    }
}

/// The last anchor at or before frame number `frame`.
fn anchor_at(anchors: &VecDeque<Anchor>, frame: f64) -> Option<Anchor> {
    (anchors.iter().rev())
        .find(|a| a.frame as f64 <= frame)
        .or(anchors.front())
        .copied()
}

/// Master clock driven by the sound card.
#[derive(Debug, Clone)]
pub(crate) struct AudioClock {
    shared: Arc<AudioShared>,
    generation: u64,
    /// Where this generation starts: the position until sound is heard.
    start: f64,
    /// The speed is that of the sound being heard, from its anchors: the one
    /// asked for comes once what is ready for the card is played.
    direction: Direction,
}

impl AudioClock {
    pub(crate) fn new(shared: Arc<AudioShared>, generation: u64, start: f64, pace: Pace) -> Self {
        shared.set_speed(pace.speed);
        Self {
            shared,
            generation,
            start,
            direction: pace.direction,
        }
    }

    /// Follows a seek to `start`.
    pub(crate) fn seek(&mut self, generation: u64, start: f64, pace: Pace) {
        self.generation = generation;
        self.start = start;
        self.direction = pace.direction;
        self.shared.set_speed(pace.speed);
    }

    /// The decoder plays at this speed from its next block of sound on.
    pub(crate) fn set_speed(&self, speed: f64) {
        self.shared.set_speed(speed);
    }

    /// The anchor of what is heard at `now`, and how far past it that is.
    /// `None` until the card follows the seek and the decoder anchors.
    fn heard_anchor(&self, now: Instant) -> Option<(Anchor, f64)> {
        let snapshot = self.shared.snapshot();
        if snapshot.generation != self.generation {
            return None; // the card has not followed the seek yet
        }
        let heard = heard_frames(&snapshot, self.shared.format.rate, now);
        let mut anchors = self
            .shared
            .anchors
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Forget anchors that are entirely in the past.
        while anchors.len() > 1 && anchors[1].frame as f64 <= heard {
            anchors.pop_front();
        }
        Some((anchor_at(&anchors, heard)?, heard))
    }

    pub(crate) fn set_running(&self, running: bool) {
        self.shared.hold.store(!running, Ordering::Release);
    }

    /// Everything given to the card so far has been heard: the clock is
    /// stopped until it gets more.
    pub(crate) fn is_stalled(&self, now: Instant) -> bool {
        let snapshot = self.shared.snapshot();
        snapshot.generation != self.generation
            || heard_frames(&snapshot, self.shared.format.rate, now)
                >= (snapshot.frames_before + snapshot.frames) as f64
    }

    pub(crate) fn shared(&self) -> &AudioShared {
        &self.shared
    }

    /// The sound just heard, in mono: `count` frames up to now. Silence where
    /// there is none.
    pub(crate) fn heard(&self, now: Instant, count: usize) -> Vec<f32> {
        let snapshot = self.shared.snapshot();
        if snapshot.generation != self.generation {
            return vec![0.0; count];
        }
        let end = heard_frames(&snapshot, self.shared.format.rate, now) as u64;
        let known =
            self.shared.start.load(Ordering::Acquire)..self.shared.written.load(Ordering::Acquire);
        let frames = (0..count as u64).map(|i| (end + i).checked_sub(count as u64));
        frames
            .map(|frame| match frame {
                Some(frame) if known.contains(&frame) => self.shared.tap.get(frame),
                _ => 0.0,
            })
            .collect()
    }

    /// Every decoded frame has been heard.
    pub(crate) fn finished(&self, now: Instant) -> bool {
        let snapshot = self.shared.snapshot();
        snapshot.generation == self.generation
            && self.shared.decoder_done.load(Ordering::Acquire)
            && heard_frames(&snapshot, self.shared.format.rate, now)
                >= self.shared.written.load(Ordering::Acquire) as f64
    }
}

impl Clock for AudioClock {
    fn position(&self, now: Instant) -> f64 {
        let rate = self.shared.format.rate;
        self.heard_anchor(now)
            .map_or(self.start, |(anchor, heard)| {
                anchor.pts_at(heard, rate, self.direction)
            })
    }

    fn deadline(&self, target: f64, now: Instant) -> Instant {
        // If the card has played everything it was given (underrun, pause, or
        // not started yet), the clock is stopped: the estimate below would be
        // wrong, so just look again soon.
        if self.is_stalled(now) {
            return now + RECHECK;
        }
        let Some((anchor, heard)) = self.heard_anchor(now) else {
            return now + RECHECK;
        };
        let position = anchor.pts_at(heard, self.shared.format.rate, self.direction);
        let rate = self.direction.progress(anchor.speed);
        now + Duration::try_from_secs_f64((target - position) / rate).unwrap_or(Duration::ZERO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const MS: Duration = Duration::from_millis(1);

    fn shared() -> Arc<AudioShared> {
        AudioShared::new(
            DeviceFormat {
                rate: RATE,
                channels: 2,
            },
            Arc::default(),
        )
    }

    fn publish(s: &AudioShared, frames_before: u64, frames: u64, at: Instant, latency: Duration) {
        *s.snapshot.lock().unwrap() = Snapshot {
            generation: 0,
            frames_before,
            frames,
            at: Some(at),
            latency,
            floor: 0.0,
        };
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} != {b}");
    }

    #[test]
    fn frozen_until_the_first_sample_plays() {
        let s = shared();
        let clock = AudioClock::new(s.clone(), 0, 1.5, Pace::default());
        let t = Instant::now();
        close(clock.position(t), 1.5);
        s.push_anchor(Anchor {
            frame: 0,
            pts: 1.5,
            speed: 1.0,
        });
        close(clock.position(t), 1.5);
        // Silence only: nothing decoded played yet, still frozen.
        publish(&s, 0, 0, t, 20 * MS);
        close(clock.position(t + 500 * MS), 1.5);
    }

    #[test]
    fn latency_and_interpolation() {
        let s = shared();
        let clock = AudioClock::new(s.clone(), 0, 1.5, Pace::default());
        s.push_anchor(Anchor {
            frame: 0,
            pts: 0.0,
            speed: 1.0,
        });
        let t = Instant::now();
        // 100 ms already handed out, 20 ms more now, heard 30 ms later.
        publish(&s, 4800, 960, t, 30 * MS);
        // At the callback itself, we are still hearing 30 ms before.
        close(clock.position(t), 0.070);
        close(clock.position(t + 30 * MS), 0.100);
        close(clock.position(t + 40 * MS), 0.110);
    }

    #[test]
    fn stops_during_an_underrun() {
        let s = shared();
        let clock = AudioClock::new(s.clone(), 0, 1.5, Pace::default());
        s.push_anchor(Anchor {
            frame: 0,
            pts: 0.0,
            speed: 1.0,
        });
        let t = Instant::now();
        // Only 480 frames (10 ms) were available, then silence.
        publish(&s, 4800, 480, t, Duration::ZERO);
        close(clock.position(t + 5 * MS), 0.105);
        close(clock.position(t + 200 * MS), 0.110);
        // Stalled: poll again soon rather than at a wrong estimate.
        let now = t + 200 * MS;
        assert_eq!(clock.deadline(0.5, now), now + RECHECK);
    }

    #[test]
    fn gaps_in_the_stream_follow_anchors() {
        let s = shared();
        let clock = AudioClock::new(s.clone(), 0, 1.5, Pace::default());
        s.push_anchor(Anchor {
            frame: 0,
            pts: 0.0,
            speed: 1.0,
        });
        // The stream jumps from 0.1 s to 1.0 s.
        s.push_anchor(Anchor {
            frame: 4800,
            pts: 1.0,
            speed: 1.0,
        });
        let t = Instant::now();
        publish(&s, 0, 9600, t, Duration::ZERO);
        close(clock.position(t + 50 * MS), 0.050);
        close(clock.position(t + 150 * MS), 1.050);
        let deadline = clock.deadline(1.060, t + 150 * MS);
        let expected = t + 160 * MS;
        assert!(deadline.max(expected) - deadline.min(expected) < MS);
    }

    #[test]
    fn finished_once_everything_is_heard() {
        let s = shared();
        let clock = AudioClock::new(s.clone(), 0, 1.5, Pace::default());
        s.push_anchor(Anchor {
            frame: 0,
            pts: 0.0,
            speed: 1.0,
        });
        s.written.store(480, Ordering::Release);
        let t = Instant::now();
        publish(&s, 0, 480, t, Duration::ZERO);
        assert!(!clock.finished(t + 20 * MS), "decoder not done");
        s.decoder_done.store(true, Ordering::Release);
        assert!(!clock.finished(t + 5 * MS));
        assert!(clock.finished(t + 10 * MS));
    }

    #[test]
    fn ignores_the_sound_from_before_a_seek() {
        let s = shared();
        let mut clock = AudioClock::new(s.clone(), 0, 0.0, Pace::default());
        s.push_anchor(Anchor {
            frame: 0,
            pts: 0.0,
            speed: 1.0,
        });
        s.written.store(9600, Ordering::Release);
        let t = Instant::now();
        publish(&s, 0, 9600, t, Duration::ZERO);
        close(clock.position(t + 100 * MS), 0.1);

        clock.seek(1, 60.0, Pace::default());
        close(clock.position(t + 100 * MS), 60.0);
        s.begin(1);
        s.decoder_done.store(true, Ordering::Release);
        assert!(!clock.finished(t + 500 * MS));
        close(clock.position(t + 100 * MS), 60.0);
        assert_eq!(s.start.load(Ordering::Acquire), 9600);
    }
}
