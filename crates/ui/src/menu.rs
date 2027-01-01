//! A menu of commands, above everything else. With a mouse, it is in a small window of its
//! own where the system has some, to extend past the one of the application.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::popup::{PopupAnchor, PopupConstraintAdjustment};
use gpui::{
    Anchor, Anchored, AnyWindowHandle, App, Bounds, Context, Div, Entity, FontWeight, Image,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Pixels,
    Point, Render, ScrollHandle, SharedString, Size, Stateful, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, WeakEntity, Window, anchored, div, img, point,
    prelude::FluentBuilder as _, px, rgb, rgba, size,
};
use i18n::tr;
use log::warn;

use crate::command::Command;
use crate::controls::glyph;
use crate::icons::{icon, two_tone};
use crate::motion::{self, Presence};
use crate::popup_window::{self, Place};
use crate::tooltip::{tooltip, tooltip_outside};
use crate::track_sources::Input;

/// Height of an item, with a mouse.
const ROW: Pixels = px(28.0);
/// Between a menu and the edges of the window.
const MARGIN: Pixels = px(8.0);
/// Around the items of a menu.
const PADDING: Pixels = px(4.0);
/// How long the mouse stays on another item before the submenu closes: it
/// crosses some on its way to the submenu.
const SWITCH_AFTER: Duration = Duration::from_millis(150);

/// A view that shows a menu over everything else, and runs its commands: the
/// shell of the desktop, or that of Android.
pub trait MenuHost: Sized + 'static {
    /// The menu that is open.
    fn menu(&mut self) -> Option<&mut Menu>;
    /// `window` is that of the application, even for a menu in its own.
    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>);
    /// Closes the menu once an item is chosen.
    fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// Closes the menu, chosen nothing.
    fn dismiss_popup(&mut self, window: &mut Window, cx: &mut Context<Self>);
}

