//! Replaces the app by an update downloaded, with the installer of the system.

use std::path::Path;
use std::process::{self, Command};

use anyhow::Context as _;

/// Starts `installer` (packaging/windows/visora.iss), which waits for this process to
/// end, replaces the app and opens it again: the app must then quit. Blocks for as
/// long as an antivirus looks at the file.
pub fn start(installer: &Path) -> anyhow::Result<()> {
    Command::new(installer)
        // Only its progress is shown, without questions.
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/NOCANCEL"])
        .arg("/UPDATE=1")
        .arg(format!("/WAITFOR={}", process::id()))
        .spawn()
        .with_context(|| format!("cannot start {}", installer.display()))?;
    Ok(())
}
