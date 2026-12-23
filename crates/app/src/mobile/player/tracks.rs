//! The panel of the tracks, beside the video, which shrinks to leave it room: a
//! column on its right when the phone is held sideways, below it otherwise. A tab for the
//! subtitles, one for the audio, as on the desktop.

use engine::Player;
use gpui::{
    AnyElement, Context, Div, IntoElement, Pixels, SharedString, Size, Stateful, Window, div,
    prelude::*, px, rgb,
};

use super::{PlayerView, touch_area};
use crate::controls::{self, glyph};
use crate::icons::icon;
use crate::tracks::{audio_name, subtitle_name};

/// The height of the tabs, which a finger slides to take the panel away.
pub const TABS_HEIGHT: Pixels = px(48.0);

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

/// The panel, on `tab`. `shown`, from 0 to 1, slides it in, from the right or from
/// the bottom, while the video shrinks.
pub fn panel(
    view: &PlayerView,
    tab: Tab,
    landscape: bool,
    shown: f32,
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
            Tab::Audio => 0,
            Tab::Subtitles => 1,
        },
        vec![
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
        ],
    )
    .h(TABS_HEIGHT)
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
    let width = extent(true, viewport);
    let height = extent(false, viewport);
    let content = div()
        .flex()
        .flex_col()
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .map(|panel| match landscape {
            true => panel
                .flex_none()
                .h_full()
                .w(width)
                .pt(safe.top)
                .pb(safe.bottom)
                .pr(safe.right)
                .border_l_1()
                .border_color(rgb(theme::BORDER)),
            false => panel
                .flex_none()
                .w_full()
                .h(height)
                .pb(safe.bottom)
                .border_t_1()
                .border_color(rgb(theme::BORDER)),
        })
        .child(
            // Over the tabs, which it taps: a finger can also slide the panel away.
            div()
                .relative()
                .flex_none()
                .h(TABS_HEIGHT)
                .child(tabs)
                .child(
                    touch_area(view.touches.tabs.clone(), {
                        let view = cx.entity();
                        move |event, bounds, window, cx| {
                            view.update(cx, |view, cx| {
                                view.tabs_touched(event, bounds, window, cx)
                            });
                        }
                    })
                    .absolute()
                    .inset_0(),
                ),
        )
        .child(list);
    let area = div().id("tracks").occlude().overflow_hidden();
    match landscape {
        // Its content keeps its width: only what is seen of it grows.
        true => area.flex_none().h_full().w(width * shown).child(content),
        false => area.flex_none().w_full().h(height * shown).child(content),
    }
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

/// What the open panel takes from the video: its width in landscape, beside the
/// video, its height in portrait, below it.
pub fn extent(landscape: bool, viewport: Size<Pixels>) -> Pixels {
    match landscape {
        true => px(SMALLEST_WIDTH).max(viewport.width * 0.38),
        false => viewport.height * 0.55,
    }
}
