//! The settings, over the whole screen: a first page with the sections, whose pages
//! slide in over it, and the choices of a setting over them. They only change the
//! same [`Settings`] as on the desktop, which the player follows, and the folders of
//! the library.

mod about;
mod choices;
mod pages;

use std::rc::Rc;

use common::settings::Settings;
use common::state::State;
use gpui::{
    AnyElement, Context, Entity, EventEmitter, IntoElement, Pixels, Render, ScrollHandle,
    SharedString, Task, Window, div, prelude::*, px, rgb,
};
use ui::controls::CONFIRM_WITHIN;
use ui::controls::glyph;
use ui::icons::icon;
use ui::motion::Presence;
use ui::store::{self, Store};
use ui::update::Updater;

use self::choices::{Choice, Mark};
use self::pages::Section;
use crate::size;

/// How far the page below moves to the left while another slides over it, as a
/// share of the width.
const PARALLAX: f32 = 0.3;

/// Sent to the view that shows the page.
pub enum SettingsEvent {
    Closed,
    /// To the OpenSubtitles account, or out of it.
    SignIn,
    /// Asks the user for a folder to add to the library.
    AddFolder,
    /// What the update found changes, and its button to install it.
    ShowUpdate,
}

/// A page over the first one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Section(Section),
    Choice(Choice),
    About,
}

/// A page over the first one, on its way in, shown, or on its way out.
struct Layer {
    page: Page,
    /// `false` once the user went back, while it slides out.
    shown: bool,
    presence: Presence,
    /// Kept while a page above covers it, which forgets it otherwise.
    scroll: ScrollHandle,
}

/// What a button erases once tapped twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reset {
    All,
    Section(Section),
}

pub struct SettingsPage {
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
    updater: Entity<Updater>,
    /// Over the first page, the last on top.
    layers: Vec<Layer>,
    /// Where the first page is scrolled.
    home_scroll: ScrollHandle,
    /// The button tapped once, which forgets it after a while.
    confirming: Option<(Reset, Task<()>)>,
    /// Those of the system, read once the page of the font is opened.
    fonts: Rc<[SharedString]>,
}

impl SettingsPage {
    pub fn new(
        state: Entity<Store<State>>,
        settings: Entity<Store<Settings>>,
        updater: Entity<Updater>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            settings,
            updater,
            layers: Vec::new(),
            home_scroll: ScrollHandle::new(),
            confirming: None,
            fonts: Rc::new([]),
        }
    }

    /// Goes back to the page below. `false` on the first page, which the caller
    /// closes.
    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(layer) = self.layers.iter_mut().rev().find(|layer| layer.shown) else {
            return false;
        };
        layer.shown = false;
        self.confirming = None;
        cx.notify();
        true
    }

    /// Slides `page` in over the current one.
    fn open(&mut self, page: Page, cx: &mut Context<Self>) {
        if page == Page::Choice(Choice::Font) && self.fonts.is_empty() {
            self.fonts = ui::fonts::font_names(cx).into();
        }
        // One still on its way out would be drawn below the new one.
        self.layers.retain(|layer| layer.shown);
        self.layers.push(Layer {
            page,
            shown: true,
            presence: Presence::wide(false),
            scroll: ScrollHandle::new(),
        });
        self.confirming = None;
        cx.notify();
    }

    fn change(
        &mut self,
        cx: &mut Context<Self>,
        change: impl Fn(&mut Settings) + Send + Sync + 'static,
    ) {
        store::update(&self.settings, cx, change);
    }

    /// Asks for a second tap, then erases.
    fn erase(&mut self, what: Reset, cx: &mut Context<Self>) {
        let confirmed = matches!(self.confirming.take(), Some((asked, _)) if asked == what);
        if confirmed {
            self.change(cx, move |settings| match what {
                Reset::All => *settings = Settings::default(),
                Reset::Section(section) => {
                    if let Some(reset) = section.reset() {
                        reset(settings);
                    }
                }
            });
        } else {
            let timeout = cx.spawn(async move |page, cx| {
                cx.background_executor().timer(CONFIRM_WITHIN).await;
                let _ = page.update(cx, |page, cx| {
                    page.confirming = None;
                    cx.notify();
                });
            });
            self.confirming = Some((what, timeout));
        }
        cx.notify();
    }

    /// The bar and the lines of a page: the first one if `page` is `None`.
    fn page(
        &mut self,
        page: Option<Page>,
        scroll: &ScrollHandle,
        settings: &Settings,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let safe = window.insets().safe_area;
        let (id, title, rows): (SharedString, SharedString, _) = match page {
            None => ("settings-home".into(), "Settings".into(), self.home(cx)),
            Some(Page::Section(section)) => (
                format!("section-{}", section.name()).into(),
                section.name().into(),
                self.section(section, settings, cx),
            ),
            Some(Page::Choice(choice)) => (
                format!("choice-{}", choice.title()).into(),
                choice.title().into(),
                self.choice(choice, settings, cx),
            ),
            Some(Page::About) => ("about".into(), "About".into(), self.about()),
        };
        let first = page.is_none();
        div()
            .size_full()
            .flex()
            .flex_col()
            .pt(safe.top)
            .pb(safe.bottom)
            .pl(safe.left)
            .pr(safe.right)
            .bg(rgb(theme::SURFACE_100))
            .text_color(rgb(theme::INK))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(size::BAR)
                    .px_1()
                    .child(
                        div()
                            .id("back")
                            .size(size::TOUCH)
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .active(|style| style.bg(rgb(theme::SURFACE_300)))
                            .on_click(cx.listener(move |page, _, _, cx| match first {
                                true => cx.emit(SettingsEvent::Closed),
                                false => {
                                    page.back(cx);
                                }
                            }))
                            .child(glyph(icon!("arrow-left"), theme::INK).size(size::ICON)),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_xl().child(title)),
            )
            .child(
                div()
                    .id(id)
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .pb_4()
                    .children(rows),
            )
    }

    /// The sections, then what the application is.
    fn home(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let sections = Section::ALL.map(|section| {
            let opens = Page::Section(section);
            self.opener(section.name(), section.icon(), opens, cx)
        });
        let about = self.opener("About", icon!("info"), Page::About, cx);
        let separator = div()
            .my_2()
            .h(px(1.0))
            .bg(rgb(theme::BORDER))
            .into_any_element();
        sections.into_iter().chain([separator, about]).collect()
    }

    /// A line of the first page, which opens `page`.
    fn opener(
        &self,
        name: &'static str,
        icon: &'static [u8],
        page: Page,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        row(name)
            .on_click(cx.listener(move |settings, _, _, cx| settings.open(page, cx)))
            .child(glyph(icon, theme::MUTED).size(size::ROW_ICON))
            .child(div().flex_1().child(name))
            .child(glyph(icon!("chevron-right"), theme::MUTED).size(size::ROW_ICON))
            .into_any_element()
    }

    /// The values of `choice`: a tap chooses one and goes back, or, among several
    /// that can be chosen, adds it or takes it away.
    fn choice(
        &mut self,
        choice: Choice,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let choosables = choice.choosables(settings, &self.fonts);
        let rows = choosables
            .into_iter()
            .enumerate()
            .map(|(index, choosable)| {
                // What is chosen stands out in orange.
                let checked = match choosable.mark {
                    Mark::Check(checked) => checked,
                    Mark::Rank(rank) => rank.is_some(),
                };
                let mark = match choosable.mark {
                    Mark::Check(true) => Some(
                        glyph(icon!("check-active"), theme::BRAND)
                            .size(size::ROW_ICON)
                            .into_any_element(),
                    ),
                    Mark::Rank(Some(rank)) => Some(rank.to_string().into_any_element()),
                    Mark::Check(false) | Mark::Rank(None) => None,
                };
                let (mark_kind, change) = (choosable.mark, choosable.change);
                row(("choosable", index))
                    .on_click(cx.listener(move |page, _, _, cx| {
                        let change = change.clone();
                        page.change(cx, move |settings| change(settings));
                        if let Mark::Check(_) = mark_kind {
                            page.back(cx);
                        }
                    }))
                    .child(
                        div()
                            .w(size::ROW_ICON)
                            .flex()
                            .justify_center()
                            .text_color(rgb(theme::BRAND))
                            .children(mark),
                    )
                    .when_some(choosable.swatch, |row, color| row.child(swatch(color.0)))
                    .child(
                        div()
                            .flex_1()
                            .when(checked, |name| name.text_color(rgb(theme::BRAND)))
                            .child(choosable.name),
                    )
                    .into_any_element()
            });
        rows.collect()
    }
}

