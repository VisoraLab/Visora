//! What the user chooses, and would want to find on another machine.

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use engine::{ColorChange, Equalizer, StereoMode};
use serde::{Deserialize, Serialize};

use crate::language::Language;
use crate::paths;
use crate::store::{Access, Store};

/// The slowest speed of a hold, and the step between two: the fastest is the
/// engine's.
pub const MIN_HOLD_SPEED: f64 = 1.25;
pub const HOLD_SPEED_STEP: f64 = 0.25;

/// A field missing from the file, such as a new one, takes its default value.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub window: WindowSettings,
    pub history: HistorySettings,
    pub controls: ControlSettings,
    pub library: LibrarySettings,
    pub repeat: Repeat,
    /// The one of every playback, unless the user chooses another in the player.
    pub sleep_timer: Option<SleepTimer>,
    pub playback: PlaybackSettings,
    pub video: VideoSettings,
    pub picture: PictureSettings,
    pub audio: AudioSettings,
    pub subtitles: SubtitleSettings,
    pub updates: UpdateSettings,
    pub sharing: SharingSettings,
}

/// Changes any of the [`Settings`].
#[derive(Clone)]
pub struct Change(Arc<dyn Fn(&mut Settings) + Send + Sync>);

impl Change {
    pub fn new(change: impl Fn(&mut Settings) + Send + Sync + 'static) -> Self {
        Self(Arc::new(change))
    }

    pub fn apply(&self, settings: &mut Settings) {
        (self.0)(settings);
    }
}

impl fmt::Debug for Change {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Change")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowSettings {
    /// Opens it as it was when it was closed.
    pub remember_bounds: bool,
    /// Goes to full screen for a video, unless another one was playing.
    pub fullscreen: bool,
    /// Seconds without a move of the mouse before the controls disappear.
    pub hide_after: u32,
    /// Things move and fade instead of changing at once.
    pub animations: bool,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            remember_bounds: true,
            fullscreen: false,
            hide_after: 3,
            animations: true,
        }
    }
}

