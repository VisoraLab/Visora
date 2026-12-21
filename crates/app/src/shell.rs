//! The window: places the player and the library, and gives them the keys.

use std::path::{Path, PathBuf};

use engine::subtitles::is_subtitle_file;
use gpui::{
    AppContext as _, Context, Entity, ExternalPaths, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, StyleRefinement, Styled as _,
    Subscription, Task, Window, div, prelude::FluentBuilder as _, px, rgb,
};

use crate::dialog::{self, Wanted};
use crate::library::{self, Display, Library, LibraryEvent, Place};
use crate::menu::{self, Menu};
use crate::state::StateFile;
use crate::title_bar::{self, PanelButton};
use crate::view::{Placement, PlayerEvent, PlayerView};
use crate::{controls, theme};

/// What the user asks to open.
#[derive(Debug, Clone)]
pub enum Target {
    Media(PathBuf),
    Folder(PathBuf),
}

impl Target {
    /// Looks at what is at `path`. Blocks.
    pub fn at(path: &Path) -> Self {
        if path.is_dir() {
            Self::Folder(library::absolute(path))
        } else {
            Self::Media(path.to_owned()) // the player tells what is wrong with it
        }
    }
}

/// An item of a menu.
#[derive(Debug, Clone)]
pub enum Command {
    OpenFile,
    OpenFolder,
    /// Asks for the folder.
    AddFolder,
    AddThisFolder(PathBuf),
    RemoveFolder(PathBuf),
    Browse(Place),
    Refresh,
    Quit,
}

/// What takes most of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    Player {
        /// The library is open beside the video.
        panel: bool,
    },
    /// The video, if any, is a small card.
    Library,
}

pub struct Shell {
    focus: FocusHandle,
    screen: Screen,
    player: Entity<PlayerView>,
    library: Entity<Library>,
    /// The media whose folder the panel already went to.
    followed: Option<PathBuf>,
    menu: Option<Menu>,
    /// Looks at what was dropped. Dropping something else cancels it.
    dropped: Option<Task<()>>,
    _events: [Subscription; 2],
}

impl Shell {
    /// Without a `target`, shows the library.
    pub fn new(
        target: Option<Target>,
        state: StateFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let player = cx.new(|_| PlayerView::new());
        let library = cx.new(|cx| Library::new(state, cx));
        let events = [
            cx.subscribe_in(&player, window, Self::player_event),
            cx.subscribe_in(&library, window, Self::library_event),
        ];
        let mut shell = Self {
            focus,
            screen: Screen::Library,
            player,
            library,
            followed: None,
            menu: None,
            dropped: None,
            _events: events,
        };
        match target {
            Some(target) => shell.open(target, window, cx),
            None => shell.show(Screen::Library, cx),
        }
        shell
    }

    fn show(&mut self, screen: Screen, cx: &mut Context<Self>) {
        self.screen = screen;
        let (placement, display) = match screen {
            Screen::Player { panel } => (Placement::Main, panel.then_some(Display::Panel)),
            Screen::Library => (Placement::Mini, Some(Display::Full)),
        };
        self.player
            .update(cx, |player, cx| player.set_placement(placement, cx));
        if let Some(display) = display {
            self.library
                .update(cx, |library, cx| library.show(display, cx));
        }
        cx.notify();
    }

    fn open(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        match target {
            Target::Media(path) => {
                let has_media = self.player.read(cx).media().is_some();
                if has_media && is_subtitle_file(&path) {
                    self.player.update(cx, |player, cx| {
                        player.open_subtitles(path, window, cx);
                    });
                } else {
                    self.play(path, window, cx);
                }
            }
            Target::Folder(path) => {
                self.library
                    .update(cx, |library, cx| library.go(Place::Folder(path), cx));
                self.show(Screen::Library, cx);
            }
        }
    }

    /// Plays a file in the main part of the window. The panel stays as it is.
    fn play(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen == Screen::Library {
            self.show(Screen::Player { panel: false }, cx);
        }
        self.player
            .update(cx, |player, cx| player.open(path, window, cx));
    }

