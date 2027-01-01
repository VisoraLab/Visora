//! The library, shown at launch, with a page for each destination of the drawer. The
//! home page has the media played lately as cards, then the devices added, if any, and
//! the folders the user added, as lines; the library has only the folders, and the history every
//! media played, as lines. A folder shows what it holds, as lines too, under the path
//! that leads to it. A finger held on an entry shows what can be done to it, such as
//! adding it to the library or the queue, or selecting others with it. A menu in the
//! top right corner adds a folder or opens the settings. Stream lists the devices
//! added, whose folders open as those of the phone do. The menu of every page also
//! shares the library of the phone.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use common::history::Progress;
use common::settings::Settings;
use common::state::State;
use gpui::{
    AppContext as _, ClickEvent, Context, Div, Entity, EventEmitter, IntoElement, Pixels, Point,
    Render, ScrollHandle, SharedString, Stateful, Task, Window, div, prelude::*, px, rgb,
};
use i18n::tr;
use log::error;
use ui::command::Command;
use ui::controls::{self, CONFIRM_WITHIN, glyph};
use ui::icons::icon;
use ui::layout;
use ui::library::card::{self, Card, Selected, kind_icon};
use ui::library::listing::{self, Entry, Kind};
use ui::library::source::{self, Source};
use ui::library::{self, Address, RemotePath, Thumbnails, selection::Selection};
use ui::menu::Item;
use ui::motion::{self, Presence};
use ui::sharing::Sharing;
use ui::store::{self, Store};
use ui::update::{Status, Updater};

use crate::drawer::Destination;
use crate::java::{self, Picked};
use crate::size;
use crate::touch::long_press_area;

/// The media played lately shown on the home page, at most.
const RECENT_SHOWN: usize = 12;
/// The smallest card, and the space between cards.
const CARD_WIDTH: Pixels = px(150.0);
const GAP: Pixels = px(12.0);
/// The width of the picture of a line.
const LINE_PICTURE: Pixels = px(96.0);
/// Beside the cards.
const MARGIN: Pixels = px(16.0);

/// What the user asks of the library.
pub enum LibraryEvent {
    /// Plays this media, of the phone or of another device.
    Play(Address),
    /// Asks for the id of a device, to read its library.
    AddDevice,
    /// The page that shares the library of the phone.
    OpenSharing,
    OpenSettings,
    OpenDrawer,
    /// What the update found changes, and its button to install it.
    ShowUpdate,
    /// Shows these commands there.
    Menu {
        items: Vec<Item>,
        at: Point<Pixels>,
    },
}

/// A part of the screen with cards, which names their ids.
#[derive(Debug, Clone, Copy)]
enum Section {
    Recent,
    /// The devices whose library is read, on the home page.
    Devices,
    /// The folders of the user, what a folder holds, or the history.
    Entries,
}

impl Section {
    fn id(self) -> &'static str {
        match self {
            Self::Recent => "recent",
            Self::Devices => "devices",
            Self::Entries => "entries",
        }
    }
}

pub struct LibraryView {
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
    /// The devices, and the connections to them.
    sharing: Entity<Sharing>,
    /// The page of the drawer the user browses from.
    destination: Destination,
    /// `None` for the page of `destination`. A folder of the phone, or a device or one
    /// of its folders.
    folder: Option<Address>,
    /// Where the user was before, to go back to: `None` for the page of `destination`.
    previous: Vec<Option<Address>>,
    /// Shows the end of the path of `folder`.
    crumbs_scroll: ScrollHandle,
    /// What `folder` holds, sorted.
    entries: Vec<Entry>,
    reading: Option<Task<()>>,
    /// Why `folder` cannot be read.
    error: Option<SharedString>,
    /// The media played that are still there, the last one first: the home page shows
    /// the first ones.
    history: Vec<Entry>,
    /// What it was read from: it is read again only when it changes.
    history_sources: Vec<Address>,
    reading_home: Option<Task<()>>,
    /// The app may read the media of the shared storage.
    can_read: bool,
    /// The question asked to the user: the permission, or the folder to add.
    asking: Option<Task<()>>,
    menu_open: bool,
    /// How much of the menu is drawn, also while it closes.
    menu_shown: Presence,
    /// The item of the menu that forgets all that was played was tapped once: waits for
    /// the second tap for a while.
    confirming_clear: Option<Task<()>>,
    thumbnails: Thumbnails,
    /// While it has cards, a tap selects instead of opening.
    selection: Selection,
    /// The entry whose menu is open, alone.
    held: Option<Address>,
    /// Reads the folders added to the queue.
    enqueuing: Option<Task<()>>,
    /// The bottom of the screen is left to the minimized player.
    mini_below: bool,
    /// Of what scrolls sideways, which takes a slide of the finger before the drawer.
    recent_scroll: ScrollHandle,
    /// Announced at the top of the home page.
    updater: Option<Entity<Updater>>,
}