/// Keys that do the same as an item.
#[derive(Debug, Clone, Copy)]
pub enum Shortcut {
    Key(&'static str),
    /// With Ctrl, or Cmd on a Mac.
    Secondary(&'static str),
    /// With Shift and Ctrl, or Cmd on a Mac.
    SecondaryShift(&'static str),
    Shift(&'static str),
    /// With Alt, or Option on a Mac.
    Alt(&'static str),
}

impl Shortcut {
    pub fn label(self, is_mac: bool) -> SharedString {
        let (Self::Key(key)
        | Self::Secondary(key)
        | Self::SecondaryShift(key)
        | Self::Shift(key)
        | Self::Alt(key)) = self;
        let key = key_name(key);
        let shift = tr!("key-shift");
        match self {
            Self::Key(_) => key,
            Self::Secondary(_) if is_mac => format!("⌘{key}").into(),
            Self::Secondary(_) => format!("Ctrl + {key}").into(),
            Self::SecondaryShift(_) if is_mac => format!("⇧⌘{key}").into(),
            Self::SecondaryShift(_) => format!("Ctrl + {shift} + {key}").into(),
            Self::Shift(_) if is_mac => format!("⇧{key}").into(),
            Self::Shift(_) => format!("{shift} + {key}").into(),
            Self::Alt(_) if is_mac => format!("⌥{key}").into(),
            Self::Alt(_) => format!("Alt + {key}").into(),
        }
    }
}

/// What is written on a key, whose names here are those of the code.
fn key_name(key: &'static str) -> SharedString {
    match key {
        "Space" => tr!("key-space").into(),
        "Hold Space" => tr!("key-hold-space").into(),
        "Home" => tr!("key-home").into(),
        "Enter" => tr!("key-enter").into(),
        "Tab" => tr!("key-tab").into(),
        "Esc" => tr!("key-escape").into(),
        _ => key.into(),
    }
}

/// What a click on an item does.
#[derive(Debug, Clone)]
enum Action {
    Run(Command),
    /// Runs the command, checks or unchecks the item and keeps the menu open:
    /// one of several choices that can all be made.
    Toggle(Command),
    Open(Vec<Item>),
    /// Nothing for now.
    Unavailable,
}

/// What is shown at the end of an item that can be chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Check(bool),
    /// Its place among the chosen items, from 1, which a click gives or takes
    /// away: the items chosen after it move up.
    Rank(Option<usize>),
}

#[derive(Debug, Clone)]
pub struct Item {
    name: SharedString,
    action: Action,
    icon: Option<Arc<Image>>,
    shortcut: Option<Shortcut>,
    /// What it does, in a tooltip.
    about: Option<SharedString>,
    mark: Mark,
    separated: bool,
}

impl Item {
    pub fn new(name: impl Into<SharedString>, command: Command) -> Self {
        Self::with_action(name, Action::Run(command))
    }

    /// One of several choices made in order: shows its place among them, from
    /// 1. The menu stays open.
    pub fn ranked(name: impl Into<SharedString>, command: Command, rank: Option<usize>) -> Self {
        let mut item = Self::with_action(name, Action::Toggle(command));
        item.mark = Mark::Rank(rank);
        item
    }

    /// Opens other items beside this one.
    pub fn submenu(name: impl Into<SharedString>, items: Vec<Item>) -> Self {
        Self::with_action(name, Action::Open(items))
    }

    fn with_action(name: impl Into<SharedString>, action: Action) -> Self {
        Self {
            name: name.into(),
            action,
            icon: None,
            shortcut: None,
            about: None,
            mark: Mark::Check(false),
            separated: false,
        }
    }

    /// Shows a two-tone icon before the name.
    pub fn icon(mut self, icon: &'static [u8]) -> Self {
        self.icon = Some(two_tone(icon));
        self
    }

    pub fn shortcut(mut self, shortcut: Shortcut) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    /// Says what it does when the mouse stays over it, if its name is not enough.
    pub fn about(mut self, about: Option<SharedString>) -> Self {
        self.about = about;
        self
    }

    /// Marks what is chosen or active.
    pub fn checked(mut self, checked: bool) -> Self {
        self.mark = Mark::Check(checked);
        self
    }

    /// Greys the item out if it would do nothing.
    pub fn enabled(mut self, enabled: bool) -> Self {
        if !enabled {
            self.action = Action::Unavailable;
        }
        self
    }

    /// Draws a line above, to start another group.
    pub fn separated(mut self) -> Self {
        self.separated = true;
        self
    }
}

/// Names a list each time it opens, for its window to know whether it is still wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ListId(u64);

impl ListId {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Where a list is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// Nowhere yet: its window opens once its size is known.
    Measuring,
    /// Its window was asked for, and is there or not yet.
    Outside,
    /// In the window of the application.
    Inside,
}

/// A list that is open: the menu, or its submenu.
struct OpenList {
    id: ListId,
    shown: Shown,
    /// Knows where the items are.
    scroll: ScrollHandle,
}

impl OpenList {
    fn new(shown: Shown) -> Self {
        Self {
            id: ListId::new(),
            shown,
            scroll: ScrollHandle::new(),
        }
    }
}

/// Where a menu goes, in the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Origin {
    /// Its corner is there: where the mouse clicked.
    At(Point<Pixels>),
    /// Below a field, or above it if there is no room.
    Under(Bounds<Pixels>),
}

impl From<Point<Pixels>> for Origin {
    fn from(point: Point<Pixels>) -> Self {
        Self::At(point)
    }
}

pub struct Menu {
    origin: Origin,
    items: Vec<Item>,
    list: OpenList,
    /// The item whose submenu is open.
    open: Option<usize>,
    submenu_list: OpenList,
    /// What the keyboard is on, until the mouse moves over an item.
    selected: Option<(Level, usize)>,
    /// Closes the submenu, or opens another one, unless the mouse reaches it.
    switching: Option<Task<()>>,
    /// The window of the application, once the menu has its own.
    owner: Option<AnyWindowHandle>,
    /// Close a menu that has its own window once the user leaves the application, or moves
    /// its window.
    _closing: Vec<Subscription>,
    /// The height of an item.
    row: Pixels,
}

impl Menu {
    pub fn new(origin: impl Into<Origin>, items: Vec<Item>, input: Input) -> Self {
        let outside = match input {
            Input::KeyboardAndMouse => popup_window::may_open(),
            Input::Touch => false,
        };
        let shown = match outside {
            true => Shown::Measuring,
            false => Shown::Inside,
        };
        Self {
            origin: origin.into(),
            items,
            list: OpenList::new(shown),
            open: None,
            submenu_list: OpenList::new(shown),
            selected: None,
            switching: None,
            owner: None,
            _closing: Vec::new(),
            row: input.row(ROW),
        }
    }

    /// The submenu of an item, if it has one.
    fn submenu(&self, index: usize) -> Option<&[Item]> {
        match &self.items.get(index)?.action {
            Action::Open(items) => Some(items),
            Action::Run(_) | Action::Toggle(_) | Action::Unavailable => None,
        }
    }

    /// What is open at `level`.
    fn items(&self, level: Level) -> Option<&[Item]> {
        match level {
            Level::Menu => Some(&self.items),
            Level::Submenu => self.submenu(self.open?),
        }
    }

    /// The list that is open at `level`.
    fn list(&self, level: Level) -> Option<&OpenList> {
        match level {
            Level::Menu => Some(&self.list),
            Level::Submenu => self.open.map(|_| &self.submenu_list),
        }
    }

    /// The list `id`, if it is still open.
    fn list_mut(&mut self, level: Level, id: ListId) -> Option<&mut OpenList> {
        let list = match level {
            Level::Menu => Some(&mut self.list),
            Level::Submenu => self.open.map(|_| &mut self.submenu_list),
        };
        list.filter(|list| list.id == id)
    }

    /// Opens the submenu of an item instead of the current one. Only closes
    /// the current one if the item has none.
    pub fn open<V: MenuHost>(&mut self, index: usize, cx: &mut Context<V>) {
        self.switching = None;
        let open = self.submenu(index).is_some().then_some(index);
        if open != self.open {
            self.open = open;
            self.submenu_list = OpenList::new(match self.list.shown {
                Shown::Measuring | Shown::Outside => Shown::Measuring,
                Shown::Inside => Shown::Inside,
            });
        }
        cx.notify();
    }

    /// Checks an item that was not, or unchecks it.
    fn flip<V: MenuHost>(&mut self, level: Level, index: usize, cx: &mut Context<V>) {
        let items = match level {
            Level::Menu => Some(&mut self.items),
            Level::Submenu => match self.open.and_then(|open| self.items.get_mut(open)) {
                Some(Item {
                    action: Action::Open(items),
                    ..
                }) => Some(items),
                _ => None,
            },
        };
        if items.is_some_and(|items| flip(items, index)) {
            cx.notify();
        }
    }

    /// The mouse is over an item.
    fn item_hovered<V: MenuHost>(&mut self, level: Level, index: usize, cx: &mut Context<V>) {
        if self.selected.take().is_some() {
            cx.notify();
        }
        if level == Level::Submenu {
            return;
        }
        if self.open == Some(index) {
            self.switching = None;
        } else if self.open.is_none() {
            self.open(index, cx);
        } else {
            self.switching = Some(cx.spawn(async move |shell, cx| {
                cx.background_executor().timer(SWITCH_AFTER).await;
                let _ = shell.update(cx, |shell, cx| {
                    if let Some(menu) = shell.menu() {
                        menu.open(index, cx);
                    }
                });
            }));
        }
    }

    /// Moves the keyboard to the next item of the list it is in, or the one before.
    fn select_next<V: MenuHost>(&mut self, back: bool, cx: &mut Context<V>) {
        let level = self.selected.map_or(Level::Menu, |(level, _)| level);
        let from = self.selected.map(|(_, index)| index);
        let next = (self.items(level)).and_then(|items| next_available(items, from, back));
        if let Some(index) = next {
            self.select(level, index, cx);
        }
    }

    /// Moves the keyboard to an item, seen even in a list that scrolls.
    fn select<V: MenuHost>(&mut self, level: Level, index: usize, cx: &mut Context<V>) {
        self.switching = None;
        if level == Level::Menu {
            self.open = None;
        }
        self.selected = Some((level, index));
        if let Some(list) = self.list(level) {
            list.scroll.scroll_to_item(index);
        }
        cx.notify();
    }

    /// Opens the submenu of an item, the keyboard on its first one.
    fn enter<V: MenuHost>(&mut self, index: usize, cx: &mut Context<V>) {
        self.open(index, cx);
        let first =
            (self.items(Level::Submenu)).and_then(|items| next_available(items, None, false));
        if let Some(first) = first {
            self.select(Level::Submenu, first, cx);
        }
    }

    /// Where an item was last drawn, in the window of the menu, as wide as the menu.
    fn item_bounds(&self, index: usize) -> Option<Bounds<Pixels>> {
        let scroll = &self.list.scroll;
        let item = scroll.bounds_for_item(index)?;
        let menu = scroll.bounds();
        // Without the line above it.
        let top = item.bottom() - self.row + scroll.offset().y;
        Some(Bounds::new(
            point(menu.left(), top),
            size(menu.size.width, self.row),
        ))
    }
}

/// The first item after `from` that can be chosen, or before it, going around the ends.
fn next_available(items: &[Item], from: Option<usize>, back: bool) -> Option<usize> {
    let count = items.len();
    let available = |index: &usize| !matches!(items[*index].action, Action::Unavailable);
    match back {
        false => {
            let first = from.map_or(0, |from| from + 1);
            (0..count).map(|i| (first + i) % count).find(available)
        }
        true => {
            let last = from.unwrap_or(0) + count;
            (1..=count).map(|i| (last - i) % count).find(available)
        }
    }
}

/// A key pressed while the menu of `host` is open, which takes them all.
pub fn key_pressed<V: MenuHost>(
    host: &mut V,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let Some(menu) = host.menu() else {
        return;
    };
    let shift = event.keystroke.modifiers.shift;
    match (event.keystroke.key.as_str(), menu.selected) {
        ("escape", _) => host.dismiss_popup(window, cx),
        ("down", _) => menu.select_next(false, cx),
        ("up", _) => menu.select_next(true, cx),
        ("tab", _) => menu.select_next(shift, cx),
        ("right", Some((Level::Menu, index))) if menu.submenu(index).is_some() => {
            menu.enter(index, cx);
        }
        ("left", Some((Level::Submenu, _))) => {
            if let Some(index) = menu.open {
                menu.select(Level::Menu, index, cx);
            }
        }
        // Held, it may be the one that opened the menu.
        ("enter", Some((Level::Menu, index)))
            if !event.is_held && menu.submenu(index).is_some() =>
        {
            menu.enter(index, cx);
        }
        ("enter", Some((level, index))) if !event.is_held => {
            choose(host, level, index, window, cx);
        }
        _ => {}
    }
}

/// Does what an item is for. `window` is that of the application.
fn choose<V: MenuHost>(
    host: &mut V,
    level: Level,
    index: usize,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let Some(menu) = host.menu() else {
        return;
    };
    let Some(item) = menu.items(level).and_then(|items| items.get(index)) else {
        return;
    };
    match &item.action {
        Action::Unavailable => {}
        Action::Run(command) => {
            let command = command.clone();
            host.close_popup(window, cx);
            host.run(command, window, cx);
        }
        Action::Toggle(command) => {
            let command = command.clone();
            host.run(command, window, cx);
            if let Some(menu) = host.menu() {
                menu.flip(level, index, cx);
            }
        }
        Action::Open(_) => menu.open(index, cx),
    }
}

/// The same for a click, in `window` or in the window of the menu: what an item does is
/// for that of the application.
fn clicked<V: MenuHost>(
    host: &WeakEntity<V>,
    level: Level,
    index: usize,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(host) = host.upgrade() else {
        return;
    };
    let owner = host.update(cx, |host, _| host.menu().and_then(|menu| menu.owner));
    let choose = move |window: &mut Window, cx: &mut App| {
        host.update(cx, |host, cx| choose(host, level, index, window, cx));
    };
    match owner.filter(|owner| *owner != window.window_handle()) {
        Some(owner) => {
            let _ = owner.update(cx, |_, window, cx| choose(window, cx));
        }
        None => choose(window, cx),
    }
}

/// Checks or unchecks an item of `items`, or gives or takes its rank. Returns
/// whether there was such an item.
fn flip(items: &mut [Item], index: usize) -> bool {
    let Some(mark) = items.get(index).map(|item| item.mark) else {
        return false;
    };
    let rank = |item: &Item| match item.mark {
        Mark::Rank(rank) => rank,
        Mark::Check(_) => None,
    };
    items[index].mark = match mark {
        Mark::Check(checked) => Mark::Check(!checked),
        Mark::Rank(Some(taken)) => {
            for item in items.iter_mut() {
                if let Mark::Rank(Some(rank)) = &mut item.mark
                    && *rank > taken
                {
                    *rank -= 1;
                }
            }
            Mark::Rank(None)
        }
        Mark::Rank(None) => Mark::Rank(Some(items.iter().filter_map(rank).max().unwrap_or(0) + 1)),
    };
    true
}

/// Whether a list is the menu itself or what an item of it opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Menu,
    Submenu,
}

/// An item of a list, and the line above it.
fn row<V: MenuHost>(
    level: Level,
    index: usize,
    item: &Item,
    menu: &Menu,
    cx: &mut Context<V>,
) -> impl IntoElement {
    let is_open = level == Level::Menu && menu.open == Some(index);
    let is_selected = menu.selected == Some((level, index));
    let is_outside = menu.list.shown != Shown::Inside;
    let host = cx.weak_entity();
    let is_mac = cx.platform_info().is_mac();
    let row = div()
        .id(index)
        .h(menu.row)
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(6.0))
        .when(is_open, |row| row.bg(rgb(theme::SURFACE_300)))
        .when(is_selected, |row| row.bg(rgba(theme::BRAND_DIM)))
        .on_hover(cx.listener(move |shell, over: &bool, _, cx| {
            if let (true, Some(menu)) = (*over, shell.menu()) {
                menu.item_hovered(level, index, cx);
            }
        }))
        .map(|row| match &item.action {
            Action::Unavailable => row.opacity(0.5),
            Action::Run(_) | Action::Toggle(_) | Action::Open(_) => row
                .cursor_pointer()
                .when(!is_selected, |row| {
                    row.hover(|style| style.bg(rgb(theme::SURFACE_300)))
                })
                .on_click(move |_, window, cx| clicked(&host, level, index, window, cx)),
        })
        .when_some(item.about.clone(), |row, about| match is_outside {
            true => row.tooltip(tooltip_outside(about)),
            false => row.tooltip(tooltip(about)),
        })
        .when_some(item.icon.clone(), |row, icon| {
            row.child(img(icon).flex_none().size(px(20.0)))
        })
        .child(
            div()
                .flex_auto()
                .min_w_0()
                .truncate()
                .child(item.name.clone()),
        )
        .when_some(item.shortcut, |row, shortcut| {
            row.child(
                div()
                    .flex_none()
                    .pl_4()
                    .text_color(rgb(theme::MUTED))
                    .child(shortcut.label(is_mac)),
            )
        })
        .map(|row| match item.mark {
            Mark::Check(true) => row.child(glyph(icon!("check-active"), theme::BRAND)),
            Mark::Rank(Some(rank)) => row.child(
                div()
                    .flex_none()
                    .size(px(20.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgba(theme::BRAND_DIM))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::BRAND_STRONG))
                    .child(rank.to_string()),
            ),
            Mark::Check(false) | Mark::Rank(None) => row,
        })
        .when(matches!(item.action, Action::Open(_)), |row| {
            row.child(glyph(icon!("chevron-right"), theme::MUTED))
        });
    div()
        .when(item.separated, |group| {
            group.child(div().h(px(1.0)).my_1().bg(rgb(theme::BORDER)))
        })
        .child(row)
}

