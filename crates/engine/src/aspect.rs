//! The shape of the pixels of a video: not square in some, such as DVDs.
#![allow(unsafe_code)]

use ffmpeg_next::{Rational, Stream, util::frame};

/// What the container says, which most decoders do not know about.
/// `ffmpeg-next` does not wrap that field.
pub(crate) fn of_stream(stream: &Stream) -> Option<f64> {
    // SAFETY: the pointer is valid as long as `stream`, and the field is copied.
    let ratio = unsafe { (*stream.as_ptr()).sample_aspect_ratio };
    known(ratio.into())
}

/// Width of a pixel of `frame` divided by its height. Like FFmpeg's own player,
/// trusts the `container` first. Square if nothing tells.
pub(crate) fn of_frame(frame: &frame::Video, container: Option<f64>) -> f64 {
    container
        .or_else(|| known(frame.aspect_ratio()))
        .unwrap_or(1.0)
}

/// `None` for 0, which means unknown.
fn known(ratio: Rational) -> Option<f64> {
    let ratio = f64::from(ratio);
    (ratio.is_finite() && ratio > 0.0).then_some(ratio)
}
