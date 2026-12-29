//! The window: places the player and the library, and gives them the keys.

use std::path::{Path, PathBuf};
use std::time::Duration;

use engine::subtitles::is_subtitle_file;
use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, Context, Entity, ExternalPaths, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton,
    ParentElement as _, Pixels, Point, Render, SharedString, StyleRefinement, Styled as _,
    Subscription, Task, Window, WindowHandle, div, prelude::FluentBuilder as _, px, rgb,
};
use log::{error, warn};

use crate::controls::Around;
use crate::dialog::{self, Wanted};
use crate::framing::FramingChange;
use crate::icons::icon;
use crate::instance::{Received, Requests};
use crate::language::Language;
use crate::library::{self, Address, Display, Library, LibraryEvent, Move, Place, RemotePath};
use crate::lists::{self, Lists, ListsEvent, Opened};
use crate::media_controls::{self, MediaControls, Shown};
use crate::media_session;
use crate::menu::{self, Item, Menu, Shortcut};
use crate::motion::{self, Presence};
use crate::online_subtitles::request_form::{RequestForm, RequestFormEvent};
use crate::online_subtitles::sign_in::{SignIn, SignInEvent};
use crate::panel::{Tab, TracksTab};
use crate::pip::{MainWindow, Pip};
use crate::playback::SleepTimer;
use crate::preferences::{self, Page, Preferences, PreferencesEvent, Step};
use crate::settings::{Change, Repeat, Settings, SortBy, SubtitleChange};
use crate::sharing::{AddDevice, AddDeviceEvent, ServerWindow, Sharing};
use crate::state::State;
use crate::store::{self, Store};
use crate::title_bar::{self, PanelButton};
use crate::track_sources::{Input, TrackSources};
use crate::tracks::Selection;
use crate::view::{Placement, PlayerEvent, PlayerView};
use crate::window_bounds::{self, SavedBounds};
use crate::{about, controls, layout};
use engine::subtitles::TrackId;

/// Between the lists and what is beside them.
const LISTS_MARGIN: Pixels = px(6.0);
/// How long a popup says that something was copied.
pub const COPIED_FOR: Duration = Duration::from_secs(2);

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
    /// Forgets that they were played, and where the user stopped.
    Forget(Vec<PathBuf>),
    /// Plays one with its series, or several in that order.
    Play(Vec<PathBuf>),
    /// Plays them after the current media.
    PlayNext(Vec<PathBuf>),
    /// Plays them after the whole queue.
    Enqueue(Vec<PathBuf>),
    /// Starts a selection with this folder or media, to select others.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only on android yet")
    )]
    SelectMore(PathBuf),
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
    /// Looks for subtitles in this language on the internet too, or not
    /// anymore.
    ToggleSearchLanguage(Language),
    /// Moves the file of a track to the trash, and takes the track away.
    TrashSubtitles(TrackId),
    /// Shows the popup to sign in to OpenSubtitles, or out.
    SignIn,
    /// `None` to cancel it.
    SleepTimer(Option<SleepTimer>),
    Framing(FramingChange),
    /// Changes any setting.
    Change(Change),
    Subtitles(SubtitleChange),
    /// Writes what the engine is doing over the video, or not anymore.
    ToggleStatistics,
    ToggleFullscreen,
    /// Plays the video in a small window above the others.
    PictureInPicture,
    /// Opens the window to share the library with other devices.
    Sharing,
    /// Plays a media of another device.
    Stream(RemotePath),
    /// Shows the popup to add a device whose library to read.
    AddDevice,
    /// Forgets a device whose library was read.
    RemoveDevice(share::EndpointId),
    /// Shows only the video, or everything again.
    ToggleUi,
    /// Shows the library beside the video, or not anymore.
    ToggleLibrary,
    /// Shows the queue beside the video, or not anymore.
    ToggleQueue,
    /// Opens the panel over the video on this tab, or closes it.
    TogglePanel(Tab),
    /// Shows all the settings, from the last page or this one.
    Settings(Option<Page>),
    /// Forgets how far each media was played.
    ClearHistory,
    About,
    Quit,
}

impl Command {
    pub fn change(change: impl Fn(&mut Settings) + 'static) -> Self {
        Self::Change(Change::new(change))
    }
}

/// The area in front, which the keyboard goes through with Tab.
enum Front {
    /// Its elements are tab stops, inside this handle.
    Area(FocusHandle),
    /// It has its own cursor: see [`Library::move_cursor`].
    Library,
}

