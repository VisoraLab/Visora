//! The window: places the player and the library, and gives them the keys.

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::instance::Request;
use common::settings::{Repeat, Settings};
use common::state::State;
use engine::subtitles::is_subtitle_file;
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, ExternalPaths, FocusHandle,
    InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton,
    ParentElement as _, Pixels, Point, Render, SharedString, StyleRefinement, Styled as _,
    Subscription, Task, WeakEntity, Window, WindowHandle, div, prelude::FluentBuilder as _, px,
    rgb,
};
use i18n::tr;
use log::{error, warn};
use ui::command::Command;
use ui::controls::Copied;
use ui::dialog::{self, Wanted};
use ui::icons::icon;
use ui::layout;
use ui::media_session;
use ui::menu::{self, Item, Menu, Shortcut};
use ui::motion::apply_motion;
use ui::motion::{self, Closing, Presence};
use ui::online_subtitles::request_form::{RequestForm, RequestFormEvent};
use ui::online_subtitles::sign_in::{SignIn, SignInEvent};
use ui::page::Page;
use ui::popup;
use ui::store::{self, Store};
use ui::tab::{Tab, TracksTab};
use ui::track_sources::{Input, TrackSources};
use ui::update::Updater;
use ui::update::popup::{UpdatePopup, UpdatePopupEvent};

use crate::about;
use crate::background::{Background, paths_of};
use crate::library::{self, Address, Display, Library, LibraryEvent, Move, Place, RemotePath};
use crate::lists::{self, Lists, ListsEvent, Opened};
use crate::media_controls::{self, MediaControls, Shown};
use crate::pip::{MainWindow, Pip};
use crate::player_controls::{self, Around};
use crate::preferences::{self, Preferences, PreferencesEvent, Step};
use crate::reveal::reveal;
use crate::sharing::{AddDevice, AddDeviceEvent, ServerWindow, Sharing};
use crate::speed_key::SpeedKey;
#[cfg(windows)]
use crate::taskbar::{self, Taskbar};
use crate::title_bar::{self, Grab, LibraryButton};
use crate::update;
use crate::view::{Placement, PlayerEvent, PlayerView};
use crate::window_bounds::{self, SavedBounds};

/// Between the lists and what is beside them.
const LISTS_MARGIN: Pixels = px(6.0);
/// How long after a change of the volume it is written, with those that follow.
const VOLUME_WRITTEN_AFTER: Duration = Duration::from_secs(1);

/// What the user asks to open.
#[derive(Debug, Clone)]
pub enum Target {
    Media(PathBuf),
    /// Several media, in the order to play them.
    Selection(Vec<PathBuf>),
    Folder(PathBuf),
}

impl Target {
    /// What to do with files opened together: plays the media among them.
    /// `None` without any file. Blocks.
    pub fn of(paths: Vec<PathBuf>) -> Option<Self> {
        let mut media = lists::among(&paths);
        media.dedup();
        match media.as_slice() {
            [] => paths.first().map(|path| Self::at(path)),
            [media] => Some(Self::at(media)),
            media => {
                let media = media.iter().map(|path| library::absolute(path));
                Some(Self::Selection(media.collect()))
            }
        }
    }

