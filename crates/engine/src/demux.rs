//! Demux thread: reads packets from the container and routes them by stream.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use ffmpeg_next::{self as ffmpeg, Packet, format::context::Input};
use log::{debug, error, warn};

use crate::packets::{PacketTx, QueuedBytes, enough_buffered};

/// How long to sleep when the queues are full enough (same as `ffplay`).
const FULL_WAIT: Duration = Duration::from_millis(10);

/// Where to send the packets of one stream.
pub(crate) struct Route {
    pub stream: usize,
    pub queue: PacketTx,
}

/// Reads every packet of `input` and sends it to the matching route.
///
/// Returns when the file ends, on an unrecoverable read error, when `stop`
/// is set, or when every decoder is gone. Returning drops the queues, which
/// tells the decoders there is nothing more to come.
pub(crate) fn run(
    mut input: Input,
    mut routes: Vec<Route>,
    queued: QueuedBytes,
    stop: Arc<AtomicBool>,
) {
    while !routes.is_empty() {
        while enough_buffered(routes.iter().map(|r| r.queue.len()), queued.get()) {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            thread::sleep(FULL_WAIT);
        }
        if stop.load(Ordering::Relaxed) {
            return;
        }

        let mut packet = Packet::empty();
        match packet.read(&mut input) {
            Ok(()) => {
                let Some(i) = routes.iter().position(|r| r.stream == packet.stream()) else {
                    continue; // a stream we do not play
                };
                if routes[i].queue.send(packet).is_err() {
                    debug!("demux: decoder of stream {} gone", routes[i].stream);
                    routes.swap_remove(i);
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