impl LibraryView {
    pub fn new(
        state: Entity<Store<State>>,
        settings: Entity<Store<Settings>>,
        sharing: Entity<Sharing>,
        cx: &mut Context<Self>,
    ) -> Self {
        // The progress of the media, what was played and the folders.
        cx.observe(&state, |view, _, cx| {
            view.read_home(cx);
            cx.notify();
        })
        .detach();
        // The devices, their names, and how the connection to them goes.
        cx.observe(&sharing, |_, _, cx| cx.notify()).detach();
        let mut view = Self {
            state,
            settings,
            sharing,
            destination: Destination::Home,
            folder: None,
            previous: Vec::new(),
            crumbs_scroll: ScrollHandle::new(),
            entries: Vec::new(),
            reading: None,
            error: None,
            history: Vec::new(),
            history_sources: Vec::new(),
            reading_home: None,
            can_read: java::can_read_media(),
            asking: None,
            menu_open: false,
            menu_shown: Presence::new(false),
            confirming_clear: None,
            thumbnails: Thumbnails::default(),
            selection: Selection::default(),
            held: None,
            enqueuing: None,
            mini_below: false,
            recent_scroll: ScrollHandle::new(),
            updater: None,
        };
        view.read_home(cx);
        view
    }

    /// Announces the updates that `updater` finds.
    pub fn follow_updates(&mut self, updater: Entity<Updater>, cx: &mut Context<Self>) {
        cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        self.updater = Some(updater);
        cx.notify();
    }

