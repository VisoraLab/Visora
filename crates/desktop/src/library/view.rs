//! The library: beside the video, or in the whole window.

use std::cell::Cell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::choices::Chosen;
use common::history::{History, Progress};
use common::settings::{Arrangement, LibrarySettings, Settings, Sort, SortBy};
use common::state::State;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, EventEmitter,
    InteractiveElement as _, Interpolate as _, IntoElement, MouseButton, NavigationDirection,
    ParentElement as _, Pixels, Render, ScrollStrategy, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, UniformListScrollHandle,
    Window, div, prelude::FluentBuilder as _, px, rgb, rgba, uniform_list,
};
use i18n::tr;
use ui::command::Command;
use ui::controls::{button, colored_button, glyph, unavailable};
use ui::dialog::{self, Wanted};
use ui::icons::icon;
use ui::layout::{self, Grid};
use ui::menu::{Item, Shortcut};
use ui::motion::{self, Presence};
use ui::store::{self, Store};
use ui::text_field::{FieldEvent, TextField};
use ui::tooltip::tooltip;

use super::Address;
use super::Folders;
use super::Thumbnails;
use super::card::{self, Card, badge, kind_icon};
use super::listing::{self, Entry, Kind};
use super::selection::Selection;
use super::source::{self, Source};
use crate::library::Place;
use crate::sharing::Sharing;
use crate::view;
use crate::view::Position;

/// Width of [`Display::Panel`].
const PANEL_WIDTH: Pixels = px(320.0);

/// Width of the sections, with only their icons and with their names.
const RAIL_WIDTH: Pixels = px(40.0);

const SIDEBAR_WIDTH: Pixels = px(160.0);

/// The smallest card of the grid, and the space around cards.
const CARD_WIDTH: Pixels = px(200.0);

const GAP: Pixels = px(16.0);

/// Height of a line of the panel, and of the name of a card.
pub(super) const LINE: Pixels = px(32.0);

/// Space beside the entries of the panel.
const PANEL_MARGIN: Pixels = px(8.0);

/// Height of the search field, and the space above it in the panel.
const SEARCH_HEIGHT: Pixels = px(28.0);

const SEARCH_MARGIN: Pixels = px(8.0);

/// How long to wait for the next letter before a search.
const TYPING: Duration = Duration::from_millis(150);

/// The breadcrumb shows only the last folders.
const MAX_CRUMBS: usize = 5;

/// How the library is displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    /// A list, beside the video.
    Panel,
    /// A grid, in the whole window.
    Full,
}

/// Where the keyboard moves the cursor among the entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Next,
    Previous,
    /// Tab: from the last entry to the first.
    NextAround,
    /// Shift + Tab: from the first entry to the last.
    PreviousAround,
    /// To the row above, in a grid.
    Up,
    Down,
}

/// Where the user was in the Stream section, to come back there.
#[derive(Debug, Clone)]
struct Visit {
    place: Place,
    back: Vec<Place>,
    forward: Vec<Place>,
}

/// The entry that the keyboard moved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cursor {
    index: usize,
    /// Moved there by the keyboard, rather than clicked: it is then outlined.
    shown: bool,
}

pub enum LibraryEvent {
    /// The user chose a media, of this machine or of another device.
    Play(Address),
    /// The user wants to add a device to read its library.
    AddDevice,
    /// The user wants [`Display::Full`].
    Expand,
    /// Show these commands under the mouse.
    Menu(Vec<Item>),
    /// The user does not want to type anymore: keys are shortcuts again.
    Typed,
}

pub struct Library {
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
    display: Display,
    /// How far it is from [`Display::Panel`] to [`Display::Full`].
    expanded: Presence,
    /// What it leaves on its right over the whole window, to the panel of the lists.
    beside: Pixels,
    /// Hidden: it appears in the display it has then, without growing to it.
    hidden: bool,
    place: Place,
    /// Places to go back to, and forward: the next one is the last.
    back: Vec<Place>,
    forward: Vec<Place>,
    /// The last place of the Stream section, with its history: the devices are
    /// slow to browse again.
    stream_visit: Option<Visit>,
    entries: Vec<Entry>,
    /// Some of the media among the entries.
    selection: Selection,
    cursor: Option<Cursor>,
    /// Entries in a row, as last drawn: 1 in a list.
    columns: Cell<usize>,
    /// Reads the current place. Going elsewhere cancels it.
    reading: Option<Task<()>>,
    /// The entries of the current place are not there yet.
    arriving: bool,
    /// How many times the entries of another place appeared.
    arrivals: usize,
    /// An error to show, until the next move.
    message: Option<SharedString>,
    /// The media of the player.
    playing: Option<Address>,
    scroll: UniformListScrollHandle,
    thumbnails: Thumbnails,
    /// While it has text, the entries are what was found below the place.
    search: Entity<TextField>,
    /// Shows the field in the panel, where it does not always fit.
    search_open: bool,
    /// How much of it is shown there.
    search_shown: Presence,
    /// The dialog to choose a folder to add, while it is open: one at a time.
    asking: Option<Task<()>>,
    /// The devices, and the connections to them.
    sharing: Entity<Sharing>,
    _events: [Subscription; 3],
}

impl EventEmitter<LibraryEvent> for Library {}

