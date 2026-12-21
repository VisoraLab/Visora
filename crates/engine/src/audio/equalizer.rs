//! Makes some notes louder than others.
//!
//! One filter per band, one after the other. Each also reaches its neighbours:
//! the filters are tuned together, for the result to be what was asked at each
//! band.

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

const COUNT: usize = 10;
/// More would only be heard as noise.
const LIMIT: f64 = 20.0;
/// The same for a single filter, which may have to make up for its neighbours.
const FILTER_LIMIT: f64 = 30.0;
/// Times the filters are tuned again. Each brings them much closer.
const ROUNDS: usize = 8;
/// How much wider a filter is than the space between its neighbours, and its
/// smallest width in octaves. Narrower ones leave holes between the bands.
const OVERLAP: f64 = 1.6;
const NARROWEST: f64 = 1.0;
/// Rate of the sound, for [`Curve`]: about that of all sound cards.
const USUAL_RATE: u32 = 48_000;
/// Share of the rate above which a filter makes no sense.
const HIGHEST: f64 = 0.45;

/// How much louder to play each range of notes, in decibels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Equalizer {
    /// Of the whole sound, to make room for the bands.
    pub preamp: f32,
    /// Around each of [`Equalizer::FREQUENCIES`].
    pub bands: [f32; COUNT],
}

impl Equalizer {
    /// In hertz.
    pub const FREQUENCIES: [f32; COUNT] = [
        60.0, 170.0, 310.0, 600.0, 1000.0, 3000.0, 6000.0, 12000.0, 14000.0, 16000.0,
    ];
    /// Values go that far on both sides of 0.
    pub const LIMIT: f32 = LIMIT as f32;

    /// What it does to any note, without the preamp.
    pub fn curve(&self) -> Curve {
        Curve(design(self, USUAL_RATE))
    }
}

/// See [`Equalizer::curve`].
#[derive(Debug, Clone)]
pub struct Curve(Filters);

impl Curve {
    /// In decibels.
    pub fn at(&self, frequency: f32) -> f32 {
        let angle = TAU * f64::from(frequency) / f64::from(USUAL_RATE);
        self.0.level(angle) as f32
    }
}

/// The equalizer wanted, that the callback of the sound card reads without
/// waiting.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    /// Changes with `wanted`, and after it.
    version: AtomicU64,
    wanted: Mutex<Equalizer>,
}

impl Shared {
    pub(crate) fn set(&self, equalizer: Equalizer) {
        *self.wanted.lock().unwrap_or_else(PoisonError::into_inner) = equalizer;
        self.version.fetch_add(1, Ordering::Release);
    }

    /// The equalizer and its version, if that is not `known`. `None` also if it
    /// is being changed: to be asked again.
    fn newer(&self, known: Option<u64>) -> Option<(u64, Equalizer)> {
        let version = self.version.load(Ordering::Acquire);
        if known == Some(version) {
            return None;
        }
        let wanted = self.wanted.try_lock().ok()?;
        Some((version, *wanted))
    }
}

/// Applies the equalizer to the sound, as it is played.
pub(crate) struct Processor {
    rate: u32,
    channels: usize,
    version: Option<u64>,
    filters: Filters,
    /// For each channel, what its filters remember of the sound.
    memory: Vec<[Memory; COUNT]>,
    /// The same for the filters that replace them.
    next: Vec<[Memory; COUNT]>,
}

impl Processor {
    pub(crate) fn new(rate: u32, channels: usize) -> Self {
        Self {
            rate,
            channels,
            version: None,
            filters: Filters::NONE,
            memory: vec![Default::default(); channels],
            next: vec![Default::default(); channels],
        }
    }

    /// Whether it changes the sound.
    pub(crate) fn is_active(&self) -> bool {
        !self.filters.is_none()
    }

    /// Never allocates nor waits.
    pub(crate) fn apply(&mut self, wanted: &Shared, out: &mut [f32]) {
        if let Some((version, equalizer)) = wanted.newer(self.version) {
            self.version = Some(version);
            let filters = design(&equalizer, self.rate);
            if filters != self.filters {
                self.change(filters, out);
                return;
            }
        }
        if !self.is_active() {
            return;
        }
        for frame in out.chunks_exact_mut(self.channels) {
            for (sample, memory) in frame.iter_mut().zip(&mut self.memory) {
                *sample = self.filters.run(memory, *sample);
            }
        }
    }

    /// Goes from the current filters to others over the buffer: jumping there
    /// would click.
    fn change(&mut self, filters: Filters, out: &mut [f32]) {
        self.next.copy_from_slice(&self.memory);
        let frames = (out.len() / self.channels).max(1) as f32;
        for (i, frame) in out.chunks_exact_mut(self.channels).enumerate() {
            let done = (i + 1) as f32 / frames;
            let memories = self.memory.iter_mut().zip(&mut self.next);
            for (sample, (memory, next)) in frame.iter_mut().zip(memories) {
                let before = self.filters.run(memory, *sample);
                let after = filters.run(next, *sample);
                *sample = before + (after - before) * done;
            }
        }
        self.filters = filters;
        std::mem::swap(&mut self.memory, &mut self.next);
        if !self.is_active() {
            self.memory.fill(Default::default()); // nothing keeps it up to date
        }
    }
}

