//! The controls over the video: shrink, the title and lock at the top, play in the
//! middle, and at the bottom the time, full screen, the tracks, the options and a thin
//! timeline, which only moves under a finger that slides from where playback is.
//! Smaller over the video in its box, which has no title: it is under the box.

use gpui::{
    Axis, Context, Div, Edges, ElementId, Pixels, Stateful, Window, div, prelude::*, px, relative,
    rgb, rgba,
};
use ui::controls::glyph;
use ui::icons::icon;
use ui::layout;

use super::{Placement, PlayerView, Tab};
use crate::gesture::Room;
use crate::java;
use crate::touch::{long_press_area, slide_area};

/// The size of the round buttons over the video.
pub const BUTTON: Pixels = px(52.0);
/// The size of the play button, in the middle.
const PLAY: Pixels = px(88.0);
/// The same, over the video in its box.
const SMALL_BUTTON: Pixels = px(40.0);
const SMALL_PLAY: Pixels = px(64.0);
/// The height that takes the finger on the timeline, larger than its line.
const TIMELINE_HEIGHT: Pixels = px(40.0);
/// The same, at the bottom of the box of the video.
const SMALL_TIMELINE_HEIGHT: Pixels = px(28.0);
/// Between the timeline and the bottom of the screen, away from the gestures of the
/// system.
const ABOVE_BOTTOM: Pixels = px(20.0);

/// Over the whole video in `room`: under the safe area of the screen, or over the box.
/// Without `title`, its place is left empty, for [`title_bar`] to draw it elsewhere.
pub fn overlay(
    view: &PlayerView,
    room: Room,
    title: bool,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> Div {
    let (safe, button, play_size, above_bottom) = sizes(room, window);
    let lock = round_button(
        "lock",
        match view.locked {
            true => icon!("lock"),
            false => icon!("lock-open"),
        },
        button,
        cx,
        |view, window, cx| view.toggle_lock(window, cx),
    )
    .bg(rgba(theme::BUTTON_SCRIM));
    let area = area(safe);
    if view.locked {
        return area.child(top_bar(safe).justify_end().child(lock));
    }
    let position = view.scrub.map(|scrub| scrub.to).or_else(|| view.position());
    let duration = view.duration();
    let time = match (position, duration) {
        (Some(position), Some(duration)) if view.time_left => {
            let left = (duration - position).max(0.0);
            format!("−{} / {}", layout::time(left), layout::time(duration))
        }
        (Some(position), Some(duration)) => {
            format!("{} / {}", layout::time(position), layout::time(duration))
        }
        (Some(position), None) => layout::time(position),
        _ => String::new(),
    };
    let done = position
        .zip(duration)
        .map(|(position, duration)| (position / duration.max(f64::EPSILON)).clamp(0.0, 1.0) as f32);
    let play = match (view.ended, view.is_playing()) {
        (true, _) => icon!("replay"),
        (false, true) => icon!("pause"),
        (false, false) => icon!("play"),
    };
    area.child(
        top_bar(safe)
            .items_center()
            .gap_2()
            .child(
                round_button(
                    "shrink",
                    icon!("chevron-down"),
                    button,
                    cx,
                    |view, _, cx| view.put_away(cx),
                )
                .bg(rgba(theme::BUTTON_SCRIM)),
            )
            .child(middle(view, room, title, cx))
            .child(lock),
    )
    .child(
        div().flex().justify_center().child(
            round_button("play", play, play_size, cx, |view, window, cx| {
                match view.ended {
                    true => view.replay(window, cx),
                    false => view.toggle_play(window, cx),
                }
            })
            .bg(rgba(theme::BUTTON_SCRIM)),
        ),
    )
    .child(
        div()
            .flex()
            .flex_col()
            .px_3()
            .pb(safe.bottom + above_bottom)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        // A tap shows the time left instead, and back.
                        div()
                            .id("time")
                            .occlude()
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.time_left = !view.time_left;
                                view.show_controls(window, cx);
                            }))
                            .text_sm()
                            .text_color(rgb(theme::INK))
                            // On a card, to be read over any picture.
                            .px_2()
                            .py_1()
                            .rounded(px(8.0))
                            .bg(rgba(theme::BUTTON_SCRIM))
                            .active(|style| style.bg(rgb(theme::SURFACE_300)))
                            .child(time),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_3()
                            .child(
                                round_button(
                                    "full-screen",
                                    match view.placement {
                                        Placement::Full(_) => icon!("fullscreen-active"),
                                        Placement::Watch | Placement::Mini => icon!("fullscreen"),
                                    },
                                    button,
                                    cx,
                                    |view, window, cx| view.toggle_full_screen(window, cx),
                                )
                                .bg(rgba(theme::BUTTON_SCRIM)),
                            )
                            .child(
                                round_button(
                                    "tracks",
                                    match view.panel.is_some_and(Tab::is_tracks) {
                                        true => icon!("subtitles-active"),
                                        false => icon!("subtitles"),
                                    },
                                    button,
                                    cx,
                                    |view, window, cx| {
                                        view.toggle_panel(Tab::Subtitles, window, cx)
                                    },
                                )
                                .bg(rgba(theme::BUTTON_SCRIM)),
                            )
                            .child(
                                round_button(
                                    "options",
                                    match view.panel {
                                        Some(Tab::Playback) => icon!("settings-active"),
                                        Some(Tab::Audio | Tab::Subtitles) | None => {
                                            icon!("settings")
                                        }
                                    },
                                    button,
                                    cx,
                                    |view, window, cx| view.toggle_panel(Tab::Playback, window, cx),
                                )
                                .bg(rgba(theme::BUTTON_SCRIM)),
                            ),
                    ),
            )
            .child(timeline(view, done, room, cx)),
    )
}

