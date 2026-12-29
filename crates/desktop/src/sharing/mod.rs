//! The library shared with other devices: that of others, read by `Sharing`
//! (see `ui::sharing`), and this one, shared by the server that `Server`
//! starts, and its window.

mod window;

pub use ui::sharing::*;
pub use window::ServerWindow;
