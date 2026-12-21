//! What plays, and what comes before and after.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::series::compare;
use crate::settings::Repeat;

/// Why a media is in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Added on its own, with the media the user played. Leaves with it.
    Series,
    /// The user asked for it.
    User,
}

/// The path tells an entry from the others: none is there twice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub origin: Origin,
}

/// Where playback is in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Cursor {
    At(usize),
    /// Nothing was played yet, or what plays was removed: this comes next.
    Before(usize),
}

/// What [`Queue::open`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// The media was there with its series.
    Known,
    /// It replaced the previous series.
    New,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(from = "Saved", into = "Saved")]
pub struct Queue {
    entries: Vec<Entry>,
    cursor: Cursor,
    /// What comes next is in a random order.
    shuffled: bool,
}

/// The queue in its file.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    entries: Vec<Entry>,
    cursor: Cursor,
    shuffled: bool,
}

impl Default for Cursor {
    fn default() -> Self {
        Self::Before(0)
    }
}

impl From<Saved> for Queue {
    fn from(saved: Saved) -> Self {
        let count = saved.entries.len();
        Self {
            cursor: match saved.cursor {
                Cursor::At(at) if at < count => Cursor::At(at),
                Cursor::At(at) | Cursor::Before(at) => Cursor::Before(at.min(count)),
            },
            entries: saved.entries,
            shuffled: saved.shuffled,
        }
    }
}

impl From<Queue> for Saved {
    fn from(mut queue: Queue) -> Self {
        // JSON only holds valid text: the others would prevent any save.
        for at in (0..queue.entries.len()).rev() {
            if queue.entries[at].path.to_str().is_none() {
                queue.take(at);
            }
        }
        Self {
            entries: queue.entries,
            cursor: queue.cursor,
            shuffled: queue.shuffled,
        }
    }
}

impl Queue {
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn is_shuffled(&self) -> bool {
        self.shuffled
    }

    /// What plays. `None` if it was removed since, or before the start.
    pub fn current(&self) -> Option<&Path> {
        match self.cursor {
            Cursor::At(at) => Some(&self.entries[at].path),
            Cursor::Before(_) => None,
        }
    }

    pub fn current_index(&self) -> Option<usize> {
        match self.cursor {
            Cursor::At(at) => Some(at),
            Cursor::Before(_) => None,
        }
    }

    /// What to play next, in order.
    pub fn after(&self, repeat: Repeat) -> impl Iterator<Item = &Path> {
        let (before, after) = self.entries.split_at(self.next_index());
        let again = match repeat {
            Repeat::All => before,
            Repeat::Off | Repeat::One => &[],
        };
        after.iter().chain(again).map(|entry| entry.path.as_path())
    }

    /// What to play when going back, from the closest.
    pub fn before(&self, repeat: Repeat) -> impl Iterator<Item = &Path> {
        let (Cursor::At(at) | Cursor::Before(at)) = self.cursor;
        let (before, after) = self.entries.split_at(at);
        let again = match repeat {
            Repeat::All => after,
            Repeat::Off | Repeat::One => &[],
        };
        (before.iter().rev().chain(again.iter().rev())).map(|entry| entry.path.as_path())
    }

    /// What to play once the current media ends by itself.
    pub fn at_end(&self, repeat: Repeat) -> Vec<PathBuf> {
        match (repeat, self.current()) {
            (Repeat::One, Some(current)) => vec![current.to_owned()],
            _ => self.after(repeat).map(Path::to_owned).collect(),
        }
    }

    /// What to play when the user wants to resume: the current one first.
    pub fn resume(&self) -> impl Iterator<Item = &Path> {
        self.current().into_iter().chain(self.after(Repeat::Off))
    }

    fn next_index(&self) -> usize {
        match self.cursor {
            Cursor::At(at) => at + 1,
            Cursor::Before(at) => at,
        }
    }

    fn index_of(&self, path: &Path) -> Option<usize> {
        self.entries.iter().position(|entry| entry.path == path)
    }

    // What the user plays.

