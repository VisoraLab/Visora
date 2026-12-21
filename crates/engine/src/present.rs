//! Choosing which frame to show.
//!
//! This is the pure part of presentation: given the frame currently on
//! screen, the queue of decoded frames and the clock position, decide which
//! frame should be visible now. No threads, no clocks: easy to test.

/// Anything with a presentation timestamp, in seconds.
pub trait Timed {
    fn pts(&self) -> f64;
}

/// Slack when comparing a PTS with the clock. Converting between `f64`
/// seconds and `Instant` can round by a nanosecond; without this, waking up
/// exactly at a frame's deadline could find it "not yet due".
pub const TOLERANCE: f64 = 1e-6;

/// Outcome of [`select`].
#[derive(Debug, PartialEq)]
pub struct Selection {
    /// Index in the queue of the frame to show now, if it differs from the
    /// one currently on screen. Every frame before it is late and must be
    /// dropped.
    pub show: Option<usize>,
    /// Number of frames to drop from the front of the queue (including the
    /// shown one, which leaves the queue to become the current frame).
    pub consumed: usize,
}

/// Picks the frame to display at clock position `now`.
///
/// `queue` holds decoded frames in presentation order. A frame is due when
/// its PTS is `<= now` (within [`TOLERANCE`]). If several are due, only the last one is shown: the
/// others are late, and showing them would put the video behind the clock.
pub fn select<T: Timed>(queue: &[T], now: f64) -> Selection {
    let due = queue
        .iter()
        .take_while(|f| f.pts() <= now + TOLERANCE)
        .count();
    Selection {
        show: due.checked_sub(1),
        consumed: due,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct F(f64);
    impl Timed for F {
        fn pts(&self) -> f64 {
            self.0
        }
    }

    fn q(pts: &[f64]) -> Vec<F> {
        pts.iter().copied().map(F).collect()
    }

    #[test]
    fn empty_queue_shows_nothing() {
        let s = select::<F>(&[], 1.0);
        assert_eq!(
            s,
            Selection {
                show: None,
                consumed: 0
            }
        );
    }

    #[test]
    fn early_frame_waits() {
        let s = select(&q(&[1.0, 1.1]), 0.95);
        assert_eq!(
            s,
            Selection {
                show: None,
                consumed: 0
            }
        );
    }

    #[test]
    fn on_time_frame_is_shown() {
        let s = select(&q(&[1.0, 1.1]), 1.0);
        assert_eq!(
            s,
            Selection {
                show: Some(0),
                consumed: 1
            }
        );
    }

    #[test]
    fn late_frames_are_dropped() {
        // At 1.25 s, frames 1.0 and 1.1 are late; 1.2 is the one to show.
        let s = select(&q(&[1.0, 1.1, 1.2, 1.3]), 1.25);
        assert_eq!(
            s,
            Selection {
                show: Some(2),
                consumed: 3
            }
        );
    }

    #[test]
    fn rounding_slack() {
        let s = select(&q(&[1.0]), 1.0 - 1e-9);
        assert_eq!(
            s,
            Selection {
                show: Some(0),
                consumed: 1
            }
        );
    }

    #[test]
    fn everything_late() {
        let s = select(&q(&[1.0, 1.1]), 5.0);
        assert_eq!(
            s,
            Selection {
                show: Some(1),
                consumed: 2
            }
        );
    }
}
