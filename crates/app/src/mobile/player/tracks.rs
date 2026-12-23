//! The panel of the tracks: a column on the right of the video when the phone is
//! held sideways, a sheet over the bottom of the screen otherwise. A tab for the
//! subtitles, one for the audio, as on the desktop.

use engine::Player;
use gpui::{
    AnyElement, Context, Div, IntoElement, SharedString, Stateful, Window, div, prelude::*, px,
    relative, rgb,
};

use super::PlayerView;
use crate::controls::{self, glyph};
use crate::icons::icon;
use crate::tracks::{audio_name, subtitle_name};

/// The width of the column, at least.
const SMALLEST_WIDTH: f32 = 300.0;

/// A tab of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Subtitles,
    Audio,
}

/// A choice in a tab.
struct Row {
    name: SharedString,
    selected: bool,
    enabled: bool,
    choose: Choice,
}

#[derive(Clone, Copy)]
enum Choice {
    Subtitles(Option<engine::subtitles::TrackId>),
    Audio(Option<engine::AudioTrackId>),
}

/// The panel, on `tab`.
pub fn panel(
    view: &PlayerView,
    tab: Tab,
    landscape: bool,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let viewport = window.viewport_size();
    let safe = window.insets().safe_area;
    let rows = view
        .media
        .as_ref()
        .map(|media| rows(&media.player, tab))
        .unwrap_or_default();
    let tabs = controls::tabs(
        "track-tabs",
        match tab {
            Tab::Subtitles => 0,
            Tab::Audio => 1,
        },
        vec![
            controls::tab(
                "Subtitles",
                icon!("subtitles"),
                tab == Tab::Subtitles,
                cx,
                |view, _, cx| {
                    view.panel = Some(Tab::Subtitles);
                    cx.notify();
                },
            ),
            controls::tab(
                "Audio",
                icon!("audio"),
                tab == Tab::Audio,
                cx,
                |view, _, cx| {
                    view.panel = Some(Tab::Audio);
                    cx.notify();
                },
            ),
        ],
    )
    .h(px(48.0))
    .flex_none();
    let list = div()
        .id("track-list")
        .flex_1()
        .overflow_y_scroll()
        .py_2()
        .children(
            rows.into_iter()
                .enumerate()
                .map(|(index, row)| row_element(index, row, cx)),
        );
    div()
        .id("tracks")
        .occlude()
        .flex()
        .flex_col()
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .map(|panel| match landscape {
            true => panel
                .flex_none()
                .h_full()
                .w(px(SMALLEST_WIDTH).max(viewport.width * 0.38))
                .pt(safe.top)
                .pb(safe.bottom)
                .pr(safe.right)
                .border_l_1()
                .border_color(rgb(theme::BORDER)),
            false => panel
                .absolute()
                .bottom_0()
                .left_0()
                .w_full()
                .h(relative(0.55))
                .pb(safe.bottom)
                .rounded_t(px(16.0)),
        })
        .child(
            div()
                .flex()
                .items_center()
                .child(div().flex_1().child(tabs))
                .child(super::controls::round_button(
                    "close-tracks",
                    icon!("close"),
                    px(48.0),
                    cx,
                    |view, _, cx| {
                        view.panel = None;
                        cx.notify();
                    },
                )),
        )
        .child(list)
}

/// The choices of `tab`, "None" first.
fn rows(player: &Player, tab: Tab) -> Vec<Row> {
    match tab {
        Tab::Subtitles => {
            let selected = player.subtitle_track();
            let none = Row {
                name: "None".into(),
                selected: selected.is_none(),
                enabled: true,
                choose: Choice::Subtitles(None),
            };
            let tracks = player.subtitle_tracks().map(|track| Row {
                name: subtitle_name(track),
                selected: selected == Some(track.id),
                enabled: track.supported,
                choose: Choice::Subtitles(Some(track.id)),
            });
            std::iter::once(none).chain(tracks).collect()
        }
        Tab::Audio => {
            let selected = player.audio_track();
            let none = Row {
                name: "None".into(),
                selected: selected.is_none(),
                enabled: player.can_disable_audio(),
                choose: Choice::Audio(None),
            };
            let can_play = player.has_sound_card();
            let tracks = player.audio_tracks().map(|track| Row {
                name: audio_name(track),
                selected: selected == Some(track.id),
                enabled: can_play && track.supported,
                choose: Choice::Audio(Some(track.id)),
            });
            std::iter::once(none).chain(tracks).collect()
        }
    }
}

fn row_element(index: usize, row: Row, cx: &mut Context<PlayerView>) -> AnyElement {
    let Row {
        name,
        selected,
        enabled,
        choose,
    } = row;
    div()
        .id(("track", index))
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .min_h(px(48.0))
        .when(selected, |row| row.text_color(rgb(theme::BRAND)))
        .when(!enabled, |row| {
            row.text_color(rgb(theme::MUTED)).opacity(0.5)
        })
        .when(enabled, |row| {
            row.active(|style| style.bg(rgb(theme::SURFACE_300)))
                .on_click(cx.listener(move |view, _, window, cx| match choose {
                    Choice::Subtitles(track) => view.select_subtitles(track, window, cx),
                    Choice::Audio(track) => view.select_audio(track, window, cx),
                }))
        })
        .child(div().w(px(20.0)).when(selected, |mark| {
            mark.child(glyph(icon!("check-active"), theme::BRAND))
        }))
        .child(div().flex_1().truncate().child(name))
        .into_any_element()
}
