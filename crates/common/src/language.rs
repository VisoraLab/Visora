//! The languages of the tracks.

use std::path::Path;

use serde::{Deserialize, Serialize};

struct Known {
    name: &'static str,
    /// ISO 639: that of two letters first, then those of three.
    codes: &'static [&'static str],
}

const fn known(name: &'static str, codes: &'static [&'static str]) -> Known {
    Known { name, codes }
}

/// By name.
const KNOWN: [Known; 28] = [
    known("Arabic", &["ar", "ara"]),
    known("Chinese", &["zh", "chi", "zho"]),
    known("Czech", &["cs", "cze", "ces"]),
    known("Danish", &["da", "dan"]),
    known("Dutch", &["nl", "dut", "nld"]),
    known("English", &["en", "eng"]),
    known("Finnish", &["fi", "fin"]),
    known("French", &["fr", "fre", "fra"]),
    known("German", &["de", "ger", "deu"]),
    known("Greek", &["el", "gre", "ell"]),
    known("Hebrew", &["he", "heb"]),
    known("Hindi", &["hi", "hin"]),
    known("Hungarian", &["hu", "hun"]),
    known("Indonesian", &["id", "ind"]),
    known("Italian", &["it", "ita"]),
    known("Japanese", &["ja", "jpn"]),
    known("Korean", &["ko", "kor"]),
    known("Norwegian", &["no", "nor", "nob"]),
    known("Polish", &["pl", "pol"]),
    known("Portuguese", &["pt", "por"]),
    known("Romanian", &["ro", "rum", "ron"]),
    known("Russian", &["ru", "rus"]),
    known("Spanish", &["es", "spa"]),
    known("Swedish", &["sv", "swe"]),
    known("Thai", &["th", "tha"]),
    known("Turkish", &["tr", "tur"]),
    known("Ukrainian", &["uk", "ukr"]),
    known("Vietnamese", &["vi", "vie"]),
];

/// A language that the application knows. Written as its code of two letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Language(usize);

impl Language {
    /// That of the user, as the system tells it. `None` if it is not known.
    pub fn of_system() -> Option<Self> {
        Self::preferred().into_iter().next()
    }

    /// Those the user reads, the preferred first, as the system lists them:
    /// `LANGUAGE=fr:en` on Linux, the list of the settings elsewhere.
    pub fn preferred() -> Vec<Self> {
        let mut languages = Vec::new();
        for language in sys_locale::get_locales().filter_map(|tag| Self::from_tag(&tag)) {
            if !languages.contains(&language) {
                languages.push(language);
            }
        }
        languages
    }

    pub fn all() -> impl Iterator<Item = Self> {
        (0..KNOWN.len()).map(Self)
    }

    /// As files name it. The interface has its own names.
    pub fn english_name(self) -> &'static str {
        KNOWN[self.0].name
    }

    /// Its ISO 639 code of two letters.
    pub fn code(self) -> &'static str {
        KNOWN[self.0].codes[0]
    }

    /// From an ISO 639 code.
    pub fn from_code(code: &str) -> Option<Self> {
        let has = |known: &Known| known.codes.iter().any(|c| c.eq_ignore_ascii_case(code));
        KNOWN.iter().position(has).map(Self)
    }

    /// From the tag of a track, which can also tell the country: `pt-BR`.
    pub fn from_tag(tag: &str) -> Option<Self> {
        Self::from_code(tag.split(['-', '_']).next()?)
    }

    /// From the name of a subtitle file of `media`, such as `movie.fr.srt` or
    /// `2_English.srt`.
    pub fn of_file(file: &Path, media: &Path) -> Option<Self> {
        let name = file.file_stem()?.to_str()?;
        let media = media.file_stem()?.to_string_lossy();
        let (rest, is_named_like_it) = match name.strip_prefix(&*media) {
            Some(rest) => (rest, true),
            None => (name, false),
        };
        let mut words = rest.split(|c: char| !c.is_alphanumeric());
        words.find_map(|word| {
            // "it" or "no" can also be words of a title.
            let code = (is_named_like_it || word == name).then(|| Self::from_code(word));
            code.flatten().or_else(|| {
                let is_name = |known: &Known| known.name.eq_ignore_ascii_case(word);
                KNOWN.iter().position(is_name).map(Self)
            })
        })
    }
}

impl TryFrom<String> for Language {
    type Error = String;

    fn try_from(code: String) -> Result<Self, String> {
        Self::from_code(&code).ok_or_else(|| format!("unknown language {code:?}"))
    }
}

impl From<Language> for String {
    fn from(language: Language) -> Self {
        language.code().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_of_a_file() {
        let media = Path::new("/videos/Make.It.mkv");
        let of = |name| Language::of_file(Path::new(name), media).map(Language::english_name);
        assert_eq!(of("Make.It.srt"), None, "part of the title");
        assert_eq!(of("Make.It.fr.srt"), Some("French"));
        assert_eq!(of("Make.It.forced.pt-BR.srt"), Some("Portuguese"));
        assert_eq!(of("2_English.srt"), Some("English"));
        assert_eq!(of("en.srt"), Some("English"));
        assert_eq!(of("no.idea.srt"), None);
    }
}
