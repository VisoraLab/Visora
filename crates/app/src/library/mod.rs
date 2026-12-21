//! The folders of the user, and what they hold.

mod folders;
mod listing;
mod selection;
mod thumbnails;
mod view;

pub use folders::{Folders, absolute};
pub use listing::{media_in, natural};
pub use view::{Display, Library, LibraryEvent, PANEL_WIDTH, Place};

use std::path::Path;

use gpui::SharedString;

/// The name to show for a folder or a file.
pub fn name(path: &Path) -> SharedString {
    let name = path.file_name().unwrap_or(path.as_os_str()); // `/` has none
    name.to_string_lossy().into_owned().into()
}
