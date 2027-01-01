//! Pure computations behind what is displayed.

use std::ops::Range;

use gpui::{Bounds, Pixels, Point, Size, point, size};
use i18n::tr;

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

/// Where `mouse` is between the bottom of `bounds`, for 0, and the top, for 1.
pub fn height(mouse: Point<Pixels>, bounds: Bounds<Pixels>) -> f32 {
    if bounds.size.height <= Pixels::ZERO {
        return 0.0;
    }
    ((bounds.bottom() - mouse.y) / bounds.size.height).clamp(0.0, 1.0)
}

/// Joins ranges, by order of start, that overlap or are less than `gap` apart.
pub fn join(ranges: impl Iterator<Item = Range<f32>>, gap: f32) -> Vec<Range<f32>> {
    let mut joined: Vec<Range<f32>> = Vec::new();
    for range in ranges {
        match joined.last_mut() {
            Some(last) if range.start <= last.end + gap => last.end = last.end.max(range.end),
            _ => joined.push(range),
        }
    }
    joined
}

/// Cards of the same size, side by side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub columns: usize,
    /// Width of a card.
    pub card: Pixels,
}

/// As many cards as fit in `width`, `gap` apart and at least `smallest` wide.
pub fn grid(width: Pixels, smallest: Pixels, gap: Pixels) -> Grid {
    let columns = (((width + gap) / (smallest + gap)) as usize).max(1);
    let card = (width - gap * (columns - 1) as f32) / columns as f32;
    Grid {
        columns,
        card: card.max(Pixels::ZERO),
    }
}

/// `01:02:03`
pub fn time(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    format!("{h:02}:{m:02}:{s:02}")
}

/// `01:02:03:045`, to the millisecond.
pub fn precise_time(seconds: f64) -> String {
    let total = (seconds.max(0.0) * 1000.0).round() as u64;
    format!("{}:{:03}", time((total / 1000) as f64), total % 1000)
}

/// `02:03`, or `1:02:03` from one hour.
pub fn short_time(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// `1h 2m`
pub fn rounded_time(seconds: f64) -> String {
    match hours_and_minutes(seconds) {
        (0, minutes) => tr!("time-minutes", minutes = minutes),
        (hours, minutes) => tr!("time-hours", hours = hours, minutes = minutes),
    }
}

/// Rounded up to the minute.
fn hours_and_minutes(seconds: f64) -> (u64, u64) {
    let minutes = (seconds.max(0.0) / 60.0).ceil() as u64;
    (minutes / 60, minutes % 60)
}

/// `10 Seconds`, or `2 Minutes` if that is exact.
pub fn whole_time(seconds: u32) -> String {
    match seconds {
        s if s > 0 && s % 60 == 0 => tr!("minutes", count = (s / 60)),
        s => tr!("seconds", count = s),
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
    fn close_ranges_are_joined() {
        let ranges = [0.1..0.4, 0.2..0.3, 0.41..0.5, 0.7..0.8];
        assert_eq!(join(ranges.into_iter(), 0.05), [0.1..0.5, 0.7..0.8]);
    }

    #[test]
    fn cards_fill_the_width() {
        let columns_of = |width| grid(px(width), px(200.0), px(10.0));
        let two = Grid {
            columns: 2,
            card: px(200.0),
        };
        assert_eq!(columns_of(410.0), two);
        assert_eq!(columns_of(409.0).columns, 1);
        // Never without a column, even in a tiny window.
        assert_eq!(columns_of(50.0).columns, 1);
        assert_eq!(columns_of(-50.0).card, px(0.0));
    }

    #[test]
    fn times() {
        assert_eq!(time(-1.0), "00:00:00");
        assert_eq!(time(63.9), "00:01:03");
        assert_eq!(time(3723.0), "01:02:03");
        assert_eq!(precise_time(42.023), "00:00:42:023");
        assert_eq!(precise_time(59.9996), "00:01:00:000");
        assert_eq!(short_time(1386.2), "23:06");
        assert_eq!(short_time(3723.0), "1:02:03");
        assert_eq!(hours_and_minutes(7380.0), (2, 3));
        assert_eq!(hours_and_minutes(10.0), (0, 1));
    }
}
