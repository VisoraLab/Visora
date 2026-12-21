//! The window: places the player and the library, and gives them the keys.

use std::path::{Path, PathBuf};

use engine::subtitles::is_subtitle_file;
use gpui::{
    App, AppContext as _, Context, Entity, ExternalPaths, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, Modifiers, ParentElement as _, Pixels, Point, Render, SharedString,
    StyleRefinement, Styled as _, Subscription, Task, Window, div, prelude::FluentBuilder as _, px,
    rgb,
};

use crate::controls::Around;
use crate::dialog::{self, Wanted};
use crate::framing::FramingChange;
use crate::icons::icon;
use crate::instance::{Received, Requests};
use crate::library::{self, Display, Library, LibraryEvent, Place};
use crate::lists::{self, Lists, ListsEvent, Opened};
use crate::menu::{self, Item, Menu, Shortcut};
use crate::playback::SleepTimer;
use crate::settings::{AudioChange, Repeat, Settings, SortBy, SubtitleChange, Visualizer};
use crate::state::State;
use crate::store::{self, Store};
use crate::title_bar::{self, PanelButton};
use crate::tracks::Selection;
use crate::view::{Placement, PlayerEvent, PlayerView};
use crate::{about, controls, theme};

/// Space around the lists.
const LISTS_MARGIN: Pixels = px(6.0);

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
        } else if path.exists() {
            Self::Media(library::absolute(path)) // as the library knows it
        } else {
            Self::Media(path.to_owned()) // an address, or an error to show
        }
    }

    pub fn path(&self) -> &Path {
        match self {
            Self::Media(path) | Self::Folder(path) => path,
        }
    }
}

/// An item of a menu.
#[derive(Debug, Clone)]
pub enum Command {
    /// Asks for one or more files.
    OpenFiles,
    /// Asks for the folder.
    OpenFolder,
    /// Asks for the folder.
    AddFolder,
    AddThisFolder(PathBuf),
    RemoveFolder(PathBuf),
    Browse(Place),
    Refresh,
    SortBy(SortBy),
    ReverseSort,
    MarkWatched(Vec<PathBuf>),
    /// Also forgets where the user stopped.
    MarkUnwatched(Vec<PathBuf>),
    /// Plays one with its series, or several in that order.
    Play(Vec<PathBuf>),
    /// Plays them after the current media.
    PlayNext(Vec<PathBuf>),
    /// Plays them after the whole queue.
    Enqueue(Vec<PathBuf>),
    /// Shows it in the file manager of the system.
    Reveal(PathBuf),
    TogglePlay,
    /// Closes the media.
    Stop,
    Previous,
    Next,
    Restart,
    /// Goes forward by that many seconds, or back.
    SeekBy(f64),
    Repeat(Repeat),
    ToggleMute,
    /// Changes the audio or the subtitles.
    Select(Selection),
    /// Asks for the file.
    AddSubtitles,
    /// `None` to cancel it.
    SleepTimer(Option<SleepTimer>),
    Visualizer(Visualizer),
    Framing(FramingChange),
    Audio(AudioChange),
    Subtitles(SubtitleChange),
    /// Writes what the engine is doing over the video, or not anymore.
    ToggleStatistics,
    ToggleFullscreen,
    /// Shows only the video, or everything again.
    ToggleUi,
    About,
    Quit,
}

/// What is above everything else, until a click elsewhere.
enum Popup {
    Menu(Menu),
    About,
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
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
    player: Entity<PlayerView>,
    library: Entity<Library>,
    /// Beside the video.
    lists: Entity<Lists>,
    /// The media whose folder the panel already went to.
    followed: Option<PathBuf>,
    popup: Option<Popup>,
    /// Where the menu of the title bar opens.
    menu_corner: Point<Pixels>,
    /// Looks at what to open. Asking for something else cancels it.
    looking: Option<Task<()>>,
    /// Looks for the series of what the user plays.
    finding: Option<Task<()>>,
    /// Looks for the next media that is still there.
    stepping: Option<Task<()>>,
    _events: [Subscription; 5],
}

