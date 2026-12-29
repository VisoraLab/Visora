//! The panel over the video, to change how the media is played.

use std::collections::HashMap;

use common::settings::{PictureSettings, PlaybackSettings, Settings, SubtitleSettings};
use engine::VideoInfo;
use gpui::{
    Context, Div, Entity, InteractiveElement as _, IntoElement, ParentElement as _, ScrollAnchor,
    ScrollHandle, Stateful, StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};

use crate::audio_options::AudioOptions;
use crate::controls::Reachable as _;
use crate::icons::icon;
use crate::playback::{Playback, Sleep};
use crate::preferences::Page;
use crate::subtitle_options::SubtitleOptions;
use crate::track_sources::{Input, TrackSources};
use crate::tracks::{self, Tracks};
use crate::video_options::VideoOptions;
use crate::view::{PlayerEvent, PlayerView};
use crate::{controls, motion};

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
    fn settings(self) -> (SettingsTab, &'static str) {
        match self {
            Self::Video => (SettingsTab::Video, "Open Video Settings"),
            Self::Audio => (SettingsTab::Audio, "Open Audio Settings"),
            Self::Subtitles => (SettingsTab::Subtitles, "Open Subtitle Settings"),
        }
    }
}

impl SettingsTab {
    /// The page of all the settings that goes further.
    fn more(self) -> Page {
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
    const TRACKS: [Self; 3] = [
        Self::Tracks(TracksTab::Video),
        Self::Tracks(TracksTab::Audio),
        Self::Tracks(TracksTab::Subtitles),
    ];
    const SETTINGS: [Self; 4] = [
        Self::Settings(SettingsTab::Playback),
        Self::Settings(SettingsTab::Video),
        Self::Settings(SettingsTab::Audio),
        Self::Settings(SettingsTab::Subtitles),
    ];

    /// Those shown together with this one, itself included.
    fn group(self) -> &'static [Self] {
        match self {
            Self::Tracks(_) => &Self::TRACKS,
            Self::Settings(_) => &Self::SETTINGS,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Settings(SettingsTab::Playback) => "Playback",
            Self::Tracks(TracksTab::Video) | Self::Settings(SettingsTab::Video) => "Video",
            Self::Tracks(TracksTab::Audio) | Self::Settings(SettingsTab::Audio) => "Audio",
            Self::Tracks(TracksTab::Subtitles) | Self::Settings(SettingsTab::Subtitles) => {
                "Subtitles"
            }
        }
    }

    fn icon(self) -> &'static [u8] {
        match self {
            Self::Settings(SettingsTab::Playback) => icon!("playback"),
            Self::Tracks(TracksTab::Video) | Self::Settings(SettingsTab::Video) => icon!("video"),
            Self::Tracks(TracksTab::Audio) | Self::Settings(SettingsTab::Audio) => icon!("audio"),
            Self::Tracks(TracksTab::Subtitles) | Self::Settings(SettingsTab::Subtitles) => {
                icon!("subtitles")
            }
        }
    }

    fn scroll_id(self) -> &'static str {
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

/// What the panel remembers once closed, until the application quits.
#[derive(Clone)]
pub struct Memory {
    /// The page of the settings to open.
    pub settings: SettingsTab,
    scrolls: HashMap<Tab, ScrollHandle>,
    /// Where the online tracks start, in the page of the subtitle tracks.
    online: ScrollAnchor,
}

impl Default for Memory {
    fn default() -> Self {
        let subtitles = ScrollHandle::new();
        Self {
            settings: SettingsTab::Playback,
            online: ScrollAnchor::for_handle(subtitles.clone()),
            scrolls: HashMap::from([(Tab::Tracks(TracksTab::Subtitles), subtitles)]),
        }
    }
}

impl Memory {
    /// To be called when the user opens a page.
    pub fn opened(&mut self, tab: Tab) {
        if let Tab::Settings(settings) = tab {
            self.settings = settings;
        }
        self.scrolls.entry(tab).or_default();
    }

