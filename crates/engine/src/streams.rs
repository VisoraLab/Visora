//! Choosing what is read of a file.

use ffmpeg_next::{Stream, ffi::AVDiscard, format::context::Input};

/// Skips the streams that are not `wanted`. For many formats, their data is
/// then not even read from the disk. Packets of others may still come.
#[allow(unsafe_code)]
pub(crate) fn read_only(input: &mut Input, wanted: impl Fn(usize) -> bool) {
    let others: Vec<_> = (input.streams())
        .map(|stream: Stream| stream.index())
        .filter(|index| !wanted(*index))
        .collect();
    for index in others {
        if let Some(mut stream) = input.stream_mut(index) {
            // SAFETY: the stream is valid and exclusively borrowed, and this
            // field is meant to be set by the user of the library.
            unsafe { (*stream.as_mut_ptr()).discard = AVDiscard::AVDISCARD_ALL };
        }
    }
}
