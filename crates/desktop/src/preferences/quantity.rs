//! The settings that are numbers: a slider moves them, and the user can also
//! type them.

use common::settings::Settings;
use engine::{Equalizer, MAX_SPEED, MAX_VOLUME, MIN_SPEED};
use gpui::SharedString;
use ui::options::{number, place, value_at};
use ui::speed::{SPEED_STEP, parse_speed, place_of_speed, speed_at, speed_name};

use crate::video_options::ColorField;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantity {
    HideAfter,
    ShortSkip,
    LongSkip,
    /// While Space or the button is held.
    HoldSpeed,
    MaxVolume,
    VolumeStep,
    Color(ColorField),
    Preamp,
    /// Its place among [`Equalizer::FREQUENCIES`].
    Band(usize),
}

/// The values that a slider can reach.
struct Scale {
    from: f64,
    to: f64,
    step: f64,
}

impl Quantity {
    fn scale(self) -> Scale {
        let (from, to, step) = match self {
            Self::HideAfter => (1.0, 10.0, 1.0),
            Self::ShortSkip => (1.0, 60.0, 1.0),
            Self::LongSkip => (10.0, 600.0, 10.0),
            Self::HoldSpeed => (MIN_SPEED, MAX_SPEED, SPEED_STEP),
            Self::MaxVolume => (100.0, f64::from(MAX_VOLUME) * 100.0, 5.0),
            Self::VolumeStep => (1.0, 20.0, 1.0),
            Self::Color(field) => {
                let limit = f64::from(field.limit());
                (-limit, limit, 5.0)
            }
            Self::Preamp | Self::Band(_) => {
                let limit = f64::from(Equalizer::LIMIT);
                (-limit, limit, 0.5)
            }
        };
        Scale { from, to, step }
    }

    fn get(self, settings: &Settings) -> f64 {
        let equalizer = &settings.audio.equalizer;
        match self {
            Self::HideAfter => settings.window.hide_after.into(),
            Self::ShortSkip => settings.controls.short_skip.into(),
            Self::LongSkip => settings.controls.long_skip.into(),
            Self::HoldSpeed => settings.controls.hold_speed,
            Self::MaxVolume => settings.audio.max_volume.into(),
            Self::VolumeStep => settings.audio.volume_step.into(),
            Self::Color(field) => field.get(&settings.picture).into(),
            Self::Preamp => equalizer.preamp.into(),
            Self::Band(band) => equalizer.bands[band].into(),
        }
    }

    /// Brings `value` back within the limits.
    pub fn set(self, settings: &mut Settings, value: f64) {
        let Scale { from, to, .. } = self.scale();
        let value = value.clamp(from, to);
        let whole = value.round() as u32;
        let equalizer = &mut settings.audio.equalizer;
        let decibels = ((value * 10.0).round() / 10.0) as f32;
        match self {
            Self::HideAfter => settings.window.hide_after = whole,
            Self::ShortSkip => settings.controls.short_skip = whole,
            Self::LongSkip => settings.controls.long_skip = whole,
            Self::HoldSpeed => settings.controls.hold_speed = value,
            Self::MaxVolume => settings.audio.max_volume = whole,
            Self::VolumeStep => settings.audio.volume_step = whole,
            Self::Color(field) => field.set(&mut settings.picture, value),
            Self::Preamp => {
                equalizer.preamp = decibels;
                equalizer.enabled = true; // to hear the change
            }
            Self::Band(band) => {
                equalizer.bands[band] = decibels;
                equalizer.enabled = true;
            }
        }
    }

    pub fn text(self, settings: &Settings) -> SharedString {
        let value = self.get(settings);
        match self {
            Self::HideAfter | Self::ShortSkip | Self::LongSkip => format!("{value} s").into(),
            Self::HoldSpeed => speed_name(value),
            Self::MaxVolume | Self::VolumeStep => format!("{value} %").into(),
            Self::Color(field) => field.text(&settings.picture),
            Self::Preamp | Self::Band(_) => format!("{value:.1} dB").into(),
        }
    }

    /// `None` if the text makes no sense.
    pub fn parse(self, text: &str) -> Option<f64> {
        match self {
            Self::HoldSpeed => parse_speed(text),
            _ => number(text),
        }
    }

    /// The value at a place of the slider, from 0 to 1.
    pub fn at(self, place: f32) -> f64 {
        if self == Self::HoldSpeed {
            return speed_at(place);
        }
        let Scale { from, to, step } = self.scale();
        value_at(place, from, to, step)
    }

    /// The place of the value on the slider.
    pub fn place(self, settings: &Settings) -> f32 {
        if self == Self::HoldSpeed {
            return place_of_speed(self.get(settings));
        }
        let Scale { from, to, .. } = self.scale();
        place(self.get(settings), from, to)
    }

    /// The place of the value that changes nothing, from which the slider is
    /// filled.
    pub fn start(self) -> f32 {
        match self {
            Self::Color(_) => 0.5,
            _ => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_read_as_shown() {
        let mut settings = Settings::default();
        let all = [
            Quantity::HideAfter,
            Quantity::ShortSkip,
            Quantity::LongSkip,
            Quantity::HoldSpeed,
            Quantity::MaxVolume,
            Quantity::VolumeStep,
            Quantity::Color(ColorField::Hue),
            Quantity::Preamp,
            Quantity::Band(9),
        ];
        for quantity in all {
            for (value, end) in [(1e9, 1.0), (-1e9, 0.0)] {
                quantity.set(&mut settings, value);
                assert_eq!(quantity.place(&settings), end, "{quantity:?}");
                let text = quantity.text(&settings);
                assert_eq!(quantity.parse(&text), Some(quantity.get(&settings)));
            }
        }
        assert_eq!(Quantity::Band(0).at(0.503), 0.0, "easy to undo");
    }
}
