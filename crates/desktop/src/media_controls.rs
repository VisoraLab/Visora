//! The media controls of the desktop: what plays, shown by the system beside the
//! app (the media widget of GNOME or KDE, `playerctl`), which also takes the media
//! keys of the keyboard. MPRIS on Linux, SMTC on Windows, nothing elsewhere yet.

#[cfg(target_os = "linux")]
mod mpris;
#[cfg(windows)]
mod smtc;

use std::path::PathBuf;
#[cfg(any(target_os = "linux", windows, test))]
use std::time::Duration;

use common::settings::Repeat;
use gpui::{App, Task};

use ui::media_session::{Command, Session};

/// Further than this from where playback should be, in seconds, the position was
/// moved: the controls are told, to move their progress bar.
#[cfg(any(target_os = "linux", windows, test))]
const JUMP: f64 = 1.0;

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

#[cfg(any(target_os = "linux", windows, test))]
impl Shown {
    /// Both show the same media: only its position, its speed or its duration (once
    /// known) may differ.
    fn same_media(&self, other: &Self) -> bool {
        let described = |shown: &Self| {
            let session = shown.session.as_ref()?;
            Some((session.title.clone(), session.subtitle.clone()))
        };
        self.media == other.media && described(self) == described(other)
    }
}

/// Whether the position was moved since `before`, `elapsed` ago, rather than
/// reached by playing.
#[cfg(any(target_os = "linux", windows, test))]
fn jumped(before: &Session, now: &Session, elapsed: Duration) -> bool {
    let speed = if before.playing { before.speed } else { 0.0 };
    let expected = before.position + elapsed.as_secs_f64() * speed;
    (now.position - expected).abs() > JUMP
}

/// What the user asks from the controls.
#[cfg_attr(
    not(target_os = "linux"),
    allow(dead_code, reason = "only MPRIS asks for a volume, or to quit")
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

#[cfg(windows)]
fn serve(
    updates: async_channel::Receiver<Shown>,
    requests: async_channel::Sender<Request>,
    cx: &App,
) -> Task<()> {
    let executor = cx.foreground_executor();
    let background = cx.background_executor().clone();
    executor.spawn(smtc::serve(updates, requests, executor.clone(), background))
}

/// No controls: the requests close at once.
#[cfg(not(any(target_os = "linux", windows)))]
fn serve(
    _updates: async_channel::Receiver<Shown>,
    _requests: async_channel::Sender<Request>,
    _cx: &App,
) -> Task<()> {
    Task::ready(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(position: f64, playing: bool, speed: f64) -> Session {
        Session {
            title: "film".into(),
            subtitle: String::new(),
            duration: 100.0,
            position,
            playing,
            speed,
        }
    }

    #[test]
    fn tells_a_seek_from_playback() {
        let elapsed = Duration::from_secs(5);
        let before = at(10.0, true, 2.0);
        assert!(!jumped(&before, &at(20.0, true, 2.0), elapsed));
        assert!(jumped(&before, &at(15.0, true, 2.0), elapsed));
        let paused = at(10.0, false, 2.0);
        assert!(!jumped(&paused, &at(10.0, false, 2.0), elapsed));
        assert!(jumped(&paused, &at(20.0, false, 2.0), elapsed));
    }
}
