//! What plays, as the system shows it outside the app, and what the user asks from
//! there: the notification and the lock screen on Android, the media controls of the
//! desktop on Linux (MPRIS) and Windows (SMTC).

/// What the system shows of the media that plays.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub title: String,
    /// The folder of the media, under the title.
    pub subtitle: String,
    /// In seconds, like `position`.
    pub duration: f64,
    pub position: f64,
    pub playing: bool,
    pub speed: f64,
}

/// A button of the system's controls, of a headset or of the keyboard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Play,
    Pause,
    /// Plays if paused, pauses if playing.
    Toggle,
    /// To this position, in seconds.
    Seek(f64),
    /// Forward by these seconds, or back.
    SeekBy(f64),
    /// Closes the media: the notification was swiped away.
    Stop,
    Next,
    Previous,
    /// The user wants to see the player: the notification was tapped, or the desktop
    /// asks to raise the window.
    Show,
}
