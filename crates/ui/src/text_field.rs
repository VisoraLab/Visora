//! A line of text that the user can edit. GPUI has the parts but not the
//! whole: this follows its `input` example.

use std::ops::Range;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Context, CursorStyle, DispatchPhase, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, InteractiveElement as _,
    IntoElement, KeyDownEvent, LayoutId, LongPressEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, PaintQuad, ParentElement as _, Pixels, Point, Render, ShapedLine, SharedString,
    Style, Styled as _, Task, TextAlign, TextInputAction, TextInputConfiguration, TextRun,
    TouchDragEvent, TouchPhase, UTF16Selection, UnderlineStyle, Window, anchored, canvas, deferred,
    div, fill, point, px, relative, rgb, rgba, size,
};
use i18n::tr;
use log::warn;
use unicode_segmentation::UnicodeSegmentation as _;

use crate::command::Command;
use crate::menu::{self, Item, Menu, MenuHost, Shortcut};
use crate::track_sources::Input;

/// Width of the caret.
const CARET: Pixels = px(1.5);
/// Between the caret and the placeholder, which it would otherwise cover.
const PLACEHOLDER_GAP: Pixels = px(3.0);
/// Drawn in place of each character of a hidden text.
const DOT: char = '•';
/// How long the caret stays shown, then hidden, as it blinks.
const BLINK: Duration = Duration::from_millis(500);
/// Changes that can be undone, at most.
const UNDOS: usize = 100;
/// A tap is a finger, not a mouse: it shows the grips and the actions.
const TAPPED_BY_FINGER: bool = cfg!(target_os = "android");
/// How long the grip of the caret stays after a tap.
const CARET_GRIP_SHOWN: Duration = Duration::from_secs(4);
/// Width of a grip, under the text.
const GRIP: Pixels = px(20.0);
/// Where a finger takes a grip: wider than it.
const GRIP_REACH: Pixels = px(44.0);
/// Between the text and the actions above it.
const ACTIONS_GAP: Pixels = px(8.0);
/// Keeps the actions inside the window.
const ACTIONS_MARGIN: Pixels = px(8.0);
/// The grips and the actions are drawn above what is deferred, such as a popup.
const ABOVE_ALL: usize = 100;

pub enum FieldEvent {
    /// The user changed the text.
    Changed,
    /// The user pressed Enter.
    Confirmed,
    /// The user pressed Escape: the field should lose the focus, its text kept.
    Left,
}

/// The text and the selection, as they were before a change.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    text: SharedString,
    selected: Range<usize>,
    reversed: bool,
}

/// What a change of the text was: letters typed one after the other are
/// undone together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Typing,
    Other,
}

/// What Ctrl+Z and Ctrl+Shift+Z go back to.
#[derive(Debug, Default)]
struct History {
    undos: Vec<Snapshot>,
    redos: Vec<Snapshot>,
    /// The last change, until the caret moves.
    last: Option<Change>,
}

impl History {
    /// To be called before a change, with the state it changes.
    fn record(&mut self, before: Snapshot, edit: Change) {
        self.redos.clear();
        if edit == Change::Typing && self.last == Some(Change::Typing) {
            return;
        }
        self.last = Some(edit);
        if self.undos.len() == UNDOS {
            self.undos.remove(0);
        }
        self.undos.push(before);
    }

    /// The state to go back to, from `current`.
    fn undo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let before = self.undos.pop()?;
        self.redos.push(current);
        self.last = None;
        Some(before)
    }

    fn redo(&mut self, current: Snapshot) -> Option<Snapshot> {
        let after = self.redos.pop()?;
        self.undos.push(current);
        self.last = None;
        Some(after)
    }
}

/// The caret, which blinks while the field has the focus, and is shown again
/// whenever it moves.
#[derive(Default)]
struct Blink {
    hidden: bool,
    /// Turns it on and off, as long as the field is drawn: dropped to stop.
    task: Option<Task<()>>,
    /// The task still runs: it ends once the field is no longer drawn.
    running: bool,
    /// The field was drawn since the last blink.
    drawn: bool,
}

/// The marks under the text that a finger moves, on a touch screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grips {
    Hidden,
    /// One under the caret, after a tap: it goes after a while.
    Caret,
    /// One under each end of the selection.
    Selection,
}

/// One of the grips.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grip {
    Caret,
    Start,
    End,
}

/// The square corner of a grip, which touches the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Corner {
    TopLeft,
    TopRight,
    /// The grip of the caret hangs under it, round.
    None,
}

/// The actions of a finger over the text: cut, copy, paste, select all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Actions {
    Hidden,
    Shown,
}

/// What the menu of a field, its shortcuts, or a finger's actions do to its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// A grip that a finger moves.
#[derive(Debug, Clone, Copy)]
struct Dragged {
    /// Which end it moves now: the ends trade places as one passes the other.
    grip: Grip,
    /// The other end of the selection, which stays.
    anchor: usize,
    /// From the finger to the point of the grip, which stays where it is under the finger.
    offset: Pixels,
    /// It moved: else it was a tap.
    moved: bool,
}

/// What a finger sees around the selection.
struct Touch {
    grips: Grips,
    actions: Actions,
    dragged: Option<Dragged>,
    /// Hides the grip of the caret after a while: dropped to keep it.
    fading: Option<Task<()>>,
}

impl Default for Touch {
    fn default() -> Self {
        Self {
            grips: Grips::Hidden,
            actions: Actions::Hidden,
            dragged: None,
            fading: None,
        }
    }
}

/// Whether the text can be read on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Plain,
    /// A dot for each character, and nothing can be copied: a password.
    Hidden,
}

