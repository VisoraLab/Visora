//! The audio master clock.
//!
//! The sound card consumes samples at its own pace. The device callback
//! publishes a [`Snapshot`] of how many frames it has handed out and when
//! they will be heard; the decoder publishes [`Anchor`]s telling which PTS a
//! given frame number has. Together they give the PTS being heard right now.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::audio::DeviceFormat;
use crate::clock::Clock;

/// Published by the device callback.
///
/// Describes the last callback that handed out decoded frames. Callbacks that
/// only output silence publish it unchanged: the frames handed out
/// earlier are still on their way to the speakers, on the same schedule.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Snapshot {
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

/// "Frame number `frame` has presentation time `pts`."
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Anchor {
    pub frame: u64,
    pub pts: f64,
}

/// State shared by the decoder thread, the device callback and the clock.
#[derive(Debug)]
pub(crate) struct AudioShared {
    pub format: DeviceFormat,
    /// Written by the callback with `try_lock` only: it must never block.
    pub snapshot: Mutex<Snapshot>,
    /// Written by the decoder; pruned by the clock.
    anchors: Mutex<VecDeque<Anchor>>,
    /// Total frames pushed into the ring buffer by the decoder.
    pub written: AtomicU64,
    /// The decoder has pushed its last frame.
    pub decoder_done: AtomicBool,
}

impl AudioShared {
    pub(crate) fn new(format: DeviceFormat) -> Arc<Self> {
        Arc::new(Self {
            format,
            snapshot: Mutex::default(),
            anchors: Mutex::default(),
            written: AtomicU64::new(0),
            decoder_done: AtomicBool::new(false),
        })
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

    fn heard(&self, now: Instant) -> f64 {
        let snapshot = *self.snapshot.lock().unwrap_or_else(PoisonError::into_inner);
        heard_frames(&snapshot, self.format.rate, now)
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

/// PTS of frame number `frame`, from the last anchor at or before it.
fn pts_at(anchors: &VecDeque<Anchor>, frame: f64, rate: u32) -> Option<f64> {
    let anchor = anchors
        .iter()
        .rev()
        .find(|a| a.frame as f64 <= frame)
        .or(anchors.front())?;
    Some(anchor.pts + (frame - anchor.frame as f64) / f64::from(rate))
}

/// Master clock driven by the sound card.
#[derive(Debug, Clone)]
pub(crate) struct AudioClock {
    shared: Arc<AudioShared>,
}

/// How often to look again while the clock is stalled or about to be read
/// from an old snapshot.
const RECHECK: Duration = Duration::from_millis(10);

impl AudioClock {
    pub(crate) fn new(shared: Arc<AudioShared>) -> Self {
        Self { shared }
    }

    /// Every decoded frame has been heard.
    pub(crate) fn finished(&self, now: Instant) -> bool {
        self.shared.decoder_done.load(Ordering::Acquire)
            && self.shared.heard(now) >= self.shared.written.load(Ordering::Acquire) as f64
    }
}

impl Clock for AudioClock {
    fn position(&self, now: Instant) -> Option<f64> {
        let heard = self.shared.heard(now);
        let mut anchors = self
            .shared
            .anchors
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Forget anchors that are entirely in the past.
        while anchors.len() > 1 && anchors[1].frame as f64 <= heard {
            anchors.pop_front();
        }
        pts_at(&anchors, heard, self.shared.format.rate)
    }

    fn deadline(&self, target: f64, now: Instant) -> Instant {
        let Some(position) = self.position(now) else {
            return now + RECHECK;
        };
        // If the card has played everything it was given (underrun, or not
        // started yet), the clock is stopped: the estimate below would be
        // wrong, so just look again soon.
        let snapshot = *self
            .shared
            .snapshot
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let stalled = heard_frames(&snapshot, self.shared.format.rate, now)
            >= (snapshot.frames_before + snapshot.frames) as f64;
        if stalled {
            return now + RECHECK;
        }
        now + Duration::try_from_secs_f64(target - position).unwrap_or(Duration::ZERO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const MS: Duration = Duration::from_millis(1);

    fn shared() -> Arc<AudioShared> {
        AudioShared::new(DeviceFormat {
            rate: RATE,
            channels: 2,
        })
    }

    fn publish(s: &AudioShared, frames_before: u64, frames: u64, at: Instant, latency: Duration) {
        *s.snapshot.lock().unwrap() = Snapshot {
            frames_before,
            frames,
            at: Some(at),
            latency,
            floor: 0.0,
        };
    }

    fn close(a: Option<f64>, b: f64) {
        let a = a.expect("a position");
        assert!((a - b).abs() < 1e-6, "{a} != {b}");
    }

    #[test]
    fn frozen_until_the_first_sample_plays() {
        let s = shared();
        let clock = AudioClock::new(s.clone());
        let t = Instant::now();
        assert_eq!(clock.position(t), None);
        s.push_anchor(Anchor { frame: 0, pts: 1.5 });
        close(clock.position(t), 1.5);
        // Silence only: nothing decoded played yet, still frozen.
        publish(&s, 0, 0, t, 20 * MS);
        close(clock.position(t + 500 * MS), 1.5);
    }

    #[test]
    fn latency_and_interpolation() {
        let s = shared();
        let clock = AudioClock::new(s.clone());
        s.push_anchor(Anchor { frame: 0, pts: 0.0 });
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
        let clock = AudioClock::new(s.clone());
        s.push_anchor(Anchor { frame: 0, pts: 0.0 });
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
        let clock = AudioClock::new(s.clone());
        s.push_anchor(Anchor { frame: 0, pts: 0.0 });
        // The stream jumps from 0.1 s to 1.0 s.
        s.push_anchor(Anchor {
            frame: 4800,
            pts: 1.0,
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
        let clock = AudioClock::new(s.clone());
        s.push_anchor(Anchor { frame: 0, pts: 0.0 });
        s.written.store(480, Ordering::Release);
        let t = Instant::now();
        publish(&s, 0, 480, t, Duration::ZERO);
        assert!(!clock.finished(t + 20 * MS), "decoder not done");
        s.decoder_done.store(true, Ordering::Release);
        assert!(!clock.finished(t + 5 * MS));
        assert!(clock.finished(t + 10 * MS));
    }
}
