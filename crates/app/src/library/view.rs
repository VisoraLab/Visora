//! The library: beside the video, or in the whole window.

use std::ops::Range;
use std::path::{Path, PathBuf};

use engine::MediaKind;
use gpui::{
    AnyElement, AppContext as _, Context, Div, EventEmitter, InteractiveElement as _, IntoElement,
    MouseButton, ObjectFit, ParentElement as _, Pixels, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Task, UniformListScrollHandle,
    Window, div, img, prelude::FluentBuilder as _, px, rgb, uniform_list,
};
use log::warn;

use super::folders::Folders;
use super::listing::{self, Entry, Kind};
use super::thumbnails::{self, Thumbnails};
use crate::controls::{button, glyph, unavailable};
use crate::dialog::{self, Wanted};
use crate::icons::icon;
use crate::layout::{self, Grid};
use crate::shell::Command;
use crate::state::StateFile;
use crate::{paths, theme, view};

/// Width of [`Display::Panel`].
pub const PANEL_WIDTH: Pixels = px(320.0);
/// Width of the sections, with only their icons and with their names.
const RAIL_WIDTH: Pixels = px(40.0);
const SIDEBAR_WIDTH: Pixels = px(160.0);
/// The smallest card of the grid, and the space around cards.
const CARD_WIDTH: Pixels = px(200.0);
const GAP: Pixels = px(16.0);
/// Height of a line of the panel, and of the name of a card.
const LINE: Pixels = px(32.0);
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

/// Where the user is in the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// The list of the folders that were added.
    Root,
    /// Any folder of the disk, even out of the library.
    Folder(PathBuf),
}

impl Place {
    fn name(&self) -> SharedString {
        match self {
            Self::Root => "Videos".into(),
            Self::Folder(path) => super::name(path),
        }
    }
}

