//! The bars drawn over the video, and their buttons and sliders.

use gpui::{
    AnyElement, App, Context, CursorStyle, Decorations, DispatchPhase, Div, ElementId, Entity,
    HitboxBehavior, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, ResizeEdge, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Svg, Window, canvas, div,
    prelude::FluentBuilder as _, px, relative, rgb, rgba, svg,
};

use crate::view::PlayerView;
use crate::{icons, layout, theme};

/// Thickness of the invisible borders that resize the window.
const EDGE: Pixels = px(6.0);

/// What the mouse can drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slider {
    Timeline,
    Volume,
}

/// What the bottom bar shows.
pub struct Status {
    pub playing: bool,
    /// Where playback is. `None` without a file.
    pub position: Option<f64>,
    pub duration: Option<f64>,
    pub volume: f32,
    pub muted: bool,
}

fn button(
    id: impl Into<ElementId>,
    icon: &'static [u8],
    cx: &mut Context<PlayerView>,
    action: impl Fn(&mut PlayerView, &mut Window, &mut Context<PlayerView>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(move |view, _, window, cx| action(view, window, cx)))
        .child(glyph(icon, theme::INK))
}

fn glyph(icon: &'static [u8], color: u32) -> Svg {
    svg().data(icon).size(px(20.0)).text_color(rgb(color))
}

/// The main button: round, in the colour of the brand.
fn play_button(playing: bool, cx: &mut Context<PlayerView>) -> Stateful<Div> {
    let icon = if playing { icons::PAUSE } else { icons::PLAY };
    div()
        .id("play")
        .flex_none()
        .size(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .bg(rgb(theme::BRAND))
        .hover(|style| style.bg(rgb(theme::BRAND_STRONG)))
        .on_click(cx.listener(|view, _, window, cx| view.toggle_play(window, cx)))
        .child(glyph(icon, theme::ON_BRAND))
}

/// A horizontal slider at `value`, from 0 to 1.
fn slider(kind: Slider, value: f32, view: Entity<PlayerView>) -> Div {
    let mouse = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            window.on_mouse_event({
                let view = view.clone();
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && hitbox.is_hovered(window)
                    {
                        let to = layout::fraction(event.position.x, bounds);
                        view.update(cx, |view, cx| view.start_drag(kind, to, window, cx));
                    }
                }
            });
            // Followed everywhere, not only over the slider.
            window.on_mouse_event({
                let view = view.clone();
                move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || view.read(cx).dragged() != Some(kind) {
                        return;
                    }
                    let to = layout::fraction(event.position.x, bounds);
                    view.update(cx, |view, cx| {
                        if event.dragging() {
                            view.drag_to(to, window, cx);
                        } else {
                            view.end_drag(window, cx); // released outside of the window
                        }
                    });
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx: &mut App| {
                if phase == DispatchPhase::Capture
                    && event.button == MouseButton::Left
                    && view.read(cx).dragged() == Some(kind)
                {
                    view.update(cx, |view, cx| view.end_drag(window, cx));
                }
            });
        },
    );
    div()
        .relative()
        .h(px(24.0))
        .flex()
        .items_center()
        .cursor_pointer()
        .child(
            div()
                .w_full()
                .h(px(4.0))
                .rounded_full()
                .bg(rgb(theme::BORDER))
                .child(
                    div()
                        .h_full()
                        .w(relative(value))
                        .rounded_full()
                        .bg(rgb(theme::BRAND)),
                ),
        )
        .child(
            div()
                .absolute()
                .left(relative(value))
                .ml(px(-6.0))
                .size(px(12.0))
                .rounded_full()
                .bg(rgb(theme::INK)),
        )
        .child(mouse.absolute().size_full())
}

/// Common to both bars: stays visible while the mouse is over it, and keeps
/// clicks from reaching the video.
fn bar(id: &'static str, cx: &mut Context<PlayerView>) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .flex()
        .items_center()
        .gap_2()
        .bg(rgba(theme::PANEL))
        .text_color(rgb(theme::INK))
        .text_sm()
        .occlude()
        .on_hover(cx.listener(|view, over: &bool, window, cx| view.set_over_bar(*over, window, cx)))
}

