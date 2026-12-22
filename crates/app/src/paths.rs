//! Where the application keeps its files. Debug builds use `debug/` at the
//! root of the repository, not to touch those of the installed player.

use std::env;
use std::path::PathBuf;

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
    if cfg!(debug_assertions) {
        return [env!("CARGO_MANIFEST_DIR"), "..", "..", "debug", name]
            .iter()
            .collect();
    }
    system().unwrap_or_else(env::temp_dir).join("visora")
}
