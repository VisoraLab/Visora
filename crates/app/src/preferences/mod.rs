//! All the settings, by page, over the rest of the window.

mod graph;
mod pages;
mod quantity;
mod undo;

use std::time::Duration;

use gpui::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, Render, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px, relative, rgb,
};

use crate::controls::{Drags, button, glyph};
use crate::icons::icon;
use crate::menu::Item;
use crate::motion;
use crate::online_subtitles::account::{self, SignedIn};
use crate::options::{Form, Typing};
use crate::settings::{EqualizerSettings, PlaybackSettings, Settings};
use crate::shell::Command;
use crate::state::State;
use crate::store::{self, Store};
use crate::subtitle_options::{Edit, SubtitleField, SubtitleSlider};
use crate::text_field::{FieldEvent, TextField};
use crate::theme;
use pages::{AccountView, Builder, Control, Group, Line, erase_button};
use quantity::Quantity;
use undo::Undo;

/// Width of the window that this card does not exceed.
pub const WIDTH: Pixels = px(1048.0);
pub const HEIGHT: Pixels = px(865.0);
const SIDEBAR: Pixels = px(216.0);
/// Width of what changes a setting, on the right of its name.
const CONTROL: Pixels = px(320.0);
/// How long the user has to confirm.
const CONFIRM_WITHIN: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Interface,
    Privacy,
    Playback,
    Video,
    Audio,
    Subtitles,
    Controls,
    Library,
}

impl Page {
    /// By group of the sidebar.
    const GROUPS: [(&str, &[Self]); 3] = [
        ("App", &[Self::General, Self::Interface, Self::Privacy]),
        (
            "Media",
            &[Self::Playback, Self::Video, Self::Audio, Self::Subtitles],
        ),
        ("System", &[Self::Controls, Self::Library]),
    ];

    fn all() -> impl Iterator<Item = Self> {
        (Self::GROUPS.into_iter()).flat_map(|(_, pages)| pages.iter().copied())
    }

    fn name(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Interface => "Interface",
            Self::Privacy => "Privacy",
            Self::Playback => "Playback",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::Subtitles => "Subtitles",
            Self::Controls => "Controls",
            Self::Library => "Library",
        }
    }

    /// Gives their first value to the settings of the page. `None` for the page
    /// that already resets all of them.
    fn reset(self) -> Option<fn(&mut Settings)> {
        Some(match self {
            Self::General => return None,
            Self::Interface => |settings| settings.window = Default::default(),
            Self::Privacy => {
                |settings| settings.history.remember = Settings::default().history.remember
            }
            Self::Playback => |settings| {
                settings.history.resume = Settings::default().history.resume;
                settings.repeat = Default::default();
                settings.playback = PlaybackSettings {
                    statistics: settings.playback.statistics, // on the general page
                    visualizer: settings.playback.visualizer, // with the sound
                    ..Default::default()
                };
            },
            Self::Video => |settings| {
                settings.video = Default::default();
                settings.picture = Default::default();
            },
            Self::Audio => |settings| {
                settings.audio = Default::default();
                settings.playback.visualizer = Default::default();
            },
            Self::Subtitles => |settings| settings.subtitles = Default::default(),
            Self::Controls => |settings| settings.controls = Default::default(),
            Self::Library => |settings| {
                let library = Settings::default().library;
                settings.library.folders_full = library.folders_full;
                settings.library.folders_panel = library.folders_panel;
                settings.library.recent = library.recent;
            },
        })
    }

    fn icon(self) -> &'static [u8] {
        match self {
            Self::General => icon!("settings"),
            Self::Interface => icon!("interface"),
            Self::Privacy => icon!("privacy"),
            Self::Playback => icon!("playback"),
            Self::Video => icon!("video"),
            Self::Audio => icon!("audio"),
            Self::Subtitles => icon!("subtitles"),
            Self::Controls => icon!("hotkeys"),
            Self::Library => icon!("folder"),
        }
    }
}

/// What the mouse can drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slider {
    Quantity(Quantity),
    Subtitles(SubtitleSlider),
}

/// What the user can type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    Quantity(Quantity),
    Subtitles(SubtitleField),
}

/// Where to go among the changes of the equalizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Undo,
    Redo,
}

