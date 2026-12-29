//! What plays next, and the places to go to in the media.

mod bookmarks;
pub mod queue;
mod series;

pub use bookmarks::Bookmarks;
pub use queue::{Opened, Queue};
pub use series::{among, is_series, siblings};
