//! Subtitles: the tracks of the media and of separate files, and what is to be
//! read at a given time.
//!
//! Every text track is decoded as the media is read, shown or not: it costs
//! almost nothing, and makes choosing another one instantaneous.

mod ass;
pub(crate) mod decode;
mod external;
pub(crate) mod scan;

use std::ops::{Range, RangeInclusive};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};

use crate::pace::Direction;

pub use external::{SubtitleFile, beside, is_subtitle_file, subtitles_folder};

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
    /// A separate file.
    File(PathBuf),
    /// A file read elsewhere, such as on another device, and given by the
    /// front-end: known by its name.
    Given(String),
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

/// Corrects when subtitles are shown, for a file that does not match the media.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    /// Seconds to wait before showing them, or to be ahead if negative.
    pub delay: f64,
    /// Above 1, they follow each other faster: for a file that is more and
    /// more late.
    pub speed: f64,
    /// How long each is shown, for 1 in the file. A longer one still ends when
    /// the next one starts.
    pub duration: f64,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            delay: 0.0,
            speed: 1.0,
            duration: 1.0,
        }
    }
}

impl Timing {
    const MAX_DELAY: f64 = 3600.0;
    const FACTORS: RangeInclusive<f64> = 0.1..=10.0;

    /// The closest one that makes sense. `None` if a value is not a number.
    pub(crate) fn sanitized(self) -> Option<Self> {
        let Self {
            delay,
            speed,
            duration,
        } = self;
        let (min, max) = (*Self::FACTORS.start(), *Self::FACTORS.end());
        [delay, speed, duration]
            .iter()
            .all(|value| value.is_finite())
            .then(|| Self {
                delay: delay.clamp(-Self::MAX_DELAY, Self::MAX_DELAY),
                speed: speed.clamp(min, max),
                duration: duration.clamp(min, max),
            })
    }

    /// The time in the subtitles for a position in the media.
    fn in_track(&self, position: f64) -> f64 {
        (position - self.delay) * self.speed
    }

    fn in_media(&self, time: f64) -> f64 {
        time / self.speed + self.delay
    }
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

    /// When to stop showing `cue`, if it lasts `duration` times as long.
    fn end(&self, cue: &Cue, duration: f64) -> f64 {
        let end = cue.start + (cue.end - cue.start) * duration;
        if end <= cue.end {
            return end;
        }
        // Not over the next one, unless they already overlap.
        let next = self.0.partition_point(|c| c.start < cue.end);
        (self.0.get(next)).map_or(end, |next| end.min(next.start))
    }

    fn at(&self, position: f64, duration: f64) -> impl Iterator<Item = &Arc<Cue>> {
        self.started(position)
            .iter()
            .filter(move |c| position < self.end(c, duration))
    }

    /// When [`at`](Self::at) next gives something else.
    fn next_change(&self, position: f64, duration: f64) -> Option<f64> {
        let next_start = self.0.get(self.started(position).len()).map(|c| c.start);
        self.at(position, duration)
            .map(|c| self.end(c, duration))
            .chain(next_start)
            .reduce(f64::min)
    }

    /// Like [`next_change`](Self::next_change), when playing backward.
    fn previous_change(&self, position: f64, duration: f64) -> Option<f64> {
        self.started(position)
            .iter()
            .flat_map(|c| [c.start, self.end(c, duration)])
            .filter(|at| *at <= position)
            .reduce(f64::max)
    }
}

