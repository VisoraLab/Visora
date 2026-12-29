//! The media player. On the desktop, `main.rs` calls [`run`]. On Android, the
//! system loads this library as `libvisora.so` and calls `android_main` (`mobile`).

// Android does not reach the desktop interface yet, which is built there all the same.
#![cfg_attr(target_os = "android", allow(dead_code))]

mod about;
mod audio_options;
mod awake;
mod background;
mod channel;
mod choices;
mod controls;
mod dialog;
mod equalizer;
mod framing;
mod history;
mod icons;
mod instance;
mod keychain;
mod language;
mod layout;
mod library;
mod lists;
mod media_controls;
mod media_session;
mod menu;
#[cfg(target_os = "android")]
mod mobile;
// The gestures of the phone are plain rules, tested on the desktop too.
#[cfg(all(test, not(target_os = "android")))]
#[path = "mobile/gesture.rs"]
#[allow(dead_code, reason = "only its tests use it on the desktop")]
mod mobile_gesture;
#[cfg(all(test, not(target_os = "android")))]
#[path = "mobile/swipe.rs"]
mod mobile_swipe;
mod motion;
mod on_screen;
mod online_subtitles;
mod options;
mod panel;
mod paths;
mod pip;
mod playback;
mod popup;
mod preferences;
mod settings;
mod sharing;
mod shell;
mod state;
mod statistics;
mod store;
mod subtitle_files;
mod subtitle_options;
mod subtitles;
#[cfg(any(target_os = "linux", target_os = "android"))]
mod surface;
mod text_field;
mod title_bar;
mod tooltip;
mod track_choice;
mod track_sources;
mod tracks;
mod trash;
mod tray;
#[cfg_attr(
    not(target_os = "android"),
    allow(dead_code, reason = "only Android installs its updates so far")
)]
mod update;
mod video_options;
mod view;
mod visualizer;
mod window_bounds;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use background::Background;
use channel::CHANNEL;
use clap::Parser;
#[cfg(target_os = "linux")]
use gpui::WindowDecorations;
use gpui::{App, AppContext as _, BgraImage, TitlebarOptions, WindowBounds, WindowOptions};
use instance::{Request, Role};
use shell::Target;
use store::Access;

const NAME: &str = CHANNEL.name();
/// `26.12-release-1a2b3c4`: the release, the variant and the commit (`build.rs`).
const VERSION: &str = env!("VISORA_FULL_VERSION");
/// Also names the launcher and the icon, in `assets/linux`.
const APP_ID: &str = CHANNEL.app_id();
const ICON: &[u8] = CHANNEL.icon();

/// A media player.
#[derive(Debug, Parser)]
#[command(name = "visora", version = VERSION)]
struct Cli {
    /// The file or the folder to open
    path: Option<PathBuf>,
    /// Keep the files of this profile apart, to run beside the others
    #[arg(long)]
    profile: Option<paths::Profile>,
    /// Share the library with the devices let in, without opening the window
    #[arg(long)]
    share: bool,
    /// Ignored: systems can give several files at once, and an error would not
    /// be seen without a terminal.
    #[arg(hide = true)]
    _others: Vec<OsString>,
}

/// That of the windows, with the profile, to tell them apart from those of
/// the other profiles.
fn window_title() -> String {
    match paths::profile() {
        Some(profile) => format!("{NAME} ({profile})"),
        None => NAME.to_owned(),
    }
}

/// The icon of the window, which only X11 takes from us: Windows reads it from
/// the executable, Wayland from the launcher (`assets/linux`).
fn window_icon(cx: &App) -> Option<Arc<BgraImage>> {
    let (width, height, pixels) = icon_bgra(2.0, cx)?;
    BgraImage::from_bgra(width, height, pixels)
        .ok()
        .map(Arc::new)
}

/// The icon of the app, `scale` times its size (64 px): its width, its height
/// and its pixels in BGRA.
fn icon_bgra(scale: f32, cx: &App) -> Option<(u32, u32, Vec<u8>)> {
    let image = cx
        .svg_renderer()
        .render_single_frame(ICON, scale)
        .inspect_err(|e| log::warn!("cannot draw the icon: {e}"))
        .ok()?;
    let size = image.size(0);
    let pixels = image.as_bytes(0)?.to_vec();
    Some((size.width.0 as u32, size.height.0 as u32, pixels))
}

/// Those of the main window.
fn window_options(bounds: WindowBounds, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(bounds),
        window_min_size: Some(window_bounds::SMALLEST),
        titlebar: Some(TitlebarOptions {
            title: Some(window_title().into()),
            ..Default::default()
        }),
        app_id: Some(APP_ID.into()),
        icon: window_icon(cx),
        // Our title bar also holds buttons: ask not to have a second one.
        #[cfg(target_os = "linux")]
        window_decorations: Some(WindowDecorations::Client),
        ..Default::default()
    }
}

/// Opens the desktop application, with the file or the folder given on the
/// command line, and returns once it is closed.
pub fn run() {
    let cli = Cli::parse();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    // Before anything reads the disk.
    if let Some(profile) = cli.profile {
        paths::use_profile(profile);
    }
    // Before the window exists: these read the disk.
    let target = cli.path.map(|path| Target::at(&path));
    let request = Request {
        open: (target.as_ref()).map(|target| target.path().as_os_str().to_owned()),
        // GPUI removes it from the environment.
        activation_token: (std::env::var("XDG_ACTIVATION_TOKEN").ok())
            .filter(|token| !token.is_empty()),
        share: cli.share,
    };
    // The lock is held until the very end, once everything is saved.
    let (_lock, requests, access) = match instance::claim(&paths::state(), &request) {
        Role::First { lock, requests } => (Some(lock), Some(requests), Access::ReadWrite),
        Role::Extra => (None, None, Access::ReadOnly),
        Role::Forwarded => return,
    };
    let state = state::open(access);
    online_subtitles::account::remember(state.data().opensubtitles_user.clone());
    let settings = settings::open(access);

    gpui_platform::application().run(move |cx: &mut App| {
        // Letters are shortcuts: the player hides the cursor with its bars.
        cx.set_cursor_hide_mode(gpui::CursorHideMode::Never);
        // Not once the last window closes: the background decides, as it may go
        // on sharing the library.
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        let Request {
            open: _,
            activation_token,
            share,
        } = request;
        let automatic = settings.data().sharing.automatic;
        let background = cx.new(|cx| Background::new(state, settings, requests, cx));
        cx.on_window_closed({
            let background = background.clone();
            move |cx, _| {
                if cx.windows().is_empty() {
                    background.update(cx, Background::windows_closed);
                }
            }
        })
        .detach();
        background.update(cx, |background, cx| {
            if share || automatic {
                background.share(cx);
            }
            // `--share` alone shares without a window.
            if !share || target.is_some() {
                background.open_window(target, activation_token, cx);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_the_first_of_several_files() {
        let cli = Cli::try_parse_from(["visora", "a.mkv", "b.mkv", "c.mkv"]).unwrap();
        assert_eq!(cli.path, Some("a.mkv".into()));
        assert_eq!(Cli::try_parse_from(["visora"]).unwrap().path, None);
    }

    #[test]
    fn keeps_a_profile_within_its_folder() {
        let cli = Cli::try_parse_from(["visora", "--profile", "b", "a.mkv"]).unwrap();
        assert_eq!(cli.profile, Some("b".parse().unwrap()));
        for name in ["", ".", "..", "../b", "a/b"] {
            assert!(
                Cli::try_parse_from(["visora", "--profile", name]).is_err(),
                "{name}"
            );
        }
    }
}
