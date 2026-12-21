//! The bars around the video, and their buttons and sliders.

use std::sync::{Arc, LazyLock};

use gpui::{
    AnyElement, App, Context, CursorStyle, Decorations, DispatchPhase, Div, ElementId, Entity,
    HitboxBehavior, Image, ImageFormat, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, PathBuilder, Pixels,
    ResizeEdge, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Svg, Window,
    canvas, div, img, linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px,
    relative, rgb, rgba, svg,
};

use crate::icons::icon;
use crate::tracks::Tab;
use crate::view::PlayerView;
use crate::{layout, theme};

/// Thickness of the invisible borders that resize the window.
const EDGE: Pixels = px(6.0);
/// Side of a button.
const BUTTON: Pixels = px(24.0);
/// Height of the bottom bar in full screen, where it covers the video.
pub const BAR_OVER_VIDEO: Pixels = px(46.0);
/// Width of the mark at the current position of the timeline.
const HANDLE: Pixels = px(5.0);

static LOGO: LazyLock<Arc<Image>> =
    LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::SVG, crate::ICON.to_vec())));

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
    /// What the panel of tracks shows, if it is open.
    pub tracks_open: Option<Tab>,
}

pub fn button(
    id: impl Into<ElementId>,
    icon: &'static [u8],
    cx: &mut Context<PlayerView>,
    action: impl Fn(&mut PlayerView, &mut Window, &mut Context<PlayerView>) + 'static,
) -> Stateful<Div> {
    colored_button(id, icon, theme::INK, cx, action)
}

fn colored_button(
    id: impl Into<ElementId>,
    icon: &'static [u8],
    color: u32,
    cx: &mut Context<PlayerView>,
    action: impl Fn(&mut PlayerView, &mut Window, &mut Context<PlayerView>) + 'static,
) -> Stateful<Div> {
    icon_box(icon, color)
        .id(id)
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(move |view, _, window, cx| action(view, window, cx)))
}

/// Holds the place of a button whose feature does not exist yet.
pub fn unavailable(icon: &'static [u8]) -> Div {
    icon_box(icon, theme::MUTED).opacity(0.5)
}

fn icon_box(icon: &'static [u8], color: u32) -> Div {
    div()
        .flex_none()
        .size(BUTTON)
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .child(glyph(icon, color))
}

pub fn glyph(icon: &'static [u8], color: u32) -> Svg {
    svg()
        .data(icon)
        .flex_none()
        .size(px(20.0))
        .text_color(rgb(color))
}

/// The main button, in the colour of the brand.
fn play_button(playing: bool, cx: &mut Context<PlayerView>) -> Stateful<Div> {
    let icon = if playing {
        icon!("pause")
    } else {
        icon!("play")
    };
    icon_box(icon, theme::ON_BRAND)
        .id("play")
        .w(px(40.0))
        .cursor_pointer()
        .bg(rgb(theme::BRAND))
        .hover(|style| style.bg(rgb(theme::BRAND_STRONG)))
        .on_click(cx.listener(|view, _, window, cx| view.toggle_play(window, cx)))
}

/// Turns `look` into a slider that follows the mouse.
fn slider(kind: Slider, look: impl IntoElement, view: Entity<PlayerView>) -> Div {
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
        .h(BUTTON)
        .flex()
        .items_center()
        .cursor_pointer()
        .child(look)
        .child(mouse.absolute().size_full())
}

/// The timeline, played up to `done`, from 0 to 1. `None` without a duration.
fn timeline(done: Option<f32>) -> Div {
    div()
        .w_full()
        .h(px(20.0))
        .rounded(px(4.0))
        .bg(rgb(theme::SURFACE_100))
        .when_some(done, |track, done| {
            track.child(
                div()
                    .h_full()
                    .w(relative(done))
                    .min_w(HANDLE)
                    .flex()
                    .justify_end()
                    .rounded(px(4.0))
                    .bg(rgba(theme::BRAND_DIM))
                    .child(
                        div()
                            .h_full()
                            .w(HANDLE)
                            .rounded(px(2.0))
                            .bg(rgb(theme::BRAND)),
                    ),
            )
        })
}

/// A wedge that opens to the right, filled up to `volume`, from 0 to 1.
fn volume_wedge(volume: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            // Spread over the whole wedge, however much of it is filled.
            let filled = linear_gradient(
                90.0,
                linear_color_stop(rgb(theme::ACCENT), 0.0),
                linear_color_stop(rgb(theme::BRAND), 1.0 / volume.max(0.01)),
            );
            for (to, color) in [(1.0, rgb(theme::SURFACE_100).into()), (volume, filled)] {
                if to <= 0.0 {
                    continue;
                }
                let [start, end] = [0.0, to].map(|at| {
                    let x = bounds.origin.x + bounds.size.width * at;
                    let half = bounds.size.height * (0.15 + 0.35 * at);
                    let middle = bounds.center().y;
                    [point(x, middle - half), point(x, middle + half)]
                });
                let mut path = PathBuilder::fill();
                path.move_to(start[0]);
                path.line_to(end[0]);
                path.line_to(end[1]);
                path.line_to(start[1]);
                path.close();
                match path.build() {
                    Ok(path) => window.paint_path(path, color),
                    Err(e) => log::warn!("cannot draw the volume: {e}"),
                }
            }
        },
    )
    .w_full()
    .h(px(16.0))
}

