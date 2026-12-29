//! The media the user selected, to do the same thing to all of them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// In the order the user selected them, which is also the order to play them.
#[derive(Debug, Default)]
pub struct Selection {
    paths: Vec<PathBuf>,
    /// Where [`Self::extend`] starts from.
    anchor: Option<PathBuf>,
}

impl Selection {
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// The place of `path` in the selection, from 1.
    pub fn number(&self, path: &Path) -> Option<usize> {
        let at = self.paths.iter().position(|selected| selected == path)?;
        Some(at + 1)
    }

    /// Adds `path` at the end, or removes it.
    pub fn toggle(&mut self, path: &Path) {
        if let Some(number) = self.number(path) {
            self.paths.remove(number - 1);
            self.anchor = None;
        } else {
            self.paths.push(path.to_owned());
            self.anchor = Some(path.to_owned());
        }
    }

    /// Adds everything from the last selected media to `path`, in that
    /// direction. `shown` is what the user sees, in order.
    pub fn extend(&mut self, path: &Path, shown: &[&Path]) {
        let index_of = |path: &Path| shown.iter().position(|shown| *shown == path);
        let Some(to) = index_of(path) else {
            return;
        };
        let from = self.anchor.as_deref().and_then(index_of).unwrap_or(to);
        if from <= to {
            self.add(shown[from..=to].iter().copied());
        } else {
            self.add(shown[to..=from].iter().rev().copied());
        }
        self.anchor = Some(path.to_owned());
    }

    /// Adds those that are not selected yet, at the end.
    pub fn add<'a>(&mut self, paths: impl Iterator<Item = &'a Path>) {
        let known: HashSet<_> = self.paths.iter().cloned().collect();
        let new = paths.filter(|path| !known.contains(*path));
        self.paths.extend(new.map(Path::to_owned));
    }

    /// Forgets those that are not shown anymore.
    pub fn retain<'a>(&mut self, shown: impl Iterator<Item = &'a Path>) {
        let shown: HashSet<_> = shown.collect();
        self.paths.retain(|path| shown.contains(path.as_path()));
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_order_of_the_user() {
        let shown = ["1", "2", "3", "4", "5"].map(Path::new);
        let mut selection = Selection::default();
        let mut after = |change: &dyn Fn(&mut Selection)| {
            change(&mut selection);
            let names = selection.paths().iter().map(|path| path.to_str().unwrap());
            names.collect::<Vec<_>>().join(" ")
        };
        assert_eq!(after(&|s| s.toggle(shown[3])), "4");
        assert_eq!(after(&|s| s.extend(shown[1], &shown)), "4 3 2");
        assert_eq!(after(&|s| s.toggle(shown[2])), "4 2");
        assert_eq!(after(&|s| s.toggle(shown[0])), "4 2 1");
        assert_eq!(after(&|s| s.extend(shown[2], &shown)), "4 2 1 3");
        assert_eq!(after(&|s| s.add(shown.into_iter())), "4 2 1 3 5");
        let left = &shown[1..4];
        assert_eq!(after(&|s| s.retain(left.iter().copied())), "4 2 3");
    }
}