    /// Opens the library beside the video, or closes it.
    pub fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        let panel = self.screen != Screen::Player { panel: true };
        if panel {
            self.follow_media(cx);
        }
        self.show(Screen::Player { panel }, cx);
    }

    /// Goes to the folder of the media, once: the user may then go elsewhere.
    fn follow_media(&mut self, cx: &mut Context<Self>) {
        let media = self.player.read(cx).media().map(Path::to_owned);
        if media == self.followed {
            return;
        }
        if let Some(folder) = media.as_deref().and_then(Path::parent) {
            let place = Place::Folder(folder.to_owned());
            self.library.update(cx, |library, cx| library.go(place, cx));
        }
        self.followed = media;
    }

    pub fn show_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = Some(Menu {
            position: window.mouse_position(),
            items: vec![
                ("Open File…", Command::OpenFile),
                ("Open Folder…", Command::OpenFolder),
                ("Add Folder to Library…", Command::AddFolder),
                ("Quit", Command::Quit),
            ],
        });
        cx.notify();
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        cx.notify();
    }

    pub fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::OpenFile => self.ask(Wanted::File, window, cx),
            Command::OpenFolder => self.ask(Wanted::Folder, window, cx),
            Command::AddFolder => {
                if self.screen == (Screen::Player { panel: false }) {
                    self.show(Screen::Player { panel: true }, cx); // to see it
                }
                self.library.update(cx, Library::ask_folder);
            }
            Command::AddThisFolder(path) => {
                self.library.update(cx, |library, cx| library.add(path, cx));
            }
            Command::RemoveFolder(path) => {
                self.library
                    .update(cx, |library, cx| library.remove(&path, cx));
            }
            Command::Browse(place) => {
                self.library.update(cx, |library, cx| library.go(place, cx));
            }
            Command::Refresh => self.library.update(cx, Library::refresh),
            Command::Quit => cx.quit(),
        }
    }

    /// Opens what the user chooses with the system's dialog.
    fn ask(&mut self, wanted: Wanted, window: &mut Window, cx: &mut Context<Self>) {
        let choice = dialog::ask(wanted, cx);
        cx.spawn_in(window, async move |shell, cx| {
            let result = choice.await;
            let _ = shell.update_in(cx, |shell, window, cx| match (result, wanted) {
                (Ok(Some(path)), Wanted::File) => shell.open(Target::Media(path), window, cx),
                (Ok(Some(path)), Wanted::Folder) => shell.open(Target::Folder(path), window, cx),
                (Ok(None), _) => {}
                (Err(message), _) => match shell.screen {
                    Screen::Player { .. } => {
                        shell
                            .player
                            .update(cx, |player, cx| player.show_error(message, cx));
                    }
                    Screen::Library => {
                        shell
                            .library
                            .update(cx, |library, cx| library.show_error(message, cx));
                    }
                },
            });
        })
        .detach();
    }

    // Events.

    fn player_event(
        &mut self,
        player: &Entity<PlayerView>,
        event: &PlayerEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PlayerEvent::MediaChanged => {
                let media = player.read(cx).media().map(Path::to_owned);
                self.library
                    .update(cx, |library, cx| library.set_playing(media, cx));
                cx.notify();
            }
            PlayerEvent::Expand => self.show(Screen::Player { panel: false }, cx),
        }
    }

    fn library_event(
        &mut self,
        _: &Entity<Library>,
        event: &LibraryEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            LibraryEvent::Play(path) => {
                self.followed = Some(path.clone()); // the library is already there
                self.play(path.clone(), window, cx);
            }
            LibraryEvent::Expand => self.show(Screen::Library, cx),
            LibraryEvent::Menu(items) => {
                self.menu = Some(Menu {
                    position: window.mouse_position(),
                    items: items.clone(),
                });
                cx.notify();
            }
        }
    }

    fn dropped(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = paths.0.first().cloned() else {
            return;
        };
        let target = cx.background_spawn(async move { Target::at(&path) });
        self.dropped = Some(cx.spawn_in(window, async move |shell, cx| {
            let target = target.await;
            let _ = shell.update_in(cx, |shell, window, cx| shell.open(target, window, cx));
        }));
    }

    fn key_pressed(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        if self.menu.is_some() {
            if key == "escape" {
                self.close_menu(cx);
            }
            return;
        }
        // Ctrl, or Cmd on a Mac.
        if keystroke.modifiers.secondary(cx) {
            match key {
                "o" if !event.is_held => self.ask(Wanted::File, window, cx),
                "q" => cx.quit(),
                _ => {}
            }
            return;
        }
        if keystroke.modifiers.modified() {
            return;
        }
        match (self.screen, key) {
            (Screen::Player { .. }, _) | (Screen::Library, "space" | "m") => {
                self.player
                    .update(cx, |player, cx| player.key_pressed(event, window, cx));
            }
            (Screen::Library, _) if event.is_held => {}
            (Screen::Library, "f") => window.toggle_fullscreen(),
            (Screen::Library, "backspace") => self.library.update(cx, Library::back),
            (Screen::Library, "escape") if window.is_fullscreen() => window.toggle_fullscreen(),
            (Screen::Library, "escape") if self.player.read(cx).is_active() => {
                self.show(Screen::Player { panel: false }, cx);
            }
            (Screen::Library, _) => {}
        }
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let player = self.player.read(cx);
        let (title, folder) = (player.title(), player.folder());
        let is_active = player.is_active();
        let shows_bottom_bar = player.shows_bottom_bar(window);
        let fullscreen = window.is_fullscreen();
        // Redrawn only when it changes, and not for each picture of the video.
        let library = (self.library.clone()).cached(StyleRefinement::default().size_full());

        let (panel_button, content) = match self.screen {
            Screen::Player { panel } => (
                PanelButton::Shown {
                    open: panel,
                    folder,
                },
                div()
                    .flex()
                    .when(panel && !fullscreen, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .w(library::PANEL_WIDTH)
                                .h_full()
                                .child(library),
                        )
                    })
                    .child(div().flex_1().min_w_0().h_full().child(self.player.clone())),
            ),
            Screen::Library => (
                PanelButton::Hidden,
                div().child(library).when(is_active, |area| {
                    area.child(
                        div()
                            .absolute()
                            .bottom_2()
                            .right_2()
                            .child(self.player.clone()),
                    )
                }),
            ),
        };
        let in_player = self.screen != Screen::Library;

        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(theme::SURFACE_200))
            .on_key_down(cx.listener(Self::key_pressed))
            .on_mouse_move(cx.listener(|shell, event, window, cx| {
                shell
                    .player
                    .update(cx, |player, cx| player.mouse_moved(event, window, cx));
            }))
            .on_drop(cx.listener(Self::dropped))
            // The library needs it to leave full screen.
            .when(!fullscreen || !in_player, |root| {
                root.child(title_bar::title_bar(title, panel_button, window, cx))
            })
            .child(content.relative().flex_1().min_h(px(0.0)).w_full())
            .when(in_player && shows_bottom_bar, |root| {
                root.child(self.player.update(cx, |player, cx| {
                    controls::bottom_bar(&player.status(), window, cx)
                }))
            })
            .when_some(self.menu.as_ref(), |root, menu| {
                root.child(menu::overlay(menu, cx))
            })
            .when(
                title_bar::owns_frame(window) && !window.is_maximized(),
                |root| root.children(title_bar::resize_borders()),
            )
    }
}
