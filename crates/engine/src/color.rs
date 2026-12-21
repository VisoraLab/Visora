//! Colour standards: which matrix turns a video's YUV into RGB.
//!
//! The same YUV values mean different colours in SD (BT.601), HD (BT.709) and
//! most UHD (BT.2020) videos. swscale assumes BT.601 unless told otherwise,
//! and `ffmpeg-next` does not wrap the call that does so.
#![allow(unsafe_code)]

use ffmpeg_next::{
    ffi,
    software::scaling,
    util::{
        color::{Range, Space},
        frame,
    },
};
use log::debug;

/// How the YUV values of a frame are to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Colors {
    /// One of the `SWS_CS_*` constants.
    matrix: i32,
    /// Values span 0-255 instead of the usual 16-235.
    full_range: bool,
}

impl Colors {
    pub(crate) fn of(frame: &frame::Video) -> Self {
        let matrix = match frame.color_space() {
            Space::BT709 => ffi::SWS_CS_ITU709,
            Space::BT470BG | Space::SMPTE170M => ffi::SWS_CS_ITU601,
            Space::SMPTE240M => ffi::SWS_CS_SMPTE240M,
            Space::BT2020NCL | Space::BT2020CL => ffi::SWS_CS_BT2020,
            // Not specified: many files do not say. By convention, HD uses
            // BT.709 and SD uses BT.601.
            _ if frame.width() >= 1280 || frame.height() > 576 => ffi::SWS_CS_ITU709,
            _ => ffi::SWS_CS_ITU601,
        };
        Self {
            matrix,
            full_range: frame.color_range() == Range::JPEG,
        }
    }

    /// Makes `scaler`, which converts YUV to RGB, use these colours.
    pub(crate) fn apply(self, scaler: &mut scaling::Context) {
        const UNCHANGED: i32 = 1 << 16; // 1.0 in 16.16 fixed point
        // SAFETY: the scaler is valid and exclusively borrowed. The tables are
        // static data of swscale, which copies what it needs from them.
        let ret = unsafe {
            let table = ffi::sws_getCoefficients(self.matrix);
            ffi::sws_setColorspaceDetails(
                scaler.as_mut_ptr(),
                table,
                self.full_range.into(),
                table,
                1, // screens expect full range RGB
                0,
                UNCHANGED,
                UNCHANGED,
            )
        };
        if ret < 0 {
            // Expected when the source is not YUV.
            debug!("video: swscale ignores {self:?}");
        }
    }
}
