//! Draws the sound being heard, over the video.

use std::time::Instant;

use engine::{Player, Sound};
use gpui::{
    Background, Canvas, Div, IntoElement, ParentElement as _, PathBuilder, Pixels, Styled as _,
    canvas, div, fill, linear_color_stop, linear_gradient, point, px, relative, rgb, size,
};

use crate::settings::Visualizer;
use crate::theme;

/// Samples to look at: 43 ms at 48 kHz. More would be late, fewer would mix up
/// the low notes.
const SAMPLES: usize = 2048;
/// Part of them that the waveform shows.
const WAVE: usize = SAMPLES / 2;
const BARS: usize = 48;
/// How much a bar falls per second, for a height of 1. It rises at once.
const FALL: f32 = 1.5;

/// What is drawn. Remembers the bars, to make them fall slowly.
#[derive(Default)]
pub struct Drawing {
    bars: Vec<f32>,
    wave: Vec<f32>,
    updated: Option<Instant>,
}

impl Drawing {
    /// Listens to `player`.
    pub fn update(&mut self, kind: Visualizer, player: Option<&Player>) {
        let now = Instant::now();
        let sound = player.and_then(|player| player.sound(now, SAMPLES));
        match kind {
            Visualizer::Disabled => *self = Self::default(),
            Visualizer::Spectrum => {
                let elapsed = (self.updated).map_or(0.0, |at| (now - at).as_secs_f32());
                let bars = sound.map_or(vec![0.0; BARS], |sound| sound.bands(BARS));
                self.bars.resize(BARS, 0.0);
                for (bar, level) in self.bars.iter_mut().zip(bars) {
                    *bar = level.max(*bar - FALL * elapsed);
                }
                self.updated = Some(now);
            }
            Visualizer::Waveform => self.wave = sound.map(steady).unwrap_or_default(),
        }
    }

    /// `raised` leaves room below.
    pub fn overlay(&self, kind: Visualizer, raised: Pixels) -> Option<Div> {
        let drawing = match kind {
            Visualizer::Disabled => return None,
            Visualizer::Spectrum => spectrum(self.bars.clone()).into_any_element(),
            Visualizer::Waveform => waveform(self.wave.clone()).into_any_element(),
        };
        Some(
            div()
                .absolute()
                .left_0()
                .bottom(raised)
                .w_full()
                .h(relative(0.35))
                .p_6()
                .child(drawing),
        )
    }
}

/// Part of a sound, that starts where it rises: otherwise a note would jump
/// from left to right.
fn steady(sound: Sound) -> Vec<f32> {
    let Sound { mut samples, .. } = sound;
    let last = samples.len().saturating_sub(WAVE);
    let start = (samples[..last].windows(2))
        .position(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
        .unwrap_or(0);
    samples.drain(..start);
    samples.truncate(WAVE);
    samples
}

/// From `BRAND` at the bottom to `ACCENT` at the top.
fn gradient() -> Background {
    linear_gradient(
        0.0,
        linear_color_stop(rgb(theme::BRAND), 0.0),
        linear_color_stop(rgb(theme::ACCENT), 1.0),
    )
}

fn spectrum(bars: Vec<f32>) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let step = bounds.size.width / bars.len().max(1) as f32;
            for (i, level) in bars.iter().enumerate() {
                let height = (bounds.size.height * *level).max(px(2.0));
                let corner = point(bounds.left() + step * i as f32, bounds.bottom() - height);
                let bar = gpui::Bounds::new(corner, size(step * 0.7, height));
                window.paint_quad(fill(bar, gradient()).corner_radii(px(2.0)));
            }
        },
    )
    .size_full()
}

fn waveform(wave: Vec<f32>) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let step = bounds.size.width / wave.len().max(2) as f32;
            let mut path = PathBuilder::stroke(px(2.0));
            for (i, sample) in wave.iter().enumerate() {
                let height = bounds.size.height / 2.0 * sample.clamp(-1.0, 1.0);
                let at = point(bounds.left() + step * i as f32, bounds.center().y - height);
                match i {
                    0 => path.move_to(at),
                    _ => path.line_to(at),
                }
            }
            if wave.len() < 2 {
                return;
            }
            match path.build() {
                Ok(path) => window.paint_path(path, rgb(theme::BRAND)),
                Err(e) => log::warn!("cannot draw the sound: {e}"),
            }
        },
    )
    .size_full()
}
