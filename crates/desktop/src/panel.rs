//! The panel over the video, to change how the media is played.

use std::collections::HashMap;

use engine::VideoInfo;
use gpui::{
    Context, Div, Entity, InteractiveElement as _, IntoElement, ParentElement as _, ScrollAnchor,
    ScrollHandle, Stateful, StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};
use i18n::tr;
use ui::controls::Reachable as _;
use ui::icons::icon;
use ui::sleep_timer::Sleep;
use ui::tab::{SettingsTab, Tab, TracksTab};
use ui::track_sources::{Input, TrackSources};
use ui::tracks::{self, Tracks};
use ui::{controls, motion};

use crate::audio_options::AudioOptions;
use crate::playback::Playback;
use crate::subtitle_options::SubtitleOptions;
use crate::video_options::VideoOptions;
use crate::view::{PlayerEvent, PlayerView};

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
    sleep: &Sleep,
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
                    footer_button("reset-settings", icon!("replay"), tr!("reset-to-default"))
                        .border_r_1()
                        .border_color(rgb(theme::BORDER))
                        .reachable()
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.reset(tab, window, cx);
                        })),
                )
                .child(
                    footer_button(
                        "more-settings",
                        icon!("settings"),
                        tr!("open-advanced-settings"),
                    )
                    .reachable()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(PlayerEvent::MoreSettings(page));
                    })),
                )
        }
    }
}

/// Takes its share of the bottom of the panel.
fn footer_button(id: &'static str, icon: &'static [u8], name: String) -> Stateful<Div> {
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
