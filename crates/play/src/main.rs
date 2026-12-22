//! Dev player on the desktop: see the library for what it does.
//! Logs go to stderr; set `RUST_LOG=debug` for more.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use clap::Parser;
use engine::{HwMode, Options, Player};
use log::error;
use winit::event_loop::EventLoop;

/// Opens a media file and shows its video in a bare window.
#[derive(Debug, Parser)]
#[command(version)]
struct Cli {
    /// Decode on the CPU
    #[arg(long)]
    no_hw: bool,
    /// The media file to play
    path: PathBuf,
}

fn main() -> Result<()> {
    let Cli { no_hw, path } = Cli::parse();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let mut options = Options::default();
    if no_hw {
        options.hw = HwMode::Disabled;
    }

    let player = Player::open_with(&path, options)?;
    let title = format!(
        "play — {}",
        path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned()
        )
    );

    let event_loop = EventLoop::new().context("cannot create the event loop")?;
    play::run(event_loop, Some(player), title).inspect_err(|e| error!("{e:#}"))
}
