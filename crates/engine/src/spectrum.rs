//! What a sound is made of, to draw it.

use std::f32::consts::{PI, TAU};

/// The lowest and the highest frequencies shown, in Hz.
const LOWEST: f32 = 40.0;
const HIGHEST: f32 = 16_000.0;
/// The quietest level shown, in decibels.
const FLOOR: f32 = -60.0;
/// Music is quieter in high frequencies: raises them, in decibels per octave.
const TILT: f32 = 3.0;

/// A short piece of what is being heard, in mono.
#[derive(Debug, Clone)]
pub struct Sound {
    pub samples: Vec<f32>,
    /// Samples per second.
    pub rate: u32,
}

impl Sound {
    /// How loud `count` ranges of frequencies are, from the lowest, from 0 to
    /// 1. Each spans as many notes as the others.
    pub fn bands(&self, count: usize) -> Vec<f32> {
        let power = power_spectrum(&self.samples);
        if power.is_empty() {
            return vec![0.0; count];
        }
        let per_bin = self.rate as f32 / (2 * power.len()) as f32;
        let highest = HIGHEST.min(self.rate as f32 / 2.0);
        let edge = |i: usize| LOWEST * (highest / LOWEST).powf(i as f32 / count as f32);
        (0..count)
            .map(|i| {
                let first = ((edge(i) / per_bin) as usize).min(power.len() - 1);
                let last = ((edge(i + 1) / per_bin) as usize).clamp(first + 1, power.len());
                let loudest = power[first..last].iter().copied().fold(0.0, f32::max);
                let tilt = TILT * (edge(i) / LOWEST).log2();
                let level = 10.0 * loudest.max(f32::MIN_POSITIVE).log10() + tilt;
                // The tilt must not show what cannot be heard.
                if level - tilt < FLOOR - 30.0 {
                    0.0
                } else {
                    ((level - FLOOR) / -FLOOR).clamp(0.0, 1.0)
                }
            })
            .collect()
    }
}

/// The power of each frequency up to half the sample rate: 1 for a sine as loud
/// as possible. Uses as many samples as the largest power of two.
fn power_spectrum(samples: &[f32]) -> Vec<f32> {
    let Some(bits) = samples.len().checked_ilog2().filter(|bits| *bits > 0) else {
        return Vec::new();
    };
    let len = 1 << bits;
    // A Hann window: fading at both ends avoids frequencies that are not there.
    let window = |i: usize| 0.5 - 0.5 * (TAU * i as f32 / len as f32).cos();
    let mut values: Vec<_> = (samples[samples.len() - len..].iter().enumerate())
        .map(|(i, sample)| (sample * window(i), 0.0))
        .collect();
    fft(&mut values, bits);
    let scale = 4.0 / len as f32; // half for the window, half for the mirror
    (values[..len / 2].iter())
        .map(|(re, im)| (re * re + im * im) * scale * scale)
        .collect()
}

/// The classic radix-2 fast Fourier transform, in place, of `1 << bits` complex
/// numbers.
fn fft(values: &mut [(f32, f32)], bits: u32) {
    let len = values.len();
    for i in 0..len {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if i < j {
            values.swap(i, j);
        }
    }
    let mut half = 1;
    while half < len {
        for block in values.chunks_mut(2 * half) {
            let (even, odd) = block.split_at_mut(half);
            for (k, (a, b)) in even.iter_mut().zip(odd).enumerate() {
                let (sin, cos) = (-PI * k as f32 / half as f32).sin_cos();
                let turned = (b.0 * cos - b.1 * sin, b.0 * sin + b.1 * cos);
                *b = (a.0 - turned.0, a.1 - turned.1);
                *a = (a.0 + turned.0, a.1 + turned.1);
            }
        }
        half *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_is_in_its_band() {
        let rate = 48_000;
        let tone = |hz: f32| Sound {
            samples: (0..2048)
                .map(|i| (TAU * hz * i as f32 / rate as f32).sin())
                .collect(),
            rate,
        };
        let power = power_spectrum(&tone(3000.0).samples); // bin 128
        assert!((power[128] - 1.0).abs() < 0.01, "{}", power[128]);
        assert!(power[140] < 1e-6 && power[100] < 1e-6);

        let loudest = |hz| {
            let bands = tone(hz).bands(6);
            let at = (0..6).max_by(|a, b| bands[*a].total_cmp(&bands[*b]));
            at.unwrap()
        };
        assert_eq!([60.0, 1000.0, 10_000.0].map(loudest), [0, 3, 5]);
        let silence = Sound {
            samples: vec![0.0; 2048],
            rate,
        };
        assert_eq!(silence.bands(6), [0.0; 6]);
    }
}