/// What the account section tells, besides who is signed in.
#[derive(Debug, Clone, Default)]
pub enum AccountNews {
    #[default]
    Nothing,
    SigningIn,
    Failed(SharedString),
    SignedIn(SignedIn),
}

/// What cannot be undone: asks for a second click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Erase {
    Settings,
    /// Only those of a page.
    Page(Page),
    History,
}

pub enum PreferencesEvent {
    Close,
    Run(Command),
    /// The user chooses one of those, in a menu with its corner there.
    Choose {
        items: Vec<Item>,
        at: Point<Pixels>,
    },
    /// The user is done typing: keys are shortcuts again.
    Typed,
}

pub struct Preferences {
    settings: Entity<Store<Settings>>,
    state: Entity<Store<State>>,
    page: Page,
    scroll: ScrollHandle,
    /// With some text, shows the settings of all pages that match it.
    search: Entity<TextField>,
    /// Shown while the user types a value.
    field: Entity<TextField>,
    /// The last value typed.
    typed: Typed,
    dragged: Option<Slider>,
    /// Whoever changed it, since the application started.
    equalizer: Undo<EqualizerSettings>,
    /// What a second click erases, and the end of the time to do so.
    confirming: Option<(Erase, Task<()>)>,
    /// To sign in to OpenSubtitles.
    username: Entity<TextField>,
    password: Entity<TextField>,
    account: AccountNews,
    signing_in: Option<Task<()>>,
    _events: [Subscription; 6],
}

impl EventEmitter<PreferencesEvent> for Preferences {}

