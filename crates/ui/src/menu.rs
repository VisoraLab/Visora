//! A menu of commands, above everything else in the window.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Anchor, Anchored, Bounds, Context, Div, FontWeight, Image, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, Point, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Task, Window, anchored, div, img,
    point, prelude::FluentBuilder as _, px, rgb, rgba, size,
};

use crate::command::Command;
use crate::controls::Reachable as _;
use crate::controls::glyph;
use crate::icons::{icon, two_tone};
use crate::motion::{self, Presence};
use crate::tooltip::tooltip;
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
        match self {
            Self::Key(key) => key.into(),
            Self::Secondary(key) if is_mac => format!("⌘{key}").into(),
            Self::Secondary(key) => format!("Ctrl + {key}").into(),
            Self::SecondaryShift(key) if is_mac => format!("⇧⌘{key}").into(),
            Self::SecondaryShift(key) => format!("Ctrl + Shift + {key}").into(),
            Self::Shift(key) if is_mac => format!("⇧{key}").into(),
            Self::Shift(key) => format!("Shift + {key}").into(),
            Self::Alt(key) if is_mac => format!("⌥{key}").into(),
            Self::Alt(key) => format!("Alt + {key}").into(),
        }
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
    pub fn about(mut self, about: Option<&'static str>) -> Self {
        self.about = about.map(SharedString::from);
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

pub struct Menu {
    /// Where its corner is, in the window.
    position: Point<Pixels>,
    items: Vec<Item>,
    /// The item whose submenu is open.
    open: Option<usize>,
    /// Closes the submenu, or opens another one, unless the mouse reaches it.
    switching: Option<Task<()>>,
    /// Knows where the items are.
    scroll: ScrollHandle,
    /// The height of an item.
    row: Pixels,
}

impl Menu {
    pub fn new(position: Point<Pixels>, items: Vec<Item>, input: Input) -> Self {
        Self {
            position,
            items,
            open: None,
            switching: None,
            scroll: ScrollHandle::new(),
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

    /// Opens the submenu of an item instead of the current one. Only closes
    /// the current one if the item has none.
    pub fn open<V: MenuHost>(&mut self, index: usize, cx: &mut Context<V>) {
        self.switching = None;
        self.open = self.submenu(index).is_some().then_some(index);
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

    /// The mouse is over an item of the menu, not of its submenu.
    fn item_hovered<V: MenuHost>(&mut self, index: usize, cx: &mut Context<V>) {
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

    /// Where an item was last drawn, in the window, as wide as the menu.
    fn item_bounds(&self, index: usize) -> Option<Bounds<Pixels>> {
        let item = self.scroll.bounds_for_item(index)?;
        let menu = self.scroll.bounds();
        // Without the line above it.
        let top = item.bottom() - self.row + self.scroll.offset().y;
        Some(Bounds::new(
            point(menu.left(), top),
            size(menu.size.width, self.row),
        ))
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
    is_open: bool,
    height: Pixels,
    cx: &mut Context<V>,
) -> impl IntoElement {
    let is_mac = cx.platform_info().is_mac();
    let row = div()
        .id(index)
        .h(height)
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(6.0))
        .when(is_open, |row| row.bg(rgb(theme::SURFACE_300)))
        .when(level == Level::Menu, |row| {
            row.on_hover(cx.listener(move |shell, over: &bool, _, cx| {
                if let (true, Some(menu)) = (*over, shell.menu()) {
                    menu.item_hovered(index, cx);
                }
            }))
        })
        .map(|row| match &item.action {
            Action::Unavailable => row.opacity(0.5),
            Action::Run(command) => {
                let command = command.clone();
                row.cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                    .reachable()
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.close_popup(window, cx);
                        shell.run(command.clone(), window, cx);
                    }))
            }
            Action::Toggle(command) => {
                let command = command.clone();
                row.cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                    .reachable()
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.run(command.clone(), window, cx);
                        if let Some(menu) = shell.menu() {
                            menu.flip(level, index, cx);
                        }
                    }))
            }
            Action::Open(_) => row
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                .reachable()
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if let Some(menu) = shell.menu() {
                        menu.open(index, cx);
                    }
                })),
        })
        .when_some(item.about.clone(), |row, about| row.tooltip(tooltip(about)))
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

fn list<V: MenuHost>(
    level: Level,
    items: &[Item],
    open: Option<usize>,
    scroll: Option<&ScrollHandle>,
    height: Pixels,
    window: &Window,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let rows: Vec<_> = (items.iter().enumerate())
        .map(|(i, item)| row(level, i, item, open == Some(i), height, cx).into_any_element())
        .collect();
    div()
        .id(match level {
            Level::Menu => "menu",
            Level::Submenu => "submenu",
        })
        .min_w(px(180.0))
        .max_w(px(320.0))
        // It scrolls in a small window.
        .max_h(window.viewport_size().height - MARGIN * 2.0)
        .overflow_y_scroll()
        .when_some(scroll, |list, scroll| list.track_scroll(scroll))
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

/// The menu above its backdrop, which covers the window.
pub fn overlay<V: MenuHost>(menu: &Menu, window: &Window, cx: &mut Context<V>) -> Div {
    let items = motion::appear("menu-appears", items(menu, window, cx));
    backdrop(cx)
        .child(placed(menu, items))
        .children(submenu(menu, window, cx))
}

/// The list of the items of the menu itself.
fn items<V: MenuHost>(menu: &Menu, window: &Window, cx: &mut Context<V>) -> Stateful<Div> {
    list(
        Level::Menu,
        &menu.items,
        menu.open,
        Some(&menu.scroll),
        menu.row,
        window,
        cx,
    )
}

/// Puts the items of `menu` where it was opened, within the window.
fn placed(menu: &Menu, items: impl IntoElement) -> Anchored {
    anchored()
        .position(menu.position)
        .snap_to_window_with_margin(MARGIN)
        .child(items)
}

/// The submenu that is open, beside its item.
fn submenu<V: MenuHost>(menu: &Menu, window: &Window, cx: &mut Context<V>) -> Option<Anchored> {
    let index = menu.open?;
    let items = menu.submenu(index)?;
    let beside = menu.item_bounds(index)?;
    let list = list(Level::Submenu, items, None, None, menu.row, window, cx);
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
