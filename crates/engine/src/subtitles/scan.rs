//! Finds all the subtitles of a media, without waiting for them to be played.

use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use crossbeam_channel::Sender;
use ffmpeg_next::{self as ffmpeg, Packet};
use log::{debug, warn};

use super::{Cue, TrackId, decode};
use crate::control::Control;
use crate::{Location, streams};

/// How long to leave the disk alone when playback waits for it.
const GIVE_WAY: Duration = Duration::from_millis(50);

/// Reads the file from start to end, for its subtitles only. That can take a
/// while: some formats have no list of what is where.
pub(crate) fn run(
    location: &Location,
    origin: f64,
    cues: Sender<(TrackId, Cue)>,
    control: &Control,
) {
    let mut input = match location.open(control) {
        Ok(input) => input,
        Err(e) => {
            warn!("subtitles: cannot read {location} again: {e}");
            return;
        }
    };
    let (_, mut decoder) = decode::open(&input, origin);
    decoder.send_to(cues);
    let wanted = decoder.streams();
    streams::read_only(&mut input, |index| wanted.contains(&index));
    while !control.is_stopped() {
        if control.starved.load(Ordering::Relaxed) {
            thread::sleep(GIVE_WAY);
            continue;
        }
        let mut packet = Packet::empty();
        match packet.read(&mut input) {
            Ok(()) => {
                if decoder.decode(&packet).is_err() {
                    return; // the player is gone
                }
            }
            Err(ffmpeg::Error::InvalidData) => {}
            Err(e) => {
                debug!("subtitles: all read: {e}");
                return;
            }
        }
    }
}
