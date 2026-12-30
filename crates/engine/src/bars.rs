//! The black bars written in the pixels of a video, such as those of a film
//! made wider than the 16:9 picture it was put in.
//!
//! Nothing in the file says they are there: they are found by looking at a few
//! pictures, spread over the media, on a thread of their own.

use ffmpeg_next::{
    self as ffmpeg,
    codec::{self, threading},
    format::{Pixel, context::Input},
    media,
    software::scaling::{self, Flags},
    util::frame,
};
use log::debug;

use crate::control::Control;
use crate::look::{Flip, Orientation, Rotation};
use crate::thumbnail::key_frame;
use crate::{Location, timeline};

/// Where to look, as shares of the duration: neither the credits at both ends,
/// nor a single scene.
const POSITIONS: [f64; 6] = [0.15, 0.3, 0.45, 0.6, 0.75, 0.9];
/// Pictures that must show something for the result to be trusted: one dark
/// scene would make the bars look larger than they are.
const MIN_PICTURES: usize = 3;
/// Mean brightness of a black line, from 0 to 255. Black is 16 in most videos,
/// whose range is limited, and 0 in the others.
const BLACK_MEAN: u32 = 32;
/// Brightest pixel of a black line: a dark line of a scene has some light.
const BLACK_MAX: u8 = 64;
/// Smaller bars, as a share of a side, are ignored: the edges of many videos
/// are only darker.
const MIN_BAR: f32 = 0.005;
/// A side must keep this share: more is a dark picture, not bars.
const MIN_KEPT: f32 = 0.2;

/// The black bars around a picture, as shares of its height (`top`, `bottom`)
/// or width (`left`, `right`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Bars {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

impl Bars {
    /// The same bars on the picture turned as `orientation` says.
    pub fn oriented(self, orientation: Orientation) -> Self {
        let Self {
            top,
            bottom,
            left,
            right,
        } = self;
        // Clockwise: what was on the left comes to the top.
        let turned = match orientation.rotation {
            Rotation::None => self,
            Rotation::Quarter => Self {
                top: left,
                right: top,
                bottom: right,
                left: bottom,
            },
            Rotation::Half => Self {
                top: bottom,
                right: left,
                bottom: top,
                left: right,
            },
            Rotation::ThreeQuarters => Self {
                top: right,
                right: bottom,
                bottom: left,
                left: top,
            },
        };
        match orientation.flip {
            Flip::None => turned,
            Flip::Horizontal => Self {
                left: turned.right,
                right: turned.left,
                ..turned
            },
            Flip::Vertical => Self {
                top: turned.bottom,
                bottom: turned.top,
                ..turned
            },
        }
    }

    /// Whether there is anything to take away.
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }
}

/// Looks for the bars of the video stream `stream` of the media at `location`.
/// Blocks for as long as a few pictures take to decode, and gives up when
/// `control` is stopped. `None` if the pictures do not tell.
pub(crate) fn detect(location: &Location, stream: usize, control: &Control) -> Option<Bars> {
    let mut input = location
        .open(control)
        .inspect_err(|e| debug!("bars: cannot open the media: {e}"))
        .ok()?;
    let found = (input.streams())
        .find(|s| s.index() == stream && s.parameters().medium() == media::Type::Video)?;
    let origin = timeline::start_seconds(&found).unwrap_or(0.0);
    let mut context = codec::Context::from_parameters(found.parameters()).ok()?;
    // Playback needs the other cores more.
    context.set_threading(threading::Config::count(1));
    let mut decoder = context.decoder().video().ok()?;
    let duration = input.duration(); // in units of AV_TIME_BASE

    let mut pictures = Vec::new();
    let mut gray = Gray::default();
    for share in POSITIONS {
        if control.is_stopped() {
            return None;
        }
        if duration > 0 {
            seek(&mut input, origin, duration as f64 * share);
        }
        // Without a duration, the next key frames, one after the other.
        let Some(frame) = key_frame(&mut input, stream, &mut decoder) else {
            continue;
        };
        decoder.flush();
        match gray.of(&frame) {
            Ok(plane) => pictures.extend(bars_of(&plane)),
            Err(e) => debug!("bars: cannot convert a picture: {e}"),
        }
    }
    let bars = combine(&pictures);
    debug!("bars: {bars:?}, from {} pictures", pictures.len());
    bars
}

/// Moves to the key frame before `position`, in units of `AV_TIME_BASE` from
/// the start, `origin` in seconds.
fn seek(input: &mut Input, origin: f64, position: f64) {
    let at = (origin * f64::from(ffmpeg::ffi::AV_TIME_BASE) + position) as i64;
    if let Err(e) = input.seek(at, ..at) {
        debug!("bars: cannot seek: {e}");
    }
}

