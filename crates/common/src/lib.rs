//! What the application knows and remembers, without any interface: its files
//! and its settings, the library and what was played in it, the subtitles kept
//! or found online, and what the server of the shared library shows. The desktop,
//! the phone and the server all build on it.

pub mod choices;
pub mod framing;
pub mod history;
pub mod instance;
pub mod keychain;
pub mod language;
pub mod launch;
pub mod library;
pub mod lists;
#[cfg(not(target_os = "android"))]
pub mod logs;
pub mod online_subtitles;
pub mod paths;
pub mod settings;
pub mod sharing;
pub mod state;
pub mod store;
pub mod subtitle_files;
pub mod track_choice;
pub mod variant;
pub mod window_bounds;
