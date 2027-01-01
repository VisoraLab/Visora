//! The options of the picture, and their part of the panel.

use common::settings::PictureSettings;
use engine::{Flip, Orientation, Rotation};
use gpui::{
    AnyElement, App, Context, Div, IntoElement, ParentElement as _, SharedString, Stateful,
    Styled as _, div, prelude::FluentBuilder as _,
};
use i18n::tr;
use ui::command::Command;
use ui::controls;
use ui::framing::{Crop, Framing, FramingChange, Ratio, Zoom};
use ui::menu::Item;
use ui::names::{Explained as _, Named as _};
use ui::options::{self, number, place, row, section, separator, value_at};

use crate::player_controls::Slider;
use crate::player_options::{Typed, Typing};
use crate::view::PlayerView;

/// Steps of the sliders: large enough to find the middle again.
const STEP: f64 = 5.0;

/// A colour setting that the user can type or slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorField {
    Brightness,
    Contrast,
    Saturation,
    Hue,
}

impl ColorField {
    pub const ALL: [Self; 4] = [
        Self::Brightness,
        Self::Contrast,
        Self::Saturation,
        Self::Hue,
    ];

    pub fn name(self) -> String {
        match self {
            Self::Brightness => tr!("brightness"),
            Self::Contrast => tr!("contrast"),
            Self::Saturation => tr!("saturation"),
            Self::Hue => tr!("hue"),
        }
    }

    /// Goes that far on both sides of 0, which changes nothing.
    pub fn limit(self) -> i32 {
        match self {
            Self::Brightness | Self::Contrast | Self::Saturation => 100,
            Self::Hue => 180,
        }
    }

    pub fn get(self, settings: &PictureSettings) -> i32 {
        match self {
            Self::Brightness => settings.brightness,
            Self::Contrast => settings.contrast,
            Self::Saturation => settings.saturation,
            Self::Hue => settings.hue,
        }
    }

    /// Brings `value` back within the limits.
    pub fn set(self, settings: &mut PictureSettings, value: f64) {
        let limit = self.limit();
        let value = (value.round() as i32).clamp(-limit, limit);
        match self {
            Self::Brightness => settings.brightness = value,
            Self::Contrast => settings.contrast = value,
            Self::Saturation => settings.saturation = value,
            Self::Hue => settings.hue = value,
        }
    }

    pub fn text(self, settings: &PictureSettings) -> SharedString {
        let value = self.get(settings);
        match self {
            Self::Brightness | Self::Contrast | Self::Saturation => format!("{value} %"),
            Self::Hue => format!("{value} deg"),
        }
        .into()
    }

    /// `None` if the text makes no sense.
    pub fn parse(self, text: &str) -> Option<f64> {
        number(text)
    }

    /// The value at a place of the slider, from 0 to 1.
    pub fn at(self, place: f32) -> f64 {
        let limit = f64::from(self.limit());
        value_at(place, -limit, limit, STEP)
    }
}

/// What the panel shows.
pub struct VideoOptions {
    /// Only for this media. `None` without a video.
    pub framing: Option<Framing>,
    pub picture: PictureSettings,
    pub typing: Option<Typing>,
}

impl VideoOptions {
    pub fn rows(&self, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
        vec![
            section(tr!("framing")).into_any_element(),
            self.framing(cx).into_any_element(),
            separator().into_any_element(),
            section(tr!("colors")).into_any_element(),
            self.colors(cx).into_any_element(),
        ]
    }