    /// The user plays `path` from outside of the queue. Its series must follow,
    /// with [`Self::set_series`] if it is new, or else [`Self::extend_series`].
    pub fn open(&mut self, path: &Path) -> Opened {
        if let Some(at) = self.index_of(path)
            && self.entries[at].origin == Origin::Series
        {
            self.cursor = Cursor::At(at);
            return Opened::Known;
        }
        // What the user added and did not see yet stays.
        let mut entries = self.entries.split_off(self.next_index());
        entries.retain(|entry| entry.origin == Origin::User && entry.path != path);
        entries.insert(
            0,
            Entry {
                path: path.to_owned(),
                origin: Origin::Series,
            },
        );
        *self = Self {
            entries,
            cursor: Cursor::At(0),
            shuffled: false,
        };
        Opened::New
    }

    /// Puts the whole series of `path` around it. `siblings` has `path`.
    pub fn set_series(&mut self, path: &Path, siblings: Vec<PathBuf>) {
        if self.index_of(path).is_none() {
            return; // removed meanwhile
        }
        self.rearrange(|entries| {
            // Those the user added are now in their place in the series.
            entries.retain(|entry| entry.path == path || !siblings.contains(&entry.path));
            let at = (entries.iter()).position(|entry| entry.path == path);
            let at = at.unwrap_or(entries.len());
            let series = siblings.into_iter().map(|path| Entry {
                path,
                origin: Origin::Series,
            });
            entries.splice(at..=at, series);
        });
    }

    /// Adds the episodes that came after the last known one. Others that are
    /// missing were removed by the user.
    pub fn extend_series(&mut self, siblings: Vec<PathBuf>) {
        let is_known = |path: &PathBuf| {
            (self.entries.iter()).any(|entry| entry.origin == Origin::Series && entry.path == *path)
        };
        let Some(last) = siblings.iter().rposition(is_known) else {
            return;
        };
        let series = |entry: &Entry| siblings.contains(&entry.path);
        let Some(mut at) = self.entries.iter().rposition(series) else {
            return;
        };
        for path in &siblings[last + 1..] {
            if self.index_of(path).is_none() {
                at += 1;
                let path = path.clone();
                let origin = Origin::Series;
                self.insert(at, Entry { path, origin });
            }
        }
    }

    /// Replaces everything by what the user chose. Nothing is played yet.
    pub fn replace(&mut self, paths: Vec<PathBuf>) {
        *self = Self::default();
        for path in paths {
            self.add(path);
        }
    }

    /// Moves to an entry. Does nothing if it was removed.
    pub fn select(&mut self, path: &Path) {
        if let Some(at) = self.index_of(path) {
            self.cursor = Cursor::At(at);
        }
    }

    // What the user changes.

    /// Adds `path` at the end, or moves it there.
    pub fn add(&mut self, path: PathBuf) {
        if self.make_room(&path) {
            let origin = Origin::User;
            self.insert(self.entries.len(), Entry { path, origin });
        }
    }

    /// Adds `path` just after the current media, or moves it there.
    pub fn add_next(&mut self, path: PathBuf) {
        if self.make_room(&path) {
            let origin = Origin::User;
            self.insert(self.next_index(), Entry { path, origin });
        }
    }

    /// Same as [`Self::add_next`] for several media, to play in that order.
    pub fn add_all_next(&mut self, paths: Vec<PathBuf>) {
        for path in paths.into_iter().rev() {
            self.add_next(path);
        }
    }

    /// Prepares to add `path`. Returns `false` if it is playing: it stays where
    /// it is.
    fn make_room(&mut self, path: &Path) -> bool {
        if self.current() == Some(path) {
            return false;
        }
        self.remove(path);
        true
    }

    /// If this is what plays, what followed is still next.
    pub fn remove(&mut self, path: &Path) {
        if let Some(at) = self.index_of(path) {
            self.take(at);
        }
    }

    /// Moves `path` to where `target` is. Does nothing if either was removed.
    pub fn move_to(&mut self, path: &Path, target: &Path) {
        let (Some(from), Some(to)) = (self.index_of(path), self.index_of(target)) else {
            return;
        };
        let is_current = self.cursor == Cursor::At(from);
        let entry = self.take(from);
        self.insert(to, entry);
        if is_current {
            self.cursor = Cursor::At(to);
        }
    }

    /// Back to the order of the names.
    pub fn sort(&mut self) {
        self.rearrange(|entries| entries.sort_by(|a, b| compare(&a.path, &b.path)));
        self.shuffled = false;
    }

