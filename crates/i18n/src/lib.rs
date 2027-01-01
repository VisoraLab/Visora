//! The texts of the interface, in the language of the user.
//!
//! They are in `i18n/<language>/visora.ftl`, at the root of the repository, in the format of
//! [Fluent](https://projectfluent.org). One that a language does not have is shown in English.

use std::sync::LazyLock;

use i18n_embed::fluent::FluentLanguageLoader;
use i18n_embed::{I18nAssets as _, LanguageLoader as _};
use log::warn;
use rust_embed::RustEmbed;
use unic_langid::{LanguageIdentifier, langid};

#[doc(hidden)]
pub use i18n_embed_fl;

/// The language of the texts that the others do not have.
const FALLBACK: LanguageIdentifier = langid!("en");

#[derive(RustEmbed)]
#[folder = "../../i18n/"]
struct Texts;

static LOADER: LazyLock<FluentLanguageLoader> = LazyLock::new(|| {
    let loader = FluentLanguageLoader::new("visora", FALLBACK);
    load(&loader, None);
    loader
});

/// The text of this name, as a `String`: `tr!("open-folder")`, or
/// `tr!("library-items", count = 3)` for one with arguments. A name that is not in the English
/// file does not compile. The crate that calls it needs its own `i18n.toml`.
#[macro_export]
macro_rules! tr {
    ($($args:tt)*) => {
        $crate::i18n_embed_fl::fl!($crate::loader(), $($args)*)
    };
}

/// Where [`tr!`] finds the texts: in the language of the system until [`choose`] is called.
pub fn loader() -> &'static FluentLanguageLoader {
    &LOADER
}

/// Shows the texts in this language, by its tag, or in that of the system. What is already on
/// screen has to be drawn again.
pub fn choose(language: Option<&str>) {
    load(&LOADER, language);
}

/// Whether there is an English text of this name: for the tests of those
/// that are not called one by one.
pub fn has(name: &str) -> bool {
    LOADER.has(name)
}

/// A language that has texts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Translation {
    pub tag: String,
    /// As those who speak it call it.
    pub name: String,
}

/// Every language that has texts, by order of their tags.
pub fn languages() -> Vec<Translation> {
    (tags().into_iter())
        .filter_map(|tag| {
            let language: LanguageIdentifier = tag.parse().ok()?;
            let loader = FluentLanguageLoader::new("visora", language.clone());
            (loader.load_languages(&Texts, &[language]))
                .inspect_err(|e| warn!("cannot read the texts in {tag}: {e}"))
                .ok()?;
            let name = loader.get("this-language");
            Some(Translation { tag, name })
        })
        .collect()
}

fn tags() -> Vec<String> {
    let mut tags: Vec<_> = (Texts.filenames_iter())
        .filter_map(|file| Some(file.split_once('/')?.0.to_owned()))
        .collect();
    tags.sort();
    tags.dedup();
    tags
}

fn load(loader: &FluentLanguageLoader, language: Option<&str>) {
    let tags = match language {
        Some(tag) => vec![tag.to_owned()],
        None => sys_locale::get_locales().collect(),
    };
    let asked: Vec<LanguageIdentifier> = (tags.iter()).filter_map(|tag| tag.parse().ok()).collect();
    if let Err(e) = i18n_embed::select(loader, &Texts, &asked) {
        warn!("cannot read the texts in {tags:?}: {e}");
    }
    // Invisible marks around the arguments, for texts that mix directions of writing: some fonts
    // draw them as boxes, and no language here is written from right to left.
    loader.set_use_isolating(false);
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use fluent_syntax::ast::Entry;
    use fluent_syntax::parser::parse;

    use super::*;

    /// The arguments of each text.
    fn texts(language: &str) -> BTreeMap<String, BTreeSet<String>> {
        let file = Texts::get(&format!("{language}/visora.ftl")).unwrap();
        let source = String::from_utf8(file.data.into_owned()).unwrap();
        let read = parse(source.as_str()).unwrap_or_else(|(_, e)| panic!("{language}: {e:?}"));
        let mut texts = BTreeMap::new();
        for entry in &read.body {
            let Entry::Message(message) = entry else {
                continue;
            };
            // Arguments are nowhere else than after a `$`.
            let arguments = format!("{:?}", message.value);
            let arguments = (arguments.split("VariableReference { id: Identifier { name: \""))
                .skip(1)
                .filter_map(|rest| Some(rest.split_once('"')?.0.to_owned()))
                .collect();
            let name = message.id.name.to_owned();
            assert!(
                texts.insert(name.clone(), arguments).is_none(),
                "{language}: {name} twice"
            );
        }
        texts
    }

    /// Only the English texts are checked when `tr!` is compiled.
    #[test]
    fn translations_fit_the_english_texts() {
        let english = texts("en");
        for language in tags() {
            for (name, arguments) in texts(&language) {
                let expected = (english.get(&name))
                    .unwrap_or_else(|| panic!("{language}: {name} is not in English"));
                assert!(
                    arguments.is_subset(expected),
                    "{language}: {name} has other arguments"
                );
            }
        }
    }
}
