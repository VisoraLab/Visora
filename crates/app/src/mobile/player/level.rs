//! What a gesture changes, shown over the video while it lasts: a gauge for the
//! brightness and the volume, which a finger can also touch and slide, the seconds
//! skipped by double taps.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Div, Entity, TouchPhase, div, prelude::*, px, relative, rgb, rgba};

use super::{PlayerView, touch_area};
use crate::controls::glyph;
use crate::icons::icon;
use crate::mobile::gesture::Side;

/// What is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Level {
    /// A gauge, on the side of the finger.
    Gauge { kind: LevelKind, value: f32 },
    /// The seconds skipped by the taps of a side so far.
    Seek { side: Side, seconds: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelKind {
    Brightness,
    Volume,
}

impl Level {
    /// `value` from 0 to 1.
    pub fn new(kind: LevelKind, value: f32) -> Self {
        Self::Gauge { kind, value }
    }

    pub fn seek(side: Side, seconds: f64) -> Self {
        Self::Seek { side, seconds }
    }

    /// `owner` follows the finger on the gauge, which sets its value in `view`.
    pub fn render(self, owner: Rc<Cell<bool>>, view: Entity<PlayerView>) -> Div {
        let area = div().absolute().inset_0().flex().items_center().px_8();
        match self {
            Self::Gauge { kind, value } => {
                let (icon, left) = match kind {
                    LevelKind::Brightness => (icon!("brightness"), true),
                    LevelKind::Volume if value <= 0.0 => (icon!("volume-none"), false),
                    LevelKind::Volume if value < 0.34 => (icon!("volume-low"), false),
                    LevelKind::Volume if value < 0.67 => (icon!("volume-medium"), false),
                    LevelKind::Volume => (icon!("volume-high"), false),
                };
                area.map(|area| match left {
                    true => area.justify_start(),
                    false => area.justify_end(),
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .p_2()
                        .rounded(px(20.0))
                        .bg(rgba(theme::SCRIM))
                        .child(
                            // Wider than its line, for a finger.
                            div()
                                .relative()
                                .w(px(40.0))
                                .h(px(140.0))
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .relative()
                                        .w(px(6.0))
                                        .h_full()
                                        .rounded(px(3.0))
                                        .overflow_hidden()
                                        .bg(rgba(theme::INK << 8 | 0x40))
                                        .child(
                                            div()
                                                .absolute()
                                                .bottom_0()
                                                .w_full()
                                                .h(relative(value))
                                                .bg(rgb(theme::INK)),
                                        ),
                                )
                                .child(
                                    touch_area(owner, move |event, bounds, window, cx| {
                                        let from_top = (event.position.y - bounds.origin.y)
                                            / bounds.size.height.max(px(1.0));
                                        let value = (1.0 - from_top).clamp(0.0, 1.0);
                                        let done = matches!(
                                            event.phase,
                                            TouchPhase::Ended | TouchPhase::Cancelled
                                        );
                                        view.update(cx, |view, cx| {
                                            view.set_level(kind, value, done, window, cx)
                                        });
                                    })
                                    .absolute()
                                    .inset_0(),
                                ),
                        )
                        .child(glyph(icon, theme::INK)),
                )
            }
            Self::Seek { side, seconds } => {
                // The seconds of all the taps, once: the arrows say which way.
                let (text, arrow) = match side {
                    Side::Left => (format!("−{seconds:.0} s"), icon!("chevron-left")),
                    _ => (format!("+{seconds:.0} s"), icon!("chevron-right")),
                };
                let arrows = div()
                    .flex()
                    .child(glyph(arrow, theme::INK))
                    .child(glyph(arrow, theme::INK));
                let bubble = div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .px_4()
                    .py_3()
                    .rounded(px(40.0))
                    .bg(rgba(theme::SCRIM))
                    .text_color(rgb(theme::INK))
                    .child(arrows)
                    .child(text);
                // In the middle of its half, under the finger rather than at the edge.
                let half = || div().flex_1().flex().justify_center();
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .map(|area| match side {
                        Side::Left => area.child(half().child(bubble)).child(half()),
                        _ => area.child(half()).child(half().child(bubble)),
                    })
            }
        }
    }
}
