//! The panel of the tracks, beside the video in full screen, which shrinks to leave
//! it room: a column on its right when the phone is held sideways, below it otherwise;
//! over the queue under the box of the video. A tab for the audio, one for the
//! subtitles, as on the desktop, and one for the options of playback.

use std::cell::Cell;

use gpui::{Context, Div, Pixels, ScrollHandle, Size, Stateful, Window, div, prelude::*, px, rgb};
use ui::controls;
use ui::icons::icon;
use ui::online_subtitles::{Known, Rows};
use ui::tracks::{TrackRows, Tracks};

use super::{Page, PlayerView, options, push_area, touch_area};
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
    Audio,
    Subtitles,
    /// The options of playback, whose button is the gear rather than the subtitles.
    Playback,
}

/// Where the panel is, and how much room it takes once open.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// On the right of the video in full screen, sideways: its width.
    Beside(Pixels),
    /// Under the video, where its box ends: under the box, or in full screen upright,
    /// where the video shrinks to the box. Its height.
    Under(Pixels),
}

impl Tab {
    /// In the order of the tabs.
    pub const ALL: [Self; 3] = [Self::Audio, Self::Subtitles, Self::Playback];

    /// Opened by the button of the subtitles, rather than by the gear.
    pub fn is_tracks(self) -> bool {
        match self {
            Self::Audio | Self::Subtitles => true,
            Self::Playback => false,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Audio => "Audio",
            Self::Subtitles => "Subtitles",
            Self::Playback => "Playback",
        }
    }

    fn icon(self) -> &'static [u8] {
        match self {
            Self::Audio => icon!("audio"),
            Self::Subtitles => icon!("subtitles"),
            Self::Playback => icon!("settings"),
        }
    }
}

impl Place {
    /// Beside the video in full screen sideways, in a window of `viewport`.
    pub fn beside(viewport: Size<Pixels>) -> Self {
        Self::Beside(px(SMALLEST_WIDTH).max(viewport.width * 0.38))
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
    let header = match tab {
        Tab::Playback => options::header(view, cx),
        Tab::Audio | Tab::Subtitles => None,
    };
    view.kept_row.keep(online, &view.tracks_scroll);
    let tabs = controls::tabs(
        "track-tabs",
        Tab::ALL.iter().position(|&each| each == tab).unwrap_or(0),
        Tab::ALL
            .iter()
            .map(|&each| {
                controls::tab(
                    each.name(),
                    each.icon(),
                    each == tab,
                    cx,
                    move |view, _, cx| {
                        view.open_tab(each);
                        cx.notify();
                    },
                )
            })
            .collect(),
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
    // it pushes it, as on the tabs. Sliding up, it pushes a tall video first.
    let pushed = {
        let entity = cx.entity().downgrade();
        push_area(move |event, inside, window, cx| {
            let taken = entity.update(cx, |view, cx| {
                if view.tracks_pushed(event, inside, window, cx) {
                    return true;
                }
                if view.page_pushed(Page::Panel, event, inside, window, cx) {
                    // Not as what pushes the panel: it flings on, to the list.
                    cx.stop_propagation();
                }
                false
            });
            taken.unwrap_or(false)
        })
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
        .when_some(header, |panel, header| {
            panel.child(div().flex_none().p_2().pb_0().child(header))
        })
        .child(list);
    let area = div().id("tracks").occlude().overflow_hidden();
    match place {
        // Its content keeps its width: only what is seen of it grows.
        Place::Beside(width) => area.flex_none().h_full().w(width * shown).child(content),
        Place::Under(height) => area.flex_none().w_full().h(height * shown).child(content),
    }
}

/// The rows of `tab`: for the tracks, those of the panel of the desktop.
fn rows(view: &PlayerView, tab: Tab, cx: &mut Context<PlayerView>) -> TrackRows {
    let media = view.media.as_ref();
    let player = media.map(|media| &media.player);
    let tracks = match tab {
        Tab::Audio => Tracks::audio(player),
        Tab::Playback => {
            return TrackRows {
                rows: options::rows(view, cx),
                online: None,
            };
        }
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
