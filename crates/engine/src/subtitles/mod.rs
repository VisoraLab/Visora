//! Subtitles: the tracks of the media and of separate files, and what is to be
//! read at a given time.
//!
//! Every text track is decoded as the media is read, shown or not: it costs
//! almost nothing, and makes choosing another one instantaneous.

mod ass;
pub(crate) mod decode;
mod external;
pub(crate) mod scan;

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};

use crate::pace::Direction;

pub use external::{SubtitleFile, beside, is_subtitle_file};

use crate::label::Label;

/// How long after a seek subtitles may still arrive while paused.
const LATE: Duration = Duration::from_millis(500);
/// Poll period to wait for them.
const LATE_POLL: Duration = Duration::from_millis(50);

/// Names a track of one [`Player`](crate::Player).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TrackId(usize);

impl TrackId {
    /// Its position among the tracks, from 0.
    pub fn index(self) -> usize {
        self.0
    }
}

/// Where a track comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// The media itself.
    Embedded(Label),
    /// A separate file, of that name.
    File(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub id: TrackId,
    pub origin: Origin,
    /// Can be shown. Tracks made of pictures cannot, for now.
    pub supported: bool,
}

/// How a part of a text looks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextStyle {
    pub bold: bool,
    pub italic: bool,
}

/// Lines to read, with their look.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Text {
    pub text: String,
    /// In order, only where the style is not the default one. In bytes.
    pub styles: Vec<(Range<usize>, TextStyle)>,
}

/// A text and when to show it, in seconds from the start of the media.
#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: Text,
}

/// The cues known of a track, by start time.
#[derive(Debug, Default)]
struct Cues(Vec<Arc<Cue>>);

impl Cues {
    /// Ignores a cue already there: seeking reads the same ones again. Returns
    /// whether it is a new one.
    fn insert(&mut self, cue: Cue) -> bool {
        let at = self.0.partition_point(|c| c.start <= cue.start);
        let known = self.0[..at]
            .iter()
            .rev()
            .take_while(|c| c.start == cue.start)
            .any(|c| **c == cue);
        if !known {
            self.0.insert(at, Arc::new(cue));
        }
        !known
    }

    fn started(&self, position: f64) -> &[Arc<Cue>] {
        &self.0[..self.0.partition_point(|c| c.start <= position)]
    }

    fn at(&self, position: f64) -> impl Iterator<Item = &Arc<Cue>> {
        self.started(position)
            .iter()
            .filter(move |c| position < c.end)
    }

    /// When [`at`](Self::at) next gives something else.
    fn next_change(&self, position: f64) -> Option<f64> {
        let next_start = self.0.get(self.started(position).len()).map(|c| c.start);
        self.at(position)
            .map(|c| c.end)
            .chain(next_start)
            .reduce(f64::min)
    }

    /// Like [`next_change`](Self::next_change), when playing backward.
    fn previous_change(&self, position: f64) -> Option<f64> {
        self.started(position)
            .iter()
            .flat_map(|c| [c.start, c.end])
            .filter(|at| (0.0..=position).contains(at) && *at > 0.0)
            .reduce(f64::max)
    }
}

/// The tracks of a player, and which one is shown.
pub(crate) struct Subtitles {
    tracks: Vec<(Track, Cues)>,
    /// To `incoming`.
    sender: Sender<(TrackId, Cue)>,
    /// Cues of the media, as they are decoded.
    incoming: Receiver<(TrackId, Cue)>,
    selected: Option<TrackId>,
    shown: Vec<Arc<Cue>>,
    /// Set by a seek: when subtitles stop being expected, once polled.
    late: Late,
}

enum Late {
    No,
    /// From the next poll that has nothing else to wait for.
    Asked,
    Until(Instant),
}

impl Subtitles {
    fn new(sender: Sender<(TrackId, Cue)>, incoming: Receiver<(TrackId, Cue)>) -> Self {
        Self {
            tracks: Vec::new(),
            sender,
            incoming,
            selected: None,
            shown: Vec::new(),
            late: Late::No,
        }
    }

    fn push(&mut self, origin: Origin, supported: bool, cues: Cues) -> TrackId {
        let id = TrackId(self.tracks.len());
        let track = Track {
            id,
            origin,
            supported,
        };
        self.tracks.push((track, cues));
        id
    }

    pub(crate) fn add(&mut self, file: SubtitleFile) -> TrackId {
        let SubtitleFile { name, cues } = file;
        self.push(Origin::File(name), true, cues)
    }

    pub(crate) fn tracks(&self) -> impl Iterator<Item = &Track> {
        self.tracks.iter().map(|(track, _)| track)
    }

