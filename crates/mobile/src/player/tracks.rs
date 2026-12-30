//! The panel of the tracks, beside the video in full screen, which shrinks to leave
//! it room: a column on its right when the phone is held sideways, below it otherwise;
//! over the queue under the box of the video. A tab for the subtitles, one for the
//! audio, as on the desktop.

use std::cell::Cell;

use gpui::{
    Context, DispatchPhase, Div, Pixels, ScrollEvent, ScrollHandle, Size, Stateful, TouchPhase,
    Window, canvas, div, prelude::*, px, rgb,
};
use ui::controls;
use ui::icons::icon;
use ui::online_subtitles::{Known, Rows};
use ui::tracks::{TrackRows, Tracks};

use super::{PlayerView, touch_area};
use crate::size;

/// The height of the tabs, which a finger slides to take the panel away.
pub const TABS_HEIGHT: Pixels = size::TOUCH;

/// The width of the column, at least.
const SMALLEST_WIDTH: f32 = 340.0;

/// Keeps a row of the list where it is on screen while rows come and go above it:
/// the title of the online tracks, above which a downloaded file joins the external
/// tracks.
#[derive(Default)]
pub struct KeptRow {
    /// Its index in the last frame.
    index: Cell<Option<usize>>,
}

/// A tab of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Subtitles,
    Audio,
}

/// Where the panel is, and how much room it takes once open.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// On the right of the video in full screen, sideways: its width.
    Beside(Pixels),
    /// Under the video: in full screen upright, or under its box. Its height.
    Under(Pixels),
}

impl Place {
    /// In full screen, in a window of `viewport`.
    pub fn of(landscape: bool, viewport: Size<Pixels>) -> Self {
        match landscape {
            true => Self::Beside(extent(true, viewport)),
            false => Self::Under(extent(false, viewport)),
        }
    }

    /// Its width beside the video, or its height under it.
    pub fn extent(self) -> Pixels {
        match self {
            Self::Beside(extent) | Self::Under(extent) => extent,
        }
    }
}

impl KeptRow {
    /// To be called for each frame, before the list is laid out, with the index of the
    /// row in this one: if it moved, it is put back at the same distance from the top.
    /// Left below the list, it lets the rows above it stay instead.
    pub fn keep(&self, index: Option<usize>, scroll: &ScrollHandle) {
        let (Some(previous), Some(index)) = (self.index.replace(index), index) else {
            return;
        };
        if previous == index {
            return;
        }
        let Some(bounds) = scroll.bounds_for_item(previous) else {
            return;
        };
        let viewport = scroll.bounds();
        let distance = bounds.top() + scroll.offset().y - viewport.top();
        if distance < viewport.size.height {
            scroll.set_logical_scroll_top(index, distance);
        }
    }
}

/// The panel, on `tab`, at `place`. `shown`, from 0 to 1, slides it in, from the
/// right or from the bottom.
pub fn panel(
    view: &PlayerView,
    tab: Tab,
    place: Place,
    shown: f32,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let safe = window.insets().safe_area;
    let TrackRows { rows, online } = rows(view, tab, cx);
    view.kept_row.keep(online, &view.tracks_scroll);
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
    // Before the list, which would scroll: a finger sliding the panel away anywhere on
    // it pushes it, as on the tabs.
    let pushed = {
        let entity = cx.entity();
        canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                let view = entity.downgrade();
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let taken = view
                        .update(cx, |view, cx| view.tracks_pushed(event, bounds, window, cx))
                        .unwrap_or(false);
                    if taken {
                        cx.stop_propagation();
                        // What the finger pushed does not fling.
                        if event.touch_phase == TouchPhase::Ended {
                            window.prevent_default();
                        }
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    };
    let content = div()
        .relative()
        .flex()
        .flex_col()
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .map(|panel| match place {
            Place::Beside(width) => panel
                .flex_none()
                .h_full()
                .w(width)
                .pt(safe.top)
                .pb(safe.bottom)
                .pr(safe.right)
                .border_l_1()
                .border_color(rgb(theme::BORDER)),
            Place::Under(height) => panel
                .flex_none()
                .w_full()
                .h(height)
                .pb(safe.bottom)
                .border_t_1()
                .border_color(rgb(theme::BORDER)),
        })
        .child(pushed)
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
    match place {
        // Its content keeps its width: only what is seen of it grows.
        Place::Beside(width) => area.flex_none().h_full().w(width * shown).child(content),
        Place::Under(height) => area.flex_none().w_full().h(height * shown).child(content),
    }
}

/// The rows of `tab`, those of the panel of the desktop.
fn rows(view: &PlayerView, tab: Tab, cx: &mut Context<PlayerView>) -> TrackRows {
    let media = view.media.as_ref();
    let player = media.map(|media| &media.player);
    let tracks = match tab {
        Tab::Audio => Tracks::audio(player),
        Tab::Subtitles => {
            let tracks = ui::track_sources::files(player);
            let downloaded = media.into_iter().flat_map(|media| &media.chosen.downloaded);
            let known = Known::new(downloaded, &tracks);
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
