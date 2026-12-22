//! The lines of the panel, each with a value that the user can change.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, Div, Entity, InteractiveElement as _, ParentElement as _, Pixels, Point,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
    prelude::FluentBuilder as _, px, rgb,
};

use crate::controls::{self, Drags, Slider, glyph};
use crate::icons::icon;
use crate::language::Language;
use crate::menu::Item;
use crate::online_subtitles::RequestField;
use crate::shell::Command;
use crate::subtitle_options::SubtitleField;
use crate::text_field::TextField;
use crate::theme;
use crate::video_options::ColorField;
use crate::view::PlayerView;

/// The slider of a delay goes that far on both sides, in seconds.
const DELAY: f64 = 10.0;
const DELAY_STEP: f64 = 0.1;

/// A view with values to type, or to choose in a menu.
pub trait Form: Sized + 'static {
    /// Tells the values to type apart.
    type Typed: Copy + PartialEq + 'static;

    /// Lets the user type a value.
    fn type_value(&mut self, typed: Self::Typed, window: &mut Window, cx: &mut Context<Self>);

    /// Opens a menu with its corner there.
    fn choose(&mut self, items: Vec<Item>, at: Point<Pixels>, cx: &mut Context<Self>);
}

/// A value that the user can type in the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    Speed,
    AudioDelay,
    Color(ColorField),
    Subtitles(SubtitleField),
    /// What to search subtitles for on the internet.
    Online(RequestField),
}

/// The value being typed.
#[derive(Clone)]
pub struct Typing<T = Typed> {
    pub typed: T,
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

/// What a place of a slider means, from 0 to 1.
pub fn value_at(place: f32, from: f64, to: f64, step: f64) -> f64 {
    let value = from + f64::from(place) * (to - from);
    (value / step).round() * step + 0.0 // not -0
}

/// The place of a value on a slider, at its end if it is further.
pub fn place(value: f64, from: f64, to: f64) -> f32 {
    ((value - from) / (to - from)).clamp(0.0, 1.0) as f32
}

/// The delay at a place of its slider.
pub fn delay_at(place: f32) -> f64 {
    value_at(place, -DELAY, DELAY, DELAY_STEP)
}

pub fn delay_text(delay: f64) -> SharedString {
    format!("{delay:.3} s").into()
}

pub fn delay_slider(kind: Slider, delay: f64, cx: &mut Context<PlayerView>) -> Div {
    let look = controls::track_from(0.5, place(delay, -DELAY, DELAY));
    div().child(slider(kind, look, cx)).child(
        div()
            .flex()
            .justify_between()
            .text_xs()
            .text_color(rgb(theme::MUTED))
            .children(["-10 s", "0 s", "+10 s"]),
    )
}

pub fn slider<V: Drags>(kind: V::Slider, look: Div, cx: &mut Context<V>) -> Div {
    // The mark goes past the ends.
    (div().px_2()).child(controls::slider(kind, look, cx.entity()))
}

/// The name of a group of rows.
pub fn section(name: &'static str) -> Div {
    div()
        .h(px(32.0))
        .flex()
        .items_center()
        .text_color(rgb(theme::MUTED))
        .child(name)
}

pub fn separator() -> Div {
    div().h(px(1.0)).my_2().bg(rgb(theme::BORDER))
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

/// Buttons side by side, one of which is on. Each has its name, whether it is that
/// one, and what `choose` is given once clicked.
pub fn segments<V: 'static, T: Copy + 'static, const N: usize>(
    choices: [(&'static str, bool, T); N],
    cx: &mut Context<V>,
    choose: fn(&mut V, T, &mut Window, &mut Context<V>),
) -> Div {
    div()
        .flex()
        .gap_1()
        .children(choices.map(|(name, on, value)| {
            div()
                .id(name)
                .flex_1()
                .h(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(rgb(theme::SURFACE_100))
                .border_1()
                .map(|button| match on {
                    true => button
                        .border_color(rgb(theme::BRAND))
                        .text_color(rgb(theme::BRAND)),
                    false => button
                        .border_color(rgb(theme::BORDER))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                        .on_click(
                            cx.listener(move |view, _, window, cx| choose(view, value, window, cx)),
                        ),
                })
                .child(name)
        }))
}

/// A box with a value that the user can change.
/// The box of a value to type or choose.
pub fn field(id: &'static str) -> Stateful<Div> {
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
pub fn typed_field<V: Form>(
    id: &'static str,
    typed: V::Typed,
    value: SharedString,
    typing: Option<&Typing<V::Typed>>,
    cx: &mut Context<V>,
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
pub fn dropdown<V: Form>(
    id: &'static str,
    value: SharedString,
    items: impl Fn(&App) -> Vec<Item> + 'static,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let field = field(id)
        .w(px(144.0))
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
        .child(div().flex_1().min_w_0().truncate().child(value))
        .child(glyph(icon!("chevron-down"), theme::MUTED));
    opens_menu(field, items, cx)
}

/// Chooses the language of a kind of tracks.
pub fn language<V: Form>(
    id: &'static str,
    current: Option<Language>,
    unset: Unset,
    change: fn(Option<Language>) -> Command,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let unset = unset.name();
    let name = current.map_or(unset.clone(), |language| language.name().into());
    let items = move |_: &App| {
        let choice = |name: SharedString, language| {
            Item::new(name, change(language)).checked(language == current)
        };
        let known = Language::all().map(|language| choice(language.name().into(), Some(language)));
        std::iter::once(choice(unset.clone(), None))
            .chain(known)
            .collect()
    };
    dropdown(id, name, items, cx)
}

/// What a language that is not chosen means.
#[derive(Debug, Clone, Copy)]
pub enum Unset {
    /// The language the media was made in.
    Original,
    /// That of the system.
    System,
}

impl Unset {
    fn name(self) -> SharedString {
        match self {
            Self::Original => "Original".into(),
            Self::System => {
                let names: Vec<_> = Language::preferred()
                    .into_iter()
                    .map(Language::name)
                    .collect();
                match names.is_empty() {
                    true => "System".into(),
                    false => format!("System ({})", names.join(", ")).into(),
                }
            }
        }
    }
}

/// Shows a colour, and opens a menu below once clicked.
pub fn swatch<V: Form>(
    id: &'static str,
    color: u32,
    items: impl Fn(&App) -> Vec<Item> + 'static,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    opens_menu(field(id).w(px(28.0)).bg(rgb(color)), items, cx)
}

/// `items` are only listed then.
fn opens_menu<V: Form>(
    element: Stateful<Div>,
    items: impl Fn(&App) -> Vec<Item> + 'static,
    cx: &mut Context<V>,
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
        .on_click(cx.listener(move |view, _, _, cx| {
            view.choose(items(cx), bounds.get().bottom_left(), cx);
        }))
        .child(measure.absolute().inset_0())
}
