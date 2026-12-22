//! Entry point on Android: plays the media that the app was chosen to open
//! ("Open with" in another app), or else the one played last. On the first
//! launch from its icon, the window stays black.

mod java;
mod last;

use anyhow::{Context as _, Result};
use engine::{Location, Player};
use log::{LevelFilter, error, info, warn};
use winit::event_loop::EventLoop;
use winit::platform::android::EventLoopBuilderExtAndroid as _;
use winit::platform::android::activity::AndroidApp;

use java::Requested;

/// Called by Android, through `android-activity`, on a thread of its own.
#[allow(unsafe_code)]
// SAFETY: `android-activity` looks this symbol up by name and calls it once;
// nothing else in the program is named `android_main`.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(LevelFilter::Info)
            .with_tag("play"),
    );
    if let Err(e) = run(app) {
        error!("{e:#}");
    }
    // Android keeps the process for the next launch, which calls
    // `android_main` again, but winit cannot create a second event loop in a
    // process. Leaving it makes the next launch start from scratch.
    std::process::exit(0);
}

fn run(app: AndroidApp) -> Result<()> {
    let folder = app.internal_data_path();
    let (now, later) = match java::requested(&app)? {
        Some(Requested { now, later }) => (Some(now), Some(later)),
        None => (folder.as_deref().and_then(last::load), None),
    };
    // The media to open again later, or now from the icon.
    if let Some(Location::Url(url)) = later.as_ref().or(now.as_ref())
        && java::in_media_store(url)
        && let Err(e) = java::ask_media_access(&app)
    {
        warn!("cannot ask for the permission to read media: {e:#}");
    }

    let title = now
        .as_ref()
        .map_or_else(|| "Visora Play".to_owned(), Location::to_string);
    let player = now.and_then(|location| {
        info!("opening {location}");
        Player::open(location).inspect_err(|e| error!("{e}")).ok()
    });
    if player.is_some()
        && let (Some(folder), Some(later)) = (&folder, &later)
    {
        last::save(folder, later);
    }

    let event_loop = EventLoop::builder()
        .with_android_app(app)
        .build()
        .context("cannot create the event loop")?;
    crate::run(event_loop, player, title)
}
