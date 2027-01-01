//! What a button does, shown when the mouse stays over it.

use gpui::popup::{PopupAnchor, PopupConstraintAdjustment};
use gpui::{
    AnyView, App, AppContext as _, Bounds, Context, Div, IntoElement, ParentElement as _, Pixels,
    Render, SharedString, Size, Styled as _, Task, Window, WindowHandle, div, point,
    prelude::FluentBuilder as _, px, rgb, size,
};
use log::warn;

use crate::popup_window::{self, Place};

/// Between a bar and the tooltips below it.
const GAP: Pixels = px(4.0);

/// From the point of the mouse to a tooltip, for the cursor not to be covered.
const CURSOR: Pixels = px(20.0);

struct Tooltip {
    text: SharedString,
    /// Left empty above the text, from the mouse, where GPUI puts a tooltip.
    above: Pixels,
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pt(self.above).child(bubble(self.text.clone()))
    }
}

/// What a tooltip looks like, for one shown otherwise than by the mouse.
pub fn bubble(text: impl Into<SharedString>) -> Div {
    div()
        .max_w(px(320.0))
        .px_2()
        .py_1()
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_300))
        .text_xs()
        .text_color(rgb(theme::INK))
        .child(text.into())
}

/// For `.tooltip(…)` of an element.
pub fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| {
        let text = text.clone();
        cx.new(|_| Tooltip {
            text,
            above: CURSOR,
        })
        .into()
    }
}

/// The same for a button of a bar at the top of the window: shown below the bar, which
/// ends at `bottom`, rather than over its buttons.
pub fn tooltip_below(
    bottom: Pixels,
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |window, cx| {
        let text = text.clone();
        let above = (bottom + GAP - window.mouse_position().y).max(CURSOR);
        cx.new(|_| Tooltip { text, above }).into()
    }
}

/// The same in a window of its own, for what is in a window too small to show it.
pub fn tooltip_outside(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| {
        let text = text.clone();
        cx.new(|cx| {
            // GPUI drops it once the mouse leaves.
            cx.on_release(|tooltip: &mut Outside, cx| {
                if let Some(opened) = tooltip.opened.take() {
                    let _ = opened.update(cx, |_, window, _| window.remove_window());
                }
            })
            .detach();
            Outside {
                text,
                opening: None,
                opened: None,
            }
        })
        .into()
    }
}

/// Nothing where GPUI shows it, but a window there.
struct Outside {
    text: SharedString,
    opening: Option<Task<()>>,
    opened: Option<WindowHandle<Bubble>>,
}

impl Outside {
    /// Opens the window below the mouse, or above it at the bottom of the screen.
    fn open(&mut self, needed: Size<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        let place = Place {
            anchor_rect: Bounds::new(window.mouse_position(), size(px(1.0), px(1.0))),
            anchor: PopupAnchor::BottomLeft,
            offset: point(Pixels::ZERO, CURSOR),
            adjustment: PopupConstraintAdjustment::FLIP_Y | PopupConstraintAdjustment::SLIDE_X,
        };
        let text = self.text.clone();
        let opening = popup_window::open(window.window_handle(), place, needed, cx, |_, _| {
            Bubble { text }
        });
        self.opening = Some(cx.spawn(async move |tooltip, cx| match opening.await {
            Ok(opened) => {
                let _ = tooltip.update(cx, |tooltip, _| tooltip.opened = Some(opened));
            }
            Err(e) => warn!("cannot open the window of a tooltip: {e:#}"),
        }));
    }
}

impl Render for Outside {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tooltip = cx.weak_entity();
        div().when(self.opening.is_none(), |area| {
            let text = bubble(self.text.clone()).into_any_element();
            area.child(popup_window::measured(text, move |needed, window, cx| {
                let _ = tooltip.update(cx, |tooltip, cx| tooltip.open(needed, window, cx));
            }))
        })
    }
}

/// The root of the window of a tooltip.
struct Bubble {
    text: SharedString,
}

impl Render for Bubble {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        bubble(self.text.clone()).size_full()
    }
}
