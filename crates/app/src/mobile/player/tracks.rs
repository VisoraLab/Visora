//! The panel of the tracks, beside the video, which shrinks to leave it room: a
//! column on its right when the phone is held sideways, below it otherwise. A tab for the
//! subtitles, one for the audio, as on the desktop.

use gpui::{AnyElement, Context, Div, Pixels, Size, Stateful, Window, div, prelude::*, px, rgb};

use super::{PlayerView, touch_area};
use crate::controls;
use crate::icons::icon;
use crate::online_subtitles::{Known, Rows};
use crate::tracks::Tracks;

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
    let rows = rows(view, tab, window, cx);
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
        .track_scroll(&view.tracks_scroll)
        .p_2()
        .children(rows);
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

/// The rows of `tab`, those of the panel of the desktop.
fn rows(
    view: &PlayerView,
    tab: Tab,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> Vec<AnyElement> {
    let media = view.media.as_ref();
    let player = media.map(|media| &media.player);
    let tracks = match tab {
        Tab::Audio => Tracks::audio(player),
        Tab::Subtitles => {
            let known = Known {
                downloaded: (media.into_iter())
                    .flat_map(|media| media.chosen.downloaded.iter().cloned())
                    .collect(),
                typing: view.typing(window, cx),
            };
            let sources = view.sources.read(cx);
            let online = Rows::new(sources, known, cx).map(Box::new);
            Tracks::subtitles(player, sources.refreshes(), online)
        }
    };
    tracks.rows(&view.sources, cx)
}

/// What the open panel takes from the video: its width in landscape, beside the
/// video, its height in portrait, below it.
pub fn extent(landscape: bool, viewport: Size<Pixels>) -> Pixels {
    match landscape {
        true => px(SMALLEST_WIDTH).max(viewport.width * 0.38),
        false => viewport.height * 0.55,
    }
}
