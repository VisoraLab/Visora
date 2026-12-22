//! Hardware decoding on Android, through MediaCodec: the video decoders of the
//! phone.
//!
//! Unlike VAAPI, FFmpeg does not lend the GPU to its usual decoders: it has
//! decoders of their own, named after the codec (`hevc_mediacodec`), which
//! call Java and give their frames in main memory, mostly as NV12. They need
//! the Java VM: see [`crate::android::use_java`].

use ffmpeg_next::{Codec, codec::Id, decoder};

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
