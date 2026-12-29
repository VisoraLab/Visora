//! The queue: in full screen, over the bottom of the video, pulled up by a finger
//! sliding up the middle, pushed back down by a finger sliding down anywhere; upright,
//! under the box of the video. In landscape, a row of cards with the picture of each media; in
//! portrait, a list of their names.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, Context, DispatchPhase, Div, Hsla, ObjectFit, Pixels, ScrollEvent, ScrollHandle,
    Stateful, TouchPhase, Window, canvas, div, img, linear_color_stop, linear_gradient, point,
    prelude::*, px, relative, rgb, rgba,
};
use ui::controls::glyph;
use ui::icons::icon;

use super::{PlayerEvent, PlayerView, touch_area};
use crate::size;

/// The width of a card, and of its picture.
const CARD_WIDTH: Pixels = px(224.0);
/// Between two cards.
const CARD_GAP: Pixels = px(12.0);

/// How far down a finger must push the queue to close it, in fraction of its height.
pub const CLOSE_AT: f32 = 0.3;
/// How far the queue rises before the buttons of the controls are gone, in fraction of
/// its way: they are back only as it ends going down.
pub const BUTTONS_GONE: f32 = 0.3;
/// How dark the shade is at the top of the screen, under the title; in the middle,
/// where the video is still to be seen; and at the bottom, under the names of the
/// cards.
const SHADE_TOP: u8 = 0xC0;
const SHADE_MIDDLE: u8 = 0x80;
const SHADE_BOTTOM: u8 = 0xE6;

/// The height of a row of the list, in portrait.
const ROW_HEIGHT: Pixels = size::TOUCH;

/// The height of the sheet once open, in a window of `viewport`. In landscape: a
/// picture in 16:9, two lines of name and the margins. In portrait, a list over most
/// of the screen.
pub fn height(viewport: gpui::Size<Pixels>) -> Pixels {
    match viewport.width > viewport.height {
        true => (CARD_WIDTH * 9.0 / 16.0 + px(84.0)).min(viewport.height * 0.8),
        false => viewport.height * 0.6,
    }
}

/// Darkens the video under the sheet as much as it is open, `shown` from 0 to 1, and
/// takes its touches: a tap closes the queue, a finger sliding down pushes it down.
pub fn shade(shown: f32, finger: Rc<Cell<bool>>, cx: &mut Context<PlayerView>) -> Div {
    let entity = cx.entity();
    div()
        .absolute()
        .inset_0()
        // Darker at the top and the bottom, where the title and the cards are read.
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .opacity(shown)
                .child(div().w_full().h(relative(0.5)).bg(linear_gradient(
                    180.0,
                    linear_color_stop(dark(SHADE_TOP), 0.0),
                    linear_color_stop(dark(SHADE_MIDDLE), 1.0),
                )))
                .child(div().w_full().h(relative(0.5)).bg(linear_gradient(
                    180.0,
                    linear_color_stop(dark(SHADE_MIDDLE), 0.0),
                    linear_color_stop(dark(SHADE_BOTTOM), 1.0),
                ))),
        )
        .child(
            touch_area(finger, move |event, _, window, cx| {
                entity.update(cx, |view, cx| view.queue_dragged(event, window, cx));
            })
            .absolute()
            .inset_0(),
        )
}

/// The queue, risen by `shown`, from 0 to 1: sideways, cards right over the video;
/// upright, a list on a sheet. A finger sliding down on it pushes it down; along it,
/// it scrolls it.
pub fn sheet(
    view: &PlayerView,
    shown: f32,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let safe = window.insets().safe_area;
    let viewport = window.viewport_size();
    let height = height(viewport);
    let landscape = viewport.width > viewport.height;
    let entity = cx.entity();
    let list = list(view, landscape, window, cx);
    div()
        .id("queue")
        .occlude()
        .absolute()
        .left_0()
        .bottom(-height * (1.0 - shown))
        .w_full()
        .h(height)
        .flex()
        .flex_col()
        .pb(safe.bottom)
        .pt_4()
        // Sideways, right over the video; upright, a list on a sheet.
        .when(!landscape, |sheet| {
            sheet.rounded_t(px(16.0)).bg(rgb(theme::SURFACE_200))
        })
        .text_color(rgb(theme::INK))
        // Before the cards, which would scroll.
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    let view = entity.downgrade();
                    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let taken = view
                            .update(cx, |view, cx| view.queue_pushed(event, bounds, window, cx))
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
            .inset_0(),
        )
        .child(list)
}

