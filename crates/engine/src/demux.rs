//! Demux thread: reads packets from the container and routes them by stream.

use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, TryRecvError};
use ffmpeg_next::{self as ffmpeg, Packet, format::context::Input};
use log::{debug, error, warn};

use crate::Error;
use crate::control::Control;
use crate::pace::{Direction, Pace};
use crate::packets::{Message, PacketTx, QueuedBytes, enough_buffered};
use crate::timeline::container_time;

/// How long to sleep when the queues are full enough (same as `ffplay`).
const FULL_WAIT: Duration = Duration::from_millis(10);

/// What the packets of a route are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Video,
    Audio,
    Subtitles,
}

impl Role {
    /// Reading goes on until the queue is full enough. Not for subtitles:
    /// they are so rare that it would never happen.
    fn is_paced(self) -> bool {
        match self {
            Role::Video | Role::Audio => true,
            Role::Subtitles => false,
        }
    }
}

/// What a demuxer gives to a decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Feed {
    /// The packets of that stream.
    Stream(usize),
    /// Only that there is nothing to expect: the user wants no sound.
    Nothing,
    /// Not even that: another demuxer takes care of it.
    Elsewhere,
}

impl Feed {
    fn is_stream(self) -> bool {
        match self {
            Feed::Stream(_) => true,
            Feed::Nothing | Feed::Elsewhere => false,
        }
    }
}

/// Where to send the packets of one stream.
pub(crate) struct Route {
    pub feed: Feed,
    pub queue: PacketTx,
    pub role: Role,
}

/// Request to continue from `position` (media time, in seconds).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Seek {
    pub generation: u64,
    pub position: f64,
    /// Where to start reading: elsewhere for a sound that is late or early.
    pub read_from: f64,
    /// Backward, the decoders do the reading.
    pub pace: Pace,
    /// What the audio decoder gets from there on.
    pub audio: Feed,
}

pub(crate) struct Demuxer {
    pub input: Input,
    pub routes: Vec<Route>,
    pub queued: QueuedBytes,
    /// The player holds the other end: closing it stops the thread.
    pub seeks: Receiver<Seek>,
    /// Media time 0 in the container's timeline, in seconds.
    pub origin: f64,
    pub control: Arc<Control>,
}

impl Demuxer {
    /// Reads packets and sends them to the matching routes, until the player
    /// or every decoder is gone.
    ///
    /// At the end of the file, or after an error, waits for a seek.
    pub(crate) fn run(self) {
        self.run_unless(false);
    }

    /// Like [`run`](Self::run), but reads nothing before the first seek.
    pub(crate) fn run_from_seek(self) {
        self.run_unless(true);
    }

    fn run_unless(mut self, mut at_end: bool) {
        let mut generation = 0;
        while self.routes.iter().any(|r| r.role.is_paced()) {
            let full = {
                let paced =
                    (self.routes.iter()).filter(|r| r.role.is_paced() && r.feed.is_stream());
                enough_buffered(paced.map(|r| r.queue.len()), self.queued.get())
            };
            let request = if at_end {
                self.seeks.recv().map(Some).map_err(|_| ())
            } else if full {
                match self.seeks.recv_timeout(FULL_WAIT) {
                    Ok(seek) => Ok(Some(seek)),
                    Err(RecvTimeoutError::Timeout) => Ok(None),
                    Err(RecvTimeoutError::Disconnected) => Err(()),
                }
            } else {
                match self.seeks.try_recv() {
                    Ok(seek) => Ok(Some(seek)),
                    Err(TryRecvError::Empty) => Ok(None),
                    Err(TryRecvError::Disconnected) => Err(()),
                }
            };
            match request {
                Err(()) => return, // the player is gone
                Ok(Some(seek)) => {
                    // Only the latest request matters.
                    let seek = self.seeks.try_iter().last().unwrap_or(seek);
                    generation = seek.generation;
                    at_end = !self.seek(seek);
                }
                Ok(None) if full => {}
                Ok(None) => at_end = !self.read(generation),
            }
        }
    }