impl Library {
    pub fn new(
        state: Entity<Store<State>>,
        settings: Entity<Store<Settings>>,
        sharing: Entity<Sharing>,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextField::new(|| tr!("search"), cx));
        let search_events = cx.subscribe(&search, Self::search_event);
        // The devices, their names, and how the connection to them goes.
        let sharing_events = cx.observe(&sharing, |library, sharing, cx| {
            // Not to come back to a device removed meanwhile.
            let devices = sharing.read(cx).devices(cx);
            let server = (library.stream_visit.as_ref()).and_then(|visit| match &visit.place {
                Place::Folder(address) => address.server(),
                Place::Root | Place::Recent | Place::Devices => None,
            });
            if server.is_some_and(|server| !devices.iter().any(|known| known.id == server)) {
                library.stream_visit = None;
            }
            if library.place == Place::Devices {
                library.refresh(cx);
            }
            cx.notify();
        });
        let mut library = Self {
            state,
            display: Display::Full,
            expanded: Presence::wide(true),
            beside: Pixels::ZERO,
            hidden: false,
            place: Place::Root,
            back: Vec::new(),
            forward: Vec::new(),
            stream_visit: None,
            entries: Vec::new(),
            selection: Selection::default(),
            cursor: None,
            columns: Cell::new(1),
            reading: None,
            arriving: true,
            arrivals: 0,
            message: None,
            playing: None,
            scroll: UniformListScrollHandle::default(),
            thumbnails: Thumbnails::default(),
            search,
            search_open: false,
            search_shown: Presence::new(false),
            asking: None,
            sharing,
            _events: [
                search_events,
                sharing_events,
                // Whoever changed how to show what it holds.
                cx.observe(&settings, |_, _, cx| cx.notify()),
            ],
            settings,
        };
        library.refresh(cx);
        library
    }

    /// To be called when the library appears: files may have changed.
    pub fn show(&mut self, display: Display, cx: &mut Context<Self>) {
        if self.display != display {
            self.display = display;
            self.scroll = UniformListScrollHandle::default();
        }
        self.refresh(cx);
    }

    /// How wide its current display is.
    pub fn width(&self, window: &Window) -> Pixels {
        match self.display {
            Display::Panel => PANEL_WIDTH,
            Display::Full => self.full_width(window),
        }
    }

    fn full_width(&self, window: &Window) -> Pixels {
        window.viewport_size().width - self.beside
    }

    /// Leaves `beside` on its right over the whole window, unless not even a column
    /// of cards would be left: it is covered there then. To be called before
    /// [`Library::width`], for each picture of the window.
    pub fn leave_beside(&mut self, beside: Pixels, window: &Window) {
        let least = SIDEBAR_WIDTH + CARD_WIDTH + GAP * 2.0;
        self.beside = match window.viewport_size().width - beside >= least {
            true => beside,
            false => Pixels::ZERO,
        };
    }

    /// The part of the window it covers, on its way from one display to the
    /// other: what is there is already as wide as [`Library::width`].
    pub fn covered(&mut self, window: &Window, cx: &App) -> Pixels {
        let expanded = self.expanded(window, cx);
        Pixels::interpolate(PANEL_WIDTH, self.full_width(window), expanded)
    }

    fn expanded(&mut self, window: &Window, cx: &App) -> f32 {
        let is_full = self.display == Display::Full;
        if std::mem::take(&mut self.hidden) {
            self.expanded.jump(is_full);
        }
        self.expanded.follow(is_full, window, cx)
    }

    /// To be called while it is hidden: it appears in the display it has when it
    /// is drawn again, for it to come in at its width instead of growing as well.
    pub fn settle(&mut self) {
        self.hidden = true;
    }

    pub fn set_playing(&mut self, media: Option<Address>, cx: &mut Context<Self>) {
        self.playing = media;
        cx.notify();
    }

    /// Shows an error, until the user goes elsewhere.
    pub fn show_error(&mut self, message: SharedString, cx: &mut Context<Self>) {
        self.message = Some(message);
        cx.notify();
    }

    // Where the user is.

    pub fn go(&mut self, place: Place, cx: &mut Context<Self>) {
        if place != self.place {
            self.back.push(self.place.clone());
            self.forward.clear();
            self.move_to(place, cx);
        } else if !self.query(cx).is_empty() {
            self.move_to(place, cx); // leaves the results
        }
    }

    /// Goes to the page of a section, Library or Recent, from which the user browses
    /// again: each has its own history, as the drawer of Android. Stream comes
    /// back to where the user was, unless they are there already.
    pub fn enter(&mut self, section: Place, cx: &mut Context<Self>) {
        if section == Place::Devices
            && !self.place.is_remote()
            && let Some(visit) = self.stream_visit.clone()
        {
            self.back = visit.back;
            self.forward = visit.forward;
            self.move_to(visit.place, cx);
            return;
        }
        self.back.clear();
        self.forward.clear();
        if section != self.place || !self.query(cx).is_empty() {
            self.move_to(section, cx);
        } else {
            cx.notify(); // the arrows
        }
    }

    /// Goes to Recent, or back to the library from there.
    pub fn toggle_recent(&mut self, cx: &mut Context<Self>) {
        let section = match self.place {
            Place::Recent => Place::Root,
            _ => Place::Recent,
        };
        self.enter(section, cx);
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        if let Some(place) = self.back.pop() {
            self.forward.push(self.place.clone());
            self.move_to(place, cx);
        }
    }

    pub fn forward(&mut self, cx: &mut Context<Self>) {
        if let Some(place) = self.forward.pop() {
            self.back.push(self.place.clone());
            self.move_to(place, cx);
        }
    }

    fn move_to(&mut self, place: Place, cx: &mut Context<Self>) {
        if place.is_remote() {
            let in_stream = |places: &[Place]| -> Vec<Place> {
                (places.iter())
                    .filter(|place| place.is_remote())
                    .cloned()
                    .collect()
            };
            self.stream_visit = Some(Visit {
                place: place.clone(),
                back: in_stream(&self.back),
                forward: in_stream(&self.forward),
            });
        }
        self.place = place;
        self.entries.clear();
        self.arriving = true;
        self.selection.clear();
        self.cursor = None;
        self.message = None;
        self.scroll = UniformListScrollHandle::default();
        self.search_open = false;
        self.search.update(cx, TextField::clear);
        self.refresh(cx);
    }

    /// Reads the current place again, or searches it. What it held stays
    /// visible meanwhile.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.read(Duration::ZERO, cx);
    }

    fn read(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.thumbnails.retry();
        cx.notify();
        let sort = self.settings.read(cx).data().library.sort;
        let folders = &self.state.read(cx).data().folders;
        let query = self.query(cx);
        let source = match &self.place {
            Place::Devices => {
                self.entries = self.sharing.read(cx).device_entries(cx);
                listing::sort(&mut self.entries, sort);
                self.reading = None;
                self.arrived();
                return;
            }
            Place::Root if query.is_empty() => {
                self.entries = folders.iter().map(Entry::folder).collect();
                listing::sort(&mut self.entries, sort);
                self.reading = None;
                self.arrived();
                return;
            }
            Place::Root => Source::Below(folders.iter().map(Path::to_owned).collect()),
            Place::Recent => Source::Played(self.recent(cx)),
            Place::Folder(Address::Local(path)) if query.is_empty() => Source::Folder(path.clone()),
            Place::Folder(Address::Local(path)) => Source::Below(vec![path.clone()]),
            // Searched by the device itself.
            Place::Folder(at) => {
                let Some(server) = at.server() else {
                    return;
                };
                let peer = (self.sharing).update(cx, |sharing, cx| sharing.peer(server, cx));
                Source::Shared {
                    peer,
                    at: at.clone(),
                }
            }
        };

        // Dropping the task does not stop what already runs in the background.
        let cancel = CancelOnDrop::default();
        let cancelled = cancel.0.clone();
        self.reading = Some(cx.spawn(async move |library, cx| {
            let _cancel = cancel;
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let entries =
                cx.background_spawn(
                    async move { source::read(source, &query, sort, &cancelled).await },
                );
            let result = entries.await;
            let _ = library.update(cx, |library, cx| {
                library.reading = None;
                library.arrived();
                match result {
                    Ok(entries) => {
                        library.entries = entries;
                        let shown = (library.entries.iter()).filter_map(|e| e.address.local());
                        library.selection.retain(shown);
                        library.message = None;
                    }
                    Err(message) => {
                        library.entries.clear();
                        library.selection.clear();
                        library.message = Some(message);
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Entries were read: they fade in if they are those of another place.
    fn arrived(&mut self) {
        if std::mem::take(&mut self.arriving) {
            self.arrivals += 1;
        }
    }

    // The search.

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).text().trim().to_owned()
    }

    /// The user is typing: letters are not shortcuts.
    pub fn is_searching(&self, window: &Window, cx: &App) -> bool {
        self.search.read(cx).is_focused(window)
    }

    /// The devices are not: their names are all there is to see.
    fn can_search(&self) -> bool {
        self.place != Place::Devices
    }

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_search() {
            return;
        }
        self.search_open = true;
        self.search.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    fn search_event(&mut self, _: Entity<TextField>, event: &FieldEvent, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Changed => {
                self.scroll = UniformListScrollHandle::default();
                self.cursor = None; // on the first result again
                self.read(TYPING, cx);
            }
            // The entry of the cursor, or the first result.
            FieldEvent::Confirmed => {
                if !self.has_cursor() {
                    self.cursor = None;
                    self.move_cursor(Move::Next, cx);
                }
                self.open_cursor(cx);
            }
            FieldEvent::Left => cx.emit(LibraryEvent::Typed),
        }
    }

    /// Hides the field of the panel, and shows the whole place again.
    fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search_open = false;
        self.search.update(cx, TextField::clear);
        self.scroll = UniformListScrollHandle::default();
        self.refresh(cx);
        cx.emit(LibraryEvent::Typed);
    }

    fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_open {
            self.close_search(cx);
        } else {
            self.focus_search(window, cx);
        }
    }

    // What the user chose.

    fn arrangement(&self, cx: &App) -> Arrangement {
        let mut settings = self.settings.read(cx).data().library.clone();
        *arrangement_of(&mut settings, &self.place, self.display)
    }

    fn toggle_arrangement(&mut self, cx: &mut Context<Self>) {
        let other = self.arrangement(cx).other();
        let (place, display) = (self.place.clone(), self.display);
        store::update(&self.settings, cx, move |settings| {
            *arrangement_of(&mut settings.library, &place, display) = other;
        });
        self.scroll = UniformListScrollHandle::default();
        cx.notify();
    }

    pub fn sort_by(&mut self, by: SortBy, cx: &mut Context<Self>) {
        store::update(&self.settings, cx, move |settings| {
            settings.library.sort = Sort {
                by,
                reversed: false,
            };
        });
        self.refresh(cx);
    }

    pub fn reverse_sort(&mut self, cx: &mut Context<Self>) {
        store::update(&self.settings, cx, |settings| {
            let sort = &mut settings.library.sort;
            sort.reversed = !sort.reversed;
        });
        self.refresh(cx);
    }

    // What the user played, and where they stopped.

    fn recent(&self, cx: &App) -> Vec<Address> {
        let recent = self.state.read(cx).data().history.recent();
        recent.into_iter().cloned().collect()
    }

    /// Also shows the change, if the user is looking at what was played.
    fn change_history(
        &mut self,
        change: impl Fn(&mut State) + Send + Sync + 'static,
        cx: &mut Context<Self>,
    ) {
        let shown = (self.place == Place::Recent).then(|| self.recent(cx));
        store::update(&self.state, cx, change);
        if shown.is_some_and(|shown| shown != self.recent(cx)) {
            self.refresh(cx);
        }
        cx.notify();
    }

    /// Where to start a media played this far, here or on another device.
    pub fn resume_from(&self, progress: Option<Progress>, cx: &App) -> Option<f64> {
        if !self.settings.read(cx).data().history.resume {
            return None;
        }
        progress?.resume_at()
    }

    /// Keeps how far a media was played: here, and on the device that shares
    /// it, if another one does, which shows it to all.
    pub fn remember(&mut self, at: &Position, cx: &mut Context<Self>) {
        if History::accepts(&at.media) && self.sharing.read(cx).remembers(&at.media, cx) {
            let (media, position, duration) = (at.media.clone(), at.position, at.duration);
            self.change_history(
                move |state| (state.history).record(&media, position, duration),
                cx,
            );
        }
        if let Address::Remote(media) = &at.media {
            self.sharing.update(cx, |sharing, cx| {
                sharing.record(media, at.position, at.duration, cx);
            });
            // Shown at once, as the device keeps it.
            let progress = Progress::played(at.position, at.duration);
            let entries = self.entries.iter_mut();
            for entry in entries.filter(|entry| entry.address == at.media) {
                entry.tell(progress);
                cx.notify();
            }
        }
    }

    /// Keeps what the user chose for `media`, like how far it was played.
    pub fn remember_choices(&self, media: &Address, chosen: &Chosen, cx: &mut Context<Self>) {
        match media {
            Address::Local(path) if History::accepts(media) => {
                let (media, chosen) = (path.to_owned(), chosen.clone());
                store::update(&self.state, cx, move |state| {
                    state.choices.set(&media, chosen.clone());
                });
            }
            Address::Remote(media) => {
                (self.sharing).update(cx, |sharing, cx| sharing.choose(media, chosen, cx));
            }
            Address::Local(_) | Address::Device(_) => {}
        }
    }

    /// Forgets how far all media were played, and what was chosen for them.
    pub fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.change_history(State::forget_all_played, cx);
        self.clear_selection(cx);
    }

    pub fn mark_watched(&mut self, media: &[Address], cx: &mut Context<Self>) {
        let media = media.to_vec();
        self.change_history(
            move |state| (media.iter()).for_each(|media| state.history.mark_watched(media)),
            cx,
        );
        self.clear_selection(cx);
    }

    /// Forgets that they were played, where the user stopped and what was chosen
    /// for them.
    pub fn forget(&mut self, media: &[Address], cx: &mut Context<Self>) {
        let media = media.to_vec();
        self.change_history(
            move |state| media.iter().for_each(|media| state.forget_played(media)),
            cx,
        );
        self.clear_selection(cx);
    }

    // The cursor of the keyboard.

    pub fn move_cursor(&mut self, by: Move, cx: &mut Context<Self>) {
        // From the last entry clicked, too.
        let from = self.cursor.map(|cursor| cursor.index);
        let columns = self.columns.get();
        let Some(index) = moved(from, by, self.entries.len(), columns) else {
            return;
        };
        self.cursor = Some(Cursor { index, shown: true });
        self.scroll
            .scroll_to_item(index / columns, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// The keyboard moved to an entry, which Enter and Escape act on.
    pub fn has_cursor(&self) -> bool {
        self.cursor.is_some_and(|cursor| cursor.shown)
    }

    pub fn hide_cursor(&mut self, cx: &mut Context<Self>) {
        if let Some(cursor) = &mut self.cursor {
            cursor.shown = false;
            cx.notify();
        }
    }

    /// Does what a click on the entry of the cursor does.
    pub fn open_cursor(&mut self, cx: &mut Context<Self>) {
        if let Some(cursor) = self.cursor.filter(|cursor| cursor.shown) {
            self.clicked(cursor.index, &ClickEvent::default(), cx);
        }
    }

    // The selection.

    pub fn has_selection(&self) -> bool {
        !self.selection.is_empty()
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.selection.clear();
        cx.notify();
    }

    /// Selects all the media that are shown, after those already selected.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selection.add(local_media(&self.entries));
        cx.notify();
    }

    // The folders of the user.

    /// Lets the user choose a folder to add, unless the dialog is already open.
    pub fn ask_folder(&mut self, cx: &mut Context<Self>) {
        if self.asking.is_some() {
            return;
        }
        let choice = dialog::ask(Wanted::Folder, cx);
        self.asking = Some(cx.spawn(async move |library, cx| {
            let result = choice.await;
            let _ = library.update(cx, |library, cx| {
                library.asking = None;
                match result {
                    Ok(Some(path)) => {
                        library.enter(Place::Root, cx); // where it is listed
                        library.add(path, cx);
                    }
                    Ok(None) => {}
                    Err(message) => library.show_error(message, cx),
                }
            });
        }));
    }

    pub fn add(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        if folder.to_str().is_none() {
            // JSON only holds valid text: it would prevent any later save.
            self.show_error(tr!("folder-name-refused").into(), cx);
            return;
        }
        self.change_folders(move |folders| folders.add(folder.clone()), cx);
    }

    /// Forgets a folder. The disk is not touched.
    pub fn remove(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let folder = folder.to_owned();
        self.change_folders(move |folders| folders.remove(&folder), cx);
    }

    fn change_folders(
        &mut self,
        change: impl Fn(&mut Folders) + Send + Sync + 'static,
        cx: &mut Context<Self>,
    ) {
        store::update(&self.state, cx, move |state| change(&mut state.folders));
        if self.place == Place::Root {
            self.refresh(cx);
        }
        cx.notify();
    }

    // Events.

    /// Opens an entry. With Ctrl or Shift, selects it instead: only media can
    /// be.
    fn clicked(&mut self, index: usize, event: &ClickEvent, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        let shown = event.is_keyboard();
        self.cursor = Some(Cursor { index, shown });
        let modifiers = event.modifiers();
        if modifiers.shift || modifiers.secondary(cx) {
            // What is done to a selection is done on this machine.
            let Some(path) = entry.address.local().filter(|_| !entry.kind.is_folder()) else {
                return;
            };
            if modifiers.shift {
                let shown: Vec<_> = local_media(&self.entries).collect();
                self.selection.extend(path, &shown);
            } else {
                self.selection.toggle(path);
            }
            cx.notify();
            return;
        }
        self.selection.clear();
        cx.notify();
        let address = entry.address.clone();
        match entry.kind.is_folder() {
            true => self.go(Place::Folder(address), cx),
            false => cx.emit(LibraryEvent::Play(address)),
        }
    }

    /// Adds a folder to the library, or removes it.
    fn toggle_command(&self, folder: &Path, cx: &App) -> Item {
        let path = folder.to_owned();
        if self.state.read(cx).data().folders.contains(folder) {
            Item::new(tr!("remove-from-library"), Command::RemoveFolder(path))
                .icon(icon!("folder-two-tone"))
        } else {
            Item::new(tr!("add-to-library"), Command::AddThisFolder(path))
                .icon(icon!("new-folder-two-tone"))
        }
    }

    /// The menu of an entry, or of the whole selection if it is part of it.
    fn show_entry_menu(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Entry { address, kind, .. }) = self.entries.get(index).cloned() else {
            return;
        };
        let selected = address.local().and_then(|path| self.selection.number(path));
        if selected.is_none() {
            self.clear_selection(cx);
        }
        let items = match (kind, address) {
            (Kind::Folder, Address::Local(path)) => {
                vec![self.toggle_command(&path, cx), reveal_item(path)]
            }
            (Kind::Media(_), Address::Local(path)) if self.has_selection() => {
                self.media_items(path, self.selection.paths().to_vec(), cx)
            }
            (Kind::Media(_), Address::Local(path)) => {
                self.media_items(path.clone(), vec![path], cx)
            }
            (Kind::Media(_), media @ Address::Remote(_)) => {
                let mut items = play_items(std::slice::from_ref(&media));
                if self.place == Place::Recent {
                    items.push(forget_item(vec![media]).separated());
                }
                items
            }
            (Kind::Device, Address::Device(server)) => vec![
                Item::new(tr!("remove-device"), Command::RemoveDevice(server))
                    .icon(icon!("remove")),
            ],
            // What is done to a folder is done on this machine.
            (Kind::Folder | Kind::Media(_) | Kind::Device, _) => return,
        };
        cx.emit(LibraryEvent::Menu(items));
    }

    /// What to do with `media`. `clicked` is the one under the mouse.
    fn media_items(&self, clicked: PathBuf, media: Vec<PathBuf>, cx: &App) -> Vec<Item> {
        let history = &self.state.read(cx).data().history;
        let media: Vec<_> = media.into_iter().map(Address::Local).collect();
        // Songs are not.
        let watchable: Vec<_> = (media.iter())
            .filter(|media| History::accepts(media))
            .cloned()
            .collect();
        let is_watched = |media: &Address| history.get(media).is_some_and(Progress::is_finished);
        let can_mark = !watchable.is_empty();
        let mark = if can_mark && watchable.iter().all(is_watched) {
            Item::new(tr!("mark-as-unwatched"), Command::Forget(watchable))
        } else {
            Item::new(tr!("mark-as-watched"), Command::MarkWatched(watchable))
        };
        let mut items = play_items(&media);
        items.push(
            mark.icon(icon!("check-selected-two-tone"))
                .enabled(can_mark)
                .separated(),
        );
        if self.place == Place::Recent {
            items.push(forget_item(media));
        }
        items.push(reveal_item(clicked));
        items
    }

    fn show_place_menu(&mut self, cx: &mut Context<Self>) {
        let mut items =
            vec![Item::new(tr!("refresh"), Command::Refresh).icon(icon!("refresh-two-tone"))];
        match &self.place {
            // Where the button is not.
            Place::Root if self.add_button(cx).is_none() => items.push(
                Item::new(tr!("add-folder-to-library-menu"), Command::AddFolder)
                    .icon(icon!("new-folder-two-tone")),
            ),
            Place::Root => {}
            // Nothing brings them back: a second click confirms.
            Place::Recent => items.push(
                Item::submenu(
                    tr!("remove-all-recents"),
                    vec![
                        Item::new(tr!("confirm"), Command::ClearHistory)
                            .about(Some(tr!("remove-all-recents-about").into())),
                    ],
                )
                .icon(icon!("remove"))
                .enabled(!self.state.read(cx).data().history.recent().is_empty()),
            ),
            Place::Devices => {
                if self.add_button(cx).is_none() {
                    items.push(
                        Item::new(tr!("add-device-menu"), Command::AddDevice).icon(icon!("add")),
                    );
                }
                items.push(
                    Item::new(tr!("share-this-library-menu"), Command::Sharing)
                        .icon(icon!("streaming-two-tone"))
                        .shortcut(Shortcut::SecondaryShift("S")),
                );
            }
            Place::Folder(address) => {
                if let Some(parent) = self.place.parent() {
                    items.push(
                        Item::new(tr!("parent-folder"), Command::Browse(parent))
                            .icon(icon!("arrow-up-two-tone")),
                    );
                }
                if let Some(path) = address.local() {
                    items.push(self.toggle_command(path, cx));
                    items.push(reveal_item(path.to_owned()));
                }
            }
        }
        cx.emit(LibraryEvent::Menu(items));
    }

    fn show_sort_menu(&mut self, cx: &mut Context<Self>) {
        let sort = self.settings.read(cx).data().library.sort;
        let by = |name, by| Item::new(name, Command::SortBy(by)).checked(sort.by == by);
        cx.emit(LibraryEvent::Menu(vec![
            by(tr!("sort-name"), SortBy::Name),
            by(tr!("sort-latest"), SortBy::Modified),
            by(tr!("sort-largest"), SortBy::Size),
            Item::new(tr!("sort-reverse"), Command::ReverseSort).checked(sort.reversed),
        ]));
    }

    // Elements.

    /// The parts of the library.
    fn sections(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let expanded = self.expanded(window, cx);
        let shows_recent = self.place == Place::Recent;
        let shows_stream = self.place.is_remote();
        let place = |id, place: Place, icon, is_current, cx: &mut Context<Self>| {
            let color = if is_current {
                theme::BRAND
            } else {
                theme::MUTED
            };
            section(expanded, icon, color, self.name_of(&place, cx))
                .id(id)
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                .on_click(cx.listener(move |library, _, _, cx| library.enter(place.clone(), cx)))
        };
        let shows_videos = !shows_recent && !shows_stream;
        let videos_icon = if shows_videos {
            icon!("videos-active")
        } else {
            icon!("videos")
        };
        let stream_icon = if shows_stream {
            icon!("streaming-active")
        } else {
            icon!("streaming")
        };
        let videos = place("videos", Place::Root, videos_icon, shows_videos, cx);
        let recent = place("recent", Place::Recent, icon!("recent"), shows_recent, cx);
        let stream = place("stream", Place::Devices, stream_icon, shows_stream, cx);
        div()
            .flex_none()
            .h_full()
            .w(Pixels::interpolate(RAIL_WIDTH, SIDEBAR_WIDTH, expanded))
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .overflow_hidden()
            .child(videos)
            .child(recent)
            .child(stream)
    }

    /// Adds what the page of a section lists: a folder to the library, or a
    /// device to Stream. Only on that page, which shows what was added, and
    /// in the whole window, where there is room.
    fn add_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let name = match self.place {
            Place::Root => tr!("add-folder-to-library-menu"),
            Place::Devices => tr!("add-device-menu"),
            Place::Recent | Place::Folder(_) => return None,
        };
        if self.display != Display::Full {
            return None;
        }
        let button = button("add", icon!("add"), cx, |library, _, cx| {
            match library.place {
                Place::Devices => cx.emit(LibraryEvent::AddDevice),
                Place::Root | Place::Recent | Place::Folder(_) => library.ask_folder(cx),
            }
        });
        Some(button.tooltip(tooltip(name)))
    }

    /// Folders can be opened from there: Recent holds only media.
    fn browses(&self) -> bool {
        self.place != Place::Recent
    }

    fn history(&self, cx: &mut Context<Self>) -> Div {
        let arrow = |id,
                     icon,
                     places: &[Place],
                     cx: &mut Context<Self>,
                     go: fn(&mut Self, &mut Context<Self>)| {
            if places.is_empty() {
                unavailable(icon).into_any_element()
            } else {
                button(id, icon, cx, move |library, _, cx| go(library, cx)).into_any_element()
            }
        };
        div()
            .flex_none()
            .flex()
            .gap_1()
            .child(arrow(
                "back",
                icon!("arrow-left"),
                &self.back,
                cx,
                Self::back,
            ))
            .child(arrow(
                "forward",
                icon!("arrow-right"),
                &self.forward,
                cx,
                Self::forward,
            ))
    }

    /// The folders that lead to the current one.
    fn crumbs(&self, cx: &App) -> Vec<Place> {
        let mut crumbs = vec![];
        match &self.place {
            Place::Root | Place::Recent | Place::Devices => crumbs.push(self.place.clone()),
            Place::Folder(address @ (Address::Device(_) | Address::Remote(_))) => {
                let mut trail: Vec<_> =
                    std::iter::successors(Some(address.clone()), Address::parent)
                        .map(Place::Folder)
                        .collect();
                trail.push(Place::Devices);
                trail.truncate(MAX_CRUMBS);
                crumbs.extend(trail.into_iter().rev());
            }
            Place::Folder(Address::Local(path)) => {
                let known = self.state.read(cx).data().folders.trail(path);
                if known.is_some() {
                    crumbs.push(Place::Root);
                }
                let mut trail = known.unwrap_or_else(|| {
                    let mut all: Vec<_> = path.ancestors().collect();
                    all.reverse();
                    all
                });
                trail.drain(..trail.len().saturating_sub(MAX_CRUMBS));
                crumbs.extend(trail.into_iter().map(|path| Place::local(path.to_owned())));
            }
        }
        crumbs
    }

    fn breadcrumb(&self, cx: &mut Context<Self>) -> Div {
        let crumbs = self.crumbs(cx);
        let last = crumbs.len() - 1;
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .overflow_hidden()
            .children(crumbs.into_iter().enumerate().map(|(i, place)| {
                let name = div()
                    .id(("crumb", i))
                    .min_w_0()
                    .px_1()
                    .rounded(px(4.0))
                    .truncate()
                    .child(self.name_of(&place, cx));
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .when(i > 0, |crumb| {
                        crumb.child(glyph(icon!("chevron-right"), theme::MUTED).size(px(14.0)))
                    })
                    .child(if i == last {
                        name.text_color(rgb(theme::INK))
                    } else {
                        name.cursor_pointer()
                            .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                            .on_click(cx.listener(move |library, _, _, cx| {
                                library.go(place.clone(), cx);
                            }))
                    })
            }))
    }

    fn count(&self) -> Div {
        let text = match (self.selection.paths().len(), self.entries.len()) {
            (0, n) => tr!("item-count", count = n),
            (selected, n) => tr!("selected-count", selected = selected, count = n),
        };
        div().flex_none().text_xs().child(text)
    }

    fn place_menu(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        button("place-menu", icon!("more"), cx, |library, _, cx| {
            library.show_place_menu(cx);
        })
    }

    /// None for what was played, which has its own order.
    fn sort_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if matches!(self.place, Place::Recent | Place::Devices) {
            return None;
        }
        let color = if self.settings.read(cx).data().library.sort == Sort::default() {
            theme::INK
        } else {
            theme::BRAND
        };
        let button = colored_button("sort", icon!("sort"), color, cx, |library, _, cx| {
            library.show_sort_menu(cx);
        });
        Some(button)
    }

    /// Shows how the entries are arranged, and changes it.
    fn arrangement_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let icon = match self.arrangement(cx) {
            Arrangement::Grid => icon!("grid"),
            Arrangement::List => icon!("list"),
        };
        button("arrangement", icon, cx, |library, _, cx| {
            library.toggle_arrangement(cx);
        })
    }

    fn search_box(&self) -> Div {
        div()
            .h(SEARCH_HEIGHT)
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(6.0))
            .bg(rgb(theme::SURFACE_200))
            .text_color(rgb(theme::INK))
            .child(glyph(icon!("search"), theme::MUTED))
            .child(div().flex_1().min_w_0().child(self.search.clone()))
    }

    fn header(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        let search_shown = self.search_shown.follow(self.search_open, window, cx);
        let header = div()
            .flex_none()
            .py_2()
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .text_color(rgb(theme::MUTED));
        match self.display {
            Display::Full => header
                .flex()
                .items_center()
                .gap_2()
                .when(self.browses(), |header| header.child(self.history(cx)))
                .child(self.breadcrumb(cx))
                .child(self.count())
                .children(self.sort_button(cx))
                .child(self.arrangement_button(cx))
                .when(self.can_search(), |header| {
                    header.child(self.search_box().flex_none().w(px(200.0)))
                })
                .children(self.add_button(cx))
                .child(self.place_menu(cx)),
            Display::Panel => header
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when(self.browses(), |header| header.child(self.history(cx)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(theme::INK))
                                .child(self.name_of(&self.place, cx)),
                        )
                        .child(self.place_menu(cx))
                        .child(
                            button("expand", icon!("open"), cx, |_, _, cx| {
                                cx.emit(LibraryEvent::Expand);
                            })
                            .tooltip(tooltip(tr!("expand-key"))),
                        ),
                )
                .child(
                    div()
                        .mt_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(self.count())
                        .child(div().flex_1())
                        .children(self.sort_button(cx))
                        .child(self.arrangement_button(cx))
                        .when(self.can_search(), |header| {
                            header.child(colored_button(
                                "search",
                                icon!("search"),
                                if self.search_open {
                                    theme::BRAND
                                } else {
                                    theme::INK
                                },
                                cx,
                                Self::toggle_search,
                            ))
                        }),
                )
                // Drawn at once, even with no height: it may already have the focus.
                .when(self.search_open || search_shown > 0.0, |header| {
                    header.child(
                        div()
                            .h((SEARCH_HEIGHT + SEARCH_MARGIN) * search_shown)
                            .overflow_hidden()
                            .opacity(search_shown)
                            .child(self.search_box().mt(SEARCH_MARGIN)),
                    )
                }),
        }
    }

    fn name_of(&self, place: &Place, cx: &App) -> SharedString {
        match place {
            Place::Root => tr!("library").into(),
            Place::Recent => tr!("recent").into(),
            Place::Devices => tr!("stream").into(),
            Place::Folder(Address::Device(server)) => {
                self.sharing.read(cx).device_name(*server, cx)
            }
            Place::Folder(address) => address.name().into(),
        }
    }

    fn cursor_on(&self, index: usize) -> bool {
        self.cursor == Some(Cursor { index, shown: true })
    }

    /// Common to cards and lines: what a click does.
    fn entry(&self, index: usize, entry: &Entry, cx: &mut Context<Self>) -> Stateful<Div> {
        let is_playing = self.playing.as_ref() == Some(&entry.address);
        let history = &self.state.read(cx).data().history;
        let is_finished = (entry.progress(history)).is_some_and(|progress| progress.is_finished());
        let color = match (is_playing, is_finished) {
            (true, _) => theme::BRAND,
            (false, true) => theme::MUTED,
            (false, false) => theme::INK,
        };
        div()
            .id(("entry", index))
            .cursor_pointer()
            .text_color(rgb(color))
            .on_click(cx.listener(move |library, event, _, cx| {
                library.clicked(index, event, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |library, _, _, cx| {
                    cx.stop_propagation(); // not the menu of the place
                    library.show_entry_menu(index, cx);
                }),
            )
    }

    /// Lines of the list. Those after the last entry are empty.
    fn lines(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let line = |index: usize| {
            let Some(entry) = self.entries.get(index) else {
                return div().w_full().h(LINE).into_any_element();
            };
            let number = (entry.address.local()).and_then(|path| self.selection.number(path));
            self.entry(index, entry, cx)
                .w_full()
                .h(LINE)
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(6.0))
                .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                .when(number.is_some(), |line| line.bg(rgb(theme::SURFACE_300)))
                .when(self.cursor_on(index), |line| {
                    line.bg(rgba(theme::BRAND_DIM))
                })
                .child(match number {
                    Some(number) => badge(number).into_any_element(),
                    None => glyph(kind_icon(entry.kind), theme::MUTED).into_any_element(),
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(entry.name.clone())),
                )
                .into_any_element()
        };
        range.map(line).collect()
    }

    /// Rows of the grid. Those after the last entry are empty.
    fn rows(&mut self, rows: Range<usize>, grid: Grid, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = self.entries.len();
        let first = (rows.start * grid.columns).min(count);
        let visible = first..(rows.end * grid.columns).min(count);
        self.thumbnails.want(media(&self.entries[visible]));
        let sharing = self.sharing.clone();
        super::make_thumbnails(self, |library| &mut library.thumbnails, Some(&sharing), cx);

        let mut card = |index: usize| {
            let entry = self.entries.get(index)?;
            let path = entry.address.local();
            let number = path.and_then(|path| self.selection.number(path));
            let history = &self.state.read(cx).data().history;
            let done = entry.progress(history).map(|progress| progress.done());
            let card = self
                .entry(index, entry, cx)
                .group("card")
                .flex_none()
                .w(grid.card)
                .child(
                    Card::new(entry.kind, entry.name.clone().into(), grid.card)
                        .image(self.thumbnails.image(&entry.address))
                        .done(done)
                        .selected(number.into())
                        .outlined(self.cursor_on(index))
                        .hover_group("card"),
                );
            Some(card)
        };
        rows.map(|row| {
            let first = row * grid.columns;
            div()
                .w_full()
                .h(row_height(grid))
                .flex()
                .gap(GAP)
                .children((first..first + grid.columns).filter_map(&mut card))
                .into_any_element()
        })
        .collect()
    }

    fn entries(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let count = self.entries.len();
        // Lets the user scroll the last entries out of the video's way.
        let covered = if self.display == Display::Full && self.playing.is_some() {
            view::MINI_HEIGHT
        } else {
            Pixels::ZERO
        };
        let list = match self.arrangement(cx) {
            Arrangement::List => {
                self.columns.set(1);
                uniform_list(
                    "lines",
                    count + (covered / LINE).ceil() as usize,
                    cx.processor(|library, range, _, cx| library.lines(range, cx)),
                )
            }
            Arrangement::Grid => {
                let width = match self.display {
                    Display::Panel => PANEL_WIDTH - RAIL_WIDTH - PANEL_MARGIN * 2.0,
                    Display::Full => self.full_width(window) - SIDEBAR_WIDTH - GAP * 2.0,
                };
                let grid = layout::grid(width, CARD_WIDTH, GAP);
                self.columns.set(grid.columns.max(1));
                uniform_list(
                    "rows",
                    count.div_ceil(grid.columns) + (covered / row_height(grid)).ceil() as usize,
                    cx.processor(move |library, range, _, cx| library.rows(range, grid, cx)),
                )
            }
        };
        let list = list.track_scroll(&self.scroll).size_full();
        motion::appear(("entries-appear", self.arrivals), list).into_any_element()
    }
}