/// Positions in the text are in bytes, except for the system, which counts in
/// UTF-16.
pub struct TextField {
    focus: FocusHandle,
    text: SharedString,
    /// Asked each time it is drawn, for the language to change.
    placeholder: fn() -> String,
    selected: Range<usize>,
    /// The caret is at the start of the selection.
    reversed: bool,
    /// What the system is composing, such as an accent waiting for its letter.
    marked: Option<Range<usize>>,
    /// The mouse is selecting.
    selecting: bool,
    /// The word under a finger held on the field, which stays selected as
    /// the finger extends the selection.
    held: Option<Range<usize>>,
    /// The text as last drawn, and where: starts on the left of the field if it
    /// is too long to fit.
    drawn: Option<(ShapedLine, Bounds<Pixels>)>,
    /// How much of the text is hidden on the left, to show the caret.
    scrolled: Pixels,
    touch: Touch,
    shown: Shown,
    /// Where Enter and Tab go, instead of confirming the value.
    next: Option<Entity<TextField>>,
    history: History,
    blink: Blink,
    /// Opened by a right click.
    menu: Option<Menu>,
}

impl EventEmitter<FieldEvent> for TextField {}

impl TextField {
    pub fn new(placeholder: fn() -> String, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            text: SharedString::default(),
            placeholder,
            selected: 0..0,
            reversed: false,
            marked: None,
            selecting: false,
            held: None,
            drawn: None,
            scrolled: Pixels::ZERO,
            touch: Touch::default(),
            shown: Shown::Plain,
            next: None,
            history: History::default(),
            blink: Blink::default(),
            menu: None,
        }
    }

    /// For a password.
    pub fn hidden(mut self) -> Self {
        self.shown = Shown::Hidden;
        self
    }

    /// A field that Tab does not reach: it is focused otherwise.
    pub fn skipped_by_tab(mut self) -> Self {
        self.focus = self.focus.tab_stop(false);
        self
    }

    /// For a field followed by `next`, where Enter goes: the soft
    /// keyboard shows Enter as a key to go on.
    pub fn followed_by(mut self, next: Entity<TextField>) -> Self {
        self.next = Some(next);
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Lets the user type, over the current text if there is one.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.selected = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    /// Empties the field, without an event.
    /// Focuses it and adds `typed` at the end, as if typed there.
    pub fn type_at_end(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.selected = self.text.len()..self.text.len();
        self.reversed = false;
        self.marked = None;
        self.insert(typed, window, cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.set_text(SharedString::default(), cx);
    }

    /// Changes the text, without an event, and forgets what can be undone.
    pub fn set_text(&mut self, text: SharedString, cx: &mut Context<Self>) {
        self.history = History::default();
        self.text = text;
        self.selected = 0..0;
        self.reversed = false;
        self.marked = None;
        cx.notify();
    }

    /// Shows the caret, and starts it blinking from there.
    fn wake(&mut self, cx: &mut Context<Self>) {
        self.blink.hidden = false;
        self.blink.drawn = true;
        self.blink.running = true;
        self.blink.task = Some(cx.spawn(async move |field, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let seen = field.update(cx, |field, cx| {
                    let seen = std::mem::take(&mut field.blink.drawn);
                    // Stops here, to start again when it is drawn.
                    field.blink.hidden = seen && !field.blink.hidden;
                    field.blink.running = seen;
                    cx.notify();
                    seen
                });
                if !matches!(seen, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// Called as it is drawn: blinks only while it has the focus.
    fn follow_focus(&mut self, focused: bool, cx: &mut Context<Self>) {
        self.blink.drawn = true;
        match (focused, self.blink.running) {
            (true, false) => self.wake(cx),
            (false, true) => self.blink = Blink::default(),
            (true, true) | (false, false) => {}
        }
        if !focused {
            self.touch = Touch::default();
        }
    }

    fn caret(&self) -> usize {
        if self.reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    /// Moves the caret, and with `extend` keeps the other end of the selection.
    fn move_to(&mut self, to: usize, extend: bool, window: &Window, cx: &mut Context<Self>) {
        let anchor = match (extend, self.reversed) {
            (false, _) => to,
            (true, true) => self.selected.end,
            (true, false) => self.selected.start,
        };
        self.reversed = to < anchor;
        self.selected = to.min(anchor)..to.max(anchor);
        self.history.last = None;
        self.wake(cx);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    /// Before the character that precedes `offset`, whatever its size in bytes.
    fn previous(&self, offset: usize) -> usize {
        (self.text.grapheme_indices(true).rev())
            .find_map(|(at, _)| (at < offset).then_some(at))
            .unwrap_or(0)
    }

    fn next(&self, offset: usize) -> usize {
        (self.text.grapheme_indices(true))
            .find_map(|(at, _)| (at > offset).then_some(at))
            .unwrap_or(self.text.len())
    }

    /// Puts `new` in place of a part of the text, or else of what is composed
    /// or selected. Returns where it starts.
    fn replace(&mut self, range: Option<Range<usize>>, new: &str) -> usize {
        let range = (range.or_else(|| self.marked.clone())).unwrap_or(self.selected.clone());
        let (before, after) = (&self.text[..range.start], &self.text[range.end..]);
        self.text = [before, new, after].concat().into();
        let end = range.start + new.len();
        self.selected = end..end;
        self.reversed = false;
        self.marked = None;
        range.start
    }

    fn changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.touch = Touch::default();
        self.wake(cx);
        window.notify_text_input_changed(&self.focus);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn insert(&mut self, new: &str, window: &Window, cx: &mut Context<Self>) {
        self.remember(Change::Other);
        self.replace(None, new);
        self.changed(window, cx);
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            selected: self.selected.clone(),
            reversed: self.reversed,
        }
    }

    /// Keeps the text as it is before a change, to undo it.
    fn remember(&mut self, edit: Change) {
        self.history.record(self.snapshot(), edit);
    }

    fn restore(&mut self, snapshot: Snapshot, window: &Window, cx: &mut Context<Self>) {
        let Snapshot {
            text,
            selected,
            reversed,
        } = snapshot;
        self.text = text;
        self.selected = selected;
        self.reversed = reversed;
        self.marked = None;
        self.changed(window, cx);
    }

    fn undo(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(before) = self.history.undo(self.snapshot()) {
            self.restore(before, window, cx);
        }
    }

    fn redo(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(after) = self.history.redo(self.snapshot()) {
            self.restore(after, window, cx);
        }
    }

    /// Letters are not handled here: the system gives them to
    /// [`EntityInputHandler`], as long as nothing stops the event.
    fn key_pressed(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            menu::key_pressed(self, event, window, cx);
            return cx.stop_propagation();
        }
        let modifiers = event.keystroke.modifiers;
        let shift = modifiers.shift;
        // Ctrl, or Cmd on a Mac.
        let secondary = modifiers.secondary(cx);
        // A word at a time: Ctrl, or Alt on a Mac.
        let by_word = match cfg!(target_os = "macos") {
            true => modifiers.alt,
            false => modifiers.control,
        };
        // Other keys go on to the parents, such as Escape to close a popup.
        match event.keystroke.key.as_str() {
            "a" if secondary => self.act(TextAction::SelectAll, window, cx),
            "c" if secondary => self.copy(cx),
            "z" if secondary && !shift => self.act(TextAction::Undo, window, cx),
            "z" | "y" if secondary => self.act(TextAction::Redo, window, cx),
            "x" if secondary => self.act(TextAction::Cut, window, cx),
            "v" if secondary => self.act(TextAction::Paste, window, cx),
            "left" if by_word => self.move_to(self.word_before(self.caret()), shift, window, cx),
            "right" if by_word => self.move_to(self.word_after(self.caret()), shift, window, cx),
            "backspace" if by_word => {
                if self.selected.is_empty() {
                    self.selected.start = self.word_before(self.selected.start);
                }
                self.insert("", window, cx);
            }
            "delete" if by_word => {
                if self.selected.is_empty() {
                    self.selected.end = self.word_after(self.selected.end);
                }
                self.insert("", window, cx);
            }
            _ if secondary => return,
            "left" if !shift && !self.selected.is_empty() => {
                self.move_to(self.selected.start, false, window, cx);
            }
            "right" if !shift && !self.selected.is_empty() => {
                self.move_to(self.selected.end, false, window, cx);
            }
            "left" => self.move_to(self.previous(self.caret()), shift, window, cx),
            "right" => self.move_to(self.next(self.caret()), shift, window, cx),
            "home" | "up" => self.move_to(0, shift, window, cx),
            "end" | "down" => self.move_to(self.text.len(), shift, window, cx),
            "backspace" => {
                if self.selected.is_empty() {
                    self.selected.start = self.previous(self.selected.start);
                }
                self.insert("", window, cx);
            }
            "delete" => {
                if self.selected.is_empty() {
                    self.selected.end = self.next(self.selected.end);
                }
                self.insert("", window, cx);
            }
            "escape" => cx.emit(FieldEvent::Left),
            "enter" if let Some(next) = self.next.clone() => {
                next.update(cx, |next, cx| next.focus(window, cx));
            }
            "enter" => cx.emit(FieldEvent::Confirmed),
            _ => return,
        }
        self.touch = Touch::default();
        cx.stop_propagation();
    }

    fn copy(&self, cx: &mut Context<Self>) {
        if !self.selected.is_empty() && self.shown == Shown::Plain {
            write_clipboard(self.text[self.selected.clone()].to_owned(), cx);
        }
    }

    /// Does what a shortcut or a button of the actions asks.
    fn act(&mut self, action: TextAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            TextAction::Undo => self.undo(window, cx),
            TextAction::Redo => self.redo(window, cx),
            TextAction::Cut => {
                self.copy(cx);
                self.insert("", window, cx);
            }
            TextAction::Copy => {
                self.copy(cx);
                self.move_to(self.selected.end, false, window, cx);
                self.touch = Touch::default();
            }
            TextAction::Paste => {
                if let Some(text) = read_clipboard(cx) {
                    self.insert(&text.replace(['\n', '\r'], " "), window, cx);
                }
            }
            TextAction::SelectAll => {
                self.select(0..self.text.len(), false, window, cx);
                // From the actions of a finger: the keys put the grips away after it.
                if TAPPED_BY_FINGER {
                    self.show_grips(Grips::Selection, Actions::Shown, cx);
                }
            }
        }
    }

    /// Whether `action` can do anything to the text and its selection.
    fn can(&self, action: TextAction) -> bool {
        let selected = !self.selected.is_empty();
        let readable = self.shown == Shown::Plain;
        match action {
            TextAction::Undo => !self.history.undos.is_empty(),
            TextAction::Redo => !self.history.redos.is_empty(),
            TextAction::Cut | TextAction::Copy => selected && readable,
            TextAction::Paste => true,
            TextAction::SelectAll => self.selected != (0..self.text.len()),
        }
    }

    /// The actions of a finger that make sense for the text and its selection.
    fn actions(&self) -> Vec<TextAction> {
        [
            TextAction::Cut,
            TextAction::Copy,
            TextAction::Paste,
            TextAction::SelectAll,
        ]
        .into_iter()
        .filter(|&action| self.can(action))
        .collect()
    }

    /// A right click: the menu of the actions, where the mouse is.
    fn right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        // Inside the selection, it acts on it: elsewhere, the caret moves there first.
        let at = self.index_at(event.position);
        if self.selected.is_empty() || !(self.selected.start..=self.selected.end).contains(&at) {
            self.move_to(at, false, window, cx);
        }
        let item = |name: String, action: TextAction, shortcut: Shortcut| {
            Item::new(name, Command::Text(action))
                .shortcut(shortcut)
                .enabled(self.can(action))
        };
        let redo = match cfg!(target_os = "macos") {
            true => Shortcut::SecondaryShift("Z"),
            false => Shortcut::Secondary("Y"),
        };
        let items = vec![
            item(tr!("undo"), TextAction::Undo, Shortcut::Secondary("Z")),
            item(tr!("redo"), TextAction::Redo, redo),
            item(tr!("cut"), TextAction::Cut, Shortcut::Secondary("X")).separated(),
            item(tr!("copy"), TextAction::Copy, Shortcut::Secondary("C")),
            item(tr!("paste"), TextAction::Paste, Shortcut::Secondary("V")),
            item(
                tr!("select-all"),
                TextAction::SelectAll,
                Shortcut::Secondary("A"),
            )
            .separated(),
        ];
        self.menu = Some(Menu::new(event.position, items, Input::KeyboardAndMouse));
        cx.stop_propagation();
        cx.notify();
    }

    /// Shows what a finger can take, the grip of the caret for a while only.
    fn show_grips(&mut self, grips: Grips, actions: Actions, cx: &mut Context<Self>) {
        self.touch.grips = grips;
        self.touch.actions = actions;
        self.touch.fading = (grips == Grips::Caret && actions == Actions::Hidden).then(|| {
            cx.spawn(async move |field, cx| {
                cx.background_executor().timer(CARET_GRIP_SHOWN).await;
                field
                    .update(cx, |field, cx| {
                        field.touch = Touch::default();
                        cx.notify();
                    })
                    .ok();
            })
        });
        cx.notify();
    }

    /// A finger moves one of the grips: the caret, or an end of the selection.
    /// The finger is taken by `grip` as it starts: its moves come to [`Self::grip_moved`].
    fn grip_taken(&mut self, grip: Grip, event: &TouchDragEvent, cx: &mut Context<Self>) {
        let (at, anchor) = match grip {
            Grip::Caret => (self.caret(), self.caret()),
            Grip::Start => (self.selected.start, self.selected.end),
            Grip::End => (self.selected.end, self.selected.start),
        };
        let offset = self.x_of(at).map_or(Pixels::ZERO, |x| x - event.position.x);
        self.touch.dragged = Some(Dragged {
            grip,
            anchor,
            offset,
            moved: false,
        });
        self.touch.fading = None;
        self.touch.actions = Actions::Hidden;
        cx.notify();
    }

    /// The finger that took a grip moves it: the caret, or an end of the selection, which
    /// goes ahead of the other as it passes it.
    fn grip_moved(&mut self, event: &TouchDragEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.phase {
            // Taken by the grip.
            TouchPhase::Started => {}
            TouchPhase::Moved => {
                let Some(dragged) = self.touch.dragged.as_mut() else {
                    return;
                };
                dragged.moved = true;
                let Dragged {
                    grip,
                    anchor,
                    offset,
                    moved: _,
                } = *dragged;
                let to = self.index_at(point(event.position.x + offset, event.position.y));
                if grip == Grip::Caret {
                    self.move_to(to, false, window, cx);
                    return;
                }
                // At least a character stays selected, on the side it was if there is one.
                let to = match to == anchor {
                    false => to,
                    true => {
                        let (before, after) = (self.previous(anchor), self.next(anchor));
                        match grip {
                            Grip::Start if before < anchor => before,
                            Grip::Start | Grip::End | Grip::Caret if after > anchor => after,
                            Grip::Start | Grip::End | Grip::Caret => before,
                        }
                    }
                };
                let grip = match to < anchor {
                    true => Grip::Start,
                    false => Grip::End,
                };
                if let Some(dragged) = self.touch.dragged.as_mut() {
                    dragged.grip = grip;
                }
                self.select(to.min(anchor)..to.max(anchor), to < anchor, window, cx);
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                let Some(dragged) = self.touch.dragged.take() else {
                    return;
                };
                match (self.touch.grips, dragged.moved, self.touch.actions) {
                    // A tap on the grip of the caret shows the actions, or hides them.
                    (Grips::Caret, false, Actions::Hidden) => {
                        self.show_grips(Grips::Caret, Actions::Shown, cx)
                    }
                    (Grips::Caret, _, _) => self.show_grips(Grips::Caret, Actions::Hidden, cx),
                    (grips, _, _) => self.show_grips(grips, Actions::Shown, cx),
                }
            }
        }
    }

    /// Where `offset` in the text is drawn, across the window.
    fn x_of(&self, offset: usize) -> Option<Pixels> {
        let (line, bounds) = self.drawn.as_ref()?;
        (line.text == self.on_screen())
            .then(|| bounds.left() + line.x_for_index(self.to_screen(offset)))
    }

    /// Where the word before `offset` starts: all of the text if it is hidden.
    fn word_before(&self, offset: usize) -> usize {
        match self.shown {
            Shown::Plain => word_before(&self.text, offset),
            Shown::Hidden => 0,
        }
    }

    fn word_after(&self, offset: usize) -> usize {
        match self.shown {
            Shown::Plain => word_after(&self.text, offset),
            Shown::Hidden => self.text.len(),
        }
    }

    fn on_screen(&self) -> SharedString {
        on_screen(&self.text, self.shown)
    }

    fn to_screen(&self, offset: usize) -> usize {
        to_screen(&self.text, self.shown, offset)
    }

    fn in_text(&self, offset: usize) -> usize {
        from_screen(&self.text, self.shown, offset)
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        match &self.drawn {
            Some((line, bounds)) if line.text == self.on_screen() => {
                self.in_text(line.closest_index_for_x(position.x - bounds.left()))
            }
            _ => self.text.len(),
        }
    }

    /// The word around `offset`, or the whole text if it is hidden: a password
    /// does not show where its words are.
    fn word_at(&self, offset: usize) -> Range<usize> {
        if self.shown == Shown::Hidden {
            return 0..self.text.len();
        }
        word_at(&self.text, offset)
    }

    /// Selects `range`, the caret at its end.
    fn select(
        &mut self,
        range: Range<usize>,
        reversed: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let (start, end) = if reversed {
            (range.end, range.start)
        } else {
            (range.start, range.end)
        };
        self.move_to(start, false, window, cx);
        self.move_to(end, true, window, cx);
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.request_virtual_keyboard();
        let to = self.index_at(event.position);
        match event.click_count {
            2 => self.select(self.word_at(to), false, window, cx),
            3.. => self.select(0..self.text.len(), false, window, cx),
            _ => {
                // A tap on the caret, with its grip, shows the actions or hides them.
                let again = self.touch.grips == Grips::Caret
                    && self.selected.is_empty()
                    && self.caret() == to;
                self.selecting = true;
                self.move_to(to, event.modifiers.shift, window, cx);
                if TAPPED_BY_FINGER {
                    let actions = match (again, self.touch.actions) {
                        (true, Actions::Hidden) => Actions::Shown,
                        (true, Actions::Shown) | (false, _) => Actions::Hidden,
                    };
                    self.show_grips(Grips::Caret, actions, cx);
                }
                return;
            }
        }
        if TAPPED_BY_FINGER {
            self.show_grips(Grips::Selection, Actions::Shown, cx);
        }
    }

    /// A click or a tap elsewhere: what the finger had is put away.
    fn mouse_down_out(&mut self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.touch.grips != Grips::Hidden {
            self.touch = Touch::default();
            cx.notify();
        }
    }

    /// A finger held on the field selects the word under it, then moving it
    /// extends the selection, as a mouse would.
    fn long_pressed(
        &mut self,
        event: &LongPressEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.phase {
            TouchPhase::Started => {
                window.focus(&self.focus, cx);
                window.request_virtual_keyboard();
                let word = self.word_at(self.index_at(event.position));
                self.select(word.clone(), false, window, cx);
                self.held = Some(word);
                self.show_grips(Grips::Selection, Actions::Hidden, cx);
            }
            TouchPhase::Moved => {
                let Some(word) = self.held.clone() else {
                    return;
                };
                let to = self.index_at(event.position);
                if to < word.start {
                    self.select(to..word.end, true, window, cx);
                } else {
                    self.select(word.start..to.max(word.end), false, window, cx);
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.held = None;
                let grips = match self.selected.is_empty() {
                    true => Grips::Caret,
                    false => Grips::Selection,
                };
                self.show_grips(grips, Actions::Shown, cx);
            }
        }
    }

    fn mouse_moved(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.selecting &= event.dragging();
        if self.selecting {
            self.move_to(self.index_at(event.position), true, window, cx);
        }
    }

    fn range_in_bytes(&self, range: &Range<usize>) -> Range<usize> {
        from_utf16(&self.text, range.start)..from_utf16(&self.text, range.end)
    }

    fn range_in_utf16(&self, range: &Range<usize>) -> Range<usize> {
        to_utf16(&self.text, range.start)..to_utf16(&self.text, range.end)
    }
}

/// The word, or the spaces, around `offset`: before it at the end of the text.
fn word_at(text: &str, offset: usize) -> Range<usize> {
    (text.split_word_bound_indices())
        .map(|(at, word)| at..at + word.len())
        .find(|word| word.contains(&offset) || word.end == text.len())
        .unwrap_or(offset..offset)
}

/// Where the word before `offset` starts, past the spaces and the punctuation before it.
fn word_before(text: &str, offset: usize) -> usize {
    (text.split_word_bound_indices().rev())
        .find(|&(at, word)| at < offset && is_word(word))
        .map_or(0, |(at, _)| at)
}

/// Where the word after `offset` ends, past the spaces and the punctuation before it.
fn word_after(text: &str, offset: usize) -> usize {
    (text.split_word_bound_indices())
        .map(|(at, word)| (at + word.len(), word))
        .find(|&(end, word)| end > offset && is_word(word))
        .map_or(text.len(), |(end, _)| end)
}

/// A part of the text between two word bounds is a word, not spaces or punctuation.
fn is_word(part: &str) -> bool {
    part.chars().any(char::is_alphanumeric)
}

/// How much of the text to hide on the left: as before, unless the caret would leave
/// the field, and never more than to show the end of the text.
fn scrolled(before: Pixels, caret: Pixels, text: Pixels, width: Pixels) -> Pixels {
    let most = (text + CARET - width).max(Pixels::ZERO);
    (before.min(caret).max(caret + CARET - width))
        .min(most)
        .max(Pixels::ZERO)
}

/// Puts `text` in the clipboard, which only Java reaches on Android.
fn write_clipboard(text: String, cx: &mut App) {
    #[cfg(target_os = "android")]
    {
        let _ = cx;
        crate::phone::copy_text(&text);
    }
    #[cfg(not(target_os = "android"))]
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
}

fn read_clipboard(cx: &mut App) -> Option<String> {
    #[cfg(target_os = "android")]
    {
        let _ = cx;
        crate::phone::pasted_text()
    }
    #[cfg(not(target_os = "android"))]
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// What is drawn: the text, or as many dots as it has characters.
fn on_screen(text: &SharedString, shown: Shown) -> SharedString {
    match shown {
        Shown::Plain => text.clone(),
        Shown::Hidden => text.chars().map(|_| DOT).collect::<String>().into(),
    }
}

/// Where `offset` in the text is in what is drawn.
fn to_screen(text: &str, shown: Shown, offset: usize) -> usize {
    match shown {
        Shown::Plain => offset,
        Shown::Hidden => text[..offset].chars().count() * DOT.len_utf8(),
    }
}

/// Where `offset` in what is drawn is in the text.
fn from_screen(text: &str, shown: Shown, offset: usize) -> usize {
    match shown {
        Shown::Plain => offset,
        Shown::Hidden => (text.char_indices())
            .nth(offset / DOT.len_utf8())
            .map_or(text.len(), |(at, _)| at),
    }
}

fn from_utf16(text: &str, offset: usize) -> usize {
    let mut units = 0;
    (text.char_indices())
        .find_map(|(at, c)| {
            let found = units >= offset;
            units += c.len_utf16();
            found.then_some(at)
        })
        .unwrap_or(text.len())
}

fn to_utf16(text: &str, offset: usize) -> usize {
    text[..offset].encode_utf16().count()
}

/// How the system types, composes accents or ideograms, and reads the text.
impl EntityInputHandler for TextField {
    fn text_input_configuration(
        &mut self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> TextInputConfiguration {
        let input_action = match self.next {
            Some(_) => TextInputAction::Next,
            None => TextInputAction::Done,
        };
        TextInputConfiguration {
            input_action,
            ..TextInputConfiguration::default()
        }
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_in_bytes(&range);
        *actual_range = Some(self.range_in_utf16(&range));
        Some(self.text.get(range)?.to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_in_utf16(&self.selected),
            reversed: self.reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = self.range_in_bytes(&range);
        if selected != self.selected {
            // The keyboard moves the caret, not a finger on the field.
            self.touch = Touch::default();
            self.history.last = None;
        }
        self.selected = selected;
        self.reversed = false;
        self.wake(cx);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(to_utf16(&self.text, self.text.len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_in_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|range| self.range_in_bytes(&range));
        self.remember(Change::Typing);
        self.replace(range, new);
        self.changed(window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|range| self.range_in_bytes(&range));
        let target =
            (range.clone().or_else(|| self.marked.clone())).unwrap_or(self.selected.clone());
        if selected.is_none() && !new.is_empty() && self.text.get(target.clone()) == Some(new) {
            // The keyboard only marks a part of the text, such as the word under the
            // caret, to suggest others: the text, its selection and the grips stay.
            self.marked = Some(target);
            cx.notify();
            return;
        }
        self.remember(Change::Typing);
        let start = self.replace(range, new);
        self.marked = (!new.is_empty()).then(|| start..start + new.len());
        if let Some(selected) = selected {
            // Counted from the start of the new text.
            self.selected =
                start + from_utf16(new, selected.start)..start + from_utf16(new, selected.end);
        }
        self.changed(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (line, _) = self.drawn.as_ref()?;
        if line.text != self.on_screen() {
            return None;
        }
        let range = self.range_in_bytes(&range);
        let x = |at| bounds.left() + line.x_for_index(self.to_screen(at));
        Some(Bounds::from_corners(
            point(x(range.start), bounds.top()),
            point(x(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(to_utf16(&self.text, self.index_at(position)))
    }
}

/// The text as drawn, with what is being composed underlined.
fn shape(field: &TextField, window: &Window) -> ShapedLine {
    let style = window.text_style();
    let (text, color) = if field.text.is_empty() {
        (
            SharedString::from((field.placeholder)()),
            rgb(theme::MUTED).into(),
        )
    } else {
        (field.on_screen(), style.color)
    };
    let run = |len, underline| TextRun {
        len,
        font: style.font(),
        color,
        background_color: None,
        underline,
        strikethrough: None,
    };
    let marked = (field.marked.clone()).map_or(0..0, |marked| {
        field.to_screen(marked.start)..field.to_screen(marked.end)
    });
    let underline = UnderlineStyle {
        color: Some(color),
        thickness: px(1.0),
        wavy: false,
    };
    let runs: Vec<_> = [
        run(marked.start, None),
        run(marked.len(), Some(underline)),
        run(text.len() - marked.end, None),
    ]
    .into_iter()
    .filter(|run| run.len > 0)
    .collect();
    let font_size = style.font_size.to_pixels(window.rem_size());
    (window.text_system()).shape_line(text, font_size, &runs, None)
}

/// Draws the text, the selection and the caret.
struct Line {
    field: Entity<TextField>,
}

struct Prepared {
    line: ShapedLine,
    /// Where the text is, which starts before the element if it is too long.
    bounds: Bounds<Pixels>,
    /// Where the text starts in `bounds`: the placeholder stays clear of the caret.
    indent: Pixels,
    selection: Option<PaintQuad>,
    caret: Option<PaintQuad>,
    /// Where a finger can be held to select.
    hitbox: Hitbox,
    scrolled: Pixels,
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Prepared;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepared {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let field = self.field.read(cx);
        let line = shape(field, window);
        let indent = match field.text.is_empty() {
            true => CARET + PLACEHOLDER_GAP,
            false => Pixels::ZERO,
        };
        let focused = field.focus.is_focused(window);

        // Keeps the caret inside.
        let caret = line.x_for_index(field.to_screen(field.caret()));
        let hidden = scrolled(field.scrolled, caret, line.width, bounds.size.width);
        let visible = bounds;
        let bounds = Bounds::new(bounds.origin - point(hidden, Pixels::ZERO), bounds.size);
        let part = |from: Pixels, width: Pixels, color| {
            let origin = bounds.origin + point(from, Pixels::ZERO);
            fill(Bounds::new(origin, size(width, bounds.size.height)), color)
        };
        let (start, end) = (
            line.x_for_index(field.to_screen(field.selected.start)),
            line.x_for_index(field.to_screen(field.selected.end)),
        );
        let mut deferred: Vec<(AnyElement, Point<Pixels>)> = Vec::new();
        if focused {
            let x = |at| bounds.left() + line.x_for_index(field.to_screen(at));
            let shown = |x: Pixels| x >= visible.left() - px(1.0) && x <= visible.right() + px(1.0);
            let grips = match field.touch.grips {
                Grips::Hidden => vec![],
                Grips::Caret => vec![(Grip::Caret, x(field.caret()))],
                Grips::Selection => vec![
                    (Grip::Start, x(field.selected.start)),
                    (Grip::End, x(field.selected.end)),
                ],
            };
            let dragged = field.touch.dragged.map(|dragged| dragged.grip);
            for (grip, x) in grips.into_iter().filter(|&(_, x)| shown(x)) {
                let element = grip_element(self.field.clone(), grip, dragged == Some(grip));
                let offset = point(x - grip_point(grip), visible.bottom());
                deferred.push((element.into_any_element(), offset));
            }
            let actions = field.actions();
            if field.touch.grips != Grips::Hidden
                && field.touch.actions == Actions::Shown
                && !actions.is_empty()
            {
                let (from, to) = match field.touch.grips {
                    Grips::Selection => (x(field.selected.start), x(field.selected.end)),
                    Grips::Hidden | Grips::Caret => (x(field.caret()), x(field.caret())),
                };
                let middle = ((from + to) / 2.0).clamp(visible.left(), visible.right());
                let above = point(middle, visible.top() - ACTIONS_GAP);
                let element = actions_element(self.field.clone(), actions, above);
                deferred.push((element.into_any_element(), Point::default()));
            }
        }
        let prepared = Prepared {
            selection: (focused && !field.selected.is_empty())
                .then(|| part(start, end - start, rgba(theme::BRAND_DIM))),
            // A selection replaces the caret.
            caret: (focused && field.selected.is_empty() && !field.blink.hidden)
                .then(|| part(caret, CARET, rgb(theme::BRAND))),
            line,
            bounds,
            indent,
            hitbox,
            scrolled: hidden,
        };
        for (element, offset) in deferred {
            defer(element, offset, window, cx);
        }
        prepared
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        prepared: &mut Prepared,
        window: &mut Window,
        cx: &mut App,
    ) {
        let bounds = prepared.bounds;
        let focus = self.field.read(cx).focus.clone();
        let handler = ElementInputHandler::new(bounds, self.field.clone());
        window.handle_input(&focus, handler, cx);
        if let Some(selection) = prepared.selection.take() {
            window.paint_quad(selection);
        }
        let height = window.line_height();
        let origin = bounds.origin + point(prepared.indent, Pixels::ZERO);
        let painted = (prepared.line).paint(origin, height, TextAlign::Left, None, window, cx);
        if let Err(e) = painted {
            warn!("cannot draw the text: {e:#}");
        }
        if let Some(caret) = prepared.caret.take() {
            window.paint_quad(caret);
        }
        // The moves of a grip come here, where it is drawn or not, scrolled out of the field.
        let field = self.field.clone();
        window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
            let taken = field.read(cx).touch.dragged.is_some();
            if phase != DispatchPhase::Bubble || event.phase == TouchPhase::Started || !taken {
                return;
            }
            cx.stop_propagation();
            field.update(cx, |field, cx| field.grip_moved(event, window, cx));
        });
        let (field, hitbox) = (self.field.clone(), prepared.hitbox.clone());
        window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            if event.phase == TouchPhase::Started {
                if !hitbox.is_hovered(window) {
                    return;
                }
                // Claims it: the finger is neither a tap nor a scroll.
                window.prevent_default();
                window.capture_long_press(&field);
            } else if !window.has_long_press_capture(&field) {
                return;
            }
            cx.stop_propagation();
            field.update(cx, |field, cx| field.long_pressed(event, window, cx));
        });
        let line = prepared.line.clone();
        let focused = focus.is_focused(window);
        let scrolled = prepared.scrolled;
        self.field.update(cx, |field, cx| {
            field.drawn = Some((line, bounds));
            field.scrolled = scrolled;
            field.follow_focus(focused, cx);
        });
    }
}

/// Draws `element` at `offset` in the window, above the rest: out of the field, which
/// would cut it.
fn defer(mut element: AnyElement, offset: Point<Pixels>, window: &mut Window, cx: &mut App) {
    element.layout_as_root(AvailableSpace::min_size(), window, cx);
    window.defer_draw(element, offset, ABOVE_ALL, None);
}

/// From the left of a grip's reach to its point, at the end of the text it moves.
fn grip_point(grip: Grip) -> Pixels {
    let mark = (GRIP_REACH - GRIP) / 2.0;
    match grip {
        // Hangs on the left of the start, its corner on it.
        Grip::Start => mark + GRIP,
        Grip::End => mark,
        Grip::Caret => GRIP_REACH / 2.0,
    }
}

/// A grip under the text, which a finger takes to move the caret or an end of the
/// selection: a drop whose pointed corner touches the text.
fn grip_element(field: Entity<TextField>, grip: Grip, dragged: bool) -> impl IntoElement {
    let round = GRIP / 2.0;
    // The corner on the text is square.
    let pointed = match grip {
        Grip::Start => Corner::TopRight,
        Grip::End => Corner::TopLeft,
        Grip::Caret => Corner::None,
    };
    let color = match dragged {
        true => theme::BRAND_STRONG,
        false => theme::BRAND,
    };
    let mark = div()
        .absolute()
        .top(px(2.0))
        .left((GRIP_REACH - GRIP) / 2.0)
        .size(GRIP)
        .bg(rgb(color))
        .rounded_bl(round)
        .rounded_br(round)
        .when(pointed != Corner::TopLeft, |mark| mark.rounded_tl(round))
        .when(pointed != Corner::TopRight, |mark| mark.rounded_tr(round));
    // The drop of the caret hangs from it by a stem.
    let stem = (grip == Grip::Caret).then(|| {
        div()
            .absolute()
            .left((GRIP_REACH - px(2.0)) / 2.0)
            .w(px(2.0))
            .h(px(4.0))
            .bg(rgb(color))
    });
    let reach = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::BlockMouse),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                if event.phase != TouchPhase::Started || !hitbox.is_hovered(window) {
                    return;
                }
                // Claims the finger, which neither taps nor scrolls.
                window.prevent_default();
                cx.stop_propagation();
                field.update(cx, |field, cx| field.grip_taken(grip, event, cx));
            });
        },
    )
    .absolute()
    .inset_0();
    div()
        .relative()
        .w(GRIP_REACH)
        .h(GRIP_REACH)
        .children(stem)
        .child(mark.when(grip == Grip::Caret, |mark| mark.top(px(4.0))))
        .child(reach)
}

/// The actions over the text, in a row above `above`, the middle of what they act on.
fn actions_element(
    field: Entity<TextField>,
    actions: Vec<TextAction>,
    above: Point<Pixels>,
) -> impl IntoElement {
    let button = |action: TextAction| {
        let label = match action {
            TextAction::Undo => tr!("undo"),
            TextAction::Redo => tr!("redo"),
            TextAction::Cut => tr!("cut"),
            TextAction::Copy => tr!("copy"),
            TextAction::Paste => tr!("paste"),
            TextAction::SelectAll => tr!("select-all"),
        };
        let field = field.clone();
        div()
            .px_3()
            .py_2()
            .child(label)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                field.update(cx, |field, cx| field.act(action, window, cx));
            })
    };
    anchored()
        .position(above)
        .anchor(gpui::Anchor::BottomCenter)
        .snap_to_window_with_margin(ACTIONS_MARGIN)
        .child(
            div()
                .flex()
                .occlude()
                .rounded(theme::CORNER)
                .border_1()
                .border_color(rgb(theme::BORDER))
                .bg(rgb(theme::SURFACE_200))
                .text_color(rgb(theme::INK))
                .text_sm()
                .children(actions.into_iter().map(button)),
        )
}

/// The menu of a right click: the field runs its items itself, with no shell.
impl MenuHost for TextField {
    fn menu(&mut self) -> Option<&mut Menu> {
        self.menu.as_mut()
    }

    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Text(action) => self.act(action, window, cx),
            command => warn!("{command:?} is not for a text field"),
        }
    }

    fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_popup(window, cx);
    }

    fn dismiss_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Over the whole window, which its backdrop covers.
        let menu = self.menu.as_ref().map(|menu| {
            let window_size = window.viewport_size();
            deferred(
                anchored().position(Point::default()).child(
                    div()
                        .w(window_size.width)
                        .h(window_size.height)
                        .child(menu::overlay(menu, window, cx)),
                ),
            )
            .with_priority(ABOVE_ALL)
        });
        div()
            .w_full()
            .track_focus(&self.focus)
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key_pressed))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::right_mouse_down))
            .on_mouse_down_out(cx.listener(Self::mouse_down_out))
            .on_mouse_move(cx.listener(Self::mouse_moved))
            .child(Line { field: cx.entity() })
            .children(menu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_of_the_system_count_in_utf16() {
        let text = "é😀a"; // 2, 4 and 1 bytes; 1, 2 and 1 units
        for (bytes, units) in [(0, 0), (2, 1), (6, 3), (7, 4)] {
            assert_eq!(to_utf16(text, bytes), units);
            assert_eq!(from_utf16(text, units), bytes);
        }
        assert_eq!(from_utf16(text, 99), text.len());
    }

    #[test]
    fn letters_typed_in_a_row_are_undone_together() {
        let state = |text: &'static str| Snapshot {
            text: text.into(),
            selected: text.len()..text.len(),
            reversed: false,
        };
        let mut history = History::default();
        history.record(state(""), Change::Typing);
        history.record(state("a"), Change::Typing);
        history.record(state("ab"), Change::Other); // " cd" pasted
        history.record(state("ab cd"), Change::Typing);
        history.last = None; // the caret moved
        history.record(state("ab cde"), Change::Typing);

        let current = state("ab cdef");
        let back = history.undo(current.clone()).unwrap();
        assert_eq!(back, state("ab cde"));
        let back = history.undo(back).unwrap();
        assert_eq!(back, state("ab cd"), "typed after a paste");
        let back = history.undo(back).unwrap();
        assert_eq!(back, state("ab"));
        let back = history.undo(back).unwrap();
        assert_eq!(back, state(""), "a and b together");
        assert_eq!(history.undo(back.clone()), None);

        let ahead = history.redo(back).unwrap();
        assert_eq!(ahead, state("ab"));
        history.record(ahead, Change::Other);
        assert_eq!(
            history.redo(state("x")),
            None,
            "a change forgets what was undone"
        );
    }

    #[test]
    fn a_word_is_found_around_the_caret() {
        let text = "ab cd";
        assert_eq!(word_at(text, 0), 0..2);
        assert_eq!(word_at(text, 2), 2..3, "the space after the word");
        assert_eq!(word_at(text, 5), 3..5, "the last word, at the end");
        assert_eq!(word_at("", 0), 0..0);
    }

    #[test]
    fn a_word_at_a_time_skips_the_spaces_and_the_punctuation() {
        let text = "the  house, of";
        assert_eq!(word_before(text, 14), 12, "from the end");
        assert_eq!(word_before(text, 12), 5, "past the comma and the space");
        assert_eq!(word_before(text, 7), 5, "from inside a word, to its start");
        assert_eq!(word_before(text, 3), 0);
        assert_eq!(word_before(text, 0), 0);
        assert_eq!(word_after(text, 0), 3);
        assert_eq!(word_after(text, 3), 10, "past the spaces");
        assert_eq!(word_after(text, 10), 14, "past the comma");
        assert_eq!(word_after(text, 14), 14);
        assert_eq!(word_after("a, ", 1), 3, "no word after: the end");
    }

    #[test]
    fn the_text_scrolls_only_when_the_caret_would_leave_the_field() {
        let (text, width) = (px(300.0), px(100.0));
        let scroll = |before: f32, caret: f32| scrolled(px(before), px(caret), text, width);
        assert_eq!(scroll(0.0, 50.0), px(0.0));
        assert_eq!(
            scroll(0.0, 150.0),
            px(150.0) + CARET - width,
            "past the right"
        );
        assert_eq!(scroll(120.0, 150.0), px(120.0), "inside: stays");
        assert_eq!(scroll(120.0, 80.0), px(80.0), "past the left");
        assert_eq!(
            scroll(250.0, 300.0),
            px(200.0) + CARET,
            "no room after the end"
        );
        assert_eq!(scroll(120.0, 0.0), px(0.0));
    }

    #[test]
    fn a_hidden_text_has_one_dot_per_character() {
        let text = SharedString::from("é😀a");
        assert_eq!(on_screen(&text, Shown::Hidden), "•••");
        for (bytes, drawn) in [(0, 0), (2, 3), (6, 6), (7, 9)] {
            assert_eq!(to_screen(&text, Shown::Hidden, bytes), drawn);
            assert_eq!(from_screen(&text, Shown::Hidden, drawn), bytes);
        }
    }
}