/// The media of the queue, the one that plays marked: a row of cards in `landscape`,
/// a list of names otherwise.
pub fn list(
    view: &PlayerView,
    landscape: bool,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let safe = window.insets().safe_area;
    let queue = &view.state.read(cx).data().queue;
    let current = queue.current_index();
    let entries: Vec<PathBuf> = (queue.entries().iter())
        .map(|entry| entry.path.clone())
        .collect();
    let items: Vec<AnyElement> = (entries.into_iter().enumerate())
        .map(|(index, path)| {
            let playing = current == Some(index);
            match landscape {
                true => card(view, index, path, playing, cx),
                false => row(index, path, playing, cx),
            }
        })
        .collect();
    div()
        .id("queue-list")
        .flex_1()
        .min_h_0()
        .track_scroll(&view.queue_scroll)
        .flex()
        .map(|list| match landscape {
            true => list
                .overflow_x_scroll()
                .gap(CARD_GAP)
                .pl(safe.left + px(16.0))
                .pr(safe.right + px(16.0)),
            false => list.overflow_y_scroll().flex_col(),
        })
        .children(items)
}

/// Scrolls the queue to the media at `index`: sideways, its card first on the left;
/// upright, its row in sight. Also before the queue was ever drawn: the cards all have
/// the same width, and GPUI keeps the offset within the list.
pub fn scroll_to(scroll: &ScrollHandle, index: usize, sideways: bool) {
    match sideways {
        true => scroll.set_offset(point(-(CARD_WIDTH + CARD_GAP) * index as f32, px(0.0))),
        false => scroll.scroll_to_item(index),
    }
}

/// A media of the queue: its picture, and its name under it.
fn card(
    view: &PlayerView,
    index: usize,
    path: PathBuf,
    playing: bool,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let name = ui::library::name(&path);
    let picture = match view.queue_thumbnails.get(&path) {
        Some(image) => img(image.clone())
            .size_full()
            .object_fit(ObjectFit::Cover)
            .into_any_element(),
        None => glyph(icon!("video"), theme::MUTED)
            .size(px(32.0))
            .into_any_element(),
    };
    div()
        .id(("queue-card", index))
        .flex_none()
        .w(CARD_WIDTH)
        .flex()
        .flex_col()
        .gap_2()
        // Its picture covers any background.
        .active(|style| style.opacity(0.7))
        .on_click(play(path, cx))
        .child(
            div()
                .w_full()
                .h(CARD_WIDTH * 9.0 / 16.0)
                .rounded(px(8.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(theme::SURFACE_300))
                // A thin line around it, to be told from the video.
                .map(|frame| match playing {
                    true => frame.border_2().border_color(rgb(theme::BRAND)),
                    false => frame.border(px(0.5)).border_color(rgb(theme::INK)),
                })
                .child(picture),
        )
        .child(
            div()
                .text_sm()
                .line_clamp(2)
                .when(playing, |name| name.text_color(rgb(theme::BRAND)))
                .child(name),
        )
        .into_any_element()
}

/// A media of the queue, in portrait: its name, and a mark on the one that plays.
fn row(index: usize, path: PathBuf, playing: bool, cx: &mut Context<PlayerView>) -> AnyElement {
    let name = ui::library::name(&path);
    let color = match playing {
        true => theme::BRAND,
        false => theme::INK,
    };
    div()
        .id(("queue-row", index))
        .flex_none()
        .h(ROW_HEIGHT)
        .px_4()
        .flex()
        .items_center()
        .gap_3()
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(play(path, cx))
        .child(
            div()
                .w(size::ROW_ICON)
                .flex()
                .justify_center()
                .when(playing, |mark| {
                    mark.child(glyph(icon!("play"), color).size(size::ROW_ICON))
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgb(color))
                .child(name),
        )
        .into_any_element()
}

/// The color of the scrim, `alpha` opaque.
fn dark(alpha: u8) -> Hsla {
    rgba(theme::SCRIM & !0xff | u32::from(alpha)).into()
}

/// Plays the media at `path`, and closes the queue.
fn play(
    path: PathBuf,
    cx: &mut Context<PlayerView>,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |view, _, _, cx| {
        view.hide_queue(cx);
        cx.emit(PlayerEvent::Play(path.clone()));
    })
}
