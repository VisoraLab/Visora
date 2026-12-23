//! The folders of the user, and what they hold.

mod folders;
pub mod listing;
mod selection;
mod thumbnails;
mod view;

pub use folders::{Folders, absolute};
pub use listing::{media_in, natural};
pub use view::{Display, Library, LibraryEvent, Place};

use std::path::Path;
use std::sync::Arc;

use gpui::{RenderImage, SharedString};

use crate::paths;

/// The picture of a media, as the library shows it. `None` if there is none.
/// Blocks.
pub fn thumbnail(media: &Path) -> Option<Arc<RenderImage>> {
    thumbnails::load(media, &paths::cache().join("thumbnails"))
}

/// The name to show for a folder or a file.
pub fn name(path: &Path) -> SharedString {
    let name = path.file_name().unwrap_or(path.as_os_str()); // `/` has none
    name.to_string_lossy().into_owned().into()
}
