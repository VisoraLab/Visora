//! The panel beside the video: what plays next, and the places to go to in
//! the media.

mod bookmarks;
mod queue;
mod series;
mod view;

pub use bookmarks::Bookmarks;
pub use queue::{Opened, Queue};
pub use series::{among, is_series, siblings};
pub use view::{Lists, ListsEvent, PANEL_WIDTH};