impl Preferences {
    pub fn new(
        state: Entity<Store<State>>,
        settings: Entity<Store<Settings>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextField::new("Search", cx));
        let field = cx.new(|cx| TextField::new("", cx));
        let username = cx.new(|cx| TextField::new("Username", cx));
        let password = cx.new(|cx| TextField::new("Password", cx).hidden());
        let events = [
            cx.subscribe(&search, Self::search_event),
            cx.subscribe_in(&field, window, Self::value_typed),
            cx.subscribe(&username, Self::account_typed),
            cx.subscribe(&password, Self::account_typed),
            cx.observe(&settings, |view, _, cx| {
                view.follow_equalizer(cx);
                cx.notify();
            }),
            cx.observe(&state, |_, _, cx| cx.notify()),
        ];
        let equalizer = Undo::new(settings.read(cx).data().audio.equalizer);
        Self {
            settings,
            state,
            page: Page::General,
            scroll: ScrollHandle::new(),
            search,
            field,
            typed: Typed::Quantity(Quantity::Preamp),
            dragged: None,
            equalizer,
            confirming: None,
            username,
            password,
            account: AccountNews::Nothing,
            signing_in: None,
            _events: events,
        }
    }

    /// Goes on in `window`, where it is now shown.
    pub fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._events[1] = cx.subscribe_in(&self.field, window, Self::value_typed);
    }

    pub fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        if page != self.page || self.is_searching(cx) {
            self.page = page;
            self.scroll = ScrollHandle::new();
        }
        self.confirming = None;
        self.search.update(cx, TextField::clear);
        cx.notify();
    }

    /// Letters are not shortcuts.
    pub fn is_typing(&self, window: &Window, cx: &gpui::App) -> bool {
        [&self.search, &self.field, &self.username, &self.password]
            .iter()
            .any(|field| field.read(cx).is_focused(window))
    }

    fn account_typed(&mut self, _: Entity<TextField>, event: &FieldEvent, cx: &mut Context<Self>) {
        if let FieldEvent::Confirmed = event {
            self.sign_in(cx);
        }
    }

    /// Opens a session on OpenSubtitles with what the user typed.
    fn sign_in(&mut self, cx: &mut Context<Self>) {
        let username = self.username.read(cx).text().trim().to_owned();
        let password = self.password.read(cx).text().to_owned();
        if username.is_empty() || password.is_empty() {
            self.account = AccountNews::Failed("Type your username and your password".into());
            cx.notify();
            return;
        }
        self.account = AccountNews::SigningIn;
        let signed = cx.background_spawn(async move {
            let signed = account::sign_in(&username, &password);
            (username, signed)
        });
        self.signing_in = Some(cx.spawn(async move |view, cx| {
            let (username, signed) = signed.await;
            let _ = view.update(cx, |view, cx| {
                view.account = match signed {
                    Ok(signed) => {
                        store::update(&view.state, cx, |state| {
                            state.opensubtitles_user = Some(username);
                        });
                        view.password.update(cx, TextField::clear);
                        AccountNews::SignedIn(signed)
                    }
                    Err(e) => AccountNews::Failed(e),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Forgets the account, and its password in the keychain.
    fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.signing_in = None;
        self.account = AccountNews::Nothing;
        store::update(&self.state, cx, |state| state.opensubtitles_user = None);
        cx.background_spawn(async { account::sign_out() }).detach();
        cx.notify();
    }

    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |field, cx| field.focus(window, cx));
    }

    fn is_searching(&self, cx: &gpui::App) -> bool {
        !self.search.read(cx).text().trim().is_empty()
    }

    fn search_event(
        &mut self,
        search: Entity<TextField>,
        event: &FieldEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Changed => self.scroll = ScrollHandle::new(),
            FieldEvent::Confirmed => cx.emit(PreferencesEvent::Typed),
            FieldEvent::Cancelled => {
                search.update(cx, TextField::clear);
                cx.emit(PreferencesEvent::Typed);
            }
        }
        cx.notify();
    }

    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        store::update(&self.settings, cx, change);
    }

    fn follow_equalizer(&mut self, cx: &gpui::App) {
        let equalizer = self.settings.read(cx).data().audio.equalizer;
        self.equalizer.follow(equalizer);
    }

    /// Undoes the last change of the equalizer, or does it again. Only where the
    /// user can see it, and not in the middle of another change.
    pub fn step_equalizer(&mut self, step: Step, window: &Window, cx: &mut Context<Self>) {
        let is_shown = self.page == Page::Audio || self.is_searching(cx);
        if !is_shown || self.dragged.is_some() || self.field.read(cx).is_focused(window) {
            return;
        }
        let value = match step {
            Step::Undo => self.equalizer.undo(),
            Step::Redo => self.equalizer.redo(),
        };
        if let Some(value) = value.copied() {
            self.change(cx, |settings| settings.audio.equalizer = value);
        }
    }

    fn set_quantity(&mut self, quantity: Quantity, value: f64, cx: &mut Context<Self>) {
        let current = self.settings.read(cx).data();
        let mut changed = current.clone();
        quantity.set(&mut changed, value);
        // Sliders often stay on the same value.
        if quantity.text(&changed) != quantity.text(current) {
            self.change(cx, |settings| *settings = changed);
        }
    }

    fn edit_subtitles(&mut self, edit: Edit, cx: &mut Context<Self>) {
        let Edit::Settings(change) = edit else {
            return; // those of a media are in the panel
        };
        let current = &self.settings.read(cx).data().subtitles;
        let mut changed = current.clone();
        change.apply(&mut changed);
        if changed != *current {
            self.change(cx, |settings| settings.subtitles = changed);
        }
    }

    fn value_typed(
        &mut self,
        field: &Entity<TextField>,
        event: &FieldEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Changed => return,
            FieldEvent::Confirmed => {
                let text = field.read(cx).text();
                match self.typed {
                    Typed::Quantity(quantity) => {
                        if let Some(value) = quantity.parse(text) {
                            self.set_quantity(quantity, value, cx);
                        }
                    }
                    Typed::Subtitles(value) => {
                        if let Some(edit) = value.parse(text) {
                            self.edit_subtitles(edit, cx);
                        }
                    }
                }
            }
            FieldEvent::Cancelled => {}
        }
        cx.emit(PreferencesEvent::Typed);
        cx.notify();
    }

    /// Asks to click again the first time.
    fn erase(&mut self, what: Erase, cx: &mut Context<Self>) {
        let confirmed = matches!(self.confirming.take(), Some((asked, _)) if asked == what);
        if !confirmed {
            let timeout = cx.spawn(async move |view, cx| {
                cx.background_executor().timer(CONFIRM_WITHIN).await;
                let _ = view.update(cx, |view, cx| {
                    view.confirming = None;
                    cx.notify();
                });
            });
            self.confirming = Some((what, timeout));
        } else {
            match what {
                Erase::Settings => self.change(cx, |settings| *settings = Settings::default()),
                Erase::Page(page) => {
                    if let Some(reset) = page.reset() {
                        self.change(cx, reset);
                    }
                }
                Erase::History => cx.emit(PreferencesEvent::Run(Command::ClearHistory)),
            }
        }
        cx.notify();
    }

    /// The settings of the page, or of all pages that match the search.
    fn groups(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Group> {
        let wanted = self.search.read(cx).text().trim().to_lowercase();
        let typing = self.field.read(cx).is_focused(window).then(|| Typing {
            typed: self.typed,
            field: self.field.clone(),
        });
        let mut builder = Builder {
            settings: self.settings.read(cx).data().clone(),
            folders: self.state.read(cx).data().folders.clone(),
            account: AccountView {
                user: self.state.read(cx).data().opensubtitles_user.clone(),
                news: self.account.clone(),
                username: self.username.clone(),
                password: self.password.clone(),
            },
            confirming: self.confirming.as_ref().map(|(what, _)| *what),
            typing,
            cx,
        };
        if wanted.is_empty() {
            return builder.groups(self.page);
        }
        let matches = |text: &str| text.to_lowercase().contains(&wanted);
        let mut found = Vec::new();
        for page in Page::all() {
            for mut group in builder.groups(page) {
                if !matches(page.name()) && !matches(&group.name) {
                    group.lines.retain(|line| {
                        matches(&line.name) || line.note.as_ref().is_some_and(|note| matches(note))
                    });
                }
                if !group.lines.is_empty() {
                    if group.name != page.name() {
                        group.name = format!("{} › {}", page.name(), group.name).into();
                    }
                    found.push(group);
                }
            }
        }
        found
    }

    fn header(&self, title: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            .h(px(50.0))
            .px_2()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::SURFACE_100))
            .child(
                div()
                    .flex_none()
                    .w(px(200.0))
                    .h(px(34.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(6.0))
                    .bg(rgb(theme::SURFACE_200))
                    .child(glyph(icon!("search"), theme::MUTED))
                    .child(div().flex_1().min_w_0().child(self.search.clone())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .child(div().truncate().child(title)),
            )
            .child(button("close-settings", icon!("close"), cx, |_, _, cx| {
                cx.emit(PreferencesEvent::Close)
            }))
    }

    /// `active` is the page shown, if it is only one.
    fn sidebar(&self, active: Option<Page>, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("pages")
            .flex_none()
            .w(SIDEBAR)
            .h_full()
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .border_r_1()
            .border_color(rgb(theme::BORDER));
        for (name, pages) in Page::GROUPS {
            list = list.child(
                div()
                    .flex_none()
                    .h(px(32.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child(name),
            );
            for &page in pages {
                let is_active = active == Some(page);
                let color = if is_active {
                    theme::BRAND
                } else {
                    theme::MUTED
                };
                list = list.child(
                    div()
                        .id(page.name())
                        .flex_none()
                        .h(px(36.0))
                        .px_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                        .when(is_active, |row| row.bg(rgb(theme::SURFACE_300)))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.show(page, cx);
                            cx.emit(PreferencesEvent::Typed);
                        }))
                        .child(glyph(page.icon(), color))
                        .child(page.name()),
                );
            }
        }
        list
    }

    fn group(&self, group: Group, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        div()
            .id(group.name.clone())
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(40.0))
                    .flex()
                    .items_center()
                    .text_base()
                    .child(group.name),
            )
            .children(group.lines.into_iter().map(|line| self.line(line, cx)))
    }

    fn line(&self, line: Line, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let Line {
            name,
            note,
            control,
        } = line;
        let id = name.clone();
        let title = div()
            .flex_1()
            .min_w_0()
            .child(div().truncate().child(name))
            .when_some(note, |title, note| {
                title.child(div().text_xs().text_color(rgb(theme::MUTED)).child(note))
            });
        let row = div()
            .id(id)
            .w_full()
            .min_h(px(44.0))
            .py_1()
            .flex()
            .items_center()
            .gap_4();
        match control {
            Control::Below(element) => row.child(element),
            Control::Beside(element) => row.child(title).child(
                div()
                    .flex_none()
                    .w(CONTROL)
                    .max_w(relative(0.6))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(element),
            ),
            Control::Switch { on, place } => row
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.change(cx, |settings| {
                        let value = place(settings);
                        *value = !*value;
                    });
                }))
                .child(title)
                .child(crate::controls::switch(on)),
        }
    }
}

