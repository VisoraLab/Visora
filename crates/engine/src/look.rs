//! What the user changes in the picture itself: its orientation and colours.
//!
//! Pictures in main memory are changed here. For those left on the GPU, the
//! front-end's shader does the same with the matrices.

/// How to change every picture of a media.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Look {
    pub orientation: Orientation,
    pub colors: ColorChange,
}

/// The picture is rotated, then flipped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Orientation {
    pub rotation: Rotation,
    pub flip: Flip,
}

/// Clockwise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Rotation {
    #[default]
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Flip {
    #[default]
    None,
    /// Left and right are exchanged.
    Horizontal,
    /// Top and bottom are exchanged.
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorChange {
    /// Added to colours, which go from 0 to 1.
    pub brightness: f64,
    /// Multiplies the distance to the middle grey.
    pub contrast: f64,
    /// 0 for black and white, 1 for no change.
    pub saturation: f64,
    /// In degrees.
    pub hue: f64,
}

impl Default for ColorChange {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            hue: 0.0,
        }
    }
}

impl Orientation {
    /// Whether width and height are exchanged.
    pub(crate) fn is_sideways(self) -> bool {
        match self.rotation {
            Rotation::None | Rotation::Half => false,
            Rotation::Quarter | Rotation::ThreeQuarters => true,
        }
    }

    /// Rows of the matrix from `(x, y, 1)`, a place on screen, to the place of the
    /// decoded picture to show there. Both from 0 to 1, from the top left.
    pub(crate) fn matrix(self) -> [[i32; 3]; 2] {
        // 1 - x, if flipped.
        let flipped = [-1, 0, 1];
        let x = match self.flip {
            Flip::Horizontal => flipped,
            Flip::None | Flip::Vertical => [1, 0, 0],
        };
        let y = match self.flip {
            Flip::Vertical => [0, -1, 1],
            Flip::None | Flip::Horizontal => [0, 1, 0],
        };
        let opposite = |[a, b, c]: [i32; 3]| [-a, -b, 1 - c];
        match self.rotation {
            Rotation::None => [x, y],
            Rotation::Quarter => [y, opposite(x)],
            Rotation::Half => [opposite(x), opposite(y)],
            Rotation::ThreeQuarters => [opposite(y), x],
        }
    }
}

impl ColorChange {
    /// Rows of the matrix from `(red, green, blue, 1)` to the new red, green and
    /// blue. All from 0 to 1.
    pub(crate) fn matrix(self) -> [[f64; 4]; 3] {
        const RED: f64 = 0.2126;
        const BLUE: f64 = 0.0722;
        const GREEN: f64 = 1.0 - RED - BLUE;
        const LUMA: [f64; 3] = [RED, GREEN, BLUE];
        // The hue is an angle in the plane of the two differences with the luma,
        // once brought to the same scale.
        let blueness = |i: usize| (f64::from(u8::from(i == 2)) - LUMA[i]) / (1.0 - BLUE);
        let redness = |i: usize| (f64::from(u8::from(i == 0)) - LUMA[i]) / (1.0 - RED);
        let (sin, cos) = self.hue.to_radians().sin_cos();
        let (sin, cos) = (sin * self.saturation, cos * self.saturation);
        let offset = 0.5 - 0.5 * self.contrast + self.brightness;
        let mut rows = [[0.0, 0.0, 0.0, offset]; 3];
        for i in 0..3 {
            let blue = (blueness(i) * cos - redness(i) * sin) * (1.0 - BLUE);
            let red = (blueness(i) * sin + redness(i) * cos) * (1.0 - RED);
            // What keeps the luma the same.
            let green = -(RED * red + BLUE * blue) / GREEN;
            for (row, difference) in rows.iter_mut().zip([red, green, blue]) {
                row[i] = (LUMA[i] + difference) * self.contrast;
            }
        }
        rows
    }

    /// The matrix that does `before`, then this.
    #[cfg(any(target_os = "linux", target_os = "android", windows))]
    pub(crate) fn after(self, before: [[f64; 4]; 3]) -> [[f64; 4]; 3] {
        self.matrix().map(|row| {
            let mut result = [0.0, 0.0, 0.0, row[3]];
            for (factor, before) in row.iter().zip(before) {
                for (result, value) in result.iter_mut().zip(before) {
                    *result += factor * value;
                }
            }
            result
        })
    }
}

