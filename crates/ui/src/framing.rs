//! Where the picture of a video is drawn, as its [`Framing`] says.

use engine::Bars;
use gpui::{Bounds, Interpolate, Pixels, Point, Size, point, px, size};

pub use common::framing::{Crop, Framing, FramingChange, Ratio, Zoom};

use crate::layout;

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

/// Places a picture in the middle of `bounds`, as `framing` says. `picture` is
/// its size at 1:1, in pixels of the screen, of which there are `scale` in one
/// of `bounds`. `bars` are those the engine found in it, as it is shown.
pub fn place(
    framing: &Framing,
    picture: Size<f32>,
    bars: Option<Bars>,
    bounds: Bounds<Pixels>,
    scale: f32,
) -> Placed {
    let whole = whole(framing, picture);
    let (shift, kept) = kept(framing.crop, bars, whole);
    let fit = layout::fit(kept, bounds);
    let fitted = fit.size.width / px(kept.width);
    let factor = match framing.zoom {
        Zoom::Fit => fitted,
        Zoom::Fill => {
            fitted * (bounds.size.width / fit.size.width).max(bounds.size.height / fit.size.height)
        }
        Zoom::Quarter => 0.25 / scale,
        Zoom::Half => 0.5 / scale,
        Zoom::Original => 1.0 / scale,
        Zoom::Double => 2.0 / scale,
    };
    let scaled = |size: Size<f32>| size.map(|side| px(side * factor));
    // What is kept is in the middle, even when the bars on both sides differ.
    let shown = Bounds::centered_at(bounds.center(), scaled(kept));
    let shift = point(px(shift.x * factor), px(shift.y * factor));
    Placed {
        picture: Bounds::centered_at(bounds.center() - shift, scaled(whole)),
        visible: shown.intersect(&bounds),
    }
}

/// The width of what `framing` shows of a picture, divided by its height: the proportions
/// of a window without bars around it. The arguments are those of [`place`].
pub fn shown_ratio(framing: &Framing, picture: Size<f32>, bars: Option<Bars>) -> Option<f32> {
    let (_, kept) = kept(framing.crop, bars, whole(framing, picture));
    (kept.width > 0.0 && kept.height > 0.0).then_some(kept.width / kept.height)
}

/// The size of the whole picture, in the shape that `framing` forces.
fn whole(framing: &Framing, picture: Size<f32>) -> Size<f32> {
    match framing.aspect {
        Some(aspect) => size(picture.height * aspect.value(), picture.height),
        None => picture,
    }
}

