//! Hardware decoding on Android, through MediaCodec: the video decoders of the
//! phone.
//!
//! Unlike VAAPI, FFmpeg does not lend the GPU to its usual decoders: it has
//! decoders of their own, named after the codec (`hevc_mediacodec`), which
//! call Java and give their frames in main memory, mostly as NV12. They need
//! the Java VM: see [`crate::android::use_java`].
//!
//! They can also draw their pictures to a window instead, and leave them in GPU
//! memory: see [`open_drawing`]. `ffmpeg-next` has no wrapper for this part of
//! FFmpeg, so this module calls its C API directly, behind safe functions.
#![allow(unsafe_code)]

use std::ffi::{c_int, c_void};
use std::sync::Arc;

use ffmpeg_next::{
    self as ffmpeg, Codec, Dictionary, Rational,
    codec::{self, Id, decoder},
    ffi,
    util::frame,
};
use ndk::media_error::MediaError;

use crate::surface::Images;

/// What FFmpeg reads from `AVHWDeviceContext.hwctx` for MediaCodec, from
/// libavutil/hwcontext_mediacodec.h, which ffmpeg-sys-next does not bind.
#[repr(C)]
struct AVMediaCodecDeviceContext {
    surface: *mut c_void,
    native_window: *mut c_void,
    create_window: c_int,
}

/// Why a decoder that draws its pictures could not be opened.
#[derive(Debug, thiserror::Error)]
pub(crate) enum DrawingError {
    #[error("cannot create the image reader: {0}")]
    Reader(#[source] MediaError),
    #[error("cannot open the decoder: {0}")]
    Decoder(#[source] ffmpeg::Error),
}

unsafe extern "C" {
    // From libavcodec/mediacodec.h, which ffmpeg-sys-next does not bind.
    fn av_mediacodec_release_buffer(buffer: *mut c_void, render: c_int) -> c_int;
}

/// The MediaCodec decoder of `id`, if FFmpeg has one. Says nothing about the
/// phone, which may lack a decoder for this codec or this profile: opening it,
/// or the first frames, then fail.
pub(crate) fn decoder(id: Id) -> Option<Codec> {
    let name = match id {
        Id::H264 => "h264_mediacodec",
        Id::HEVC => "hevc_mediacodec",
        Id::AV1 => "av1_mediacodec",
        Id::VP8 => "vp8_mediacodec",
        Id::VP9 => "vp9_mediacodec",
        Id::MPEG2VIDEO => "mpeg2_mediacodec",
        Id::MPEG4 => "mpeg4_mediacodec",
        _ => return None,
    };
    decoder::find_by_name(name)
}

/// Opens `codec`, a MediaCodec decoder, from `context`, drawing its pictures to
/// a new [`Images`] instead of copying them to main memory. Its frames are then
/// only handles, to give to [`Images::render`].
pub(crate) fn open_drawing(
    mut context: codec::Context,
    codec: Codec,
    time_base: Rational,
) -> Result<(decoder::Video, Arc<Images>), DrawingError> {
    // SAFETY: the context is valid, and these fields are set from the stream's
    // parameters. The pixel format is a valid `AVPixelFormat` or `NONE`.
    let (width, height, bits) = unsafe {
        let context = &*context.as_ptr();
        let descriptor = ffi::av_pix_fmt_desc_get(context.pix_fmt);
        let bits = descriptor
            .as_ref()
            .map_or(8, |descriptor| descriptor.comp[0].depth);
        (context.width, context.height, bits)
    };
    let size = |value: c_int| u32::try_from(value).map_err(|_| MediaError::ErrorUnsupported);
    let images = Images::new(
        size(width).map_err(DrawingError::Reader)?,
        size(height).map_err(DrawingError::Reader)?,
        time_base,
        u32::try_from(bits).unwrap_or(8),
    )
    .map_err(DrawingError::Reader)?;
    let window = images.window().map_err(DrawingError::Reader)?;
    // SAFETY: the device context is created, filled and given to `context`,
    // which takes its reference, or freed. FFmpeg only stores the window here,
    // and acquires its own reference when the decoder opens, while `window` is
    // alive.
    unsafe {
        let mut device =
            ffi::av_hwdevice_ctx_alloc(ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_MEDIACODEC);
        if device.is_null() {
            return Err(DrawingError::Decoder(ffmpeg::Error::from(ffi::AVERROR(
                ffi::ENOMEM,
            ))));
        }
        let hardware = (*device).data.cast::<ffi::AVHWDeviceContext>();
        let mediacodec = (*hardware).hwctx.cast::<AVMediaCodecDeviceContext>();
        (*mediacodec).native_window = window.ptr().as_ptr().cast();
        let ret = ffi::av_hwdevice_ctx_init(device);
        if ret < 0 {
            ffi::av_buffer_unref(&mut device);
            return Err(DrawingError::Decoder(ffmpeg::Error::from(ret)));
        }
        let context = context.as_mut_ptr();
        ffi::av_buffer_unref(&mut (*context).hw_device_ctx);
        (*context).hw_device_ctx = device;
    }
    let mut decoder = context.decoder();
    decoder.set_packet_time_base(time_base);
    // MediaCodec through Java only draws to a Java `Surface`: the NDK one
    // draws to the window.
    let mut options = Dictionary::new();
    options.set("ndk_codec", "1");
    let decoder = (decoder.open_as_with(codec, options))
        .and_then(|opened| opened.video())
        .map_err(DrawingError::Decoder)?;
    drop(window);
    Ok((decoder, Arc::new(images)))
}

/// Draws `frame`, from a decoder of [`open_drawing`], to the window of its
/// [`Images`], which then receives it as an image.
pub(crate) fn render(frame: &frame::Video) -> Result<(), ffmpeg::Error> {
    // SAFETY: the frame is valid. For this format, `data[3]` is the
    // `AVMediaCodecBuffer` of the frame, which FFmpeg frees with it, and
    // releases only once.
    let ret = unsafe {
        let frame = &*frame.as_ptr();
        if frame.format != ffi::AVPixelFormat::AV_PIX_FMT_MEDIACODEC as c_int
            || frame.data[3].is_null()
        {
            return Err(ffmpeg::Error::InvalidData);
        }
        av_mediacodec_release_buffer(frame.data[3].cast(), 1)
    };
    if ret < 0 {
        return Err(ffmpeg::Error::from(ret));
    }
    Ok(())
}
