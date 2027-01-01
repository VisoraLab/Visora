//! The buttons, tabs, sliders and tracks of the application.

use std::time::{Duration, Instant};

use gpui::{
    AnimationExt as _, AnimationPhase, App, Bounds, Canvas, Context, DispatchPhase, Div, ElementId,
    Entity, Hitbox, HitboxBehavior, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, SharedString, SpringAnimation,
    Stateful, StatefulInteractiveElement, Styled, Svg, Task, Window, canvas, div,
    prelude::FluentBuilder as _, px, relative, rgb, rgba, svg,
};
use i18n::tr;

use crate::{layout, motion};

/// How long the user has to confirm.
/// How long a button that erases waits for its second click or tap.
pub const CONFIRM_WITHIN: Duration = Duration::from_secs(4);

/// How long a view says that something was copied.
const COPIED_FOR: Duration = Duration::from_secs(2);

/// Side of a button.
pub const BUTTON: Pixels = px(24.0);

/// Width of the mark at the current position of the timeline.
pub const HANDLE: Pixels = px(5.0);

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

/// Says, for a moment, that a text was copied: it fades into "Copied", then back.
#[derive(Default)]
pub struct Copied(Option<CopiedSince>);

struct CopiedSince {
    at: Instant,
    /// Draws the view again for the text to come back.
    _back: Task<()>,
}

impl Copied {
    /// Starts saying it, or goes on for as long if it already did. The caller writes
    /// the text to the clipboard.
    pub fn start<V: 'static>(&mut self, cx: &mut Context<V>) {
        let now = Instant::now();
        let fade = motion::fade_time();
        // From where it is, already fading or not.
        let gone = fade.mul_f32(self.amount(now));
        let back = cx.spawn(async move |view, cx| {
            // Then at the end, without animations nothing else draws it.
            for wait in [COPIED_FOR.saturating_sub(gone), fade] {
                cx.background_executor().timer(wait).await;
                let _ = view.update(cx, |_, cx| cx.notify());
            }
        });
        self.0 = Some(CopiedSince {
            at: now - gone,
            _back: back,
        });
        cx.notify();
    }

    /// How much "Copied" took the place of the text, from 0 to 1.
    fn amount(&self, now: Instant) -> f32 {
        let Some(since) = &self.0 else {
            return 0.0;
        };
        let elapsed = now.duration_since(since.at).as_secs_f32();
        let fade = motion::fade_time().as_secs_f32();
        let left = COPIED_FOR.as_secs_f32() + fade - elapsed;
        (elapsed.min(left) / fade).clamp(0.0, 1.0)
    }

    /// `text`, or "Copied" in its place, aligned as the text of its parent. Asks for
    /// the next picture while one fades into the other.
    pub fn over(&self, text: impl Into<SharedString>, window: &Window, cx: &App) -> Div {
        let mut copied = self.amount(Instant::now());
        if let Some(since) = &self.0
            && since.at.elapsed() < COPIED_FOR + motion::fade_time()
        {
            if cx.reduce_motion() {
                copied = 1.0;
            } else if copied < 1.0 {
                window.request_animation_frame();
            }
        }
        // One after the other: both at once could not be read.
        let (text_shown, copied_shown) = (1.0 - 2.0 * copied, 2.0 * copied - 1.0);
        div()
            .relative()
            .child(
                div()
                    .truncate()
                    .opacity(text_shown.max(0.0))
                    .child(text.into()),
            )
            .when(copied_shown > 0.0, |area| {
                area.child(
                    div()
                        .absolute()
                        .inset_0()
                        .text_color(rgb(theme::MUTED))
                        .opacity(copied_shown)
                        .child(tr!("copied")),
                )
            })
    }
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

/// Makes an element answer to the mouse and the keyboard as the buttons do.
pub fn clickable<V: 'static>(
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

pub fn icon_box(icon: &'static [u8], color: u32) -> Div {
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

/// A key of the keyboard, or several pressed together, in the colour of the text
/// around.
pub fn key_cap(keys: SharedString) -> Div {
    div()
        .h(px(26.0))
        .min_w(px(26.0))
        .px_2()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_100))
        .child(keys)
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
    let slide = SpringAnimation::new(motion::spring(motion::SPRING)).to(active as f32);
    div()
        .relative()
        .size_full()
        .flex()
        .children(tabs)
        .child(line.with_spring(id, slide, move |line, at| line.left(relative(at * share))))
}

/// One of [`tabs`]: the name of a part of a panel, shown once clicked.
pub fn tab<V: 'static>(
    name: impl Into<SharedString>,
    icon: &'static [u8],
    is_active: bool,
    cx: &mut Context<V>,
    show: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    let name = name.into();
    let color = if is_active {
        theme::BRAND
    } else {
        theme::MUTED
    };
    div()
        .id(name.clone())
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
            true => name.left(MARGIN).right(beside_knob).child(tr!("switch-on")),
            false => name
                .left(beside_knob)
                .right(MARGIN)
                .child(tr!("switch-off")),
        });
    let slide = SpringAnimation::new(motion::spring(motion::SPRING))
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