    pub(crate) fn selected(&self) -> Option<TrackId> {
        self.selected
    }

    pub(crate) fn select(&mut self, id: Option<TrackId>) {
        let known = |id: TrackId| self.tracks.get(id.0).is_some_and(|(t, _)| t.supported);
        if id.is_none_or(known) {
            self.selected = id;
        }
    }

    pub(crate) fn shown(&self) -> &[Arc<Cue>] {
        &self.shown
    }

    /// All those known of the track being shown, by start time.
    pub(crate) fn known(&self) -> &[Arc<Cue>] {
        self.cues().map_or(&[], |cues| &cues.0)
    }

    /// Where to send cues of the media that were found otherwise.
    pub(crate) fn sender(&self) -> Sender<(TrackId, Cue)> {
        self.sender.clone()
    }

    /// The track being shown comes from the media itself.
    pub(crate) fn is_embedded(&self) -> bool {
        (self.selected).is_some_and(|id| matches!(self.tracks[id.0].0.origin, Origin::Embedded(_)))
    }

    fn cues(&self) -> Option<&Cues> {
        self.selected.map(|id| &self.tracks[id.0].1)
    }

    /// Takes what was decoded. Returns whether the track being shown has more.
    pub(crate) fn receive(&mut self) -> bool {
        let mut more = false;
        for (id, cue) in self.incoming.try_iter() {
            more |= self.tracks[id.0].1.insert(cue) && self.selected == Some(id);
        }
        more
    }

    /// Looks for what to show at `position`. Returns whether that changed.
    pub(crate) fn update(&mut self, position: f64) -> bool {
        let cues = self.cues();
        let now = || cues.into_iter().flat_map(|cues| cues.at(position));
        if now().eq(&self.shown) {
            return false;
        }
        self.shown = now().cloned().collect();
        true
    }

    /// When what is shown changes after `position`, if nothing else is read.
    pub(crate) fn next_change(&self, position: f64, direction: Direction) -> Option<f64> {
        let cues = self.cues()?;
        match direction {
            Direction::Forward => cues.next_change(position),
            Direction::Backward => cues.previous_change(position),
        }
    }

    /// The media is about to be read from elsewhere.
    pub(crate) fn expect_more(&mut self) {
        self.late = Late::Asked;
    }

    /// When to poll again though nothing moves. After a seek, the picture can
    /// be ready slightly before the subtitles that go with it.
    pub(crate) fn late_ones(&mut self, now: Instant) -> Option<Instant> {
        if !self.is_embedded() {
            return None;
        }
        let until = match self.late {
            Late::No => return None,
            Late::Asked => now + LATE,
            Late::Until(until) => until,
        };
        if now >= until {
            self.late = Late::No;
            return None;
        }
        self.late = Late::Until(until);
        Some(now + LATE_POLL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(start: f64, end: f64, text: &str) -> Cue {
        Cue {
            start,
            end,
            text: Text {
                text: text.into(),
                styles: Vec::new(),
            },
        }
    }

    fn texts(cues: &Cues, position: f64) -> Vec<&str> {
        cues.at(position).map(|c| c.text.text.as_str()).collect()
    }

    #[test]
    fn cues_can_overlap_and_be_read_twice() {
        let mut cues = Cues::default();
        // After a seek forward, then one backward.
        for _ in 0..2 {
            cues.insert(cue(5.0, 6.0, "late"));
            cues.insert(cue(1.0, 4.0, "long"));
            cues.insert(cue(2.0, 3.0, "a"));
            cues.insert(cue(2.0, 3.0, "b"));
        }
        assert_eq!(cues.0.len(), 4);
        assert!(texts(&cues, 0.9).is_empty());
        assert_eq!(texts(&cues, 2.0), ["long", "a", "b"]);
        assert_eq!(texts(&cues, 3.0), ["long"]);
        assert!(texts(&cues, 4.0).is_empty());

        assert_eq!(cues.next_change(0.0), Some(1.0));
        assert_eq!(cues.next_change(1.0), Some(2.0));
        assert_eq!(cues.next_change(2.5), Some(3.0));
        assert_eq!(cues.next_change(3.5), Some(4.0));
        assert_eq!(cues.next_change(5.5), Some(6.0));
        assert_eq!(cues.next_change(6.0), None);

        assert_eq!(cues.previous_change(7.0), Some(6.0));
        assert_eq!(cues.previous_change(4.5), Some(4.0));
        assert_eq!(cues.previous_change(3.5), Some(3.0));
        assert_eq!(cues.previous_change(1.5), Some(1.0));
        assert_eq!(cues.previous_change(0.5), None);
    }
}
