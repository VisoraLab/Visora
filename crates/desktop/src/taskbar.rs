//! The app in the taskbar of Windows: the buttons under the preview of its window
//! (`buttons`), and the last videos played in the menu of its icon (`recent`).

mod buttons;
mod recent;

use std::path::{Path, PathBuf};

use common::paths;
use common::variant::{VARIANT, Variant};
use gpui::{App, AppContext as _, Task, Window};
use log::warn;
use ui::media_session::Command;

use crate::media_controls::Shown;
use buttons::{Buttons, Look};

/// How many of the last videos are given: a file that is gone leaves its place to
/// the next one.
const GIVEN: usize = 10;

/// What the user does in the taskbar.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Player(Command),
    /// Removed from the menu of the icon.
    Forget(Vec<PathBuf>),
}

pub struct Taskbar {
    requests: async_channel::Sender<Request>,
    /// Those of the window where the shell is.
    buttons: Option<Buttons>,
    look: Look,
    recent: Option<Recent>,
}

/// The videos in the menu of the icon.
struct Recent {
    updates: async_channel::Sender<Vec<PathBuf>>,
    /// The last ones given.
    shown: Option<Vec<PathBuf>>,
    _serving: Task<()>,
}

impl Taskbar {
    /// What the user asks comes in the receiver.
    pub fn start(cx: &App) -> (Self, async_channel::Receiver<Request>) {
        let (requests, requested) = async_channel::unbounded();
        // Windows keeps one menu for the app: neither a profile nor a debug build, which
        // has the id of the release, writes over that of the installed app.
        let owns_menu = VARIANT != Variant::Debug && paths::profile().is_none();
        let recent = owns_menu.then(|| {
            let (updates, updated) = async_channel::unbounded();
            let serving = cx.background_spawn(recent::serve(updated, requests.clone()));
            Recent {
                updates,
                shown: None,
                _serving: serving,
            }
        });
        let taskbar = Self {
            requests,
            buttons: None,
            look: Look::default(),
            recent,
        };
        (taskbar, requested)
    }

    /// Puts the buttons under the preview of `window`, and takes them off the one before.
    pub fn attach(&mut self, window: &Window, cx: &App) {
        self.buttons = None;
        match Buttons::new(window, self.look, self.requests.clone(), cx) {
            Ok(buttons) => self.buttons = Some(buttons),
            Err(e) => warn!("cannot show buttons in the taskbar: {e:#}"),
        }
    }

    /// Shows the buttons as `shown` says, if that changed.
    pub fn show(&mut self, shown: &Shown) {
        let look = Look {
            playing: shown.session.as_ref().map(|session| session.playing),
            can_next: shown.can_next,
            can_previous: shown.can_previous,
        };
        if self.look == look {
            return;
        }
        self.look = look;
        if let Some(buttons) = &self.buttons {
            buttons.show(look);
        }
    }

    /// Shows the first of `videos`, the last one played first, if they changed.
    pub fn show_recent<'a>(&mut self, videos: impl Iterator<Item = &'a Path>) {
        let Some(recent) = &mut self.recent else {
            return;
        };
        let videos: Vec<_> = videos.take(GIVEN).map(Path::to_owned).collect();
        if recent.shown.as_ref() != Some(&videos) {
            let _ = recent.updates.try_send(videos.clone());
            recent.shown = Some(videos);
        }
    }
}
