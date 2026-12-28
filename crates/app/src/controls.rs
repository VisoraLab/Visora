//! The bar below the video, and the buttons and sliders.

use std::ops::Range;

use gpui::{
    AnimationExt as _, AnimationPhase, AnyElement, App, Bounds, Canvas, Context, DispatchPhase,
    Div, ElementId, Entity, Hitbox, HitboxBehavior, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, PathBuilder, Pixels, Point,
    SpringAnimation, Stateful, StatefulInteractiveElement, Styled, Svg, Window, canvas, div, fill,
    linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px, relative, rgb,
    rgba, size, svg,
};

use crate::icons::icon;
use crate::panel::{SettingsTab, Tab, TracksTab};
use crate::subtitle_options::SubtitleSlider;
use crate::tooltip::tooltip;
use crate::video_options::ColorField;
use crate::view::{PlayerEvent, PlayerView};
use crate::{layout, motion};

/// Side of a button.
pub const BUTTON: Pixels = px(24.0);
/// Height of the bottom bar in full screen, where it covers the video.
pub const BAR_OVER_VIDEO: Pixels = px(46.0);
/// Width of the mark at the current position of the timeline.
const HANDLE: Pixels = px(5.0);

/// Lets the keyboard reach an element: Tab stops there, Enter clicks it, and it
/// is tinted while it has the focus from the keyboard. Within an area that the
/// shell gives Tab to (see `Shell::front`).
pub trait Reachable: InteractiveElement + StatefulInteractiveElement + Styled + Sized {
    fn reachable(self) -> Self {
        self.tab_index(0)
            .focus_visible(|style| style.bg(rgba(theme::BRAND_DIM)))
    }
}

impl<E: InteractiveElement + StatefulInteractiveElement + Styled> Reachable for E {}

/// What the mouse can drag in the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slider {
    Timeline,
    Volume,
    Speed,
    AudioDelay,
    Color(ColorField),
    Subtitles(SubtitleSlider),
}

/// A view with sliders. Places go from 0 to 1.
pub trait Drags: Sized + 'static {
    /// Tells its sliders apart.
    type Slider: Copy + PartialEq + 'static;

    /// The one that follows the mouse.
    fn dragged(&self) -> Option<Self::Slider>;

    /// The mouse was pressed on a slider: also moves it there.
    fn start_drag(
        &mut self,
        slider: Self::Slider,
        to: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    );

    fn drag_to(&mut self, to: f32, window: &mut Window, cx: &mut Context<Self>);

    /// The mouse was released.
    fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>);
}

/// What the bottom bar shows.
pub struct Status {
    pub playing: bool,
    /// Where playback is. `None` without a file.
    pub position: Option<f64>,
    pub duration: Option<f64>,
    pub volume: f32,
    /// The loudest that the user can choose.
    pub max_volume: f32,
    pub muted: bool,
    /// What the panel over the video shows, if it is open.
    pub panel_open: Option<Tab>,
    /// The page that the button of the settings opens.
    pub settings_tab: SettingsTab,
}

/// What the bottom bar shows of the lists beside the video.
pub struct Around {
    pub has_previous: bool,
    pub has_next: bool,
    pub lists_open: bool,
}

impl Status {
    /// How much was played, from 0 to 1. `None` without a duration.
    pub fn done(&self) -> Option<f32> {
        match (self.position, self.duration) {
            (Some(position), Some(duration)) if duration > 0.0 => {
                Some((position / duration).clamp(0.0, 1.0) as f32)
            }
            _ => None,
        }
    }
}

pub fn button<V: 'static>(
    id: impl Into<ElementId>,
    icon: &'static [u8],
    cx: &mut Context<V>,
    action: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    colored_button(id, icon, theme::INK, cx, action)
}

pub fn colored_button<V: 'static>(
    id: impl Into<ElementId>,
    icon: &'static [u8],
    color: u32,
    cx: &mut Context<V>,
    action: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    clickable(icon_box(icon, color).id(id), cx, action)
}

