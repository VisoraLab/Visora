//! What lives as long as the app: its files, the library of other devices and
//! the server that shares this one. The main window and its [`Shell`] come and
//! go above it; the app quits once every window is closed, and the server runs
//! on, unless the settings say otherwise.

use std::path::PathBuf;

use common::instance::{Request, Requests};
use common::settings::Settings;
use common::state::State;
use gpui::{App, AppContext as _, AsyncApp, Context, Entity, Task, WeakEntity};
use log::{debug, warn};
use ui::store::{self, Store};

use crate::sharing::{Server, Sharing};
use crate::shell::{Shell, Target};
use crate::window_bounds;

/// Owns what the windows share, and opens the main window when asked.
pub struct Background {
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
    sharing: Entity<Sharing>,
    server: Entity<Server>,
    /// That of the main window, or of the picture in picture, while one is open.
    shell: Option<WeakEntity<Shell>>,
    /// The main window is opening: requests wait for it rather than open another.
    opening: Option<Task<()>>,
}

impl Background {
    /// `requests` are those of the applications started later.
    pub fn new(
        state: Store<State>,
        settings: Store<Settings>,
        requests: Option<Requests>,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = cx.new(|_| state);
        let settings = cx.new(|_| settings);
        // The server of the profile writes the state too.
        store::follow(&state, cx);
        store::follow(&settings, cx);
        let sharing = cx.new(|cx| Sharing::new(state.clone(), cx));
        let server = cx.new(|cx| Server::new(state.clone(), settings.clone(), cx));
        // Before the windows go: their shell saves what it holds first.
        cx.on_app_quit(|background, cx| {
            background.save(cx);
            let stopping = background.stop_on_quit(cx);
            async move {
                if let Some(stopping) = stopping {
                    stopping.await;
                }
            }
        })
        .detach();
        if let Some(requests) = requests {
            cx.spawn(async move |background, cx| {
                while let Ok(received) = requests.recv().await {
                    let request = received.take();
                    if background
                        .update(cx, |background, cx| background.requested(request, cx))
                        .is_err()
                    {
                        break; // the application quits
                    }
                }
            })
            .detach();
        }
        Self {
            state,
            settings,
            sharing,
            server,
            shell: None,
            opening: None,
        }
    }

    pub fn state(&self) -> &Entity<Store<State>> {
        &self.state
    }

    pub fn settings(&self) -> &Entity<Store<Settings>> {
        &self.settings
    }

    pub fn sharing(&self) -> &Entity<Sharing> {
        &self.sharing
    }

    pub fn server(&self) -> &Entity<Server> {
        &self.server
    }

    /// Shares the library: starts the server, which runs on without the app.
    pub fn share(&mut self, cx: &mut Context<Self>) {
        self.server.update(cx, Server::serve);
    }

    /// Opens the main window, on `target` or the library. Brings it to the
    /// front if it is already open, with the right that Wayland gives
    /// (`activation_token`).
    pub fn open_window(
        &mut self,
        target: Option<Target>,
        activation_token: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(shell) = self.shell() {
            let request = Request {
                open: target.map(|target| target.path().as_os_str().to_owned()),
                activation_token,
            };
            Self::give(&shell, request, cx);
            return;
        }
        if self.opening.is_some() {
            debug!("the window is already opening");
            return;
        }
        let saved = (self.state.read(cx).data().window)
            .filter(|_| self.settings.read(cx).data().window.remember_bounds);
        let options = crate::window_options(window_bounds::initial(saved, cx), cx);
        let background = cx.entity();
        let opening = cx.open_window(options, move |window, cx| {
            let shell = cx.new(|cx| Shell::new(target, &background, window, cx));
            background.update(cx, |background, _| {
                background.shell = Some(shell.downgrade())
            });
            match activation_token {
                Some(token) => window.activate_window_with_token(token),
                None => window.activate_window(),
            }
            shell
        });
        self.opening = Some(cx.spawn(async move |background, cx| {
            if let Err(e) = opening.await {
                log::error!("cannot open the window: {e:#}");
            }
            let _ = background.update(cx, |background, cx| {
                background.opening = None;
                background.leave_if_idle(cx);
            });
        }));
        cx.activate(true);
    }

    /// The user quits from the interface.
    pub fn quit_interface(&mut self, cx: &mut Context<Self>) {
        cx.quit();
    }

    /// Every window is closed.
    pub fn windows_closed(&mut self, cx: &mut Context<Self>) {
        self.shell = None;
        self.leave_if_idle(cx);
    }

    /// The shell of the window, while it is there.
    fn shell(&self) -> Option<Entity<Shell>> {
        self.shell.as_ref().and_then(WeakEntity::upgrade)
    }

    /// Quits once there is no window, nor one opening.
    fn leave_if_idle(&mut self, cx: &mut Context<Self>) {
        if cx.windows().is_empty() && self.opening.is_none() {
            cx.quit();
        }
    }

    /// Stops the server as the app quits, if the user wants it so.
    fn stop_on_quit(&mut self, cx: &mut Context<Self>) -> Option<Task<()>> {
        let wanted = self.settings.read(cx).data().sharing.stop_on_quit;
        (wanted && self.server.read(cx).is_serving())
            .then(|| self.server.update(cx, |server, cx| server.stop(cx)))
    }

    /// What another application asks: to open a file or the window.
    fn requested(&mut self, request: Request, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell() {
            Self::give(&shell, request, cx);
            return;
        }
        let Request {
            open,
            activation_token,
        } = request;
        let Some(path) = open else {
            self.open_window(None, activation_token, cx);
            return;
        };
        let target = cx.background_spawn(async move { Target::at(&PathBuf::from(path)) });
        cx.spawn(async move |background, cx: &mut AsyncApp| {
            let target = target.await;
            let _ = background.update(cx, |background, cx| {
                background.open_window(Some(target), activation_token, cx)
            });
        })
        .detach();
    }

    /// Hands `request` to the shell, in whichever window it is then.
    fn give(shell: &Entity<Shell>, request: Request, cx: &mut App) {
        let window = shell.read(cx).window();
        let shell = shell.clone();
        let given = window.update(cx, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.requested(request, window, cx))
        });
        if let Err(e) = given {
            warn!("cannot reach the window: {e:#}");
        }
    }

    /// Writes what is not yet, just before the end.
    fn save(&mut self, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell() {
            shell.update(cx, |shell, cx| shell.save(cx));
        }
        self.state.update(cx, |state, _| state.close());
        self.settings.update(cx, |settings, _| settings.close());
    }
}
