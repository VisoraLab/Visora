//! The panel beside the video: what plays next, and the places to go to in
//! the media.

mod view;

pub use common::lists::{Bookmarks, Opened, among, siblings};
pub use view::{Lists, ListsEvent, PANEL_WIDTH};
