//! The media player of the desktop. Takes the files or the folder to open as
//! optional arguments.

// No console window behind the player on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod audio_options;
mod awake;
mod background;
mod library;
mod lists;
mod media_controls;
mod notice;
mod on_screen;
mod panel;
mod pip;
mod playback;
mod player_controls;
mod player_options;
mod preferences;
mod reveal;
mod sharing;
mod shell;
mod speed_key;
mod subtitle_options;
#[cfg(windows)]
mod taskbar;
mod title_bar;
mod translation;
mod trash;
mod update;
mod video_options;
mod view;
mod visualizer;
mod window_bounds;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use background::Background;
use clap::Parser;
use common::instance::{self, Request, Role};
use common::launch::{self, Program};
use common::{logs, paths, settings, state};
#[cfg(target_os = "linux")]
use gpui::WindowDecorations;
use gpui::{App, AppContext as _, BgraImage, TitlebarOptions, WindowBounds, WindowOptions};
use ui::app_info::{APP_ID, ICON, NAME, VERSION};
use ui::store::Access;

/// A media player.
#[derive(Debug, Parser)]
#[command(name = "visora", version = VERSION)]
struct Cli {
    /// The files or the folder to open
    paths: Vec<PathBuf>,
    /// Keep the files of this profile apart, to run beside the others
    #[arg(long)]
    profile: Option<paths::Profile>,
    /// Share the library with the devices let in, without opening the window:
    /// starts the server
    #[arg(long)]
    share: bool,
}

/// `path` as another process would find it: not relative to the folder of this
/// one. Kept as it is if nothing is there: an address, or an error to show.
/// Blocks.
fn absolute(path: PathBuf) -> OsString {
    match path.exists() {
        true => library::absolute(&path).into(),
        false => path.into(),
    }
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
            // Our title bar, rather than that of Windows above it.
            appears_transparent: cfg!(windows),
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

/// Starts the server of the library, which runs on without the app, with its
/// icon in the tray if the settings want one.
fn share() {
    let tray = settings::open(Access::ReadOnly).data().sharing.tray_icon;
    let args: Vec<OsString> = match tray {
        true => vec!["--tray".into()],
        false => Vec::new(),
    };
    if let Err(e) = launch::start(Program::Server, &args, &[]) {
        eprintln!("error: {e:#}");
    }
}

/// Opens the application, with the files or the folder given on the command
/// line, and returns once it is closed.
fn main() {
    let cli = Cli::parse();
    // Before anything reads the disk.
    if let Some(profile) = cli.profile {
        paths::use_profile(profile);
    }
    logs::start(Program::App, "warn");
    engine::follow_log();
    if cli.share {
        share();
        if cli.paths.is_empty() {
            return; // without a window
        }
    }
    // Before the window exists: these read the disk.
    let request = Request {
        open: cli.paths.into_iter().map(absolute).collect(),
        // GPUI removes it from the environment.
        activation_token: (std::env::var("XDG_ACTIVATION_TOKEN").ok())
            .filter(|token| !token.is_empty()),
    };
    // The lock is held until the very end, once everything is saved.
    let (_lock, requests, access) = match instance::claim(&paths::state(), &request) {
        Role::First { lock, requests } => (Some(lock), requests, Access::ReadWrite),
        // Closed: no other application reaches this one.
        Role::Extra => (None, async_channel::bounded(1).1, Access::ReadOnly),
        Role::Forwarded => return,
    };
    let state = state::open(access);
    ui::online_subtitles::account::remember(state.data().opensubtitles_user.clone());
    let settings = settings::open(access);

    gpui_platform::application().run(move |cx: &mut App| {
        // The name Windows shows beside what plays, in its media controls. Also given to
        // the shortcuts by the installer.
        #[cfg(windows)]
        cx.set_app_identity(APP_ID, NAME);
        // Letters are shortcuts: the player hides the cursor with its bars.
        cx.set_cursor_hide_mode(gpui::CursorHideMode::Never);
        // Not once the last window closes: the background decides, as it may go
        // on sharing the library.
        cx.set_quit_mode(gpui::QuitMode::Explicit);
        let automatic = settings.data().sharing.automatic;
        let background = cx.new(|cx| Background::new(state, settings, request, requests, cx));
        cx.on_window_closed({
            let background = background.clone();
            move |cx, _| {
                if cx.windows().is_empty() {
                    background.update(cx, Background::windows_closed);
                }
            }
        })
        .detach();
        if automatic {
            background.update(cx, Background::share);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_several_files_or_none() {
        let paths = |args: &[&str]| Cli::try_parse_from(args).unwrap().paths;
        let files = ["a.mkv", "b.mkv"].map(PathBuf::from);
        assert_eq!(paths(&["visora", "a.mkv", "b.mkv"]), files);
        assert!(paths(&["visora"]).is_empty());
    }

    #[test]
    fn keeps_a_profile_within_its_folder() {
        let cli = Cli::try_parse_from(["visora", "--profile", "b", "a.mkv"]).unwrap();
        assert_eq!(cli.profile, Some("b".parse().unwrap()));
        assert_eq!(cli.paths, [PathBuf::from("a.mkv")]);
        for name in ["", ".", "..", "../b", "a/b"] {
            assert!(
                Cli::try_parse_from(["visora", "--profile", name]).is_err(),
                "{name}"
            );
        }
    }
}
