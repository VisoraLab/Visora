use std::time::{Duration, Instant};

/// The master clock: tells the presentation step what time it is in the
/// media's own timeline (seconds since the start of playback).
///
/// Phase 1 only has [`WallClock`]. Phase 2 adds an audio clock driven by what
/// the sound card has actually played, behind the same trait.
pub trait Clock {
    /// Current media position, in seconds.
    fn position(&self, now: Instant) -> f64;

    /// The instant at which the media position will reach `position`.
    fn instant_at(&self, position: f64) -> Instant;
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
    fn position(&self, now: Instant) -> f64 {
        self.offset + now.saturating_duration_since(self.origin).as_secs_f64()
    }

    fn instant_at(&self, position: f64) -> Instant {
        let delta = position - self.offset;
        if delta <= 0.0 {
            self.origin
        } else {
            self.origin + Duration::from_secs_f64(delta)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wall_clock_round_trip() {
        let t0 = Instant::now();
        let clock = WallClock::start(t0, 2.0);
        assert_eq!(clock.position(t0), 2.0);
        let later = t0 + Duration::from_millis(500);
        assert!((clock.position(later) - 2.5).abs() < 1e-9);
        assert_eq!(clock.instant_at(2.5), later);
        // Positions before the origin map to the origin.
        assert_eq!(clock.instant_at(1.0), t0);
    }
}
