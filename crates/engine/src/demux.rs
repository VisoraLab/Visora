//! Demux thread: reads packets from the container and routes them by stream.

use crossbeam_channel::Sender;
use ffmpeg_next::{self as ffmpeg, Packet, format::context::Input};
use log::{debug, error, warn};

/// Reads every packet of `input` and sends those of `video_stream` to `video`.
///
/// Returns when the file ends, on an unrecoverable read error, or when the
/// receiving side is gone (the player was dropped). Closing `video` (by
/// returning, which drops it) tells the decoder there is nothing more to come.
pub(crate) fn run(mut input: Input, video_stream: usize, video: Sender<Packet>) {
    loop {
        let mut packet = Packet::empty();
        match packet.read(&mut input) {
            Ok(()) => {
                if packet.stream() != video_stream {
                    continue;
                }
                // Blocks while the channel is full: this is the back-pressure
                // that keeps the demuxer from reading the whole file ahead.
                if video.send(packet).is_err() {
                    debug!("demux: decoder gone, stopping");
                    return;
                }
            }
            Err(ffmpeg::Error::Eof) => {
                debug!("demux: end of file");
                return;
            }
            // A corrupt packet: the demuxer can resync on the next one.
            Err(ffmpeg::Error::InvalidData) => warn!("demux: skipping invalid packet"),
            // I/O errors are sticky in FFmpeg: retrying would loop forever.
            Err(e) => {
                error!("demux: read error, stopping: {e}");
                return;
            }
        }
    }
}
