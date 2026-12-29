//! The timer that pauses without being asked.

use std::time::Duration;

use gpui::SharedString;

/// When to pause without being asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepTimer {
    After {
        minutes: u64,
    },
    /// Instead of playing the next media.
    EndOfMedia,
}

impl SleepTimer {
    pub const CHOICES: [Option<Self>; 8] = [
        None,
        Some(Self::After { minutes: 15 }),
        Some(Self::After { minutes: 30 }),
        Some(Self::After { minutes: 45 }),
        Some(Self::After { minutes: 60 }),
        Some(Self::After { minutes: 90 }),
        Some(Self::After { minutes: 120 }),
        Some(Self::EndOfMedia),
    ];

    /// How long it lasts, if that is known.
    pub fn duration(self) -> Option<Duration> {
        match self {
            Self::After { minutes } => Some(Duration::from_secs(minutes * 60)),
            Self::EndOfMedia => None,
        }
    }

    pub fn name(self) -> SharedString {
        match self {
            Self::After { minutes } => format!("{minutes} Minutes").into(),
            Self::EndOfMedia => "End of Media".into(),
        }
    }
}
