//! Which part of the picture is shown, and how large.

use engine::Orientation;
use gpui::{Bounds, Interpolate, Pixels, Point, Size, point, px, size};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

use crate::choices::OrientationFields;
use crate::layout;

/// Only for one media: it makes up for what is wrong in its file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Framing {
    #[serde(with = "OrientationFields")]
    pub orientation: Orientation,
    pub zoom: Zoom,
    /// Forced on the whole picture. `None` for what the media says.
    pub aspect: Option<Ratio>,
    /// What is kept of it, in the middle. `None` for everything.
    pub crop: Option<Ratio>,
}

/// Another value for a part of [`Framing`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FramingChange {
    Orientation(Orientation),
    Zoom(Zoom),
    Aspect(Option<Ratio>),
    Crop(Option<Ratio>),
}

impl FramingChange {
    pub fn apply(self, framing: &mut Framing) {
        match self {
            Self::Orientation(orientation) => framing.orientation = orientation,
            Self::Zoom(zoom) => framing.zoom = zoom,
            Self::Aspect(aspect) => framing.aspect = aspect,
            Self::Crop(crop) => framing.crop = crop,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Zoom {
    /// As large as possible.
    #[default]
    Fit,
    /// Without bars around: some of the picture is hidden instead.
    Fill,
    Quarter,
    Half,
    /// A pixel of the video for one of the screen.
    Original,
    Double,
}

impl Zoom {
    pub const ALL: [Self; 6] = [
        Self::Fit,
        Self::Fill,
        Self::Quarter,
        Self::Half,
        Self::Original,
        Self::Double,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Fit => "Fit",
            Self::Fill => "Fill",
            Self::Quarter => "1:4 Quarter",
            Self::Half => "1:2 Half",
            Self::Original => "1:1 Original",
            Self::Double => "2:1 Double",
        }
    }
}

/// The width for a height, as people write it. Saved as its name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ratio {
    pub name: &'static str,
    value: f32,
}

const fn ratio(name: &'static str, width: f32, height: f32) -> Ratio {
    let value = width / height;
    Ratio { name, value }
}

impl Ratio {
    pub const ALL: [Self; 9] = [
        ratio("16:9", 16.0, 9.0),
        ratio("16:10", 16.0, 10.0),
        ratio("4:3", 4.0, 3.0),
        ratio("5:4", 5.0, 4.0),
        ratio("1:1", 1.0, 1.0),
        ratio("1.85:1", 1.85, 1.0),
        ratio("2.21:1", 2.21, 1.0),
        ratio("2.35:1", 2.35, 1.0),
        ratio("2.39:1", 2.39, 1.0),
    ];
}

impl Serialize for Ratio {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name)
    }
}

// Not derived: that would only read names that are `'static`.
impl<'de> Deserialize<'de> for Ratio {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        let known = Self::ALL.into_iter().find(|ratio| ratio.name == name);
        known.ok_or_else(|| D::Error::custom(format!("unknown ratio {name:?}")))
    }
}

/// Where to draw a picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// The whole picture.
    pub picture: Bounds<Pixels>,
    /// The part of it to show.
    pub visible: Bounds<Pixels>,
}

impl Placed {
    /// The same place, moved by `offset`.
    pub fn shifted(self, offset: Point<Pixels>) -> Self {
        let shift = |bounds: Bounds<Pixels>| Bounds::new(bounds.origin + offset, bounds.size);
        Self {
            picture: shift(self.picture),
            visible: shift(self.visible),
        }
    }
}

impl Interpolate for Placed {
    fn interpolate(from: Self, to: Self, phase: f32) -> Self {
        let mix = |from: Bounds<Pixels>, to: Bounds<Pixels>| {
            let mix = |from, to| Pixels::interpolate(from, to, phase);
            Bounds::new(
                point(
                    mix(from.origin.x, to.origin.x),
                    mix(from.origin.y, to.origin.y),
                ),
                size(
                    mix(from.size.width, to.size.width),
                    mix(from.size.height, to.size.height),
                ),
            )
        };
        Self {
            picture: mix(from.picture, to.picture),
            visible: mix(from.visible, to.visible),
        }
    }
}

