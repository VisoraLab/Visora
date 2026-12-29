//! Going back to the previous values of a setting.

/// The oldest ones are forgotten.
const MAX_KEPT: usize = 100;

/// Whether changes are parts of a longer one, such as a slider being dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gesture {
    None,
    /// Nothing changed yet.
    Started,
    /// The value from before it is kept.
    Recorded,
}

/// The values that a setting had. It only follows the setting: whoever undoes a
/// change applies the value that is returned.
#[derive(Debug)]
pub struct Undo<T> {
    current: T,
    /// The last one at the end, like `undone`.
    past: Vec<T>,
    undone: Vec<T>,
    gesture: Gesture,
}

impl<T: PartialEq> Undo<T> {
    pub fn new(current: T) -> Self {
        Self {
            current,
            past: Vec::new(),
            undone: Vec::new(),
            gesture: Gesture::None,
        }
    }

    /// To be called with the value after any change. Nothing happens if it is
    /// still the same.
    pub fn follow(&mut self, value: T) {
        if value == self.current {
            return;
        }
        let before = std::mem::replace(&mut self.current, value);
        self.undone.clear();
        if self.gesture == Gesture::Recorded {
            return;
        }
        self.past.push(before);
        if self.past.len() > MAX_KEPT {
            self.past.remove(0);
        }
        if self.gesture == Gesture::Started {
            self.gesture = Gesture::Recorded;
        }
    }

    /// Until [`Self::end_gesture`], all changes are undone at once.
    pub fn start_gesture(&mut self) {
        self.gesture = Gesture::Started;
    }

    pub fn end_gesture(&mut self) {
        let recorded = self.gesture == Gesture::Recorded;
        if recorded && self.past.last() == Some(&self.current) {
            self.past.pop(); // back where it started
        }
        self.gesture = Gesture::None;
    }

    /// The value from before the last change, if there is one.
    pub fn undo(&mut self) -> Option<&T> {
        let value = self.past.pop()?;
        self.undone
            .push(std::mem::replace(&mut self.current, value));
        Some(&self.current)
    }

    /// The value from before the last [`Self::undo`], unless it changed since.
    pub fn redo(&mut self) -> Option<&T> {
        let value = self.undone.pop()?;
        self.past.push(std::mem::replace(&mut self.current, value));
        Some(&self.current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_back_and_forth() {
        let mut undo = Undo::new(0);
        undo.follow(1);
        undo.follow(1);
        undo.follow(2);
        assert_eq!(undo.undo(), Some(&1));
        undo.follow(1); // what was undone is applied
        assert_eq!(undo.redo(), Some(&2));
        assert_eq!(undo.undo(), Some(&1));
        assert_eq!(undo.undo(), Some(&0));
        assert_eq!(undo.undo(), None);
        undo.follow(5);
        assert_eq!(undo.redo(), None, "it changed since");
        assert_eq!(undo.undo(), Some(&0));
    }

    #[test]
    fn a_gesture_is_a_single_change() {
        let mut undo = Undo::new(0);
        undo.start_gesture();
        (1..=5).for_each(|value| undo.follow(value));
        undo.end_gesture();
        undo.follow(6);
        undo.start_gesture();
        undo.follow(7);
        undo.follow(6);
        undo.end_gesture();
        assert_eq!(undo.undo(), Some(&5), "the last gesture changed nothing");
        assert_eq!(undo.undo(), Some(&0));
    }
}
