//! Packet queues between the demuxer and the decoders.
//!
//! The queues are unbounded: with bounded ones, a badly interleaved file
//! could deadlock playback (demuxer blocked on a full video queue, while the
//! audio queue, and with it the audio clock, runs dry). Instead the demuxer
//! pauses only when *every* stream has enough packets, or when the queues
//! hold too many bytes in total, like `ffplay`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crossbeam_channel::{Receiver, SendError, Sender, unbounded};
use ffmpeg_next::Packet;

/// Packets per stream considered "enough" to pause demuxing.
const MIN_PACKETS: usize = 64;
/// Memory held by all packet queues together above which demuxing pauses,
/// provided no decoder is starving.
const MAX_BYTES: usize = 15 * 1024 * 1024;
/// Hard limit, even if a queue is empty.
const HARD_MAX_BYTES: usize = 4 * MAX_BYTES;

/// Total size of the packets waiting in all queues.
#[derive(Debug, Clone, Default)]
pub(crate) struct QueuedBytes(Arc<AtomicUsize>);

impl QueuedBytes {
    pub(crate) fn get(&self) -> usize {
        self.0.load(Ordering::Relaxed)
    }
}

pub(crate) struct PacketTx {
    tx: Sender<Packet>,
    bytes: QueuedBytes,
}

pub(crate) struct PacketRx {
    rx: Receiver<Packet>,
    bytes: QueuedBytes,
}

pub(crate) fn queue(bytes: &QueuedBytes) -> (PacketTx, PacketRx) {
    let (tx, rx) = unbounded();
    (
        PacketTx {
            tx,
            bytes: bytes.clone(),
        },
        PacketRx {
            rx,
            bytes: bytes.clone(),
        },
    )
}

impl PacketTx {
    pub(crate) fn send(&self, packet: Packet) -> Result<(), SendError<Packet>> {
        let size = packet.size();
        // Count before sending, so the receiver never subtracts first.
        self.bytes.0.fetch_add(size, Ordering::Relaxed);
        self.tx.send(packet).inspect_err(|_| {
            self.bytes.0.fetch_sub(size, Ordering::Relaxed);
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.tx.len()
    }
}

/// Iterates until the queue is closed (end of file) and empty.
impl Iterator for PacketRx {
    type Item = Packet;

    fn next(&mut self) -> Option<Packet> {
        let packet = self.rx.recv().ok()?;
        self.bytes.0.fetch_sub(packet.size(), Ordering::Relaxed);
        Some(packet)
    }
}

/// Whether the demuxer should pause, given the length of each active queue
/// and the total number of queued bytes.
pub(crate) fn enough_buffered(lens: impl IntoIterator<Item = usize>, bytes: usize) -> bool {
    let shortest = lens.into_iter().min();
    match shortest {
        None => false, // no active stream left: let the demuxer notice
        _ if bytes >= HARD_MAX_BYTES => true,
        // Never stop on size alone while a decoder is starving: that is the
        // deadlock described above.
        Some(0) => false,
        Some(len) => len >= MIN_PACKETS || bytes >= MAX_BYTES,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_only_when_all_queues_are_full() {
        assert!(!enough_buffered([64, 0], 0));
        assert!(!enough_buffered([500, 63], 0));
        assert!(enough_buffered([64, 64], 0));
        assert!(enough_buffered([64], 0));
        assert!(!enough_buffered([], 0));
    }

    #[test]
    fn pauses_when_too_many_bytes() {
        assert!(enough_buffered([500, 1], MAX_BYTES));
        assert!(
            !enough_buffered([500, 0], MAX_BYTES),
            "a decoder is starving"
        );
        assert!(enough_buffered([500, 0], HARD_MAX_BYTES));
    }
}