/// One filter per band, and what all samples are multiplied by.
#[derive(Debug, Clone, PartialEq)]
struct Filters {
    gain: f64,
    bands: [Biquad; COUNT],
}

impl Filters {
    const NONE: Self = Self {
        gain: 1.0,
        bands: [Biquad::NONE; COUNT],
    };

    fn is_none(&self) -> bool {
        *self == Self::NONE
    }

    fn run(&self, memory: &mut [Memory; COUNT], sample: f32) -> f32 {
        let input = f64::from(sample) * self.gain;
        let bands = self.bands.iter().zip(memory);
        bands.fold(input, |x, (band, memory)| band.run(memory, x)) as f32
    }

    /// What the bands do to a note, in decibels. `angle` is how far it turns
    /// from one sample to the next.
    fn level(&self, angle: f64) -> f64 {
        let (one, two) = (angle.cos(), (2.0 * angle).cos());
        let power: f64 = (self.bands.iter())
            .map(|band| band.power(one, two))
            .product();
        10.0 * power.log10()
    }
}

/// What a filter remembers of the sound.
type Memory = [f64; 2];

/// The usual small filter: each sample depends on the two before it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

impl Biquad {
    /// Changes nothing.
    const NONE: Self = Self {
        b: [1.0, 0.0, 0.0],
        a: [0.0; 2],
    };

    fn run(&self, memory: &mut Memory, x: f64) -> f64 {
        let y = self.b[0] * x + memory[0];
        memory[0] = self.b[1] * x - self.a[0] * y + memory[1];
        memory[1] = self.b[2] * x - self.a[1] * y;
        y
    }

    /// What the power of a note is multiplied by, from the cosines of its angle
    /// and of twice that.
    fn power(&self, one: f64, two: f64) -> f64 {
        let square = |[x, y, z]: [f64; 3]| {
            x * x + y * y + z * z + 2.0 * (x * y + y * z) * one + 2.0 * x * z * two
        };
        square(self.b) / square([1.0, self.a[0], self.a[1]])
    }
}

/// How a band is made, from the "Audio EQ Cookbook" of R. Bristow-Johnson.
#[derive(Debug, Clone, Copy)]
enum Shape {
    /// All the notes below.
    Shelf,
    /// The notes around it.
    Peak,
}

/// The part of a filter that does not depend on its gain.
#[derive(Debug, Clone, Copy)]
struct Band {
    shape: Shape,
    /// The note of the band.
    angle: f64,
    /// Where the filter is: for a shelf, half way to the next band.
    cos: f64,
    alpha: f64,
}

impl Band {
    /// `None` if the sound has no such notes.
    fn new(index: usize, rate: u32) -> Option<Self> {
        let rate = f64::from(rate);
        let note = |index: usize| f64::from(Equalizer::FREQUENCIES[index]);
        let center = note(index);
        if center > rate * HIGHEST {
            return None;
        }
        // In octaves.
        let below = (index.checked_sub(1)).map(|previous| (center / note(previous)).log2());
        let above = (index + 1 < COUNT).then(|| (note(index + 1) / center).log2());
        let (shape, place, quality) = match (below, above) {
            (None, Some(above)) => (
                Shape::Shelf,
                center * (above / 2.0).exp2(),
                std::f64::consts::FRAC_1_SQRT_2,
            ),
            _ => {
                let sides = [below.or(above), above.or(below)];
                let space = sides.into_iter().flatten().sum::<f64>() / 2.0;
                let ratio = (space * OVERLAP).max(NARROWEST).exp2();
                (Shape::Peak, center, ratio.sqrt() / (ratio - 1.0))
            }
        };
        let (sin, cos) = (TAU * place / rate).sin_cos();
        Some(Self {
            shape,
            angle: TAU * center / rate,
            cos,
            alpha: sin / (2.0 * quality),
        })
    }

