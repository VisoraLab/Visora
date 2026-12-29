//! The regional forms of a language, such as the French of Canada, and how
//! well a track suits the user.

use crate::language::Language;

/// A regional form of a language that the application knows.
struct KnownVariant {
    /// Code of the language, of two letters.
    language: &'static str,
    /// Upper case: its own one first, as in `pt-BR`, then those of the
    /// countries or scripts where it is used.
    subtags: &'static [&'static str],
    /// Lower case words of a title that name it.
    words: &'static [&'static str],
}

const fn variant(
    language: &'static str,
    subtags: &'static [&'static str],
    words: &'static [&'static str],
) -> KnownVariant {
    KnownVariant {
        language,
        subtags,
        words,
    }
}

/// Those that tracks are often told apart by. Another subtag is still compared
/// as it is: `de-AT` is not `de-CH`.
const VARIANTS: [KnownVariant; 10] = [
    variant(
        "fr",
        &["CA"],
        &[
            "canada",
            "canadien",
            "canadienne",
            "canadian",
            "québec",
            "quebec",
            "québécois",
            "quebecois",
            "vfq",
            "qc",
        ],
    ),
    variant("fr", &["FR"], &["vff", "france"]),
    variant(
        "pt",
        &["BR"],
        &[
            "brazil",
            "brazilian",
            "brasil",
            "brasileiro",
            "brésil",
            "pt-br",
        ],
    ),
    variant("pt", &["PT"], &["portugal", "europeu", "european"]),
    variant(
        "es",
        &[
            "419", "MX", "AR", "CO", "CL", "PE", "VE", "EC", "GT", "CU", "BO", "DO", "HN", "PY",
            "SV", "NI", "CR", "PA", "UY", "PR", "US",
        ],
        &[
            "latino",
            "latin",
            "latinoamericano",
            "latinoamérica",
            "latam",
            "mexico",
            "méxico",
            "mexicano",
        ],
    ),
    variant(
        "es",
        &["ES"],
        &[
            "castellano",
            "castilian",
            "españa",
            "spain",
            "europeo",
            "european",
        ],
    ),
    variant(
        "zh",
        &["HANS", "CN", "SG"],
        &["simplified", "简体", "简体中文", "简中", "chs", "gb"],
    ),
    variant(
        "zh",
        &["HANT", "TW", "HK", "MO"],
        &["traditional", "繁體", "繁體中文", "繁中", "cht", "big5"],
    ),
    variant("en", &["GB", "UK", "IE"], &["british", "uk"]),
    variant("en", &["US"], &["american", "us"]),
];

/// Which form of a language a track is in, or the user speaks, such as the
/// French of Canada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Variant {
    /// One of [`VARIANTS`].
    Known(usize),
    /// A country or a script that the table does not know.
    Other {
        language: Language,
        /// Upper case, such as `AT`.
        subtag: String,
    },
}

/// How well a track suits the user, the best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Closeness {
    /// The form of the language the user speaks.
    Same,
    /// Nothing tells: the track or the user has none.
    Unknown,
    /// Another one, only for want of better.
    Other,
}

impl Variant {
    /// From the tag of a track or of the system: `pt-BR`, `es_419.UTF-8` or
    /// `zh-Hant-TW`. `None` if it only names the language.
    pub fn of_tag(tag: &str) -> Option<Self> {
        let tag = tag.split(['.', '@']).next()?; // the encoding of the system
        let language = Language::from_tag(tag)?;
        let subtags = tag.split(['-', '_']).skip(1).map(str::to_ascii_uppercase);
        let subtags: Vec<_> = subtags.filter(|subtag| is_subtag(subtag)).collect();
        let known = (subtags.iter()).find_map(|subtag| {
            Self::known(language).find(|(_, variant)| variant.subtags.contains(&subtag.as_str()))
        });
        match known {
            Some((index, _)) => Some(Self::Known(index)),
            None => (subtags.into_iter().next()).map(|subtag| Self::Other { language, subtag }),
        }
    }