    /// Mixes what comes next, or sorts it all again.
    pub fn toggle_shuffle(&mut self) {
        if self.shuffled {
            self.sort();
            return;
        }
        let next = self.next_index();
        fastrand::shuffle(&mut self.entries[next..]);
        self.shuffled = true;
    }

    // The cursor follows its entry.

    fn insert(&mut self, at: usize, entry: Entry) {
        self.entries.insert(at, entry);
        self.cursor = match self.cursor {
            Cursor::At(current) if at <= current => Cursor::At(current + 1),
            // Right before the next one: becomes the next one.
            Cursor::Before(next) if at < next => Cursor::Before(next + 1),
            cursor => cursor,
        };
    }

    fn take(&mut self, at: usize) -> Entry {
        self.cursor = match self.cursor {
            Cursor::At(current) if at < current => Cursor::At(current - 1),
            Cursor::At(current) if at == current => Cursor::Before(at),
            Cursor::Before(next) if at < next => Cursor::Before(next - 1),
            cursor => cursor,
        };
        self.entries.remove(at)
    }

    /// For changes of the whole list, that keep the entry of the cursor.
    fn rearrange(&mut self, change: impl FnOnce(&mut Vec<Entry>)) {
        let (Cursor::At(at) | Cursor::Before(at)) = self.cursor;
        let anchor = self.entries.get(at).map(|entry| entry.path.clone());
        change(&mut self.entries);
        let end = self.entries.len();
        let found = anchor.and_then(|path| self.index_of(&path));
        self.cursor = match (self.cursor, found) {
            (Cursor::At(_), Some(at)) => Cursor::At(at),
            (Cursor::Before(_), Some(at)) => Cursor::Before(at),
            (_, None) => Cursor::Before(end),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &str) -> Vec<PathBuf> {
        names.split_whitespace().map(PathBuf::from).collect()
    }

    /// `1 2 [3] 4 5`: as when the user plays the third episode.
    fn series() -> Queue {
        let mut queue = Queue::default();
        assert_eq!(queue.open(Path::new("3")), Opened::New);
        queue.set_series(Path::new("3"), paths("1 2 3 4 5"));
        queue
    }

    /// The queue as in the examples above. `|` is before what comes next.
    fn shown(queue: &Queue) -> String {
        let mut shown = Vec::new();
        for (i, entry) in queue.entries.iter().enumerate() {
            let name = entry.path.display();
            match queue.cursor {
                Cursor::At(at) if at == i => shown.push(format!("[{name}]")),
                Cursor::Before(at) if at == i => shown.push(format!("|{name}")),
                _ => shown.push(name.to_string()),
            }
        }
        shown.join(" ")
    }

    fn after(change: impl FnOnce(&mut Queue)) -> String {
        let mut queue = series();
        change(&mut queue);
        shown(&queue)
    }

    #[test]
    fn adds_to_a_series() {
        assert_eq!(after(|_| {}), "1 2 [3] 4 5");
        assert_eq!(after(|q| q.add("x".into())), "1 2 [3] 4 5 x");
        assert_eq!(after(|q| q.add_next("x".into())), "1 2 [3] x 4 5");
        assert_eq!(after(|q| q.add("1".into())), "2 [3] 4 5 1");
        assert_eq!(after(|q| q.add_next("1".into())), "2 [3] 1 4 5");
        assert_eq!(after(|q| q.add("3".into())), "1 2 [3] 4 5");
        assert_eq!(after(|q| q.add_all_next(paths("x 5 1"))), "2 [3] x 5 1 4");
    }

    #[test]
    fn adds_to_an_empty_queue() {
        let mut queue = Queue::default();
        queue.add("x".into());
        queue.add("y".into());
        assert_eq!(shown(&queue), "|x y");
        queue.add_next("z".into());
        assert_eq!(shown(&queue), "|z x y");
    }

    #[test]
    fn another_series_keeps_what_the_user_added() {
        let mut queue = series();
        queue.add("x".into());
        queue.add("b3".into());
        assert_eq!(queue.open(Path::new("b2")), Opened::New);
        queue.set_series(Path::new("b2"), paths("b1 b2 b3"));
        assert_eq!(shown(&queue), "b1 [b2] b3 x");

        // One that the user added brings its series too.
        assert_eq!(queue.open(Path::new("x")), Opened::New);
        queue.set_series(Path::new("x"), paths("w x"));
        assert_eq!(shown(&queue), "w [x]");
    }

    #[test]
    fn the_series_comes_after_the_user_moved_on() {
        let mut queue = Queue::default();
        queue.add("x".into());
        queue.open(Path::new("2"));
        queue.select(Path::new("x"));
        queue.set_series(Path::new("2"), paths("1 2 3"));
        assert_eq!(shown(&queue), "1 2 3 [x]");
        queue.remove(Path::new("2"));
        queue.set_series(Path::new("2"), paths("1 2 3"));
        assert_eq!(shown(&queue), "1 3 [x]", "removed meanwhile");
    }

    #[test]
    fn known_episodes_keep_the_changes_of_the_user() {
        let mut queue = series();
        queue.add("x".into());
        queue.remove(Path::new("2"));
        assert_eq!(queue.open(Path::new("4")), Opened::Known);
        queue.extend_series(paths("1 2 3 4 5 6 7"));
        assert_eq!(shown(&queue), "1 3 [4] 5 6 7 x");
    }

    #[test]
    fn the_cursor_follows_its_entry() {
        let moved = |from: &'static str, to: &'static str| {
            after(|q| q.move_to(Path::new(from), Path::new(to)))
        };
        assert_eq!(moved("1", "4"), "2 [3] 4 1 5");
        assert_eq!(moved("5", "1"), "5 1 2 [3] 4");
        assert_eq!(moved("3", "5"), "1 2 4 5 [3]");
        assert_eq!(moved("3", "1"), "[3] 1 2 4 5");
        assert_eq!(after(|q| q.remove(Path::new("1"))), "2 [3] 4 5");
    }

    #[test]
    fn removing_what_plays_keeps_what_follows() {
        let mut queue = series();
        queue.remove(Path::new("3"));
        assert_eq!(shown(&queue), "1 2 |4 5");
        assert_eq!(queue.at_end(Repeat::One), paths("4 5"));
        assert_eq!(queue.before(Repeat::Off).next(), Some(Path::new("2")));
        queue.add_next("x".into());
        assert_eq!(shown(&queue), "1 2 |x 4 5");
        queue.move_to(Path::new("5"), Path::new("1"));
        assert_eq!(shown(&queue), "5 1 2 |x 4");
    }

    #[test]
    fn repeats() {
        let queue = series();
        assert_eq!(queue.at_end(Repeat::Off), paths("4 5"));
        assert_eq!(queue.at_end(Repeat::One), paths("3"));
        assert_eq!(queue.at_end(Repeat::All), paths("4 5 1 2 3"));
        let back: Vec<_> = queue.before(Repeat::All).collect();
        assert_eq!(back, ["2", "1", "5", "4", "3"].map(Path::new));
    }

    #[test]
    fn shuffles_only_what_comes_next() {
        let mut queue = Queue::default();
        let all: Vec<_> = (0..100).map(|i| PathBuf::from(i.to_string())).collect();
        queue.open(Path::new("9"));
        queue.set_series(Path::new("9"), all.clone());
        queue.toggle_shuffle();
        let order = |queue: &Queue| -> Vec<_> {
            (queue.entries.iter())
                .map(|entry| entry.path.clone())
                .collect()
        };
        assert_eq!(order(&queue)[..10], all[..10]);
        assert_ne!(order(&queue), all);
        queue.toggle_shuffle();
        assert_eq!(order(&queue), all);
        assert_eq!(queue.current(), Some(Path::new("9")));
    }

    #[test]
    fn found_again_in_its_file() {
        let read = |json: &str| serde_json::from_str::<Queue>(json).unwrap();
        let queue = series();
        let json = serde_json::to_string(&queue).unwrap();
        assert_eq!(shown(&read(&json)), shown(&queue));
        // Changed by hand: out of the list.
        let wrong = r#"{ "entries": [], "cursor": { "at": 3 } }"#;
        assert_eq!(read(wrong).current(), None);

        #[cfg(unix)]
        {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt as _;
            let mut queue = queue;
            queue.add_next(OsStr::from_bytes(b"\xff").into());
            queue.move_to(Path::new("3"), Path::new("5"));
            let json = serde_json::to_string(&queue).unwrap();
            assert_eq!(shown(&read(&json)), "1 2 4 5 [3]");
        }
    }
}
