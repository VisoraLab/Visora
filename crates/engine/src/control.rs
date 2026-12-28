//! State shared by the player and its threads.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::Error;
use crate::audio::equalizer;
use crate::audio::stereo::SharedMode;
use crate::look::Look;

/// What sound samples are multiplied by.
#[derive(Debug)]
pub(crate) struct Gain(AtomicU32);

impl Gain {
    pub(crate) fn set(&self, gain: f32) {
        self.0.store(gain.to_bits(), Ordering::Relaxed);
    }

    pub(crate) fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

impl Default for Gain {
    fn default() -> Self {
        Self(AtomicU32::new(1.0_f32.to_bits()))
    }
}

/// Set once the player is gone. Shared with what cannot hold the whole
/// [`Control`], such as FFmpeg's callback that gives up a slow read.
#[derive(Debug, Default, Clone)]
pub(crate) struct StopFlag(Arc<AtomicBool>);

impl StopFlag {
    pub(crate) fn is_set(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Lets the player redirect its threads at any moment.
///
/// Every seek starts a new *generation*. Packets, pictures and sound carry the
/// generation they belong to, and whatever is not from the current one is
/// thrown away: nothing from the old position can show up after a seek.
#[derive(Debug, Default)]
pub(crate) struct Control {
    /// Applied by the sound card's callback, whichever card it is.
    pub gain: Gain,
    /// The same.
    pub stereo: SharedMode,
    pub equalizer: equalizer::Shared,
    pub night_mode: AtomicBool,
    /// The front-end wants pictures left in GPU memory.
    pub gpu_pictures: AtomicBool,
    look: Mutex<Look>,
    /// Playback waits for the disk: whoever reads for something else must
    /// leave it alone.
    pub starved: AtomicBool,
    stop: StopFlag,
    generation: AtomicU64,
    /// Why reading stopped, with the generation it happened in.
    error: Mutex<Option<(u64, Error)>>,
}

impl Control {
    pub(crate) fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Starts a new generation and returns it.
    pub(crate) fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// For the pictures decoded from now on.
    pub(crate) fn set_look(&self, look: Look) {
        *self.look.lock().unwrap_or_else(PoisonError::into_inner) = look;
    }

    pub(crate) fn look(&self) -> Look {
        *self.look.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn stop(&self) {
        self.stop.0.store(true, Ordering::Release);
    }

    /// The player is gone.
    pub(crate) fn is_stopped(&self) -> bool {
        self.stop.is_set()
    }

    pub(crate) fn stop_flag(&self) -> StopFlag {
        self.stop.clone()
    }

    /// Work done for `generation` is no longer wanted.
    pub(crate) fn is_stale(&self, generation: u64) -> bool {
        self.is_stopped() || self.generation() != generation
    }

    pub(crate) fn fail(&self, generation: u64, error: Error) {
        *self.error.lock().unwrap_or_else(PoisonError::into_inner) = Some((generation, error));
    }

    /// Takes the error of the current generation, if any.
    pub(crate) fn take_error(&self) -> Option<Error> {
        let (generation, error) = self
            .error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        (generation == self.generation()).then_some(error)
    }
}
