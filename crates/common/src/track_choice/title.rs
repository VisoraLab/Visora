//! What the title of a track tells about it.

use engine::Label;

use super::variant::Variant;
use crate::language::Language;

/// Which form of `language` a track is in, from its tag (`fr-CA`) or its title.
pub fn variant(label: &Label, language: Language) -> Option<Variant> {
    let tag = label.language.as_deref().and_then(Variant::of_tag);
    let title = label.title.as_deref();
    tag.or_else(|| title.and_then(|title| Variant::of_title(title, language)))
}

/// Words of a title.
pub const ORIGINAL: &[&str] = &["vo", "vost", "vostfr", "original", "orig"];
pub const DUBBED: &[&str] = &["vf", "vff", "vfq", "vfi", "dub", "dubbed", "doublage"];
pub const FORCED: &[&str] = &["forced", "forcé", "forces", "forcés"];

/// Whether the title of the track has one of `words`, in any case.
pub fn has(label: &Label, words: &[&str]) -> bool {
    let title = label.title.as_deref().unwrap_or_default().to_lowercase();
    title
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| words.contains(&word))
}

/// Comments about the media, or a description of the picture: never chosen
/// for the user.
pub fn is_extra(label: &Label) -> bool {
    let title = label.title.as_deref().unwrap_or_default().to_lowercase();
    title.contains("comment") || title.contains("descri")
}
