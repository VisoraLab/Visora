//! The pages of the settings.

use common::settings::{PlaybackSettings, Settings, WindowSettings};

use crate::icons::icon;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Interface,
    Playback,
    Player,
    Video,
    Audio,
    Subtitles,
    Controls,
    Library,
    Sharing,
}

impl Page {
    /// By group of the sidebar.
    pub const GROUPS: [(&str, &[Self]); 3] = [
        ("App", &[Self::General, Self::Interface]),
        (
            "Media",
            &[
                Self::Playback,
                Self::Player,
                Self::Video,
                Self::Audio,
                Self::Subtitles,
            ],
        ),
        ("System", &[Self::Controls, Self::Library, Self::Sharing]),
    ];

    pub fn all() -> impl Iterator<Item = Self> {
        (Self::GROUPS.into_iter()).flat_map(|(_, pages)| pages.iter().copied())
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Interface => "Interface",
            Self::Playback => "Playback",
            Self::Player => "Player",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Subtitles => "Subtitles",
            Self::Controls => "Controls",
            Self::Library => "Library",
            Self::Sharing => "Sharing",
        }
    }

    /// Gives their first value to the settings of the page. `None` for the page
    /// that already resets all of them, for that of the folders, and for that of the
    /// shortcuts, which cannot be changed.
    pub fn reset(self) -> Option<fn(&mut Settings)> {
        Some(match self {
            Self::General | Self::Controls | Self::Library => return None,
            Self::Interface => |settings| {
                settings.window = WindowSettings {
                    hide_after: settings.window.hide_after, // with the player
                    ..Default::default()
                };
            },
            Self::Playback => |settings| {
                settings.history = Default::default();
                settings.repeat = Default::default();
                settings.playback = PlaybackSettings {
                    // Only in the player.
                    statistics: settings.playback.statistics,
                    subtitle_timeline: settings.playback.subtitle_timeline,
                    visualizer: settings.playback.visualizer, // with the sound
                    ..Default::default()
                };
            },
            Self::Player => |settings| {
                settings.controls = Default::default();
                settings.window.hide_after = WindowSettings::default().hide_after;
            },
            Self::Video => |settings| {
                settings.video = Default::default();
                settings.picture = Default::default();
            },
            Self::Audio => |settings| {
                settings.audio = Default::default();
                settings.playback.visualizer = Default::default();
            },
            Self::Subtitles => |settings| settings.subtitles = Default::default(),
            Self::Sharing => |settings| settings.sharing = Default::default(),
        })
    }

    pub fn icon(self) -> &'static [u8] {
        match self {
            Self::General => icon!("settings"),
            Self::Interface => icon!("interface"),
            Self::Playback => icon!("playback"),
            Self::Player => icon!("play"),
            Self::Video => icon!("video"),
            Self::Audio => icon!("audio"),
            Self::Subtitles => icon!("subtitles"),
            Self::Controls => icon!("hotkeys"),
            Self::Library => icon!("folder"),
            Self::Sharing => icon!("streaming"),
        }
    }
}