/// What is above everything else but a menu, until a click elsewhere.
enum Popup {
    About,
    SignIn,
    /// Changes the request of the subtitles searched on the internet.
    Request,
    AddDevice,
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
    preferences: Entity<Preferences>,
    /// Kept while hidden, not to stop a sign in.
    sign_in: Entity<SignIn>,
    request_form: Entity<RequestForm>,
    add_device: Entity<AddDevice>,
    /// The version was copied from the About popup, which says so until it ends.
    version_copied: Option<Task<()>>,
    /// The preferences are over the rest.
    shows_preferences: bool,
    /// How much is shown of the library and the lists beside the video, and of
    /// the preferences.
    library_shown: Presence,
    lists_shown: Presence,
    preferences_shown: Presence,
    /// Where the window is, to open it there the next time.
    bounds: SavedBounds,
    /// Where to go back when the window leaves the full screen: the player was
    /// a small card before `f` made it take the whole screen.
    before_fullscreen: Option<Screen>,
    /// The media whose folder the panel already went to.
    followed: Option<PathBuf>,
    popup: Option<Popup>,
    /// Above everything, a popup too.
    menu: Option<Menu>,
    /// Around the menu: what Tab and the arrows go through while it is open.
    menu_area: FocusHandle,
    /// Around the popup: what Tab goes through while it is open.
    popup_area: FocusHandle,
    /// What had the focus when the menu opened, which gets it back.
    menu_opener: Option<FocusHandle>,
    /// Where the menu of the title bar opens.
    menu_corner: Point<Pixels>,
    /// Looks at what to open. Asking for something else cancels it.
    looking: Option<Task<()>>,
    /// Looks for the series of what the user plays.
    finding: Option<Task<()>>,
    /// Connects to a device, to play one of its media.
    streaming: Option<Task<()>>,
    /// Looks for the next media that is still there.
    stepping: Option<Task<()>>,
    /// Shows the video alone, while the window of the shell is closed.
    pip: Option<WindowHandle<Pip>>,
    /// The library shared with other devices.
    sharing: Entity<Sharing>,
    /// Where the user decides who reads the library, while it is open.
    sharing_window: Option<WindowHandle<ServerWindow>>,
    /// What plays, shown by the system outside the app.
    media_controls: MediaControls,
    /// The window where the shell or the picture in picture is.
    window: AnyWindowHandle,
    _events: [Subscription; 3],
    /// Those that end with [`Self::window`].
    attached: Vec<Subscription>,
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
        let sharing = cx.new(|cx| Sharing::new(state.clone(), cx));
        let library =
            cx.new(|cx| Library::new(state.clone(), settings.clone(), sharing.clone(), cx));
        let lists = cx.new(|cx| Lists::new(state.clone(), settings.clone(), cx));
        let preferences =
            cx.new(|cx| Preferences::new(state.clone(), settings.clone(), window, cx));
        let sign_in = cx.new(|cx| SignIn::new(state.clone(), cx));
        let request_form = cx.new(|cx| RequestForm::new(settings.clone(), cx));
        let add_device = cx.new(AddDevice::new);
        let volume = (state.read(cx).data().volume)
            .filter(|_| settings.read(cx).data().audio.remember_volume);
        if let Some(volume) = volume {
            player.update(cx, |player, cx| {
                player.set_volume(volume, false, window, cx)
            });
        }
        let events = [
            // For the buttons of the bottom bar.
            cx.observe(&state, |shell, _, cx| {
                shell.show_media_controls(cx);
                cx.notify();
            }),
            cx.observe(&settings, |shell, settings, cx| {
                apply_motion(&settings, cx);
                shell.show_media_controls(cx);
                cx.notify();
            }),
            cx.observe(&player, |shell, _, cx| shell.show_media_controls(cx)),
        ];
        let (media_controls, media_requests) = MediaControls::start(cx);
        apply_motion(&settings, cx);
        let mut shell = Self {
            focus,
            screen: Screen::Library,
            state,
            settings,
            player,
            library,
            lists,
            preferences,
            sign_in,
            request_form,
            add_device,
            version_copied: None,
            shows_preferences: false,
            // Not there at all if there is something to play.
            library_shown: Presence::new(!matches!(target, Some(Target::Media(_)))),
            lists_shown: Presence::new(false),
            preferences_shown: Presence::new(false),
            bounds: SavedBounds::of(window.window_bounds()),
            before_fullscreen: None,
            followed: None,
            popup: None,
            menu: None,
            menu_area: cx.focus_handle(),
            popup_area: cx.focus_handle(),
            menu_opener: None,
            menu_corner: Point::default(),
            looking: None,
            finding: None,
            streaming: None,
            stepping: None,
            pip: None,
            sharing,
            sharing_window: None,
            media_controls,
            window: window.window_handle(),
            _events: events,
            attached: Vec::new(),
        };
        shell.attach(window, cx);
        // The window closes, or the application quits: both may come first.
        cx.on_release(|shell, cx| shell.save(cx)).detach();
        cx.on_app_quit(|shell, cx| {
            shell.save(cx);
            async {}
        })
        .detach();
        if let Some(requests) = requests {
            // In whichever window there is then.
            cx.spawn(async move |shell, cx| {
                while let Ok(received) = requests.recv().await {
                    let Ok(window) = shell.read_with(cx, |shell, _| shell.window) else {
                        break; // the application quits
                    };
                    let shell = shell.clone();
                    let _ = window.update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| shell.requested(received, window, cx))
                    });
                }
            })
            .detach();
        }
        // In whichever window there is then, too.
        cx.spawn(async move |shell, cx| {
            while let Ok(request) = media_requests.recv().await {
                let Ok(window) = shell.read_with(cx, |shell, _| shell.window) else {
                    break;
                };
                let shell = shell.clone();
                let _ = window.update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| shell.media_request(request, window, cx))
                });
            }
        })
        .detach();
        shell.show_media_controls(cx);
        match target {
            Some(target) => shell.open(target, window, cx),
            None => {
                shell.show(Screen::Library, window, cx);
                shell.offer_queue(cx);
            }
        }
        shell
    }

    /// Follows the events of the views in `window`, which takes the keys.
    fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window = window.window_handle();
        let mut attached = vec![
            cx.subscribe_in(&self.player, window, Self::player_event),
            cx.subscribe_in(&self.library, window, Self::library_event),
            cx.subscribe_in(&self.lists, window, Self::lists_event),
            cx.subscribe_in(&self.preferences, window, Self::preferences_event),
            cx.subscribe_in(&self.sign_in, window, Self::sign_in_event),
            cx.subscribe_in(&self.request_form, window, Self::request_form_event),
            cx.subscribe_in(&self.add_device, window, Self::add_device_event),
            // What had the focus is gone (a tab once chosen, the search once
            // closed): without this, the keys would not reach the shell anymore.
            cx.on_focus_lost(window, |shell, window, cx| {
                let target = window.focus_lost_restore_target(cx);
                window.focus(target.as_ref().unwrap_or(&shell.focus), cx);
            }),
        ];
        if self.pip.is_none() {
            attached.push(cx.observe_window_bounds(window, |shell, window, cx| {
                shell.bounds.follow(window);
                if !window.is_fullscreen()
                    && let Some(screen) = shell.before_fullscreen.take()
                {
                    shell.show(screen, window, cx);
                }
            }));
        }
        self.attached = attached;
        window.focus(&self.focus, cx);
        self.player
            .update(cx, |player, cx| player.attach(window, cx));
        self.preferences
            .update(cx, |preferences, cx| preferences.attach(window, cx));
    }

    /// Tells the system what plays, if that changed.
    fn show_media_controls(&mut self, cx: &mut Context<Self>) {
        let player = self.player.read(cx);
        let repeat = self.repeat(cx);
        let queue = &self.state.read(cx).data().queue;
        let shown = Shown {
            session: player.session(),
            media: player.media().map(Path::to_owned),
            can_next: queue.after(repeat).next().is_some(),
            can_previous: queue.before(repeat).next().is_some(),
            volume: f64::from(player.heard_volume()),
            repeat,
        };
        self.media_controls.show(shown);
    }

    /// What the user asks from the media controls of the system.
    fn media_request(
        &mut self,
        request: media_controls::Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use media_controls::Request;
        use media_session::Command;
        let player = self.player.clone();
        match request {
            Request::Player(command) => match command {
                Command::Play => player.update(cx, |p, cx| p.set_playing(true, window, cx)),
                Command::Pause => player.update(cx, |p, cx| p.set_playing(false, window, cx)),
                Command::Toggle => player.update(cx, |p, cx| p.toggle_play(window, cx)),
                Command::Seek(position) => {
                    player.update(cx, |p, cx| p.seek_to(position, window, cx))
                }
                Command::SeekBy(delta) => player.update(cx, |p, cx| p.seek_by(delta, window, cx)),
                Command::Stop => self.stop(window, cx),
                Command::Next => self.next(window, cx),
                Command::Previous => self.previous(window, cx),
                Command::Show => window.activate_window(),
            },
            Request::Quit => cx.quit(),
            Request::Volume(volume) => {
                player.update(cx, |p, cx| p.set_volume(volume, false, window, cx))
            }
            Request::Repeat(repeat) => {
                store::update(&self.settings, cx, |settings| settings.repeat = repeat)
            }
            Request::Speed(speed) => {
                let speed = speed.clamp(engine::MIN_SPEED, engine::MAX_SPEED);
                player.update(cx, |p, cx| p.set_speed(speed, window, cx))
            }
        }
    }

    /// Takes the keys of the window where it is shown.
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Moves the video to a small window above the others, and closes this
    /// one. Only for a video.
    fn enter_pip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(aspect) = self.player.read(cx).aspect() else {
            return;
        };
        if self.pip.is_some() {
            return;
        }
        self.forget_popups(cx);
        let saved = self.state.read(cx).data().pip;
        let (shell, player, main) = (cx.entity(), self.player.clone(), window.window_handle());
        let main_window = match window.is_fullscreen() {
            true => MainWindow::Fullscreen,
            false => MainWindow::Windowed,
        };
        let opening = Pip::open(shell.clone(), player, saved, aspect, main_window, cx);
        cx.spawn(async move |_, cx| {
            let pip = match opening.await {
                Ok(pip) => pip,
                Err(e) => return error!("cannot open the picture in picture: {e:#}"),
            };
            let _ = pip.update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.pip = Some(pip);
                    shell.attach(window, cx);
                    let screen = shell.screen;
                    shell.show(screen, window, cx);
                });
            });
            let _ = main.update(cx, |_, window, _| window.remove_window());
        })
        .detach();
    }

    /// Opens this window again where it was, and closes the picture in
    /// picture. The video goes on.
    pub fn leave_pip(&mut self, cx: &mut Context<Self>) {
        let Some(pip) = self.pip else {
            return;
        };
        let shell = cx.entity();
        let main_window = pip.read(cx).map_or(MainWindow::Windowed, Pip::main);
        let bounds = window_bounds::initial(Some(self.bounds), cx);
        let options = crate::window_options(bounds, cx);
        let opening = cx.open_window(options, move |window, cx| {
            shell.update(cx, |shell, cx| {
                shell.remember_pip(cx);
                shell.pip = None;
                shell.attach(window, cx);
                let screen = shell.screen;
                shell.show(screen, window, cx);
            });
            // Over what it keeps: the bounds from before, maximized or not.
            if main_window == MainWindow::Fullscreen {
                window.toggle_fullscreen();
            }
            shell
        });
        cx.spawn(async move |_, cx| match opening.await {
            Ok(_) => {
                let _ = pip.update(cx, |_, window, _| window.remove_window());
            }
            Err(e) => error!("cannot open the window again: {e:#}"),
        })
        .detach();
    }

    /// Writes where the picture in picture is, to open it there next time.
    fn remember_pip(&mut self, cx: &mut App) {
        let Some(bounds) = (self.pip).and_then(|pip| pip.read(cx).ok().map(Pip::bounds)) else {
            return;
        };
        if self.state.read(cx).data().pip != Some(bounds) {
            store::update(&self.state, cx, |state| state.pip = Some(bounds));
        }
    }

    /// Writes what is not yet, just before the end.
    fn save(&mut self, cx: &mut App) {
        self.remember_pip(cx);
        let position = self.player.read(cx).position();
        self.library.update(cx, |library, cx| {
            if let Some(position) = position {
                library.remember(&position, cx);
            }
        });
        let volume = self.player.read(cx).volume();
        let bounds = self.bounds;
        self.state.update(cx, |state, _| {
            if state.data().volume != Some(volume) || state.data().window != Some(bounds) {
                state.update(|state| {
                    state.volume = Some(volume);
                    state.window = Some(bounds);
                });
            }
            state.close();
        });
        self.settings.update(cx, |settings, _| settings.close());
    }

    fn show(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx); // what had it may disappear
        if screen != self.screen {
            self.before_fullscreen = None;
        }
        self.screen = screen;
        let (placement, display) = match screen {
            _ if self.pip.is_some() => (Placement::Pip, None),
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
                let has_media = self.player.read(cx).has_media();
                if has_media && is_subtitle_file(&path) {
                    self.player.update(cx, |player, cx| {
                        player.open_subtitles(path, cx);
                    });
                } else {
                    self.play(path, window, cx);
                }
            }
            Target::Folder(path) => {
                self.library
                    .update(cx, |library, cx| library.go(Place::local(path), cx));
                self.show(Screen::Library, window, cx);
            }
        }
    }

    /// Makes the player a small card above the library, or brings it back as
    /// a click on the card does.
    fn toggle_mini(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.screen {
            Screen::Player { .. } => self.show(Screen::Library, window, cx),
            Screen::Library if self.player.read(cx).is_active() => {
                self.expand(Screen::Player { panel: true }, window, cx);
            }
            Screen::Library => {}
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
        let chosen = self.state.read(cx).data().choices.of(&path);
        self.player.update(cx, |player, cx| {
            player.open(path, position, chosen, window, cx);
        });
    }

    /// Takes the small card to `screen`, and plays what it only offered.
    fn expand(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<Self>) {
        self.show(screen, window, cx);
        if self.player.read(cx).can_resume() {
            self.resume(window, cx);
        }
    }

    /// Plays the media of the queue, where it was left.
    fn resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let queue = &self.state.read(cx).data().queue;
        let paths = queue.resume().map(Path::to_owned).collect();
        self.step(paths, window, cx);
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

    /// Closes the media, or gives up on opening one, or on the one offered,
    /// and goes back to the library.
    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stepping = None;
        self.player
            .update(cx, |player, cx| player.close(window, cx));
        if self.screen != Screen::Library {
            self.show(Screen::Library, window, cx);
        }
    }

    /// Shows only the video, or everything again.
    fn toggle_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.player
            .update(cx, |player, cx| player.toggle_ui(window, cx));
        cx.notify();
    }

    fn toggle_queue(&mut self, cx: &mut Context<Self>) {
        self.lists.update(cx, Lists::toggle_queue);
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
        if self.player.read(cx).has_media() {
            return;
        }
        let queue = &self.state.read(cx).data().queue;
        let next = queue.resume().next().map(Path::to_owned);
        if let Some(path) = next {
            let history = &self.state.read(cx).data().history;
            let done = history.get(&path).map(|progress| progress.done());
            self.player
                .update(cx, |player, cx| player.offer(&path, done, cx));
            self.library.update(cx, |library, cx| {
                library.set_playing(Some(Address::Local(path)), cx)
            });
            cx.notify();
        }
    }

    /// Shows Recent, beside the video if it was alone, or goes back to the
    /// library from there.
    fn toggle_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen == (Screen::Player { panel: false }) {
            self.show(Screen::Player { panel: true }, window, cx);
            self.library
                .update(cx, |library, cx| library.enter(Place::Recent, cx));
        } else {
            self.library.update(cx, Library::toggle_recent);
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
            let place = Place::local(folder.to_owned());
            self.library.update(cx, |library, cx| library.go(place, cx));
        }
        self.followed = media;
    }

    /// The menu of the title bar.
    pub fn show_menu(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let mut items = open_items();
        items.push(
            Item::new("Share the Library…", Command::Sharing)
                .icon(icon!("streaming-two-tone"))
                .separated(),
        );
        items.push(
            Item::new("Settings", Command::Settings(None))
                .icon(icon!("settings-two-tone"))
                .shortcut(Shortcut::Secondary(","))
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
        let status = player.status(cx);
        let has_media = player.has_media();
        let hides_ui = player.hides_ui();
        let repeat = self.repeat(cx);

        let controls = self.settings.read(cx).data().controls;
        let (short, long) = (controls.short_skip, controls.long_skip);
        let seek = |name: &str, skip: u32, way: f64, shortcut| {
            let name = format!("{name} {}", layout::whole_time(skip));
            Item::new(name, Command::SeekBy(way * f64::from(skip)))
                .shortcut(shortcut)
                .enabled(has_media)
        };
        let repeat = |name, mode| Item::new(name, Command::Repeat(mode)).checked(repeat == mode);
        let playback = vec![
            Item::new("From the Beginning", Command::Restart)
                .shortcut(Shortcut::Key("Home"))
                .enabled(has_media),
            seek("Forward", short, 1.0, Shortcut::Key("→")),
            seek("Back", short, -1.0, Shortcut::Key("←")),
            seek("Forward", long, 1.0, Shortcut::Secondary("→")),
            seek("Back", long, -1.0, Shortcut::Secondary("←")),
            repeat("Repeat Off", Repeat::Off).separated(),
            repeat("Repeat All", Repeat::All),
            repeat("Repeat One", Repeat::One),
        ];
        let video = vec![
            Item::new("Fullscreen", Command::ToggleFullscreen)
                .shortcut(Shortcut::Key("F"))
                .checked(window.is_fullscreen()),
            Item::new("Picture in Picture", Command::PictureInPicture)
                .shortcut(Shortcut::Key("I"))
                .enabled(player.aspect().is_some()),
        ];
        let panel = |name, tab: TracksTab, key| {
            let tab = Tab::Tracks(tab);
            Item::new(name, Command::TogglePanel(tab))
                .shortcut(Shortcut::Key(key))
                .checked(status.panel_open == Some(tab))
        };
        let mut audio = player.audio().items();
        audio.push(
            Item::new("Mute", Command::ToggleMute)
                .shortcut(Shortcut::Key("M"))
                .checked(status.muted)
                .separated(),
        );
        audio.push(panel("Audio Tracks", TracksTab::Audio, "A"));
        let mut subtitles = player.subtitles(cx).items();
        subtitles.push(
            Item::new("Add Subtitles…", Command::AddSubtitles)
                .enabled(has_media)
                .separated(),
        );
        subtitles.push(panel("Subtitle Tracks", TracksTab::Subtitles, "S"));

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
                .shortcut(Shortcut::Key("W"))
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
            .shortcut(Shortcut::Key("H"))
            .separated(),
            Item::new("Library", Command::ToggleLibrary)
                .shortcut(Shortcut::Key("B"))
                .checked(self.screen == Screen::Player { panel: true }),
            Item::new("Queue", Command::ToggleQueue)
                .shortcut(Shortcut::Key("L"))
                .checked(self.lists.read(cx).is_visible()),
            Item::submenu("Playback", playback)
                .icon(icon!("playback-selected-two-tone"))
                .separated(),
            Item::submenu("Video", video).icon(icon!("video-two-tone")),
            Item::submenu("Audio", audio).icon(icon!("audio-two-tone")),
            Item::submenu("Subtitle", subtitles).icon(icon!("subtitles-two-tone")),
            Item::new("Show Statistics", Command::ToggleStatistics)
                .icon(icon!("info-two-tone"))
                .checked(self.settings.read(cx).data().playback.statistics),
            Item::new("More Settings", Command::Settings(None))
                .icon(icon!("settings-two-tone"))
                .shortcut(Shortcut::Secondary(","))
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
    /// The same, for a menu opened from what has the focus, which gets it back.
    fn show_items_from(
        &mut self,
        items: Vec<Item>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_items(items, position, cx);
        self.menu_opener = window.focused(cx);
    }

    fn show_items(&mut self, items: Vec<Item>, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.menu_opener = None;
        self.menu = Some(Menu::new(position, items, Input::KeyboardAndMouse));
        cx.notify();
    }

    /// The menu that is open.
    pub fn menu(&mut self) -> Option<&mut Menu> {
        self.menu.as_mut()
    }

    fn show_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = Some(Popup::SignIn);
        self.sign_in
            .update(cx, |sign_in, cx| sign_in.shown(window, cx));
        cx.notify();
    }

    fn sign_in_event(
        &mut self,
        _: &Entity<SignIn>,
        event: &SignInEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SignInEvent::Close => self.dismiss_popup(window, cx),
            // Escape: with a keyboard, nothing is left to do in the popup.
            SignInEvent::Typed => self.dismiss_popup(window, cx),
        }
    }

    fn show_request(
        &mut self,
        sources: &Entity<TrackSources>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popup = Some(Popup::Request);
        (self.request_form).update(cx, |form, cx| form.shown(sources, window, cx));
        cx.notify();
    }

    fn request_form_event(
        &mut self,
        _: &Entity<RequestForm>,
        event: &RequestFormEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            RequestFormEvent::Close => {
                self.menu = None;
                self.dismiss_popup(window, cx);
            }
            RequestFormEvent::Typed => self.dismiss_popup(window, cx),
            RequestFormEvent::Choose { items, at } => {
                self.show_items_from(items.clone(), *at, window, cx)
            }
        }
    }

    /// Brings the window of the shared library to the front, or opens it.
    fn show_sharing(&mut self, cx: &mut Context<Self>) {
        let shown = (self.sharing_window).is_some_and(|handle| {
            handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        });
        if shown {
            return;
        }
        let opening = ServerWindow::open(self.sharing.clone(), cx);
        cx.spawn(async move |shell, cx| match opening.await {
            Ok(handle) => {
                let _ = shell.update(cx, |shell, _| shell.sharing_window = Some(handle));
            }
            Err(e) => log::error!("cannot open the window of the shared library: {e:#}"),
        })
        .detach();
    }

    fn show_about(&mut self, cx: &mut Context<Self>) {
        self.popup = Some(Popup::About);
        cx.notify();
    }

    /// The About popup says that the version was copied, for a moment.
    pub fn version_copied(&mut self, cx: &mut Context<Self>) {
        self.version_copied = Some(cx.spawn(async |shell, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = shell.update(cx, |shell, cx| {
                shell.version_copied = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Closes the menu, or else the popup, and takes back the keys from a
    /// field it may have. A popup below a menu keeps them.
    pub fn dismiss_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let menu = self.menu.take();
        cx.notify();
        if menu.is_some() {
            if let Some(opener) = self.menu_opener.take() {
                return window.focus(&opener, cx);
            }
            if self.popup.is_some() {
                return;
            }
        }
        if let Some(Popup::Request) = self.popup.take() {
            (self.request_form).update(cx, |form, cx| form.closed(window, cx));
        }
        window.focus(&self.focus, cx);
    }

    /// Closes the menu, once an item is chosen.
    pub fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(opener) = self.menu_opener.take() {
            window.focus(&opener, cx);
        }
        cx.notify();
    }

    /// Closes the menu and the popup, without searching again.
    fn forget_popups(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.popup = None;
        self.request_form.update(cx, |form, _| form.forget());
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
            Command::Forget(paths) => {
                self.library
                    .update(cx, |library, cx| library.forget(&paths, cx));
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
            command @ Command::SelectMore(_) => {
                warn!("{command:?} is not available on the desktop");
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
            Command::SignIn => self.show_sign_in(window, cx),
            Command::TrashSubtitles(track) => self.player.update(cx, |player, cx| {
                player.trash_subtitles(track, window, cx);
            }),
            Command::ToggleSearchLanguage(language) => {
                store::update(&self.settings, cx, |settings| {
                    settings.subtitles.toggle_search_language(language);
                });
            }
            Command::SleepTimer(timer) => self.player.update(cx, |player, cx| {
                player.set_sleep_timer(timer, window, cx);
            }),
            Command::Framing(change) => self.player.update(cx, |player, cx| {
                player.change_framing(change, window, cx);
            }),
            Command::Change(change) => {
                store::update(&self.settings, cx, |settings| change.apply(settings));
            }
            Command::Subtitles(change) => store::update(&self.settings, cx, |settings| {
                change.apply(&mut settings.subtitles);
            }),
            Command::ToggleStatistics => store::update(&self.settings, cx, |settings| {
                settings.playback.statistics = !settings.playback.statistics;
            }),
            Command::ToggleFullscreen => window.toggle_fullscreen(),
            Command::PictureInPicture => self.enter_pip(window, cx),
            Command::Sharing => self.show_sharing(cx),
            Command::Stream(media) => self.stream(media, window, cx),
            Command::AddDevice => self.show_add_device(window, cx),
            Command::RemoveDevice(server) => {
                (self.sharing).update(cx, |sharing, cx| sharing.remove_device(server, cx));
            }
            Command::ToggleUi => self.toggle_ui(window, cx),
            Command::ToggleLibrary => self.toggle_panel(window, cx),
            Command::ToggleQueue => self.toggle_queue(cx),
            Command::TogglePanel(tab) => self.player.update(cx, |player, cx| {
                player.toggle_panel(tab, window, cx);
            }),
            Command::Settings(page) => self.show_preferences(page, window, cx),
            Command::ClearHistory => self.library.update(cx, Library::clear_history),
            Command::About => self.show_about(cx),
            Command::Quit => cx.quit(),
        }
    }

    /// Opens all the settings on a page, or on the last one.
    fn show_preferences(
        &mut self,
        page: Option<Page>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.player
            .update(cx, |player, cx| player.show_panel(None, window, cx));
        if let Some(page) = page {
            self.preferences
                .update(cx, |preferences, cx| preferences.show(page, cx));
        }
        self.shows_preferences = true;
        window.focus(&self.focus, cx);
        self.preferences
            .update(cx, Preferences::focus_search_once_shown);
        cx.notify();
    }

    fn hide_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shows_preferences = false;
        window.focus(&self.focus, cx); // the field being typed disappears
        cx.notify();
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
                // They may be about the previous one.
                if self.menu.is_some() || matches!(self.popup, Some(Popup::Request)) {
                    self.forget_popups(cx);
                }
                let media = player.read(cx).media().map(Path::to_owned);
                let address = player.read(cx).address().cloned();
                self.library
                    .update(cx, |library, cx| library.set_playing(address, cx));
                let chapters = player.read(cx).chapters().to_vec();
                self.lists
                    .update(cx, |lists, cx| lists.set_media(media, chapters, cx));
                cx.notify();
            }
            PlayerEvent::Progress(position) => {
                self.library
                    .update(cx, |library, cx| library.remember(position, cx));
            }
            PlayerEvent::Chosen { media, chosen } => {
                self.library.update(cx, |library, cx| {
                    library.remember_choices(media, chosen, cx);
                });
            }
            // The library stays where the user was, beside the video.
            PlayerEvent::Expand => self.expand(Screen::Player { panel: true }, window, cx),
            PlayerEvent::Ended => {
                let repeat = self.repeat(cx);
                if repeat == Repeat::One || self.settings.read(cx).data().playback.play_next {
                    let paths = self.state.read(cx).data().queue.at_end(repeat);
                    self.step(paths, window, cx);
                }
            }
            PlayerEvent::Resume => self.resume(window, cx),
            PlayerEvent::Previous => self.previous(window, cx),
            PlayerEvent::Next => self.next(window, cx),
            PlayerEvent::ToggleLists => self.toggle_lists(cx),
            PlayerEvent::Menu => self.show_player_menu(window, cx),
            PlayerEvent::LeavePip => self.leave_pip(cx),
            PlayerEvent::Choose { items, at } => {
                self.show_items_from(items.clone(), *at, window, cx)
            }
            PlayerEvent::Typed => window.focus(&self.focus, cx),
            PlayerEvent::MoreSettings(page) => self.show_preferences(Some(*page), window, cx),
            PlayerEvent::SignIn => self.show_sign_in(window, cx),
            PlayerEvent::EditRequest(sources) => self.show_request(sources, window, cx),
        }
    }

    fn preferences_event(
        &mut self,
        _: &Entity<Preferences>,
        event: &PreferencesEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PreferencesEvent::Close => self.hide_preferences(window, cx),
            PreferencesEvent::Run(command) => self.run(command.clone(), window, cx),
            PreferencesEvent::Choose { items, at } => {
                self.show_items_from(items.clone(), *at, window, cx)
            }
            PreferencesEvent::Typed => window.focus(&self.focus, cx),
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
            LibraryEvent::Play(Address::Local(path)) => {
                self.play_from_library(path.clone(), window, cx);
            }
            LibraryEvent::Play(Address::Remote(media)) => self.stream(media.clone(), window, cx),
            LibraryEvent::Play(Address::Device(_)) => {} // opened as a folder
            LibraryEvent::AddDevice => self.show_add_device(window, cx),
            LibraryEvent::Typed => window.focus(&self.focus, cx),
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

    /// Plays a media of another device, alone: the queue is about this machine.
    fn stream(&mut self, media: RemotePath, window: &mut Window, cx: &mut Context<Self>) {
        self.finding = None;
        self.stepping = None;
        if self.screen == Screen::Library {
            self.show(Screen::Player { panel: false }, window, cx);
        }
        let (peer, remembered) = (self.sharing).update(cx, |sharing, cx| {
            (
                sharing.peer(media.server, cx),
                sharing.remembered(&media, cx),
            )
        });
        self.streaming = Some(cx.spawn_in(window, async move |shell, cx| {
            let peer = peer.recv().await;
            let remembered = remembered.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.streaming = None;
                let position = (shell.library.read(cx)).resume_from(remembered.progress, cx);
                match peer {
                    Ok(Ok(peer)) => shell.player.update(cx, |player, cx| {
                        player.stream(peer, media, position, remembered.chosen, window, cx);
                    }),
                    Ok(Err(message)) => {
                        (shell.library).update(cx, |library, cx| library.show_error(message, cx));
                    }
                    Err(_) => {}
                }
            });
        }));
    }

    /// Shares the library, as Start Sharing does in its window.
    pub fn share_library(&mut self, cx: &mut Context<Self>) {
        self.sharing.update(cx, Sharing::serve);
    }

    fn show_add_device(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = Some(Popup::AddDevice);
        (self.add_device).update(cx, |popup, cx| popup.shown(window, cx));
        cx.notify();
    }

    fn add_device_event(
        &mut self,
        _: &Entity<AddDevice>,
        event: &AddDeviceEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            AddDeviceEvent::Added(server) => {
                let server = *server;
                (self.sharing).update(cx, |sharing, cx| sharing.add_device(server, cx));
                self.dismiss_popup(window, cx);
                let place = Place::Folder(Address::Device(server));
                self.library.update(cx, |library, cx| library.go(place, cx));
            }
            AddDeviceEvent::Close | AddDeviceEvent::Typed => self.dismiss_popup(window, cx),
        }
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

    pub fn key_pressed(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        if self.pip.is_some() {
            self.key_in_pip(event, window, cx);
            return;
        }
        let back = match key {
            "tab" => Some(keystroke.modifiers.shift),
            "up" | "down" if self.menu.is_some() => Some(key == "up"),
            _ => None,
        };
        if let Some(back) = back {
            let area = match (&self.menu, &self.popup) {
                (Some(_), _) => Some(self.menu_area.clone()),
                (None, Some(_)) => Some(self.popup_area.clone()),
                (None, None) => None,
            };
            if let Some(area) = area {
                return self.go_through(&area, back, window, cx);
            }
        }
        if self.popup.is_some() || self.menu.is_some() {
            if key == "escape" {
                self.dismiss_popup(window, cx);
            }
            return;
        }
        if key == "tab" && !keystroke.modifiers.secondary(cx) && !keystroke.modifiers.alt {
            return self.tab(keystroke.modifiers.shift, window, cx);
        }
        if self.shows_preferences {
            self.key_in_preferences(event, window, cx);
            return;
        }
        let shows_library = self.screen != (Screen::Player { panel: false });
        // Ctrl, or Cmd on a Mac.
        if keystroke.modifiers.secondary(cx) {
            match key {
                "," if !event.is_held => self.show_preferences(None, window, cx),
                "o" if event.is_held => {}
                "o" if keystroke.modifiers.shift => self.ask_folder(window, cx),
                "o" => self.ask_files(window, cx),
                "q" => cx.quit(),
                "h" if !event.is_held => self.toggle_recent(window, cx),
                "left" | "right" if self.screen != Screen::Library => {
                    let long = f64::from(self.settings.read(cx).data().controls.long_skip);
                    let skip = if key == "right" { long } else { -long };
                    self.player
                        .update(cx, |player, cx| player.seek_by(skip, window, cx));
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
        // As in a file manager.
        if shows_library && keystroke.modifiers == Modifiers::alt() && !self.is_typing(window, cx) {
            match key {
                "left" => return self.library.update(cx, Library::back),
                "right" => return self.library.update(cx, Library::forward),
                _ => {}
            }
        }
        if key == "f1" && keystroke.modifiers == Modifiers::shift() {
            self.show_about(cx);
            return;
        }
        // From the search, as in a list of results.
        if let ("up" | "down", false) = (key, keystroke.modifiers.modified())
            && self.library.read(cx).is_searching(window, cx)
        {
            let by = if key == "up" { Move::Up } else { Move::Down };
            return self
                .library
                .update(cx, |library, cx| library.move_cursor(by, cx));
        }
        // By the character: AltGr types the brackets on some keyboards.
        let typed = keystroke.key_char.as_deref();
        if let Some("[" | "]" | "=") = typed
            && self.screen != Screen::Library
            && !self.is_typing(window, cx)
        {
            return self.player.update(cx, |player, cx| match typed {
                Some("=") => player.reset_speed(window, cx),
                _ => player.step_speed(typed == Some("]"), window, cx),
            });
        }
        // Letters are for the field in which the user is typing.
        if keystroke.modifiers.modified() || self.is_typing(window, cx) {
            return;
        }
        match key {
            "n" | "p" | "w" | "i" | "q" | "h" if event.is_held => return,
            "h" if self.screen != Screen::Library => return self.toggle_ui(window, cx),
            "i" => return self.enter_pip(window, cx),
            "q" => return self.toggle_mini(window, cx),
            "n" => return self.next(window, cx),
            "p" => return self.previous(window, cx),
            "w" if self.player.read(cx).is_active() => return self.stop(window, cx),
            "escape" if shows_library && self.library.read(cx).has_cursor() => {
                return self.library.update(cx, Library::hide_cursor);
            }
            "enter" if matches!(self.front(window, cx), Some(Front::Library)) => {
                return self.library.update(cx, Library::open_cursor);
            }
            "escape" if shows_library && self.library.read(cx).has_selection() => {
                return self.library.update(cx, Library::clear_selection);
            }
            _ => {}
        }
        // Escape closes what is open, one thing at a time, from the top.
        let overlay = self.player.read(cx).has_overlay();
        match (self.screen, key) {
            (Screen::Player { panel: true }, "escape") if !event.is_held && !overlay => {
                self.toggle_panel(window, cx);
            }
            (Screen::Player { .. }, "escape")
                if !event.is_held && !overlay && self.lists.read(cx).is_visible() =>
            {
                self.toggle_lists(cx);
            }
            (Screen::Player { .. }, "b" | "l") if event.is_held => {}
            (Screen::Player { .. }, "b") => self.toggle_panel(window, cx),
            (Screen::Player { .. }, "l") => self.toggle_queue(cx),
            (Screen::Player { .. }, _) | (Screen::Library, "space" | "m") => {
                self.player
                    .update(cx, |player, cx| player.key_pressed(event, window, cx));
            }
            (Screen::Library, "left" | "right" | "up" | "down") => {
                let by = match key {
                    "left" => Move::Previous,
                    "right" => Move::Next,
                    "up" => Move::Up,
                    _ => Move::Down,
                };
                self.library
                    .update(cx, |library, cx| library.move_cursor(by, cx));
            }
            (Screen::Library, _) if event.is_held => {}
            // The small card grows into the full screen video.
            (Screen::Library, "f") if self.player.read(cx).is_active() => {
                self.expand(Screen::Player { panel: false }, window, cx);
                if !window.is_fullscreen() {
                    window.toggle_fullscreen();
                    self.before_fullscreen = Some(Screen::Library);
                }
            }
            (Screen::Library, "f") => window.toggle_fullscreen(),
            (Screen::Library, "backspace") => self.library.update(cx, Library::back),
            (Screen::Library, "escape") if window.is_fullscreen() => window.toggle_fullscreen(),
            (Screen::Library, "escape") if self.player.read(cx).is_active() => {
                self.show(Screen::Player { panel: false }, window, cx);
            }
            (Screen::Library, _) => {}
        }
    }

    /// The area in front, if the keyboard can go through it.
    fn front(&self, window: &Window, cx: &App) -> Option<Front> {
        if self.shows_preferences {
            let zone = self.preferences.read(cx).tab_zone(window, cx);
            return Some(Front::Area(zone.clone()));
        }
        if let Some(area) = self.player.read(cx).panel_area() {
            return Some(Front::Area(area.clone()));
        }
        (self.screen != Screen::Player { panel: false }).then_some(Front::Library)
    }

    /// Goes to the next element of the area in front, or the previous one.
    fn tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.front(window, cx) {
            None => {}
            Some(Front::Library) => self.library.update(cx, |library, cx| {
                let by = if back {
                    Move::PreviousAround
                } else {
                    Move::NextAround
                };
                library.move_cursor(by, cx);
            }),
            Some(Front::Area(area)) => self.go_through(&area, back, window, cx),
        }
    }

    /// Focuses the next tab stop inside `area`, or the previous one, going round
    /// within it. Without any, the focus stays where it was.
    fn go_through(&self, area: &FocusHandle, back: bool, window: &mut Window, cx: &mut App) {
        match back {
            true => window.focus_prev_in(area, cx),
            false => window.focus_next_in(area, cx),
        }
    }

    /// A text field has the keys: letters are not shortcuts.
    fn is_typing(&self, window: &Window, cx: &App) -> bool {
        self.library.read(cx).is_searching(window, cx)
            || self.player.read(cx).is_typing(window, cx)
            || self.preferences.read(cx).is_typing(window, cx)
            || self.sign_in.read(cx).is_typing(window, cx)
            || self.request_form.read(cx).is_typing(window, cx)
            || self.add_device.read(cx).is_typing(window, cx)
    }

    /// Lets the player know that Space is not held anymore.
    pub fn key_released(
        &mut self,
        event: &KeyUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.player
            .update(cx, |player, cx| player.key_released(event, window, cx));
    }

    /// Only for what is seen there: the video.
    fn key_in_pip(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.secondary(cx) {
            if keystroke.key == "q" {
                cx.quit();
            }
            return;
        }
        match keystroke.key.as_str() {
            _ if keystroke.modifiers.modified() => {}
            "escape" | "i" | "n" | "p" if event.is_held => {}
            "a" | "s" => {} // the panel is not in the small window
            "escape" if window.is_fullscreen() => window.toggle_fullscreen(),
            "escape" | "i" => self.leave_pip(cx),
            "n" => self.next(window, cx),
            "p" => self.previous(window, cx),
            _ => self
                .player
                .update(cx, |player, cx| player.key_pressed(event, window, cx)),
        }
    }

    /// The sound can still be played, to hear what is changed.
    fn key_in_preferences(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let secondary = keystroke.modifiers.secondary(cx);
        match keystroke.key.as_str() {
            "z" | "y" if secondary => {
                let step = match keystroke.key.as_str() {
                    "z" if !keystroke.modifiers.shift => Step::Undo,
                    _ => Step::Redo,
                };
                self.preferences.update(cx, |preferences, cx| {
                    preferences.step_equalizer(step, window, cx);
                });
            }
            _ if event.is_held => {}
            "f" if secondary => self.preferences.update(cx, |preferences, cx| {
                preferences.focus_search(window, cx);
            }),
            "," if secondary => self.hide_preferences(window, cx),
            "q" if secondary => cx.quit(),
            _ if self.preferences.read(cx).is_typing(window, cx) => {}
            // Any letter goes on with the search, from wherever Tab went.
            key if let Some(typed) = keystroke.key_char.as_deref()
                && key != "space"
                && !typed.chars().any(char::is_control)
                && !(keystroke.modifiers.control
                    || keystroke.modifiers.alt
                    || keystroke.modifiers.platform) =>
            {
                self.preferences.update(cx, |preferences, cx| {
                    preferences.type_in_search(typed, window, cx);
                });
            }
            _ if keystroke.modifiers.modified() => {}
            "escape" => {
                let back = (self.preferences)
                    .update(cx, |preferences, cx| preferences.back_to_page(window, cx));
                if !back {
                    self.hide_preferences(window, cx);
                }
            }
            "space" => {
                self.player
                    .update(cx, |player, cx| player.key_pressed(event, window, cx));
            }
            _ => {}
        }
    }
}

/// Turns the animations on or off, as the settings say.
pub fn apply_motion(settings: &Entity<Store<Settings>>, cx: &mut App) {
    let animations = settings.read(cx).data().window.animations;
    cx.set_reduce_motion(!animations);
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

impl menu::MenuHost for Shell {
    fn menu(&mut self) -> Option<&mut Menu> {
        Shell::menu(self)
    }

    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        Shell::run(self, command, window, cx);
    }

    fn close_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Shell::close_popup(self, window, cx);
    }

    fn dismiss_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Shell::dismiss_popup(self, window, cx);
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let player = self.player.read(cx);
        let (title, folder) = (player.title(), player.folder());
        let is_active = player.is_active();
        let has_video = player.aspect().is_some();
        let shows_bottom_bar = player.shows_bottom_bar(window);
        let hides_ui = player.hides_ui();
        let shows_panel = player.status(cx).panel_open.is_some();
        let fullscreen = window.is_fullscreen();
        // Redrawn only when it changes, and not for each picture of the video.
        let library = (self.library.clone()).cached(StyleRefinement::default().size_full());

        let around = self.around(cx);
        // In full screen, both panels would be over the same part of the video.
        let has_room = !fullscreen || (shows_bottom_bar && !shows_panel);
        let shows_lists = around.lists_open && has_room && !hides_ui;
        // Only what the user opens or closes slides, not what follows from
        // another view of the window.
        if hides_ui {
            self.lists_shown.jump(false);
        }
        let shows_library = match self.screen {
            Screen::Player { panel } => {
                if fullscreen || hides_ui {
                    self.library_shown.jump(false);
                }
                panel && !fullscreen && !hides_ui
            }
            Screen::Library => true,
        };
        let library_shown = self.library_shown.follow(shows_library, window, cx);
        let lists_shown = self.lists_shown.follow(shows_lists, window, cx);
        let bar_shown = (self.player).update(cx, |player, cx| player.bottom_bar(window, cx));
        let preferences_shown = (self.preferences_shown).follow(self.shows_preferences, window, cx);
        let lists = div()
            .flex_none()
            .w(lists::PANEL_WIDTH)
            .px(LISTS_MARGIN)
            .child((self.lists.clone()).cached(StyleRefinement::default().size_full()));

        let library = (library_shown > 0.0).then(|| {
            let (covered, width) = (self.library).update(cx, |library, cx| {
                (library.covered(window, cx), library.width(window))
            });
            div()
                .flex_none()
                .relative()
                .w(covered * library_shown)
                .h_full()
                .overflow_hidden()
                .bg(rgb(theme::SURFACE_100))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(-covered * (1.0 - library_shown)) // it comes from the left
                        .w(width)
                        .h_full()
                        .child(library),
                )
        });
        if library.is_none() {
            self.library.update(cx, |library, _| library.settle());
        }

        let (panel_button, content) = match self.screen {
            Screen::Player { panel } => {
                (
                    PanelButton::Shown {
                        open: panel,
                        folder,
                    },
                    div()
                        .flex()
                        .children(library)
                        .child(div().flex_1().min_w_0().h_full().child(self.player.clone()))
                        .when(lists_shown > 0.0, |row| {
                            row.child(if fullscreen {
                                // Over the video, like the bar.
                                lists
                                    .absolute()
                                    .top_0()
                                    .right(-lists::PANEL_WIDTH * (1.0 - lists_shown))
                                    .bottom(controls::BAR_OVER_VIDEO)
                                    .py(LISTS_MARGIN)
                            } else {
                                div()
                                    .flex_none()
                                    .w(lists::PANEL_WIDTH * lists_shown)
                                    .h_full()
                                    .overflow_hidden()
                                    .child(lists.h_full().pl_0())
                            })
                        }),
                )
            }
            Screen::Library => (
                PanelButton::Hidden,
                div().flex().children(library).when(is_active, |area| {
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
            // Space plays or pauses: only Enter clicks what has the focus.
            .capture_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                if keystroke.key == "space"
                    && !keystroke.modifiers.modified()
                    && !shell.is_typing(window, cx)
                {
                    window.prevent_default();
                }
            }))
            .on_key_down(cx.listener(Self::key_pressed))
            .on_key_up(cx.listener(Self::key_released))
            .on_mouse_move(cx.listener(|shell, event, window, cx| {
                shell
                    .player
                    .update(cx, |player, cx| player.mouse_moved(event, window, cx));
            }))
            .on_drop(cx.listener(Self::dropped))
            // The library needs it to leave full screen.
            .when((!fullscreen || !in_player) && !hides_ui, |root| {
                root.child(title_bar::title_bar(
                    title,
                    panel_button,
                    has_video,
                    window,
                    cx,
                ))
            })
            .child(content.relative().flex_1().min_h(px(0.0)).w_full())
            .when(in_player && bar_shown > 0.0, |root| {
                let bar = self.player.update(cx, |player, cx| {
                    let cues = player.cue_marks(cx);
                    controls::bottom_bar(&player.status(cx), cues, &around, window, cx)
                });
                root.child(if fullscreen {
                    let height = controls::BAR_OVER_VIDEO;
                    div()
                        .absolute()
                        .left_0()
                        .bottom(-height * (1.0 - bar_shown))
                        .w_full()
                        .h(height)
                        .child(bar)
                        .into_any_element()
                } else {
                    bar
                })
            })
            .when(preferences_shown > 0.0, |root| {
                let card =
                    (self.preferences.clone()).cached(StyleRefinement::default().size_full());
                root.child(
                    div()
                        .absolute()
                        .inset_0()
                        .p_4()
                        .flex()
                        .items_center()
                        .justify_center()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|shell, _, window, cx| shell.hide_preferences(window, cx)),
                        )
                        .child(
                            motion::risen(div(), preferences_shown)
                                .w_full()
                                .h_full()
                                .max_w(preferences::WIDTH)
                                .max_h(preferences::HEIGHT)
                                .occlude()
                                .child(card),
                        ),
                )
            })
            .when_some(self.popup.as_ref(), |root, popup| {
                let area = &self.popup_area;
                let centered = |id, view: AnyView, cx: &mut Context<Self>| {
                    menu::backdrop(cx)
                        .track_focus(area)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(motion::rise(id, div().child(view)))
                };
                match popup {
                    Popup::About => root.child(about::overlay(self.version_copied.is_some(), cx)),
                    Popup::SignIn => {
                        root.child(centered("sign-in-rises", self.sign_in.clone().into(), cx))
                    }
                    Popup::Request => root.child(centered(
                        "request-rises",
                        self.request_form.clone().into(),
                        cx,
                    )),
                    Popup::AddDevice => root.child(centered(
                        "add-device-rises",
                        self.add_device.clone().into(),
                        cx,
                    )),
                }
            })
            .when_some(self.menu.as_ref(), |root, menu| {
                // On the backdrop itself: a box around it would be what it covers.
                root.child(menu::overlay(menu, window, cx).track_focus(&self.menu_area))
            })
            .when(
                title_bar::owns_frame(window) && !window.is_maximized(),
                |root| root.children(title_bar::resize_borders()),
            )
    }
}
