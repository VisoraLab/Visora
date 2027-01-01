//! The root view: the library, its drawer over it and the minimized player, the
//! player over the whole screen, the settings over everything, and the popups over
//! them. Follows the queue, the buttons of the media session, and installs the
//! updates. Keeps the connections to the devices whose library is read, and follows
//! the server that shares that of the phone.

use common::lists::Opened;
use common::settings::Settings;
use common::state::State;
use gpui::{
    AnyView, App, AppContext as _, Context, DispatchPhase, Entity, FocusHandle, IntoElement,
    Pixels, Point, Render, ScrollEvent, ScrollSource, Subscription, Task, TouchPhase, Window,
    actions, canvas, div, prelude::*, rgb,
};
use log::warn;
use ui::command::Command;
use ui::library::Address;
use ui::media_session;
use ui::menu::{Item, Menu, MenuHost, MenuSlot};
use ui::motion::{self, Closing};
use ui::online_subtitles::request_form::{RequestForm, RequestFormEvent};
use ui::online_subtitles::sign_in::{SignIn, SignInEvent};
use ui::popup;
use ui::sharing::{AddDevice, AddDeviceEvent, Server, Sharing};
use ui::store::{self, Store};
use ui::track_sources::{Input, TrackSources};
use ui::update::popup::{UpdatePopup, UpdatePopupEvent};
use ui::update::{Updater, UpdaterEvent};

use crate::drawer::{Destination, Drawer, Panel};
use crate::java;
use crate::library::{LibraryEvent, LibraryView};
use crate::player::{Over, Placement, PlayerEvent, PlayerView};
use crate::settings::{SettingsEvent, SettingsPage};
use crate::sharing::{SharingEvent, SharingPage};
use crate::touch::in_system_band;

/// The key context of the whole app, where the back button is handled.
pub const KEY_CONTEXT: &str = "Shell";

actions!(shell, [Back]);

/// What is over everything else but a menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Popup {
    SignIn,
    /// Changes the request of the subtitles searched on the internet.
    Request,
    /// What a new build changes, and its button to install it.
    Update,
    /// Asks for the id of a device whose library to read.
    AddDevice,
}