/// The title of the controls alone, where [`overlay`] draws it, for it to stay over
/// what covers the rest of them.
pub fn title_bar(
    view: &PlayerView,
    room: Room,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> Div {
    let (safe, button, _, _) = sizes(room, window);
    area(safe).child(
        top_bar(safe)
            .items_center()
            .gap_2()
            // The room of the buttons beside it.
            .child(div().flex_none().size(button))
            .child(middle(view, room, true, cx))
            .child(div().flex_none().size(button)),
    )
}

/// The safe area, and the size of the buttons, of play and of the room under the
/// timeline, in `room`.
fn sizes(room: Room, window: &Window) -> (Edges<Pixels>, Pixels, Pixels, Pixels) {
    match room {
        Room::Screen | Room::UprightScreen => {
            (window.insets().safe_area, BUTTON, PLAY, ABOVE_BOTTOM)
        }
        Room::Box => (Edges::default(), SMALL_BUTTON, SMALL_PLAY, Pixels::ZERO),
    }
}

/// Where the controls are laid out, inside the `safe` area.
fn area(safe: Edges<Pixels>) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .justify_between()
        .pl(safe.left)
        .pr(safe.right)
}

/// The row at the top. The same locked or not, for the lock to stay under the finger.
fn top_bar(safe: Edges<Pixels>) -> Div {
    div().flex().p_2().pt(safe.top + px(8.0))
}

/// Between the buttons of the top, which keep their place when it is long: the title,
/// if `title` and the `room` has one.
fn middle(view: &PlayerView, room: Room, title: bool, cx: &mut Context<PlayerView>) -> Div {
    let title = (view.media.as_ref())
        .filter(|_| title && room != Room::Box)
        .map(|media| media.title.clone());
    let player = cx.entity().downgrade();
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .justify_center()
        .when_some(title, |middle, title| {
            middle.child(
                // On as many lines as it needs, on a card to be read over any picture.
                // A finger held on it copies it, to search for it.
                div()
                    .relative()
                    .occlude()
                    .min_w_0()
                    .text_center()
                    .text_color(rgb(theme::INK))
                    .px_3()
                    .py_1()
                    .rounded(px(8.0))
                    .bg(rgba(theme::SCRIM))
                    .child(title.clone())
                    .child(
                        long_press_area(move |window, cx| {
                            java::copy_text(&title);
                            let _ = player.update(cx, |view, cx| {
                                view.show_controls(window, cx);
                            });
                        })
                        .absolute()
                        .inset_0(),
                    ),
            )
        })
}

/// A round button with an icon, which hides what is under it from the gestures of
/// the video.
pub fn round_button(
    id: impl Into<ElementId>,
    icon: &'static [u8],
    size: Pixels,
    cx: &mut Context<PlayerView>,
    action: impl Fn(&mut PlayerView, &mut Window, &mut Context<PlayerView>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .flex_none()
        .size(size)
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .child(glyph(icon, theme::INK).size(size * 0.5))
        .on_click(cx.listener(move |view, _, window, cx| {
            cx.stop_propagation();
            action(view, window, cx);
        }))
}

/// A thin line, filled up to `done`. A finger moves the position by as much as it
/// slides sideways, from where playback was: touching it does nothing, and a finger that
/// slides up or down is for the video.
fn timeline(view: &PlayerView, done: Option<f32>, room: Room, cx: &mut Context<PlayerView>) -> Div {
    let entity = cx.entity();
    let scrubbing = view.scrub.is_some();
    let knob = if scrubbing { px(20.0) } else { px(12.0) };
    let line = if scrubbing { px(6.0) } else { px(3.0) };
    let done = done.unwrap_or(0.0);
    div()
        .relative()
        // A finger that stays on it is not for the video.
        .occlude()
        .h(match room {
            Room::Screen | Room::UprightScreen => TIMELINE_HEIGHT,
            Room::Box => SMALL_TIMELINE_HEIGHT,
        })
        .w_full()
        .flex()
        .items_center()
        .child(
            div()
                .relative()
                .w_full()
                .h(line)
                .rounded(line)
                .bg(rgba(theme::INK << 8 | 0x40))
                .child(div().h_full().w(relative(done)).bg(rgb(theme::BRAND)))
                .child(
                    div()
                        .absolute()
                        .left(relative(done))
                        .ml(-knob / 2.0)
                        .top((line - knob) / 2.0)
                        .size(knob)
                        .rounded_full()
                        .bg(rgb(theme::BRAND)),
                ),
        )
        .child(
            slide_area(
                view.touches.timeline.clone(),
                Axis::Horizontal,
                move |event, bounds, window, cx| {
                    entity.update(cx, |view, cx| view.scrubbed(event, bounds, window, cx));
                },
            )
            .absolute()
            .inset_0(),
        )
}
