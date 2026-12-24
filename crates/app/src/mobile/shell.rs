//! The root view: the library, the player over it or minimized below it, the
//! settings over everything, and the popups over them. Follows the queue, and the buttons
//! of the media session.

use std::path::PathBuf;

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, IntoElement, Pixels, Point, Render,
    Subscription, Task, Window, actions, div, prelude::*, rgb,
};
use log::warn;

use crate::lists::{self, Opened};
use crate::menu::{self, Item, Menu, MenuHost};
use crate::mobile::java;
use crate::mobile::library::{LibraryEvent, LibraryView};
use crate::mobile::player::{Placement, PlayerEvent, PlayerView};
use crate::mobile::settings::{SettingsEvent, SettingsPage};
use crate::motion;
use crate::online_subtitles::sign_in::{SignIn, SignInEvent};
use crate::settings::Settings;
use crate::shell::Command;
use crate::state::State;
use crate::store::{self, Store};

/// The key context of the whole app, where the back button is handled.
pub const KEY_CONTEXT: &str = "Shell";

actions!(shell, [Back]);

/// What is over everything else.
enum Popup {
    Menu(Menu),
    SignIn,
}

pub struct Shell {
    focus: FocusHandle,
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
    library: Entity<LibraryView>,
    player: Entity<PlayerView>,
    /// Over everything, once opened.
    settings_page: Option<(Entity<SettingsPage>, Subscription)>,
    /// Over the settings.
    popup: Option<Popup>,
    /// Kept while the app runs, so that closing it does not stop a sign in.
    sign_in: Entity<SignIn>,
    /// The series of the media being played, for the queue.
    finding: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
    _commands: Task<()>,
    /// Follows the window into picture in picture and back.
    _picture_in_picture: Task<()>,
}

impl Shell {
    /// Shows the library, with the media played last minimized and paused, as on the
    /// desktop.
    pub fn new(
        state: Store<State>,
        settings: Store<Settings>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let state = cx.new(|_| state);
        let settings = cx.new(|_| settings);
        let library = cx.new(|cx| LibraryView::new(state.clone(), settings.clone(), cx));
        let player = cx.new(|cx| PlayerView::new(state.clone(), settings.clone(), window, cx));
        let sign_in = cx.new(|cx| SignIn::new(state.clone(), cx));
        let subscriptions = vec![
            cx.subscribe_in(&library, window, Self::library_event),
            cx.subscribe_in(&player, window, Self::player_event),
            cx.subscribe_in(
                &sign_in,
                window,
                |shell, _, event, window, cx| match event {
                    SignInEvent::Close => shell.dismiss_popup(window, cx),
                },
            ),
            cx.on_app_quit(|shell, cx| {
                shell.player.update(cx, |player, cx| player.quit(cx));
                // The process is killed right after: the files are written first.
                shell.state.update(cx, |state, _| state.close());
                shell.settings.update(cx, |settings, _| settings.close());
                async {}
            }),
        ];
        let commands = java::session_commands();
        let commands = cx.spawn_in(window, async move |shell, cx| {
            while let Ok(command) = commands.recv().await {
                let played = shell.update_in(cx, |shell, window, cx| {
                    shell
                        .player
                        .update(cx, |player, cx| player.command(command, window, cx));
                });
                if played.is_err() {
                    break;
                }
            }
        });
        let picture_in_picture = java::picture_in_picture_changes();
        let picture_in_picture = cx.spawn_in(window, async move |shell, cx| {
            while let Ok(shown) = picture_in_picture.recv().await {
                let changed = shell.update_in(cx, |shell, window, cx| {
                    shell.player.update(cx, |player, cx| {
                        player.set_picture_in_picture(shown, window, cx)
                    });
                });
                if changed.is_err() {
                    break;
                }
            }
        });
        let resumed = state
            .read(cx)
            .data()
            .queue
            .resume()
            .next()
            .map(PathBuf::from);
        if let Some(path) = resumed {
            player.update(cx, |player, cx| {
                player.open(path, true, Placement::Mini, window, cx)
            });
            library.update(cx, |library, cx| library.set_mini_below(true, cx));
        }
        Self {
            focus,
            state,
            settings,
            library,
            player,
            settings_page: None,
            popup: None,
            sign_in,
            finding: None,
            _subscriptions: subscriptions,
            _commands: commands,
            _picture_in_picture: picture_in_picture,
        }
    }

    /// Plays a media of the library over it, with its series in the queue.
    fn play(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let opened = store::update(&self.state, cx, |state| state.queue.open(&path));
        let siblings = cx.background_spawn({
            let path = path.clone();
            async move { lists::siblings(&path) }
        });
        self.finding = Some(cx.spawn({
            let path = path.clone();
            async move |shell, cx| {
                let siblings = siblings.await;
                let _ = shell.update(cx, |shell, cx| {
                    store::update(&shell.state, cx, |state| match opened {
                        Opened::New => state.queue.set_series(&path, siblings),
                        Opened::Known => state.queue.extend_series(siblings),
                    });
                });
            }
        }));
        self.start(path, Some(Placement::Full), window, cx);
    }

    /// Plays a media of the queue, which becomes the current one, at `placement` or
    /// where the player is.
    fn start(
        &mut self,
        path: PathBuf,
        placement: Option<Placement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        store::update(&self.state, cx, |state| state.queue.select(&path));
        let player = self.player.read(cx);
        let placement = placement
            .or_else(|| player.is_active().then(|| player.placement()))
            .unwrap_or(Placement::Full);
        self.player.update(cx, |player, cx| {
            player.open(path, false, placement, window, cx)
        });
        self.library.update(cx, |library, cx| {
            library.set_mini_below(placement == Placement::Mini, cx)
        });
    }

