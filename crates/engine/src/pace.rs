//! How fast, and in which direction, the media is played.

/// The slowest and the fastest speeds.
pub const MIN_SPEED: f64 = 0.25;
pub const MAX_SPEED: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Forward,
    Backward,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pace {
    /// From [`MIN_SPEED`] to [`MAX_SPEED`].
    pub speed: f64,
    pub direction: Direction,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            speed: 1.0,
            direction: Direction::Forward,
        }
    }
}

impl Pace {
    /// Seconds of media per second of the user's time: negative backward.
    pub(crate) fn rate(self) -> f64 {
        self.direction.sign() * self.speed
    }
}

impl Direction {
    /// Turns a position into a value that grows as playback advances. The same
    /// function turns it back into a position.
    pub(crate) fn progress(self, position: f64) -> f64 {
        self.sign() * position
    }

    fn sign(self) -> f64 {
        match self {
            Self::Forward => 1.0,
            Self::Backward => -1.0,
        }
    }
}