    /// Reads one packet. Returns `false` if there is nothing more to read.
    fn read(&mut self, generation: u64) -> bool {
        let mut packet = Packet::empty();
        match packet.read(&mut self.input) {
            Ok(()) => {
                let stream = packet.stream();
                // Other streams are not played.
                if let Some(i) = self
                    .routes
                    .iter()
                    .position(|r| r.feed == Feed::Stream(stream))
                    && self.routes[i]
                        .queue
                        .send(generation, Message::Packet(packet))
                        .is_err()
                {
                    debug!("demux: decoder of stream {stream} gone");
                    self.routes.swap_remove(i);
                }
                true
            }
            // A corrupt packet: the demuxer can resync on the next one.
            Err(ffmpeg::Error::InvalidData) => {
                warn!("demux: skipping invalid packet");
                true
            }
            Err(ffmpeg::Error::Eof) => {
                debug!("demux: end of file");
                self.end(generation);
                false
            }
            // I/O errors are sticky in FFmpeg: retrying would loop forever.
            Err(e) => {
                error!("demux: read error: {e}");
                self.control.fail(generation, Error::Read(e));
                self.end(generation);
                false
            }
        }
    }

    /// Moves to the last key frame before the requested position. Returns
    /// `false` if there is nothing to read from there.
    fn seek(&mut self, seek: Seek) -> bool {
        let Seek {
            generation,
            position,
            read_from,
            pace,
            audio,
        } = seek;
        debug!("demux: seeking to {read_from:.3} s");
        for route in self.routes.iter_mut().filter(|r| r.role == Role::Audio) {
            route.feed = audio;
        }
        let ts = container_time(read_from, self.origin);
        clear_io_error(&mut self.input);
        // FFmpeg takes the end of the range as included.
        // Some files have no key frame before their very first timestamps:
        // then take the closest one.
        let result = match pace.direction {
            Direction::Forward => (self.input.seek(ts, ..ts)).or_else(|_| self.input.seek(ts, ..)),
            Direction::Backward => Ok(()),
        };
        self.broadcast(generation, || Message::Seek { position, pace });
        self.routes
            .retain(|r| r.feed != Feed::Nothing || r.queue.send(generation, Message::End).is_ok());
        if let Err(source) = result {
            error!("demux: cannot seek to {position:.3} s: {source}");
            self.control
                .fail(generation, Error::Seek { position, source });
            self.end(generation);
            return false;
        }
        match pace.direction {
            Direction::Forward => self.routes.iter().any(|r| r.feed.is_stream()),
            Direction::Backward => {
                self.routes.retain(|r| {
                    let message = Message::Backward(position);
                    !r.feed.is_stream() || r.queue.send(generation, message).is_ok()
                });
                false
            }
        }
    }

    /// Tells the decoders that nothing follows. Those without a stream
    /// already know.
    fn end(&mut self, generation: u64) {
        self.routes
            .retain(|r| !r.feed.is_stream() || r.queue.send(generation, Message::End).is_ok());
    }

    fn broadcast(&mut self, generation: u64, message: impl Fn() -> Message) {
        self.routes
            .retain(|r| r.feed == Feed::Elsewhere || r.queue.send(generation, message()).is_ok());
    }
}

/// Forgets a past read error, which FFmpeg would otherwise report forever.
///
/// The error may have been temporary (network drive, USB disk): if it was not,
/// the next read fails again.
#[allow(unsafe_code)]
fn clear_io_error(input: &mut Input) {
    // SAFETY: the context is valid and exclusively borrowed. `pb` is null for
    // formats that do not read a file, or valid as long as the context.
    unsafe {
        if let Some(io) = (*input.as_mut_ptr()).pb.as_mut() {
            io.error = 0;
            io.eof_reached = 0;
        }
    }
}
