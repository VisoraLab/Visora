//! Sizes of the phone's interface, larger than the desktop's: a finger is less precise
//! than a mouse, and the screen is held further than it looks.

use gpui::{Pixels, px};

/// One rem, which sizes the text and the spacing (`text_sm`, `px_4`…): the desktop's
/// 16 px, enlarged. It also enlarges the rows shared with the desktop.
pub const REM: Pixels = px(18.0);
/// A button with only an icon, and the smallest row a finger taps.
pub const TOUCH: Pixels = px(56.0);
/// The icon of a `TOUCH` button.
pub const ICON: Pixels = px(28.0);
/// An icon beside text, in a row.
pub const ROW_ICON: Pixels = px(24.0);
/// A row of a list with a name and a value: the settings, the options.
pub const ROW: Pixels = px(64.0);
/// The bar at the top of a page, with its title.
pub const BAR: Pixels = px(64.0);
