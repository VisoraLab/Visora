//! The panel and its tabs.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use common::lists::queue::Entry;
use common::settings::{Repeat, Settings};
use common::state::State;
use engine::Chapter;
use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Div, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, Render,
    ScrollStrategy, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, rgb,
    uniform_list,
};
use log::debug;
use ui::controls::{self, button, colored_button, glyph, unavailable};
use ui::dialog::{self, Wanted};
use ui::icons::icon;
use ui::store::{self, Store};
use ui::{layout, motion};

use super::Bookmarks;
use crate::library;

pub const PANEL_WIDTH: Pixels = px(320.0);
/// Height of a line.
const LINE: Pixels = px(32.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Queue,
    Bookmarks,
    Chapters,
}

impl Tab {
    fn name(self) -> &'static str {
        match self {
            Self::Queue => "Queue",
            Self::Bookmarks => "Bookmarks",
            Self::Chapters => "Chapters",
        }
    }

    fn icon(self) -> &'static [u8] {
        match self {
            Self::Queue => icon!("queue"),
            Self::Bookmarks => icon!("bookmarks"),
            Self::Chapters => icon!("chapters"),
        }
    }
}

pub enum ListsEvent {
    /// The user chose an entry of the queue.
    Play(PathBuf),
    /// Go there in the media, in seconds.
    Seek(f64),
    /// Mark where playback is: [`Lists::add_bookmark`] must follow.
    AddBookmark,
    /// A message to show.
    Error(SharedString),
}

/// What was read of a file of the queue.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Probe {
    /// In seconds, if the file says it.
    Duration(Option<f64>),
    /// Deleted, or on a disk that is not there.
    Missing,
}

impl Probe {
    /// Blocks.
    fn of(path: &Path) -> Self {
        if !path.exists() {
            return Self::Missing;
        }
        let duration = engine::duration(path)
            .inspect_err(|e| debug!("no duration: {e}"))
            .ok()
            .flatten();
        Self::Duration(duration)
    }
}

/// An entry of the queue that follows the mouse.
struct DraggedEntry {
    path: PathBuf,
    /// Where it is, from its usual place.
    offset: Point<Pixels>,
}

impl Render for DraggedEntry {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().pl(self.offset.x).pt(self.offset.y).child(
            div()
                .max_w(PANEL_WIDTH)
                .px_3()
                .py_1()
                .rounded(px(6.0))
                .truncate()
                .bg(rgb(theme::SURFACE_300))
                .text_color(rgb(theme::INK))
                .text_sm()
                .child(library::name(&self.path)),
        )
    }
}

pub struct Lists {
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
    visible: bool,
    tab: Tab,
    /// The one being played.
    media: Option<PathBuf>,
    chapters: Vec<Chapter>,
    selected_entry: Option<PathBuf>,
    /// The number of a bookmark of the media.
    selected_bookmark: Option<u32>,
    probes: HashMap<PathBuf, Probe>,
    /// Reads the files of the queue one by one, as long as the queue is shown.
    probing: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    _changes: [Subscription; 2],
}

impl EventEmitter<ListsEvent> for Lists {}

impl Lists {
    pub fn new(
        state: Entity<Store<State>>,
        settings: Entity<Store<Settings>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let changes = [
            cx.observe(&state, |lists, _, cx| {
                lists.probe(cx);
                cx.notify();
            }),
            cx.observe(&settings, |_, _, cx| cx.notify()),
        ];
        Self {
            state,
            settings,
            visible: false,
            tab: Tab::Queue,
            media: None,
            chapters: Vec::new(),
            selected_entry: None,
            selected_bookmark: None,
            probes: HashMap::new(),
            probing: None,
            scroll: UniformListScrollHandle::default(),
            _changes: changes,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        self.visible = !self.visible;
        // It may be back.
        self.probes.retain(|_, probe| *probe != Probe::Missing);
        self.show_current(cx);
        self.probe(cx);
        cx.notify();
    }

    /// Shows the queue, or hides the lists if it is already shown.
    pub fn toggle_queue(&mut self, cx: &mut Context<Self>) {
        if self.visible && self.tab == Tab::Queue {
            return self.toggle(cx);
        }
        if !self.visible {
            self.toggle(cx);
        }
        self.show_tab(Tab::Queue, cx);
        cx.notify();
    }

    fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.scroll = UniformListScrollHandle::default();
        self.show_current(cx);
        self.probe(cx);
        cx.notify();
    }

