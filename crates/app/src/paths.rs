//! Where the application keeps its files. Debug builds use `debug/` at the
//! root of the repository, not to touch those of the installed player. On
//! Android, all of them are in the private folder of the app.

use std::env;
use std::path::PathBuf;
#[cfg(target_os = "android")]
use std::sync::OnceLock;

use crate::channel::CHANNEL;

/// The private folder of the app, given by Android at launch.
#[cfg(target_os = "android")]
static ANDROID_FOLDER: OnceLock<PathBuf> = OnceLock::new();

/// Keeps every file in `folder`, the private folder of the app. To be called once,
/// before anything opens a file.
#[cfg(target_os = "android")]
pub fn use_android_folder(folder: PathBuf) {
    let _ = ANDROID_FOLDER.set(folder);
}

/// What to remember on this machine.
pub fn state() -> PathBuf {
    // Only Linux has a folder for it.
    place("state", || dirs::state_dir().or_else(dirs::data_local_dir))
}

/// What the user chose, which may follow them to another machine.
pub fn settings() -> PathBuf {
    place("settings", dirs::config_dir)
}

/// What can be made again if the system or the user deletes it.
pub fn cache() -> PathBuf {
    place("cache", dirs::cache_dir)
}

fn place(name: &str, system: impl FnOnce() -> Option<PathBuf>) -> PathBuf {
    #[cfg(target_os = "android")]
    if let Some(folder) = ANDROID_FOLDER.get() {
        return folder.join(name);
    }
    if cfg!(debug_assertions) {
        return [env!("CARGO_MANIFEST_DIR"), "..", "..", "debug", name]
            .iter()
            .collect();
    }
    system()
        .unwrap_or_else(env::temp_dir)
        .join(CHANNEL.folder())
}
