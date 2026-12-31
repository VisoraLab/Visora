//! Starting the other program of the app: the server from the app, the app
//! from the tray of the server. It is beside this one, under the same name
//! with or without `-server` (`visora` and `visora-server`, `visora-nightly`
//! and `visora-nightly-server`), and it runs on after this one ends.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use anyhow::Context as _;
use log::warn;

use crate::paths;

/// Ends the name of the server, after that of the app.
const SERVER_SUFFIX: &str = "-server";

/// One of the programs of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    App,
    Server,
}

/// Starts `program`, on the profile of this one, with `args`. In a Flatpak,
/// through the portal, in a sandbox of its own: that of this program ends
/// with it, and would end the other too.
pub fn start(program: Program, args: &[OsString], env: &[(&str, String)]) -> anyhow::Result<()> {
    let path = path(program)?;
    let mut args = args.to_vec();
    if let Some(profile) = paths::profile() {
        args.splice(0..0, ["--profile".into(), profile.to_string().into()]);
    }
    let mut command = if Path::new("/.flatpak-info").exists() {
        let mut command = Command::new("flatpak-spawn");
        command.args(
            env.iter()
                .map(|(name, value)| format!("--env={name}={value}")),
        );
        command.arg(&path);
        command
    } else {
        let mut command = Command::new(&path);
        command.envs(env.iter().map(|(name, value)| (name, value)));
        command
    };
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    // Not stopped with this one, by Ctrl+C in a terminal.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        std::os::windows::process::CommandExt::creation_flags(
            &mut command,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
        );
    }
    let mut child =
        (command.spawn()).with_context(|| format!("cannot start {}", path.display()))?;
    // Its end is collected, not to leave a zombie while this one runs.
    let waiting = thread::Builder::new()
        .name("launched".into())
        .spawn(move || {
            let _ = child.wait();
        });
    if let Err(e) = waiting {
        warn!("cannot follow the program started: {e}");
    }
    Ok(())
}

/// Where `program` is: beside this one.
fn path(program: Program) -> anyhow::Result<PathBuf> {
    let this = env::current_exe().context("cannot find this program")?;
    let stem = (this.file_stem())
        .and_then(|stem| stem.to_str())
        .context("cannot read the name of this program")?;
    Ok(this.with_file_name(name(stem, program)))
}

/// The file of `program`, from the name of this one without extension.
fn name(this: &str, program: Program) -> String {
    let app = this.strip_suffix(SERVER_SUFFIX).unwrap_or(this);
    let stem = match program {
        Program::App => app.to_owned(),
        Program::Server => format!("{app}{SERVER_SUFFIX}"),
    };
    format!("{stem}{}", env::consts::EXE_SUFFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_program_finds_the_other_of_its_variant() {
        let exe = env::consts::EXE_SUFFIX;
        for (this, app, server) in [
            ("visora", "visora", "visora-server"),
            ("visora-server", "visora", "visora-server"),
            ("visora-nightly", "visora-nightly", "visora-nightly-server"),
            (
                "visora-nightly-server",
                "visora-nightly",
                "visora-nightly-server",
            ),
        ] {
            assert_eq!(name(this, Program::App), format!("{app}{exe}"), "{this}");
            assert_eq!(
                name(this, Program::Server),
                format!("{server}{exe}"),
                "{this}"
            );
        }
    }
}
