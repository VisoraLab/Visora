//! The queue, over the bottom of the video: opened by sliding up from the bottom of
//! the middle, closed by sliding its handle down.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Context, Div, Stateful, Window, div, prelude::*, px, relative, rgb};

use super::{PlayerEvent, PlayerView, touch_area};
use crate::controls::glyph;
use crate::icons::icon;

/// The sheet, with the handle that closes it.
pub fn sheet(
    view: &PlayerView,
    handle: Rc<Cell<bool>>,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let safe = window.insets().safe_area;
    let queue = &view.state.read(cx).data().queue;
    let current = queue.current_index();
    let entries: Vec<_> = queue
        .entries()
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    let entity = cx.entity();
    let rows = entries.into_iter().enumerate().map(|(index, path)| {
        let playing = current == Some(index);
        let name = crate::library::name(&path);
        div()
            .id(("queue-entry", index))
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .min_h(px(52.0))
            .when(playing, |row| row.text_color(rgb(theme::BRAND)))
            .active(|style| style.bg(rgb(theme::SURFACE_300)))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.queue_shown = false;
                cx.emit(PlayerEvent::Play(path.clone()));
                cx.notify();
            }))
            .child(div().w(px(20.0)).when(playing, |mark| {
                mark.child(glyph(icon!("play"), theme::BRAND))
            }))
            .child(div().flex_1().truncate().child(name))
    });
    div()
        .id("queue")
        .occlude()
        .absolute()
        .bottom_0()
        .left_0()
        .w_full()
        .h(relative(0.6))
        .flex()
        .flex_col()
        .pb(safe.bottom)
        .pl(safe.left)
        .pr(safe.right)
        .rounded_t(px(16.0))
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .child(
            div()
                .relative()
                .flex_none()
                .h(px(44.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .child(
                    div()
                        .w(px(40.0))
                        .h(px(4.0))
                        .rounded(px(2.0))
                        .bg(rgb(theme::MUTED)),
                )
                .child(div().text_sm().text_color(rgb(theme::MUTED)).child("Queue"))
                .child(
                    touch_area(handle, move |event, _, _, cx| {
                        entity.update(cx, |view, cx| view.queue_dragged(event, cx));
                    })
                    .absolute()
                    .size_full(),
                ),
        )
        .child(
            div()
                .id("queue-list")
                .flex_1()
                .overflow_y_scroll()
                .children(rows),
        )
}
