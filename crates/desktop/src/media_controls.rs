//! The media controls of the desktop: what plays, shown by the system beside the
//! app (the media widget of GNOME or KDE, `playerctl`), which also takes the media
//! keys of the keyboard. MPRIS on Linux, nothing elsewhere yet.

#[cfg(target_os = "linux")]
mod mpris;

use std::path::PathBuf;

use common::settings::Repeat;
use gpui::{App, Task};

use ui::media_session::{Command, Session};

/// What the controls show. The shell gives it each time the player changes.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// `None` when nothing is open.
    pub session: Option<Session>,
    /// The file played, `None` for a media of another device.
    pub media: Option<PathBuf>,
    pub can_next: bool,
    pub can_previous: bool,
    /// As heard: 0 when muted, 1 for the sound of the file, more if amplified.
    pub volume: f64,
    pub repeat: Repeat,
}

/// What the user asks from the controls.
#[cfg_attr(
    not(target_os = "linux"),
    allow(dead_code, reason = "only MPRIS sends requests yet")
)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Request {
    Player(Command),
    Quit,
    /// From 0, 1 being the sound of the file. Unmutes.
    Volume(f32),
    Repeat(Repeat),
    Speed(f64),
}

/// Shows what plays until dropped.
pub struct MediaControls {
    updates: async_channel::Sender<Shown>,
    /// The last one sent.
    shown: Option<Shown>,
    _serving: Task<()>,
}

impl MediaControls {
    /// Starts the controls, on the executor of the interface. What the user asks
    /// comes in the receiver, which closes if the system has no such controls.
    pub fn start(cx: &App) -> (Self, async_channel::Receiver<Request>) {
        let (updates, updated) = async_channel::unbounded();
        let (requests, requested) = async_channel::unbounded();
        let serving = serve(updated, requests, cx);
        let controls = Self {
            updates,
            shown: None,
            _serving: serving,
        };
        (controls, requested)
    }

    /// Shows `shown`, if it changed.
    pub fn show(&mut self, shown: Shown) {
        if self.shown.as_ref() == Some(&shown) {
            return;
        }
        let _ = self.updates.try_send(shown.clone());
        self.shown = Some(shown);
    }
}

#[cfg(target_os = "linux")]
fn serve(
    updates: async_channel::Receiver<Shown>,
    requests: async_channel::Sender<Request>,
    cx: &App,
) -> Task<()> {
    let executor = cx.foreground_executor();
    executor.spawn(mpris::serve(updates, requests, executor.clone()))
}

/// No controls: the requests close at once.
#[cfg(not(target_os = "linux"))]
fn serve(
    _updates: async_channel::Receiver<Shown>,
    _requests: async_channel::Sender<Request>,
    _cx: &App,
) -> Task<()> {
    Task::ready(())
}