pub struct Shell {
    /// The launch screen of the system still covers the interface.
    launching: bool,
    focus: FocusHandle,
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
    library: Entity<LibraryView>,
    player: Entity<PlayerView>,
    /// The devices whose library is read.
    sharing: Entity<Sharing>,
    /// The server that shares the library of the phone, in another process.
    server: Entity<Server>,
    add_device: Entity<AddDevice>,
    /// Over the library and the minimized player.
    drawer: Drawer,
    /// Over everything, once opened.
    settings_page: Option<(Entity<SettingsPage>, Subscription)>,
    /// Over everything but the popups, once opened.
    sharing_page: Option<(Entity<SharingPage>, Subscription)>,
    /// Over the settings.
    popup: Option<Popup>,
    /// The popup as it is drawn, also while it closes.
    popup_shown: Closing<Popup>,
    /// What the popup leaves below it, for the keyboard: kept while it closes, for it
    /// not to follow a keyboard that closes too.
    below_popup: Pixels,
    /// Above everything, a popup too.
    menu: MenuSlot,
    /// Kept while the app runs, so that closing it does not stop a sign in.
    sign_in: Entity<SignIn>,
    request_form: Entity<RequestForm>,
    updater: Entity<Updater>,
    update_popup: Entity<UpdatePopup>,
    /// The permission to install the update, while the system asks for it.
    installing: Option<Task<()>>,
    /// The series of the media being played, for the queue.
    finding: Option<Task<()>>,
    /// Looks for the next media that is still there.
    stepping: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
    _commands: Task<()>,
    /// The taps on the notification of sharing.
    _sharing_shown: Task<()>,
    /// The media that other apps ask to open.
    _opened_media: Task<()>,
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
        // The server that shares the library, in another process, writes the state too.
        store::follow(&state, cx);
        store::follow(&settings, cx);
        motion::apply_motion(&settings, cx);
        let sharing = cx.new(|cx| Sharing::new(state.clone(), cx));
        let server = cx.new(|cx| Server::new(state.clone(), settings.clone(), cx));
        if settings.read(cx).data().sharing.automatic {
            server.update(cx, Server::serve);
        }
        let library =
            cx.new(|cx| LibraryView::new(state.clone(), settings.clone(), sharing.clone(), cx));
        let player = cx.new(|cx| {
            PlayerView::new(state.clone(), settings.clone(), sharing.clone(), window, cx)
        });
        let add_device = cx.new(AddDevice::new);
        let sign_in = cx.new(|cx| SignIn::new(state.clone(), cx));
        let request_form = cx.new(|cx| RequestForm::new(settings.clone(), cx));
        let updater = cx.new(|_| Updater::new(state.clone(), settings.clone()));
        let update_popup = cx.new(|cx| UpdatePopup::new(updater.clone(), cx));
        let subscriptions = vec![
            cx.subscribe_in(&library, window, Self::library_event),
            cx.subscribe_in(&player, window, Self::player_event),
            cx.subscribe_in(
                &sign_in,
                window,
                |shell, _, event, window, cx| match event {
                    SignInEvent::Close => shell.dismiss_popup(window, cx),
                    SignInEvent::Typed => window.focus(&shell.focus, cx),
                },
            ),
            cx.subscribe_in(&request_form, window, Self::request_form_event),
            cx.subscribe_in(&add_device, window, Self::add_device_event),
            cx.subscribe(&updater, Self::updater_event),
            cx.subscribe_in(
                &update_popup,
                window,
                |shell, _, event, window, cx| match event {
                    UpdatePopupEvent::Close => shell.dismiss_popup(window, cx),
                    UpdatePopupEvent::Install => shell.install_update(cx),
                },
            ),
            cx.observe(&settings, |_, settings, cx| {
                motion::apply_motion(&settings, cx)
            }),
            // What a tap gave the focus is gone (a tab or a track of the panel once it
            // closed): without this, the back button would not reach the shell anymore.
            cx.on_focus_lost(window, |shell, window, cx| {
                let target = window.focus_lost_restore_target(cx);
                window.focus(target.as_ref().unwrap_or(&shell.focus), cx);
            }),
            cx.on_app_quit(|shell, cx| {
                // Android may start the app again in this process: nothing is to go on
                // once the interface ends, even if something still holds it.
                shell.player.update(cx, |player, cx| player.quit(cx));
                shell.sharing.update(cx, |sharing, _| sharing.close());
                shell.state.update(cx, |state, _| state.close());
                shell.settings.update(cx, |settings, _| settings.close());
                async {}
            }),
        ];
        let commands = java::session_commands();
        let commands = cx.spawn_in(window, async move |shell, cx| {
            while let Ok(command) = commands.recv().await {
                let played = shell.update_in(cx, |shell, window, cx| {
                    if command == media_session::Command::Show {
                        shell.uncover_player(window, cx);
                    }
                    shell
                        .player
                        .update(cx, |player, cx| player.command(command, window, cx));
                });
                if played.is_err() {
                    break;
                }
            }
        });
        let sharing_shown = java::sharing_shown();
        let sharing_shown = cx.spawn_in(window, async move |shell, cx| {
            while sharing_shown.recv().await.is_ok() {
                let shown = shell.update_in(cx, |shell, window, cx| shell.open_sharing(window, cx));
                if shown.is_err() {
                    break;
                }
            }
        });
        let opened_media = java::opened_media();
        let launched_to_open = java::open_launched();
        let opened_media = cx.spawn_in(window, async move |shell, cx| {
            while let Ok(opened) = opened_media.recv().await {
                let shown =
                    shell.update_in(cx, |shell, window, cx| shell.open_media(opened, window, cx));
                if shown.is_err() {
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
        // Another media is about to play.
        let resumed = (!launched_to_open)
            .then(|| state.read(cx).data().queue.resume().next().cloned())
            .flatten();
        // Android creates the activity again while the window is small over the other
        // apps: it shows the video alone, as it did.
        let small = java::is_in_picture_in_picture();
        let mut stepping = None;
        match resumed {
            Some(media @ Address::Local(_)) => {
                reopen(&player, &library, media, small, window, cx);
            }
            // Nothing is shown of it unless its device answers.
            Some(media) => {
                let found = sharing.update(cx, |sharing, cx| sharing.first_there(vec![media], cx));
                stepping = Some(cx.spawn_in(window, async move |shell, cx| {
                    let Some(media) = found.await else {
                        return;
                    };
                    let _ = shell.update_in(cx, |shell, window, cx| {
                        if !shell.player.read(cx).is_active() {
                            let small = java::is_in_picture_in_picture();
                            reopen(&shell.player, &shell.library, media, small, window, cx);
                        }
                    });
                }));
            }
            None => {}
        }
        updater.update(cx, Updater::check_if_due);
        library.update(cx, |library, cx| {
            library.follow_updates(updater.clone(), cx)
        });
        Self {
            launching: true,
            focus,
            state,
            settings,
            library,
            player,
            sharing,
            server,
            add_device,
            drawer: Drawer::new(),
            settings_page: None,
            sharing_page: None,
            popup: None,
            popup_shown: Closing::default(),
            below_popup: Pixels::ZERO,
            menu: MenuSlot::default(),
            sign_in,
            request_form,
            updater,
            update_popup,
            installing: None,
            finding: None,
            stepping,
            _subscriptions: subscriptions,
            _commands: commands,
            _sharing_shown: sharing_shown,
            _opened_media: opened_media,
            _picture_in_picture: picture_in_picture,
        }
    }

    /// Plays a media of the library over it, with its series in the queue.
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
                    // Those before it in the series pushed it down the queue.
                    if opened == Opened::New {
                        shell.player.read(cx).scroll_page_to_current(cx);
                    }
                });
            }
        }));
        self.start(media, Some(Placement::Watch), window, cx);
    }

    /// Plays what another app asks to open, over whatever is shown. It takes the place of
    /// the whole queue: the user wants that file, not what they queued before.
    fn open_media(&mut self, opened: java::Opened, window: &mut Window, cx: &mut Context<Self>) {
        self.uncover_player(window, cx);
        self.drawer.set_open(false);
        self.clear_queue(cx);
        match opened {
            java::Opened::File(path) => self.play(Address::Local(path), window, cx),
            java::Opened::Document(document) => {
                (self.player).update(cx, |player, cx| player.play_document(document, window, cx));
                (self.library).update(cx, |library, cx| library.set_mini_below(false, cx));
            }
        }
    }

    /// Empties the queue, and stops looking for what would go in it.
    fn clear_queue(&mut self, cx: &mut Context<Self>) {
        self.stepping = None;
        self.finding = None;
        store::update(&self.state, cx, |state| state.queue.clear());
    }

    /// Plays a media of the queue, which becomes the current one, at `placement` or
    /// where the player is.
    fn start(
        &mut self,
        media: Address,
        placement: Option<Placement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stepping = None;
        store::update(&self.state, cx, {
            let media = media.clone();
            move |state| state.queue.select(&media)
        });
        self.close_media_popups(cx);
        let player = self.player.read(cx);
        let placement = placement
            .or_else(|| player.is_active().then(|| player.placement()))
            .unwrap_or(Placement::Watch);
        self.player.update(cx, |player, cx| {
            player.play(media, false, placement, window, cx)
        });
        self.library.update(cx, |library, cx| {
            library.set_mini_below(placement == Placement::Mini, cx)
        });
    }

    /// Closes what may be about the previous media.
    fn close_media_popups(&mut self, cx: &mut Context<Self>) {
        self.menu.close();
        if let Some(Popup::Request) = self.popup {
            self.popup = None;
            self.popup_shown.clear();
            self.request_form.update(cx, |form, _| form.forget());
        }
    }

    /// Plays the first of `media` that is still there.
    fn step(&mut self, media: Vec<Address>, window: &mut Window, cx: &mut Context<Self>) {
        let found = (self.sharing).update(cx, |sharing, cx| sharing.first_there(media, cx));
        self.stepping = Some(cx.spawn_in(window, async move |shell, cx| {
            let Some(media) = found.await else {
                return;
            };
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.start(media, None, window, cx);
            });
        }));
    }

    fn next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let data = self.state.read(cx).data();
        let repeat = self.settings.read(cx).data().repeat;
        let media = data.queue.after(repeat).cloned().collect();
        self.step(media, window, cx);
    }

    fn previous(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let data = self.state.read(cx).data();
        let repeat = self.settings.read(cx).data().repeat;
        let media = data.queue.before(repeat).cloned().collect();
        self.step(media, window, cx);
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (state, settings, updater) = (
            self.state.clone(),
            self.settings.clone(),
            self.updater.clone(),
        );
        let page = cx.new(|cx| SettingsPage::new(state, settings, updater, cx));
        let subscription =
            cx.subscribe_in(&page, window, |shell, _, event, window, cx| match event {
                SettingsEvent::Closed => {
                    shell.settings_page = None;
                    cx.notify();
                }
                SettingsEvent::SignIn => shell.show_sign_in(window, cx),
                SettingsEvent::ShowUpdate => shell.show_update(cx),
                SettingsEvent::AddFolder => {
                    shell
                        .library
                        .update(cx, |library, cx| library.add_folder(cx));
                }
            });
        self.settings_page = Some((page, subscription));
        cx.notify();
    }

    /// The page that shares the library of the phone, over the rest.
    fn open_sharing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while self.popup.is_some() || self.menu.is_open() {
            self.dismiss_popup(window, cx);
        }
        self.drawer.set_open(false);
        if self.sharing_page.is_none() {
            let page = cx.new(|cx| SharingPage::new(self.server.clone(), cx));
            let subscription = cx.subscribe(&page, |shell, _, event, cx| match event {
                SharingEvent::Closed => {
                    shell.sharing_page = None;
                    cx.notify();
                }
            });
            self.sharing_page = Some((page, subscription));
        }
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
            LibraryEvent::Play(media) => self.play(media.clone(), window, cx),
            LibraryEvent::AddDevice => {
                self.popup = Some(Popup::AddDevice);
                (self.add_device).update(cx, |add_device, cx| add_device.shown(window, cx));
            }
            LibraryEvent::OpenSettings => self.open_settings(window, cx),
            LibraryEvent::OpenSharing => self.open_sharing(window, cx),
            LibraryEvent::ShowUpdate => self.show_update(cx),
            LibraryEvent::OpenDrawer => {
                self.drawer.set_open(true);
                cx.notify();
            }
            LibraryEvent::Menu { items, at } => {
                self.show_items(items.clone(), *at);
                cx.notify();
            }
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
                // Only the player shows the queue: what stayed in it would come back,
                // unexpected, with the next media.
                self.clear_queue(cx);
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
            PlayerEvent::Play(media) => self.start(media.clone(), None, window, cx),
            PlayerEvent::Menu { items, at } => self.show_items(items.clone(), *at),
            PlayerEvent::Next => self.next(window, cx),
            PlayerEvent::Previous => self.previous(window, cx),
            PlayerEvent::OpenSettings => self.open_settings(window, cx),
            PlayerEvent::SignIn => self.show_sign_in(window, cx),
            PlayerEvent::EditRequest(sources) => self.show_request(sources, window, cx),
            PlayerEvent::Recorded { media, progress } => self.library.update(cx, |library, cx| {
                library.show_progress(media, *progress, cx)
            }),
        }
        cx.notify();
    }

    fn show_items(&mut self, items: Vec<Item>, at: Point<Pixels>) {
        self.menu.open(Menu::new(at, items, Input::Touch));
    }

    fn show_request(
        &mut self,
        sources: &Entity<TrackSources>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.popup = Some(Popup::Request);
        (self.request_form).update(cx, |form, cx| form.shown(sources, window, cx));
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
                self.menu.close();
                self.dismiss_popup(window, cx);
            }
            RequestFormEvent::Typed => window.focus(&self.focus, cx),
            RequestFormEvent::Choose { items, at } => {
                self.show_items(items.clone(), *at);
                cx.notify();
            }
        }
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
                (self.library).update(cx, |library, cx| {
                    library.show(Destination::Stream, cx);
                    library.open(Address::Device(server), cx);
                });
            }
            AddDeviceEvent::Close => self.dismiss_popup(window, cx),
            AddDeviceEvent::Typed => window.focus(&self.focus, cx),
        }
    }

    /// A field of a popup has the keys, for the soft keyboard.
    fn is_typing(&self, window: &Window, cx: &gpui::App) -> bool {
        match self.popup {
            Some(Popup::SignIn) => self.sign_in.read(cx).is_typing(window, cx),
            Some(Popup::Request) => self.request_form.read(cx).is_typing(window, cx),
            Some(Popup::AddDevice) => self.add_device.read(cx).is_typing(window, cx),
            Some(Popup::Update) | None => false,
        }
    }

    /// Closes what is over the player, for it to come over the whole window.
    fn uncover_player(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The menu first, then the popup under it.
        while self.popup.is_some() || self.menu.is_open() {
            self.dismiss_popup(window, cx);
        }
        self.settings_page = None;
        self.sharing_page = None;
        cx.notify();
    }

    fn show_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = Some(Popup::SignIn);
        self.sign_in
            .update(cx, |sign_in, cx| sign_in.shown(window, cx));
        cx.notify();
    }

    fn show_update(&mut self, cx: &mut Context<Self>) {
        self.update_popup.update(cx, UpdatePopup::opened);
        self.popup = Some(Popup::Update);
        cx.notify();
    }

    /// Installs the update downloaded once the system lets the app install it,
    /// which the user may have to allow first.
    fn install_update(&mut self, cx: &mut Context<Self>) {
        if java::can_install_packages() {
            self.install_downloaded(cx);
            return;
        }
        let answer = match java::request_install_permission() {
            Ok(answer) => answer,
            Err(e) => {
                let error = format!("cannot ask to install the update: {e:#}");
                self.updater.update(cx, |updater, cx| {
                    updater.not_installed(Some(error.into()), cx)
                });
                return;
            }
        };
        self.installing = Some(cx.spawn(async move |shell, cx| {
            let granted = answer.recv().await.unwrap_or(false);
            let _ = shell.update(cx, |shell, cx| match granted {
                true => shell.install_downloaded(cx),
                false => shell.updater.update(cx, |updater, cx| {
                    updater.not_installed(
                        Some("Allow Visora to install apps in the settings of the system.".into()),
                        cx,
                    )
                }),
            });
        }));
    }

    /// Gives the update downloaded to the system, which ends the app to replace it:
    /// the position of the media is written first.
    fn install_downloaded(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.updater.update(cx, Updater::install) else {
            return;
        };
        self.player
            .update(cx, |player, cx| player.save_for_update(cx));
        let answer = match java::install_apk(&path) {
            Ok(answer) => answer,
            Err(e) => {
                let error = format!("cannot install the update: {e:#}");
                self.updater.update(cx, |updater, cx| {
                    updater.not_installed(Some(error.into()), cx)
                });
                return;
            }
        };
        self.installing = Some(cx.spawn(async move |shell, cx| {
            let Ok(installation) = answer.recv().await else {
                return;
            };
            let _ = shell.update(cx, |shell, cx| {
                shell.updater.update(cx, |updater, cx| match installation {
                    java::Installation::Installed => {}
                    java::Installation::Refused => updater.not_installed(None, cx),
                    java::Installation::Failed(why) => updater.not_installed(
                        Some(format!("cannot install the update: {why}").into()),
                        cx,
                    ),
                });
            });
        }));
    }

    /// Downloads an update found by itself, unless the user put it off, or it
    /// would cost them: on mobile data, with battery saver or a low battery.
    fn updater_event(
        &mut self,
        updater: Entity<Updater>,
        event: &UpdaterEvent,
        cx: &mut Context<Self>,
    ) {
        let UpdaterEvent::Found = event;
        if updater.read(cx).announced(cx).is_some() && java::can_download_in_background() {
            updater.update(cx, Updater::download);
        }
    }

    /// Shows the page of `destination`, and closes the drawer.
    fn choose(&mut self, destination: Destination, cx: &mut Context<Self>) {
        self.drawer.set_open(false);
        (self.library).update(cx, |library, cx| library.show(destination, cx));
        cx.notify();
    }

    /// The drawer takes a finger sliding sideways over the library, but where the
    /// system takes swipes and where the library scrolls that way. Returns whether it
    /// took it.
    fn slid(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if event.source != ScrollSource::Touch {
            return false;
        }
        let player = self.player.read(cx);
        let covered = (player.is_active() && player.placement() != Placement::Mini)
            || self.settings_page.is_some()
            || self.sharing_page.is_some()
            || self.popup.is_some()
            || self.menu.is_open();
        let library = self.library.read(cx);
        let open = self.drawer.is_open();
        let at = event.position;
        let may_start =
            || !covered && !in_system_band(at, window) && (open || library.lets_slide(at));
        let delta = event.delta.pixel_delta(window.line_height());
        let taken = (self.drawer).slid(event.touch_phase, delta.x, delta.y, window, may_start);
        if taken {
            cx.notify();
        }
        taken
    }

    /// Closes what is on top, or goes up. When there is nothing to close, Android goes
    /// back, which leaves the app, still playing.
    fn back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_some() || self.menu.is_open() {
            self.dismiss_popup(window, cx);
            return;
        }
        if self.drawer.is_open() {
            self.drawer.set_open(false);
            cx.notify();
            return;
        }
        if self.sharing_page.take().is_some() {
            cx.notify();
            return;
        }
        if let Some((page, _)) = &self.settings_page {
            if !page.update(cx, |page, cx| page.back(cx)) {
                self.settings_page = None;
            }
            cx.notify();
            return;
        }
        let player = self.player.read(cx);
        if player.is_active() && player.placement() != Placement::Mini {
            self.player.update(cx, |player, cx| {
                if !player.back(cx) {
                    player.shrink(window, cx);
                }
            });
            return;
        }
        if !self.library.update(cx, |library, cx| library.back(cx)) {
            self.player
                .update(cx, |player, _| player.keep_playing_away());
            java::go_back();
        }
    }
}

