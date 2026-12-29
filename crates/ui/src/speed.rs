//! The speeds of playback, as the user sees them.

use gpui::SharedString;

/// Those written below the slider.
pub const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

/// `1.25x`
pub fn speed_name(speed: f64) -> SharedString {
    format!("{}x", (speed * 100.0).round() / 100.0).into()
}