    /// From the title of a track, or the name of a file, in `language`:
    /// "Português (Brasil)", or `movie.pt-BR.srt`.
    pub fn of_title(title: &str, language: Language) -> Option<Self> {
        let title = title.to_lowercase();
        let words: Vec<_> = title.split(|c: char| !c.is_alphanumeric()).collect();
        let named = |variant: &KnownVariant| {
            let own = variant.subtags[0].to_lowercase();
            (words.iter()).any(|word| variant.words.contains(word) || *word == own)
        };
        let known = Self::known(language).find(|(_, variant)| named(variant));
        known.map(|(index, _)| Self::Known(index))
    }

    /// The form of `language` the user speaks, from the first tag of the
    /// system in that language: `pt_BR` in `LANGUAGE=fr:pt_BR`.
    pub fn of_system(language: Language) -> Option<Self> {
        let tag =
            sys_locale::get_locales().find(|tag| Language::from_tag(tag) == Some(language))?;
        Self::of_tag(&tag)
    }

    pub fn language(&self) -> Option<Language> {
        match self {
            Self::Known(index) => Language::from_code(VARIANTS[*index].language),
            Self::Other { language, .. } => Some(*language),
        }
    }

    /// How well `track`, a variant of the language, suits a user who speaks
    /// `wanted`.
    pub fn closeness(track: Option<&Self>, wanted: Option<&Self>) -> Closeness {
        match (track, wanted) {
            (Some(track), Some(wanted)) if track == wanted => Closeness::Same,
            (Some(_), Some(_)) => Closeness::Other,
            (None, _) | (_, None) => Closeness::Unknown,
        }
    }

    fn known(language: Language) -> impl Iterator<Item = (usize, &'static KnownVariant)> {
        let of_language = move |(_, variant): &(usize, &KnownVariant)| {
            Language::from_code(variant.language) == Some(language)
        };
        VARIANTS.iter().enumerate().filter(of_language)
    }
}

/// A country (`BR`), a region (`419`) or a script (`HANT`), upper case.
fn is_subtag(subtag: &str) -> bool {
    match subtag.len() {
        2 | 4 => subtag.chars().all(|c| c.is_ascii_alphabetic()),
        3 => subtag.chars().all(|c| c.is_ascii_digit()),
        _ => false,
    }
}

/// The variant of `language` the user speaks, if the system tells it.
pub fn of_user(language: Language) -> Option<Variant> {
    Variant::of_system(language).filter(|variant| variant.language() == Some(language))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A track in another form of the language than the user's is only for want
    /// of better, however each one tells it.
    #[test]
    fn closeness_of_variants() {
        use Closeness::*;
        let cases = [
            // The track, by its tag or its title, and the system.
            ("fr-CA", "", "fr_FR.UTF-8", Other),
            ("fre", "VFQ", "fr_FR.UTF-8", Other),
            ("fre", "Canadien", "fr_CA.UTF-8", Same),
            ("fre", "VFF", "fr_FR.UTF-8", Same),
            ("fre", "", "fr_FR.UTF-8", Unknown),
            ("fre", "Complets", "fr_FR", Unknown),
            ("fr-CA", "", "fr", Unknown),
            ("es-419", "", "es_AR", Same),
            ("spa", "Latino", "es_MX", Same),
            ("spa", "Castellano", "es_AR", Other),
            ("pt-BR", "", "pt_PT", Other),
            ("por", "Português (Brasil)", "pt_BR", Same),
            ("zh-Hant", "", "zh_TW", Same),
            ("chi", "简体中文", "zh_TW", Other),
            ("de-AT", "", "de_CH", Other),
            ("de-AT", "", "de_AT", Same),
            // Not French words in a title.
            ("eng", "Canadian", "fr_CA", Unknown),
        ];
        for (tag, title, system, expected) in cases {
            let language = Language::from_tag(tag).unwrap();
            let track = Variant::of_tag(tag).or_else(|| Variant::of_title(title, language));
            let user = Variant::of_tag(system).filter(|user| user.language() == Some(language));
            let closeness = Variant::closeness(track.as_ref(), user.as_ref());
            assert_eq!(closeness, expected, "{tag} {title:?} for {system}");
        }
    }
}
