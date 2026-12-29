//! The icons of `assets/icons`. Only their opacity counts: GPUI colours them,
//! except for those that go through [`two_tone`].

use std::sync::Arc;

use gpui::{Image, ImageFormat};

/// The SVG named `$name`, without extension. A wrong name does not compile.
/// Expanded in the crate that calls it: every crate of `crates/` finds the
/// icons at the same place from its manifest.
#[macro_export]
macro_rules! icon {
    ($name:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/icons/",
            $name,
            ".svg"
        ))
        .as_slice()
    };
}

pub use crate::icon;

/// An icon in two colours, those of the theme instead of those of its file.
/// To be kept from one frame to the next, not made again.
pub fn two_tone(icon: &[u8]) -> Arc<Image> {
    let color = |color: u32| format!("#{color:06X}");
    let svg = String::from_utf8_lossy(icon)
        .replace("#8F8F8F", &color(theme::MUTED))
        .replace("#AB6314", &color(theme::BRAND))
        .replace("#D37918", &color(theme::BRAND));
    Arc::new(Image::from_bytes(ImageFormat::SVG, svg.into_bytes()))
}
