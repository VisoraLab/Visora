//! What the user chooses, and would want to find on another machine.

use std::fmt;
use std::str::FromStr;

use engine::{ColorChange, StereoMode};
use gpui::SharedString;
use serde::{Deserialize, Serialize};

use crate::language::Language;
use crate::store::{Access, Store};
use crate::{paths, theme};

/// A field missing from the file, such as a new one, takes its default value.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub library: LibrarySettings,
    pub repeat: Repeat,
    pub playback: PlaybackSettings,
    pub picture: PictureSettings,
    pub audio: AudioSettings,
    pub subtitles: SubtitleSettings,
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

/// How to correct colours: 0 changes nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PictureSettings {
    /// In percent, like the next two: from -100 to 100.
    pub brightness: i32,
    pub contrast: i32,
    pub saturation: i32,
    /// In degrees, from -180 to 180.
    pub hue: i32,
}

impl PictureSettings {
    pub fn change(self) -> ColorChange {
        let percent = |value: i32| f64::from(value) / 100.0;
        ColorChange {
            // At the end, only half of the picture is still there.
            brightness: percent(self.brightness) / 2.0,
            contrast: 1.0 + percent(self.contrast),
            saturation: 1.0 + percent(self.saturation),
            hue: f64::from(self.hue),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    /// Played when a media has it. `None` for what the media asks for.
    pub language: Option<Language>,
    pub stereo: Speakers,
}

/// Another value for one of the [`AudioSettings`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AudioChange {
    Language(Option<Language>),
    Stereo(Speakers),
}

impl AudioChange {
    pub fn apply(self, settings: &mut AudioSettings) {
        match self {
            Self::Language(language) => settings.language = language,
            Self::Stereo(stereo) => settings.stereo = stereo,
        }
    }
}

/// What the left and right speakers play.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speakers {
    #[default]
    Stereo,
    Mono,
    Swapped,
    Left,
    Right,
}

impl Speakers {
    pub const ALL: [Self; 5] = [
        Self::Stereo,
        Self::Mono,
        Self::Swapped,
        Self::Left,
        Self::Right,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Stereo => "Stereo",
            Self::Mono => "Mono",
            Self::Swapped => "Reverse Stereo",
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }

    pub fn mode(self) -> StereoMode {
        match self {
            Self::Stereo => StereoMode::Stereo,
            Self::Mono => StereoMode::Mono,
            Self::Swapped => StereoMode::Swapped,
            Self::Left => StereoMode::Left,
            Self::Right => StereoMode::Right,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubtitleSettings {
    /// Shown when a media has it. `None` for what the media asks for.
    pub language: Option<Language>,
    /// `None` for that of the application.
    pub font: Option<SharedString>,
    pub color: Color,
    pub outline_color: Color,
    /// Pixels above their usual place, or below if negative.
    pub offset: i32,
    pub size: FontSize,
    pub outline: Outline,
    /// Opacity of what is behind the text, in percent.
    pub background: u8,
}

impl Default for SubtitleSettings {
    fn default() -> Self {
        Self {
            language: None,
            font: None,
            color: Color(theme::SUBTITLE),
            outline_color: Color(theme::SUBTITLE_OUTLINE),
            offset: 0,
            size: FontSize::Auto,
            outline: Outline::Normal,
            background: 0,
        }
    }
}

/// Another value for one of the [`SubtitleSettings`].
#[derive(Debug, Clone, PartialEq)]
pub enum SubtitleChange {
    Language(Option<Language>),
    Font(Option<SharedString>),
    Color(Color),
    OutlineColor(Color),
    Offset(i32),
    Size(FontSize),
    Outline(Outline),
    Background(u8),
}

impl SubtitleChange {
    pub fn apply(self, settings: &mut SubtitleSettings) {
        match self {
            Self::Language(language) => settings.language = language,
            Self::Font(font) => settings.font = font,
            Self::Color(color) => settings.color = color,
            Self::OutlineColor(color) => settings.outline_color = color,
            Self::Offset(offset) => settings.offset = offset,
            Self::Size(size) => settings.size = size,
            Self::Outline(outline) => settings.outline = outline,
            Self::Background(opacity) => settings.background = opacity,
        }
    }
}

/// `0xRRGGBB`. Written `#RRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Color(pub u32);

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "#{:06X}", self.0)
    }
}

impl FromStr for Color {
    type Err = String;

    /// With or without the `#`.
    fn from_str(text: &str) -> Result<Self, String> {
        let digits = text.trim().trim_start_matches('#');
        let is_color = digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit());
        (is_color.then(|| u32::from_str_radix(digits, 16).ok()))
            .flatten()
            .map(Self)
            .ok_or_else(|| format!("not a color: {text:?}"))
    }
}

impl TryFrom<String> for Color {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl From<Color> for String {
    fn from(color: Color) -> Self {
        color.to_string()
    }
}

/// Size of the letters of subtitles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontSize {
    Smallest,
    Smaller,
    Small,
    /// Follows the height of the window, like the others.
    Auto,
    Large,
    Larger,
}

impl FontSize {
    /// From the smallest.
    pub const ALL: [Self; 6] = [
        Self::Smallest,
        Self::Smaller,
        Self::Small,
        Self::Auto,
        Self::Large,
        Self::Larger,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Smallest => "Smallest",
            Self::Smaller => "Smaller",
            Self::Small => "Small",
            Self::Auto => "Auto",
            Self::Large => "Large",
            Self::Larger => "Larger",
        }
    }

    /// For 1 in [`FontSize::Auto`].
    pub fn scale(self) -> f32 {
        match self {
            Self::Smallest => 0.55,
            Self::Smaller => 0.7,
            Self::Small => 0.85,
            Self::Auto => 1.0,
            Self::Large => 1.3,
            Self::Larger => 1.6,
        }
    }
}

/// Thickness of the line around the letters of subtitles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outline {
    None,
    Thin,
    Normal,
    Thick,
}

impl Outline {
    /// From the thinnest.
    pub const ALL: [Self; 4] = [Self::None, Self::Thin, Self::Normal, Self::Thick];

    pub fn name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Thin => "Thin",
            Self::Normal => "Normal",
            Self::Thick => "Thick",
        }
    }

    /// Its width for letters of a size of 1.
    pub fn width(self) -> f32 {
        match self {
            Self::None => 0.0,
            Self::Thin => 0.03,
            Self::Normal => 0.06,
            Self::Thick => 0.1,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitles_are_read_as_written() {
        let settings = SubtitleSettings {
            language: Language::from_code("fre"),
            font: Some("Inter".into()),
            color: "#0a0B0c".parse().unwrap(),
            ..SubtitleSettings::default()
        };
        let text = serde_json::to_string(&settings).unwrap();
        assert!(text.contains(r##""language":"fr""##), "{text}");
        assert!(text.contains(r##""color":"#0A0B0C""##), "{text}");
        let read: SubtitleSettings = serde_json::from_str(&text).unwrap();
        assert_eq!(read, settings);
        for wrong in ["", "#FFF", "#12345G", "+12345", "é1234"] {
            assert!(wrong.parse::<Color>().is_err(), "{wrong}");
        }
    }
}
