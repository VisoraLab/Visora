//! Which part of the picture is shown, and how large.

use engine::Orientation;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

use crate::choices::OrientationFields;

/// How [`Crop`] is saved.
const BARS: &str = "bars";
const NOTHING: &str = "none";

/// Only for one media: it makes up for what is wrong in its file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Framing {
    #[serde(with = "OrientationFields")]
    pub orientation: Orientation,
    pub zoom: Zoom,
    /// Forced on the whole picture. `None` for what the media says.
    pub aspect: Option<Ratio>,
    pub crop: Crop,
}

impl Framing {
    /// What [`Framing::aspect`] is for.
    pub const ASPECT_ABOUT: &str =
        "Forces the shape of the whole picture, for a video that looks squeezed or stretched";
}

/// Another value for a part of [`Framing`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FramingChange {
    Orientation(Orientation),
    Zoom(Zoom),
    Aspect(Option<Ratio>),
    Crop(Crop),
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
    /// What the choice is about.
    pub const ABOUT: &str = "How large the picture is drawn in the space there is";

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

    /// What it does, when its name does not say it.
    pub fn about(self) -> Option<&'static str> {
        match self {
            Self::Fit => Some("The whole picture, as large as it fits: bars may be left around it"),
            Self::Fill => Some("No bars around the picture: some of its edges are hidden instead"),
            Self::Quarter | Self::Half | Self::Original | Self::Double => None,
        }
    }
}

/// What is kept of the picture.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Crop {
    /// Without the black bars written in its pixels, if the engine finds any.
    #[default]
    Bars,
    /// Everything.
    Nothing,
    /// The largest part of this shape, in the middle.
    Ratio(Ratio),
}

impl Crop {
    /// What the choice is about.
    pub const ABOUT: &str = "Leaves out a part of the picture, which then fills more of the screen";

    /// What the user sees in a menu.
    pub fn name(self) -> &'static str {
        match self {
            Self::Bars => "Black Bars",
            Self::Nothing => "None",
            Self::Ratio(ratio) => ratio.name,
        }
    }

    /// What it does, when its name does not say it.
    pub fn about(self) -> Option<&'static str> {
        match self {
            Self::Bars => Some("Leaves out the black bars written in the picture of the video"),
            Self::Nothing => Some("Shows the whole picture, black bars included"),
            Self::Ratio(_) => None,
        }
    }

    /// Every choice, in the order of a menu.
    pub fn all() -> impl Iterator<Item = Self> {
        [Self::Bars, Self::Nothing]
            .into_iter()
            .chain(Ratio::ALL.map(Self::Ratio))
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
    /// The width for a height of 1.
    pub fn value(self) -> f32 {
        self.value
    }

    pub const ALL: [Self; 10] = [
        ratio("16:9", 16.0, 9.0),
        ratio("16:10", 16.0, 10.0),
        ratio("4:3", 4.0, 3.0),
        ratio("5:4", 5.0, 4.0),
        ratio("1:1", 1.0, 1.0),
        ratio("1.85:1", 1.85, 1.0),
        ratio("2:1", 2.0, 1.0),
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

/// Saved as `"bars"`, `"none"` or the name of the ratio.
impl Serialize for Crop {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Bars => serializer.serialize_str(BARS),
            Self::Nothing => serializer.serialize_str(NOTHING),
            Self::Ratio(ratio) => ratio.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Crop {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // `null` was the default before the bars were found.
        let Some(name) = Option::<String>::deserialize(deserializer)? else {
            return Ok(Self::default());
        };
        match name.as_str() {
            BARS => Ok(Self::Bars),
            NOTHING => Ok(Self::Nothing),
            _ => (Ratio::ALL.into_iter().find(|ratio| ratio.name == name))
                .map(Self::Ratio)
                .ok_or_else(|| D::Error::custom(format!("unknown crop {name:?}"))),
        }
    }
}