impl Drags for Preferences {
    type Slider = Slider;

    fn dragged(&self) -> Option<Slider> {
        self.dragged
    }

    fn start_drag(&mut self, slider: Slider, to: f32, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_typing(window, cx) {
            cx.emit(PreferencesEvent::Typed);
        }
        self.dragged = Some(slider);
        self.equalizer.start_gesture();
        self.drag_to(to, window, cx);
    }

    fn drag_to(&mut self, to: f32, _: &mut Window, cx: &mut Context<Self>) {
        match self.dragged {
            Some(Slider::Quantity(quantity)) => self.set_quantity(quantity, quantity.at(to), cx),
            Some(Slider::Subtitles(slider)) => self.edit_subtitles(slider.at(to), cx),
            None => {}
        }
    }

    fn end_drag(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.dragged = None;
        self.follow_equalizer(cx); // the last move may not be known yet
        self.equalizer.end_gesture();
        cx.notify();
    }
}

impl Form for Preferences {
    type Typed = Typed;

    fn type_value(&mut self, typed: Typed, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.settings.read(cx).data();
        let current = match typed {
            Typed::Quantity(quantity) => quantity.text(settings),
            Typed::Subtitles(value) => value.text(&settings.subtitles, Default::default()),
        };
        self.typed = typed;
        self.field.update(cx, |field, cx| {
            field.set_text(current, cx);
            field.focus(window, cx);
        });
        cx.notify();
    }

