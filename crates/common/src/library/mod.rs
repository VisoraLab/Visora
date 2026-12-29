//! The folders of the user, what they hold, and the pictures of their media.

mod address;
mod folders;
pub mod listing;
pub mod thumbnails;

pub use address::{Address, RemotePath};
#[cfg(target_os = "android")]
pub use folders::SHARED_STORAGE;
pub use folders::{Folders, absolute};
pub use listing::{media_in, natural};

use std::path::Path;
use std::sync::Arc;

use crate::paths;

/// The picture of a media of this machine as a JPEG, as the library shows it and
/// the server sends it. `None` if there is none. Blocks.
pub fn thumbnail_jpeg(media: &Path) -> Option<Vec<u8>> {
    thumbnails::jpeg(media, &paths::cache().join("thumbnails"))
}

/// The name to show for a folder or a file.
pub fn name(path: &Path) -> Arc<str> {
    let name = path.file_name().unwrap_or(path.as_os_str()); // `/` has none
    name.to_string_lossy().into()
}
