//! The speeds of playback, as the user sees them.

use engine::{MAX_SPEED, MIN_SPEED};
use gpui::{Context, Div, ParentElement as _, SharedString, Styled as _, div, px, relative, rgb};

use crate::controls::{self, Drags};
use crate::options::number;

/// Those offered in the menus, and that the keys go through.
pub const SPEEDS: [f64; 12] = [
    0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 3.5, 4.0,
];

/// Those written below the slider.
const LABELS: [f64; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];

/// Speeds chosen with the slider are multiples of this.
pub const SPEED_STEP: f64 = 0.05;

/// Width of the name of a speed, centred on its place.
const SPEED_LABEL: f32 = 32.0;

/// `1.25x`
pub fn speed_name(speed: f64) -> SharedString {
    format!("{}x", (speed * 100.0).round() / 100.0).into()
}

/// The speed after `speed`, among [`SPEEDS`], or the one before. It stays at the ends.
pub fn stepped_speed(speed: f64, faster: bool) -> f64 {
    let next = match faster {
        true => SPEEDS.into_iter().find(|step| *step > speed + 1e-9),
        false => SPEEDS.into_iter().rev().find(|step| *step < speed - 1e-9),
    };
    next.unwrap_or(speed)
}

/// The speed that the user typed, with or without the final `x`.
pub fn parse_speed(text: &str) -> Option<f64> {
    number(text)
        .filter(|speed| *speed > 0.0)
        .map(|speed| speed.clamp(MIN_SPEED, MAX_SPEED))
}

/// The speed at a place of the slider, from 0 to 1: as far from a speed to its
/// double anywhere, for the slow ones not to be too close.
pub fn speed_at(fraction: f32) -> f64 {
    let speed = MIN_SPEED * (MAX_SPEED / MIN_SPEED).powf(fraction.into());
    ((speed / SPEED_STEP).round() * SPEED_STEP).clamp(MIN_SPEED, MAX_SPEED)
}

/// The place of a speed on the slider.
pub fn place_of_speed(speed: f64) -> f32 {
    ((speed / MIN_SPEED).ln() / (MAX_SPEED / MIN_SPEED).ln()) as f32
}

/// Chooses a speed among all, the main ones written below.
pub fn speed_slider<V: Drags>(kind: V::Slider, speed: f64, cx: &mut Context<V>) -> Div {
    let done = place_of_speed(speed);
    let labels = LABELS.map(|speed| {
        div()
            .absolute()
            .left(relative(place_of_speed(speed)))
            .ml(px(-SPEED_LABEL / 2.0))
            .w(px(SPEED_LABEL))
            .flex()
            .justify_center()
            .child(speed.to_string())
    });
    div()
        // The first and last names go past the ends of the slider.
        .px(px(SPEED_LABEL / 2.0))
        .child(controls::slider(kind, controls::track(done), cx.entity()))
        .child(
            div()
                .relative()
                .h(px(18.0))
                .text_xs()
                .text_color(rgb(theme::MUTED))
                .children(labels),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speed_steps_to_the_next_one_written_and_stays_at_the_ends() {
        assert_eq!(stepped_speed(1.0, true), 1.25);
        assert_eq!(stepped_speed(1.0, false), 0.75);
        // Chosen with the slider, between two.
        assert_eq!(stepped_speed(1.1, true), 1.25);
        assert_eq!(stepped_speed(1.1, false), 1.0);
        assert_eq!(stepped_speed(2.0, true), 2.5);
        assert_eq!(stepped_speed(4.0, true), 4.0);
        assert_eq!(stepped_speed(0.25, false), 0.25);
    }

    #[test]
    fn speeds() {
        assert_eq!(speed_name(1.0), "1x");
        assert_eq!(speed_name(speed_at(place_of_speed(1.15))), "1.15x");
        for speed in SPEEDS {
            assert_eq!(speed_at(place_of_speed(speed)), speed);
        }
        assert_eq!(parse_speed(" 1,5 x "), Some(1.5));
        assert_eq!(parse_speed("9"), Some(MAX_SPEED));
        for wrong in ["", "x", "0", "-1", "NaN", "inf", "fast"] {
            assert_eq!(parse_speed(wrong), None, "{wrong}");
        }
    }
}
