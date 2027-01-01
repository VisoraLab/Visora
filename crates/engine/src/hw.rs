//! Hardware decoding through the system's API to the GPU's video decoder: D3D11VA
//! on Windows, VAAPI elsewhere.
//!
//! `ffmpeg-next` has no wrapper for FFmpeg's hardware contexts, so this module
//! calls the C API directly. All of that is behind safe functions. Android
//! decodes on the GPU otherwise (`mediacodec.rs`), but plays backward with
//! what reads surfaces.
#![allow(unsafe_code)]

#[cfg(not(target_os = "android"))]
use std::ptr;

use ffmpeg_next::{self as ffmpeg, ffi, format::Pixel, util::frame};
#[cfg(not(target_os = "android"))]
use ffmpeg_next::{Codec, codec};
use log::debug;
#[cfg(windows)]
use log::info;
#[cfg(windows)]
use windows::{Win32::Graphics::Direct3D11::ID3D11Device, core::Interface as _};

#[cfg(windows)]
use crate::surface;

/// The API, for the logs.
#[cfg(windows)]
pub(crate) const API: &str = "D3D11VA";
#[cfg(not(any(windows, target_os = "android")))]
pub(crate) const API: &str = "VAAPI";

#[cfg(windows)]
const DEVICE_TYPE: ffi::AVHWDeviceType = ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA;
#[cfg(not(any(windows, target_os = "android")))]
const DEVICE_TYPE: ffi::AVHWDeviceType = ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI;

/// Pictures a front-end drawing with the GPU keeps from the decoder: waiting
/// to be shown (about 7, see `FRAME_QUEUE`), on screen, and still being drawn.
#[cfg(not(target_os = "android"))]
const HELD_SURFACES: i32 = 12;

/// Whether FFmpeg can run `codec` on a device of [`API`].
///
/// Says nothing about the actual GPU: that is only known once decoding starts,
/// and FFmpeg then falls back to the CPU by itself.
#[cfg(not(target_os = "android"))]
pub(crate) fn supports(codec: &Codec) -> bool {
    let method = ffi::AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as i32;
    (0..)
        .map_while(|i| {
            // SAFETY: `codec` points to a static codec description. The result
            // is null past the last entry, or points to static data.
            unsafe { ffi::avcodec_get_hw_config(codec.as_ptr(), i).as_ref() }
        })
        .any(|config| config.device_type == DEVICE_TYPE && config.methods & method != 0)
}

/// An open device of [`API`] (a reference-counted `AVHWDeviceContext`).
#[cfg(not(target_os = "android"))]
pub(crate) struct HwDevice(*mut ffi::AVBufferRef);

#[cfg(not(target_os = "android"))]
// SAFETY: this is the only pointer to this `AVBufferRef`, whose reference
// count is atomic, and it may be released from any thread.
unsafe impl Send for HwDevice {}

#[cfg(not(target_os = "android"))]
impl HwDevice {
    /// Opens the default GPU.
    pub(crate) fn open() -> Result<Self, ffmpeg::Error> {
        let mut device = ptr::null_mut();
        // SAFETY: `device` is a valid place to write the new reference to; null
        // name and options mean "default".
        let ret = unsafe {
            ffi::av_hwdevice_ctx_create(&mut device, DEVICE_TYPE, ptr::null(), ptr::null_mut(), 0)
        };
        if ret < 0 {
            return Err(ffmpeg::Error::from(ret));
        }
        Ok(Self(device))
    }

    /// Makes the decoder about to be opened from `context` use this device.
    ///
    /// FFmpeg's default format negotiation then picks the GPU when it can
    /// decode the stream, and the CPU otherwise.
    /// `keep_surfaces`: its pictures will stay in GPU memory until displayed.
    pub(crate) fn attach(
        &self,
        context: &mut codec::Context,
        keep_surfaces: bool,
    ) -> Result<(), ffmpeg::Error> {
        #[cfg(windows)]
        let keep_surfaces = keep_surfaces && self.share_surfaces();
        // SAFETY: `self.0` is a valid reference for as long as `self` lives.
        let device = unsafe { ffi::av_buffer_ref(self.0) };
        if device.is_null() {
            return Err(ffmpeg::Error::from(ffi::AVERROR(ffi::ENOMEM)));
        }
        // SAFETY: the context is valid and exclusively borrowed. It takes over
        // the new reference and releases it when freed; the previous one, if
        // any, is released here (unref accepts a pointer to null).
        unsafe {
            let context = context.as_mut_ptr();
            ffi::av_buffer_unref(&mut (*context).hw_device_ctx);
            (*context).hw_device_ctx = device;
            if keep_surfaces {
                (*context).extra_hw_frames = HELD_SURFACES;
            }
        }
        Ok(())
    }

