//! What the user played, and where they stopped in each video.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use engine::MediaKind;
use serde::{Deserialize, Serialize};
use share::EndpointId;

use crate::library::Address;

/// Below that, in seconds, a video was not really started.
const STARTED: f64 = 5.0;
/// Share of a video after which only the credits are left.
const FINISHED: f64 = 0.95;
/// The videos played the longest ago are forgotten.
const MAX_KEPT: usize = 1000;

/// How far a video was played.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    /// In seconds, like `duration`.
    position: f64,
    duration: f64,
    /// Seconds since 1970.
    last_played: u64,
    /// The user said so, however far it was really played.
    #[serde(default)]
    watched: bool,
}

impl Progress {
    /// From 0 to 1.
    pub fn done(&self) -> f32 {
        if self.watched {
            return 1.0; // the duration may not be known
        }
        (self.position / self.duration).clamp(0.0, 1.0) as f32
    }

    pub fn is_finished(&self) -> bool {
        self.watched || self.position >= self.duration * FINISHED
    }

    /// Played until `position` just now, as the history keeps it: `None` if it
    /// was not really started.
    pub fn played(position: f64, duration: f64) -> Option<Self> {
        let progress = Self {
            position,
            duration,
            last_played: now(),
            watched: false,
        };
        (duration > 0.0 && position >= STARTED).then_some(progress)
    }

    /// Where to start again: `None` once finished.
    pub fn resume_at(&self) -> Option<f64> {
        (!self.is_finished()).then_some(self.position)
    }

    /// Not only marked as watched.
    fn was_played(&self) -> bool {
        self.duration > 0.0
    }
}

/// As another device is told it: that is how it shows it, and resumes there.
impl From<Progress> for share::Progress {
    fn from(progress: Progress) -> Self {
        let Progress {
            position,
            duration,
            last_played,
            watched,
        } = progress;
        Self {
            position,
            duration,
            last_played,
            watched,
        }
    }
}

impl From<share::Progress> for Progress {
    fn from(progress: share::Progress) -> Self {
        let share::Progress {
            position,
            duration,
            last_played,
            watched,
        } = progress;
        Self {
            position,
            duration,
            last_played,
            watched,
        }
    }
}

/// The media of this machine, and those of other devices played here. Of those, it
/// only tells what was played: the device that shares one knows where to resume it,
/// as it may have been played elsewhere since.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct History(HashMap<Address, Progress>);

impl History {
    pub fn get(&self, media: &Address) -> Option<&Progress> {
        self.0.get(media)
    }

    /// Where to play `media` from, if not from the start.
    pub fn resume_at(&self, media: &Address) -> Option<f64> {
        self.get(media).and_then(Progress::resume_at)
    }

    /// What was played, the last one first.
    pub fn recent(&self) -> Vec<&Address> {
        let mut played: Vec<_> = (self.0.iter())
            .filter(|(_, progress)| progress.was_played())
            .collect();
        played.sort_by_key(|(media, progress)| (Reverse(progress.last_played), *media));
        played.into_iter().map(|(media, _)| media).collect()
    }

    /// Whether to remember the position in `media`. A song always starts from
    /// the start, and JSON only holds valid text.
    pub fn accepts(media: &Address) -> bool {
        media.can_be_saved() && MediaKind::of(Path::new(&*media.name())) != Some(MediaKind::Audio)
    }

    pub fn record(&mut self, media: &Address, position: f64, duration: f64) {
        let progress = Progress {
            position,
            duration,
            last_played: now(),
            watched: false,
        };
        self.insert(media, progress);
    }

    /// Does as if `media` was played to its end, but not just now: it keeps its
    /// place among the recent ones.
    pub fn mark_watched(&mut self, media: &Address) {
        let played = self.get(media).copied();
        let progress = Progress {
            position: played.map_or(0.0, |played| played.position),
            duration: played.map_or(0.0, |played| played.duration),
            last_played: played.map_or_else(now, |played| played.last_played),
            watched: true,
        };
        self.keep(media, progress);
    }

    fn insert(&mut self, media: &Address, progress: Progress) {
        if progress.duration <= 0.0 {
            return;
        }
        if progress.position < STARTED {
            // Back to the start, unless this only looked at a finished one.
            if !self.get(media).is_some_and(Progress::is_finished) {
                self.forget(media);
            }
            return;
        }
        self.keep(media, progress);
    }

    /// Makes room for it if needed.
    fn keep(&mut self, media: &Address, progress: Progress) {
        self.0.insert(media.clone(), progress);
        while self.0.len() > MAX_KEPT {
            let oldest = (self.0.iter()).min_by_key(|(_, progress)| progress.last_played);
            let Some(oldest) = oldest.map(|(media, _)| media.clone()) else {
                break;
            };
            self.0.remove(&oldest);
        }
    }

    pub fn forget(&mut self, media: &Address) {
        self.0.remove(media);
    }

    /// Forgets the media that `server` shares.
    pub fn forget_device(&mut self, server: EndpointId) {
        self.0.retain(|media, _| media.server() != Some(server));
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// In seconds since 1970.
fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| now.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> Address {
        Path::new(name).into()
    }

    #[test]
    fn resumes_only_in_the_middle() {
        let mut history = History::default();
        let film = &file("film.mkv");
        let mut resume = |position| {
            history.record(film, position, 1000.0);
            history.resume_at(film)
        };
        assert_eq!(resume(400.0), Some(400.0));
        assert_eq!(resume(960.0), None, "only the credits are left");
        assert_eq!(resume(400.0), Some(400.0));
        assert_eq!(resume(2.0), None, "started again");
    }

    #[test]
    fn watched_without_being_played() {
        let mut history = History::default();
        let film = &file("film.mkv");
        let is_finished = |history: &History| history.get(film).is_some_and(Progress::is_finished);
        history.mark_watched(film);
        assert!(is_finished(&history));
        history.record(film, 2.0, 1000.0);
        assert!(is_finished(&history), "only had a look");
        history.record(film, 400.0, 1000.0);
        assert_eq!(history.resume_at(film), Some(400.0), "watched again");
        history.mark_watched(film);
        assert_eq!(history.resume_at(film), None);
    }

    #[test]
    fn recent_are_those_played() {
        let mut history = History::default();
        for (media, last_played) in [("b.mkv", 2), ("c.mkv", 3), ("a.mkv", 1)] {
            let progress = Progress {
                position: 50.0,
                duration: 100.0,
                last_played,
                watched: false,
            };
            history.insert(&file(media), progress);
        }
        history.mark_watched(&file("a.mkv"));
        history.mark_watched(&file("never played.mkv"));
        let recent = ["c.mkv", "b.mkv", "a.mkv"].map(file);
        assert_eq!(history.recent(), recent.each_ref());
        history.record(&file("a.mkv"), 50.0, 100.0);
        assert_eq!(history.recent()[0], &file("a.mkv"), "played again");
    }

    #[test]
    fn forgets_the_oldest() {
        let mut history = History::default();
        for i in 0..MAX_KEPT as u64 + 1 {
            let progress = Progress {
                position: 50.0,
                duration: 100.0,
                last_played: 1_000_000 - i,
                watched: false,
            };
            history.insert(&file(&format!("{i}.mkv")), progress);
        }
        assert_eq!(history.0.len(), MAX_KEPT);
        assert!(history.get(&file("0.mkv")).is_some());
        assert!(history.get(&file(&format!("{MAX_KEPT}.mkv"))).is_none());
    }
}
