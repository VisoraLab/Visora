//! The library of the desktop, beside the video or in the whole window (see
//! `ui::library`).

mod view;

pub use ui::library::*;
pub use view::{Display, Library, LibraryEvent, Move};