/// The part of a picture of size `whole` that `crop` keeps: how far its middle is
/// from that of the picture, and its size.
fn kept(crop: Crop, bars: Option<Bars>, whole: Size<f32>) -> (Point<f32>, Size<f32>) {
    let everything = (point(0.0, 0.0), whole);
    match crop {
        Crop::Nothing => everything,
        Crop::Bars => bars.map_or(everything, |bars| {
            let Bars {
                top,
                bottom,
                left,
                right,
            } = bars;
            (
                point(
                    whole.width * (left - right) / 2.0,
                    whole.height * (top - bottom) / 2.0,
                ),
                size(
                    whole.width * (1.0 - left - right),
                    whole.height * (1.0 - top - bottom),
                ),
            )
        }),
        Crop::Ratio(crop) => {
            let kept = if whole.width > whole.height * crop.value() {
                size(whole.height * crop.value(), whole.height)
            } else {
                size(whole.width, whole.width / crop.value())
            };
            (point(0.0, 0.0), kept)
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

    fn cropped(name: &str) -> Crop {
        Crop::Ratio(named(name).unwrap())
    }

    #[test]
    fn crop_enlarges_what_is_kept() {
        // A 4:3 film with bars on both sides, in a 16:9 video.
        let framing = Framing {
            crop: cropped("4:3"),
            ..Framing::default()
        };
        let placed = place(
            &framing,
            size(1600.0, 900.0),
            None,
            area(0.0, 0.0, 800.0, 600.0),
            1.0,
        );
        assert_eq!(placed.visible, area(0.0, 0.0, 800.0, 600.0));
        let picture = placed.picture;
        assert!((picture.size.width / px(1.0) - 1066.67).abs() < 0.1);
        assert_eq!(picture.center(), placed.visible.center());
    }

    #[test]
    fn zoom_never_leaves_the_bounds() {
        let bounds = area(10.0, 20.0, 400.0, 400.0);
        let placed = |zoom, scale| {
            let framing = Framing {
                zoom,
                ..Framing::default()
            };
            place(&framing, size(800.0, 400.0), None, bounds, scale)
        };
        assert_eq!(
            placed(Zoom::Fit, 1.0).visible,
            area(10.0, 120.0, 400.0, 200.0)
        );
        assert_eq!(placed(Zoom::Fill, 1.0).visible, bounds);
        assert_eq!(
            placed(Zoom::Fill, 1.0).picture,
            area(-190.0, 20.0, 800.0, 400.0)
        );
        assert_eq!(placed(Zoom::Double, 1.0).visible, bounds);
        // On a screen of twice the density.
        let original = placed(Zoom::Original, 2.0);
        assert_eq!(original.picture, area(10.0, 120.0, 400.0, 200.0));
    }

    #[test]
    fn aspect_applies_before_the_crop() {
        let framing = Framing {
            aspect: named("16:9"),
            crop: cropped("1:1"),
            ..Framing::default()
        };
        let placed = place(
            &framing,
            size(400.0, 300.0),
            None,
            area(0.0, 0.0, 900.0, 900.0),
            1.0,
        );
        assert_eq!(placed.visible, area(0.0, 0.0, 900.0, 900.0));
        assert!((placed.picture.size.width / px(1.0) - 1600.0).abs() < 0.1);
    }

    #[test]
    fn bars_are_left_out_even_when_uneven() {
        // 2:1 in 16:9, with a larger bar at the bottom, on a 2:1 screen.
        let bars = Bars {
            top: 0.05,
            bottom: 0.0611,
            ..Bars::default()
        };
        let bounds = area(0.0, 0.0, 1000.0, 500.0);
        let placed = |crop| {
            let framing = Framing {
                crop,
                ..Framing::default()
            };
            place(&framing, size(1600.0, 900.0), Some(bars), bounds, 1.0)
        };
        let cropped = placed(Crop::Bars);
        let visible = cropped.visible;
        assert!(
            (visible.size.width / px(1.0) - 1000.0).abs() < 2.0,
            "{visible:?}"
        );
        assert!(
            (visible.size.height / px(1.0) - 500.0).abs() < 0.1,
            "{visible:?}"
        );
        // The top bar is just above the bounds.
        let top = cropped.picture.size.height * bars.top;
        assert!(((cropped.picture.top() + top) / px(1.0)).abs() < 0.1);
        let unknown = place(&Framing::default(), size(1600.0, 900.0), None, bounds, 1.0);
        assert_eq!(placed(Crop::Nothing), unknown);
    }

    #[test]
    fn the_ratio_shown_leaves_no_bar_around() {
        let picture = size(1600.0, 900.0);
        let bars = Some(Bars {
            top: 0.1,
            bottom: 0.1,
            ..Bars::default()
        });
        for crop in [Crop::Nothing, Crop::Bars, cropped("4:3")] {
            let framing = Framing {
                crop,
                ..Framing::default()
            };
            let ratio = shown_ratio(&framing, picture, bars).unwrap();
            let bounds = area(0.0, 0.0, 480.0, 480.0 / ratio);
            let visible = place(&framing, picture, bars, bounds, 1.0).visible;
            assert!((visible.size.width - bounds.size.width).abs() < px(0.1));
            assert!((visible.size.height - bounds.size.height).abs() < px(0.1));
        }
    }
}
