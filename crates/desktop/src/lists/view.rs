//! The panel and its tabs.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;

use common::lists::queue::Entry;
use common::settings::{Repeat, Settings};
use common::state::State;
use engine::Chapter;
use gpui::{
    AnyElement, AppContext as _, ClickEvent, Context, Div, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Point, Render,
    ScrollStrategy, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, rgb,
    uniform_list,
};
use log::debug;
use ui::command::Command;
use ui::controls::{self, button, colored_button, glyph, unavailable};
use ui::dialog::{self, Wanted};
use ui::icons::icon;
use ui::menu::Item;
use ui::store::{self, Store};
use ui::{layout, motion};

use super::Bookmarks;
use crate::library::Address;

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
    Play(Address),
    /// Go there in the media, in seconds.
    Seek(f64),
    /// Mark where playback is: [`Lists::add_bookmark`] must follow.
    AddBookmark,
    /// What can be done to an entry, to show in a menu at the mouse.
    Menu(Vec<Item>),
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
    fn of(media: &Address) -> Self {
        // The device that shares it is not connected to only for that.
        let Some(path) = media.local() else {
            return Self::Duration(None);
        };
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
    media: Address,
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
                .child(SharedString::from(self.media.name())),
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
    selected_entry: Option<Address>,
    /// The number of a bookmark of the media.
    selected_bookmark: Option<u32>,
    probes: HashMap<Address, Probe>,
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
        let Some(media) = self.selected_entry.take() else {
            return;
        };
        let entries = self.state.read(cx).data().queue.entries();
        // Selects another one: the user may want to remove several.
        let current = self.state.read(cx).data().queue.current();
        self.selected_entry = (entries.iter().position(|entry| entry.media == media))
            .and_then(|at| {
                let around = [Some(at + 1), at.checked_sub(1)].into_iter().flatten();
                (around.filter_map(|at| entries.get(at)))
                    .find(|entry| current != Some(&entry.media))
            })
            .map(|entry| entry.media.clone());
        store::update(&self.state, cx, move |state| state.queue.remove(&media));
        cx.notify();
    }

    /// Selects `media` too, to show which entry the menu is about.
    fn show_entry_menu(&mut self, media: Address, cx: &mut Context<Self>) {
        self.selected_entry = Some(media.clone());
        let plays = self.state.read(cx).data().queue.current() == Some(&media);
        cx.emit(ListsEvent::Menu(vec![
            Item::new("Remove from Queue", Command::Dequeue(media))
                .icon(icon!("remove"))
                .enabled(!plays),
            self.clear_item(cx),
        ]));
        cx.notify();
    }

    fn clear_item(&self, cx: &Context<Self>) -> Item {
        Item::new("Clear the Queue", Command::ClearQueue)
            .icon(icon!("close"))
            .enabled(self.state.read(cx).data().queue.has_others())
    }

    /// Lets the user choose a file to add to the queue.
    fn ask_entry(&mut self, cx: &mut Context<Self>) {
        let choice = dialog::ask(Wanted::File, cx);
        cx.spawn(async move |lists, cx| {
            let result = choice.await;
            let _ = lists.update(cx, |lists, cx| match result {
                Ok(Some(path)) => {
                    let media = Address::Local(path);
                    store::update(&lists.state, cx, move |state| {
                        state.queue.add(media.clone())
                    });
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
            .find(|entry| !self.probes.contains_key(&entry.media));
        let Some(media) = next.map(|entry| entry.media.clone()) else {
            return;
        };
        let probe = cx.background_spawn({
            let media = media.clone();
            async move { Probe::of(&media) }
        });
        self.probing = Some(cx.spawn(async move |lists, cx| {
            let probe = probe.await;
            let _ = lists.update(cx, |lists, cx| {
                lists.probes.insert(media, probe);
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
        let known = (queue.entries().iter()).filter_map(|entry| self.duration(&entry.media));
        let total: f64 = known.sum();
        // What plays cannot be removed.
        let removable = (self.selected_entry.as_ref())
            .filter(|media| queue.current() != Some(*media))
            .is_some_and(|media| queue.entries().iter().any(|entry| entry.media == *media));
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
            .child(remove_button(removable, cx, Self::remove_entry))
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
                    // Below the entries, which have their own menu.
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|lists, _, _, cx| {
                            cx.stop_propagation();
                            cx.emit(ListsEvent::Menu(vec![lists.clear_item(cx)]));
                        }),
                    )
                    .child(lines.track_scroll(&self.scroll).size_full()),
            )
            .into_any_element()
    }

    /// `None` as long as it is not known.
    fn duration(&self, media: &Address) -> Option<f64> {
        match self.probes.get(media)? {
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
        Entry { media, origin: _ }: Entry,
        is_current: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_missing = self.probes.get(&media) == Some(&Probe::Missing);
        let color = if is_current { theme::BRAND } else { theme::INK };
        let is_selected = self.selected_entry.as_ref() == Some(&media);
        let handle = div()
            .id(("move", at))
            .flex_none()
            .cursor_move()
            .child(glyph(icon!("move"), theme::MUTED))
            .on_drag(media.clone(), |media: &Address, offset, _, cx| {
                let media = media.clone();
                cx.new(|_| DraggedEntry { media, offset })
            });
        line(("entry", at), is_selected)
            .w_full()
            .text_color(rgb(color))
            .when(is_missing, |line| line.opacity(0.5))
            .drag_over::<Address>(|style, _, _, _| style.bg(rgb(theme::SURFACE_300)))
            .on_drop(cx.listener({
                let target = media.clone();
                move |lists, dragged: &Address, _, cx| {
                    let (dragged, target) = (dragged.clone(), target.clone());
                    store::update(&lists.state, cx, move |state| {
                        state.queue.move_to(&dragged, &target);
                    });
                }
            }))
            .child(handle)
            .child(name(media.name()))
            .when_some(self.duration(&media), |line, duration| {
                line.child(time(layout::short_time(duration)))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let media = media.clone();
                    move |lists, _, _, cx| {
                        cx.stop_propagation();
                        lists.show_entry_menu(media.clone(), cx);
                    }
                }),
            )
            .on_click(cx.listener(move |lists, event: &ClickEvent, _, cx| {
                // The second click of a double click would play it again.
                if event.click_count() == 1 {
                    cx.emit(ListsEvent::Play(media.clone()));
                }
                lists.selected_entry = Some(media.clone());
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
