//! The root view: the home screen or the player, and the opening of media.

use std::path::PathBuf;

use engine::{Location, Options, Player};
use gpui::{
    AppContext as _, Context, Entity, IntoElement, Render, SharedString, Subscription, Task,
    Window, div, prelude::*,
};
use log::{error, info};

use crate::mobile::home::{Home, Note};
use crate::mobile::java;
use crate::mobile::last::{self, Last};
use crate::mobile::player::{PlayerEvent, PlayerView};

/// What fills the window.
pub struct Shell {
    /// The private folder of the app, where the last media is kept. `None` if Android
    /// gave none.
    folder: Option<PathBuf>,
    /// `None` on the home screen.
    player: Option<(Entity<PlayerView>, Subscription)>,
    /// Said on the home screen.
    note: Option<Note>,
    /// The picker the user opened, until it answers.
    picking: Option<Task<()>>,
    /// The media being opened.
    opening: Option<Task<()>>,
}

impl Shell {
    /// Opens the media played last, where it was, if there is one.
    pub fn new(folder: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut shell = Self {
            folder,
            player: None,
            note: None,
            picking: None,
            opening: None,
        };
        if let Some(Last { location, position }) = shell.folder.as_deref().and_then(last::load) {
            shell.open(location, Some(position), window, cx);
        }
        shell
    }

    /// Opens the system file picker, then plays what the user picks.
    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = match java::pick() {
            Ok(answer) => answer,
            Err(e) => {
                error!("{e:#}");
                self.note = Some(Note::Error(
                    format!("cannot open the file picker: {e}").into(),
                ));
                cx.notify();
                return;
            }
        };
        self.picking = Some(cx.spawn_in(window, async move |shell, cx| {
            let Ok(Some(location)) = answer.recv().await else {
                return;
            };
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.picking = None;
                shell.open(location, None, window, cx);
            });
        }));
    }

    /// Plays `location`, from `position` in seconds if any. Replaces what plays.
    fn open(
        &mut self,
        location: Location,
        position: Option<f64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close(window, cx);
        info!("opening {location}");
        self.note = Some(Note::Info(SharedString::from(format!(
            "Opening {location}…"
        ))));
        let opening = cx.background_spawn({
            let location = location.clone();
            // Pictures decoded by MediaCodec stay in GPU memory: see `surface.rs`.
            let options = Options {
                gpu_pictures: true,
                ..Options::default()
            };
            async move { Player::open_with(location, options) }
        });
        self.opening = Some(cx.spawn_in(window, async move |shell, cx| {
            let result = opening.await;
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.opening = None;
                match result {
                    Ok(player) => {
                        shell.note = None;
                        let folder = shell.folder.clone();
                        let view = cx.new(|cx| {
                            PlayerView::new(player, location, position, folder, window, cx)
                        });
                        let subscription = cx.subscribe_in(
                            &view,
                            window,
                            |shell, _, event, window, cx| match event {
                                PlayerEvent::Closed => shell.close(window, cx),
                            },
                        );
                        shell.player = Some((view, subscription));
                    }
                    Err(e) => {
                        error!("cannot open {location}: {e}");
                        shell.note =
                            Some(Note::Error(format!("cannot open {location}: {e}").into()));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Closes the player, if one is open, and goes back to the home screen.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((view, _)) = self.player.take() {
            view.update(cx, |view, cx| view.close(window, cx));
            cx.notify();
        }
    }
}

impl Render for Shell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().map(|this| match &self.player {
            Some((view, _)) => this.child(view.clone()),
            None => this.child(
                Home::new()
                    .note(self.note.clone())
                    .on_open(cx.listener(|shell, _, window, cx| shell.pick(window, cx))),
            ),
        })
    }
}
