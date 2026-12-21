//! Audio: decode → resample → ring buffer → sound card, and the clock
//! derived from what the card has played.

mod backward;
pub(crate) mod clock;
pub(crate) mod decode;
pub(crate) mod dynamics;
pub(crate) mod equalizer;
pub(crate) mod output;
mod resample;
pub(crate) mod stereo;
mod stretch;
pub(crate) mod track;

use std::sync::Arc;

use crate::control::Control;
use clock::AudioShared;
use track::Source;

/// Format the sound card wants, in interleaved `f32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeviceFormat {
    /// Frames (one sample per channel) per second.
    pub rate: u32,
    pub channels: u16,
}

/// Where the decoder sends its sound.
pub(crate) struct Sink {
    pub samples: rtrb::Producer<f32>,
    pub shared: Arc<AudioShared>,
}

/// A sound card that is playing. Dropping it stops the sound.
pub(crate) struct Card {
    pub sink: Sink,
    /// Keeps the card open.
    pub guard: Box<dyn Send>,
}

/// What the audio decoder must do differently, from the next seek on.
pub(crate) enum Change {
    /// Play on another sound card.
    Card(Sink),
    /// Decode another track.
    Source(Source),
    /// Play it that many seconds later, or earlier if negative.
    Delay(f64),
    /// Give up: there is no sound card left.
    Stop,
}

/// Opens the default sound card. Tests put a simulated one in its place.
pub(crate) type OpenCard = Box<dyn FnMut(&Arc<Control>) -> Result<Card, String> + Send>;

/// Ring buffer length, in seconds of audio.
const RING_SECONDS: f64 = 0.5;

/// Creates the ring buffer between the decoder and the device callback.
pub(crate) fn ring(format: DeviceFormat) -> (rtrb::Producer<f32>, rtrb::Consumer<f32>) {
    let frames = (f64::from(format.rate) * RING_SECONDS) as usize;
    rtrb::RingBuffer::new(frames * usize::from(format.channels))
}
