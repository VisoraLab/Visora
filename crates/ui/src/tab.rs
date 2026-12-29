//! The tabs of the panel over the video.

use common::settings::{PictureSettings, PlaybackSettings, Settings, SubtitleSettings};

use crate::icons::icon;
use crate::page::Page;

/// A page of the panel. Its tabs only lead to the others of the same group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Tracks(TracksTab),
    Settings(SettingsTab),
}

/// What to choose from in the media.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TracksTab {
    Video,
    Audio,
    Subtitles,
}

/// How the media is played, whatever its tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    Playback,
    Video,
    Audio,
    Subtitles,
}

impl TracksTab {
    /// How tracks of this kind are played, and what leads there.
    pub fn settings(self) -> (SettingsTab, &'static str) {
        match self {
            Self::Video => (SettingsTab::Video, "Open Video Settings"),
            Self::Audio => (SettingsTab::Audio, "Open Audio Settings"),
            Self::Subtitles => (SettingsTab::Subtitles, "Open Subtitle Settings"),
        }
    }
}

impl SettingsTab {
    /// The page of all the settings that goes further.
    pub fn more(self) -> Page {
        match self {
            Self::Playback => Page::Playback,
            Self::Video => Page::Video,
            Self::Audio => Page::Audio,
            Self::Subtitles => Page::Subtitles,
        }
    }

    /// Gives their first value to the settings that this tab shows, and only to
    /// them. The rest of the tab is up to the player.
    pub fn reset(self, settings: &mut Settings) {
        match self {
            Self::Playback => {
                let current = settings.playback;
                settings.playback = PlaybackSettings {
                    speed: current.speed, // that of the next start
                    play_next: current.play_next,
                    ..PlaybackSettings::default()
                };
            }
            Self::Video => settings.picture = PictureSettings::default(),
            Self::Audio => {
                settings.audio.language = None;
                settings.audio.stereo = Default::default();
            }
            Self::Subtitles => {
                let current = &settings.subtitles;
                settings.subtitles = SubtitleSettings {
                    enabled: current.enabled,
                    load_files: current.load_files,
                    search_languages: current.search_languages.clone(),
                    ..SubtitleSettings::default()
                };
            }
        }
    }
}

impl Tab {
    pub const TRACKS: [Self; 3] = [
        Self::Tracks(TracksTab::Video),
        Self::Tracks(TracksTab::Audio),
        Self::Tracks(TracksTab::Subtitles),
    ];
    pub const SETTINGS: [Self; 4] = [
        Self::Settings(SettingsTab::Playback),
        Self::Settings(SettingsTab::Video),
        Self::Settings(SettingsTab::Audio),
        Self::Settings(SettingsTab::Subtitles),
    ];

    /// Those shown together with this one, itself included.
    pub fn group(self) -> &'static [Self] {
        match self {
            Self::Tracks(_) => &Self::TRACKS,
            Self::Settings(_) => &Self::SETTINGS,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Settings(SettingsTab::Playback) => "Playback",
            Self::Tracks(TracksTab::Video) | Self::Settings(SettingsTab::Video) => "Video",
            Self::Tracks(TracksTab::Audio) | Self::Settings(SettingsTab::Audio) => "Audio",
            Self::Tracks(TracksTab::Subtitles) | Self::Settings(SettingsTab::Subtitles) => {
                "Subtitles"
            }
        }
    }

    pub fn icon(self) -> &'static [u8] {
        match self {
            Self::Settings(SettingsTab::Playback) => icon!("playback"),
            Self::Tracks(TracksTab::Video) | Self::Settings(SettingsTab::Video) => icon!("video"),
            Self::Tracks(TracksTab::Audio) | Self::Settings(SettingsTab::Audio) => icon!("audio"),
            Self::Tracks(TracksTab::Subtitles) | Self::Settings(SettingsTab::Subtitles) => {
                icon!("subtitles")
            }
        }
    }

    pub fn scroll_id(self) -> &'static str {
        match self {
            Self::Tracks(TracksTab::Video) => "video-list",
            Self::Tracks(TracksTab::Audio) => "audio-list",
            Self::Tracks(TracksTab::Subtitles) => "subtitle-list",
            Self::Settings(SettingsTab::Playback) => "playback-options",
            Self::Settings(SettingsTab::Video) => "video-options",
            Self::Settings(SettingsTab::Audio) => "audio-options",
            Self::Settings(SettingsTab::Subtitles) => "subtitle-options",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equalizer::Preset;
    use common::settings::Settings;

    #[test]
    fn reset_leaves_what_the_tab_does_not_show() {
        let mut settings = Settings::default();
        settings.playback.play_next = false;
        settings.playback.speed = 1.5;
        settings.audio.equalizer = Preset::Rock.settings();
        settings.subtitles.enabled = false;
        settings.subtitles.load_files = false;
        let hidden = settings.clone();

        settings.playback.statistics = true;
        settings.picture.hue = 90;
        settings.audio.stereo = common::settings::Speakers::Mono;
        settings.subtitles.offset = 20;
        for tab in [
            SettingsTab::Playback,
            SettingsTab::Video,
            SettingsTab::Audio,
            SettingsTab::Subtitles,
        ] {
            tab.reset(&mut settings);
        }
        assert_eq!(settings.playback, hidden.playback);
        assert_eq!(settings.picture, hidden.picture);
        assert_eq!(settings.audio, hidden.audio);
        assert_eq!(settings.subtitles, hidden.subtitles);
    }
}
