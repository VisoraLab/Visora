//! Where the application keeps its files. Debug builds use `debug/` at the
//! root of the repository, not to touch those of the installed player. A
//! profile has its own, to run beside the others. On Android, all of them are
//! in the private folder of the app.

use std::env;
use std::fmt;
use std::path::{self, PathBuf};
use std::str::FromStr;
use std::sync::OnceLock;

use anyhow::{bail, ensure};

use crate::channel::CHANNEL;

/// The private folder of the app, given by Android at launch.
#[cfg(target_os = "android")]
static ANDROID_FOLDER: OnceLock<PathBuf> = OnceLock::new();

/// The profile given on the command line, if any.
static PROFILE: OnceLock<Profile> = OnceLock::new();

/// Files of their own for an application, which then runs beside those of
/// the other profiles. Its name is that of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile(String);

impl FromStr for Profile {
    type Err = anyhow::Error;

    fn from_str(name: &str) -> anyhow::Result<Self> {
        ensure!(!name.is_empty(), "cannot use an empty profile name");
        // Either would lead out of the folder of the profiles.
        ensure!(
            name != "." && name != "..",
            "cannot name a profile `{name}`"
        );
        // `/`, and `\\` on Windows.
        if let Some(separator) = name.chars().find(|&c| path::is_separator(c)) {
            bail!("cannot put `{separator}` in the name of a profile");
        }
        Ok(Self(name.to_owned()))
    }
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Keeps every file in `folder`, the private folder of the app. To be called once,
/// before anything opens a file.
#[cfg(target_os = "android")]
pub fn use_android_folder(folder: PathBuf) {
    let _ = ANDROID_FOLDER.set(folder);
}

/// Keeps the files of `profile` apart. To be called once, before anything
/// opens a file.
pub fn use_profile(profile: Profile) {
    let _ = PROFILE.set(profile);
}

/// The profile whose files are used, if not the default one.
pub fn profile() -> Option<&'static Profile> {
    PROFILE.get()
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
        let debug: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", "..", "debug"]
            .iter()
            .collect();
        return within_profile(debug).join(name);
    }
    within_profile(
        system()
            .unwrap_or_else(env::temp_dir)
            .join(CHANNEL.folder()),
    )
}

/// The folder of the current profile in `folder`, which is that of the default one.
fn within_profile(folder: PathBuf) -> PathBuf {
    match PROFILE.get() {
        Some(profile) => folder.join("profiles").join(&profile.0),
        None => folder,
    }
}