impl Framing {
    /// Places a picture in the middle of `bounds`. `picture` is its size at 1:1, in
    /// pixels of the screen, of which there are `scale` in one of `bounds`.
    pub fn place(&self, picture: Size<f32>, bounds: Bounds<Pixels>, scale: f32) -> Placed {
        let whole = match self.aspect {
            Some(aspect) => size(picture.height * aspect.value, picture.height),
            None => picture,
        };
        let kept = match self.crop {
            Some(crop) if whole.width > whole.height * crop.value => {
                size(whole.height * crop.value, whole.height)
            }
            Some(crop) => size(whole.width, whole.width / crop.value),
            None => whole,
        };
        let fit = layout::fit(kept, bounds);
        let fitted = fit.size.width / px(kept.width);
        let factor = match self.zoom {
            Zoom::Fit => fitted,
            Zoom::Fill => {
                fitted
                    * (bounds.size.width / fit.size.width).max(bounds.size.height / fit.size.height)
            }
            Zoom::Quarter => 0.25 / scale,
            Zoom::Half => 0.5 / scale,
            Zoom::Original => 1.0 / scale,
            Zoom::Double => 2.0 / scale,
        };
        let centered = |size: Size<f32>| {
            let size = size.map(|side| px(side * factor));
            Bounds::centered_at(bounds.center(), size)
        };
        Placed {
            picture: centered(whole),
            visible: centered(kept).intersect(&bounds),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    fn area(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    fn named(name: &str) -> Option<Ratio> {
        Ratio::ALL.into_iter().find(|ratio| ratio.name == name)
    }

    #[test]
    fn crop_enlarges_what_is_kept() {
        // A 4:3 film with bars on both sides, in a 16:9 video.
        let framing = Framing {
            crop: named("4:3"),
            ..Framing::default()
        };
        let placed = framing.place(size(1600.0, 900.0), area(0.0, 0.0, 800.0, 600.0), 1.0);
        assert_eq!(placed.visible, area(0.0, 0.0, 800.0, 600.0));
        let picture = placed.picture;
        assert!((picture.size.width / px(1.0) - 1066.67).abs() < 0.1);
        assert_eq!(picture.center(), placed.visible.center());
    }

    #[test]
    fn zoom_never_leaves_the_bounds() {
        let bounds = area(10.0, 20.0, 400.0, 400.0);
        let place = |zoom, scale| {
            let framing = Framing {
                zoom,
                ..Framing::default()
            };
            framing.place(size(800.0, 400.0), bounds, scale)
        };
        assert_eq!(
            place(Zoom::Fit, 1.0).visible,
            area(10.0, 120.0, 400.0, 200.0)
        );
        assert_eq!(place(Zoom::Fill, 1.0).visible, bounds);
        assert_eq!(
            place(Zoom::Fill, 1.0).picture,
            area(-190.0, 20.0, 800.0, 400.0)
        );
        assert_eq!(place(Zoom::Double, 1.0).visible, bounds);
        // On a screen of twice the density.
        let original = place(Zoom::Original, 2.0);
        assert_eq!(original.picture, area(10.0, 120.0, 400.0, 200.0));
    }

    #[test]
    fn aspect_applies_before_the_crop() {
        let framing = Framing {
            aspect: named("16:9"),
            crop: named("1:1"),
            ..Framing::default()
        };
        let placed = framing.place(size(400.0, 300.0), area(0.0, 0.0, 900.0, 900.0), 1.0);
        assert_eq!(placed.visible, area(0.0, 0.0, 900.0, 900.0));
        assert!((placed.picture.size.width / px(1.0) - 1600.0).abs() < 0.1);
    }
}
