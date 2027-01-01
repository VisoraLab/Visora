//! What lives as long as the app: its files, the library of other devices and
//! the server that shares this one. The main window and its [`Shell`] come and
//! go above it; the app quits once every window is closed, and the server runs
//! on, unless the settings say otherwise.

use std::ffi::OsString;
use std::mem;
use std::path::PathBuf;
use std::time::Duration;

use common::instance::{Request, Requests};
use common::settings::Settings;
use common::state::State;
use gpui::{
    App, AppContext as _, AsyncApp, Context, Entity, FutureExt as _, Task, WeakEntity, WindowHandle,
};
use log::warn;
use ui::store::{self, Store};

use crate::sharing::{Server, Sharing};
use crate::shell::{Shell, Target};
use crate::{translation, window_bounds};

/// How long to wait for the next file of a selection opened in the explorer of
/// Windows, which starts the application once for each.
const NEXT_FILE: Duration = Duration::from_millis(200);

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
    waiting: Vec<Request>,
}

impl Background {
    /// Opens the window as `request` asks: what the application was started for.
    /// `requests` are those of the applications started later.
    pub fn new(
        state: Store<State>,
        settings: Store<Settings>,
        request: Request,
        requests: Requests,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = cx.new(|_| state);
        let settings = cx.new(|_| settings);
        // The server of the profile writes the state too.
        store::follow(&state, cx);
        store::follow(&settings, cx);
        translation::follow(&settings, cx);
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
        cx.spawn(async move |background, cx| {
            let mut request = request;
            loop {
                let whole = gather(request, &requests, cx).await;
                if background
                    .update(cx, |background, cx| background.requested(whole, cx))
                    .is_err()
                {
                    break; // the application quits
                }
                let Ok(received) = requests.recv().await else {
                    break;
                };
                request = received.take();
            }
        })
        .detach();
        Self {
            state,
            settings,
            sharing,
            server,
            shell: None,
            opening: None,
            waiting: Vec::new(),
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

    /// Opens the main window, on `target` or the library, with the right to come
    /// to the front that Wayland gives (`activation_token`).
    fn open_window(
        &mut self,
        target: Option<Target>,
        activation_token: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<anyhow::Result<WindowHandle<Shell>>> {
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
        cx.activate(true);
        opening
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

    /// What this application was started for, or what another one asks: to open
    /// files or the window, which comes to the front if it is already there.
    fn requested(&mut self, request: Request, cx: &mut Context<Self>) {
        if let Some(shell) = self.shell() {
            Self::give(&shell, request, cx);
            return;
        }
        if self.opening.is_some() {
            self.waiting.push(request);
            return;
        }
        let Request {
            open,
            activation_token,
        } = request;
        let target = cx.background_spawn(async move { Target::of(paths_of(open)) });
        self.opening = Some(cx.spawn(async move |background, cx| {
            let target = target.await;
            let Ok(opening) = background.update(cx, |background, cx| {
                background.open_window(target, activation_token, cx)
            }) else {
                return; // the application quits
            };
            if let Err(e) = opening.await {
                log::error!("cannot open the window: {e:#}");
            }
            let _ = background.update(cx, |background, cx| {
                background.opening = None;
                for request in mem::take(&mut background.waiting) {
                    background.requested(request, cx);
                }
                background.leave_if_idle(cx);
            });
        }));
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

/// `request` with those of the other files opened with it. Other systems give
/// them all at once.
async fn gather(mut request: Request, requests: &Requests, cx: &mut AsyncApp) -> Request {
    if !cfg!(windows) || request.open.is_empty() {
        return request;
    }
    let executor = cx.background_executor().clone();
    while let Ok(Ok(next)) = requests.recv().with_timeout(NEXT_FILE, &executor).await {
        request.join(next.take());
    }
    request
}

/// Those a request asks to open.
pub fn paths_of(open: Vec<OsString>) -> Vec<PathBuf> {
    open.into_iter().map(PathBuf::from).collect()
}
