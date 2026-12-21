//! Which channel goes to which speaker.

use std::sync::atomic::{AtomicU8, Ordering};

/// What the left and right speakers play. Others are left alone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StereoMode {
    #[default]
    Stereo,
    /// The same on both sides.
    Mono,
    Swapped,
    /// The left channel, on both sides.
    Left,
    /// The right channel, on both sides.
    Right,
}

/// For each of the two speakers, how much of the left and right channels.
pub(crate) type Mix = [[f32; 2]; 2];

impl StereoMode {
    const ALL: [Self; 5] = [
        Self::Stereo,
        Self::Mono,
        Self::Swapped,
        Self::Left,
        Self::Right,
    ];

    pub(crate) fn mix(self) -> Mix {
        match self {
            Self::Stereo => [[1.0, 0.0], [0.0, 1.0]],
            Self::Mono => [[0.5, 0.5], [0.5, 0.5]],
            Self::Swapped => [[0.0, 1.0], [1.0, 0.0]],
            Self::Left => [[1.0, 0.0], [1.0, 0.0]],
            Self::Right => [[0.0, 1.0], [0.0, 1.0]],
        }
    }
}

/// The mode wanted, that the callback of the sound card reads without waiting.
#[derive(Debug, Default)]
pub(crate) struct SharedMode(AtomicU8);

impl SharedMode {
    pub(crate) fn set(&self, mode: StereoMode) {
        let index = StereoMode::ALL.iter().position(|m| *m == mode);
        self.0.store(index.unwrap_or(0) as u8, Ordering::Relaxed);
    }

    pub(crate) fn get(&self) -> StereoMode {
        let index = usize::from(self.0.load(Ordering::Relaxed));
        StereoMode::ALL.get(index).copied().unwrap_or_default()
    }
}