/// Shows `media`, where it was left and paused, as the app comes back: minimized, or
/// alone if the window is `small`, over the other apps.
fn reopen(
    player: &Entity<PlayerView>,
    library: &Entity<LibraryView>,
    media: Address,
    small: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let placement = match small {
        true => Placement::Watch,
        false => Placement::Mini,
    };
    player.update(cx, |player, cx| {
        player.play(media, true, placement, window, cx);
        if small {
            player.set_picture_in_picture(true, window, cx);
        }
    });
    library.update(cx, |library, cx| library.set_mini_below(!small, cx));
}

impl Drop for Shell {
    fn drop(&mut self) {
        // Tells in the logs that nothing kept the interface once it ended.
        log::info!("the shell is dropped");
    }
}

impl MenuHost for Shell {
    fn menu(&mut self) -> Option<&mut Menu> {
        self.menu.get_mut()
    }

    /// Runs the commands of the menus that Android shows: those of the panel of the
    /// tracks, those of the library and those of the queue.
    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::ToggleSearchLanguage(language) => {
                store::update(&self.settings, cx, move |settings| {
                    settings.subtitles.toggle_search_language(language);
                });
            }
            Command::SignIn => self.show_sign_in(window, cx),
            Command::AddThisFolder(folder) => {
                (self.library).update(cx, |library, cx| library.add(folder, cx));
            }
            Command::RemoveFolder(folder) => {
                (self.library).update(cx, |library, cx| library.remove(&folder, cx));
            }
            Command::Enqueue(media) => {
                (self.library).update(cx, |library, cx| library.enqueue(media, cx));
            }
            Command::Dequeue(media) => {
                store::update(&self.state, cx, move |state| state.queue.remove(&media));
            }
            Command::ClearQueue => {
                self.finding = None; // the series would come back
                store::update(&self.state, cx, |state| state.queue.clear_others());
            }
            Command::Forget(media) => {
                (self.library).update(cx, |library, cx| library.forget(&media, cx));
            }
            Command::SelectMore(path) => {
                (self.library).update(cx, |library, cx| library.select_more(path, cx));
            }
            Command::RemoveDevice(server) => {
                (self.sharing).update(cx, |sharing, cx| sharing.remove_device(server, cx));
            }
            command => warn!("{command:?} is not available on android"),
        }
    }

    /// Closes the menu, once an item is chosen.
    fn close_popup(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.menu.close();
        self.library.update(cx, LibraryView::menu_closed);
        cx.notify();
    }

    /// Closes the menu, or else the popup, and takes back the keys from a
    /// field it may have. A popup below a menu keeps them.
    fn dismiss_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let closed_menu = self.menu.close();
        self.library.update(cx, LibraryView::menu_closed);
        cx.notify();
        if closed_menu && self.popup.is_some() {
            return;
        }
        if let Some(Popup::Request) = self.popup.take() {
            (self.request_form).update(cx, |form, cx| form.closed(window, cx));
        }
        window.focus(&self.focus, cx);
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.launching && self.library.read(cx).is_home_read() {
            self.launching = false;
            // The next frame starts before this one is presented, the one after it once it is.
            window.on_next_frame(|window, _| {
                window.on_next_frame(|_, _| java::show_interface());
            });
        }
        let page_shown = self.settings_page.is_some() || self.sharing_page.is_some();
        let over = match (page_shown, self.is_typing(window, cx)) {
            (true, _) => Over::Settings,
            (false, true) => Over::Keyboard,
            (false, false) => Over::Nothing,
        };
        self.player.update(cx, |player, _| player.set_over(over));
        let player = self.player.read(cx);
        let placement = player.is_active().then(|| player.placement());
        let destination = self.library.read(cx).destination();
        let drawer_shown = self.drawer.shown(window, cx);
        let insets = window.insets();
        let popup_shown = self.popup_shown.follow(self.popup, window, cx);
        let menu = self.menu.layer(window, cx);
        if self.popup.is_some() {
            self.below_popup = insets.ime.bottom.max(insets.safe_area.bottom);
        }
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
            .when(drawer_shown > 0.0, |shell| {
                let shell_view = cx.entity().downgrade();
                let on_choose = move |destination, _: &mut Window, cx: &mut gpui::App| {
                    let _ = shell_view.update(cx, |shell, cx| shell.choose(destination, cx));
                };
                let shell_view = cx.entity().downgrade();
                let on_close = move |_: &mut Window, cx: &mut gpui::App| {
                    let _ = shell_view.update(cx, |shell, cx| {
                        shell.drawer.set_open(false);
                        cx.notify();
                    });
                };
                shell.child(Panel::new(drawer_shown, destination, on_choose, on_close))
            })
            .child({
                // Before the library and the lines of the drawer, which would scroll.
                let shell_view = cx.entity().downgrade();
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                            if phase != DispatchPhase::Capture {
                                return;
                            }
                            let taken = shell_view
                                .update(cx, |shell, cx| shell.slid(event, window, cx))
                                .unwrap_or(false);
                            if taken {
                                cx.stop_propagation();
                                // What the drawer took does not fling: the next touch
                                // can be a tap.
                                if event.touch_phase == TouchPhase::Ended {
                                    window.prevent_default();
                                }
                            }
                        });
                    },
                )
                .absolute()
                .inset_0()
            })
            .when(
                placement.is_some_and(|placement| placement != Placement::Mini),
                // What the player does not take of a finger, such as one held on its
                // queue, is not for the library under it.
                |shell| {
                    let player = self.player.clone();
                    shell.child(div().absolute().inset_0().occlude().child(player))
                },
            )
            .when_some(self.settings_page.as_ref(), |shell, (page, _)| {
                shell.child(div().absolute().inset_0().child(page.clone()))
            })
            .when_some(self.sharing_page.as_ref(), |shell, (page, _)| {
                shell.child(div().absolute().inset_0().child(page.clone()))
            })
            .when_some(popup_shown, |shell, (popup, shown)| {
                let view: AnyView = match popup {
                    Popup::SignIn => self.sign_in.clone().into(),
                    Popup::Request => self.request_form.clone().into(),
                    Popup::Update => self.update_popup.clone().into(),
                    Popup::AddDevice => self.add_device.clone().into(),
                };
                // Above the keyboard. A popup that lets itself shrink (`min_h_0`) is
                // held within the screen.
                let content = div().max_h_full().flex().flex_col().child(view);
                shell.child(
                    popup::layer(content, self.popup.is_some(), shown, cx)
                        .pt(insets.safe_area.top)
                        .pb(self.below_popup),
                )
            })
            .children(menu)
    }
}
