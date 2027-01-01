//! The fonts that the subtitles can be written in.

use gpui::{App, SharedString};
use i18n::tr;

/// What the font of the application is called among the others.
pub fn default_font() -> SharedString {
    tr!("default").into()
}

/// The fonts of the system that the user can choose, sorted.
pub fn font_names(cx: &App) -> Vec<SharedString> {
    let mut names = cx.text_system().all_font_names();
    names.retain(|name| !name.starts_with('.')); // private to the system
    names.sort_by_cached_key(|name| name.to_lowercase());
    names.dedup();
    names.into_iter().map(SharedString::from).collect()
}