    fn filter(&self, decibels: f64) -> Biquad {
        if decibels == 0.0 {
            return Biquad::NONE;
        }
        let Self { cos, alpha, .. } = *self;
        let a = 10f64.powf(decibels / 40.0);
        let (b, [a0, a1, a2]) = match self.shape {
            Shape::Peak => (
                [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
            ),
            Shape::Shelf => {
                let (more, less) = (a + 1.0, a - 1.0);
                let slope = 2.0 * a.sqrt() * alpha;
                (
                    [
                        a * (more - less * cos + slope),
                        2.0 * a * (less - more * cos),
                        a * (more - less * cos - slope),
                    ],
                    [
                        more + less * cos + slope,
                        -2.0 * (less + more * cos),
                        more + less * cos - slope,
                    ],
                )
            }
        };
        Biquad {
            b: b.map(|b| b / a0),
            a: [a1 / a0, a2 / a0],
        }
    }
}

/// The filters whose result, at each band, is what `equalizer` asks. Quick
/// enough for the callback of the sound card.
fn design(equalizer: &Equalizer, rate: u32) -> Filters {
    let within = |decibels: f32| match decibels.is_finite() {
        true => f64::from(decibels).clamp(-LIMIT, LIMIT),
        false => 0.0,
    };
    let mut filters = Filters {
        gain: 10f64.powf(within(equalizer.preamp) / 20.0),
        ..Filters::NONE
    };
    let wanted = equalizer.bands.map(within);
    if wanted == [0.0; COUNT] {
        return filters;
    }
    let bands: [Option<Band>; COUNT] = std::array::from_fn(|i| Band::new(i, rate));
    let mut gains = [0.0; COUNT];
    for _ in 0..ROUNDS {
        for (i, band) in bands.iter().enumerate() {
            let Some(band) = band else { continue };
            let missing = wanted[i] - filters.level(band.angle);
            gains[i] = f64::clamp(gains[i] + missing, -FILTER_LIMIT, FILTER_LIMIT);
            filters.bands[i] = band.filter(gains[i]);
        }
    }
    filters
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROCK: Equalizer = Equalizer {
        preamp: 0.0,
        bands: [8.0, 4.8, -5.6, -8.0, -3.2, 4.0, 8.8, 11.2, 11.2, 11.2],
    };

    fn sine(frequency: f32, rate: u32, frames: usize) -> Vec<f32> {
        let step = std::f32::consts::TAU * frequency / rate as f32;
        (0..frames).map(|i| 0.1 * (step * i as f32).sin()).collect()
    }

    /// Not its peak, which can be between two samples.
    fn power(samples: &[f32]) -> f32 {
        samples.iter().map(|s| s * s).sum()
    }

    #[test]
    fn bands_get_what_they_ask() {
        let bass = Equalizer {
            preamp: 0.0,
            bands: [-8.0, 9.6, 9.6, 5.6, 1.6, -4.0, -8.0, -10.4, -11.2, -11.2],
        };
        let mut alone = Equalizer::default();
        alone.bands[4] = 20.0;
        for equalizer in [ROCK, bass, alone] {
            let curve = equalizer.curve();
            for (frequency, wanted) in Equalizer::FREQUENCIES.into_iter().zip(equalizer.bands) {
                let got = curve.at(frequency);
                assert!(
                    (got - wanted).abs() < 0.3,
                    "{frequency} Hz: {got} dB, not {wanted}"
                );
            }
        }
    }

    #[test]
    fn leaves_no_hole_between_bands() {
        let mut treble = Equalizer::default();
        treble.bands[7..].fill(12.0);
        let curve = treble.curve();
        for frequency in (12_000..=16_000).step_by(250) {
            let got = curve.at(frequency as f32);
            assert!((got - 12.0).abs() < 1.5, "{frequency} Hz: {got} dB");
        }
    }

    #[test]
    fn the_sound_follows_the_curve() {
        for rate in [44_100, 48_000, 96_000] {
            let shared = Shared::default();
            shared.set(ROCK);
            let mut processor = Processor::new(rate, 1);
            for (frequency, wanted) in [(600.0, -8.0), (6000.0, 8.8)] {
                let before = sine(frequency, rate, rate as usize);
                let mut sound = before.clone();
                (sound.chunks_mut(480)).for_each(|out| processor.apply(&shared, out));
                let end = rate as usize / 2..;
                let level = 10.0 * (power(&sound[end.clone()]) / power(&before[end])).log10();
                assert!(
                    (level - wanted).abs() < 0.1,
                    "{rate}: {level}, not {wanted}"
                );
            }
        }
    }

    #[test]
    fn changes_do_not_click() {
        let shared = Shared::default();
        let mut processor = Processor::new(48_000, 1);
        let mut sound = sine(100.0, 48_000, 48_000);
        for (i, out) in sound.chunks_mut(480).enumerate() {
            // Such as the user moving a slider, then turning everything off.
            shared.set(Equalizer {
                preamp: 0.0,
                bands: [if i < 80 { (i % 20) as f32 } else { 0.0 }; COUNT],
            });
            processor.apply(&shared, out);
        }
        let step = |sound: &[f32]| {
            let steps = sound.windows(2).map(|pair| (pair[1] - pair[0]).abs());
            steps.fold(0.0, f32::max)
        };
        let loudest = 10f32.powf(20.0 / 20.0);
        let smooth = step(&sine(100.0, 48_000, 480)) * loudest;
        assert!(step(&sound) < smooth * 1.5, "{} {smooth}", step(&sound));
        assert!(!processor.is_active());
        assert_eq!(sound[47_000..], sine(100.0, 48_000, 48_000)[47_000..]);
    }

    #[test]
    fn ignores_bands_that_the_card_cannot_play() {
        let shared = Shared::default();
        shared.set(ROCK);
        let mut processor = Processor::new(16_000, 1);
        let mut sound = sine(1000.0, 16_000, 16_000);
        processor.apply(&shared, &mut sound);
        assert!(sound.iter().all(|s| s.is_finite() && s.abs() < 1.0));
    }
}