/// The tracks of a player, and which one is shown.
pub(crate) struct Subtitles {
    /// A track keeps its place once removed, since its id is its index.
    tracks: Vec<(Track, Cues)>,
    removed: Vec<TrackId>,
    /// To `incoming`.
    sender: Sender<(TrackId, Cue)>,
    /// Cues of the media, as they are decoded.
    incoming: Receiver<(TrackId, Cue)>,
    selected: Option<TrackId>,
    /// Of all the tracks.
    timing: Timing,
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
            removed: Vec::new(),
            sender,
            incoming,
            selected: None,
            timing: Timing::default(),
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
        let SubtitleFile { origin, cues } = file;
        self.push(origin, true, cues)
    }

    pub(crate) fn tracks(&self) -> impl Iterator<Item = &Track> {
        (self.tracks.iter())
            .map(|(track, _)| track)
            .filter(|track| !self.removed.contains(&track.id))
    }

    /// Forgets a track read from a file, and stops showing it. Returns whether
    /// there was one.
    pub(crate) fn remove(&mut self, id: TrackId) -> bool {
        let Some((track, cues)) = self.tracks.get_mut(id.0) else {
            return false;
        };
        let from_file = match &track.origin {
            Origin::File(_) | Origin::Given(_) => true,
            Origin::Embedded(_) => false,
        };
        if !from_file || self.removed.contains(&id) {
            return false;
        }
        *cues = Cues::default();
        self.removed.push(id);
        if self.selected == Some(id) {
            self.selected = None;
            self.shown.clear();
        }
        true
    }

    pub(crate) fn selected(&self) -> Option<TrackId> {
        self.selected
    }

    pub(crate) fn select(&mut self, id: Option<TrackId>) {
        let known = |id: TrackId| {
            !self.removed.contains(&id) && self.tracks.get(id.0).is_some_and(|(t, _)| t.supported)
        };
        if id.is_none_or(known) {
            self.selected = id;
        }
    }

    pub(crate) fn timing(&self) -> Timing {
        self.timing
    }

    pub(crate) fn set_timing(&mut self, timing: Timing) {
        self.timing = timing;
    }

    pub(crate) fn shown(&self) -> &[Arc<Cue>] {
        &self.shown
    }

    /// When those known of the track being shown are, by start time.
    pub(crate) fn times(&self) -> impl Iterator<Item = Range<f64>> {
        let timing = self.timing;
        self.cues().into_iter().flat_map(move |cues| {
            cues.0.iter().map(move |cue| {
                let end = cues.end(cue, timing.duration);
                timing.in_media(cue.start)..timing.in_media(end)
            })
        })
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
        let (cues, timing) = (self.cues(), self.timing);
        let time = timing.in_track(position);
        let now = || (cues.into_iter()).flat_map(|cues| cues.at(time, timing.duration));
        if now().eq(&self.shown) {
            return false;
        }
        self.shown = now().cloned().collect();
        true
    }

    /// When what is shown changes after `position`, if nothing else is read.
    pub(crate) fn next_change(&self, position: f64, direction: Direction) -> Option<f64> {
        let (cues, timing) = (self.cues()?, self.timing);
        let time = timing.in_track(position);
        match direction {
            Direction::Forward => cues.next_change(time, timing.duration),
            Direction::Backward => cues.previous_change(time, timing.duration),
        }
        .map(|at| timing.in_media(at))
        .filter(|at| *at > 0.0) // before the media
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
        cues.at(position, 1.0)
            .map(|c| c.text.text.as_str())
            .collect()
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

        assert_eq!(cues.next_change(0.0, 1.0), Some(1.0));
        assert_eq!(cues.next_change(1.0, 1.0), Some(2.0));
        assert_eq!(cues.next_change(2.5, 1.0), Some(3.0));
        assert_eq!(cues.next_change(3.5, 1.0), Some(4.0));
        assert_eq!(cues.next_change(5.5, 1.0), Some(6.0));
        assert_eq!(cues.next_change(6.0, 1.0), None);

        assert_eq!(cues.previous_change(7.0, 1.0), Some(6.0));
        assert_eq!(cues.previous_change(4.5, 1.0), Some(4.0));
        assert_eq!(cues.previous_change(3.5, 1.0), Some(3.0));
        assert_eq!(cues.previous_change(1.5, 1.0), Some(1.0));
        assert_eq!(cues.previous_change(0.5, 1.0), None);
    }

    #[test]
    fn longer_cues_leave_room_for_the_next_one() {
        let mut cues = Cues::default();
        cues.insert(cue(1.0, 2.0, "a"));
        cues.insert(cue(2.5, 3.5, "b"));
        cues.insert(cue(3.0, 4.0, "over b"));
        assert_eq!(cues.next_change(1.5, 3.0), Some(2.5), "not up to 4.0");
        assert_eq!(cues.next_change(3.0, 2.0), Some(4.5), "they overlap anyway");
        assert_eq!(cues.next_change(1.0, 0.5), Some(1.5));
        assert_eq!(cues.at(1.5, 0.5).count(), 0);
    }

    #[test]
    fn timing_moves_what_is_shown() {
        let (sender, incoming) = crossbeam_channel::unbounded();
        let mut subtitles = Subtitles::new(sender, incoming);
        let mut cues = Cues::default();
        cues.insert(cue(10.0, 12.0, "a"));
        let id = subtitles.push(Origin::File("a.srt".into()), true, cues);
        subtitles.select(Some(id));
        subtitles.set_timing(Timing {
            delay: -1.0,
            speed: 2.0,
            duration: 1.0,
        });
        // From 10 / 2 - 1 to 12 / 2 - 1.
        assert_eq!(subtitles.times().collect::<Vec<_>>(), [4.0..5.0]);
        assert_eq!(subtitles.next_change(0.0, Direction::Forward), Some(4.0));
        assert!(!subtitles.update(3.9));
        assert!(subtitles.update(4.0));
        assert_eq!(subtitles.next_change(4.5, Direction::Forward), Some(5.0));
        assert_eq!(subtitles.next_change(4.5, Direction::Backward), Some(4.0));
        assert!(subtitles.update(5.0));
        assert!(subtitles.shown().is_empty());
    }

    #[test]
    fn a_removed_file_keeps_the_ids_of_the_others() {
        let (sender, incoming) = crossbeam_channel::unbounded();
        let mut subtitles = Subtitles::new(sender, incoming);
        let label = Label::default();
        let embedded = subtitles.push(Origin::Embedded(label), true, Cues::default());
        let mut cues = Cues::default();
        cues.insert(cue(0.0, 2.0, "a"));
        let file = subtitles.push(Origin::File("a.srt".into()), true, cues);
        let other = subtitles.push(Origin::File("b.srt".into()), true, Cues::default());
        subtitles.select(Some(file));
        assert!(subtitles.update(1.0));

        assert!(!subtitles.remove(embedded), "only files");
        assert!(subtitles.remove(file));
        assert!(!subtitles.remove(file));
        assert_eq!(subtitles.selected(), None);
        assert!(subtitles.shown().is_empty());
        let ids: Vec<_> = subtitles.tracks().map(|track| track.id).collect();
        assert_eq!(ids, [embedded, other]);
        subtitles.select(Some(file));
        assert_eq!(subtitles.selected(), None, "cannot be shown again");
    }
}
