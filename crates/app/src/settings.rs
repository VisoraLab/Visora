//! What the user chooses, and would want to find on another machine.

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::store::{Access, Store};

/// A field missing from the file, such as a new one, takes its default value.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub library: LibrarySettings,
    pub repeat: Repeat,
    pub playback: PlaybackSettings,
}

/// What to play again at the end of a media.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    #[default]
    Off,
    /// The queue, after its last media.
    All,
    /// The same media.
    One,
}

impl Repeat {
    /// The one that a click chooses.
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackSettings {
    /// Marks on the timeline where there are subtitles.
    pub subtitle_timeline: bool,
    /// Writes what the engine is doing over the video.
    pub statistics: bool,
    pub visualizer: Visualizer,
}

/// How to draw the sound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visualizer {
    #[default]
    Disabled,
    /// A bar for each range of notes.
    Spectrum,
    Waveform,
}

impl Visualizer {
    pub const ALL: [Self; 3] = [Self::Disabled, Self::Spectrum, Self::Waveform];

    pub fn name(self) -> &'static str {
        match self {
            Self::Disabled => "Disabled",
            Self::Spectrum => "Spectrum",
            Self::Waveform => "Waveform",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LibrarySettings {
    pub sort: Sort,
    /// In the whole window.
    pub full: Arrangement,
    /// Beside the video.
    pub panel: Arrangement,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        Self {
            sort: Sort::default(),
            full: Arrangement::Grid,
            panel: Arrangement::List,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrangement {
    Grid,
    List,
}

impl Arrangement {
    pub fn other(self) -> Self {
        match self {
            Self::Grid => Self::List,
            Self::List => Self::Grid,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sort {
    pub by: SortBy,
    /// From the other end than the usual one of `by`.
    pub reversed: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortBy {
    #[default]
    Name,
    /// The latest first.
    Modified,
    /// The largest first.
    Size,
}

/// Reads the settings, or starts with the default ones. Blocks.
pub fn open(access: Access) -> Store<Settings> {
    Store::open(paths::settings().join("settings.json"), access)
}