    fn choose(&mut self, items: Vec<Item>, at: Point<Pixels>, cx: &mut Context<Self>) {
        cx.emit(PreferencesEvent::Choose { items, at });
    }
}

impl Render for Preferences {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_searching = self.is_searching(cx);
        let groups = self.groups(window, cx);
        let is_empty = groups.is_empty();
        let groups: Vec<_> = (groups.into_iter())
            .map(|group| self.group(group, cx))
            .collect();
        let active = (!is_searching).then_some(self.page);
        let reset = active.filter(|page| page.reset().is_some()).map(|page| {
            let confirming = self.confirming.as_ref().map(|(what, _)| *what);
            let button = erase_button("Reset to Default", Erase::Page(page), confirming, cx);
            div().flex().justify_end().child(button)
        });
        let title = active.map_or("Search Results", Page::name);
        div()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::SURFACE_200))
            .text_color(rgb(theme::INK))
            .text_sm()
            .child(self.header(title.into(), cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.sidebar(active, cx))
                    .child(
                        div()
                            .id("settings")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .px_6()
                            .py_4()
                            .child(motion::appear(
                                title, // for each page
                                (div().flex().flex_col().gap_4())
                                    .children(groups)
                                    .children(reset)
                                    .when(is_empty, |body| {
                                        let nothing = div().text_color(rgb(theme::MUTED));
                                        body.child(nothing.child("No setting has such a name"))
                                    }),
                            )),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equalizer::Preset;
    use crate::settings::{Repeat, Visualizer};

    #[test]
    fn a_page_resets_only_its_settings() {
        let mut settings = Settings {
            repeat: Repeat::All,
            ..Settings::default()
        };
        settings.history.remember = false;
        settings.history.resume = false;
        settings.playback.play_next = false;
        settings.playback.statistics = true;
        settings.playback.visualizer = Visualizer::Spectrum;
        settings.audio.equalizer = Preset::Rock.settings();
        let after = |page: Page| {
            let mut settings = settings.clone();
            page.reset().unwrap()(&mut settings);
            settings
        };

        let playback = after(Page::Playback);
        assert!(playback.history.resume && playback.playback.play_next);
        assert_eq!(playback.repeat, Repeat::Off);
        assert!(!playback.history.remember, "on the page about privacy");
        assert!(playback.playback.statistics);
        assert_eq!(playback.playback.visualizer, Visualizer::Spectrum);

        let audio = after(Page::Audio);
        assert_eq!(audio.audio, Default::default());
        assert_eq!(audio.playback.visualizer, Visualizer::Disabled);
        assert!(!audio.playback.play_next);
    }
}