/// What to do with the positions where the user stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistorySettings {
    /// Plays a video from there.
    pub resume: bool,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self { resume: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlSettings {
    /// A click on the video plays or pauses.
    pub click_plays: bool,
    pub wheel: Wheel,
    pub wheel_reversed: bool,
    /// How far the left and right keys go, in seconds.
    pub short_skip: u32,
    /// The same for the up and down keys.
    pub long_skip: u32,
    /// That of playback while Space, or the button over the video, is held.
    pub hold_speed: f64,
}

impl Default for ControlSettings {
    fn default() -> Self {
        Self {
            click_plays: false,
            wheel: Wheel::Volume,
            wheel_reversed: false,
            short_skip: 5,
            long_skip: 30,
            hold_speed: 2.0,
        }
    }
}

/// What the wheel of the mouse changes over the video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wheel {
    Volume,
    /// As far as [`ControlSettings::short_skip`].
    Position,
    Nothing,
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

/// When to pause without being asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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

    pub fn name(choice: Option<Self>) -> String {
        match choice {
            None => "Off".to_owned(),
            Some(Self::After { minutes }) => format!("{minutes} Minutes"),
            Some(Self::EndOfMedia) => "End of Media".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackSettings {
    /// That of the first media, until the user changes it.
    pub speed: f64,
    /// Goes on with the next media at the end of one.
    pub play_next: bool,
    /// Marks on the timeline where there are subtitles.
    pub subtitle_timeline: bool,
    /// Writes what the engine is doing over the video.
    pub statistics: bool,
    pub visualizer: Visualizer,
}

impl Default for PlaybackSettings {
    fn default() -> Self {
        Self {
            speed: 1.0,
            play_next: true,
            subtitle_timeline: false,
            statistics: false,
            visualizer: Visualizer::Disabled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoSettings {
    /// Decodes on the GPU if it can.
    pub hardware: bool,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self { hardware: true }
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    /// Played when a media has it. `None` for the language the media was
    /// made in.
    pub language: Option<Language>,
    pub stereo: Speakers,
    /// The loudest that the user can choose, in percent. Above 100, the sound is
    /// louder than in the media.
    pub max_volume: u32,
    /// What a notch of the mouse wheel changes, in percent.
    pub volume_step: u32,
    /// Starts with the volume of the last time.
    pub remember_volume: bool,
    /// Makes loud sounds quieter and voices louder.
    pub night_mode: bool,
    pub equalizer: EqualizerSettings,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            language: None,
            stereo: Speakers::Stereo,
            max_volume: 100,
            volume_step: 5,
            remember_volume: true,
            night_mode: false,
            equalizer: EqualizerSettings::default(),
        }
    }
}

/// How much louder to play each range of notes, in decibels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqualizerSettings {
    pub enabled: bool,
    pub preamp: f32,
    /// Around each of [`Equalizer::FREQUENCIES`].
    pub bands: [f32; 10],
}

impl EqualizerSettings {
    /// What to ask the engine.
    pub fn applied(self) -> Equalizer {
        match self.enabled {
            true => self.values(),
            false => Equalizer::default(),
        }
    }

    /// Those chosen, even if they are not applied.
    pub fn values(self) -> Equalizer {
        Equalizer {
            preamp: self.preamp,
            bands: self.bands,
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
    /// Shows some as soon as a media is opened.
    pub enabled: bool,
    /// Also lists the files that go with a media.
    pub load_files: bool,
    /// Shown when a media has it, unless the sound is in that language.
    /// `None` for the language of the system.
    pub language: Option<Language>,
    /// `None` for that of the application.
    pub font: Option<Arc<str>>,
    pub color: Color,
    pub outline_color: Color,
    /// Pixels above their usual place, or below if negative.
    pub offset: i32,
    pub size: FontSize,
    pub outline: Outline,
    /// Opacity of what is behind the text, in percent.
    pub background: u8,
    /// Those to search on the internet in, the preferred first. Any if empty.
    pub search_languages: Vec<Language>,
}

impl Default for SubtitleSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            load_files: true,
            language: None,
            font: None,
            color: Color(theme::SUBTITLE),
            outline_color: Color(theme::SUBTITLE_OUTLINE),
            offset: 0,
            size: FontSize::Auto,
            outline: Outline::Normal,
            background: 0,
            search_languages: Language::preferred(),
        }
    }
}

/// Another value for one of the [`SubtitleSettings`].
#[derive(Debug, Clone, PartialEq)]
pub enum SubtitleChange {
    Language(Option<Language>),
    Font(Option<Arc<str>>),
    Color(Color),
    OutlineColor(Color),
    Offset(i32),
    Size(FontSize),
    Outline(Outline),
    Background(u8),
}

impl SubtitleSettings {
    /// Searches subtitles in this language too, or not anymore.
    pub fn toggle_search_language(&mut self, language: Language) {
        match self
            .search_languages
            .iter()
            .position(|known| *known == language)
        {
            Some(index) => {
                self.search_languages.remove(index);
            }
            None => self.search_languages.push(language),
        }
    }
}

impl SubtitleChange {
    pub fn apply(&self, settings: &mut SubtitleSettings) {
        match self {
            Self::Language(language) => settings.language = *language,
            Self::Font(font) => settings.font = font.clone(),
            Self::Color(color) => settings.color = *color,
            Self::OutlineColor(color) => settings.outline_color = *color,
            Self::Offset(offset) => settings.offset = *offset,
            Self::Size(size) => settings.size = *size,
            Self::Outline(outline) => settings.outline = *outline,
            Self::Background(opacity) => settings.background = *opacity,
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

/// Where the application finds its new builds, on the systems where it installs
/// them itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// Looks for a newer build once a day, at launch. Without it, only the user
    /// asks.
    pub automatic: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { automatic: true }
    }
}

/// The library shared with other devices. Only `automatic` and `awake_unread`
/// are shown on the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SharingSettings {
    /// Shares the library as soon as the app starts.
    pub automatic: bool,
    /// Closing the window stops sharing. Without it, the app goes on sharing
    /// without a window.
    pub stop_on_quit: bool,
    /// An icon in the tray while the library is shared.
    pub tray_icon: bool,
    /// How long the machine stays awake while no device reads the library:
    /// while one does, it never sleeps.
    pub awake_unread: AwakeUnread,
    /// Closing the lid does not put the machine to sleep while it stays awake.
    pub awake_lid_closed: bool,
}

/// How long a machine that shares its library stays awake once no device
/// reads it, or since sharing started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AwakeUnread {
    /// It may sleep as soon as the last device leaves.
    No,
    Minutes(u16),
    /// As long as the library is shared.
    Always,
}

impl AwakeUnread {
    pub const ALL: [Self; 6] = [
        Self::No,
        Self::Minutes(5),
        Self::Minutes(15),
        Self::Minutes(30),
        Self::Minutes(60),
        Self::Always,
    ];

    pub fn name(self) -> String {
        match self {
            Self::No => "No".to_owned(),
            Self::Minutes(60) => "1 Hour".to_owned(),
            Self::Minutes(minutes) => format!("{minutes} Minutes"),
            Self::Always => "Always".to_owned(),
        }
    }

    /// How long, `None` for ever.
    pub fn duration(self) -> Option<Duration> {
        match self {
            Self::No => Some(Duration::ZERO),
            Self::Minutes(minutes) => Some(Duration::from_secs(u64::from(minutes) * 60)),
            Self::Always => None,
        }
    }
}

impl Default for SharingSettings {
    fn default() -> Self {
        Self {
            automatic: false,
            stop_on_quit: false,
            tray_icon: true,
            awake_unread: AwakeUnread::Minutes(5),
            awake_lid_closed: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LibrarySettings {
    pub sort: Sort,
    /// How the folders are shown. Named before the media played lately
    /// had their own.
    #[serde(rename = "full")]
    pub folders_full: Arrangement,
    #[serde(rename = "panel")]
    pub folders_panel: Arrangement,
    /// How the media played lately are shown.
    pub recent: Arrangements,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        Self {
            sort: Sort::default(),
            folders_full: Arrangement::Grid,
            folders_panel: Arrangement::List,
            recent: Arrangements::default(),
        }
    }
}

/// How the media played lately are shown, in each place they can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Arrangements {
    /// In the whole window.
    pub full: Arrangement,
    /// Beside the video.
    pub panel: Arrangement,
}

impl Default for Arrangements {
    fn default() -> Self {
        Self {
            full: Arrangement::Grid,
            panel: Arrangement::Grid,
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

    /// The choice made before the media played lately had their own is kept
    /// for the folders.
    #[test]
    fn arrangements_of_the_library() {
        let before = r#"{ "library": { "full": "list", "panel": "grid" } }"#;
        let read: Settings = serde_json::from_str(before).unwrap();
        assert_eq!(read.library.folders_full, Arrangement::List);
        assert_eq!(read.library.folders_panel, Arrangement::Grid);
        assert_eq!(read.library.recent, LibrarySettings::default().recent);
        let read: Settings = serde_json::from_str(r#"{ "library": { "full": "list" } }"#).unwrap();
        assert_eq!(read.library.folders_panel, Arrangement::List);
    }

    #[test]
    fn missing_fields_take_their_default_value() {
        let read: Settings = serde_json::from_str(r#"{ "audio": { "stereo": "mono" } }"#).unwrap();
        let expected = AudioSettings {
            stereo: Speakers::Mono,
            ..AudioSettings::default()
        };
        assert_eq!(read.audio, expected);
        assert!(read.history.resume);
    }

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
