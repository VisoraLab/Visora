//! The places the user marked in each media.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Two bookmarks closer than that, in seconds, are the same one.
const SAME: f64 = 0.001;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    /// Tells it from the others of its media, even once some are removed.
    pub number: u32,
    /// In seconds.
    pub position: f64,
}

/// Those of each media, from its start to its end.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Bookmarks(HashMap<PathBuf, Vec<Bookmark>>);

impl Bookmarks {
    pub fn of(&self, media: &Path) -> &[Bookmark] {
        self.0.get(media).map_or(&[], Vec::as_slice)
    }

    /// Whether `media` can have some: JSON only holds valid text.
    pub fn accepts(media: &Path) -> bool {
        media.to_str().is_some()
    }

    /// Returns the number of the bookmark at `position`, new or not.
    pub fn add(&mut self, media: &Path, position: f64) -> u32 {
        let marks = self.0.entry(media.to_owned()).or_default();
        let known = (marks.iter()).find(|mark| (mark.position - position).abs() < SAME);
        if let Some(known) = known {
            return known.number;
        }
        let number = marks.iter().map(|mark| mark.number).max().unwrap_or(0) + 1;
        let at = marks.partition_point(|mark| mark.position < position);
        marks.insert(at, Bookmark { number, position });
        number
    }

    pub fn remove(&mut self, media: &Path, number: u32) {
        if let Some(marks) = self.0.get_mut(media) {
            marks.retain(|mark| mark.number != number);
            if marks.is_empty() {
                self.0.remove(media);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorted_by_position_with_a_stable_number() {
        let film = Path::new("film.mkv");
        let mut marks = Bookmarks::default();
        assert_eq!(marks.add(film, 50.0), 1);
        assert_eq!(marks.add(film, 10.0), 2);
        assert_eq!(marks.add(film, 50.0), 1, "already there");
        marks.remove(film, 1);
        assert_eq!(marks.add(film, 5.0), 3);
        let numbers: Vec<_> = marks.of(film).iter().map(|mark| mark.number).collect();
        assert_eq!(numbers, [3, 2]);
        marks.remove(film, 2);
        marks.remove(film, 3);
        assert!(marks.0.is_empty(), "nothing is kept for nothing");
    }
}