/// The items of a list, which scrolls once it is as high as `tallest`.
fn list<V: MenuHost>(
    level: Level,
    menu: &Menu,
    tallest: Pixels,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let items = menu.items(level).unwrap_or_default();
    let rows: Vec<_> = (items.iter().enumerate())
        .map(|(i, item)| row(level, i, item, menu, cx).into_any_element())
        .collect();
    div()
        .id(match level {
            Level::Menu => "menu",
            Level::Submenu => "submenu",
        })
        .min_w(px(180.0))
        .max_w(px(320.0))
        .max_h(tallest)
        .overflow_y_scroll()
        .p(PADDING)
        .rounded(px(8.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .text_sm()
        .occlude()
        .when(level == Level::Submenu, |list| {
            list.on_hover(cx.listener(|shell, over: &bool, _, _| {
                if let (true, Some(menu)) = (*over, shell.menu()) {
                    menu.switching = None; // the mouse made it there
                }
            }))
        })
        .children(rows)
}

/// Covers the window: a click outside of what is above only closes it.
pub fn backdrop<V: MenuHost>(cx: &mut Context<V>) -> Div {
    let close = |button, area: Div, cx: &mut Context<V>| {
        area.on_mouse_down(
            button,
            cx.listener(|shell, _, window, cx| shell.dismiss_popup(window, cx)),
        )
    };
    let area = div().absolute().inset_0().occlude();
    let area = close(MouseButton::Left, area, cx);
    close(MouseButton::Right, area, cx)
}

/// The menu above its backdrop, which covers the window. A menu with its own window only
/// has the backdrop here.
pub fn overlay<V: MenuHost>(menu: &Menu, window: &Window, cx: &mut Context<V>) -> Div {
    let area = backdrop(cx);
    match menu.list.shown {
        Shown::Measuring => area.child(measured(Level::Menu, menu, window, cx)),
        Shown::Outside => area,
        Shown::Inside => {
            let items = motion::appear("menu-appears", items(menu, window, cx));
            area.child(placed(menu, items))
                .children(submenu(menu, window, cx))
        }
    }
}

/// How high a list may be in the window of the application.
fn tallest_inside(window: &Window) -> Pixels {
    window.viewport_size().height - MARGIN * 2.0
}

/// How high a list may be in its own window.
fn tallest_outside(window: &Window, cx: &App) -> Pixels {
    let screen = window.display(cx).map(|screen| screen.visible_bounds());
    let height = screen.map_or(window.viewport_size().height, |screen| screen.size.height);
    height - MARGIN * 2.0
}

/// Opens the window of a list, once it is measured in the one it belongs to.
fn measured<V: MenuHost>(
    level: Level,
    menu: &Menu,
    window: &Window,
    cx: &mut Context<V>,
) -> impl IntoElement {
    let host = cx.weak_entity();
    let id = menu.list(level).map(|list| list.id);
    let list = list(level, menu, tallest_outside(window, cx), cx);
    popup_window::measured(list.into_any_element(), move |size, window, cx| {
        if let Some(id) = id {
            let _ = host.update(cx, |host, cx| open(host, level, id, size, window, cx));
        }
    })
}

/// Opens the window of the list `id`, from `window`, unless it was already asked for.
fn open<V: MenuHost>(
    host: &mut V,
    level: Level,
    id: ListId,
    size: Size<Pixels>,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let Some(menu) = host.menu() else {
        return;
    };
    match menu.list_mut(level, id) {
        Some(list) if list.shown == Shown::Measuring => list.shown = Shown::Outside,
        _ => return,
    }
    let place = match level {
        Level::Menu => {
            menu.owner = Some(window.window_handle());
            menu._closing = vec![
                cx.observe_window_activation(window, |host: &mut V, window, cx| {
                    if !window.is_window_active() {
                        host.dismiss_popup(window, cx);
                    }
                }),
                cx.observe_window_bounds(window, |host: &mut V, window, cx| {
                    host.dismiss_popup(window, cx);
                }),
            ];
            match menu.origin {
                Origin::At(point) => Place {
                    anchor_rect: Bounds::new(point, gpui::size(px(1.0), px(1.0))),
                    anchor: PopupAnchor::TopLeft,
                    offset: Point::default(),
                    adjustment: PopupConstraintAdjustment::all(),
                },
                Origin::Under(field) => Place {
                    anchor_rect: field,
                    anchor: PopupAnchor::BottomLeft,
                    offset: Point::default(),
                    // Not flipped sideways: it would leave the field.
                    adjustment: PopupConstraintAdjustment::all()
                        .difference(PopupConstraintAdjustment::FLIP_X),
                },
            }
        }
        Level::Submenu => {
            let Some(beside) = menu.open.and_then(|index| menu.item_bounds(index)) else {
                return;
            };
            Place {
                anchor_rect: beside,
                anchor: PopupAnchor::TopRight,
                // The first item is at the height of the one that opens it.
                offset: point(Pixels::ZERO, -PADDING - px(1.0)),
                adjustment: PopupConstraintAdjustment::FLIP_X
                    | PopupConstraintAdjustment::SLIDE_X
                    | PopupConstraintAdjustment::SLIDE_Y
                    | PopupConstraintAdjustment::RESIZE_Y,
            }
        }
    };
    let view = cx.entity();
    let opening = popup_window::open(
        window.window_handle(),
        place,
        size,
        cx,
        move |window, cx| ListWindow::new(&view, level, id, window, cx),
    );
    cx.spawn(async move |host, cx| {
        let opened = opening.await;
        let wanted = host.update(cx, |host, cx| {
            let list = host.menu().and_then(|menu| menu.list_mut(level, id));
            let Some(list) = list else {
                return false;
            };
            if let Err(e) = &opened {
                if popup_window::may_open() {
                    warn!("cannot open the window of a menu: {e:#}");
                }
                list.shown = Shown::Inside;
                cx.notify();
            }
            true
        });
        // Closed before its window was there to know.
        if !wanted.unwrap_or(false)
            && let Ok(opened) = opened
        {
            let _ = opened.update(cx, |_, window, _| window.remove_window());
        }
    })
    .detach();
}

/// The root of the window of a list, which closes with it.
struct ListWindow<V> {
    host: WeakEntity<V>,
    level: Level,
    id: ListId,
    _host: Subscription,
}

impl<V: MenuHost> ListWindow<V> {
    fn new(
        host: &Entity<V>,
        level: Level,
        id: ListId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            host: host.downgrade(),
            level,
            id,
            _host: cx.observe_in(host, window, |list, host, window, cx| {
                let is_open = host.update(cx, |host, _| {
                    (host.menu()).is_some_and(|menu| menu.list_mut(list.level, list.id).is_some())
                });
                match is_open {
                    true => cx.notify(),
                    false => window.remove_window(),
                }
            }),
        }
    }
}

impl<V: MenuHost> Render for ListWindow<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (level, id) = (self.level, self.id);
        let content = self.host.upgrade().and_then(|host| {
            host.update(cx, |host, cx| {
                let menu = host.menu()?;
                let scroll = menu.list_mut(level, id)?.scroll.clone();
                let menu = &*menu;
                let list = list(level, menu, tallest_outside(window, cx), cx)
                    .size_full()
                    .track_scroll(&scroll);
                let measures = level == Level::Menu
                    && menu.open.is_some()
                    && menu.submenu_list.shown == Shown::Measuring;
                let submenu = measures.then(|| measured(Level::Submenu, menu, window, cx));
                Some(
                    div()
                        .size_full()
                        .child(motion::appear("list-appears", list))
                        .children(submenu),
                )
            })
        });
        div().size_full().children(content)
    }
}

