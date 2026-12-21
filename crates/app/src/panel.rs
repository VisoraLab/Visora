//! The panel over the video, to change how the media is played.

use engine::VideoInfo;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};

use crate::icons::icon;
use crate::playback::{Playback, Sleep};
use crate::tracks::{self, Tracks};
use crate::view::PlayerView;
use crate::{controls, theme};

/// A part of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Playback,
    Video,
    Audio,
    Subtitles,
}

impl Tab {
    const ALL: [Self; 4] = [Self::Playback, Self::Video, Self::Audio, Self::Subtitles];

    pub fn name(self) -> &'static str {
        match self {
            Self::Playback => "Playback",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Subtitles => "Subtitles",
        }
    }

    pub fn icon(self) -> &'static [u8] {
        match self {
            Self::Playback => icon!("playback"),
            Self::Video => icon!("video"),
            Self::Audio => icon!("audio"),
            Self::Subtitles => icon!("subtitles"),
        }
    }
}

/// What a tab shows.
pub enum Content {
    Playback(Playback),
    /// `None` if the media has none.
    Video(Option<VideoInfo>),
    Audio(Tracks),
    Subtitles(Tracks),
}

impl Content {
    fn tab(&self) -> Tab {
        match self {
            Self::Playback(_) => Tab::Playback,
            Self::Video(_) => Tab::Video,
            Self::Audio(_) => Tab::Audio,
            Self::Subtitles(_) => Tab::Subtitles,
        }
    }
}

pub fn panel(
    content: &Content,
    sleep: Option<&Sleep>,
    cx: &mut Context<PlayerView>,
) -> impl IntoElement {
    let active = content.tab();
    let rows = match content {
        Content::Playback(playback) => playback.rows(sleep, cx),
        Content::Video(info) => tracks::video(info.as_ref()),
        Content::Audio(tracks) | Content::Subtitles(tracks) => tracks.rows(cx),
    };

    div()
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
                .flex()
                .bg(rgb(theme::SURFACE_100))
                .children(Tab::ALL.map(|tab| {
                    controls::tab(
                        tab.name(),
                        tab.icon(),
                        tab == active,
                        cx,
                        move |view: &mut PlayerView, window, cx| {
                            view.show_panel(Some(tab), window, cx);
                        },
                    )
                })),
        )
        .child(
            div()
                // Each has its own scroll position.
                .id(match active {
                    Tab::Playback => "playback-options",
                    Tab::Video => "video-list",
                    Tab::Audio => "audio-list",
                    Tab::Subtitles => "subtitle-list",
                })
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_3()
                .py_2()
                .children(rows),
        )
        .child(
            div()
                .flex_none()
                .m_3()
                .h(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(rgb(theme::SURFACE_100))
                .text_color(rgb(theme::MUTED))
                .opacity(0.5) // there are none yet
                .child("Show Preferences"),
        )
}
