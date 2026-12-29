//! The library shared with other devices (see `ui::sharing`), and the window
//! of the desktop that shares it.

mod window;

pub use ui::sharing::*;
pub use window::ServerWindow;
