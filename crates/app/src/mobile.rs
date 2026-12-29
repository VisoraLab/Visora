//! Visora on Android: the interface, made for touch.
//!
//! Android loads the library of this crate and calls `android_main`, through
//! `android-activity` and the `GameActivity` of `packaging/android/app`.

mod drawer;
mod gesture;
pub(crate) mod java;
mod library;
mod player;
mod settings;
mod shell;
mod size;
mod stepper;
mod swipe;
mod touch;
mod update;

use gpui::{App, AppContext as _, KeyBinding, TaskExt as _, WindowOptions};
use gpui_platform::android_activity::AndroidApp;
use log::{LevelFilter, error};

use crate::store::Access;

/// Called by Android, through `android-activity`, on a thread of its own.
#[allow(unsafe_code)]
// SAFETY: `android-activity` looks this symbol up by name and calls it once per activity;
// nothing else in the program is named `android_main`.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(LevelFilter::Info)
            .with_tag("visora"),
    );
    if let Err(e) = java::init(&app) {
        error!("{e:#}");
    }
    if let Some(folder) = app.internal_data_path() {
        common::paths::use_android_folder(folder);
    }
    // Before the window exists: these read the disk. A single app runs at a time.
    let state = common::state::open(Access::ReadWrite);
    let settings = common::settings::open(Access::ReadWrite);
    gpui_platform::android(app).run(move |cx: &mut App| {
        cx.bind_keys([KeyBinding::new(
            gpui_platform::BACK_KEY,
            shell::Back,
            Some(shell::KEY_CONTEXT),
        )]);
        cx.open_window(WindowOptions::default(), |window, cx| {
            window.set_rem_size(size::REM);
            cx.new(|cx| shell::Shell::new(state, settings, window, cx))
        })
        .detach_and_log_err(cx);
    });
    // Android keeps the process for the next launch, which calls `android_main` again, but
    // GPUI cannot run twice in a process. Leaving it makes the next launch start from scratch.
    java::kill_process();
}