    /// To be given to the title of the online tracks, which can then be
    /// scrolled to the top of the page.
    pub fn online_anchor(&self) -> ScrollAnchor {
        self.online.clone()
    }

    /// How far a page is scrolled.
    fn scroll(&self, tab: Tab) -> ScrollHandle {
        self.scrolls.get(&tab).cloned().unwrap_or_default()
    }
}

/// What a tab shows.
pub enum Content {
    /// `None` if the media has no video.
    Video(Option<VideoInfo>),
    /// Their clicks go to the entity.
    Tracks(Tracks, Entity<TrackSources>),
    Playback(Playback),
    VideoOptions(VideoOptions),
    AudioOptions(AudioOptions),
    SubtitleOptions(SubtitleOptions),
}

pub fn panel(
    active: Tab,
    content: &Content,
    memory: &Memory,
    sleep: Option<&Sleep>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let rows = match content {
        Content::Playback(playback) => playback.rows(sleep, cx),
        Content::Video(info) => tracks::video(info.as_ref(), Input::KeyboardAndMouse),
        Content::Tracks(tracks, sources) => tracks.rows(sources, cx).rows,
        Content::VideoOptions(options) => options.rows(cx),
        Content::AudioOptions(options) => options.rows(cx),
        Content::SubtitleOptions(options) => options.rows(cx),
    };

    let group = active.group();
    let index = group.iter().position(|&tab| tab == active);
    let tabs: Vec<_> = (group.iter())
        .map(|&tab| {
            controls::tab(
                tab.name(),
                tab.icon(),
                tab == active,
                cx,
                move |view: &mut PlayerView, window, cx| view.show_panel(Some(tab), window, cx),
            )
        })
        .collect();
    let group_id = match active {
        Tab::Tracks(_) => "tracks-tab",
        Tab::Settings(_) => "settings-tab",
    };

    let panel = div()
        .id("panel")
        .w(px(420.0))
        .h(px(400.0))
        // In a small window, no larger than the video.
        .max_w_full()
        .max_h_full()
        .flex()
        .flex_col()
        .rounded(px(12.0))
        .overflow_hidden()
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .text_sm()
        .occlude()
        .child(
            div()
                .flex_none()
                .h(px(40.0))
                .px_3()
                .bg(rgb(theme::SURFACE_100))
                .child(controls::tabs(group_id, index.unwrap_or_default(), tabs)),
        )
        .child(
            div()
                .id(active.scroll_id())
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&memory.scroll(active))
                .px_3()
                .py_2()
                // Again for each tab, as it is in an element with another id.
                .child(motion::appear("tab-appears", div().children(rows))),
        )
        .child(footer(active, cx));
    motion::rise("panel-rises", panel)
}

/// Where to go from a tab, and how to undo what was done there.
fn footer(active: Tab, cx: &mut Context<PlayerView>) -> Div {
    let footer = div()
        .flex_none()
        .h(px(40.0))
        .flex()
        .border_t_1()
        .border_color(rgb(theme::BORDER))
        .text_color(rgb(theme::MUTED));
    match active {
        Tab::Tracks(tab) => {
            let (settings, name) = tab.settings();
            footer.child(
                footer_button("track-settings", icon!("playback-settings"), name)
                    .reachable()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.show_panel(Some(Tab::Settings(settings)), window, cx);
                    })),
            )
        }
        Tab::Settings(tab) => {
            let page = tab.more();
            footer
                .child(
                    footer_button("reset-settings", icon!("replay"), "Reset to Default")
                        .border_r_1()
                        .border_color(rgb(theme::BORDER))
                        .reachable()
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.reset(tab, window, cx);
                        })),
                )
                .child(
                    footer_button("more-settings", icon!("settings"), "Open Advanced Settings")
                        .reachable()
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(PlayerEvent::MoreSettings(page));
                        })),
                )
        }
    }
}

/// Takes its share of the bottom of the panel.
fn footer_button(id: &'static str, icon: &'static [u8], name: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_auto()
        .min_w_0()
        .px_2()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
        .child(controls::glyph(icon, theme::MUTED))
        .child(div().min_w_0().truncate().child(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equalizer::Preset;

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
