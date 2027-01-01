//! The system's dialog to choose what to open.

use std::path::PathBuf;

use gpui::{App, PathPromptOptions, SharedString};
use i18n::tr;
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
    let choice = prompt(wanted, false, cx);
    async move { Ok(choice.await?.into_iter().next()) }
}

/// Lets the user choose one or more files. None if they cancel.
pub fn ask_files(cx: &App) -> impl Future<Output = Result<Vec<PathBuf>, SharedString>> + use<> {
    prompt(Wanted::File, true, cx)
}

fn prompt(
    wanted: Wanted,
    multiple: bool,
    cx: &App,
) -> impl Future<Output = Result<Vec<PathBuf>, SharedString>> + use<> {
    let choice = cx.prompt_for_paths(PathPromptOptions {
        files: wanted == Wanted::File,
        directories: wanted == Wanted::Folder,
        multiple,
        prompt: Some(tr!("open").into()),
    });
    async move {
        match choice.await {
            Ok(Ok(paths)) => Ok(paths.unwrap_or_default()),
            Ok(Err(e)) => {
                error!("no file dialog: {e:#}");
                Err(tr!("open-dialog-failed").into())
            }
            Err(_) => Ok(Vec::new()),
        }
    }
}
