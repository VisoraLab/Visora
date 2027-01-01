//! The language of the interface, a setting.

use common::language::Language;
use common::settings::Settings;
use gpui::{App, Entity, SharedString};
use i18n::tr;

use crate::store::Store;

/// Shows the texts in the language of the settings, now and each time it changes.
pub fn follow(settings: &Entity<Store<Settings>>, cx: &mut App) {
    let mut shown = settings.read(cx).data().window.language;
    i18n::choose(shown.map(Language::code));
    cx.observe(settings, move |settings, cx| {
        let wanted = settings.read(cx).data().window.language;
        if wanted != shown {
            shown = wanted;
            i18n::choose(wanted.map(Language::code));
            cx.refresh_windows();
        }
    })
    .detach();
}

/// Those that can be chosen, each by its own name, after that of the system.
pub fn choices() -> Vec<(SharedString, Option<Language>)> {
    let translated = i18n::languages().into_iter().filter_map(|translation| {
        let language = Language::from_tag(&translation.tag)?;
        Some((translation.name.into(), Some(language)))
    });
    std::iter::once((tr!("language-system").into(), None))
        .chain(translated)
        .collect()
}
