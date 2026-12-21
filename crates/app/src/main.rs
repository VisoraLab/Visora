//! VLC2, the media player.
//!
//! Usage: `vlc2 [file]`.

// No console window behind the player on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod awake;
mod controls;
mod icons;
mod layout;
#[cfg(target_os = "linux")]
mod surface;
mod view;

use std::path::PathBuf;

use gpui::TaskExt as _;
use gpui::{App, AppContext as _, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use view::PlayerView;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let file = std::env::args_os().nth(1).map(PathBuf::from);

    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1280.0), px(720.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(480.0), px(270.0))),
            titlebar: Some(TitlebarOptions {
                title: Some("VLC2".into()),
                ..Default::default()
            }),
            app_id: Some("vlc2".into()),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| PlayerView::new(file, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
