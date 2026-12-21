//! Brings quiet and loud sounds closer.

/// Sounds above this level are made quieter: about that of a voice.
const THRESHOLD: f32 = 0.06;
/// Then, twice as loud only becomes this power of 2 as loud.
const SLOPE: f32 = 0.35;
/// What everything is multiplied by, for voices to be louder than before.
const MAKEUP: f32 = 2.8;
/// How long the level takes to follow the sound, in seconds.
const ATTACK: f32 = 0.005;
const RELEASE: f32 = 0.3;
/// How long the sound takes to come back after [`Limiter`] had to act.
const RECOVERY: f32 = 0.15;

/// How much of the way to a new value is left after one frame, to be nearly
/// there after `seconds`.
fn left_after_frame(seconds: f32, rate: u32) -> f32 {
    (-1.0 / (seconds * rate.max(1) as f32)).exp()
}

fn loudest(frame: &[f32]) -> f32 {
    frame
        .iter()
        .fold(0.0, |peak, sample| peak.max(sample.abs()))
}

/// Makes explosions quieter and voices louder, to watch a film without waking
/// up anyone.
pub(crate) struct NightMode {
    channels: usize,
    attack: f32,
    release: f32,
    /// How loud the sound is now.
    level: f32,
    /// From 0 to 1: how much of it is applied, at the end of the last buffer.
    amount: f32,
}

impl NightMode {
    pub(crate) fn new(rate: u32, channels: usize) -> Self {
        Self {
            channels,
            attack: left_after_frame(ATTACK, rate),
            release: left_after_frame(RELEASE, rate),
            level: 0.0,
            amount: 0.0,
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        self.amount > 0.0
    }

    /// Goes to the wanted state over the buffer: jumping there would click.
    pub(crate) fn apply(&mut self, wanted: bool, out: &mut [f32]) {
        let target = if wanted { 1.0 } else { 0.0 };
        if self.amount == 0.0 && !wanted {
            return;
        }
        let frames = (out.len() / self.channels).max(1) as f32;
        let step = (target - self.amount) / frames;
        for (i, frame) in out.chunks_exact_mut(self.channels).enumerate() {
            let peak = loudest(frame);
            let left = if peak > self.level {
                self.attack
            } else {
                self.release
            };
            self.level = peak + (self.level - peak) * left;
            let over = (self.level / THRESHOLD).max(1.0);
            let gain = MAKEUP * over.powf(SLOPE - 1.0);
            let amount = self.amount + step * (i + 1) as f32;
            let gain = 1.0 + (gain - 1.0) * amount;
            frame.iter_mut().for_each(|sample| *sample *= gain);
        }
        self.amount = target;
    }
}

/// Makes the sound quieter for the time it is too loud for the card, which would
/// otherwise cut its peaks: that is heard as cracks.
pub(crate) struct Limiter {
    channels: usize,
    recovery: f32,
    gain: f32,
}

impl Limiter {
    pub(crate) fn new(rate: u32, channels: usize) -> Self {
        Self {
            channels,
            recovery: left_after_frame(RECOVERY, rate),
            gain: 1.0,
        }
    }

    /// `needed` if something may have made the sound louder than it was.
    pub(crate) fn apply(&mut self, needed: bool, out: &mut [f32]) {
        if !needed && self.gain > 0.999 {
            self.gain = 1.0;
            return;
        }
        for frame in out.chunks_exact_mut(self.channels) {
            self.gain = 1.0 + (self.gain - 1.0) * self.recovery;
            self.gain = self.gain.min(1.0 / loudest(frame).max(1.0));
            frame.iter_mut().for_each(|sample| *sample *= self.gain);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn wave(volume: f32) -> Vec<f32> {
        (0..RATE)
            .map(|i| volume * (i as f32 * 0.05).sin())
            .collect()
    }

    #[test]
    fn night_mode_brings_levels_closer() {
        let play = |volume| {
            let mut sound = wave(volume);
            let mut night = NightMode::new(RATE, 1);
            (sound.chunks_mut(480)).for_each(|out| night.apply(true, out));
            loudest(&sound[RATE as usize / 2..])
        };
        let (voice, explosion) = (play(0.05), play(1.0));
        assert!(voice > 0.1, "voices are louder: {voice}");
        assert!(explosion < 0.6, "explosions are quieter: {explosion}");
        assert!(explosion > voice, "but still louder than voices");
    }

    #[test]
    fn limits_only_what_is_too_loud() {
        let mut limiter = Limiter::new(RATE, 1);
        let mut quiet = wave(0.9);
        limiter.apply(true, &mut quiet);
        assert_eq!(quiet, wave(0.9));
        let mut loud = wave(4.0);
        limiter.apply(true, &mut loud);
        assert!(loudest(&loud) <= 1.0, "{}", loudest(&loud));
        assert!(loudest(&loud[RATE as usize / 2..]) > 0.95);
    }
}
