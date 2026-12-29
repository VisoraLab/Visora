//! The pages of the settings.

use common::settings::{PlaybackSettings, Settings};

use crate::icons::icon;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Interface,
    Privacy,
    Playback,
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
        ("App", &[Self::General, Self::Interface, Self::Privacy]),
        (
            "Media",
            &[Self::Playback, Self::Video, Self::Audio, Self::Subtitles],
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
            Self::Privacy => "Privacy",
            Self::Playback => "Playback",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Subtitles => "Subtitles",
            Self::Controls => "Controls",
            Self::Library => "Library",
            Self::Sharing => "Sharing",
        }
    }

    /// Gives their first value to the settings of the page. `None` for the page
    /// that already resets all of them.
    pub fn reset(self) -> Option<fn(&mut Settings)> {
        Some(match self {
            Self::General => return None,
            Self::Interface => |settings| settings.window = Default::default(),
            Self::Privacy => {
                |settings| settings.history.remember = Settings::default().history.remember
            }
            Self::Playback => |settings| {
                settings.history.resume = Settings::default().history.resume;
                settings.repeat = Default::default();
                settings.playback = PlaybackSettings {
                    statistics: settings.playback.statistics, // on the general page
                    visualizer: settings.playback.visualizer, // with the sound
                    ..Default::default()
                };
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
            Self::Controls => |settings| settings.controls = Default::default(),
            Self::Library => |settings| {
                let library = Settings::default().library;
                settings.library.folders_full = library.folders_full;
                settings.library.folders_panel = library.folders_panel;
                settings.library.recent = library.recent;
            },
            Self::Sharing => |settings| settings.sharing = Default::default(),
        })
    }

    pub fn icon(self) -> &'static [u8] {
        match self {
            Self::General => icon!("settings"),
            Self::Interface => icon!("interface"),
            Self::Privacy => icon!("privacy"),
            Self::Playback => icon!("playback"),
            Self::Video => icon!("video"),
            Self::Audio => icon!("audio"),
            Self::Subtitles => icon!("subtitles"),
            Self::Controls => icon!("hotkeys"),
            Self::Library => icon!("folder"),
            Self::Sharing => icon!("streaming"),
        }
    }
}