/// The list of the items of the menu itself.
fn items<V: MenuHost>(menu: &Menu, window: &Window, cx: &mut Context<V>) -> Stateful<Div> {
    list(Level::Menu, menu, tallest_inside(window), cx).track_scroll(&menu.list.scroll)
}

/// Puts the items of `menu` where it was opened, within the window.
fn placed(menu: &Menu, items: impl IntoElement) -> Anchored {
    let anchored = match menu.origin {
        Origin::At(point) => anchored().position(point),
        Origin::Under(field) => anchored().attach(field, Anchor::BottomLeft),
    };
    anchored.snap_to_window_with_margin(MARGIN).child(items)
}

/// The submenu that is open, beside its item.
fn submenu<V: MenuHost>(menu: &Menu, window: &Window, cx: &mut Context<V>) -> Option<Anchored> {
    let index = menu.open?;
    let beside = menu.item_bounds(index)?;
    let list = list(Level::Submenu, menu, tallest_inside(window), cx)
        .track_scroll(&menu.submenu_list.scroll);
    Some(
        anchored()
            .attach(beside, Anchor::TopRight)
            // The first item is at the height of the one that opens it.
            .offset(point(Pixels::ZERO, -PADDING - px(1.0)))
            .snap_to_window_with_margin(MARGIN)
            // Each submenu appears, even right after another one.
            .child(motion::appear(("submenu-appears", index), list)),
    )
}

