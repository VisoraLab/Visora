//! The panel over the video, to change how the media is played.

use std::collections::HashMap;

use engine::VideoInfo;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rgb,
};

use crate::audio_options::AudioOptions;
use crate::icons::icon;
use crate::playback::{Playback, Sleep};
use crate::preferences::Page;
use crate::subtitle_options::SubtitleOptions;
use crate::tracks::{self, Tracks};
use crate::video_options::VideoOptions;
use crate::view::{PlayerEvent, PlayerView};
use crate::{controls, motion, theme};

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

    /// The page of all the settings that goes further.
    fn more(self) -> Option<Page> {
        match self {
            Self::Tracks(_) => None,
            Self::Settings(SettingsTab::Playback) => Some(Page::Playback),
            Self::Settings(SettingsTab::Video) => Some(Page::Video),
            Self::Settings(SettingsTab::Audio) => Some(Page::Audio),
            Self::Settings(SettingsTab::Subtitles) => Some(Page::Subtitles),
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
}

impl Default for Memory {
    fn default() -> Self {
        Self {
            settings: SettingsTab::Playback,
            scrolls: HashMap::new(),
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

    /// How far a page is scrolled.
    fn scroll(&self, tab: Tab) -> ScrollHandle {
        self.scrolls.get(&tab).cloned().unwrap_or_default()
    }
}

/// What a tab shows.
pub enum Content {
    /// `None` if the media has no video.
    Video(Option<VideoInfo>),
    Tracks(Tracks),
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
        Content::Video(info) => tracks::video(info.as_ref()),
        Content::Tracks(tracks) => tracks.rows(cx),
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
        .when_some(active.more(), |panel, page| {
            panel.child(
                div()
                    .id("more-settings")
                    .flex_none()
                    .h(px(40.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(theme::BORDER))
                    .text_color(rgb(theme::MUTED))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(PlayerEvent::MoreSettings(page));
                    }))
                    .child(controls::glyph(icon!("settings"), theme::MUTED))
                    .child("Open Advanced Settings"),
            )
        });
    motion::rise("panel-rises", panel)
}
