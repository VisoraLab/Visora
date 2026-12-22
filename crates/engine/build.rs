//! On Android, FFmpeg is static (packaging/android/ffmpeg/build.sh), and `ffmpeg-sys-next` only
//! links its own libraries: this links what they need, the `Libs` of its `libavcodec.pc`.

use std::env;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        return;
    }
    if let Ok(dir) = env::var("FFMPEG_DIR") {
        println!("cargo:rustc-link-search=native={dir}/lib");
    }
    // The AV1 decoder, built next to FFmpeg.
    println!("cargo:rustc-link-lib=static=dav1d");
    // From the system: zlib, and MediaCodec (the decoders of the phone) with what it uses.
    for lib in ["z", "android", "mediandk"] {
        println!("cargo:rustc-link-lib=dylib={lib}");
    }
}