impl Look {
    /// The size of a picture once changed.
    pub(crate) fn size(self, width: u32, height: u32) -> (u32, u32) {
        if self.orientation.is_sideways() {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// The shape of its pixels once changed.
    pub(crate) fn pixel_aspect(self, aspect: f64) -> f64 {
        if self.orientation.is_sideways() {
            1.0 / aspect
        } else {
            aspect
        }
    }

    /// Changes a picture of `width * height` pixels, each the bytes B, G, R, A.
    pub(crate) fn apply(self, mut pixels: Vec<u8>, width: u32, height: u32) -> Vec<u8> {
        if self.colors != ColorChange::default() {
            recolor(&mut pixels, self.colors);
        }
        if self.orientation == Orientation::default() {
            return pixels;
        }
        reorder(&pixels, width, height, self)
    }
}

/// Shared between a few threads: it is a lot of work for a large picture.
fn recolor(pixels: &mut [u8], change: ColorChange) {
    let [red, green, blue] = change
        .matrix()
        .map(|[r, g, b, one]| [r, g, b, one * 255.0 + 0.5].map(|value| value as f32));
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let part = (pixels.len() / 4).div_ceil(threads).max(1) * 4;
    std::thread::scope(|scope| {
        for part in pixels.chunks_mut(part) {
            scope.spawn(move || {
                for pixel in part.as_chunks_mut::<4>().0 {
                    let [b, g, r, a] = *pixel;
                    let (b, g, r) = (f32::from(b), f32::from(g), f32::from(r));
                    // Conversions stay between 0 and 255.
                    let mix = |row: [f32; 4]| (row[0] * r + row[1] * g + row[2] * b + row[3]) as u8;
                    *pixel = [mix(blue), mix(green), mix(red), a];
                }
            });
        }
    });
}

fn reorder(pixels: &[u8], width: u32, height: u32, look: Look) -> Vec<u8> {
    let source = pixels.as_chunks::<4>().0;
    let (width, height) = (width as i32, height as i32);
    let (new_width, new_height) = look.size(width as u32, height as u32);
    let [column, row] = look.orientation.matrix();
    // Steps in `source` for a step to the right and one down in the result.
    let right = (column[0] + row[0] * width) as isize;
    let down = (column[1] + row[1] * width) as isize;
    let first = (column[2] * (width - 1) + row[2] * (height - 1) * width) as isize;
    let mut result = Vec::with_capacity(pixels.len());
    for y in 0..new_height as isize {
        let start = first + y * down;
        for x in 0..new_width as isize {
            result.extend_from_slice(&source[(start + x * right) as usize]);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotated_then_flipped() {
        // 1 2 3
        // 4 5 6
        let pixels: Vec<u8> = (1..=6).flat_map(|n| [n; 4]).collect();
        let shown = |rotation, flip| {
            let orientation = Orientation { rotation, flip };
            let look = Look {
                orientation,
                colors: ColorChange::default(),
            };
            let result = look.apply(pixels.clone(), 3, 2);
            result.iter().copied().step_by(4).collect::<Vec<_>>()
        };
        assert_eq!(shown(Rotation::Quarter, Flip::None), [4, 1, 5, 2, 6, 3]);
        assert_eq!(shown(Rotation::Half, Flip::None), [6, 5, 4, 3, 2, 1]);
        assert_eq!(
            shown(Rotation::ThreeQuarters, Flip::None),
            [3, 6, 2, 5, 1, 4]
        );
        assert_eq!(shown(Rotation::None, Flip::Horizontal), [3, 2, 1, 6, 5, 4]);
        assert_eq!(shown(Rotation::None, Flip::Vertical), [4, 5, 6, 1, 2, 3]);
        // Seen from the user: left and right, whatever the rotation.
        assert_eq!(
            shown(Rotation::Quarter, Flip::Horizontal),
            [1, 4, 2, 5, 3, 6]
        );
    }

    #[test]
    fn colors_change_as_expected() {
        let change = |colors, [r, g, b]: [u8; 3]| {
            let look = Look {
                colors,
                ..Look::default()
            };
            let result = look.apply(vec![b, g, r, 255], 1, 1);
            [result[2], result[1], result[0]]
        };
        let same = ColorChange::default();
        let turned = ColorChange { hue: 360.0, ..same };
        assert_eq!(change(turned, [200, 100, 50]), [200, 100, 50]);
        let gray = ColorChange {
            saturation: 0.0,
            hue: 90.0,
            ..same
        };
        assert_eq!(change(gray, [255, 0, 0]), [54, 54, 54]);
        // Grey has no hue.
        let turned = ColorChange { hue: 120.0, ..same };
        assert_eq!(change(turned, [90, 90, 90]), [90, 90, 90]);
        let bright = ColorChange {
            brightness: 0.2,
            contrast: 2.0,
            ..same
        };
        assert_eq!(change(bright, [0, 100, 255]), [0, 124, 255]);
    }

    /// The shader gets one matrix for what is done here in two steps.
    #[test]
    #[cfg(any(target_os = "linux", target_os = "android", windows))]
    fn matrices_are_chained_in_order() {
        let apply = |rows: [[f64; 4]; 3], [a, b, c]: [f64; 3]| {
            rows.map(|row| row[0] * a + row[1] * b + row[2] * c + row[3])
        };
        let first = [
            [1.2, 0.0, 1.6, -0.9],
            [1.2, -0.2, -0.5, 0.3],
            [1.2, 1.9, 0.0, -1.1],
        ];
        let change = ColorChange {
            brightness: 0.1,
            contrast: 1.3,
            saturation: 0.6,
            hue: 40.0,
        };
        let value = [0.5, 0.4, 0.6];
        let expected = apply(change.matrix(), apply(first, value));
        for (a, b) in apply(change.after(first), value).iter().zip(expected) {
            assert!((a - b).abs() < 1e-9, "{a} {b}");
        }
    }
}