/// The menu of a view, which closes at once for the rest of the application, but is
/// still drawn while it fades away.
pub struct MenuSlot {
    /// What is drawn, open or on its way out.
    drawn: Option<Menu>,
    is_open: bool,
    presence: Presence,
}

impl Default for MenuSlot {
    fn default() -> Self {
        Self {
            drawn: None,
            is_open: false,
            presence: Presence::new(false),
        }
    }
}

impl MenuSlot {
    /// Opens `menu`, which appears from the start, in the place of any other.
    pub fn open(&mut self, menu: Menu) {
        self.drawn = Some(menu);
        self.is_open = true;
        self.presence.jump(false);
    }

    /// Returns whether a menu was open.
    pub fn close(&mut self) -> bool {
        std::mem::take(&mut self.is_open)
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    /// The menu that is open.
    pub fn get_mut(&mut self) -> Option<&mut Menu> {
        self.drawn.as_mut().filter(|_| self.is_open)
    }

    /// To be called for each picture of the window. Returns the menu above its
    /// backdrop, which covers the window. Once closed, it takes no click, and lets
    /// those around it through.
    pub fn layer<V: MenuHost>(&mut self, window: &Window, cx: &mut Context<V>) -> Option<Div> {
        let open = self.is_open;
        let shown = self.presence.follow(open, window, cx);
        if !open && shown <= 0.0 {
            self.drawn = None;
        }
        let menu = self.drawn.as_ref()?;
        let area = match open {
            true => backdrop(cx),
            false => div().absolute().inset_0(),
        };
        let items = motion::risen(div(), shown)
            .child(items(menu, window, cx))
            .when(!open, |items| {
                items.child(div().absolute().inset_0().occlude())
            });
        let submenu = submenu(menu, window, cx).filter(|_| open);
        Some(area.child(placed(menu, items)).children(submenu))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::language::Language;

    #[test]
    fn the_keyboard_skips_what_cannot_be_chosen() {
        let item = |enabled| Item::new("", Command::Quit).enabled(enabled);
        let items = [item(false), item(true), item(false), item(true)];
        assert_eq!(next_available(&items, None, false), Some(1));
        assert_eq!(next_available(&items, None, true), Some(3));
        assert_eq!(next_available(&items, Some(1), false), Some(3));
        assert_eq!(next_available(&items, Some(3), false), Some(1), "around");
        assert_eq!(next_available(&items, Some(1), true), Some(3), "around");
        assert_eq!(next_available(&[item(false)], None, false), None);
        assert_eq!(next_available(&[], None, true), None);
    }

    #[test]
    fn taking_a_rank_moves_up_those_chosen_after() {
        let item = |rank| {
            Item::ranked(
                "",
                Command::ToggleSearchLanguage(Language::from_tag("fr").unwrap()),
                rank,
            )
        };
        let mut items = vec![item(None), item(Some(1)), item(Some(2))];
        let ranks = |items: &[Item]| -> Vec<_> { items.iter().map(|item| item.mark).collect() };
        flip(&mut items, 1);
        assert_eq!(
            ranks(&items),
            [Mark::Rank(None), Mark::Rank(None), Mark::Rank(Some(1))]
        );
        flip(&mut items, 0);
        flip(&mut items, 1);
        assert_eq!(
            ranks(&items),
            [
                Mark::Rank(Some(2)),
                Mark::Rank(Some(3)),
                Mark::Rank(Some(1))
            ]
        );
    }
}