fn clickable<V: 'static>(
    button: Stateful<Div>,
    cx: &mut Context<V>,
    action: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    button
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
        .reachable()
        .on_click(cx.listener(move |view, _, window, cx| action(view, window, cx)))
}

/// A button whose icon turns once each time `turns` grows, to show that it
/// did something. Still while `turns` is 0.
pub fn turning_button<V: 'static>(
    id: &'static str,
    icon: &'static [u8],
    turns: usize,
    cx: &mut Context<V>,
    action: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    let icon = glyph(icon, theme::INK);
    let icon = match turns {
        0 => icon.into_any_element(),
        _ => motion::turn((id, turns), icon).into_any_element(),
    };
    clickable(button_box().child(icon).id(id), cx, action)
}

/// Holds the place of a button whose feature does not exist yet.
pub fn unavailable(icon: &'static [u8]) -> Div {
    icon_box(icon, theme::MUTED).opacity(0.5)
}

fn icon_box(icon: &'static [u8], color: u32) -> Div {
    button_box().child(glyph(icon, color))
}

/// The place of an icon in a button.
fn button_box() -> Div {
    div()
        .flex_none()
        .size(BUTTON)
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
}

pub fn glyph(icon: &'static [u8], color: u32) -> Svg {
    svg()
        .data(icon)
        .flex_none()
        .size(px(20.0))
        .text_color(rgb(color))
}

/// Side by side, all as wide, with a line that slides below the active one. Another
/// `id` means other tabs: the line is then immediately in place.
pub fn tabs(id: &'static str, active: usize, tabs: Vec<impl IntoElement>) -> Div {
    let share = 1.0 / tabs.len() as f32;
    let line = div()
        .absolute()
        .bottom_0()
        .w(relative(share))
        .h(px(2.0))
        .bg(rgb(theme::BRAND));
    let slide = SpringAnimation::new(motion::SPRING).to(active as f32);
    div()
        .relative()
        .size_full()
        .flex()
        .children(tabs)
        .child(line.with_spring(id, slide, move |line, at| line.left(relative(at * share))))
}

/// One of [`tabs`]: the name of a part of a panel, shown once clicked.
pub fn tab<V: 'static>(
    name: &'static str,
    icon: &'static [u8],
    is_active: bool,
    cx: &mut Context<V>,
    show: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    let color = if is_active {
        theme::BRAND
    } else {
        theme::MUTED
    };
    div()
        .id(name)
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .when(!is_active, |tab| {
            tab.text_color(rgb(theme::MUTED))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                .reachable()
                // After the rows of the panel (a tab group), which Tab reaches first.
                .tab_index(1)
                .on_click(cx.listener(move |view, _, window, cx| show(view, window, cx)))
        })
        .child(glyph(icon, color))
        .child(name)
}

/// Over the video, in the window of the picture in picture: the way back in
/// the top right corner, playback in the middle, and a bar at the bottom.
pub fn pip_controls(
    status: &Status,
    cues: Vec<Range<f32>>,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let view = cx.entity();
    let (speaker, filled) = speaker(status);
    let leave = div()
        .absolute()
        .top_2()
        .right_2()
        .rounded(px(6.0))
        .bg(rgba(theme::PANEL))
        .occlude()
        .child(
            button("leave-pip", icon!("pip"), cx, |_, _, cx| {
                cx.emit(PlayerEvent::LeavePip);
            })
            .tooltip(tooltip("Back to the Window (Esc)")),
        );
    let (play, play_name) = play_icon(status.playing);
    let middle = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            icon_box(play, theme::INK)
                .id("play")
                .size(px(48.0))
                .rounded_full()
                .bg(rgba(theme::PANEL))
                .cursor_pointer()
                .occlude()
                .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                .tooltip(tooltip(play_name))
                .on_click(cx.listener(|view, _, window, cx| view.toggle_play(window, cx))),
        );
    let (screen, _) = fullscreen_icon(window);
    let bar = bar("pip-controls")
        .absolute()
        .bottom_0()
        .left_0()
        .h(BAR_OVER_VIDEO)
        .gap_2()
        .bg(rgba(theme::PANEL))
        .child(
            div()
                .flex_none()
                .child(status.position.map_or("--:--".into(), layout::time)),
        )
        .child(
            slider(
                Slider::Timeline,
                timeline(status.done(), cues),
                view.clone(),
            )
            .flex_1()
            .min_w_0(),
        )
        .child(button("mute", speaker, cx, PlayerView::toggle_mute))
        .child(
            slider(Slider::Volume, volume_wedge(filled), view)
                .flex_none()
                .w(px(40.0)),
        )
        .child(button("fullscreen", screen, cx, |_, window, _| {
            window.toggle_fullscreen()
        }));
    // Not a place to click: the window moves from the video below.
    div()
        .absolute()
        .inset_0()
        .child(middle)
        .child(leave)
        .child(bar)
        .into_any_element()
}