pub fn bottom_bar(status: &Status, window: &Window, cx: &mut Context<PlayerView>) -> AnyElement {
    let view = cx.entity();
    let position = status.position.unwrap_or(0.0);
    let done = match status.duration {
        Some(duration) if duration > 0.0 => (position / duration).clamp(0.0, 1.0) as f32,
        _ => 0.0,
    };
    let clock = |seconds: Option<f64>| {
        div()
            .flex_none()
            .child(seconds.map_or("--:--".into(), layout::time))
    };
    bar("controls", cx)
        .bottom_3()
        .left_3()
        .right_3()
        .h(px(48.0))
        .px_2()
        .rounded(px(12.0))
        .child(play_button(status.playing, cx))
        .child(clock(status.position))
        .child(slider(Slider::Timeline, done, view.clone()).flex_1().mx_2())
        .child(clock(status.duration).text_color(rgb(theme::MUTED)))
        .child(button(
            "mute",
            if status.muted || status.volume == 0.0 {
                icons::MUTED
            } else {
                icons::VOLUME
            },
            cx,
            PlayerView::toggle_mute,
        ))
        .child(
            slider(
                Slider::Volume,
                if status.muted { 0.0 } else { status.volume },
                view,
            )
            .flex_none()
            .w(px(80.0))
            .mr_2(),
        )
        .child(button("open", icons::OPEN, cx, PlayerView::ask_file))
        .child(button(
            "fullscreen",
            if window.is_fullscreen() {
                icons::WINDOWED
            } else {
                icons::FULLSCREEN
            },
            cx,
            |_, window, _| window.toggle_fullscreen(),
        ))
        .into_any_element()
}

/// Whether the window has no title bar unless we draw it, as on GNOME.
pub fn needs_title_bar(window: &Window) -> bool {
    matches!(window.window_decorations(), Decorations::Client { .. }) && !window.is_fullscreen()
}

pub fn title_bar(title: SharedString, window: &Window, cx: &mut Context<PlayerView>) -> AnyElement {
    let supported = window.window_controls();
    bar("title", cx)
        .top_0()
        .left_0()
        .right_0()
        .h(px(40.0))
        .px_2()
        .on_mouse_down(MouseButton::Left, |event, window, _| {
            if event.click_count == 2 {
                window.zoom_window();
            } else {
                window.start_window_move();
            }
        })
        .child(div().flex_1().min_w_0().px_2().truncate().child(title))
        .child(
            div()
                .flex()
                // Not a place to grab the window from.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .when(supported.minimize, |buttons| {
                    buttons.child(button("minimize", icons::MINIMIZE, cx, |_, window, _| {
                        window.minimize_window();
                    }))
                })
                .when(supported.maximize, |buttons| {
                    buttons.child(button("maximize", icons::MAXIMIZE, cx, |_, window, _| {
                        window.zoom_window();
                    }))
                })
                .child(button("close", icons::CLOSE, cx, |_, window, _| {
                    window.remove_window();
                })),
        )
        .into_any_element()
}

/// Invisible borders to resize the window with, when it has no real ones.
pub fn resize_borders() -> impl Iterator<Item = Div> {
    use ResizeEdge::*;
    // Corners last: they are above the sides.
    [
        (Top, CursorStyle::ResizeUpDown),
        (Bottom, CursorStyle::ResizeUpDown),
        (Left, CursorStyle::ResizeLeftRight),
        (Right, CursorStyle::ResizeLeftRight),
        (TopLeft, CursorStyle::ResizeUpLeftDownRight),
        (BottomRight, CursorStyle::ResizeUpLeftDownRight),
        (TopRight, CursorStyle::ResizeUpRightDownLeft),
        (BottomLeft, CursorStyle::ResizeUpRightDownLeft),
    ]
    .into_iter()
    .map(|(edge, cursor)| {
        let area = div().absolute().occlude().cursor(cursor).on_mouse_down(
            MouseButton::Left,
            move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge);
            },
        );
        match edge {
            Top => area.top_0().left_0().w_full().h(EDGE),
            Bottom => area.bottom_0().left_0().w_full().h(EDGE),
            Left => area.top_0().left_0().h_full().w(EDGE),
            Right => area.top_0().right_0().h_full().w(EDGE),
            TopLeft => area.top_0().left_0().size(EDGE * 2.0),
            TopRight => area.top_0().right_0().size(EDGE * 2.0),
            BottomLeft => area.bottom_0().left_0().size(EDGE * 2.0),
            BottomRight => area.bottom_0().right_0().size(EDGE * 2.0),
        }
    })
}
