//! What plays, and what comes before and after.

use serde::{Deserialize, Serialize};
use share::EndpointId;

use super::series::compare;
use crate::library::Address;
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

/// The media, of this machine or of another device, tells an entry from the
/// others: none is there twice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(rename = "path")]
    pub media: Address,
    pub origin: Origin,
}

/// Where playback is in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Cursor {
    At(usize),
    /// Nothing was played yet, or what plays left with its device: this comes next.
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
        // The others would prevent any save.
        for at in (0..queue.entries.len()).rev() {
            if !queue.entries[at].media.can_be_saved() {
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
    pub fn current(&self) -> Option<&Address> {
        match self.cursor {
            Cursor::At(at) => Some(&self.entries[at].media),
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
    pub fn after(&self, repeat: Repeat) -> impl Iterator<Item = &Address> {
        let (before, after) = self.entries.split_at(self.next_index());
        let again = match repeat {
            Repeat::All => before,
            Repeat::Off | Repeat::One => &[],
        };
        after.iter().chain(again).map(|entry| &entry.media)
    }

    /// What to play when going back, from the closest.
    pub fn before(&self, repeat: Repeat) -> impl Iterator<Item = &Address> {
        let (Cursor::At(at) | Cursor::Before(at)) = self.cursor;
        let (before, after) = self.entries.split_at(at);
        let again = match repeat {
            Repeat::All => after,
            Repeat::Off | Repeat::One => &[],
        };
        (before.iter().rev().chain(again.iter().rev())).map(|entry| &entry.media)
    }

    /// What to play once the current media ends by itself.
    pub fn at_end(&self, repeat: Repeat) -> Vec<Address> {
        match (repeat, self.current()) {
            (Repeat::One, Some(current)) => vec![current.clone()],
            _ => self.after(repeat).cloned().collect(),
        }
    }

    /// What to play when the user wants to resume: the current one first.
    pub fn resume(&self) -> impl Iterator<Item = &Address> {
        self.current().into_iter().chain(self.after(Repeat::Off))
    }

    fn next_index(&self) -> usize {
        match self.cursor {
            Cursor::At(at) => at + 1,
            Cursor::Before(at) => at,
        }
    }

    fn index_of(&self, media: &Address) -> Option<usize> {
        self.entries.iter().position(|entry| entry.media == *media)
    }

    // What the user plays.

    /// The user plays `media` from outside of the queue. Its series must follow,
    /// with [`Self::set_series`] if it is new, or else [`Self::extend_series`].
    pub fn open(&mut self, media: &Address) -> Opened {
        if let Some(at) = self.index_of(media)
            && self.entries[at].origin == Origin::Series
        {
            self.cursor = Cursor::At(at);
            return Opened::Known;
        }
        // What the user added and did not see yet stays.
        let mut entries = self.entries.split_off(self.next_index());
        entries.retain(|entry| entry.origin == Origin::User && entry.media != *media);
        entries.insert(
            0,
            Entry {
                media: media.clone(),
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

    /// Puts the whole series of `media` around it. `siblings` has `media`.
    pub fn set_series(&mut self, media: &Address, siblings: Vec<Address>) {
        if self.index_of(media).is_none() {
            return; // removed meanwhile
        }
        self.rearrange(|entries| {
            // Those the user added are now in their place in the series.
            entries.retain(|entry| entry.media == *media || !siblings.contains(&entry.media));
            let at = (entries.iter()).position(|entry| entry.media == *media);
            let at = at.unwrap_or(entries.len());
            let series = siblings.into_iter().map(|media| Entry {
                media,
                origin: Origin::Series,
            });
            entries.splice(at..=at, series);
        });
    }

    /// Adds the episodes that came after the last known one. Others that are
    /// missing were removed by the user.
    pub fn extend_series(&mut self, siblings: Vec<Address>) {
        let is_known = |media: &Address| {
            (self.entries.iter())
                .any(|entry| entry.origin == Origin::Series && entry.media == *media)
        };
        let Some(last) = siblings.iter().rposition(is_known) else {
            return;
        };
        let series = |entry: &Entry| siblings.contains(&entry.media);
        let Some(mut at) = self.entries.iter().rposition(series) else {
            return;
        };
        for media in &siblings[last + 1..] {
            if self.index_of(media).is_none() {
                at += 1;
                let media = media.clone();
                let origin = Origin::Series;
                self.insert(at, Entry { media, origin });
            }
        }
    }

    /// Replaces everything by what the user chose. Nothing is played yet.
    pub fn replace(&mut self, added: Vec<Address>) {
        *self = Self::default();
        for media in added {
            self.add(media);
        }
    }

    /// Forgets everything, what the user added too.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Removes everything but what plays, what the user added too.
    pub fn clear_others(&mut self) {
        let current = self.current_index().map(|at| self.entries.swap_remove(at));
        *self = Self::default();
        if let Some(entry) = current {
            self.entries.push(entry);
            self.cursor = Cursor::At(0);
        }
    }

    /// Whether [`Self::clear_others`] would remove something.
    pub fn has_others(&self) -> bool {
        self.entries.len() > usize::from(self.current().is_some())
    }

    /// Moves to an entry. Does nothing if it was removed.
    pub fn select(&mut self, media: &Address) {
        if let Some(at) = self.index_of(media) {
            self.cursor = Cursor::At(at);
        }
    }

    // What the user changes.

    /// Adds `media` at the end, or moves it there.
    pub fn add(&mut self, media: Address) {
        if self.make_room(&media) {
            let origin = Origin::User;
            self.insert(self.entries.len(), Entry { media, origin });
        }
    }

    /// Adds `media` just after the current media, or moves it there.
    pub fn add_next(&mut self, media: Address) {
        if self.make_room(&media) {
            let origin = Origin::User;
            self.insert(self.next_index(), Entry { media, origin });
        }
    }

    /// Same as [`Self::add_next`] for several media, to play in that order.
    pub fn add_all_next(&mut self, added: Vec<Address>) {
        for media in added.into_iter().rev() {
            self.add_next(media);
        }
    }

    /// Prepares to add `media`. Returns `false` if it is playing: it stays where
    /// it is.
    fn make_room(&mut self, media: &Address) -> bool {
        if self.current() == Some(media) {
            return false;
        }
        if let Some(at) = self.index_of(media) {
            self.take(at);
        }
        true
    }

    /// Does nothing if this is what plays: it only leaves with the whole queue.
    pub fn remove(&mut self, media: &Address) {
        if self.current() == Some(media) {
            return;
        }
        if let Some(at) = self.index_of(media) {
            self.take(at);
        }
    }

    /// Removes the media that `server` shares, even what plays: what followed is
    /// still next.
    pub fn remove_device(&mut self, server: EndpointId) {
        for at in (0..self.entries.len()).rev() {
            if self.entries[at].media.server() == Some(server) {
                self.take(at);
            }
        }
    }

    /// Moves `media` to where `target` is. Does nothing if either was removed.
    pub fn move_to(&mut self, media: &Address, target: &Address) {
        let (Some(from), Some(to)) = (self.index_of(media), self.index_of(target)) else {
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
        self.rearrange(|entries| entries.sort_by(|a, b| compare(&a.media, &b.media)));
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
        let anchor = self.entries.get(at).map(|entry| entry.media.clone());
        change(&mut self.entries);
        let end = self.entries.len();
        let found = anchor.and_then(|media| self.index_of(&media));
        self.cursor = match (self.cursor, found) {
            (Cursor::At(_), Some(at)) => Cursor::At(at),
            (Cursor::Before(_), Some(at)) => Cursor::Before(at),
            (_, None) => Cursor::Before(end),
        };
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn file(name: &str) -> Address {
        Path::new(name).into()
    }

    fn paths(names: &str) -> Vec<Address> {
        names.split_whitespace().map(file).collect()
    }

    /// `1 2 [3] 4 5`: as when the user plays the third episode.
    fn series() -> Queue {
        let mut queue = Queue::default();
        assert_eq!(queue.open(&file("3")), Opened::New);
        queue.set_series(&file("3"), paths("1 2 3 4 5"));
        queue
    }

    /// The queue as in the examples above. `|` is before what comes next.
    fn shown(queue: &Queue) -> String {
        let mut shown = Vec::new();
        for (i, entry) in queue.entries.iter().enumerate() {
            let name = entry.media.name();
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
        assert_eq!(after(|q| q.add(file("x"))), "1 2 [3] 4 5 x");
        assert_eq!(after(|q| q.add_next(file("x"))), "1 2 [3] x 4 5");
        assert_eq!(after(|q| q.add(file("1"))), "2 [3] 4 5 1");
        assert_eq!(after(|q| q.add_next(file("1"))), "2 [3] 1 4 5");
        assert_eq!(after(|q| q.add(file("3"))), "1 2 [3] 4 5");
        assert_eq!(after(|q| q.add_all_next(paths("x 5 1"))), "2 [3] x 5 1 4");
    }

    #[test]
    fn adds_to_an_empty_queue() {
        let mut queue = Queue::default();
        queue.add(file("x"));
        queue.add(file("y"));
        assert_eq!(shown(&queue), "|x y");
        queue.add_next(file("z"));
        assert_eq!(shown(&queue), "|z x y");
    }

    #[test]
    fn another_series_keeps_what_the_user_added() {
        let mut queue = series();
        queue.add(file("x"));
        queue.add(file("b3"));
        assert_eq!(queue.open(&file("b2")), Opened::New);
        queue.set_series(&file("b2"), paths("b1 b2 b3"));
        assert_eq!(shown(&queue), "b1 [b2] b3 x");

        // One that the user added brings its series too.
        assert_eq!(queue.open(&file("x")), Opened::New);
        queue.set_series(&file("x"), paths("w x"));
        assert_eq!(shown(&queue), "w [x]");
    }

    #[test]
    fn the_series_comes_after_the_user_moved_on() {
        let mut queue = Queue::default();
        queue.add(file("x"));
        queue.open(&file("2"));
        queue.select(&file("x"));
        queue.set_series(&file("2"), paths("1 2 3"));
        assert_eq!(shown(&queue), "1 2 3 [x]");
        queue.remove(&file("2"));
        queue.set_series(&file("2"), paths("1 2 3"));
        assert_eq!(shown(&queue), "1 3 [x]", "removed meanwhile");
    }

    #[test]
    fn known_episodes_keep_the_changes_of_the_user() {
        let mut queue = series();
        queue.add(file("x"));
        queue.remove(&file("2"));
        assert_eq!(queue.open(&file("4")), Opened::Known);
        queue.extend_series(paths("1 2 3 4 5 6 7"));
        assert_eq!(shown(&queue), "1 3 [4] 5 6 7 x");
    }

    #[test]
    fn the_cursor_follows_its_entry() {
        let moved =
            |from: &'static str, to: &'static str| after(|q| q.move_to(&file(from), &file(to)));
        assert_eq!(moved("1", "4"), "2 [3] 4 1 5");
        assert_eq!(moved("5", "1"), "5 1 2 [3] 4");
        assert_eq!(moved("3", "5"), "1 2 4 5 [3]");
        assert_eq!(moved("3", "1"), "[3] 1 2 4 5");
        assert_eq!(after(|q| q.remove(&file("1"))), "2 [3] 4 5");
    }

    #[test]
    fn what_plays_cannot_be_removed() {
        assert_eq!(after(|q| q.remove(&file("3"))), "1 2 [3] 4 5");
        assert_eq!(after(Queue::clear_others), "[3]");
    }

    #[test]
    fn what_plays_leaving_with_its_device_keeps_what_follows() {
        let mut queue = series();
        queue.take(2);
        assert_eq!(shown(&queue), "1 2 |4 5");
        assert_eq!(queue.at_end(Repeat::One), paths("4 5"));
        assert_eq!(queue.before(Repeat::Off).next(), Some(&file("2")));
        queue.add_next(file("x"));
        assert_eq!(shown(&queue), "1 2 |x 4 5");
        queue.move_to(&file("5"), &file("1"));
        assert_eq!(shown(&queue), "5 1 2 |x 4");
    }

    #[test]
    fn repeats() {
        let queue = series();
        assert_eq!(queue.at_end(Repeat::Off), paths("4 5"));
        assert_eq!(queue.at_end(Repeat::One), paths("3"));
        assert_eq!(queue.at_end(Repeat::All), paths("4 5 1 2 3"));
        let back: Vec<_> = queue.before(Repeat::All).cloned().collect();
        assert_eq!(back, paths("2 1 5 4 3"));
    }

    #[test]
    fn shuffles_only_what_comes_next() {
        let mut queue = Queue::default();
        let all: Vec<_> = (0..100).map(|i| file(&i.to_string())).collect();
        queue.open(&file("9"));
        queue.set_series(&file("9"), all.clone());
        queue.toggle_shuffle();
        let order = |queue: &Queue| -> Vec<_> {
            (queue.entries.iter())
                .map(|entry| entry.media.clone())
                .collect()
        };
        assert_eq!(order(&queue)[..10], all[..10]);
        assert_ne!(order(&queue), all);
        queue.toggle_shuffle();
        assert_eq!(order(&queue), all);
        assert_eq!(queue.current(), Some(&file("9")));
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
            queue.add_next(Path::new(OsStr::from_bytes(b"\xff")).into());
            queue.move_to(&file("3"), &file("5"));
            let json = serde_json::to_string(&queue).unwrap();
            assert_eq!(shown(&read(&json)), "1 2 4 5 [3]");
        }
    }
}