    /// Scrolls to what plays.
    fn show_current(&self, cx: &Context<Self>) {
        let current = self.state.read(cx).data().queue.current_index();
        if let (Tab::Queue, Some(at)) = (self.tab, current) {
            self.scroll.scroll_to_item(at, ScrollStrategy::Center);
        }
    }

    pub fn set_media(
        &mut self,
        media: Option<PathBuf>,
        chapters: Vec<Chapter>,
        cx: &mut Context<Self>,
    ) {
        if self.media != media {
            self.selected_bookmark = None;
        }
        self.media = media;
        self.chapters = chapters;
        self.show_current(cx);
        cx.notify();
    }

    /// Marks `position` of the media, in seconds.
    pub fn add_bookmark(&mut self, position: f64, cx: &mut Context<Self>) {
        let Some(media) = self.media.clone().filter(|path| Bookmarks::accepts(path)) else {
            return;
        };
        let number = store::update(&self.state, cx, move |state| {
            state.bookmarks.add(&media, position)
        });
        self.selected_bookmark = Some(number);
        cx.notify();
    }

    fn remove_bookmark(&mut self, cx: &mut Context<Self>) {
        if let (Some(media), Some(number)) = (self.media.clone(), self.selected_bookmark.take()) {
            store::update(&self.state, cx, move |state| {
                state.bookmarks.remove(&media, number);
            });
        }
        cx.notify();
    }

    fn remove_entry(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.selected_entry.take() else {
            return;
        };
        let entries = self.state.read(cx).data().queue.entries();
        // Selects another one: the user may want to remove several.
        self.selected_entry = (entries.iter().position(|entry| entry.path == path))
            .and_then(|at| entries.get(at + 1).or(entries.get(at.checked_sub(1)?)))
            .map(|entry| entry.path.clone());
        store::update(&self.state, cx, move |state| state.queue.remove(&path));
        cx.notify();
    }

    /// Lets the user choose a file to add to the queue.
    fn ask_entry(&mut self, cx: &mut Context<Self>) {
        let choice = dialog::ask(Wanted::File, cx);
        cx.spawn(async move |lists, cx| {
            let result = choice.await;
            let _ = lists.update(cx, |lists, cx| match result {
                Ok(Some(path)) => {
                    store::update(&lists.state, cx, move |state| state.queue.add(path.clone()));
                }
                Ok(None) => {}
                Err(message) => cx.emit(ListsEvent::Error(message)),
            });
        })
        .detach();
    }

    /// Reads the next file of the queue that was not yet, if they are shown.
    fn probe(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.tab != Tab::Queue || self.probing.is_some() {
            return;
        }
        let entries = self.state.read(cx).data().queue.entries();
        let next = entries
            .iter()
            .find(|entry| !self.probes.contains_key(&entry.path));
        let Some(path) = next.map(|entry| entry.path.clone()) else {
            return;
        };
        let probe = cx.background_spawn({
            let path = path.clone();
            async move { Probe::of(&path) }
        });
        self.probing = Some(cx.spawn(async move |lists, cx| {
            let probe = probe.await;
            let _ = lists.update(cx, |lists, cx| {
                lists.probes.insert(path, probe);
                lists.probing = None;
                lists.probe(cx);
                cx.notify();
            });
        }));
    }

    // Elements.

