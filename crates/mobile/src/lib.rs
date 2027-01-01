//! Visora on Android: the interface, made for touch.
//!
//! Android loads the library of this crate and calls `android_main`, through
//! `android-activity` and the `GameActivity` of `packaging/android/app`. On the
//! desktop, only its gestures are built, which are plain rules, for their tests.

// Only their tests use them on the desktop.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

#[cfg(target_os = "android")]
mod drawer;
mod gesture;
#[cfg(target_os = "android")]
mod hint;
#[cfg(target_os = "android")]
mod java;
#[cfg(target_os = "android")]
mod library;
#[cfg(target_os = "android")]
mod page;
#[cfg(target_os = "android")]
mod player;
#[cfg(target_os = "android")]
mod settings;
#[cfg(target_os = "android")]
mod share_service;
#[cfg(target_os = "android")]
mod sharing;
#[cfg(target_os = "android")]
mod shell;
#[cfg(target_os = "android")]
mod size;
#[cfg(target_os = "android")]
mod stepper;
mod swipe;
#[cfg(target_os = "android")]
mod touch;

#[cfg(target_os = "android")]
use gpui::{App, AppContext as _, KeyBinding, TaskExt as _, WindowOptions};
#[cfg(target_os = "android")]
use gpui_platform::android_activity::AndroidApp;
#[cfg(target_os = "android")]
use log::{LevelFilter, error, info};
#[cfg(target_os = "android")]
use std::sync::{Mutex, PoisonError};
#[cfg(target_os = "android")]
use ui::phone::{self, Phone};
#[cfg(target_os = "android")]
use ui::store::Access;

/// What is logged: what the app does, and only the problems of the network,
/// whose crates tell each packet at `info`. The app is the crate `visora`.
#[cfg(target_os = "android")]
const LOG_FILTER: &str = "warn,visora=info,ui=info,common=info,share=info,engine=info";

/// Held while GPUI runs. Android may create the next activity before it destroys the
/// last one: the interface of the next waits for that of the last to end, as they share
/// the files and the streams of Java.
#[cfg(target_os = "android")]
static RUNNING: Mutex<()> = Mutex::new(());

/// Called by Android, through `android-activity`, on a thread of its own.
#[cfg(target_os = "android")]
#[allow(unsafe_code)]
// SAFETY: `android-activity` looks this symbol up by name and calls it once per activity;
// nothing else in the program is named `android_main`.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(LevelFilter::Info)
            .with_filter(
                android_logger::FilterBuilder::new()
                    .parse(LOG_FILTER)
                    .build(),
            )
            .with_tag("visora"),
    );
    engine::follow_log();
    let running = RUNNING.try_lock().or_else(|_| {
        info!("waiting for the interface of the last activity to end");
        RUNNING.lock()
    });
    let _running = running.unwrap_or_else(PoisonError::into_inner);
    if let Err(e) = java::init(&app) {
        error!("{e:#}");
    }
    // Android creates the activity again when they change, and this runs again.
    i18n::prefer(&java::languages());
    phone::give(Phone {
        device_name: java::device_name,
        pasted_text: java::pasted_text,
        copy_text: java::copy_text,
        pick_subtitles: java::pick_subtitles,
        scan_code: java::scan_code,
        share: java::share,
    });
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
    // Android keeps the process, and calls `android_main` again for the next activity.
    info!("the interface ended");
}
