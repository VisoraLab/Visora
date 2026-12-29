//! The values of the panel of the desktop player that the user types, and its
//! delays.

use gpui::{Context, Div, ParentElement as _, SharedString, Styled as _, div, rgb};
use ui::controls;
use ui::options::{place, slider, value_at};

use crate::player_controls::Slider;
use crate::subtitle_options::SubtitleField;
use crate::video_options::ColorField;
use crate::view::PlayerView;

/// The slider of a delay goes that far on both sides, in seconds.
const DELAY: f64 = 10.0;

const DELAY_STEP: f64 = 0.1;

/// A value that the user can type in the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    Speed,
    AudioDelay,
    Color(ColorField),
    Subtitles(SubtitleField),
}

/// The value being typed in the panel.
pub type Typing = ui::options::Typing<Typed>;

/// The delay at a place of its slider.
pub fn delay_at(place: f32) -> f64 {
    value_at(place, -DELAY, DELAY, DELAY_STEP)
}

pub fn delay_text(delay: f64) -> SharedString {
    format!("{delay:.3} s").into()
}

pub fn delay_slider(kind: Slider, delay: f64, cx: &mut Context<PlayerView>) -> Div {
    let look = controls::track_from(0.5, place(delay, -DELAY, DELAY));
    div().child(slider(kind, look, cx)).child(
        div()
            .flex()
            .justify_between()
            .text_xs()
            .text_color(rgb(theme::MUTED))
            .children(["-10 s", "0 s", "+10 s"]),
    )
}