    /// Looks at what is at `path`. Blocks.
    fn at(path: &Path) -> Self {
        if path.is_dir() {
            Self::Folder(library::absolute(path))
        } else if path.exists() {
            Self::Media(library::absolute(path)) // as the library knows it
        } else {
            Self::Media(path.to_owned()) // an address, or an error to show
        }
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Popup {
    About,
    SignIn,
    /// Changes the request of the subtitles searched on the internet.
    Request,
    AddDevice,
    Update,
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
    updater: Entity<Updater>,
    update_popup: Entity<UpdatePopup>,
    /// The version was copied from the About popup, which says so until it ends.
    pub version_copied: Copied,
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
    followed: Option<Address>,
    popup: Option<Popup>,
    /// The popup as it is drawn, also while it closes.
    popup_shown: Closing<Popup>,
    /// Above everything, a popup too.
    menu: Option<Menu>,
    /// Around the menu: has the keys while it is open.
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
    /// Writes the volume soon, as it changed.
    writing_volume: Option<Task<()>>,
    /// Of the window, by its title bar.
    grab: Grab,
    /// Shows the video alone, while the window of the shell is closed.
    pip: Option<WindowHandle<Pip>>,
    /// The library shared with other devices.
    sharing: Entity<Sharing>,
    /// Where the user decides who reads the library, while it is open.
    sharing_window: Option<WindowHandle<ServerWindow>>,
    /// What plays, shown by the system outside the app.
    media_controls: MediaControls,
    /// The buttons and the recent videos in the taskbar.
    #[cfg(windows)]
    taskbar: Taskbar,
    /// What lives without a window, which owns the files and the sharing.
    background: WeakEntity<Background>,
    /// The window where the shell or the picture in picture is.
    window: AnyWindowHandle,
    _events: [Subscription; 4],
    /// Those that end with [`Self::window`].
    attached: Vec<Subscription>,
}

impl Shell {
    /// Without a `target`, shows the library.
    pub fn new(
        target: Option<Target>,
        background: &Entity<Background>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let (state, settings, sharing) = {
            let background = background.read(cx);
            (
                background.state().clone(),
                background.settings().clone(),
                background.sharing().clone(),
            )
        };
        let player = cx.new(|cx| PlayerView::new(settings.clone(), window, cx));
        let library =
            cx.new(|cx| Library::new(state.clone(), settings.clone(), sharing.clone(), cx));
        let lists = cx.new(|cx| Lists::new(state.clone(), settings.clone(), cx));
        let updater = cx.new(|_| Updater::new(state.clone(), settings.clone()));
        updater.update(cx, Updater::check_if_due);
        let update_popup = cx.new(|cx| UpdatePopup::new(updater.clone(), cx));
        let preferences = cx.new(|cx| {
            Preferences::new(state.clone(), settings.clone(), updater.clone(), window, cx)
        });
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
                #[cfg(windows)]
                shell.show_recent(cx);
                cx.notify();
            }),
            cx.observe(&settings, |shell, settings, cx| {
                apply_motion(&settings, cx);
                shell.show_media_controls(cx);
                cx.notify();
            }),
            cx.observe(&player, |shell, _, cx| {
                shell.show_media_controls(cx);
                shell.write_volume_soon(cx);
            }),
            // For the button of the title bar.
            cx.observe(&updater, |_, _, cx| cx.notify()),
        ];
        let (media_controls, media_requests) = MediaControls::start(cx);
        #[cfg(windows)]
        let (taskbar, taskbar_requests) = Taskbar::start(cx);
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
            updater,
            update_popup,
            version_copied: Copied::default(),
            shows_preferences: false,
            // Not there at all if there is something to play.
            library_shown: Presence::new(matches!(target, None | Some(Target::Folder(_)))),
            lists_shown: Presence::new(false),
            preferences_shown: Presence::new(false),
            bounds: window_bounds::saved(window.window_bounds()),
            before_fullscreen: None,
            followed: None,
            popup: None,
            popup_shown: Closing::default(),
            menu: None,
            menu_area: cx.focus_handle(),
            popup_area: cx.focus_handle(),
            menu_opener: None,
            menu_corner: Point::default(),
            looking: None,
            finding: None,
            streaming: None,
            stepping: None,
            writing_volume: None,
            grab: Grab::default(),
            pip: None,
            sharing,
            sharing_window: None,
            background: background.downgrade(),
            media_controls,
            #[cfg(windows)]
            taskbar,
            window: window.window_handle(),
            _events: events,
            attached: Vec::new(),
        };
        shell.attach(window, cx);
        // The window closes. When the application quits, the background asks
        // first, before it closes the files.
        cx.on_release(|shell, cx| shell.save(cx)).detach();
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
        #[cfg(windows)]
        {
            cx.spawn(async move |shell, cx| {
                while let Ok(request) = taskbar_requests.recv().await {
                    let Ok(window) = shell.read_with(cx, |shell, _| shell.window) else {
                        break;
                    };
                    let shell = shell.clone();
                    let _ = window.update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| shell.taskbar_request(request, window, cx))
                    });
                }
            })
            .detach();
            shell.show_recent(cx);
        }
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
            cx.subscribe_in(&self.update_popup, window, Self::update_popup_event),
            // What had the focus is gone (a tab once chosen, the search once
            // closed): without this, the keys would not reach the shell anymore.
            cx.on_focus_lost(window, |shell, window, cx| {
                let target = window.focus_lost_restore_target(cx);
                window.focus(target.as_ref().unwrap_or(&shell.focus), cx);
            }),
        ];
        if self.pip.is_none() {
            attached.push(cx.observe_window_bounds(window, |shell, window, cx| {
                window_bounds::follow(&mut shell.bounds, window);
                if !window.is_fullscreen()
                    && let Some(screen) = shell.before_fullscreen.take()
                {
                    shell.show(screen, window, cx);
                }
            }));
        }
        self.attached = attached;
        #[cfg(windows)]
        self.taskbar.attach(window, cx);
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
        #[cfg(windows)]
        self.taskbar.show(&shown);
        self.media_controls.show(shown);
    }

    /// Gives the taskbar the last videos played, if they changed.
    #[cfg(windows)]
    fn show_recent(&mut self, cx: &mut Context<Self>) {
        let recent = self.state.read(cx).data().history.recent();
        self.taskbar
            .show_recent(recent.into_iter().filter_map(Address::local));
    }

    #[cfg(windows)]
    fn taskbar_request(
        &mut self,
        request: taskbar::Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            taskbar::Request::Player(command) => {
                self.media_request(media_controls::Request::Player(command), window, cx);
            }
            taskbar::Request::Forget(videos) => {
                let videos: Vec<_> = videos.into_iter().map(Address::Local).collect();
                store::update(&self.state, cx, move |state| {
                    (videos.iter()).for_each(|video| state.forget_played(video));
                });
            }
        }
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
            Request::Quit => self.quit(cx),
            Request::Volume(volume) => {
                player.update(cx, |p, cx| p.set_volume(volume, false, window, cx))
            }
            Request::Repeat(repeat) => {
                store::update(&self.settings, cx, move |settings| settings.repeat = repeat)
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
            store::update(&self.state, cx, move |state| state.pip = Some(bounds));
        }
    }

    /// Writes the volume if it changed, without waiting for the app to quit: it may be
    /// killed, as with Ctrl+C in a terminal.
    fn write_volume_soon(&mut self, cx: &mut Context<Self>) {
        let written = self.state.read(cx).data().volume;
        if self.writing_volume.is_some() || written == Some(self.player.read(cx).volume()) {
            return;
        }
        self.writing_volume = Some(cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(VOLUME_WRITTEN_AFTER).await;
            let _ = shell.update(cx, |shell, cx| {
                shell.writing_volume = None;
                let volume = shell.player.read(cx).volume();
                store::update(&shell.state, cx, move |state| state.volume = Some(volume));
            });
        }));
    }

    /// Writes what is not yet, before the window closes or the app quits.
    pub fn save(&mut self, cx: &mut App) {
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
                state.update(move |state| {
                    state.volume = Some(volume);
                    state.window = Some(bounds);
                });
            }
        });
    }

    /// Where it is now: the main window, or the picture in picture.
    pub fn window(&self) -> AnyWindowHandle {
        self.window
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
                    self.play(path.into(), window, cx);
                }
            }
            Target::Selection(media) => {
                let media = media.into_iter().map(Address::Local).collect();
                self.play_only(media, window, cx);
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

    /// Plays a media in the main part of the window, with its series in the
    /// queue. The panel stays as it is.
    fn play(&mut self, media: Address, window: &mut Window, cx: &mut Context<Self>) {
        let opened = store::update(&self.state, cx, {
            let media = media.clone();
            move |state| state.queue.open(&media)
        });
        let siblings = (self.sharing).update(cx, |sharing, cx| sharing.siblings(&media, cx));
        self.finding = Some(cx.spawn({
            let media = media.clone();
            async move |shell, cx| {
                let siblings = siblings.await;
                let _ = shell.update(cx, |shell, cx| {
                    store::update(&shell.state, cx, move |state| match opened {
                        Opened::New => state.queue.set_series(&media, siblings.clone()),
                        Opened::Known => state.queue.extend_series(siblings.clone()),
                    });
                });
            }
        }));
        if self.screen == Screen::Library {
            self.show(Screen::Player { panel: false }, window, cx);
        }
        self.start(media, window, cx);
    }

    /// Plays a media from where it was left, wherever the video is.
    fn start(&mut self, media: Address, window: &mut Window, cx: &mut Context<Self>) {
        self.stepping = None;
        self.streaming = None;
        match media {
            Address::Local(path) => {
                let progress = (self.state.read(cx).data().history)
                    .get(&path.as_path().into())
                    .copied();
                let position = self.library.read(cx).resume_from(progress, cx);
                let chosen = self.state.read(cx).data().choices.of(&path);
                self.player.update(cx, |player, cx| {
                    player.open(path, position, chosen, window, cx);
                });
            }
            Address::Remote(media) => self.stream(media, window, cx),
            Address::Device(_) => {} // opened as a folder
        }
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
        let media = queue.resume().cloned().collect();
        self.step(media, window, cx);
    }

    /// Plays the first of these entries of the queue that is still there.
    fn step(&mut self, media: Vec<Address>, window: &mut Window, cx: &mut Context<Self>) {
        if media.is_empty() {
            return;
        }
        let found = (self.sharing).update(cx, |sharing, cx| sharing.first_there(media, cx));
        self.stepping = Some(cx.spawn_in(window, async move |shell, cx| {
            let found = found.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                if let Some(media) = found {
                    store::update(&shell.state, cx, {
                        let media = media.clone();
                        move |state| state.queue.select(&media)
                    });
                    shell.start(media, window, cx);
                }
            });
        }));
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let queue = &self.state.read(cx).data().queue;
        let media = queue.after(self.repeat(cx)).cloned().collect();
        self.step(media, window, cx);
    }

    fn previous(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let queue = &self.state.read(cx).data().queue;
        let media = queue.before(self.repeat(cx)).cloned().collect();
        self.step(media, window, cx);
    }

    /// Closes the media, or gives up on opening one, or on the one offered,
    /// empties the queue and goes back to the library.
    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let next = queue.resume().next().cloned();
        if let Some(media) = next {
            let history = &self.state.read(cx).data().history;
            let done = history.get(&media).map(|progress| progress.done());
            let device =
                (media.server()).map(|server| self.sharing.read(cx).device_name(server, cx));
            self.player
                .update(cx, |player, cx| player.offer(&media, device, done, cx));
            self.library
                .update(cx, |library, cx| library.set_playing(Some(media), cx));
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

    /// Shows the library in the whole window, in the folder of the media, the video
    /// becoming a small card.
    pub fn show_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_media(cx);
        self.show(Screen::Library, window, cx);
    }

    /// Goes to the folder of the media, once: the user may then go elsewhere.
    fn follow_media(&mut self, cx: &mut Context<Self>) {
        let media = self.player.read(cx).address().cloned();
        if media == self.followed {
            return;
        }
        if let Some(folder) = media.as_ref().and_then(Address::parent) {
            let place = Place::Folder(folder);
            self.library.update(cx, |library, cx| library.go(place, cx));
        }
        self.followed = media;
    }

    /// The menu of the title bar.
    pub fn show_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut items = open_items();
        items.push(
            Item::new(tr!("share-the-library-menu"), Command::Sharing)
                .icon(icon!("streaming-two-tone"))
                .shortcut(Shortcut::SecondaryShift("S"))
                .separated(),
        );
        items.push(
            Item::new(tr!("settings"), Command::Settings(None))
                .icon(icon!("settings-two-tone"))
                .shortcut(Shortcut::Secondary(","))
                .separated(),
        );
        items.push(
            Item::new(tr!("about-app", name = ui::app_info::NAME), Command::About)
                .icon(icon!("info-two-tone"))
                .shortcut(Shortcut::Shift("F1")),
        );
        self.show_items(items, self.menu_corner, window, cx);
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
        let seek = |skip: u32, way: f64, shortcut| {
            let time = layout::whole_time(skip);
            let name = match way > 0.0 {
                true => tr!("forward", time = time),
                false => tr!("backward", time = time),
            };
            Item::new(name, Command::SeekBy(way * f64::from(skip)))
                .shortcut(shortcut)
                .enabled(has_media)
        };
        let repeat = |name, mode| Item::new(name, Command::Repeat(mode)).checked(repeat == mode);
        let playback = vec![
            Item::new(tr!("from-the-beginning"), Command::Restart)
                .shortcut(Shortcut::Key("Home"))
                .enabled(has_media),
            seek(short, 1.0, Shortcut::Key("→")),
            seek(short, -1.0, Shortcut::Key("←")),
            seek(long, 1.0, Shortcut::Secondary("→")),
            seek(long, -1.0, Shortcut::Secondary("←")),
            repeat(tr!("repeat-off"), Repeat::Off).separated(),
            repeat(tr!("repeat-all"), Repeat::All),
            repeat(tr!("repeat-one"), Repeat::One),
        ];
        let video = vec![
            Item::new(tr!("fullscreen"), Command::ToggleFullscreen)
                .shortcut(Shortcut::Key("F"))
                .checked(window.is_fullscreen()),
            Item::new(tr!("pip"), Command::PictureInPicture)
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
            Item::new(tr!("mute"), Command::ToggleMute)
                .shortcut(Shortcut::Key("M"))
                .checked(status.muted)
                .separated(),
        );
        audio.push(panel(tr!("audio-tracks"), TracksTab::Audio, "A"));
        let mut subtitles = player.subtitles(cx).items();
        subtitles.push(
            Item::new(tr!("add-subtitles"), Command::AddSubtitles)
                .enabled(has_media)
                .separated(),
        );
        subtitles.push(panel(tr!("subtitle-tracks"), TracksTab::Subtitles, "S"));

        let quick_settings = Tab::Settings(status.settings_tab);
        let (play, play_icon) = if status.playing {
            (tr!("pause"), icon!("pause-two-tone"))
        } else {
            (tr!("play"), icon!("playback-two-tone"))
        };
        let items = vec![
            Item::new(play, Command::TogglePlay)
                .icon(play_icon)
                .shortcut(Shortcut::Key("Space")),
            Item::new(tr!("close-media"), Command::Stop)
                .icon(icon!("stop-two-tone"))
                .shortcut(Shortcut::Key("W"))
                .enabled(has_media),
            Item::new(tr!("previous-item"), Command::Previous)
                .icon(icon!("previous-two-tone"))
                .shortcut(Shortcut::Key("P"))
                .enabled(around.has_previous),
            Item::new(tr!("next-item"), Command::Next)
                .icon(icon!("next-two-tone"))
                .shortcut(Shortcut::Key("N"))
                .enabled(around.has_next),
            Item::new(
                if hides_ui {
                    tr!("show-ui")
                } else {
                    tr!("hide-ui")
                },
                Command::ToggleUi,
            )
            .shortcut(Shortcut::Key("H"))
            .separated(),
            Item::new(tr!("library"), Command::ToggleLibrary)
                .shortcut(Shortcut::Key("B"))
                .checked(self.screen == Screen::Player { panel: true }),
            Item::new(tr!("lists"), Command::ToggleLists)
                .shortcut(Shortcut::Key("L"))
                .checked(self.lists.read(cx).is_visible()),
            Item::submenu(tr!("playback"), playback)
                .icon(icon!("playback-selected-two-tone"))
                .separated(),
            Item::submenu(tr!("video"), video).icon(icon!("video-two-tone")),
            Item::submenu(tr!("audio"), audio).icon(icon!("audio-two-tone")),
            Item::submenu(tr!("subtitle"), subtitles).icon(icon!("subtitles-two-tone")),
            Item::new(tr!("show-statistics"), Command::ToggleStatistics)
                .icon(icon!("info-two-tone"))
                .checked(self.settings.read(cx).data().playback.statistics),
            Item::new(tr!("quick-settings"), Command::TogglePanel(quick_settings))
                .icon(icon!("playback-settings"))
                .shortcut(Shortcut::Key(","))
                .checked(status.panel_open == Some(quick_settings))
                .separated(),
            Item::new(tr!("more-settings"), Command::Settings(None))
                .icon(icon!("settings-two-tone"))
                .shortcut(Shortcut::Secondary(",")),
            Item::submenu(tr!("open-media"), open_items()).icon(icon!("file-two-tone")),
            Item::new(tr!("quit"), Command::Quit)
                .shortcut(Shortcut::Secondary("Q"))
                .icon(icon!("quit-two-tone"))
                .separated(),
        ];
        self.show_items(items, window.mouse_position(), window, cx);
    }

    /// Opens a menu with its corner at `position`. It has the keys, which go back to what
    /// had them once it closes.
    fn show_items(
        &mut self,
        items: Vec<Item>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Not the previous menu, which is no more.
        if self.menu.is_none() {
            self.menu_opener = window.focused(cx);
        }
        self.menu = Some(Menu::new(position, items, Input::KeyboardAndMouse));
        window.focus(&self.menu_area, cx);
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
                self.show_items(items.clone(), *at, window, cx)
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
        let Some(server) =
            (self.background.upgrade()).map(|background| background.read(cx).server().clone())
        else {
            return;
        };
        let opening = ServerWindow::open(server, cx);
        cx.spawn(async move |shell, cx| match opening.await {
            Ok(handle) => {
                let _ = shell.update(cx, |shell, _| shell.sharing_window = Some(handle));
            }
            Err(e) => log::error!("cannot open the window of the shared library: {e:#}"),
        })
        .detach();
    }

    /// Shows what the update found changes, and its button to install it.
    pub fn show_update(&mut self, cx: &mut Context<Self>) {
        self.update_popup.update(cx, UpdatePopup::opened);
        self.popup = Some(Popup::Update);
        cx.notify();
    }

    fn update_popup_event(
        &mut self,
        _: &Entity<UpdatePopup>,
        event: &UpdatePopupEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            UpdatePopupEvent::Close => self.dismiss_popup(window, cx),
            UpdatePopupEvent::Install => self.install_update(cx),
        }
    }

    /// Starts the installer downloaded, then quits for it to replace the app, which it
    /// opens again.
    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(installer) = self.updater.update(cx, Updater::install) else {
            return;
        };
        let starting = cx.background_spawn(async move { update::start(&installer) });
        cx.spawn(async move |shell, cx| {
            let started = starting.await;
            let _ = shell.update(cx, |shell, cx| match started {
                Ok(()) => shell.quit(cx),
                Err(e) => {
                    warn!("{e:#}");
                    let error = tr!("cannot-install-update", error = format!("{e:#}")).into();
                    (shell.updater).update(cx, |updater, cx| {
                        updater.not_installed(Some(error), cx);
                    });
                }
            });
        })
        .detach();
    }

    fn show_about(&mut self, cx: &mut Context<Self>) {
        self.popup = Some(Popup::About);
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

    /// Closes the menu and the popup at once, without searching again.
    fn forget_popups(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.popup = None;
        self.popup_shown.clear();
        self.request_form.update(cx, |form, _| form.forget());
        cx.notify();
    }

    pub fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            // Run by the field whose menu it is.
            Command::Text(_) => {}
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
            Command::Play(media) => {
                self.library.update(cx, Library::clear_selection);
                match <[Address; 1]>::try_from(media) {
                    Ok([media]) => self.play_from_library(media, window, cx),
                    Err(media) => self.play_only(media, window, cx),
                }
            }
            Command::PlayNext(media) => {
                self.library.update(cx, Library::clear_selection);
                store::update(&self.state, cx, move |state| {
                    state.queue.add_all_next(media.clone())
                });
                self.offer_queue(cx);
            }
            Command::Dequeue(media) => {
                store::update(&self.state, cx, move |state| state.queue.remove(&media));
            }
            Command::ClearQueue => {
                self.finding = None; // the series would come back
                store::update(&self.state, cx, |state| state.queue.clear_others());
            }
            Command::Enqueue(added) => {
                self.library.update(cx, Library::clear_selection);
                store::update(&self.state, cx, move |state| {
                    for media in &added {
                        state.queue.add(media.clone());
                    }
                });
                self.offer_queue(cx);
            }
            command @ Command::SelectMore(_) => {
                warn!("{command:?} is not available on the desktop");
            }
            Command::Reveal(path) => reveal(path, cx),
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
                store::update(&self.settings, cx, move |settings| settings.repeat = repeat);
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
                store::update(&self.settings, cx, move |settings| {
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
                store::update(&self.settings, cx, move |settings| change.apply(settings));
            }
            Command::Subtitles(change) => store::update(&self.settings, cx, move |settings| {
                change.apply(&mut settings.subtitles);
            }),
            Command::ToggleStatistics => store::update(&self.settings, cx, |settings| {
                settings.playback.statistics = !settings.playback.statistics;
            }),
            Command::ToggleFullscreen => window.toggle_fullscreen(),
            Command::PictureInPicture => self.enter_pip(window, cx),
            Command::Sharing => self.show_sharing(cx),
            Command::AddDevice => self.show_add_device(window, cx),
            Command::RemoveDevice(server) => {
                (self.sharing).update(cx, |sharing, cx| sharing.remove_device(server, cx));
            }
            Command::ToggleUi => self.toggle_ui(window, cx),
            Command::ToggleLibrary => self.toggle_panel(window, cx),
            Command::ToggleLists => self.toggle_lists(cx),
            Command::TogglePanel(tab) => self.player.update(cx, |player, cx| {
                player.toggle_panel(tab, window, cx);
            }),
            Command::Settings(page) => self.show_preferences(page, window, cx),
            Command::ClearHistory => self.library.update(cx, Library::clear_history),
            Command::About => self.show_about(cx),
            Command::Quit => self.quit(cx),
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
                Ok(paths) => shell.look_at(paths, window, cx),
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
            PlayerEvent::Closed => {
                self.stepping = None;
                self.streaming = None;
                self.finding = None;
                store::update(&self.state, cx, |state| state.queue.clear());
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
                    let media = self.state.read(cx).data().queue.at_end(repeat);
                    self.step(media, window, cx);
                }
            }
            PlayerEvent::Resume => self.resume(window, cx),
            PlayerEvent::Previous => self.previous(window, cx),
            PlayerEvent::Next => self.next(window, cx),
            PlayerEvent::ToggleLists => self.toggle_lists(cx),
            PlayerEvent::Menu => self.show_player_menu(window, cx),
            PlayerEvent::LeavePip => self.leave_pip(cx),
            PlayerEvent::Choose { items, at } => self.show_items(items.clone(), *at, window, cx),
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
                self.show_items(items.clone(), *at, window, cx)
            }
            PreferencesEvent::ShowUpdate => self.show_update(cx),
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
            ListsEvent::Play(media) => {
                // It would start again.
                if self.player.read(cx).address() == Some(media) {
                    return;
                }
                let selected = media.clone();
                store::update(&self.state, cx, move |state| state.queue.select(&selected));
                self.start(media.clone(), window, cx);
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
            ListsEvent::Menu(items) => {
                self.show_items(items.clone(), window.mouse_position(), window, cx);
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
            LibraryEvent::Play(media) => self.play_from_library(media.clone(), window, cx),
            LibraryEvent::AddDevice => self.show_add_device(window, cx),
            LibraryEvent::Typed => window.focus(&self.focus, cx),
            LibraryEvent::Expand => self.show(Screen::Library, window, cx),
            LibraryEvent::Menu(items) => {
                self.show_items(items.clone(), window.mouse_position(), window, cx);
            }
        }
    }

    fn dropped(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        self.look_at(paths.0.to_vec(), window, cx);
    }

    /// Plays a media of another device, once connected to it.
    fn stream(&mut self, media: RemotePath, window: &mut Window, cx: &mut Context<Self>) {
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

    /// Closes the interface, and the app with it. The server of the library runs
    /// on, unless the settings say otherwise.
    fn quit(&mut self, cx: &mut Context<Self>) {
        let background = self.background.clone();
        cx.defer(move |cx| {
            let _ = background.update(cx, Background::quit_interface);
        });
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

    fn play_from_library(&mut self, media: Address, window: &mut Window, cx: &mut Context<Self>) {
        self.followed = Some(media.clone()); // the library is already there
        self.play(media, window, cx);
    }

    /// Plays exactly those, in that order, without their series.
    fn play_only(&mut self, media: Vec<Address>, window: &mut Window, cx: &mut Context<Self>) {
        store::update(&self.state, cx, move |state| {
            state.queue.replace(media.clone())
        });
        self.finding = None;
        if self.screen == Screen::Library {
            self.show(Screen::Player { panel: false }, window, cx);
        }
        self.next(window, cx);
    }

    /// The user started the application again: this window answers instead.
    /// What another application asks, or the tray: to bring the window to the
    /// front, and to open files.
    pub fn requested(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        match request.activation_token {
            Some(token) => window.activate_window_with_token(token),
            None => window.activate_window(),
        }
        if !request.open.is_empty() {
            self.look_at(paths_of(request.open), window, cx);
        }
    }

    /// Opens files or a folder, once it is known which they are.
    fn look_at(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let target = cx.background_spawn(async move { Target::of(paths) });
        self.looking = Some(cx.spawn_in(window, async move |shell, cx| {
            if let Some(target) = target.await {
                let _ = shell.update_in(cx, |shell, window, cx| shell.open(target, window, cx));
            }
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
        if self.menu.is_some() {
            return menu::key_pressed(self, event, window, cx);
        }
        let back = match key {
            "tab" => Some(keystroke.modifiers.shift),
            _ => None,
        };
        if let Some(back) = back {
            let area = self.popup.is_some().then(|| self.popup_area.clone());
            if let Some(area) = area {
                return self.go_through(&area, back, window, cx);
            }
        }
        if self.popup.is_some() {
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
        // Before the shortcuts with Ctrl, which AltGr looks like on Windows.
        if let Some(key) = SpeedKey::of(keystroke, keystroke.modifiers.secondary(cx))
            && self.screen != Screen::Library
            && !self.is_typing(window, cx)
        {
            return (self.player)
                .update(cx, |player, cx| player.speed_key_pressed(key, window, cx));
        }
        // Ctrl, or Cmd on a Mac.
        if keystroke.modifiers.secondary(cx) {
            match key {
                "," if !event.is_held => self.show_preferences(None, window, cx),
                "s" if keystroke.modifiers.shift && !event.is_held => self.show_sharing(cx),
                "o" if event.is_held => {}
                "o" if keystroke.modifiers.shift => self.ask_folder(window, cx),
                "o" => self.ask_files(window, cx),
                "q" => self.quit(cx),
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
        // Letters are for the field in which the user is typing.
        if keystroke.modifiers.modified() || self.is_typing(window, cx) {
            return;
        }
        match key {
            "n" | "p" | "w" | "i" | "q" | "h" if event.is_held => return,
            "h" if self.screen != Screen::Library => {
                (self.player).update(cx, |player, cx| player.toggle_ui_by_key("H", window, cx));
                return cx.notify();
            }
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
            (Screen::Library, "escape")
                if !event.is_held
                    && self.player.read(cx).is_active()
                    && self.lists.read(cx).is_visible() =>
            {
                self.toggle_lists(cx);
            }
            (Screen::Player { .. }, "b" | "l") | (Screen::Library, "l") if event.is_held => {}
            (Screen::Player { .. }, "b") => self.toggle_panel(window, cx),
            (Screen::Player { .. }, "l") => self.toggle_lists(cx),
            // The small player has no button for it yet.
            (Screen::Library, "l") if self.player.read(cx).is_active() => self.toggle_lists(cx),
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
        if let Some(key) = SpeedKey::of(keystroke, keystroke.modifiers.secondary(cx)) {
            return (self.player)
                .update(cx, |player, cx| player.speed_key_pressed(key, window, cx));
        }
        if keystroke.modifiers.secondary(cx) {
            if keystroke.key == "q" {
                self.quit(cx);
            }
            return;
        }
        match keystroke.key.as_str() {
            _ if keystroke.modifiers.modified() => {}
            "escape" | "i" | "n" | "p" if event.is_held => {}
            "a" | "s" | "," => {} // the panel is not in the small window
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
            "q" if secondary => self.quit(cx),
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

/// Items to open something, or to add it to the library.
fn open_items() -> Vec<Item> {
    vec![
        Item::new(tr!("open-files-menu"), Command::OpenFiles)
            .icon(icon!("file-two-tone"))
            .shortcut(Shortcut::Secondary("O")),
        Item::new(tr!("open-folder-menu"), Command::OpenFolder)
            .icon(icon!("folder-two-tone"))
            .shortcut(Shortcut::SecondaryShift("O")),
        Item::new(tr!("add-folder-to-library-menu"), Command::AddFolder)
            .icon(icon!("new-folder-two-tone")),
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
        let menu_open = self.menu.is_some();
        let shows_panel = player.status(cx).panel_open.is_some();
        let fullscreen = window.is_fullscreen();
        // Its controls stay while the mouse is over the menu, outside of the window.
        (self.player).update(cx, |player, _| player.set_menu_open(menu_open));
        // Redrawn only when it changes, and not for each picture of the video.
        let library = (self.library.clone()).cached(StyleRefinement::default().size_full());

        let around = self.around(cx);
        // In full screen, both panels would be over the same part of the video.
        let has_room = !fullscreen || (shows_bottom_bar && !shows_panel);
        // Beside the video, or over the library, next to the small player.
        let shows_lists = around.lists_open
            && !hides_ui
            && match self.screen {
                Screen::Player { .. } => has_room,
                Screen::Library => is_active,
            };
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
        let popup_shown = self.popup_shown.follow(self.popup, window, cx);
        // Last in what surrounds the video: a click there closes the panel over it.
        // In front, as what blocks the mouse would hide a click from its parent,
        // it lets the click through.
        let press_around = || {
            let player = self.player.clone();
            shows_panel.then(|| {
                div()
                    .absolute()
                    .inset_0()
                    .capture_any_mouse_down(move |_, window, cx| {
                        player.update(cx, |player, cx| player.pressed_around(window, cx));
                    })
            })
        };
        let lists = div()
            .relative()
            .flex_none()
            .w(lists::PANEL_WIDTH)
            .px(LISTS_MARGIN)
            .child((self.lists.clone()).cached(StyleRefinement::default().size_full()))
            .children(press_around());

        let library = (library_shown > 0.0).then(|| {
            let (covered, width) = (self.library).update(cx, |library, cx| {
                // At once at its final width, while the lists slide beside it.
                library.leave_beside(
                    match shows_lists {
                        true => lists::PANEL_WIDTH,
                        false => Pixels::ZERO,
                    },
                    window,
                );
                let width = library.width(window);
                match self.screen {
                    // Beside the player at once, for the edge between them to stay
                    // where it is while the video glides there.
                    Screen::Player { .. } => (width, width),
                    Screen::Library => (library.covered(window, cx), width),
                }
            });
            div()
                .flex_none()
                .relative()
                .w(covered * library_shown)
                .h_full()
                // Beside the player, which it must not cover. Alone, it is drawn
                // whole as it grows: nothing is on its right.
                .when(self.screen != Screen::Library, |area| {
                    area.overflow_hidden()
                })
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
                .children(press_around())
        });
        if library.is_none() {
            self.library.update(cx, |library, _| library.settle());
        }

        let (library_button, content) = match self.screen {
            Screen::Player { .. } => {
                (
                    LibraryButton::Shown { folder },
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
                                    .bottom(player_controls::BAR_OVER_VIDEO)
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
                LibraryButton::Hidden,
                div()
                    .flex()
                    // What the library does not cover yet on its way to the whole
                    // window, behind the video that leaves it at once.
                    .bg(rgb(theme::SURFACE_100))
                    .children(library)
                    .when(is_active, |area| {
                        area.child(
                            div()
                                .absolute()
                                .bottom_2()
                                .right(px(8.0) + lists::PANEL_WIDTH * lists_shown)
                                .child(self.player.clone()),
                        )
                    })
                    .when(lists_shown > 0.0, |area| {
                        area.child(
                            lists
                                .absolute()
                                .top_0()
                                .right(-lists::PANEL_WIDTH * (1.0 - lists_shown))
                                .bottom_0()
                                // Beside them, apart from the library, which is as high.
                                .bg(rgb(theme::SURFACE_200)),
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
                let update = self.updater.read(cx).announced(cx).is_some();
                let bar = title_bar::title_bar(
                    title,
                    library_button,
                    update,
                    has_video,
                    &self.grab,
                    window,
                    cx,
                );
                root.child(
                    div()
                        .relative()
                        .flex_none()
                        .child(bar)
                        .children(press_around()),
                )
            })
            .child(content.relative().flex_1().min_h(px(0.0)).w_full())
            .when(in_player && bar_shown > 0.0, |root| {
                let bar = self.player.update(cx, |player, cx| {
                    let cues = player.cue_marks(cx);
                    player_controls::bottom_bar(&player.status(cx), cues, &around, window, cx)
                });
                root.child(if fullscreen {
                    let height = player_controls::BAR_OVER_VIDEO;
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
            .when_some(popup_shown, |root, (popup, shown)| {
                let content = match popup {
                    Popup::About => {
                        let version = (self.version_copied).over(ui::app_info::VERSION, window, cx);
                        about::card(version, cx)
                    }
                    Popup::SignIn => div().child(self.sign_in.clone()),
                    Popup::Request => div().child(self.request_form.clone()),
                    Popup::AddDevice => div().child(self.add_device.clone()),
                    // Within the window, where what changed scrolls.
                    Popup::Update => {
                        (div().max_h_full().flex().flex_col()).child(self.update_popup.clone())
                    }
                };
                let open = self.popup.is_some();
                root.child(
                    popup::layer(content, open, shown, cx)
                        .p_4()
                        .when(open, |layer| layer.track_focus(&self.popup_area)),
                )
            })
            .when_some(self.menu.as_ref(), |root, menu| {
                // On the backdrop itself: a box around it would be what it covers.
                root.child(menu::overlay(menu, window, cx).track_focus(&self.menu_area))
            })
            .when(title_bar::needs_borders(window), |root| {
                root.children(title_bar::resize_borders())
            })
    }
}