/// Common to both bars: stays visible while the mouse is over it, and keeps
/// clicks from reaching the video.
fn bar(id: &'static str, cx: &mut Context<PlayerView>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .w_full()
        .px_3()
        .flex()
        .items_center()
        .text_color(rgb(theme::MUTED))
        .text_xs()
        .occlude()
        .on_hover(cx.listener(|view, over: &bool, window, cx| view.set_over_bar(*over, window, cx)))
}

/// Below the video, or over it in full screen.
pub fn bottom_bar(status: &Status, window: &Window, cx: &mut Context<PlayerView>) -> AnyElement {
    let view = cx.entity();
    let done = match (status.position, status.duration) {
        (Some(position), Some(duration)) if duration > 0.0 => {
            Some((position / duration).clamp(0.0, 1.0) as f32)
        }
        _ => None,
    };
    let clock = |seconds: Option<f64>| {
        div()
            .flex_none()
            // Digits have different widths: keep the timeline still.
            .min_w(px(56.0))
            .flex()
            .justify_center()
            .child(seconds.map_or("--:--:--".into(), layout::time))
    };
    let volume = if status.muted { 0.0 } else { status.volume };
    let speaker = match volume {
        v if v <= 0.0 => icon!("volume-none"),
        v if v < 0.34 => icon!("volume-low"),
        v if v < 0.67 => icon!("volume-medium"),
        _ => icon!("volume-high"),
    };
    bar("controls", cx)
        .gap_3()
        .map(|bar| {
            if window.is_fullscreen() {
                bar.absolute()
                    .bottom_0()
                    .left_0()
                    .bg(rgba(theme::PANEL))
                    .h(BAR_OVER_VIDEO)
            } else {
                // The frame of the video already leaves some space above.
                bar.h(px(44.0)).pb(px(6.0))
            }
        })
        .child(unavailable(icon!("previous")))
        .child(play_button(status.playing, cx))
        .child(unavailable(icon!("next")))
        .child(clock(status.position))
        .child(
            slider(Slider::Timeline, timeline(done), view.clone())
                .flex_1()
                .min_w_0(),
        )
        .child(clock(status.duration))
        .child(button("mute", speaker, cx, PlayerView::toggle_mute))
        .child(
            slider(Slider::Volume, volume_wedge(volume), view)
                .flex_none()
                .w(px(56.0)),
        )
        .children([Tab::Audio, Tab::Subtitles].map(|tab| {
            let color = if status.tracks_open == Some(tab) {
                theme::BRAND
            } else {
                theme::INK
            };
            colored_button(
                tab.name(),
                tab.icon(),
                color,
                cx,
                move |view, window, cx| {
                    view.toggle_tracks(tab, window, cx);
                },
            )
        }))
        .child(unavailable(icon!("playback-settings")))
        .child(unavailable(icon!("lists")))
        .when(window.is_fullscreen(), |bar| {
            bar.child(button(
                "windowed",
                icon!("fullscreen-active"),
                cx,
                |_, window, _| window.toggle_fullscreen(),
            ))
        })
        .into_any_element()
}

/// Whether we draw the borders and the buttons of the window ourselves.
pub fn owns_frame(window: &Window) -> bool {
    matches!(window.window_decorations(), Decorations::Client { .. }) && !window.is_fullscreen()
}

/// Our title bar. Where the system draws one, a toolbar below it.
pub fn title_bar(
    title: SharedString,
    folder: Option<SharedString>,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let owns_frame = owns_frame(window);
    let supported = window.window_controls();
    let folder_button = div()
        .id("open")
        .min_w_0()
        .h(BUTTON)
        .pr_2()
        .flex()
        .items_center()
        .gap_1()
        .rounded(px(6.0))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(|view, _, window, cx| view.ask_file(window, cx)))
        .child(glyph(icon!("folder"), theme::INK))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(folder.unwrap_or_else(|| "Open".into())),
        );
    // Both sides are as wide, to centre the title.
    let side = || div().flex_1().min_w_0().flex().items_center().gap_2();
    // Not places to grab the window from.
    let buttons = || {
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    };
    bar("title", cx)
        .h(px(32.0))
        .when(owns_frame, |bar| {
            bar.on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            })
        })
        .child(
            side()
                .child(img(LOGO.clone()).flex_none().size(px(18.0)).mx_1())
                .child(unavailable(icon!("more")))
                .child(unavailable(icon!("sidebar-left")))
                .child(
                    div()
                        .flex_none()
                        .w(px(1.0))
                        .h(px(14.0))
                        .mx_1()
                        .bg(rgb(theme::BORDER)),
                )
                .child(buttons().child(folder_button)),
        )
        .when(owns_frame, |bar| {
            bar.child(div().max_w(relative(0.5)).px_2().truncate().child(title))
        })
        .child(
            side().justify_end().child(
                buttons()
                    .when(owns_frame && supported.minimize, |buttons| {
                        buttons.child(button("minimize", icon!("minimize"), cx, |_, window, _| {
                            window.minimize_window();
                        }))
                    })
                    .when(owns_frame && supported.maximize, |buttons| {
                        buttons.child(button("maximize", icon!("maximize"), cx, |_, window, _| {
                            window.zoom_window();
                        }))
                    })
                    .child(button(
                        "fullscreen",
                        icon!("fullscreen"),
                        cx,
                        |_, window, _| window.toggle_fullscreen(),
                    ))
                    .when(owns_frame, |buttons| {
                        buttons.child(button("close", icon!("close"), cx, |_, window, _| {
                            window.remove_window();
                        }))
                    }),
            ),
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
