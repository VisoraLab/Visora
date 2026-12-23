//! What a gesture changes, shown over the video while it lasts: a gauge for the
//! brightness and the volume, the seconds skipped by double taps.

use gpui::{Div, div, prelude::*, px, relative, rgb, rgba};

use crate::controls::glyph;
use crate::icons::icon;
use crate::mobile::gesture::Zone;

/// What is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Level {
    /// A gauge, on the side of the finger.
    Gauge { kind: LevelKind, value: f32 },
    /// The seconds skipped by the taps of a side so far.
    Seek { zone: Zone, seconds: f64 },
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

    pub fn seek(zone: Zone, seconds: f64) -> Self {
        Self::Seek { zone, seconds }
    }

    pub fn render(self) -> Div {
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
                            div()
                                .relative()
                                .w(px(6.0))
                                .h(px(140.0))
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
                        .child(glyph(icon, theme::INK)),
                )
            }
            Self::Seek { zone, seconds } => {
                let (text, icon) = match zone {
                    Zone::Left => (format!("−{seconds:.0} s"), icon!("backward-10-sec")),
                    _ => (format!("+{seconds:.0} s"), icon!("forward-10-sec")),
                };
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
                    .child(glyph(icon, theme::INK).size(px(32.0)))
                    .child(text);
                // In the middle of its half, under the finger rather than at the edge.
                let half = || div().flex_1().flex().justify_center();
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .map(|area| match zone {
                        Zone::Left => area.child(half().child(bubble)).child(half()),
                        _ => area.child(half()).child(half().child(bubble)),
                    })
            }
        }
    }
}