    fn queue(&self, cx: &mut Context<Self>) -> AnyElement {
        let queue = &self.state.read(cx).data().queue;
        let (count, shuffled) = (queue.entries().len(), queue.is_shuffled());
        let known = (queue.entries().iter()).filter_map(|entry| self.duration(&entry.path));
        let total: f64 = known.sum();
        let selected = (self.selected_entry.as_deref())
            .is_some_and(|path| queue.entries().iter().any(|entry| entry.path == path));
        let repeat = self.settings.read(cx).data().repeat;

        let mut summary = counted(count, "item", "items");
        if total > 0.0 {
            summary = format!("{summary} - {}", layout::rounded_time(total));
        }
        let lit = |on| if on { theme::BRAND } else { theme::INK };
        let header = header(summary)
            .child(button("sort-queue", icon!("sort"), cx, |lists, _, cx| {
                store::update(&lists.state, cx, |state| state.queue.sort());
            }))
            .child(
                colored_button(
                    "repeat",
                    icon!("repeat-right"),
                    lit(repeat != Repeat::Off),
                    cx,
                    |lists, _, cx| {
                        store::update(&lists.settings, cx, |settings| {
                            settings.repeat = settings.repeat.next();
                        });
                    },
                )
                .relative()
                .when(repeat == Repeat::One, |button| {
                    button.child(
                        div()
                            .absolute()
                            .right_0()
                            .bottom_0()
                            .text_size(px(9.0))
                            .line_height(px(10.0))
                            .text_color(rgb(theme::BRAND))
                            .child("1"),
                    )
                }),
            )
            .child(colored_button(
                "shuffle",
                icon!("shuffle-right"),
                lit(shuffled),
                cx,
                |lists, _, cx| {
                    store::update(&lists.state, cx, |state| state.queue.toggle_shuffle());
                },
            ))
            .child(remove_button(selected, cx, Self::remove_entry))
            .child(button("add-entry", icon!("add"), cx, |lists, _, cx| {
                lists.ask_entry(cx);
            }));
        let lines = uniform_list(
            "queue",
            count,
            cx.processor(|lists, range, _, cx| lists.entries(range, cx)),
        );
        column()
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(lines.track_scroll(&self.scroll).size_full()),
            )
            .into_any_element()
    }

    /// `None` as long as it is not known.
    fn duration(&self, path: &Path) -> Option<f64> {
        match self.probes.get(path)? {
            Probe::Duration(duration) => *duration,
            Probe::Missing => None,
        }
    }

    fn entries(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let queue = &self.state.read(cx).data().queue;
        let current = queue.current_index();
        // It may have become shorter since it was measured.
        let end = range.end.min(queue.entries().len());
        let visible = queue.entries()[range.start.min(end)..end].to_vec();
        (range.start..)
            .zip(visible)
            .map(|(at, entry)| {
                self.entry(at, entry, current == Some(at), cx)
                    .into_any_element()
            })
            .collect()
    }

    fn entry(
        &self,
        at: usize,
        Entry { path, origin: _ }: Entry,
        is_current: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_missing = self.probes.get(&path) == Some(&Probe::Missing);
        let color = if is_current { theme::BRAND } else { theme::INK };
        let is_selected = self.selected_entry.as_ref() == Some(&path);
        let handle = div()
            .id(("move", at))
            .flex_none()
            .cursor_move()
            .child(glyph(icon!("move"), theme::MUTED))
            .on_drag(path.clone(), |path: &PathBuf, offset, _, cx| {
                let path = path.clone();
                cx.new(|_| DraggedEntry { path, offset })
            });
        line(("entry", at), is_selected)
            .w_full()
            .text_color(rgb(color))
            .when(is_missing, |line| line.opacity(0.5))
            .drag_over::<PathBuf>(|style, _, _, _| style.bg(rgb(theme::SURFACE_300)))
            .on_drop(cx.listener({
                let target = path.clone();
                move |lists, dragged: &PathBuf, _, cx| {
                    let (dragged, target) = (dragged.clone(), target.clone());
                    store::update(&lists.state, cx, move |state| {
                        state.queue.move_to(&dragged, &target);
                    });
                }
            }))
            .child(handle)
            .child(name(library::name(&path)))
            .when_some(self.duration(&path), |line, duration| {
                line.child(time(layout::short_time(duration)))
            })
            .on_click(cx.listener(move |lists, event: &ClickEvent, _, cx| {
                // The second click of a double click would play it again.
                if event.click_count() == 1 {
                    cx.emit(ListsEvent::Play(path.clone()));
                }
                lists.selected_entry = Some(path.clone());
                cx.notify();
            }))
    }

    fn bookmarks(&self, cx: &mut Context<Self>) -> AnyElement {
        let media = self.media.as_deref();
        let marks = media.map_or(&[][..], |path| {
            self.state.read(cx).data().bookmarks.of(path)
        });
        let title = media.map(|path| {
            let stem = path.file_stem().unwrap_or(path.as_os_str());
            SharedString::from(stem.to_string_lossy().into_owned())
        });
        let marks = marks.to_vec();
        let add = if media.is_some_and(Bookmarks::accepts) {
            button("add-bookmark", icon!("add"), cx, |_, _, cx| {
                cx.emit(ListsEvent::AddBookmark);
            })
            .into_any_element()
        } else {
            unavailable(icon!("add")).into_any_element()
        };
        let header = header(counted(marks.len(), "Bookmark", "Bookmarks"))
            .child(remove_button(
                self.selected_bookmark.is_some(),
                cx,
                Self::remove_bookmark,
            ))
            .child(add);
        let lines = marks.into_iter().enumerate().map(|(at, mark)| {
            line(
                ("bookmark", at),
                self.selected_bookmark == Some(mark.number),
            )
            // The number stays visible, however long the title is.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap_1()
                    .child(div().min_w_0().truncate().children(title.clone()))
                    .child(div().flex_none().child(mark.number.to_string())),
            )
            .child(time(layout::precise_time(mark.position)))
            .on_click(cx.listener(move |lists, _, _, cx| {
                lists.selected_bookmark = Some(mark.number);
                cx.emit(ListsEvent::Seek(mark.position));
                cx.notify();
            }))
        });
        let lines: Vec<_> = lines.collect();
        column()
            .child(header)
            .child(scrolled("bookmarks").children(lines))
            .into_any_element()
    }

    fn chapters(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.chapters.is_empty() {
            return column().child(header("No chapters")).into_any_element();
        }
        let lines = self.chapters.iter().enumerate().map(|(at, chapter)| {
            let start = chapter.start;
            let title = match &chapter.title {
                Some(title) => title.clone(),
                None => format!("Chapter {}", at + 1),
            };
            line(("chapter", at), false)
                .child(
                    div()
                        .flex_none()
                        .min_w(px(24.0))
                        .text_color(rgb(theme::BRAND))
                        .child((at + 1).to_string()),
                )
                .child(name(title))
                .child(time(layout::time(start)))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(ListsEvent::Seek(start))))
        });
        column()
            .child(scrolled("chapters").pt_2().children(lines))
            .into_any_element()
    }
}

