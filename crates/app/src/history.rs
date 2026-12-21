//! Where the user stopped in each video.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use engine::MediaKind;
use serde::{Deserialize, Serialize};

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
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct History(HashMap<PathBuf, Progress>);

impl History {
    pub fn get(&self, media: &Path) -> Option<&Progress> {
        self.0.get(media)
    }

    /// Where to play `media` from, if not from the start.
    pub fn resume_at(&self, media: &Path) -> Option<f64> {
        self.get(media)
            .filter(|progress| !progress.is_finished())
            .map(|progress| progress.position)
    }

    /// Whether to remember the position in `media`. A song always starts from
    /// the start, and JSON only holds valid text.
    pub fn accepts(media: &Path) -> bool {
        media.to_str().is_some() && MediaKind::of(media) != Some(MediaKind::Audio)
    }

    pub fn record(&mut self, media: &Path, position: f64, duration: f64) {
        let progress = Progress {
            position,
            duration,
            last_played: now(),
            watched: false,
        };
        self.insert(media, progress);
    }

    /// Does as if `media` was played to its end.
    pub fn mark_watched(&mut self, media: &Path) {
        let played = self.get(media).copied();
        let progress = Progress {
            position: played.map_or(0.0, |played| played.position),
            duration: played.map_or(0.0, |played| played.duration),
            last_played: now(),
            watched: true,
        };
        self.keep(media, progress);
    }

    fn insert(&mut self, media: &Path, progress: Progress) {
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
    fn keep(&mut self, media: &Path, progress: Progress) {
        self.0.insert(media.to_owned(), progress);
        while self.0.len() > MAX_KEPT {
            let oldest = (self.0.iter()).min_by_key(|(_, progress)| progress.last_played);
            let Some(oldest) = oldest.map(|(media, _)| media.clone()) else {
                break;
            };
            self.0.remove(&oldest);
        }
    }

    pub fn forget(&mut self, media: &Path) {
        self.0.remove(media);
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

    #[test]
    fn resumes_only_in_the_middle() {
        let mut history = History::default();
        let film = Path::new("film.mkv");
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
        let film = Path::new("film.mkv");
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
    fn forgets_the_oldest() {
        let mut history = History::default();
        for i in 0..MAX_KEPT as u64 + 1 {
            let progress = Progress {
                position: 50.0,
                duration: 100.0,
                last_played: 1_000_000 - i,
                watched: false,
            };
            history.insert(Path::new(&format!("{i}.mkv")), progress);
        }
        assert_eq!(history.0.len(), MAX_KEPT);
        assert!(history.get(Path::new("0.mkv")).is_some());
        assert!(history.get(Path::new(&format!("{MAX_KEPT}.mkv"))).is_none());
    }
}