    /// The card at the top of the home page that tells of an update, if there is one.
    /// Its download is not told: it goes on in the background, or in its popup,
    /// which also tells why it failed.
    fn update_banner(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let updater = self.updater.as_ref()?.read(cx);
        let update = updater.announced(cx)?;
        let name = ui::app_info::NAME;
        let version = update.version.to_string();
        let failed = matches!(updater.status(), Status::InstallFailed { .. });
        let (text, action): (SharedString, _) = match updater.status() {
            Status::Downloading { .. } => return None,
            Status::Installing { .. } => (
                tr!("update-banner-installing", name = name, version = version).into(),
                None,
            ),
            Status::Ready { .. } => (
                tr!("update-banner-ready", name = name, version = version).into(),
                Some(tr!("update-whats-new")),
            ),
            Status::InstallFailed { .. } => (
                tr!("update-banner-failed", name = name, version = version).into(),
                Some(tr!("update-try-again")),
            ),
            Status::Available(_)
            | Status::DownloadFailed { .. }
            | Status::Unknown
            | Status::Checking
            | Status::UpToDate
            | Status::CheckFailed(_) => (
                tr!("update-banner-available", name = name, version = version).into(),
                Some(tr!("update-whats-new")),
            ),
        };
        let banner = div()
            .id("update")
            .mx_4()
            .my_2()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .rounded(px(12.0))
            .bg(rgb(theme::SURFACE_200))
            .active(|style| style.bg(rgb(theme::SURFACE_300)))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(LibraryEvent::ShowUpdate)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(text))
                    // Puts the update off, as Later does in its popup.
                    .when(failed, |row| {
                        row.child(
                            icon_button("update-close", icon!("close"), cx, |view, cx| {
                                // Not the click of the banner, which opens the popup.
                                cx.stop_propagation();
                                if let Some(updater) = &view.updater {
                                    updater.update(cx, Updater::skip);
                                }
                            })
                            // Its icon in line with the text, not its touch area.
                            .my(-px(14.0))
                            .mr(-px(14.0)),
                        )
                    }),
            )
            .when_some(action, |banner, action| {
                banner.child(
                    div()
                        .self_start()
                        .px_5()
                        .py_3()
                        .rounded_full()
                        .bg(rgb(theme::BRAND))
                        .text_color(rgb(theme::ON_BRAND))
                        .child(action),
                )
            });
        Some(banner)
    }

    pub fn set_mini_below(&mut self, mini_below: bool, cx: &mut Context<Self>) {
        if self.mini_below != mini_below {
            self.mini_below = mini_below;
            cx.notify();
        }
    }

    pub fn destination(&self) -> Destination {
        self.destination
    }

    /// Shows the page of `destination`, from which the user browses again.
    pub fn show(&mut self, destination: Destination, cx: &mut Context<Self>) {
        self.destination = destination;
        self.previous.clear();
        self.go(None, cx);
    }

    /// Whether a finger sliding toward the right from `at` may open the drawer: not
    /// over a menu, nor over what can still scroll that way.
    pub fn lets_slide(&self, at: Point<Pixels>) -> bool {
        if self.menu_open {
            return false;
        }
        let scrolls = match (&self.folder, self.destination) {
            (Some(_), _) => vec![&self.crumbs_scroll],
            (None, Destination::Home) => vec![&self.recent_scroll],
            (None, Destination::Library | Destination::History | Destination::Stream) => Vec::new(),
        };
        !(scrolls.into_iter())
            .any(|scroll| scroll.bounds().contains(&at) && scroll.offset().x < Pixels::ZERO)
    }

    /// Closes the menu or the selection, or goes to the parent folder. `false` on the
    /// page of a destination, where there is nothing to close.
    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.menu_open {
            self.menu_open = false;
            cx.notify();
            return true;
        }
        if !self.selection.is_empty() {
            self.selection.clear();
            cx.notify();
            return true;
        }
        if self.folder.is_none() {
            return false;
        }
        let previous = self.previous.pop().flatten();
        self.go(previous, cx);
        true
    }

    /// Shows at once how far a media of another device was played, which that device
    /// keeps.
    pub fn show_progress(
        &mut self,
        media: &Address,
        progress: Option<Progress>,
        cx: &mut Context<Self>,
    ) {
        for entry in (self.entries.iter_mut()).filter(|entry| entry.address == *media) {
            entry.tell(progress);
            cx.notify();
        }
    }

    /// Shows what `folder` holds, and remembers where the user was to go back there.
    pub fn open(&mut self, folder: Address, cx: &mut Context<Self>) {
        if self.folder.as_ref() == Some(&folder) {
            return;
        }
        self.previous.push(self.folder.take());
        self.go(Some(folder), cx);
    }

    /// Shows what `folder` holds, or the page of the destination.
    fn go(&mut self, folder: Option<Address>, cx: &mut Context<Self>) {
        self.selection.clear();
        self.thumbnails.retry();
        self.entries.clear();
        self.error = None;
        if let Some(folder) = &folder {
            let last = self.crumbs(folder, cx).len().saturating_sub(1);
            self.crumbs_scroll.scroll_to_item(last);
        }
        self.folder = folder.clone();
        self.reading = folder.map(|folder| {
            let sort = self.settings.read(cx).data().library.sort;
            let source = match &folder {
                Address::Local(path) => Source::Folder(path.clone()),
                Address::Device(server) | Address::Remote(RemotePath { server, .. }) => {
                    let server = *server;
                    Source::Shared {
                        peer: (self.sharing).update(cx, |sharing, cx| sharing.peer(server, cx)),
                        at: folder.clone(),
                    }
                }
            };
            // Nothing searches: there is nothing to stop.
            let reading = cx.background_spawn(async move {
                source::read(source, "", sort, &AtomicBool::new(false)).await
            });
            cx.spawn(async move |view, cx| {
                let result = reading.await;
                let _ = view.update(cx, |view, cx| {
                    view.reading = None;
                    match result {
                        Ok(entries) => view.entries = entries,
                        Err(message) => view.error = Some(message),
                    }
                    cx.notify();
                });
            })
        });
        cx.notify();
    }

    /// Reads again the media played, if they changed: the files may be gone.
    fn read_home(&mut self, cx: &mut Context<Self>) {
        let sources: Vec<Address> = (self.state.read(cx).data().history.recent().into_iter())
            .cloned()
            .collect();
        if sources == self.history_sources {
            return;
        }
        let reading = cx.background_spawn({
            let recent = sources.clone();
            async move { listing::existing(recent, "", &Default::default()) }
        });
        self.history_sources = sources;
        self.reading_home = Some(cx.spawn(async move |view, cx| {
            let history = reading.await;
            let _ = view.update(cx, |view, cx| {
                view.history = history;
                view.reading_home = None;
                cx.notify();
            });
        }));
    }

    /// Whether the home page shows what was played, and not nothing until it is read.
    pub fn is_home_read(&self) -> bool {
        self.reading_home.is_none()
    }

    /// Asks to read the media of the shared storage, and reads the folder again
    /// once allowed.
    fn ask_permission(&mut self, cx: &mut Context<Self>) {
        let answer = match java::request_media_permission() {
            Ok(answer) => answer,
            Err(e) => {
                error!("cannot ask for the permission: {e:#}");
                return;
            }
        };
        self.asking = Some(cx.spawn(async move |view, cx| {
            let Ok(granted) = answer.recv().await else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                view.asking = None;
                view.can_read = granted;
                view.history_sources = Vec::new();
                view.read_home(cx);
                let folder = view.folder.clone();
                view.go(folder, cx);
            });
        }));
    }

    /// Asks the user for a folder, adds it and shows it.
    pub fn add_folder(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        let answer = match java::pick_folder() {
            Ok(answer) => answer,
            Err(e) => {
                error!("cannot open the folder picker: {e:#}");
                return;
            }
        };
        self.asking = Some(cx.spawn(async move |view, cx| {
            let Ok(answer) = answer.recv().await else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                view.asking = None;
                match answer {
                    Picked::Folder(folder) => {
                        store::update(&view.state, cx, {
                            let folder = folder.clone();
                            move |state| state.folders.add(folder.clone())
                        });
                        if !view.can_read {
                            view.ask_permission(cx);
                        }
                        view.open(Address::Local(folder), cx);
                    }
                    Picked::Nothing => cx.notify(),
                    Picked::Elsewhere => {
                        view.error = Some(tr!("folder-not-in-storage").into());
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    /// Opens the entry, or changes the selection while there is one: only the files of
    /// the phone can be selected.
    fn tapped(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            if let Some(path) = entry.address.local() {
                self.selection.toggle(path);
                cx.notify();
            }
            return;
        }
        match (&entry.address, entry.kind.is_folder()) {
            (address, true) => self.open(address.clone(), cx),
            (media, false) => cx.emit(LibraryEvent::Play(media.clone())),
        }
    }

    /// Shows what can be done to the entry, or selects it too while there is a
    /// selection, which only has files of the phone. Nothing is done to a folder of
    /// another device.
    fn held(&mut self, entry: &Entry, window: &Window, cx: &mut Context<Self>) {
        let at = window.mouse_position();
        match &entry.address {
            Address::Local(path) if !self.selection.is_empty() => {
                if self.selection.number(path).is_none() {
                    self.selection.toggle(path);
                    cx.notify();
                }
                return;
            }
            Address::Device(server) if self.selection.is_empty() => {
                let remove = Item::new(tr!("remove-device"), Command::RemoveDevice(*server));
                let items = vec![remove.icon(icon!("remove"))];
                cx.emit(LibraryEvent::Menu { items, at });
                return;
            }
            Address::Remote(_) if self.selection.is_empty() && !entry.kind.is_folder() => {}
            Address::Device(_) | Address::Remote(_) => return,
            Address::Local(_) => {}
        }
        self.held = Some(entry.address.clone());
        cx.notify();
        let folder = entry.address.local().filter(|_| entry.kind.is_folder());
        let items = self.items(std::slice::from_ref(&entry.address), folder, cx);
        cx.emit(LibraryEvent::Menu { items, at });
    }

    /// To be called when the menu closes: the entry it was about is no longer
    /// marked.
    pub fn menu_closed(&mut self, cx: &mut Context<Self>) {
        if self.held.take().is_some() {
            cx.notify();
        }
    }

    /// How `entry` shows that it was chosen.
    fn selected(&self, entry: &Address) -> Selected {
        let number = (entry.local()).and_then(|path| self.selection.number(path));
        match number {
            Some(number) => Selected::At(number),
            None if self.held.as_ref() == Some(entry) => Selected::Alone,
            None => Selected::No,
        }
    }

    // What is done to the entries.

    /// What can be done to `chosen`: one entry of the phone can also start a selection, and `folder`,
    /// held alone, be added to the library or removed from it.
    fn items(&self, chosen: &[Address], folder: Option<&Path>, cx: &Context<Self>) -> Vec<Item> {
        let all_recent =
            (chosen.iter()).all(|media| self.history.iter().any(|entry| entry.address == *media));
        let mut items = Vec::new();
        if let Some(folder) = folder {
            let library = match self.state.read(cx).data().folders.contains(folder) {
                true => Item::new(
                    tr!("remove-from-library"),
                    Command::RemoveFolder(folder.to_owned()),
                ),
                false => Item::new(
                    tr!("add-to-library"),
                    Command::AddThisFolder(folder.to_owned()),
                ),
            };
            items.push(library.icon(icon!("folder")));
        }
        items.push(
            Item::new(tr!("add-to-queue"), Command::Enqueue(chosen.to_vec())).icon(icon!("queue")),
        );
        if all_recent {
            let forget = Item::new(tr!("remove-from-recent"), Command::Forget(chosen.to_vec()));
            items.push(forget.icon(icon!("remove")));
        }
        if let [Address::Local(path)] = chosen
            && self.selection.is_empty()
        {
            let select = Item::new(tr!("select-more"), Command::SelectMore(path.clone()));
            items.push(select.icon(icon!("check-selected")).separated());
        }
        items
    }

    pub fn select_more(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.selection.clear();
        self.selection.toggle(&path);
        cx.notify();
    }

    /// Adds `folder` to the library. The disk is not touched.
    pub fn add(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        store::update(&self.state, cx, move |state| {
            state.folders.add(folder.clone())
        });
        cx.notify();
    }

    /// Forgets `folder`. The disk is not touched.
    pub fn remove(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let folder = folder.to_owned();
        store::update(&self.state, cx, move |state| state.folders.remove(&folder));
        cx.notify();
    }

    /// Adds the media at the end of the queue, with those of the folders, in that
    /// order.
    pub fn enqueue(&mut self, chosen: Vec<Address>, cx: &mut Context<Self>) {
        self.selection.clear();
        let sort = self.settings.read(cx).data().library.sort;
        let reading = cx.background_spawn(async move {
            (chosen.into_iter())
                .flat_map(|entry| match entry {
                    Address::Local(path) if path.is_dir() => (listing::media_below(&path, sort)
                        .into_iter())
                    .map(Address::Local)
                    .collect(),
                    media => vec![media],
                })
                .collect::<Vec<_>>()
        });
        self.enqueuing = Some(cx.spawn(async move |view, cx| {
            let media = reading.await;
            let _ = view.update(cx, |view, cx| {
                view.enqueuing = None;
                store::update(&view.state, cx, move |state| {
                    media
                        .iter()
                        .for_each(|media| state.queue.add(media.clone()));
                });
            });
        }));
        cx.notify();
    }

    /// Forgets that the media were played, where the user stopped and what was
    /// chosen for them. The files stay.
    pub fn forget(&mut self, media: &[Address], cx: &mut Context<Self>) {
        let media = media.to_vec();
        store::update(&self.state, cx, move |state| {
            media.iter().for_each(|media| state.forget_played(media));
        });
        self.selection.clear();
        cx.notify();
    }

    /// Forgets how far all media were played, and what was chosen for them, once tapped
    /// twice: nothing brings that back.
    fn clear_history(&mut self, cx: &mut Context<Self>) {
        if self.confirming_clear.take().is_some() {
            store::update(&self.state, cx, State::forget_all_played);
            self.selection.clear();
            self.menu_open = false;
        } else {
            self.confirming_clear = Some(cx.spawn(async move |view, cx| {
                cx.background_executor().timer(CONFIRM_WITHIN).await;
                let _ = view.update(cx, |view, cx| {
                    view.confirming_clear = None;
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    // What is shown.

    fn card(
        &self,
        section: Section,
        index: usize,
        entry: &Entry,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let history = &self.state.read(cx).data().history;
        let done = entry.progress(history).map(|progress| progress.done());
        self.pressable(section, index, entry, cx)
            .flex_none()
            .w(width)
            .child(
                Card::new(entry.kind, entry.name.clone().into(), width)
                    .image(self.thumbnails.image(&entry.address))
                    .done(done)
                    .selected(self.selected(&entry.address)),
            )
            .child(self.hold_area(entry, cx))
    }

    /// An entry as a line, with what it is under its name, if anything.
    fn line(
        &self,
        section: Section,
        index: usize,
        entry: &Entry,
        detail: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.selected(&entry.address);
        let history = &self.state.read(cx).data().history;
        let done = entry.progress(history).map(|progress| progress.done());
        let picture = match self.thumbnails.image(&entry.address) {
            Some(image) => card::picture(image, entry.kind).into_any_element(),
            None => {
                let color = match entry.kind {
                    Kind::Folder | Kind::Device => theme::BRAND,
                    Kind::Media(_) => theme::MUTED,
                };
                (glyph(kind_icon(entry.kind), color).size(size::ICON)).into_any_element()
            }
        };
        self.pressable(section, index, entry, cx)
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .when(selected != Selected::No, |line| {
                line.bg(rgb(theme::SURFACE_300))
            })
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(LINE_PICTURE)
                    .h(card::picture_height(LINE_PICTURE))
                    .rounded(px(6.0))
                    .overflow_hidden()
                    .bg(rgb(theme::SURFACE_200))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(picture)
                    .when_some(done, |area, done| {
                        let bar = controls::progress(Some(done)).h(px(3.0));
                        area.child(bar.absolute().bottom_0().left_0())
                    })
                    .when(selected != Selected::No, |area| {
                        area.child(card::selection_mark(selected).rounded(px(6.0)))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .line_clamp(2)
                            .child(SharedString::from(entry.name.clone())),
                    )
                    .when_some(detail, |text, detail| {
                        text.child(
                            div()
                                .truncate()
                                .text_sm()
                                .text_color(rgb(theme::MUTED))
                                .child(detail),
                        )
                    }),
            )
            .child(self.hold_area(entry, cx))
    }

    /// What a tap on an entry does, and how it shows under the finger.
    fn pressable(
        &self,
        section: Section,
        index: usize,
        entry: &Entry,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tapped = entry.clone();
        div()
            .id((section.id(), index))
            .relative()
            .rounded(px(8.0))
            .active(|style| style.bg(rgb(theme::SURFACE_300)))
            .on_click(cx.listener(move |view, _, _, cx| view.tapped(&tapped, cx)))
    }

    /// Over the whole entry, last: a finger held there selects it.
    fn hold_area(&self, entry: &Entry, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let entry = entry.clone();
        long_press_area(move |window, cx| {
            let _ = view.update(cx, |view, cx| view.held(&entry, window, cx));
        })
        .absolute()
        .inset_0()
    }

    /// Lines one above the other. Out of a folder, they say where each entry is: the
    /// folder itself, or the one that holds the media, or the device that shares it.
    /// A device says how the connection to it goes.
    fn list(&self, section: Section, entries: &[Entry], cx: &mut Context<Self>) -> Div {
        let in_folder = self.folder.is_some();
        let lines = (entries.iter().enumerate()).map(|(index, entry)| {
            let path = entry.address.local();
            let place = match entry.kind.is_folder() {
                true => path,
                false => path.and_then(Path::parent),
            };
            let detail = match &entry.address {
                Address::Device(server) => self.sharing.read(cx).link_note(*server, cx),
                Address::Local(_) => place
                    .filter(|_| !in_folder)
                    .map(|place| shown_path(place).into()),
                Address::Remote(media) => {
                    (!in_folder).then(|| self.sharing.read(cx).device_name(media.server, cx))
                }
            };
            self.line(section, index, entry, detail, cx)
        });
        div()
            .px(MARGIN - px(12.0))
            .flex()
            .flex_col()
            .children(lines)
    }

    /// Cards side by side, that scroll sideways.
    fn row(
        &self,
        section: Section,
        title: String,
        entries: &[Entry],
        scroll: &ScrollHandle,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> Div {
        let cards = (entries.iter().enumerate())
            .map(|(index, entry)| self.card(section, index, entry, width, cx));
        div().child(section_title(title)).child(
            div()
                .id((section.id(), usize::MAX))
                .overflow_x_scroll()
                .track_scroll(scroll)
                .restrict_scroll_to_axis()
                .flex()
                .gap(GAP)
                .px(MARGIN)
                .children(cards),
        )
    }

    /// The menu in the top right corner, `shown` from 0 to 1. Once closed, it takes no
    /// tap while it fades away.
    fn menu(&self, shown: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: &'static str, icon: &'static [u8], name: String| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .min_h(size::TOUCH)
                .active(|style| style.bg(rgb(theme::SURFACE_300)))
                .child(glyph(icon, theme::MUTED).size(size::ROW_ICON).flex_none())
                .child(div().flex_1().min_w_0().child(name))
        };
        let menu = div()
            .id("library-menu")
            .occlude()
            .min_w(px(288.0))
            .max_w_full()
            .py_1()
            .rounded(px(12.0))
            .bg(rgb(theme::SURFACE_200))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .map(|menu| match self.destination {
                Destination::Home | Destination::Library => menu.child(
                    item(
                        "add-folder",
                        icon!("new-folder"),
                        tr!("add-folder-to-library"),
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.add_folder(cx))),
                ),
                Destination::Stream => menu.child(
                    item("add-device", icon!("add"), tr!("add-device")).on_click(cx.listener(
                        |view, _, _, cx| {
                            view.menu_open = false;
                            cx.emit(LibraryEvent::AddDevice);
                            cx.notify();
                        },
                    )),
                ),
                Destination::History => menu,
            })
            .when(
                self.destination == Destination::History && !self.history.is_empty(),
                |menu| {
                    let confirming = self.confirming_clear.is_some();
                    let name = match confirming {
                        true => tr!("tap-to-confirm"),
                        false => tr!("remove-all-recents"),
                    };
                    menu.child(
                        item("clear-history", icon!("remove"), name)
                            .when(confirming, |item| item.text_color(rgb(theme::DANGER)))
                            .on_click(cx.listener(|view, _, _, cx| view.clear_history(cx))),
                    )
                },
            )
            .child(
                item(
                    "share-library",
                    icon!("streaming"),
                    tr!("share-this-library"),
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.menu_open = false;
                    cx.emit(LibraryEvent::OpenSharing);
                    cx.notify();
                })),
            )
            .child(
                item("open-settings", icon!("settings"), tr!("settings")).on_click(cx.listener(
                    |view, _, _, cx| {
                        view.menu_open = false;
                        cx.emit(LibraryEvent::OpenSettings);
                        cx.notify();
                    },
                )),
            )
            .when(!self.menu_open, |menu| {
                menu.child(div().absolute().inset_0().occlude())
            });
        div()
            .absolute()
            .top(size::BAR)
            .left(px(8.0))
            .right(px(8.0))
            .flex()
            .justify_end()
            .child(motion::risen(menu, shown))
    }

    /// The title and the menu, or what can be done to the selection.
    fn header(&self, cx: &mut Context<Self>) -> Div {
        let bar = div().flex().items_center().gap_1().h(size::BAR).px_1();
        let count = self.selection.paths().len();
        if count > 0 {
            return bar
                .child(icon_button("unselect", icon!("close"), cx, |view, cx| {
                    view.selection.clear();
                    cx.notify();
                }))
                .child(div().flex_1().truncate().text_xl().child(count.to_string()))
                .child(
                    div()
                        .id("selection-more")
                        .size(size::TOUCH)
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .active(|style| style.bg(rgb(theme::SURFACE_300)))
                        .on_click(cx.listener(|view, event: &ClickEvent, _, cx| {
                            let chosen: Vec<_> = (view.selection.paths().iter())
                                .map(|path| Address::from(path.as_path()))
                                .collect();
                            let items = view.items(&chosen, None, cx);
                            cx.emit(LibraryEvent::Menu {
                                items,
                                at: event.position(),
                            });
                        }))
                        .child(glyph(icon!("more"), theme::INK).size(size::ICON)),
                );
        }
        let Some(folder) = &self.folder else {
            let title = match self.destination {
                Destination::Home => ui::app_info::NAME.to_owned(),
                destination => destination.name(),
            };
            return bar
                .child(icon_button("drawer", icon!("menu"), cx, |_, cx| {
                    cx.emit(LibraryEvent::OpenDrawer);
                }))
                .child(div().flex_1().truncate().text_xl().child(title))
                .child(icon_button(
                    "library-more",
                    icon!("more"),
                    cx,
                    |view, cx| {
                        view.menu_open = !view.menu_open;
                        view.confirming_clear = None;
                        cx.notify();
                    },
                ));
        };
        let crumbs = self.crumbs(folder, cx);
        let last = crumbs.len().saturating_sub(1);
        let back = icon_button("back", icon!("arrow-left"), cx, |view, cx| {
            view.back(cx);
        });
        let crumbs = crumbs.into_iter().enumerate().map(|(index, (name, path))| {
            let crumb = div()
                .id(("crumb", index))
                .flex_none()
                .flex()
                .items_center()
                .h(size::TOUCH)
                .px_2()
                .rounded(px(8.0))
                .whitespace_nowrap();
            let crumb = match index == last {
                true => crumb.text_color(rgb(theme::INK)).child(name),
                false => crumb
                    .text_color(rgb(theme::MUTED))
                    .active(|style| style.bg(rgb(theme::SURFACE_300)))
                    .on_click(cx.listener(move |view, _, _, cx| view.open(path.clone(), cx)))
                    .child(name),
            };
            div()
                .flex_none()
                .flex()
                .items_center()
                .when(index > 0, |crumb| {
                    crumb.child(glyph(icon!("chevron-right"), theme::MUTED).size(size::ROW_ICON))
                })
                .child(crumb)
        });
        let crumbs: Vec<_> = crumbs.collect();
        bar.child(back).child(
            div()
                .id("crumbs")
                .flex_1()
                .min_w_0()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .track_scroll(&self.crumbs_scroll)
                .flex()
                .items_center()
                .text_lg()
                .children(crumbs),
        )
    }

    /// The media played lately, on the home page.
    fn recent(&self) -> &[Entry] {
        &self.history[..self.history.len().min(RECENT_SHOWN)]
    }

    /// Only the media shown get a picture.
    fn want_thumbnails(&mut self, cx: &mut Context<Self>) {
        let shown: Vec<&Entry> = match (&self.folder, self.destination) {
            (Some(_), _) => self.entries.iter().collect(),
            (None, Destination::Home) => {
                let recent = &self.history[..self.history.len().min(RECENT_SHOWN)];
                recent.iter().collect()
            }
            (None, Destination::Library | Destination::Stream) => Vec::new(),
            (None, Destination::History) => self.history.iter().collect(),
        };
        let media = (shown.into_iter())
            .filter(|entry| !entry.kind.is_folder())
            .map(|entry| &entry.address);
        self.thumbnails.want(media);
        let sharing = self.sharing.clone();
        library::make_thumbnails(self, |view| &mut view.thumbnails, Some(&sharing), cx);
    }

    /// The folders that lead to `folder`, itself included, with their names: from the
    /// storage of the phone, or else from the root, or from the device.
    fn crumbs(&self, folder: &Address, cx: &gpui::App) -> Vec<(SharedString, Address)> {
        let Address::Local(path) = folder else {
            let mut crumbs: Vec<_> = std::iter::successors(Some(folder.clone()), Address::parent)
                .map(|address| {
                    let name = match &address {
                        Address::Device(server) => self.sharing.read(cx).device_name(*server, cx),
                        Address::Local(_) | Address::Remote(_) => address.name().into(),
                    };
                    (name, address)
                })
                .collect();
            crumbs.reverse();
            return crumbs;
        };
        (local_crumbs(path).into_iter())
            .map(|(name, path)| (name, Address::Local(path)))
            .collect()
    }
}

impl EventEmitter<LibraryEvent> for LibraryView {}

impl Render for LibraryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.want_thumbnails(cx);
        let menu_shown = self.menu_shown.follow(self.menu_open, window, cx);
        let safe = window.insets().safe_area;
        let width = window.viewport_size().width - safe.left - safe.right - MARGIN * 2.0;
        let grid = layout::grid(width, CARD_WIDTH, GAP);
        let at_home = self.folder.is_none() && self.destination == Destination::Home;
        // Once the user added one.
        let devices = match at_home {
            true => self.sharing.read(cx).device_entries(cx),
            false => Vec::new(),
        };
        let folders: Vec<Entry> = match (&self.folder, self.destination) {
            (None, Destination::Home | Destination::Library) => {
                (self.state.read(cx).data().folders.iter())
                    .map(Entry::folder)
                    .collect()
            }
            (None, Destination::Stream) => self.sharing.read(cx).device_entries(cx),
            (Some(_), _) | (None, Destination::History) => Vec::new(),
        };
        let entries = match (&self.folder, self.destination) {
            (Some(_), _) => &self.entries,
            (None, Destination::Home | Destination::Library | Destination::Stream) => &folders,
            (None, Destination::History) => &self.history,
        };
        // Only the folders of the phone need the permission.
        let local = match &self.folder {
            Some(folder) => folder.local().is_some(),
            None => self.destination != Destination::Stream,
        };
        // While the device holds back what it shares.
        let waiting = (self.reading.as_ref())
            .and(self.folder.as_ref())
            .and_then(Address::server)
            .and_then(|server| self.sharing.read(cx).link_note(server, cx));
        let empty = entries.is_empty() && self.reading.is_none();
        let nothing = match (&self.folder, self.destination) {
            (Some(_), _) => tr!("folder-empty"),
            (None, Destination::Home | Destination::Library) => {
                tr!("library-empty-phone")
            }
            (None, Destination::History) => tr!("recent-empty"),
            (None, Destination::Stream) => {
                tr!("devices-empty-phone")
            }
        };
        let note = |text: SharedString, color: u32| {
            div()
                .px_6()
                .py_8()
                .text_center()
                .text_color(rgb(color))
                .child(text)
        };
        let id: SharedString = match &self.folder {
            Some(folder) => format!("entries-{folder:?}").into(),
            None => self.destination.name().into(),
        };
        let banner = at_home.then(|| self.update_banner(cx)).flatten();
        let content = div()
            .id(id)
            .flex_1()
            .overflow_y_scroll()
            .pb(MARGIN)
            .children(banner)
            .when(!self.can_read && local, |content| {
                content.child(
                    div()
                        .mx_4()
                        .my_2()
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .rounded(px(12.0))
                        .bg(rgb(theme::SURFACE_200))
                        .child(tr!("media-permission"))
                        .child(
                            div()
                                .id("allow")
                                .self_start()
                                .px_5()
                                .py_3()
                                .rounded_full()
                                .bg(rgb(theme::BRAND))
                                .text_color(rgb(theme::ON_BRAND))
                                .active(|style| style.bg(rgb(theme::BRAND_STRONG)))
                                .on_click(cx.listener(|view, _, _, cx| view.ask_permission(cx)))
                                .child(tr!("allow-access")),
                        ),
                )
            })
            .when_some(self.error.clone(), |content, error| {
                content.child(note(error, theme::DANGER))
            })
            .when_some(waiting, |content, waiting| {
                content.child(note(waiting, theme::MUTED))
            })
            .when(at_home && !self.history.is_empty(), |content| {
                let row = self.row(
                    Section::Recent,
                    tr!("recent"),
                    self.recent(),
                    &self.recent_scroll,
                    grid.card,
                    cx,
                );
                content.child(row)
            })
            .when(!devices.is_empty(), |content| {
                (content.child(section_title(tr!("stream")))).child(self.list(
                    Section::Devices,
                    &devices,
                    cx,
                ))
            })
            .when(at_home, |content| {
                content.child(section_title(tr!("library")))
            })
            .when(empty && self.error.is_none(), |content| {
                content.child(note(nothing.into(), theme::MUTED))
            })
            .child(self.list(Section::Entries, entries, cx));
        div()
            .id("library")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .pt(safe.top)
            .pl(safe.left)
            .pr(safe.right)
            .when(!self.mini_below, |library| library.pb(safe.bottom))
            .bg(rgb(theme::SURFACE_100))
            .text_color(rgb(theme::INK))
            .child(self.header(cx))
            .child(content)
            .when(self.menu_open, |library| {
                library.child(
                    // A tap beside the menu closes it.
                    div()
                        .id("menu-shade")
                        .occlude()
                        .absolute()
                        .inset_0()
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.menu_open = false;
                            cx.notify();
                        })),
                )
            })
            .when(self.menu_open || menu_shown > 0.0, |library| {
                library.child(self.menu(menu_shown, cx))
            })
    }
}

/// How the user knows `path`: from the storage of the phone.
fn shown_path(path: &Path) -> String {
    match path.strip_prefix(library::SHARED_STORAGE) {
        Ok(inside) => inside.display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

/// The folders that lead to `folder`, itself included, with their names: from the
/// storage of the phone, or else from the root.
fn local_crumbs(folder: &Path) -> Vec<(SharedString, PathBuf)> {
    let start = match folder.starts_with(library::SHARED_STORAGE) {
        true => Path::new(library::SHARED_STORAGE),
        false => Path::new("/"),
    };
    let mut crumbs: Vec<_> = (folder.ancestors())
        .take_while(|path| *path != start && path.starts_with(start))
        .map(|path| (library::name(path), path.to_owned()))
        .collect();
    crumbs.reverse();
    crumbs
}

fn section_title(title: String) -> Div {
    div()
        .px(MARGIN)
        .pt_4()
        .pb_2()
        .text_lg()
        .text_color(rgb(theme::MUTED))
        .child(title)
}

fn icon_button(
    id: &'static str,
    icon: &'static [u8],
    cx: &mut Context<LibraryView>,
    action: impl Fn(&mut LibraryView, &mut Context<LibraryView>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(size::TOUCH)
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(move |view, _, _, cx| action(view, cx)))
        .child(glyph(icon, theme::INK).size(size::ICON))
}
