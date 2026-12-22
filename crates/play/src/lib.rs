//! Dev player: opens a media file and shows its video in a bare window.
//!
//! No UI at all. Keys: Space plays and pauses, Left and Right move by 10 s,
//! Down and Up by 1 min, Home goes back to the start, Escape or closing the
//! window quits. Taps: the left third of the window goes back 10 s, the right
//! third forward 10 s, the middle plays and pauses.
//!
//! On the desktop, the `play` binary opens the file it is given. On Android,
//! which loads `libplay.so` and calls its `android_main` instead of running a
//! program, it opens the media it was chosen to open, or the one played last.

#[cfg(target_os = "android")]
mod android;
mod app;
mod draw;

pub use app::run;