/// Stops what runs in the background once nobody waits for it.
#[derive(Default)]
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// How `place` is shown in `display`: the media played lately apart from the
/// folders.
fn arrangement_of<'a>(
    settings: &'a mut LibrarySettings,
    place: &Place,
    display: Display,
) -> &'a mut Arrangement {
    match (place, display) {
        (Place::Recent, Display::Full) => &mut settings.recent.full,
        (Place::Recent, Display::Panel) => &mut settings.recent.panel,
        (Place::Root | Place::Folder(_) | Place::Devices, Display::Full) => {
            &mut settings.folders_full
        }
        (Place::Root | Place::Folder(_) | Place::Devices, Display::Panel) => {
            &mut settings.folders_panel
        }
    }
}

/// Where the cursor goes from `from` among `count` entries, in rows of `columns`:
/// it stays at the ends. `None` without any entry.
fn moved(from: Option<usize>, by: Move, count: usize, columns: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let Some(from) = from.filter(|from| *from <= last) else {
        return Some(match by {
            Move::Previous | Move::PreviousAround => last,
            Move::Next | Move::NextAround | Move::Up | Move::Down => 0,
        });
    };
    Some(match by {
        Move::Next => (from + 1).min(last),
        Move::Previous => from.saturating_sub(1),
        Move::NextAround if from == last => 0,
        Move::NextAround => from + 1,
        Move::PreviousAround => from.checked_sub(1).unwrap_or(last),
        Move::Up => from.checked_sub(columns).unwrap_or(from),
        // Into the last row, even if it is shorter.
        Move::Down if from / columns < last / columns => (from + columns).min(last),
        Move::Down => from,
    })
}