pub enum LibraryEvent {
    /// The user chose a file.
    Play(PathBuf),
    /// The user wants [`Display::Full`].
    Expand,
    /// Show these commands under the mouse.
    Menu(Vec<(&'static str, Command)>),
}

pub struct Library {
    state: StateFile,
    display: Display,
    place: Place,
    /// Places to go back to, and forward: the next one is the last.
    back: Vec<Place>,
    forward: Vec<Place>,
    entries: Vec<Entry>,
    /// Reads the current place. Going elsewhere cancels it.
    reading: Option<Task<()>>,
    /// An error to show, until the next move.
    message: Option<SharedString>,
    /// The media of the player.
    playing: Option<PathBuf>,
    scroll: UniformListScrollHandle,
    thumbnails: Thumbnails,
}

impl EventEmitter<LibraryEvent> for Library {}

impl Library {
    pub fn new(state: StateFile, cx: &mut Context<Self>) -> Self {
        let mut library = Self {
            state,
            display: Display::Full,
            place: Place::Root,
            back: Vec::new(),
            forward: Vec::new(),
            entries: Vec::new(),
            reading: None,
            message: None,
            playing: None,
            scroll: UniformListScrollHandle::default(),
            thumbnails: Thumbnails::default(),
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

    pub fn set_playing(&mut self, media: Option<PathBuf>, cx: &mut Context<Self>) {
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
        }
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        if let Some(place) = self.back.pop() {
            self.forward.push(self.place.clone());
            self.move_to(place, cx);
        }
    }

    fn forward(&mut self, cx: &mut Context<Self>) {
        if let Some(place) = self.forward.pop() {
            self.back.push(self.place.clone());
            self.move_to(place, cx);
        }
    }

    fn move_to(&mut self, place: Place, cx: &mut Context<Self>) {
        self.place = place;
        self.entries.clear();
        self.message = None;
        self.scroll = UniformListScrollHandle::default();
        self.refresh(cx);
    }

    /// Reads the current place again. What it held stays visible meanwhile.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.thumbnails.retry();
        self.reading = match &self.place {
            Place::Root => {
                self.entries = self
                    .state
                    .data()
                    .folders
                    .iter()
                    .map(Entry::folder)
                    .collect();
                None
            }
            Place::Folder(path) => {
                let path = path.clone();
                let entries = cx.background_spawn(async move {
                    listing::read(&path)
                        .inspect_err(|e| warn!("cannot read {}: {e}", path.display()))
                });
                Some(cx.spawn(async move |library, cx| {
                    let result = entries.await;
                    let _ = library.update(cx, |library, cx| {
                        library.reading = None;
                        match result {
                            Ok(entries) => {
                                library.entries = entries;
                                library.message = None;
                            }
                            Err(e) => {
                                library.entries.clear();
                                library.message =
                                    Some(format!("Cannot read the folder: {e}").into());
                            }
                        }
                        cx.notify();
                    });
                }))
            }
        };
        cx.notify();
    }

    /// Makes the pictures that are visible, a few at a time.
    fn make_thumbnails(&mut self, cx: &mut Context<Self>) {
        while let Some(path) = self.thumbnails.start() {
            let image = cx.background_spawn({
                let path = path.clone();
                async move { thumbnails::load(&path, &paths::cache().join("thumbnails")) }
            });
            cx.spawn(async move |library, cx| {
                let image = image.await;
                let _ = library.update(cx, |library, cx| {
                    for old in library.thumbnails.finish(path, image) {
                        cx.drop_image(old, None);
                    }
                    library.make_thumbnails(cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    // The folders of the user.

    /// Lets the user choose a folder to add.
    pub fn ask_folder(&mut self, cx: &mut Context<Self>) {
        let choice = dialog::ask(Wanted::Folder, cx);
        cx.spawn(async move |library, cx| {
            let result = choice.await;
            let _ = library.update(cx, |library, cx| match result {
                Ok(Some(path)) => {
                    library.add(path, cx);
                    library.go(Place::Root, cx); // where it is listed
                }
                Ok(None) => {}
                Err(message) => library.show_error(message, cx),
            });
        })
        .detach();
    }

    pub fn add(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.change_folders(|folders| folders.add(folder), cx);
    }

    /// Forgets a folder. The disk is not touched.
    pub fn remove(&mut self, folder: &Path, cx: &mut Context<Self>) {
        self.change_folders(|folders| folders.remove(folder), cx);
    }

    fn change_folders(&mut self, change: impl FnOnce(&mut Folders), cx: &mut Context<Self>) {
        let saved = (self.state).update_with_err(|state| change(&mut state.folders));
        if self.place == Place::Root {
            self.refresh(cx);
        }
        if let Err(e) = saved {
            warn!("cannot save the state: {e:#}");
            self.show_error(format!("Cannot save the library: {e:#}").into(), cx);
        }
        cx.notify();
    }

    // Events.

    fn clicked(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        match entry.kind {
            Kind::Folder => self.go(Place::Folder(entry.path.clone()), cx),
            Kind::Media(_) => cx.emit(LibraryEvent::Play(entry.path.clone())),
        }
    }

    /// Adds a folder to the library, or removes it.
    fn toggle_command(&self, folder: &Path) -> (&'static str, Command) {
        let path = folder.to_owned();
        if self.state.data().folders.contains(folder) {
            ("Remove from Library", Command::RemoveFolder(path))
        } else {
            ("Add to Library", Command::AddThisFolder(path))
        }
    }

    fn show_entry_menu(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(entry) = self.entries.get(index)
            && entry.kind == Kind::Folder
        {
            cx.emit(LibraryEvent::Menu(vec![self.toggle_command(&entry.path)]));
        }
    }

    fn show_place_menu(&mut self, cx: &mut Context<Self>) {
        let mut items = vec![("Refresh", Command::Refresh)];
        if let Place::Folder(path) = &self.place {
            if let Some(parent) = path.parent() {
                let parent = Place::Folder(parent.to_owned());
                items.push(("Parent Folder", Command::Browse(parent)));
            }
            items.push(self.toggle_command(path));
        }
        cx.emit(LibraryEvent::Menu(items));
    }

    // Elements.

    /// The parts of the library, most of which do not exist yet.
    fn sections(&self, cx: &mut Context<Self>) -> Div {
        let display = self.display;
        let none_yet = |icon, name| section(display, icon, theme::MUTED, name).opacity(0.5);
        let videos = section(display, icon!("videos-active"), theme::BRAND, "Videos")
            .id("videos")
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_300)))
            .on_click(cx.listener(|library, _, _, cx| library.go(Place::Root, cx)));
        let add = section(display, icon!("add"), theme::INK, "Add folder")
            .id("add-section")
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_300)))
            .on_click(cx.listener(|library, _, _, cx| library.ask_folder(cx)));
        div()
            .flex_none()
            .h_full()
            .w(match display {
                Display::Panel => RAIL_WIDTH,
                Display::Full => SIDEBAR_WIDTH,
            })
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .overflow_hidden()
            .child(none_yet(icon!("home"), "Home"))
            .child(videos)
            .child(none_yet(icon!("songs"), "Music"))
            .child(none_yet(icon!("streaming"), "Network"))
            .child(none_yet(icon!("playlist"), "Playlists"))
            .child(none_yet(icon!("recent"), "Recent"))
            .child(add)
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
    fn crumbs(&self) -> Vec<Place> {
        let mut crumbs = vec![];
        match &self.place {
            Place::Root => crumbs.push(Place::Root),
            Place::Folder(path) => {
                let known = self.state.data().folders.trail(path);
                if known.is_some() {
                    crumbs.push(Place::Root);
                }
                let mut trail = known.unwrap_or_else(|| {
                    let mut all: Vec<_> = path.ancestors().collect();
                    all.reverse();
                    all
                });
                trail.drain(..trail.len().saturating_sub(MAX_CRUMBS));
                crumbs.extend(trail.into_iter().map(|path| Place::Folder(path.to_owned())));
            }
        }
        crumbs
    }

    fn breadcrumb(&self, cx: &mut Context<Self>) -> Div {
        let crumbs = self.crumbs();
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
                    .child(place.name());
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
        let text = match self.entries.len() {
            1 => "1 item".into(),
            n => format!("{n} items"),
        };
        div().flex_none().text_xs().child(text)
    }

    fn place_menu(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        button("place-menu", icon!("more"), cx, |library, _, cx| {
            library.show_place_menu(cx);
        })
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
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
                .child(self.history(cx))
                .child(self.breadcrumb(cx))
                .child(self.count())
                .child(unavailable(icon!("sort")))
                .child(unavailable(icon!("grid")))
                .child(unavailable(icon!("search")))
                .child(button("add", icon!("add"), cx, |library, _, cx| {
                    library.ask_folder(cx);
                }))
                .child(self.place_menu(cx)),
            Display::Panel => header
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(self.history(cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(theme::INK))
                                .child(self.place.name()),
                        )
                        .child(self.place_menu(cx))
                        .child(button("expand", icon!("open"), cx, |_, _, cx| {
                            cx.emit(LibraryEvent::Expand);
                        })),
                )
                .child(
                    div()
                        .mt_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(self.count())
                        .child(div().flex_1())
                        .child(unavailable(icon!("sort")))
                        .child(unavailable(icon!("list")))
                        .child(unavailable(icon!("search"))),
                ),
        }
    }

    /// Common to cards and lines: what a click does.
    fn entry(&self, index: usize, entry: &Entry, cx: &mut Context<Self>) -> Stateful<Div> {
        let is_playing = self.playing.as_ref() == Some(&entry.path);
        div()
            .id(("entry", index))
            .cursor_pointer()
            .text_color(rgb(if is_playing { theme::BRAND } else { theme::INK }))
            .on_click(cx.listener(move |library, _, _, cx| library.clicked(index, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |library, _, _, cx| library.show_entry_menu(index, cx)),
            )
    }

    fn lines(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let line = |index| {
            let entry = self.entries.get(index)?;
            let line = self
                .entry(index, entry, cx)
                .w_full()
                .h(LINE)
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(6.0))
                .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                .child(glyph(kind_icon(entry.kind), theme::MUTED))
                .child(div().min_w_0().truncate().child(entry.name.clone()));
            Some(line.into_any_element())
        };
        range.filter_map(line).collect()
    }

    /// Rows of the grid. Those after the last entry are empty.
    fn rows(&mut self, rows: Range<usize>, grid: Grid, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = self.entries.len();
        let first = (rows.start * grid.columns).min(count);
        let visible = first..(rows.end * grid.columns).min(count);
        let media = (self.entries[visible].iter()).filter(|entry| entry.kind != Kind::Folder);
        self.thumbnails
            .want(media.map(|entry| entry.path.as_path()));
        self.make_thumbnails(cx);

        let mut card = |index| {
            let entry = self.entries.get(index)?;
            let card = self
                .entry(index, entry, cx)
                .group("card")
                .flex_none()
                .w(grid.card)
                .child(
                    div()
                        .w_full()
                        .h(picture_height(grid))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(8.0))
                        .bg(rgb(theme::SURFACE_200))
                        .group_hover("card", |style| style.bg(rgb(theme::SURFACE_300)))
                        .child(self.picture(entry)),
                )
                .child(
                    div()
                        .w_full()
                        .h(LINE)
                        .line_height(LINE)
                        .truncate()
                        .child(entry.name.clone()),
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

    /// What a file shows, or an icon.
    fn picture(&self, entry: &Entry) -> AnyElement {
        match self.thumbnails.image(&entry.path) {
            Some(image) => img(image)
                .size_full()
                .rounded(px(8.0))
                .object_fit(match entry.kind {
                    Kind::Media(MediaKind::Audio) => ObjectFit::Contain, // a square cover
                    Kind::Media(MediaKind::Video) | Kind::Folder => ObjectFit::Cover,
                })
                .into_any_element(),
            None => glyph(kind_icon(entry.kind), theme::MUTED)
                .size(px(40.0))
                .into_any_element(),
        }
    }

    fn entries(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match self.display {
            Display::Panel => uniform_list(
                "lines",
                self.entries.len(),
                cx.processor(|library, range, _, cx| library.lines(range, cx)),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element(),
            Display::Full => {
                let width = window.viewport_size().width - SIDEBAR_WIDTH - GAP * 2.0;
                let grid = layout::grid(width, CARD_WIDTH, GAP);
                // Lets the user scroll the last cards out of the video's way.
                let hidden = if self.playing.is_some() {
                    (view::MINI_HEIGHT / row_height(grid)).ceil() as usize
                } else {
                    0
                };
                uniform_list(
                    "rows",
                    self.entries.len().div_ceil(grid.columns) + hidden,
                    cx.processor(move |library, range, _, cx| library.rows(range, grid, cx)),
                )
                .track_scroll(&self.scroll)
                .size_full()
                .into_any_element()
            }
        }
    }
}

fn picture_height(grid: Grid) -> Pixels {
    grid.card * (9.0 / 16.0)
}

fn row_height(grid: Grid) -> Pixels {
    picture_height(grid) + LINE + GAP
}

fn kind_icon(kind: Kind) -> &'static [u8] {
    match kind {
        Kind::Folder => icon!("folder"),
        Kind::Media(MediaKind::Video) => icon!("video"),
        Kind::Media(MediaKind::Audio) => icon!("music"),
    }
}

fn section(display: Display, icon: &'static [u8], color: u32, name: &'static str) -> Div {
    div()
        .flex_none()
        .h(px(28.0))
        .flex()
        .items_center()
        .gap_3()
        .rounded(px(6.0))
        .map(|section| match display {
            Display::Panel => section.justify_center().child(glyph(icon, color)),
            Display::Full => section.px_2().child(glyph(icon, color)).child(name),
        })
}

impl Render for Library {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let note = match (&self.message, &self.place) {
            (Some(message), _) => Some((message.clone(), theme::DANGER)),
            (None, _) if self.reading.is_some() || !self.entries.is_empty() => None,
            (None, Place::Root) => Some(("Add a folder to see it here".into(), theme::MUTED)),
            (None, Place::Folder(_)) => Some(("Nothing to play here".into(), theme::MUTED)),
        };
        div()
            .size_full()
            .flex()
            .bg(rgb(theme::SURFACE_200))
            .text_color(rgb(theme::INK))
            .text_sm()
            .child(self.sections(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .bg(rgb(theme::SURFACE_100))
                    .map(|content| match self.display {
                        Display::Panel => content.px_2(),
                        Display::Full => content.px(GAP),
                    })
                    .child(self.header(cx))
                    .when_some(note, |content, (note, color)| {
                        content.child(div().flex_none().py_3().text_color(rgb(color)).child(note))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .pt(match self.display {
                                Display::Panel => px(8.0),
                                Display::Full => GAP,
                            })
                            .child(self.entries(window, cx)),
                    ),
            )
    }
}
