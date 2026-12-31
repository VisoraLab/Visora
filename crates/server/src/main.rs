//! The server of the library on the desktop: the app starts it when the user
//! shares, and it runs on once the app is closed; it also runs alone, on a
//! machine without a screen. The command line talks to it through its socket
//! (`common::sharing::server`), as the app does.

#[cfg(any(target_os = "linux", windows))]
mod tray;

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use common::paths;
use common::sharing::key::{self, Key};
use common::sharing::server::{self, Ask, Network, Status};
use common::variant::VERSION;
use share::EndpointId;

/// What is logged without `RUST_LOG`: what the server does, and only the
/// problems of the network, whose crates tell each packet at `info`.
const LOG_FILTER: &str = "warn,server=info,visora_server=info,common=info,share=info";

/// Shares the library with the devices let in.
#[derive(Debug, Parser)]
#[command(name = "visora-server", version = VERSION)]
struct Cli {
    /// Use the files of this profile, as its app does
    #[arg(long, global = true)]
    profile: Option<paths::Profile>,
    /// Show an icon in the tray while it runs
    #[arg(long)]
    tray: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

/// Without one, the server runs.
#[derive(Debug, Subcommand)]
enum Command {
    /// Print the id that other devices add
    Id,
    /// List the devices that ask to come in
    Pending,
    /// Let a device in, now and next time
    Accept { id: EndpointId },
    /// Refuse a device that asks
    Refuse { id: EndpointId },
    /// Let a device out: it will have to ask again
    Forget { id: EndpointId },
    /// Stop sharing
    Stop,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(LOG_FILTER)).init();
    engine::follow_log();
    // Before anything reads the disk.
    if let Some(profile) = cli.profile {
        paths::use_profile(profile);
    }
    let result = match cli.command {
        None => ::server::run(
            device_name(),
            indicator(cli.tray),
            Box::new(::server::awake::System::new()),
        ),
        Some(command) => order(command),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Carries out `command`, through the server that runs if it needs one.
fn order(command: Command) -> anyhow::Result<()> {
    let ask = match command {
        // Known without the server: from its key.
        Command::Id => {
            println!("{}", key::load(Key::Server)?.public());
            return Ok(());
        }
        Command::Pending => Ask::Status,
        Command::Accept { id } => Ask::Accept(id),
        Command::Refuse { id } => Ask::Refuse(id),
        Command::Forget { id } => Ask::Forget(id),
        Command::Stop => Ask::Stop,
    };
    let status = server::ask(&ask)?;
    if ask == Ask::Status {
        print_pending(&status);
    }
    Ok(())
}

/// The icon in the tray, if asked.
#[cfg(any(target_os = "linux", windows))]
fn indicator(tray: bool) -> Option<::server::Indicator> {
    tray.then(|| {
        let (tray, asks) = tray::Tray::start();
        ::server::Indicator {
            show: Box::new(tray),
            asks,
        }
    })
}

#[cfg(not(any(target_os = "linux", windows)))]
fn indicator(tray: bool) -> Option<::server::Indicator> {
    if tray {
        log::warn!("the icon in the tray is only shown under Linux and Windows");
    }
    None
}

/// What this device calls itself, for the others.
fn device_name() -> String {
    common::sharing::device_name(common::sharing::machine_name())
}

fn print_pending(status: &Status) {
    if let Network::Failed(error) = &status.network {
        eprintln!("the network could not start: {error}");
    }
    if status.asking.is_empty() {
        eprintln!("no device asks to come in");
    }
    for device in &status.asking {
        println!("{}\t{}", device.id, device.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_without_a_command_and_takes_an_id_after_one() {
        let cli = Cli::try_parse_from(["visora-server", "--profile", "b", "--tray"]).unwrap();
        assert!(cli.command.is_none() && cli.tray);
        let id = share::SecretKey::generate().public();
        let cli = Cli::try_parse_from(["visora-server", "accept", &id.to_string()]).unwrap();
        assert!(matches!(cli.command, Some(Command::Accept { id: accepted }) if accepted == id));
        assert!(Cli::try_parse_from(["visora-server", "accept", "not an id"]).is_err());
    }
}
