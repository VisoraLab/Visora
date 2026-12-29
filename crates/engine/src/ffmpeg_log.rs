//! What FFmpeg writes on its own, on the error output: every problem of a
//! damaged file, which it gets past anyway, often several times a second.

use ffmpeg_next as ffmpeg;
use log::Level;

/// The target of `RUST_LOG` that lets FFmpeg write: `RUST_LOG=ffmpeg=debug`
/// for its warnings and errors, `ffmpeg=trace` for all it says.
const TARGET: &str = "ffmpeg";

/// Lets FFmpeg write only what `RUST_LOG` asks for (see [`TARGET`]), its
/// fatal errors otherwise. To be called once the logger is set.
pub fn follow_log() {
    let level = if log::log_enabled!(target: TARGET, Level::Trace) {
        ffmpeg::util::log::Level::Info
    } else if log::log_enabled!(target: TARGET, Level::Debug) {
        ffmpeg::util::log::Level::Warning
    } else {
        ffmpeg::util::log::Level::Fatal
    };
    ffmpeg::util::log::set_level(level);
}
