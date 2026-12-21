//! Master clocks: what time is it in the media?

use std::time::{Duration, Instant};

/// Tells the presentation step the current media position, in seconds.
///
/// Two implementations: [`WallClock`] (no audio) and the audio clock, which
/// follows what the sound card has actually played.
pub trait Clock {
    /// Current media position, `None` if the clock has not started yet.
    fn position(&self, now: Instant) -> Option<f64>;

    /// When to look again for a frame due at media position `target`.
    ///
    /// Only an estimate for clocks that can stall: always re-check with
    /// [`position`](Self::position) when it comes.
    fn deadline(&self, target: f64, now: Instant) -> Instant;
}

/// A clock that follows the system's monotonic time.
///
/// `origin` is the instant that corresponds to media position `offset`.
#[derive(Debug, Clone, Copy)]
pub struct WallClock {
    origin: Instant,
    offset: f64,
}

impl WallClock {
    /// Starts the clock so that media position `offset` happens at `origin`.
    pub fn start(origin: Instant, offset: f64) -> Self {
        Self { origin, offset }
    }
}

impl Clock for WallClock {
    fn position(&self, now: Instant) -> Option<f64> {
        Some(self.offset + now.saturating_duration_since(self.origin).as_secs_f64())
    }

    fn deadline(&self, target: f64, _now: Instant) -> Instant {
        self.origin + Duration::try_from_secs_f64(target - self.offset).unwrap_or(Duration::ZERO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_clock_round_trip() {
        let t0 = Instant::now();
        let clock = WallClock::start(t0, 2.0);
        assert_eq!(clock.position(t0), Some(2.0));
        let later = t0 + Duration::from_millis(500);
        assert!((clock.position(later).unwrap() - 2.5).abs() < 1e-9);
        assert_eq!(clock.deadline(2.5, t0), later);
        // Positions before the origin map to the origin.
        assert_eq!(clock.deadline(1.0, t0), t0);
    }
}
