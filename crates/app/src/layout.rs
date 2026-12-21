//! Pure computations behind what is displayed.

use gpui::{Bounds, Pixels, Size, point, size};

/// The largest area of the given proportions centred in `bounds`.
pub fn fit(content: Size<f32>, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let scale = (bounds.size.width / content.width).min(bounds.size.height / content.height);
    let size = size(scale * content.width, scale * content.height);
    let margin = bounds.size - size;
    Bounds::new(
        bounds.origin + point(margin.width / 2.0, margin.height / 2.0),
        size,
    )
}

/// Where `x` is along `bounds`, from 0 to 1.
pub fn fraction(x: Pixels, bounds: Bounds<Pixels>) -> f32 {
    if bounds.size.width <= Pixels::ZERO {
        return 0.0;
    }
    ((x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0)
}

/// `1:02:03`, or `2:03` under an hour.
pub fn time(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    fn area(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn video_keeps_its_proportions() {
        let hd = size(1920.0, 1080.0);
        let bars_above = fit(hd, area(10.0, 0.0, 1600.0, 1000.0));
        assert_eq!(bars_above, area(10.0, 50.0, 1600.0, 900.0));
        let bars_beside = fit(hd, area(0.0, 0.0, 1000.0, 450.0));
        assert_eq!(bars_beside, area(100.0, 0.0, 800.0, 450.0));
    }

    #[test]
    fn position_along_a_slider() {
        let bounds = area(100.0, 0.0, 200.0, 20.0);
        assert_eq!(fraction(px(150.0), bounds), 0.25);
        assert_eq!(fraction(px(0.0), bounds), 0.0);
        assert_eq!(fraction(px(900.0), bounds), 1.0);
        assert_eq!(fraction(px(5.0), area(0.0, 0.0, 0.0, 0.0)), 0.0);
    }

    #[test]
    fn times() {
        assert_eq!(time(-1.0), "0:00");
        assert_eq!(time(63.9), "1:03");
        assert_eq!(time(3723.0), "1:02:03");
    }
}
