//! Moves files to the trash of the system.

use std::path::Path;

/// Moves `path` to the trash, where the file manager shows it. In a sandbox
/// (Flatpak, Snap), this goes through the trash portal: the `trash` crate
/// would fill a trash of the sandbox that nothing shows. Blocks on the disk:
/// run it off the interface thread.
pub async fn move_to_trash(path: &Path) -> anyhow::Result<()> {
    #[cfg(target_os = "linux")]
    if ashpd::is_sandboxed() {
        let file = std::fs::File::open(path)?;
        ashpd::desktop::trash::trash_file(&file).await?;
        return Ok(());
    }
    ::trash::delete(path)?;
    Ok(())
}