fn counted(count: usize, one: &str, several: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        n => format!("{n} {several}"),
    }
}

/// The content of a tab.
fn column() -> Div {
    div().flex_1().min_h_0().flex().flex_col().px_2().pb_2()
}

/// Above the lines, with buttons on the right.
fn header(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .h(px(44.0))
        .px_2()
        .flex()
        .items_center()
        .gap_1()
        .text_color(rgb(theme::MUTED))
        .child(div().flex_1().min_w_0().truncate().child(text.into()))
}

fn scrolled(id: &'static str) -> Stateful<Div> {
    div().id(id).flex_1().min_h_0().overflow_y_scroll()
}

fn line(id: (&'static str, usize), is_selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(LINE)
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(6.0))
        .cursor_pointer()
        .when(is_selected, |line| line.bg(rgb(theme::SURFACE_200)))
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
}

fn name(text: impl Into<SharedString>) -> Div {
    div().flex_1().min_w_0().truncate().child(text.into())
}

fn time(text: String) -> Div {
    div().flex_none().text_color(rgb(theme::MUTED)).child(text)
}

fn remove_button(
    enabled: bool,
    cx: &mut Context<Lists>,
    remove: fn(&mut Lists, &mut Context<Lists>),
) -> AnyElement {
    if enabled {
        button("remove", icon!("remove"), cx, move |lists, _, cx| {
            remove(lists, cx);
        })
        .into_any_element()
    } else {
        unavailable(icon!("remove")).into_any_element()
    }
}

impl Render for Lists {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const TABS: [Tab; 3] = [Tab::Queue, Tab::Bookmarks, Tab::Chapters];
        let active = TABS.iter().position(|&tab| tab == self.tab);
        let active = active.unwrap_or_default();
        let tabs = TABS.map(|tab| {
            controls::tab(
                tab.name(),
                tab.icon(),
                tab == self.tab,
                cx,
                move |lists, _, cx| lists.show_tab(tab, cx),
            )
        });
        div()
            .id("lists")
            .size_full()
            .flex()
            .flex_col()
            .rounded(theme::CORNER)
            .overflow_hidden()
            .bg(rgb(theme::SURFACE_100))
            .text_color(rgb(theme::INK))
            .text_sm()
            .occlude()
            .child(
                div()
                    .flex_none()
                    .h(px(40.0))
                    .px_2()
                    .text_xs()
                    .child(controls::tabs("lists-tab", active, tabs.into())),
            )
            .child(motion::appear(
                ("tab-appears", active),
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(match self.tab {
                        Tab::Queue => self.queue(cx),
                        Tab::Bookmarks => self.bookmarks(cx),
                        Tab::Chapters => self.chapters(cx),
                    }),
            ))
    }
}