    fn framing(&self, cx: &mut Context<PlayerView>) -> Div {
        let Framing {
            orientation,
            zoom,
            aspect,
            crop,
        } = self.framing.unwrap_or_default();
        let flips = [
            (tr!("flip-none"), Flip::None),
            (tr!("horizontal"), Flip::Horizontal),
            (tr!("vertical"), Flip::Vertical),
        ];
        let flips = flips.map(|(name, flip)| {
            let turned = Orientation {
                flip,
                ..orientation
            };
            let change = FramingChange::Orientation(turned);
            (name, flip == orientation.flip, change)
        });
        div()
            .when(self.framing.is_none(), |group| group.opacity(0.5))
            .child(row(tr!("flip")))
            .child(options::segments(flips, cx, |view, change, window, cx| {
                view.change_framing(change, window, cx);
            }))
            .child(row(tr!("rotate")).child(options::dropdown(
                "rotate",
                rotation_name(orientation.rotation).into(),
                move |_: &App| rotations(orientation),
                cx,
            )))
            .child(
                options::explained_row(tr!("zoom"), tr!("zoom-about")).child(options::dropdown(
                    "zoom",
                    zoom.name(),
                    move |_: &App| {
                        let choice = |choice: Zoom| {
                            Item::new(choice.name(), Command::Framing(FramingChange::Zoom(choice)))
                                .about(choice.about())
                                .checked(choice == zoom)
                        };
                        Zoom::ALL.map(choice).into()
                    },
                    cx,
                )),
            )
            .child(
                options::explained_row(tr!("aspect-ratio"), tr!("aspect-ratio-about"))
                    .child(aspects(aspect, cx)),
            )
            .child(
                options::explained_row(tr!("crop"), tr!("crop-about")).child(options::dropdown(
                    "crop",
                    crop.name(),
                    move |_: &App| {
                        let choice = |choice: Crop| {
                            Item::new(choice.name(), Command::Framing(FramingChange::Crop(choice)))
                                .about(choice.about())
                                .checked(choice == crop)
                        };
                        Crop::all().map(choice).collect()
                    },
                    cx,
                )),
            )
    }

    fn colors(&self, cx: &mut Context<PlayerView>) -> Div {
        let mut group = div();
        for field in ColorField::ALL {
            let limit = f64::from(field.limit());
            let at = place(f64::from(field.get(&self.picture)), -limit, limit);
            group = group
                .child(row(field.name()).child(options::typed_field(
                    field.name(),
                    Typed::Color(field),
                    field.text(&self.picture),
                    self.typing.as_ref(),
                    cx,
                )))
                .child(options::slider(
                    Slider::Color(field),
                    controls::track_from(0.5, at),
                    cx,
                ));
        }
        group
    }
}

fn rotation_name(rotation: Rotation) -> &'static str {
    match rotation {
        Rotation::None => "0 deg",
        Rotation::Quarter => "90 deg",
        Rotation::Half => "180 deg",
        Rotation::ThreeQuarters => "270 deg",
    }
}

fn rotations(current: Orientation) -> Vec<Item> {
    let choice = |rotation| {
        let turned = Orientation {
            rotation,
            ..current
        };
        let command = Command::Framing(FramingChange::Orientation(turned));
        Item::new(rotation_name(rotation), command).checked(rotation == current.rotation)
    };
    let all = [
        Rotation::None,
        Rotation::Quarter,
        Rotation::Half,
        Rotation::ThreeQuarters,
    ];
    all.map(choice).into()
}

/// The menu of the shapes the picture can be forced to.
fn aspects(current: Option<Ratio>, cx: &mut Context<PlayerView>) -> Stateful<Div> {
    let items = move |_: &App| {
        let choice = |ratio: Option<Ratio>| {
            let name = ratio.map_or_else(|| tr!("default"), |ratio| ratio.name.to_owned());
            let change = FramingChange::Aspect(ratio);
            Item::new(name, Command::Framing(change)).checked(ratio == current)
        };
        let known = Ratio::ALL.into_iter().map(Some);
        std::iter::once(None).chain(known).map(choice).collect()
    };
    let name = current.map_or_else(|| tr!("default"), |ratio| ratio.name.to_owned());
    options::dropdown("aspect", name.into(), items, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_stay_within_their_limits() {
        let mut settings = PictureSettings::default();
        ColorField::Hue.set(&mut settings, 400.0);
        ColorField::Contrast.set(&mut settings, -400.0);
        assert_eq!((settings.hue, settings.contrast), (180, -100));
        for field in ColorField::ALL {
            assert_eq!(field.at(0.503), 0.0, "easy to undo");
            let text = field.text(&settings);
            assert_eq!(field.parse(&text), Some(f64::from(field.get(&settings))));
        }
    }
}
