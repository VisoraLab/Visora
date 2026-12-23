//! Visora on Android: a GPUI application whose interface is made for touch.
//!
//! Android loads this library and calls `android_main`, through `android-activity` and the
//! `GameActivity` of `packaging/android/app`.

#![cfg(target_os = "android")]

mod home;
mod java;
mod last;
mod player;
mod shell;
mod surface;

use gpui::{App, AppContext as _, KeyBinding, TaskExt as _, WindowOptions};
use gpui_platform::android_activity::AndroidApp;
use log::{LevelFilter, error};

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
    let folder = app.internal_data_path();
    gpui_platform::android(app).run(move |cx: &mut App| {
        cx.bind_keys([KeyBinding::new(
            gpui_platform::BACK_KEY,
            player::Close,
            Some(player::KEY_CONTEXT),
        )]);
        cx.open_window(WindowOptions::default(), |window, cx| {
            cx.new(|cx| shell::Shell::new(folder, window, cx))
        })
        .detach_and_log_err(cx);
    });
    // Android keeps the process for the next launch, which calls `android_main` again, but
    // GPUI cannot run twice in a process. Leaving it makes the next launch start from scratch.
    java::kill_process();
}
