//! The system's dialog to choose what to open.

use std::path::PathBuf;

use gpui::{App, PathPromptOptions, SharedString};
use log::error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    File,
    Folder,
}

/// Lets the user choose a path. `Ok(None)` if they cancel, or a message to
/// show if there is no dialog.
pub fn ask(
    wanted: Wanted,
    cx: &App,
) -> impl Future<Output = Result<Option<PathBuf>, SharedString>> + use<> {
    let choice = cx.prompt_for_paths(PathPromptOptions {
        files: wanted == Wanted::File,
        directories: wanted == Wanted::Folder,
        multiple: false,
        prompt: Some("Open".into()),
    });
    async move {
        match choice.await {
            Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
            Ok(Err(e)) => {
                error!("no file dialog: {e:#}");
                Err("Cannot show the file dialog".into())
            }
            Err(_) => Ok(None),
        }
    }
}
