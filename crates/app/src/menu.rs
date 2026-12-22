//! A menu of commands, above everything else in the window.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Anchor, Bounds, Context, Div, Image, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, Point, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Task, Window, anchored, div, img, point,
    prelude::FluentBuilder as _, px, rgb, size,
};

use crate::controls::glyph;
use crate::icons::{icon, two_tone};
use crate::motion;
use crate::shell::{Command, Shell};
use crate::theme;

/// Height of an item.
const ROW: Pixels = px(28.0);
/// Between a menu and the edges of the window.
const MARGIN: Pixels = px(8.0);
/// Around the items of a menu.
const PADDING: Pixels = px(4.0);
/// How long the mouse stays on another item before the submenu closes: it
/// crosses some on its way to the submenu.
const SWITCH_AFTER: Duration = Duration::from_millis(150);

/// Keys that do the same as an item.
#[derive(Debug, Clone, Copy)]
pub enum Shortcut {
    Key(&'static str),
    /// With Ctrl, or Cmd on a Mac.
    Secondary(&'static str),
    /// With Shift and Ctrl, or Cmd on a Mac.
    SecondaryShift(&'static str),
    Shift(&'static str),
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

#[derive(Debug, Clone)]
pub struct Item {
    name: SharedString,
    action: Action,
    icon: Option<Arc<Image>>,
    shortcut: Option<Shortcut>,
    checked: bool,
    separated: bool,
}

impl Item {
    pub fn new(name: impl Into<SharedString>, command: Command) -> Self {
        Self::with_action(name, Action::Run(command))
    }

    /// One of several choices that can all be made: the menu stays open.
    pub fn toggle(name: impl Into<SharedString>, command: Command) -> Self {
        Self::with_action(name, Action::Toggle(command))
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
            checked: false,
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

    /// Marks what is chosen or active.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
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
}

impl Menu {
    pub fn new(position: Point<Pixels>, items: Vec<Item>) -> Self {
        Self {
            position,
            items,
            open: None,
            switching: None,
            scroll: ScrollHandle::new(),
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
    pub fn open(&mut self, index: usize, cx: &mut Context<Shell>) {
        self.switching = None;
        self.open = self.submenu(index).is_some().then_some(index);
        cx.notify();
    }

    /// Checks an item that was not, or unchecks it.
    fn flip(&mut self, level: Level, index: usize, cx: &mut Context<Shell>) {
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
        if let Some(item) = items.and_then(|items| items.get_mut(index)) {
            item.checked = !item.checked;
            cx.notify();
        }
    }

    /// The mouse is over an item of the menu, not of its submenu.
    fn item_hovered(&mut self, index: usize, cx: &mut Context<Shell>) {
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
        let top = item.bottom() - ROW + self.scroll.offset().y;
        Some(Bounds::new(
            point(menu.left(), top),
            size(menu.size.width, ROW),
        ))
    }
}

/// Whether a list is the menu itself or what an item of it opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Menu,
    Submenu,
}

/// An item of a list, and the line above it.
fn row(
    level: Level,
    index: usize,
    item: &Item,
    is_open: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let is_mac = cx.platform_info().is_mac();
    let row = div()
        .id(index)
        .h(ROW)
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
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.close_popup(cx);
                        shell.run(command.clone(), window, cx);
                    }))
            }
            Action::Toggle(command) => {
                let command = command.clone();
                row.cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::SURFACE_300)))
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
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if let Some(menu) = shell.menu() {
                        menu.open(index, cx);
                    }
                })),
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
        .when(item.checked, |row| {
            row.child(glyph(icon!("check-active"), theme::BRAND))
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

fn list(
    level: Level,
    items: &[Item],
    open: Option<usize>,
    scroll: Option<&ScrollHandle>,
    window: &Window,
    cx: &mut Context<Shell>,
) -> Stateful<Div> {
    let rows: Vec<_> = (items.iter().enumerate())
        .map(|(i, item)| row(level, i, item, open == Some(i), cx).into_any_element())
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
pub fn backdrop(cx: &mut Context<Shell>) -> Div {
    let close = |button, area: Div, cx: &mut Context<Shell>| {
        area.on_mouse_down(button, cx.listener(|shell, _, _, cx| shell.close_popup(cx)))
    };
    let area = div().absolute().inset_0().occlude();
    let area = close(MouseButton::Left, area, cx);
    close(MouseButton::Right, area, cx)
}

pub fn overlay(menu: &Menu, window: &Window, cx: &mut Context<Shell>) -> impl IntoElement {
    let submenu = menu.open.and_then(|index| {
        let items = menu.submenu(index)?;
        let beside = menu.item_bounds(index)?;
        let list = list(Level::Submenu, items, None, None, window, cx);
        Some(
            anchored()
                .attach(beside, Anchor::TopRight)
                // The first item is at the height of the one that opens it.
                .offset(point(Pixels::ZERO, -PADDING - px(1.0)))
                .snap_to_window_with_margin(MARGIN)
                // Each submenu appears, even right after another one.
                .child(motion::appear(("submenu-appears", index), list)),
        )
    });
    backdrop(cx)
        .child(
            anchored()
                .position(menu.position)
                .snap_to_window_with_margin(MARGIN)
                .child(motion::appear(
                    "menu-appears",
                    list(
                        Level::Menu,
                        &menu.items,
                        menu.open,
                        Some(&menu.scroll),
                        window,
                        cx,
                    ),
                )),
        )
        .children(submenu)
}