impl Shell {
    /// Without a `target`, shows the library. `requests` are those of the
    /// applications started later.
    pub fn new(
        target: Option<Target>,
        requests: Option<Requests>,
        state: Store<State>,
        settings: Store<Settings>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let state = cx.new(|_| state);
        let settings = cx.new(|_| settings);
        let player = cx.new(|cx| PlayerView::new(settings.clone(), window, cx));
        let library = cx.new(|cx| Library::new(state.clone(), settings.clone(), cx));
        let lists = cx.new(|cx| Lists::new(state.clone(), settings.clone(), cx));
        let events = [
            cx.subscribe_in(&player, window, Self::player_event),
            cx.subscribe_in(&library, window, Self::library_event),
            cx.subscribe_in(&lists, window, Self::lists_event),
            // For the buttons of the bottom bar.
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.observe(&settings, |_, _, cx| cx.notify()),
        ];
        let mut shell = Self {
            focus,
            screen: Screen::Library,
            state,
            settings,
            player,
            library,
            lists,
            followed: None,
            popup: None,
            menu_corner: Point::default(),
            looking: None,
            finding: None,
            stepping: None,
            _events: events,
        };
        // The window closes, or the application quits: both may come first.
        cx.on_release(|shell, cx| shell.save(cx)).detach();
        cx.on_app_quit(|shell, cx| {
            shell.save(cx);
            async {}
        })
        .detach();
        if let Some(requests) = requests {
            cx.spawn_in(window, async move |shell, cx| {
                while let Ok(received) = requests.recv().await {
                    let result = shell.update_in(cx, |shell, window, cx| {
                        shell.requested(received, window, cx);
                    });
                    if result.is_err() {
                        break; // the window is closed
                    }
                }
            })
            .detach();
        }
        match target {
            Some(target) => shell.open(target, window, cx),
            None => {
                shell.show(Screen::Library, window, cx);
                shell.offer_queue(cx);
            }
        }
        shell
    }

    /// Writes what is not yet, just before the end.
    fn save(&mut self, cx: &mut App) {
        let position = self.player.read(cx).position();
        self.library.update(cx, |library, cx| {
            if let Some(position) = position {
                library.remember(&position, cx);
            }
        });
        self.state.update(cx, |state, _| state.close());
        self.settings.update(cx, |settings, _| settings.close());
    }