fn play_icon(playing: bool) -> (&'static [u8], &'static str) {
    match playing {
        true => (icon!("pause"), "Pause (Space)"),
        false => (icon!("play"), "Play (Space)"),
    }
}

/// To enter full screen, or leave it.
pub fn fullscreen_icon(window: &Window) -> (&'static [u8], &'static str) {
    match window.is_fullscreen() {
        true => (icon!("fullscreen-active"), "Exit Fullscreen (F)"),
        false => (icon!("fullscreen"), "Fullscreen (F)"),
    }
}

/// The icon of the volume, and how much of the slider is filled.
fn speaker(status: &Status) -> (&'static [u8], f32) {
    let volume = if status.muted { 0.0 } else { status.volume };
    let icon = match volume {
        v if v <= 0.0 => icon!("volume-none"),
        v if v < 0.34 => icon!("volume-low"),
        v if v < 0.67 => icon!("volume-medium"),
        _ => icon!("volume-high"),
    };
    (icon, volume / status.max_volume)
}

/// The main button, in the colour of the brand.
fn play_button(playing: bool, cx: &mut Context<PlayerView>) -> Stateful<Div> {
    let (icon, _) = play_icon(playing);
    icon_box(icon, theme::ON_BRAND)
        .id("play")
        .w(px(40.0))
        .cursor_pointer()
        .bg(rgb(theme::BRAND))
        .hover(|style| style.bg(rgb(theme::BRAND_STRONG)))
        .on_click(cx.listener(|view, _, window, cx| view.toggle_play(window, cx)))
}

/// Goes to another media, if there is one.
fn step_button(
    id: &'static str,
    icon: &'static [u8],
    step: PlayerEvent,
    enabled: bool,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    if enabled {
        button(id, icon, cx, move |_, _, cx| cx.emit(step.clone())).into_any_element()
    } else {
        unavailable(icon).into_any_element()
    }
}

/// Turns `look` into a slider that follows the mouse.
pub fn slider<V: Drags>(kind: V::Slider, look: impl IntoElement, view: Entity<V>) -> Div {
    let place = |mouse: Point<Pixels>, bounds| layout::fraction(mouse.x, bounds);
    div()
        .relative()
        .h(BUTTON)
        .flex()
        .items_center()
        .cursor_pointer()
        .child(look)
        .child(follows_mouse(kind, place, view).absolute().size_full())
}

/// The same from the bottom to the top. As tall as `look`.
pub fn vertical_slider<V: Drags>(kind: V::Slider, look: impl IntoElement, view: Entity<V>) -> Div {
    div().relative().cursor_pointer().child(look).child(
        follows_mouse(kind, layout::height, view)
            .absolute()
            .inset_0(),
    )
}