fn row_height(grid: Grid) -> Pixels {
    card::picture_height(grid.card) + card::NAME_HEIGHT + GAP
}

/// The media of this machine among `entries`, without the folders.
/// The media of this machine among `entries`.
fn local_media(entries: &[Entry]) -> impl DoubleEndedIterator<Item = &Path> {
    media(entries).filter_map(Address::local)
}

/// The media among `entries`, wherever they are.
fn media(entries: &[Entry]) -> impl DoubleEndedIterator<Item = &Address> {
    (entries.iter())
        .filter(|entry| !entry.kind.is_folder())
        .map(|entry| &entry.address)
}

/// What plays `media`, now or later, wherever they are.
fn play_items(media: &[Address]) -> Vec<Item> {
    let media = media.to_vec();
    vec![
        Item::new(tr!("play"), Command::Play(media.clone())).icon(icon!("playback-two-tone")),
        Item::new(tr!("play-next"), Command::PlayNext(media.clone())).icon(icon!("next-two-tone")),
        Item::new(tr!("add-to-queue"), Command::Enqueue(media)).icon(icon!("queue-two-tone")),
    ]
}

fn forget_item(media: Vec<Address>) -> Item {
    Item::new(tr!("remove-from-recent"), Command::Forget(media)).icon(icon!("remove"))
}

