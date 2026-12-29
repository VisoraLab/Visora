//! The queue: in full screen, over the bottom of the video, pulled up by a finger
//! sliding up the middle, pushed back down by its handle; upright, under the box of
//! the video. In landscape, a row of cards with the picture of each media; in
//! portrait, a list of their names.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, Context, Div, ObjectFit, Pixels, Stateful, Window, div, img, prelude::*, px, rgb,
    rgba,
};
use ui::controls::glyph;
use ui::icons::icon;

use super::{PlayerEvent, PlayerView, touch_area};
use crate::size;

/// The width of a card, and of its picture.
const CARD_WIDTH: Pixels = px(224.0);
/// The height of the handle, at the top of the sheet.
const HANDLE_HEIGHT: Pixels = px(40.0);

/// The height of a row of the list, in portrait.
const ROW_HEIGHT: Pixels = size::TOUCH;

/// The height of the sheet once open, in a window of `viewport`. In landscape: the
/// handle, a picture in 16:9, two lines of name and the margins. In portrait, a list
/// over most of the screen.
pub fn height(viewport: gpui::Size<Pixels>) -> Pixels {
    match viewport.width > viewport.height {
        true => (HANDLE_HEIGHT + CARD_WIDTH * 9.0 / 16.0 + px(84.0)).min(viewport.height * 0.8),
        false => viewport.height * 0.6,
    }
}

/// Darkens the video under the sheet as much as it is open, `shown` from 0 to 1, and
/// takes its touches: a tap closes the queue.
pub fn shade(shown: f32, cx: &mut Context<PlayerView>) -> Stateful<Div> {
    div()
        .id("queue-shade")
        .occlude()
        .absolute()
        .inset_0()
        .bg(rgba(theme::SCRIM))
        .opacity(shown)
        .on_click(cx.listener(|view, _, _, cx| view.hide_queue(cx)))
}

/// The sheet, risen by `shown`, from 0 to 1, with the handle that closes it.
pub fn sheet(
    view: &PlayerView,
    handle: Rc<Cell<bool>>,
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
        .rounded_t(px(16.0))
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .child(
            div()
                .relative()
                .flex_none()
                .h(HANDLE_HEIGHT)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(px(48.0))
                        .h(px(5.0))
                        .rounded(px(2.0))
                        .bg(rgb(theme::MUTED)),
                )
                .child(
                    touch_area(handle, move |event, _, window, cx| {
                        entity.update(cx, |view, cx| view.queue_dragged(event, window, cx));
                    })
                    .absolute()
                    .inset_0(),
                ),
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
                .gap_3()
                .pl(safe.left + px(16.0))
                .pr(safe.right + px(16.0)),
            false => list.overflow_y_scroll().flex_col(),
        })
        .children(items)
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
                .when(playing, |frame| {
                    frame.border_2().border_color(rgb(theme::BRAND))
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
