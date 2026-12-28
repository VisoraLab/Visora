//! The folders of the user, and what they hold.

mod address;
pub mod card;
mod folders;
pub mod listing;
pub mod selection;
mod source;
mod thumbnails;
mod view;

pub use address::{Address, RemotePath};
#[cfg(target_os = "android")]
pub use folders::SHARED_STORAGE;
pub use folders::{Folders, absolute};
pub use listing::{media_in, natural};
pub use thumbnails::Thumbnails;
pub use view::{Display, Library, LibraryEvent, Move, Place};

use std::path::Path;
use std::sync::Arc;

use gpui::{AppContext as _, Context, RenderImage, SharedString};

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

/// Makes the pictures that `thumbnails` wants, a few at a time, and redraws the view
/// as each one arrives. To be called again once it wants others.
pub fn make_thumbnails<V: 'static>(
    view: &mut V,
    thumbnails: fn(&mut V) -> &mut Thumbnails,
    cx: &mut Context<V>,
) {
    while let Some(path) = thumbnails(view).start() {
        let image = cx.background_spawn({
            let path = path.clone();
            async move { thumbnail(&path) }
        });
        cx.spawn(async move |view, cx| {
            let image = image.await;
            let _ = view.update(cx, |view, cx| {
                for old in thumbnails(view).finish(path, image) {
                    cx.drop_image(old, None);
                }
                make_thumbnails(view, thumbnails, cx);
                cx.notify();
            });
        })
        .detach();
    }
}
