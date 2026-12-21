//! Audio: decode → resample → ring buffer → sound card, and the clock
//! derived from what the card has played.

pub(crate) mod clock;
pub(crate) mod decode;
pub(crate) mod output;

/// Format the sound card wants, in interleaved `f32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeviceFormat {
    /// Frames (one sample per channel) per second.
    pub rate: u32,
    pub channels: u16,
}

/// Ring buffer length, in seconds of audio.
const RING_SECONDS: f64 = 0.5;

/// Creates the ring buffer between the decoder and the device callback.
pub(crate) fn ring(format: DeviceFormat) -> (rtrb::Producer<f32>, rtrb::Consumer<f32>) {
    let frames = (f64::from(format.rate) * RING_SECONDS) as usize;
    rtrb::RingBuffer::new(frames * usize::from(format.channels))
}