/// The brightness of a picture, a byte for each pixel, row by row.
struct Plane {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

/// Converts pictures to their brightness, with the same converter while their
/// format stays the same.
#[derive(Default)]
struct Gray {
    scaler: Option<(scaling::Context, (Pixel, u32, u32))>,
}

impl Gray {
    fn of(&mut self, frame: &frame::Video) -> Result<Plane, ffmpeg::Error> {
        let (width, height) = (frame.width(), frame.height());
        let key = (frame.format(), width, height);
        let scaler = match &mut self.scaler {
            Some((scaler, known)) if *known == key => scaler,
            slot => {
                let scaler = scaling::Context::get(
                    frame.format(),
                    width,
                    height,
                    Pixel::GRAY8,
                    width,
                    height,
                    Flags::POINT, // same size: nothing to mix
                )?;
                &mut slot.insert((scaler, key)).0
            }
        };
        let mut output = frame::Video::empty();
        scaler.run(frame, &mut output)?;
        let (width, height) = (width as usize, height as usize);
        let mut pixels = Vec::with_capacity(width * height);
        for row in output.data(0).chunks(output.stride(0)).take(height) {
            pixels.extend_from_slice(&row[..width]);
        }
        Ok(Plane {
            width,
            height,
            pixels,
        })
    }
}

/// The bars of one picture. `None` if it shows too little to tell, such as a
/// black picture between two scenes.
fn bars_of(plane: &Plane) -> Option<Bars> {
    let &Plane {
        width,
        height,
        ref pixels,
    } = plane;
    if width == 0 || height == 0 {
        return None;
    }
    let row = |y: usize| pixels[y * width..(y + 1) * width].iter().copied();
    let column = |x: usize| (0..height).map(move |y| pixels[y * width + x]);
    let top = (0..height).take_while(|&y| is_black(row(y))).count();
    if top == height {
        return None;
    }
    let bottom = (0..height).rev().take_while(|&y| is_black(row(y))).count();
    let left = (0..width).take_while(|&x| is_black(column(x))).count();
    let right = (0..width)
        .rev()
        .take_while(|&x| is_black(column(x)))
        .count();
    let share = |count: usize, side: usize| count as f32 / side as f32;
    let bars = Bars {
        top: share(top, height),
        bottom: share(bottom, height),
        left: share(left, width),
        right: share(right, width),
    };
    let kept = (1.0 - bars.top - bars.bottom).min(1.0 - bars.left - bars.right);
    (kept >= MIN_KEPT).then_some(bars)
}

fn is_black(line: impl Iterator<Item = u8>) -> bool {
    let (mut sum, mut count) = (0u32, 0u32);
    for pixel in line {
        if pixel > BLACK_MAX {
            return false;
        }
        sum += u32::from(pixel);
        count += 1;
    }
    count > 0 && sum <= BLACK_MEAN * count
}

/// What all the pictures agree on: on each side, the smallest bar, since a
/// dark scene only makes them look larger.
fn combine(pictures: &[Bars]) -> Option<Bars> {
    if pictures.len() < MIN_PICTURES {
        return None;
    }
    let side = |of: fn(&Bars) -> f32| {
        let smallest = pictures.iter().map(of).fold(f32::INFINITY, f32::min);
        if smallest < MIN_BAR { 0.0 } else { smallest }
    };
    Some(Bars {
        top: side(|bars| bars.top),
        bottom: side(|bars| bars.bottom),
        left: side(|bars| bars.left),
        right: side(|bars| bars.right),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grey picture with black bars of so many pixels.
    fn picture(width: usize, height: usize, [top, bottom, left, right]: [usize; 4]) -> Plane {
        let mut pixels = vec![120; width * height];
        for y in 0..height {
            for x in 0..width {
                if y < top || y >= height - bottom || x < left || x >= width - right {
                    pixels[y * width + x] = 16;
                }
            }
        }
        Plane {
            width,
            height,
            pixels,
        }
    }

    #[test]
    fn finds_the_bars_of_a_wide_film() {
        // 2:1 in 16:9, like 1920×960 in 1920×1080.
        let bars = bars_of(&picture(192, 108, [6, 6, 0, 0])).unwrap();
        assert_eq!(bars.top, 6.0 / 108.0);
        assert_eq!(bars.bottom, 6.0 / 108.0);
        assert_eq!((bars.left, bars.right), (0.0, 0.0));
    }

    #[test]
    fn a_dark_line_with_some_light_is_not_a_bar() {
        let mut plane = picture(100, 50, [0, 0, 0, 0]);
        plane.pixels[..100].fill(10);
        plane.pixels[50] = 200; // a star in the night
        assert_eq!(bars_of(&plane).unwrap().top, 0.0);
    }

    #[test]
    fn black_pictures_tell_nothing() {
        assert_eq!(bars_of(&picture(100, 50, [50, 0, 0, 0])), None);
        assert_eq!(bars_of(&picture(100, 50, [21, 21, 0, 0])), None);
    }

    #[test]
    fn a_dark_scene_does_not_enlarge_the_bars() {
        let film = Bars {
            top: 0.06,
            bottom: 0.06,
            ..Bars::default()
        };
        let dark = Bars { top: 0.2, ..film };
        let combined = combine(&[film, dark, film]).unwrap();
        assert_eq!(combined, film);
        assert_eq!(combine(&[film, film]), None, "too few pictures");
    }

    #[test]
    fn thin_bars_are_ignored() {
        let edge = Bars {
            left: 0.002,
            ..Bars::default()
        };
        assert!(combine(&[edge; 3]).unwrap().is_empty());
    }

    #[test]
    fn bars_turn_with_the_picture() {
        let bars = Bars {
            top: 0.1,
            bottom: 0.2,
            left: 0.3,
            right: 0.4,
        };
        let quarter = Orientation {
            rotation: Rotation::Quarter,
            flip: Flip::None,
        };
        let turned = bars.oriented(quarter);
        assert_eq!((turned.top, turned.right), (0.3, 0.1));
        assert_eq!((turned.bottom, turned.left), (0.4, 0.2));
        let flipped = Orientation {
            rotation: Rotation::Quarter,
            flip: Flip::Horizontal,
        };
        let flipped = bars.oriented(flipped);
        assert_eq!((flipped.left, flipped.right), (0.1, 0.2));
    }
}