    fn show(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx); // what had it may disappear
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
                self.show(Screen::Library, window, cx);
            }
        }
    }

    /// Plays a file in the main part of the window, with its series in the
    /// queue. The panel stays as it is.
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
        if self.screen == Screen::Library {
            self.show(Screen::Player { panel: false }, window, cx);
        }
        self.start(path, window, cx);
    }

    /// Plays a file from where it was left, wherever the video is.
    fn start(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.stepping = None;
        let position = self.library.read(cx).resume_at(&path, cx);
        self.player
            .update(cx, |player, cx| player.open(path, position, window, cx));
    }

    /// Plays the first of these entries of the queue that is still there.
    fn step(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let found = cx.background_spawn(async move { paths.into_iter().find(|p| p.exists()) });
        self.stepping = Some(cx.spawn_in(window, async move |shell, cx| {
            let found = found.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                if let Some(path) = found {
                    store::update(&shell.state, cx, |state| state.queue.select(&path));
                    shell.start(path, window, cx);
                }
            });
        }));
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let queue = &self.state.read(cx).data().queue;
        let paths = queue.after(self.repeat(cx)).map(Path::to_owned).collect();
        self.step(paths, window, cx);
    }

    fn previous(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let queue = &self.state.read(cx).data().queue;
        let paths = queue.before(self.repeat(cx)).map(Path::to_owned).collect();
        self.step(paths, window, cx);
    }

    /// Closes the media, or gives up on opening one.
    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stepping = None;
        self.player
            .update(cx, |player, cx| player.close(window, cx));
    }

    /// Shows only the video, or everything again.
    fn toggle_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.player
            .update(cx, |player, cx| player.toggle_ui(window, cx));
        cx.notify();
    }

    fn toggle_lists(&mut self, cx: &mut Context<Self>) {
        self.lists.update(cx, Lists::toggle);
        cx.notify();
    }

    fn around(&self, cx: &App) -> Around {
        let repeat = self.repeat(cx);
        let queue = &self.state.read(cx).data().queue;
        Around {
            has_previous: queue.before(repeat).next().is_some(),
            has_next: queue.after(repeat).next().is_some(),
            lists_open: self.lists.read(cx).is_visible(),
        }
    }

    fn repeat(&self, cx: &App) -> Repeat {
        self.settings.read(cx).data().repeat
    }

    /// Without a media, shows what the queue would play.
    fn offer_queue(&mut self, cx: &mut Context<Self>) {
        if self.player.read(cx).media().is_some() {
            return;
        }
        let queue = &self.state.read(cx).data().queue;
        let next = queue.resume().next().map(Path::to_owned);
        if let Some(path) = next {
            self.player.update(cx, |player, cx| player.offer(&path, cx));
            self.library
                .update(cx, |library, cx| library.set_playing(Some(path), cx));
            cx.notify();
        }
    }

    /// Opens the library beside the video, or closes it.
    pub fn toggle_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.screen != Screen::Player { panel: true };
        if panel {
            self.follow_media(cx);
        }
        self.show(Screen::Player { panel }, window, cx);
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

    /// The menu of the title bar.
    pub fn show_menu(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let mut items = open_items();
        items.push(
            // There are none yet.
            Item::unavailable("Settings")
                .icon(icon!("settings-two-tone"))
                .separated(),
        );
        items.push(
            Item::new(format!("About {}", crate::NAME), Command::About)
                .icon(icon!("info-two-tone"))
                .shortcut(Shortcut::Shift("F1")),
        );
        self.show_items(items, self.menu_corner, cx);
    }

    pub fn set_menu_corner(&mut self, corner: Point<Pixels>) {
        self.menu_corner = corner;
    }

    /// The menu of the video.
    fn show_player_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let around = self.around(cx);
        let player = self.player.read(cx);
        let status = player.status();
        let has_media = player.media().is_some();
        let hides_ui = player.hides_ui();
        let repeat = self.repeat(cx);

        let seek = |name, by, key| {
            Item::new(name, Command::SeekBy(by))
                .shortcut(Shortcut::Key(key))
                .enabled(has_media)
        };
        let repeat = |name, mode| Item::new(name, Command::Repeat(mode)).checked(repeat == mode);
        let playback = vec![
            Item::new("From the Beginning", Command::Restart)
                .shortcut(Shortcut::Key("Home"))
                .enabled(has_media),
            seek("Forward 10 Seconds", 10.0, "→"),
            seek("Back 10 Seconds", -10.0, "←"),
            seek("Forward 1 Minute", 60.0, "↑"),
            seek("Back 1 Minute", -60.0, "↓"),
            repeat("Repeat Off", Repeat::Off).separated(),
            repeat("Repeat All", Repeat::All),
            repeat("Repeat One", Repeat::One),
        ];
        let video = vec![
            Item::new("Fullscreen", Command::ToggleFullscreen)
                .shortcut(Shortcut::Key("F"))
                .checked(window.is_fullscreen()),
        ];
        let mut audio = player.audio().items();
        audio.push(
            Item::new("Mute", Command::ToggleMute)
                .shortcut(Shortcut::Key("M"))
                .checked(status.muted)
                .separated(),
        );
        let mut subtitles = player.subtitles().items();
        subtitles.push(
            Item::new("Add Subtitles…", Command::AddSubtitles)
                .enabled(has_media)
                .separated(),
        );

        let (play, play_icon) = if status.playing {
            ("Pause", icon!("pause-two-tone"))
        } else {
            ("Play", icon!("playback-two-tone"))
        };
        let items = vec![
            Item::new(play, Command::TogglePlay)
                .icon(play_icon)
                .shortcut(Shortcut::Key("Space")),
            Item::new("Stop", Command::Stop)
                .icon(icon!("stop-two-tone"))
                .shortcut(Shortcut::Key("S"))
                .enabled(has_media),
            Item::new("Previous Item", Command::Previous)
                .icon(icon!("previous-two-tone"))
                .shortcut(Shortcut::Key("P"))
                .enabled(around.has_previous),
            Item::new("Next Item", Command::Next)
                .icon(icon!("next-two-tone"))
                .shortcut(Shortcut::Key("N"))
                .enabled(around.has_next),
            Item::new(
                if hides_ui { "Show UI" } else { "Hide UI" },
                Command::ToggleUi,
            )
            .icon(icon!("ui"))
            .shortcut(Shortcut::Secondary("\\"))
            .separated(),
            Item::submenu("Playback", playback)
                .icon(icon!("playback-selected-two-tone"))
                .separated(),
            Item::submenu("Video", video).icon(icon!("video-two-tone")),
            Item::submenu("Audio", audio).icon(icon!("audio-two-tone")),
            Item::submenu("Subtitle", subtitles).icon(icon!("subtitles-two-tone")),
            Item::new("Show Statistics", Command::ToggleStatistics)
                .icon(icon!("info-two-tone"))
                .checked(self.settings.read(cx).data().playback.statistics),
            Item::unavailable("More Settings")
                .icon(icon!("settings-two-tone"))
                .separated(),
            Item::submenu("Open Media", open_items()).icon(icon!("file-two-tone")),
            Item::new("Quit", Command::Quit)
                .shortcut(Shortcut::Secondary("Q"))
                .icon(icon!("quit-two-tone"))
                .separated(),
        ];
        self.show_items(items, window.mouse_position(), cx);
    }

    /// Opens a menu with its corner at `position`.
    fn show_items(&mut self, items: Vec<Item>, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.popup = Some(Popup::Menu(Menu::new(position, items)));
        cx.notify();
    }

    /// The menu that is open.
    pub fn menu(&mut self) -> Option<&mut Menu> {
        match &mut self.popup {
            Some(Popup::Menu(menu)) => Some(menu),
            Some(Popup::About) | None => None,
        }
    }

    fn show_about(&mut self, cx: &mut Context<Self>) {
        self.popup = Some(Popup::About);
        cx.notify();
    }

    pub fn close_popup(&mut self, cx: &mut Context<Self>) {
        self.popup = None;
        cx.notify();
    }

    pub fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::OpenFiles => self.ask_files(window, cx),
            Command::OpenFolder => self.ask_folder(window, cx),
            Command::AddFolder => {
                if self.player.read(cx).hides_ui() {
                    self.toggle_ui(window, cx);
                }
                if self.screen == (Screen::Player { panel: false }) {
                    self.show(Screen::Player { panel: true }, window, cx); // to see it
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
            Command::SortBy(by) => {
                self.library
                    .update(cx, |library, cx| library.sort_by(by, cx));
            }
            Command::ReverseSort => self.library.update(cx, Library::reverse_sort),
            Command::MarkWatched(paths) => {
                self.library
                    .update(cx, |library, cx| library.mark_watched(&paths, cx));
            }
            Command::MarkUnwatched(paths) => {
                self.library
                    .update(cx, |library, cx| library.mark_unwatched(&paths, cx));
            }
            Command::Play(paths) => {
                self.library.update(cx, Library::clear_selection);
                match <[PathBuf; 1]>::try_from(paths) {
                    Ok([path]) => self.play_from_library(path, window, cx),
                    Err(paths) => self.play_only(paths, window, cx),
                }
            }
            Command::PlayNext(paths) => {
                self.library.update(cx, Library::clear_selection);
                store::update(&self.state, cx, |state| state.queue.add_all_next(paths));
                self.offer_queue(cx);
            }
            Command::Enqueue(paths) => {
                self.library.update(cx, Library::clear_selection);
                store::update(&self.state, cx, |state| {
                    for path in paths {
                        state.queue.add(path);
                    }
                });
                self.offer_queue(cx);
            }
            Command::Reveal(path) => cx.reveal_path(&path),
            Command::TogglePlay => self.player.update(cx, |player, cx| {
                player.toggle_play(window, cx);
            }),
            Command::Stop => self.stop(window, cx),
            Command::Previous => self.previous(window, cx),
            Command::Next => self.next(window, cx),
            Command::Restart => self.player.update(cx, |player, cx| {
                player.seek_to(0.0, window, cx);
            }),
            Command::SeekBy(delta) => self.player.update(cx, |player, cx| {
                player.seek_by(delta, window, cx);
            }),
            Command::Repeat(repeat) => {
                store::update(&self.settings, cx, |settings| settings.repeat = repeat);
            }
            Command::ToggleMute => self.player.update(cx, |player, cx| {
                player.toggle_mute(window, cx);
            }),
            Command::Select(selection) => self.player.update(cx, |player, cx| {
                player.select(selection, window, cx);
            }),
            Command::AddSubtitles => self.player.update(cx, |player, cx| {
                player.ask_subtitles(window, cx);
            }),
            Command::SleepTimer(timer) => self.player.update(cx, |player, cx| {
                player.set_sleep_timer(timer, window, cx);
            }),
            Command::Visualizer(visualizer) => store::update(&self.settings, cx, |settings| {
                settings.playback.visualizer = visualizer;
            }),
            Command::Framing(change) => self.player.update(cx, |player, cx| {
                player.change_framing(change, window, cx);
            }),
            Command::Audio(change) => self.player.update(cx, |player, cx| {
                player.change_audio(change, cx);
            }),
            Command::Subtitles(change) => store::update(&self.settings, cx, |settings| {
                change.apply(&mut settings.subtitles);
            }),
            Command::ToggleStatistics => store::update(&self.settings, cx, |settings| {
                settings.playback.statistics = !settings.playback.statistics;
            }),
            Command::ToggleFullscreen => window.toggle_fullscreen(),
            Command::ToggleUi => self.toggle_ui(window, cx),
            Command::About => self.show_about(cx),
            Command::Quit => cx.quit(),
        }
    }

    /// Opens the files the user chooses with the system's dialog.
    fn ask_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choice = dialog::ask_files(cx);
        cx.spawn_in(window, async move |shell, cx| {
            let result = choice.await;
            let _ = shell.update_in(cx, |shell, window, cx| match result {
                Ok(paths) => shell.open_paths(paths, window, cx),
                Err(message) => shell.show_error(message, cx),
            });
        })
        .detach();
    }

    /// Opens the folder the user chooses with the system's dialog.
    fn ask_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choice = dialog::ask(Wanted::Folder, cx);
        cx.spawn_in(window, async move |shell, cx| {
            let result = choice.await;
            let _ = shell.update_in(cx, |shell, window, cx| match result {
                Ok(Some(path)) => shell.open(Target::Folder(path), window, cx),
                Ok(None) => {}
                Err(message) => shell.show_error(message, cx),
            });
        })
        .detach();
    }

    /// Shows an error in what takes most of the window.
    fn show_error(&mut self, message: SharedString, cx: &mut Context<Self>) {
        match self.screen {
            Screen::Player { .. } => self
                .player
                .update(cx, |player, cx| player.show_error(message, cx)),
            Screen::Library => self
                .library
                .update(cx, |library, cx| library.show_error(message, cx)),
        }
    }

    // Events.

    fn player_event(
        &mut self,
        player: &Entity<PlayerView>,
        event: &PlayerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PlayerEvent::MediaChanged => {
                if self.menu().is_some() {
                    self.popup = None; // it may list the tracks of the previous one
                }
                let media = player.read(cx).media().map(Path::to_owned);
                self.library
                    .update(cx, |library, cx| library.set_playing(media.clone(), cx));
                let chapters = player.read(cx).chapters().to_vec();
                self.lists
                    .update(cx, |lists, cx| lists.set_media(media, chapters, cx));
                cx.notify();
            }
            PlayerEvent::Progress(position) => {
                self.library
                    .update(cx, |library, cx| library.remember(position, cx));
            }
            // The library stays where the user was, beside the video.
            PlayerEvent::Expand => self.show(Screen::Player { panel: true }, window, cx),
            PlayerEvent::Ended => {
                let paths = (self.state.read(cx).data().queue).at_end(self.repeat(cx));
                self.step(paths, window, cx);
            }
            PlayerEvent::Resume => {
                let queue = &self.state.read(cx).data().queue;
                let paths = queue.resume().map(Path::to_owned).collect();
                self.step(paths, window, cx);
            }
            PlayerEvent::Previous => self.previous(window, cx),
            PlayerEvent::Next => self.next(window, cx),
            PlayerEvent::ToggleLists => self.toggle_lists(cx),
            PlayerEvent::Menu => self.show_player_menu(window, cx),
            PlayerEvent::Choose { items, at } => self.show_items(items.clone(), *at, cx),
            PlayerEvent::Typed => window.focus(&self.focus, cx),
        }
    }

    fn lists_event(
        &mut self,
        lists: &Entity<Lists>,
        event: &ListsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ListsEvent::Play(path) => {
                store::update(&self.state, cx, |state| state.queue.select(path));
                self.start(path.clone(), window, cx);
            }
            ListsEvent::Seek(position) => {
                self.player
                    .update(cx, |player, cx| player.seek_to(*position, window, cx));
            }
            ListsEvent::AddBookmark => {
                if let Some(time) = self.player.read(cx).time() {
                    lists.update(cx, |lists, cx| lists.add_bookmark(time, cx));
                }
            }
            ListsEvent::Error(message) => {
                self.player
                    .update(cx, |player, cx| player.show_error(message.clone(), cx));
            }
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
                self.play_from_library(path.clone(), window, cx);
            }
            LibraryEvent::SearchCancelled => window.focus(&self.focus, cx),
            LibraryEvent::Expand => self.show(Screen::Library, window, cx),
            LibraryEvent::Menu(items) => {
                self.show_items(items.clone(), window.mouse_position(), cx);
            }
        }
    }

    fn dropped(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        self.open_paths(paths.0.to_vec(), window, cx);
    }

    /// Opens a file or a folder, or plays several files.
    fn open_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = paths.first().cloned() else {
            return;
        };
        if paths.len() == 1 {
            self.look_at(first, window, cx);
            return;
        }
        let media = lists::among(&paths);
        if media.is_empty() {
            self.look_at(first, window, cx);
            return;
        }
        self.play_only(media, window, cx);
    }

    fn play_from_library(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.followed = Some(path.clone()); // the library is already there
        self.play(path, window, cx);
    }

    /// Plays exactly those, in that order, without their series.
    fn play_only(&mut self, media: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        store::update(&self.state, cx, |state| state.queue.replace(media));
        self.finding = None;
        if self.screen == Screen::Library {
            self.show(Screen::Player { panel: false }, window, cx);
        }
        self.next(window, cx);
    }

    /// The user started the application again: this window answers instead.
    fn requested(&mut self, received: Received, window: &mut Window, cx: &mut Context<Self>) {
        let request = received.take();
        match request.activation_token {
            Some(token) => window.activate_window_with_token(token),
            None => window.activate_window(),
        }
        if let Some(path) = request.open {
            self.look_at(path.into(), window, cx);
        }
    }

    /// Opens a file or a folder, once it is known which one it is.
    fn look_at(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let target = cx.background_spawn(async move { Target::at(&path) });
        self.looking = Some(cx.spawn_in(window, async move |shell, cx| {
            let target = target.await;
            let _ = shell.update_in(cx, |shell, window, cx| shell.open(target, window, cx));
        }));
    }

    fn key_pressed(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        if self.popup.is_some() {
            if key == "escape" {
                self.close_popup(cx);
            }
            return;
        }
        let shows_library = self.screen != (Screen::Player { panel: false });
        // Ctrl, or Cmd on a Mac.
        if keystroke.modifiers.secondary(cx) {
            match key {
                "o" if event.is_held => {}
                "o" if keystroke.modifiers.shift => self.ask_folder(window, cx),
                "o" => self.ask_files(window, cx),
                "q" => cx.quit(),
                "\\" if !event.is_held && self.screen != Screen::Library => {
                    self.toggle_ui(window, cx);
                }
                "f" if shows_library => {
                    self.library
                        .update(cx, |library, cx| library.focus_search(window, cx));
                }
                "a" if shows_library && !self.library.read(cx).is_searching(window, cx) => {
                    self.library.update(cx, Library::select_all);
                }
                _ => {}
            }
            return;
        }
        if key == "f1" && keystroke.modifiers == Modifiers::shift() {
            self.show_about(cx);
            return;
        }
        // Letters are for the field in which the user is typing.
        let is_typing = self.library.read(cx).is_searching(window, cx)
            || self.player.read(cx).is_typing(window, cx);
        if keystroke.modifiers.modified() || is_typing {
            return;
        }
        match key {
            "n" | "p" | "s" if event.is_held => return,
            "n" => return self.next(window, cx),
            "p" => return self.previous(window, cx),
            "s" if self.player.read(cx).media().is_some() => return self.stop(window, cx),
            "escape" if shows_library && self.library.read(cx).has_selection() => {
                return self.library.update(cx, Library::clear_selection);
            }
            _ => {}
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
                self.show(Screen::Player { panel: false }, window, cx);
            }
            (Screen::Library, _) => {}
        }
    }
}