/// `place` tells where the mouse is on the slider, from 0 to 1.
fn follows_mouse<V: Drags>(
    kind: V::Slider,
    place: fn(Point<Pixels>, Bounds<Pixels>) -> f32,
    view: Entity<V>,
) -> Canvas<Hitbox> {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, _| {
            window.on_mouse_event({
                let view = view.clone();
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && hitbox.is_hovered(window)
                    {
                        let to = place(event.position, bounds);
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
                    let to = place(event.position, bounds);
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
    )
}

/// How much was played, when it cannot be changed.
pub fn progress(done: Option<f32>) -> Div {
    div()
        .w_full()
        .rounded(px(2.0))
        .bg(rgb(theme::SURFACE_100))
        .when_some(done, |track, done| {
            track.child(
                div()
                    .h_full()
                    .w(relative(done))
                    .rounded(px(2.0))
                    .bg(rgb(theme::BRAND)),
            )
        })
}

/// A thin line with a mark at `done`, from 0 to 1.
pub fn track(done: f32) -> Div {
    track_from(0.0, done)
}

/// The same, filled from `start`: the place of the value that changes nothing.
pub fn track_from(start: f32, done: f32) -> Div {
    let knob = px(14.0);
    let filled = div()
        .absolute()
        .h_full()
        .left(relative(start.min(done)))
        .w(relative((done - start).abs()))
        .rounded(px(2.0))
        .bg(rgb(theme::BRAND));
    progress(None).relative().h(px(4.0)).child(filled).child(
        div()
            .absolute()
            .left(relative(done))
            .ml(-knob / 2.0)
            .top(px(2.0) - knob / 2.0)
            .size(knob)
            .rounded_full()
            .bg(rgb(theme::BRAND)),
    )
}

/// A tall bar filled up to `done`, from 0 to 1, with a mark there.
pub fn vertical_track(done: f32, color: u32) -> Div {
    let mark = HANDLE;
    div()
        .relative()
        .w(px(14.0))
        .rounded(px(4.0))
        .overflow_hidden()
        .bg(rgb(theme::SURFACE_100))
        .child(
            div()
                .absolute()
                .bottom_0()
                .w_full()
                .h(relative(done))
                .bg(rgba(color << 8 | 0x40)),
        )
        .child(
            div()
                .absolute()
                .w_full()
                .h(mark)
                .bottom(relative(done))
                // Entirely visible at both ends.
                .mb(-mark * done)
                .rounded(px(2.0))
                .bg(rgb(color)),
        )
}

/// Shows whether an option is on. The click is up to what contains it.
/// It must be the only one in an element with an id: it slides when that one changes.
pub fn switch(on: bool) -> impl IntoElement {
    const KNOB: Pixels = px(16.0);
    const MARGIN: Pixels = px(2.0);
    const WIDTH: Pixels = px(48.0);
    let beside_knob = KNOB + MARGIN;
    let name = div()
        .absolute()
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .justify_center()
        .map(|name| match on {
            true => name.left(MARGIN).right(beside_knob).child("ON"),
            false => name.left(beside_knob).right(MARGIN).child("OFF"),
        });
    let slide = SpringAnimation::new(motion::SPRING)
        .to(AnimationPhase::from(on))
        .with_epsilon(0.01);
    div()
        .relative()
        .flex_none()
        .w(WIDTH)
        .h(KNOB + MARGIN * 2.0)
        .rounded_full()
        .text_xs()
        .child(name)
        .with_spring("switch", slide, move |track, phase| {
            let mix = |off, on| phase.interpolate_clamped(rgb(off), rgb(on));
            let ink = mix(theme::MUTED, theme::ON_BRAND);
            track
                .bg(mix(theme::SURFACE_100, theme::BRAND))
                .text_color(ink)
                .child(
                    div()
                        .absolute()
                        .top(MARGIN)
                        .left(phase.interpolate_clamped(MARGIN, WIDTH - beside_knob))
                        .size(KNOB)
                        .rounded_full()
                        .bg(ink),
                )
        })
}

/// Where there are subtitles, at the bottom of the timeline.
fn marks(ranges: Vec<Range<f32>>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            for range in &ranges {
                let left = bounds.left() + bounds.size.width * range.start;
                let width = bounds.size.width * (range.end - range.start);
                let mark = Bounds::new(
                    point(left, bounds.top()),
                    size(width.max(px(1.0)), bounds.size.height),
                );
                window.paint_quad(fill(mark, rgb(theme::ACCENT)));
            }
        },
    )
    .absolute()
    .left_0()
    .bottom_0()
    .w_full()
    .h(px(3.0))
}

/// The timeline, played up to `done`, from 0 to 1. `None` without a duration.
/// `cues` is where to mark subtitles.
fn timeline(done: Option<f32>, cues: Vec<Range<f32>>) -> Div {
    div()
        .relative()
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
        .when(!cues.is_empty(), |track| track.child(marks(cues)))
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

/// Common to both bars: keeps clicks from reaching what is below.
pub fn bar(id: &'static str) -> Stateful<Div> {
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
}

/// Below the video, or over it in full screen.
pub fn bottom_bar(
    status: &Status,
    cues: Vec<Range<f32>>,
    around: &Around,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let view = cx.entity();
    let clock = |seconds: Option<f64>| {
        div()
            .flex_none()
            // Digits have different widths: keep the timeline still.
            .min_w(px(56.0))
            .flex()
            .justify_center()
            .child(seconds.map_or("--:--:--".into(), layout::time))
    };
    let (speaker, filled) = speaker(status);
    bar("controls")
        .gap_3()
        .map(|bar| {
            if window.is_fullscreen() {
                bar.absolute()
                    .bottom_0()
                    .left_0()
                    .bg(rgba(theme::PANEL))
                    .h(BAR_OVER_VIDEO)
            } else {
                bar.h(px(44.0))
            }
        })
        .child(step_button(
            "previous",
            icon!("previous"),
            PlayerEvent::Previous,
            around.has_previous,
            cx,
        ))
        .child(play_button(status.playing, cx))
        .child(step_button(
            "next",
            icon!("next"),
            PlayerEvent::Next,
            around.has_next,
            cx,
        ))
        .child(clock(status.position))
        .child(
            slider(
                Slider::Timeline,
                timeline(status.done(), cues),
                view.clone(),
            )
            .flex_1()
            .min_w_0(),
        )
        .child(clock(status.duration))
        .child(button("mute", speaker, cx, PlayerView::toggle_mute))
        .child(
            slider(Slider::Volume, volume_wedge(filled), view)
                .flex_none()
                .w(px(56.0)),
        )
        .children(
            [
                (
                    "audio-tracks",
                    icon!("audio"),
                    Tab::Tracks(TracksTab::Audio),
                    status.panel_open == Some(Tab::Tracks(TracksTab::Audio)),
                ),
                (
                    "subtitle-tracks",
                    icon!("subtitles"),
                    Tab::Tracks(TracksTab::Subtitles),
                    status.panel_open == Some(Tab::Tracks(TracksTab::Subtitles)),
                ),
                (
                    "settings",
                    icon!("playback-settings"),
                    Tab::Settings(status.settings_tab),
                    matches!(status.panel_open, Some(Tab::Settings(_))),
                ),
            ]
            .map(|(id, icon, tab, is_open)| {
                let color = if is_open { theme::BRAND } else { theme::INK };
                colored_button(id, icon, color, cx, move |view, window, cx| {
                    let tab = (!is_open).then_some(tab);
                    view.show_panel(tab, window, cx);
                })
            }),
        )
        .child(colored_button(
            "lists",
            icon!("lists"),
            if around.lists_open {
                theme::BRAND
            } else {
                theme::INK
            },
            cx,
            |_, _, cx| cx.emit(PlayerEvent::ToggleLists),
        ))
        .when(window.is_fullscreen(), |bar| {
            let (icon, _) = fullscreen_icon(window);
            bar.child(button("windowed", icon, cx, |_, window, _| {
                window.toggle_fullscreen()
            }))
        })
        .into_any_element()
}
