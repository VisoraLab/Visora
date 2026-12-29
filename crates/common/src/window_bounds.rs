//! Where a window was closed, to open it there again.

use serde::{Deserialize, Serialize};

/// The bounds of a window, in pixels of the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}