    /// Makes the decoders opened from now on draw in textures that another
    /// device can open. Returns whether this GPU can.
    #[cfg(windows)]
    fn share_surfaces(&self) -> bool {
        // SAFETY: `self.0` holds an `AVHWDeviceContext` of D3D11VA, as
        // `DEVICE_TYPE` asked. No decoder uses it yet, so nothing else reads or
        // writes it, and its device lives as long as it does.
        unsafe {
            let context = (*(*self.0).data.cast::<ffi::AVHWDeviceContext>())
                .hwctx
                .cast::<ffi::AVD3D11VADeviceContext>();
            let Some(device) =
                ID3D11Device::from_raw_borrowed(&*(&raw const (*context).device).cast())
            else {
                return false;
            };
            if let Err(e) = surface::check_sharing(device) {
                info!("video: this GPU cannot share its pictures, copying them instead: {e}");
                return false;
            }
            (*context).MiscFlags |= surface::SHARED;
        }
        true
    }
}

#[cfg(not(target_os = "android"))]
impl Drop for HwDevice {
    fn drop(&mut self) {
        // SAFETY: we own this reference. Decoders using the device have theirs.
        unsafe { ffi::av_buffer_unref(&mut self.0) };
    }
}

/// Whether `frame` is a GPU surface, whose pixels the CPU may not be able to
/// read: those of MediaCodec drawing to a window never are.
pub(crate) fn is_surface(frame: &frame::Video) -> bool {
    matches!(
        frame.format(),
        Pixel::VAAPI | Pixel::D3D11 | Pixel::MEDIACODEC
    )
}

/// Makes the pixels of GPU surfaces readable by the CPU.
#[derive(Default)]
pub(crate) struct SurfaceReader {
    /// Mapping failed once on this GPU, as always with D3D11VA: do not try again.
    cannot_map: bool,
}

impl SurfaceReader {
    /// Returns the pixels of `surface`, usually as NV12 (P010 for 10 bits).
    ///
    /// Only the pixels: timestamps stay on `surface`. Drop the result soon, as
    /// it can keep the surface from being reused by the decoder.
    pub(crate) fn read(&mut self, surface: &frame::Video) -> Result<frame::Video, ffmpeg::Error> {
        if !self.cannot_map {
            match map(surface) {
                Ok(pixels) => return Ok(pixels),
                Err(e) => {
                    debug!("video: cannot map GPU surfaces, copying them instead: {e}");
                    self.cannot_map = true;
                }
            }
        }
        download(surface)
    }
}

/// Gives direct access to the memory of `surface`, without any copy.
///
/// `DIRECT` matters: without it the driver first copies the surface, which
/// takes three times as much CPU on an Intel integrated GPU.
fn map(surface: &frame::Video) -> Result<frame::Video, ffmpeg::Error> {
    let mut pixels = frame::Video::empty();
    let flags = ffi::AV_HWFRAME_MAP_READ as i32 | ffi::AV_HWFRAME_MAP_DIRECT as i32;
    // SAFETY: both frames are valid, and `pixels` is empty as required. On
    // success it holds its own reference to the surface, so the memory stays
    // mapped until `pixels` is dropped. It is only ever read.
    let ret = unsafe { ffi::av_hwframe_map(pixels.as_mut_ptr(), surface.as_ptr(), flags) };
    if ret < 0 {
        return Err(ffmpeg::Error::from(ret));
    }
    Ok(pixels)
}

/// Copies `surface` to main memory. Unlike [`SurfaceReader::read`], the result can
/// be kept.
pub(crate) fn download(surface: &frame::Video) -> Result<frame::Video, ffmpeg::Error> {
    let mut pixels = frame::Video::empty();
    // SAFETY: both frames are valid; FFmpeg allocates the empty one.
    let ret = unsafe { ffi::av_hwframe_transfer_data(pixels.as_mut_ptr(), surface.as_ptr(), 0) };
    if ret < 0 {
        return Err(ffmpeg::Error::from(ret));
    }
    Ok(pixels)
}
