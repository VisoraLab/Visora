//! The folders of the user, and what they hold.

mod address;
pub mod card;
mod folders;
pub mod listing;
pub mod selection;
pub mod source;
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

use gpui::{App, AppContext as _, Context, Entity, RenderImage, SharedString, Task};

use crate::paths;
use crate::sharing::Sharing;

/// The picture of a media of this machine, as the library shows it. `None` if
/// there is none. Blocks.
pub fn thumbnail(media: &Path) -> Option<Arc<RenderImage>> {
    thumbnails::image(&thumbnail_jpeg(media)?)
}

/// That picture as a JPEG, as the server sends it. Blocks.
pub fn thumbnail_jpeg(media: &Path) -> Option<Vec<u8>> {
    thumbnails::jpeg(media, &paths::cache().join("thumbnails"))
}

/// The picture of a media, made here, or by the device that shares it. Without
/// `sharing`, only those of this machine have one.
pub fn picture(
    media: Address,
    sharing: Option<&Entity<Sharing>>,
    cx: &mut App,
) -> Task<Option<Arc<RenderImage>>> {
    match media {
        Address::Local(path) => cx.background_spawn(async move { thumbnail(&path) }),
        Address::Remote(media) => {
            let Some(sharing) = sharing else {
                return Task::ready(None);
            };
            let peer = sharing.update(cx, |sharing, cx| sharing.peer(media.server, cx));
            cx.background_spawn(async move {
                let peer = peer.recv().await.ok()?.ok()?;
                let jpeg = (peer.thumbnail(media.root.id, media.path).await).ok()??;
                thumbnails::image(&jpeg)
            })
        }
        Address::Device(_) => Task::ready(None),
    }
}

/// The name to show for a folder or a file.
pub fn name(path: &Path) -> SharedString {
    let name = path.file_name().unwrap_or(path.as_os_str()); // `/` has none
    name.to_string_lossy().into_owned().into()
}

/// Makes the pictures that `thumbnails` wants, a few at a time, and redraws the view
/// as each one arrives. To be called again once it wants others. `sharing`
/// gives those of other devices, as for [`picture`].
pub fn make_thumbnails<V: 'static>(
    view: &mut V,
    thumbnails: fn(&mut V) -> &mut Thumbnails,
    sharing: Option<&Entity<Sharing>>,
    cx: &mut Context<V>,
) {
    while let Some(media) = thumbnails(view).start() {
        let image = picture(media.clone(), sharing, cx);
        let sharing = sharing.cloned();
        cx.spawn(async move |view, cx| {
            let image = image.await;
            let _ = view.update(cx, |view, cx| {
                for old in thumbnails(view).finish(media, image) {
                    cx.drop_image(old, None);
                }
                make_thumbnails(view, thumbnails, sharing.as_ref(), cx);
                cx.notify();
            });
        })
        .detach();
    }
}
