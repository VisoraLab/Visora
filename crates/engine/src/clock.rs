//! Master clocks: what time is it in the media?

use std::time::{Duration, Instant};

/// How often to look again at a clock that is stopped or may stall.
pub(crate) const RECHECK: Duration = Duration::from_millis(10);

/// Tells the presentation step the current media position, in seconds.
///
/// Two implementations: [`WallClock`] (no audio) and the audio clock, which
/// follows what the sound card has actually played.
pub(crate) trait Clock {
    fn position(&self, now: Instant) -> f64;

    /// When to look again for a frame due at media position `target`.
    ///
    /// Only an estimate for clocks that can stall: always re-check with
    /// [`position`](Self::position) when it comes.
    fn deadline(&self, target: f64, now: Instant) -> Instant;
}

/// A clock that follows the system's monotonic time, and can be stopped.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WallClock {
    /// Position at `since`, or now if the clock is stopped.
    position: f64,
    since: Option<Instant>,
    /// Seconds of media per second: see [`Pace::rate`](crate::pace::Pace::rate).
    rate: f64,
}

impl WallClock {
    pub(crate) fn set_rate(&mut self, rate: f64, now: Instant) {
        self.position = self.position(now);
        self.since = self.since.map(|_| now);
        self.rate = rate;
    }

    pub(crate) fn stopped_at(position: f64, rate: f64) -> Self {
        Self {
            position,
            since: None,
            rate,
        }
    }

    /// Starts or stops the clock, without changing its position.
    pub(crate) fn set_running(&mut self, running: bool, now: Instant) {
        if running != self.since.is_some() {
            self.position = self.position(now);
            self.since = running.then_some(now);
        }
    }
}

impl Clock for WallClock {
    fn position(&self, now: Instant) -> f64 {
        let elapsed = self
            .since
            .map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
        self.position + elapsed.as_secs_f64() * self.rate
    }

    fn deadline(&self, target: f64, now: Instant) -> Instant {
        match self.since {
            Some(since) => {
                since
                    + Duration::try_from_secs_f64((target - self.position) / self.rate)
                        .unwrap_or(Duration::ZERO)
            }
            None => now + RECHECK,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn wall_clock_round_trip() {
        let t0 = Instant::now();
        let mut clock = WallClock::stopped_at(2.0, 1.0);
        assert_eq!(clock.position(t0 + 100 * MS), 2.0, "not started");
        clock.set_running(true, t0);
        assert_eq!(clock.position(t0), 2.0);
        let later = t0 + 500 * MS;
        assert!((clock.position(later) - 2.5).abs() < 1e-9);
        assert_eq!(clock.deadline(2.5, t0), later);
        // Positions in the past are due at once.
        assert_eq!(clock.deadline(1.0, t0), t0);
    }

    #[test]
    fn wall_clock_backward_at_half_speed() {
        let t0 = Instant::now();
        let mut clock = WallClock::stopped_at(2.0, -0.5);
        clock.set_running(true, t0);
        assert_eq!(clock.position(t0 + 1000 * MS), 1.5);
        assert_eq!(clock.deadline(1.5, t0), t0 + 1000 * MS);
        assert_eq!(clock.deadline(3.0, t0), t0, "already behind");
    }

    #[test]
    fn wall_clock_does_not_drift_over_pauses() {
        let t0 = Instant::now();
        let mut clock = WallClock::stopped_at(0.0, 1.0);
        for i in 0..100 {
            // 10 ms of playback, 10 ms of pause.
            clock.set_running(true, t0 + 20 * i * MS);
            clock.set_running(true, t0 + (20 * i + 5) * MS); // no effect
            clock.set_running(false, t0 + (20 * i + 10) * MS);
        }
        assert!((clock.position(t0 + 9000 * MS) - 1.0).abs() < 1e-9);
    }
}
