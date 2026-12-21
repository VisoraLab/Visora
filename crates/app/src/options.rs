//! The lines of the panel, each with a value that the user can change.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, Div, Entity, InteractiveElement as _, ParentElement as _, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
    prelude::FluentBuilder as _, px, rgb,
};

use crate::controls::{self, glyph};
use crate::icons::icon;
use crate::menu::Item;
use crate::subtitle_options::SubtitleField;
use crate::text_field::TextField;
use crate::theme;
use crate::view::{PlayerEvent, PlayerView};

/// A value that the user can type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    Speed,
    Subtitles(SubtitleField),
}

/// The value being typed.
#[derive(Clone)]
pub struct Typing {
    pub typed: Typed,
    pub field: Entity<TextField>,
}

/// The number in what the user typed, with or without its unit.
pub fn number(text: &str) -> Option<f64> {
    let is_unit = |c: char| c.is_alphabetic() || c.is_whitespace() || matches!(c, '×' | '%');
    let number: f64 = (text.trim().trim_end_matches(is_unit))
        .replace(',', ".")
        .parse()
        .ok()?;
    number.is_finite().then_some(number)
}

pub fn row(name: &'static str) -> Div {
    div()
        .min_h(px(36.0))
        .flex()
        .items_center()
        .gap_2()
        .child(div().flex_1().min_w_0().truncate().child(name))
}

/// An option to turn on or off.
pub fn switch_row(
    name: &'static str,
    on: bool,
    enabled: bool,
    cx: &mut Context<PlayerView>,
    toggle: impl Fn(&mut PlayerView, &mut Window, &mut Context<PlayerView>) + 'static,
) -> Stateful<Div> {
    row(name)
        .id(name)
        .child(controls::switch(on))
        .map(|row| match enabled {
            true => row
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, window, cx| toggle(view, window, cx))),
            false => row.opacity(0.5),
        })
}

/// A box with a value that the user can change.
fn field(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(28.0))
        .px_2()
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_100))
}

/// Shows `value`, and lets the user type another one once clicked.
pub fn typed_field(
    id: &'static str,
    typed: Typed,
    value: SharedString,
    typing: Option<&Typing>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let typing = typing.filter(|typing| typing.typed == typed);
    field(id).w(px(80.0)).map(|field| match typing {
        Some(typing) => field.child(typing.field.clone()),
        None => field
            .cursor_text()
            .on_click(cx.listener(move |view, _, window, cx| view.type_value(typed, window, cx)))
            .child(value),
    })
}

/// Shows `value`, and opens a menu below once clicked.
pub fn dropdown(
    id: &'static str,
    value: SharedString,
    items: impl Fn(&App) -> Vec<Item> + 'static,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let field = field(id)
        .w(px(144.0))
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
        .child(div().flex_1().min_w_0().truncate().child(value))
        .child(glyph(icon!("chevron-down"), theme::MUTED));
    opens_menu(field, items, cx)
}

/// Shows a colour, and opens a menu below once clicked.
pub fn swatch(
    id: &'static str,
    color: u32,
    items: impl Fn(&App) -> Vec<Item> + 'static,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    opens_menu(field(id).w(px(28.0)).bg(rgb(color)), items, cx)
}

/// `items` are only listed then.
fn opens_menu(
    element: Stateful<Div>,
    items: impl Fn(&App) -> Vec<Item> + 'static,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let bounds = Rc::new(Cell::new(Bounds::default()));
    let measure = canvas(
        {
            let bounds = bounds.clone();
            move |drawn, _, _| bounds.set(drawn)
        },
        |_, (), _, _| {},
    );
    element
        .relative()
        .cursor_pointer()
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(PlayerEvent::Choose {
                items: items(cx),
                at: bounds.get().bottom_left(),
            });
        }))
        .child(measure.absolute().inset_0())
}