    /// Plays the first of `paths` that is still there.
    fn step(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = paths.into_iter().find(|path| path.exists()) {
            self.start(path, None, window, cx);
        }
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let data = self.state.read(cx).data();
        let repeat = self.settings.read(cx).data().repeat;
        let paths = data.queue.after(repeat).map(PathBuf::from).collect();
        self.step(paths, window, cx);
    }

    fn previous(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let data = self.state.read(cx).data();
        let repeat = self.settings.read(cx).data().repeat;
        let paths = data.queue.before(repeat).map(PathBuf::from).collect();
        self.step(paths, window, cx);
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.new(|cx| SettingsPage::new(self.state.clone(), self.settings.clone(), cx));
        let subscription = cx.subscribe_in(&page, window, |shell, _, event, _, cx| match event {
            SettingsEvent::Closed => {
                shell.settings_page = None;
                cx.notify();
            }
        });
        self.settings_page = Some((page, subscription));
        cx.notify();
    }

    fn library_event(
        &mut self,
        _: &Entity<LibraryView>,
        event: &LibraryEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            LibraryEvent::Play(path) => self.play(path.clone(), window, cx),
            LibraryEvent::OpenSettings => self.open_settings(window, cx),
        }
    }

    fn player_event(
        &mut self,
        _: &Entity<PlayerView>,
        event: &PlayerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PlayerEvent::Closed => {
                self.library
                    .update(cx, |library, cx| library.set_mini_below(false, cx));
            }
            PlayerEvent::Placed(placement) => {
                let mini = *placement == Placement::Mini;
                self.library
                    .update(cx, |library, cx| library.set_mini_below(mini, cx));
            }
            PlayerEvent::Ended => {
                if self.settings.read(cx).data().playback.play_next {
                    self.next(window, cx);
                }
            }
            PlayerEvent::Play(path) => self.start(path.clone(), None, window, cx),
            PlayerEvent::Next => self.next(window, cx),
            PlayerEvent::Previous => self.previous(window, cx),
            PlayerEvent::OpenSettings => self.open_settings(window, cx),
            PlayerEvent::Typed => window.focus(&self.focus, cx),
            PlayerEvent::SignIn => self.show_sign_in(window, cx),
            PlayerEvent::Choose { items, at } => self.show_items(items.clone(), *at),
        }
        cx.notify();
    }

    fn show_items(&mut self, items: Vec<Item>, at: Point<Pixels>) {
        self.popup = Some(Popup::Menu(Menu::new(at, items)));
    }

    fn show_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = Some(Popup::SignIn);
        self.sign_in
            .update(cx, |sign_in, cx| sign_in.shown(window, cx));
    }

    /// Closes what is on top, or goes up. Left to Android, which leaves the app, when
    /// there is nothing to close.
    fn back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_some() {
            self.dismiss_popup(window, cx);
            return;
        }
        if self.settings_page.take().is_some() {
            cx.notify();
            return;
        }
        let player = self.player.read(cx);
        if player.is_active() && player.placement() == Placement::Full {
            self.player.update(cx, |player, cx| {
                if !player.back(window, cx) {
                    player.place(Placement::Mini, window, cx);
                }
            });
            return;
        }
        if !self.library.update(cx, |library, cx| library.back(cx)) {
            cx.propagate();
        }
    }
}

impl MenuHost for Shell {
    fn menu(&mut self) -> Option<&mut Menu> {
        match &mut self.popup {
            Some(Popup::Menu(menu)) => Some(menu),
            Some(Popup::SignIn) | None => None,
        }
    }

    /// Runs the commands of the menus that Android shows, those of the panel of the
    /// tracks.
    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::ToggleSearchLanguage(language) => {
                store::update(&self.settings, cx, |settings| {
                    settings.subtitles.toggle_search_language(language);
                });
            }
            Command::SignIn => self.show_sign_in(window, cx),
            command => warn!("{command:?} is not available on android"),
        }
    }

    fn close_popup(&mut self, cx: &mut Context<Self>) {
        self.popup = None;
        cx.notify();
    }

    fn dismiss_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popup(cx);
        window.focus(&self.focus, cx);
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let player = self.player.read(cx);
        let placement = player.is_active().then(|| player.placement());
        div()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::back))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::SURFACE_100))
            .child(div().flex_1().min_h_0().child(self.library.clone()))
            .when(placement == Some(Placement::Mini), |shell| {
                shell.child(self.player.clone())
            })
            .when(placement == Some(Placement::Full), |shell| {
                // Above the keyboard while the user types, as a whole.
                let insets = window.insets();
                let lift = match player.is_typing(window, cx) {
                    true => (insets.ime.bottom - insets.safe_area.bottom).max(Pixels::ZERO),
                    false => Pixels::ZERO,
                };
                shell.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(-lift)
                        .bottom(lift)
                        .child(self.player.clone()),
                )
            })
            .when_some(self.settings_page.as_ref(), |shell, (page, _)| {
                shell.child(div().absolute().inset_0().child(page.clone()))
            })
            .map(|shell| match &self.popup {
                None => shell,
                Some(Popup::Menu(menu)) => shell.child(menu::overlay(menu, window, cx)),
                // Above the keyboard.
                Some(Popup::SignIn) => {
                    let insets = window.insets();
                    shell.child(
                        menu::backdrop(cx)
                            .flex()
                            .items_center()
                            .justify_center()
                            .pt(insets.safe_area.top)
                            .pb(insets.ime.bottom.max(insets.safe_area.bottom))
                            .child(motion::rise(
                                "sign-in-rises",
                                div().child(self.sign_in.clone()),
                            )),
                    )
                }
            })
    }
}