impl EventEmitter<SettingsEvent> for SettingsPage {}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings.read(cx).data().clone();
        let width = window.viewport_size().width;
        // How much of each page is shown, the first one entirely, and those that left
        // forgotten.
        let mut shown = vec![(None, 1.0, self.home_scroll.clone())];
        for layer in &mut self.layers {
            let amount = layer.presence.follow(layer.shown, window, cx);
            shown.push((Some(layer.page), amount, layer.scroll.clone()));
        }
        let mut amounts = shown.iter().skip(1).map(|&(_, amount, _)| amount);
        self.layers.retain(|layer| {
            amounts
                .next()
                .is_some_and(|amount| layer.shown || amount > 0.0)
        });
        shown.retain(|&(page, amount, _)| page.is_none() || amount > 0.0);
        // Those below one that covers everything are not drawn.
        let first = (shown.iter())
            .rposition(|&(_, amount, _)| amount >= 1.0)
            .unwrap_or(0);
        let pages: Vec<_> = (first..shown.len())
            .map(|index| {
                let (page, amount, scroll) = shown[index].clone();
                let above = shown.get(index + 1).map_or(0.0, |&(_, amount, _)| amount);
                let left = offset(width, amount, above);
                div()
                    .id(("layer", index))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(left)
                    .w(width)
                    .occlude()
                    .child(self.page(page, &scroll, &settings, window, cx))
            })
            .collect();
        div()
            .id("settings")
            .occlude()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(theme::SURFACE_100))
            .children(pages)
    }
}

/// Where the left edge of a page is, in from the right as `amount` goes to 1, and
/// pushed to the left as the page `above` comes in.
fn offset(width: Pixels, amount: f32, above: f32) -> Pixels {
    width * (1.0 - amount) - width * (PARALLAX * above)
}

fn heading(name: &'static str) -> AnyElement {
    div()
        .px_4()
        .pt_6()
        .pb_2()
        .text_sm()
        .text_color(rgb(theme::BRAND))
        .child(name)
        .into_any_element()
}

fn row(id: impl Into<gpui::ElementId>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .min_h(size::ROW)
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
}

/// A colour, in a small circle.
fn swatch(color: u32) -> gpui::Div {
    div()
        .flex_none()
        .size(px(24.0))
        .rounded_full()
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(color))
}
