//! The pages of the settings.

use common::settings::{PlaybackSettings, Settings, WindowSettings};
use i18n::tr;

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

/// What pages have in common, written above them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    App,
    Media,
    System,
}

impl Group {
    pub fn name(self) -> String {
        match self {
            Self::App => tr!("pages-app"),
            Self::Media => tr!("pages-media"),
            Self::System => tr!("pages-system"),
        }
    }
}

impl Page {
    /// By group of the sidebar.
    pub const GROUPS: [(Group, &[Self]); 3] = [
        (Group::App, &[Self::General, Self::Interface]),
        (
            Group::Media,
            &[
                Self::Playback,
                Self::Player,
                Self::Video,
                Self::Audio,
                Self::Subtitles,
            ],
        ),
        (
            Group::System,
            &[Self::Controls, Self::Library, Self::Sharing],
        ),
    ];

    pub fn all() -> impl Iterator<Item = Self> {
        (Self::GROUPS.into_iter()).flat_map(|(_, pages)| pages.iter().copied())
    }

    pub fn name(self) -> String {
        match self {
            Self::General => tr!("page-general"),
            Self::Interface => tr!("page-interface"),
            Self::Playback => tr!("playback"),
            Self::Player => tr!("page-player"),
            Self::Video => tr!("video"),
            Self::Audio => tr!("audio"),
            Self::Subtitles => tr!("subtitles"),
            Self::Controls => tr!("page-controls"),
            Self::Library => tr!("library"),
            Self::Sharing => tr!("sharing"),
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