fn reveal_item(path: PathBuf) -> Item {
    Item::new(tr!("show-in-explorer"), Command::Reveal(path)).icon(icon!("arrow-right-two-tone"))
}

/// An icon, then its name as the sections go from narrow to wide.
fn section(expanded: f32, icon: &'static [u8], color: u32, name: impl IntoElement) -> Div {
    div()
        .flex_none()
        .h(px(28.0))
        .flex()
        .items_center()
        .gap_3()
        .rounded(px(6.0))
        .overflow_hidden()
        // Centered in the narrow one.
        .pl(Pixels::interpolate(px(2.0), px(8.0), expanded))
        .child(glyph(icon, color))
        .when(expanded > 0.0, |section| {
            section.child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .opacity(expanded)
                    .child(name),
            )
        })
}

impl Render for Library {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let found_nothing = !self.query(cx).is_empty();
        let note = match (&self.message, &self.place) {
            (Some(message), _) => Some((message.clone(), theme::DANGER)),
            (None, Place::Folder(address)) if self.reading.is_some() => (address.server())
                .and_then(|server| self.sharing.read(cx).link_note(server, cx))
                .map(|note| (note, theme::MUTED)),
            (None, _) if self.reading.is_some() || !self.entries.is_empty() => None,
            (None, _) if found_nothing => Some((tr!("nothing-found").into(), theme::MUTED)),
            (None, Place::Root) => Some((tr!("library-empty").into(), theme::MUTED)),
            (None, Place::Recent) => Some((tr!("recent-empty").into(), theme::MUTED)),
            (None, Place::Folder(_)) => Some((tr!("folder-empty").into(), theme::MUTED)),
            (None, Place::Devices) => Some((tr!("devices-empty").into(), theme::MUTED)),
        };
        let navigate = |direction| MouseButton::Navigate(direction);
        let sections = match self.display {
            Display::Panel => RAIL_WIDTH,
            Display::Full => SIDEBAR_WIDTH,
        };
        div()
            .size_full()
            .flex()
            .bg(rgb(theme::SURFACE_200))
            .text_color(rgb(theme::INK))
            .text_sm()
            .overflow_hidden()
            // The side buttons of a mouse, as in a file manager.
            .on_mouse_down(
                navigate(NavigationDirection::Back),
                cx.listener(|library, _, _, cx| library.back(cx)),
            )
            .on_mouse_down(
                navigate(NavigationDirection::Forward),
                cx.listener(|library, _, _, cx| library.forward(cx)),
            )
            .relative()
            .child(self.sections(window, cx))
            .child(
                div()
                    // At its final place and width while the sections grow or shrink
                    // beside it, under it: it is never cut.
                    .absolute()
                    .top_0()
                    .left(sections)
                    .w(self.width(window) - sections)
                    .h_full()
                    .rounded(theme::CORNER)
                    .bg(rgb(theme::SURFACE_100))
                    .child(motion::appear(
                        ("display", self.display as usize),
                        div()
                            .size_full()
                            .flex()
                            .flex_col()
                            .map(|content| match self.display {
                                Display::Panel => content.px(PANEL_MARGIN),
                                Display::Full => content.px(GAP),
                            })
                            .child(self.header(window, cx))
                            .when_some(note, |content, (note, color)| {
                                content.child(
                                    div().flex_none().py_3().text_color(rgb(color)).child(note),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .pt(match self.display {
                                        Display::Panel => px(8.0),
                                        Display::Full => GAP,
                                    })
                                    // Around the entries, the menu of the place.
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(|library, _, _, cx| {
                                            library.show_place_menu(cx);
                                        }),
                                    )
                                    .child(self.entries(window, cx)),
                            ),
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_moves_in_the_grid_and_stops_at_its_ends() {
        // 3 columns, 8 entries: the last row has 2.
        let at = |from, by| moved(Some(from), by, 8, 3);
        assert_eq!(moved(None, Move::Next, 8, 3), Some(0));
        assert_eq!(
            moved(None, Move::Previous, 8, 3),
            Some(7),
            "Shift+Tab from the end"
        );
        assert_eq!(moved(None, Move::Next, 0, 3), None);
        assert_eq!(at(7, Move::Next), Some(7));
        assert_eq!(at(0, Move::Previous), Some(0));
        assert_eq!(at(1, Move::Up), Some(1), "first row");
        assert_eq!(at(4, Move::Up), Some(1));
        assert_eq!(at(4, Move::Down), Some(7));
        assert_eq!(at(5, Move::Down), Some(7), "into the shorter last row");
        assert_eq!(at(6, Move::Down), Some(6), "last row");
        assert_eq!(moved(Some(9), Move::Next, 8, 3), Some(0), "entries changed");
        // Tab goes around.
        assert_eq!(at(7, Move::NextAround), Some(0));
        assert_eq!(at(0, Move::PreviousAround), Some(7));
        assert_eq!(at(3, Move::NextAround), Some(4));
        assert_eq!(moved(None, Move::PreviousAround, 8, 3), Some(7));
    }
}