/// Items to open something, or to add it to the library.
fn open_items() -> Vec<Item> {
    vec![
        Item::new("Open File(s)…", Command::OpenFiles)
            .icon(icon!("file-two-tone"))
            .shortcut(Shortcut::Secondary("O")),
        Item::new("Open Folder…", Command::OpenFolder)
            .icon(icon!("folder-two-tone"))
            .shortcut(Shortcut::SecondaryShift("O")),
        Item::new("Add Folder to Library…", Command::AddFolder).icon(icon!("new-folder-two-tone")),
    ]
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let player = self.player.read(cx);
        let (title, folder) = (player.title(), player.folder());
        let is_active = player.is_active();
        let shows_bottom_bar = player.shows_bottom_bar(window);
        let hides_ui = player.hides_ui();
        let shows_panel = player.status().panel_open.is_some();
        let fullscreen = window.is_fullscreen();
        // Redrawn only when it changes, and not for each picture of the video.
        let library = (self.library.clone()).cached(StyleRefinement::default().size_full());

        let around = self.around(cx);
        // In full screen, both panels would be over the same part of the video.
        let has_room = !fullscreen || (shows_bottom_bar && !shows_panel);
        let shows_lists = around.lists_open && has_room && !hides_ui;
        let lists = div()
            .flex_none()
            .w(lists::PANEL_WIDTH)
            .p(LISTS_MARGIN)
            .child((self.lists.clone()).cached(StyleRefinement::default().size_full()));

        let (panel_button, content) = match self.screen {
            Screen::Player { panel } => (
                PanelButton::Shown {
                    open: panel,
                    folder,
                },
                div()
                    .flex()
                    .when(panel && !fullscreen && !hides_ui, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .w(library::PANEL_WIDTH)
                                .h_full()
                                .child(library),
                        )
                    })
                    .child(div().flex_1().min_w_0().h_full().child(self.player.clone()))
                    .when(shows_lists, |row| {
                        row.child(if fullscreen {
                            // Over the video, like the bar.
                            lists
                                .absolute()
                                .top_0()
                                .right_0()
                                .bottom(controls::BAR_OVER_VIDEO)
                        } else {
                            lists.h_full().pl_0()
                        })
                    }),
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
            .when((!fullscreen || !in_player) && !hides_ui, |root| {
                root.child(title_bar::title_bar(title, panel_button, window, cx))
            })
            .child(content.relative().flex_1().min_h(px(0.0)).w_full())
            .when(in_player && shows_bottom_bar, |root| {
                root.child(self.player.update(cx, |player, cx| {
                    let cues = player.cue_marks(cx);
                    controls::bottom_bar(&player.status(), cues, &around, window, cx)
                }))
            })
            .when_some(self.popup.as_ref(), |root, popup| match popup {
                Popup::Menu(menu) => root.child(menu::overlay(menu, window, cx)),
                Popup::About => root.child(about::overlay(cx)),
            })
            .when(
                title_bar::owns_frame(window) && !window.is_maximized(),
                |root| root.children(title_bar::resize_borders()),
            )
    }
}
