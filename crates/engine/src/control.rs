//! State shared by the player and its threads.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::Error;

/// Lets the player redirect its threads at any moment.
///
/// Every seek starts a new *generation*. Packets, pictures and sound carry the
/// generation they belong to, and whatever is not from the current one is
/// thrown away: nothing from the old position can show up after a seek.
#[derive(Debug, Default)]
pub(crate) struct Control {
    stop: AtomicBool,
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

    pub(crate) fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    /// Work done for `generation` is no longer wanted.
    pub(crate) fn is_stale(&self, generation: u64) -> bool {
        self.stop.load(Ordering::Acquire) || self.generation() != generation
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
