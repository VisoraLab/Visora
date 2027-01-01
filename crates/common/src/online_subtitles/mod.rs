//! Subtitles found on OpenSubtitles.com, for the media being played.
//!
//! Nothing is sent before the user asks: the search tells OpenSubtitles the
//! name of the file and its hash.

pub mod account;
mod guess;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use engine::subtitles::is_subtitle_file;
use log::warn;
use opensubtitles::{Client, Downloaded, FileId, Found, MovieHash, Query};

use crate::language::Language;
use crate::subtitle_files;
use crate::variant::{VARIANT, VERSION};

pub use guess::Guess;

/// Holds the key of the API, which OpenSubtitles requires for everything.
/// Read when the application is compiled (the CI gives it from a secret), and
/// again when it starts, to use another one.
pub const KEY_VARIABLE: &str = "VISORA_OPENSUBTITLES_KEY";
/// The key given when the application was compiled, if any.
const BUILT_KEY: Option<&str> = option_env!("VISORA_OPENSUBTITLES_KEY");

/// Why OpenSubtitles could not be used. Its messages are for the logs: the interface has its
/// own.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot use opensubtitles without a key: {KEY_VARIABLE} is not set")]
    NoKey,
    /// The password cannot be read.
    #[error("cannot open the opensubtitles session")]
    SignInAgain,
    /// Refused to someone without an account, which would allow more downloads.
    #[error("{0}")]
    NeedsAccount(opensubtitles::Error),
    #[error(transparent)]
    Refused(#[from] opensubtitles::Error),
    #[error("cannot write the subtitles: {0}")]
    Write(#[source] io::Error),
}

/// What to ask OpenSubtitles about the media. Guessed from the name of the
/// file, then changed by the user. The languages are a setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Not asked if empty.
    pub title: String,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// Asks for subtitles made for this very file too, by the hash of the
    /// file: see [`MovieHash`].
    pub by_hash: bool,
}

/// A value of the request that the user types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestField {
    Title,
    Season,
    Episode,
}

impl Request {
    /// From the name of `media`.
    pub fn guess(media: &Path) -> Self {
        let Guess {
            title,
            season,
            episode,
        } = Guess::of(media);
        Self {
            title,
            season,
            episode,
            by_hash: true,
        }
    }

    /// What is shown in the field.
    pub fn text(&self, field: RequestField) -> String {
        let number = |n: Option<u32>| n.map(|n| n.to_string()).unwrap_or_default();
        match field {
            RequestField::Title => self.title.clone(),
            RequestField::Season => number(self.season),
            RequestField::Episode => number(self.episode),
        }
    }

    /// Takes what was typed. Ignores a number that is not one.
    pub fn set(&mut self, field: RequestField, text: &str) {
        let text = text.trim();
        let number = || match text.is_empty() {
            true => Some(None),
            false => text.parse().ok().map(Some),
        };
        match field {
            RequestField::Title => self.title = text.to_owned(),
            RequestField::Season => self.season = number().unwrap_or(self.season),
            RequestField::Episode => self.episode = number().unwrap_or(self.episode),
        }
    }
}

/// The subtitles that fit `request`, for the media that `hash` reads (see
/// [`MovieHash`]), in `languages` (any if empty). Blocks.
pub fn search(
    hash: impl FnOnce() -> io::Result<Option<MovieHash>>,
    request: &Request,
    languages: &[Language],
) -> Result<Vec<Found>, Error> {
    let Request {
        title,
        season,
        episode,
        by_hash,
    } = request;
    let hash = match by_hash {
        true => hash()
            .inspect_err(|e| warn!("cannot hash the media: {e}"))
            .ok()
            .flatten(),
        false => None,
    };
    let query = Query {
        hash,
        title: Some(title.clone()).filter(|title| !title.is_empty()),
        season: *season,
        episode: *episode,
        languages: languages
            .iter()
            .flat_map(|&language| codes(language))
            .collect(),
    };
    let mut found = client()?.search(&query)?;
    sort(&mut found, languages);
    Ok(found)
}

/// The best first: in the order of the languages the user chose, then made
/// for this very file (by hash), then by people rather than machines, then
/// the most downloaded.
fn sort(found: &mut [Found], languages: &[Language]) {
    found.sort_by_key(|found| {
        (
            rank(languages, found.language.as_deref()),
            !found.matches_file,
            found.machine_translated,
            std::cmp::Reverse(found.downloads),
        )
    });
}

/// The place of the language of a result among those the user chose, in the
/// order they chose them. Those in another language come last.
fn rank(languages: &[Language], code: Option<&str>) -> usize {
    let language = code.and_then(Language::from_tag);
    (languages.iter())
        .position(|known| Some(*known) == language)
        .unwrap_or(languages.len())
}

/// Downloads `file` and writes it where it will be found with `media`, unless
/// it is still where it was written before: `known`. Returns where it is, and
/// how many more can be downloaded today. Blocks.
pub fn download(
    file: FileId,
    language: Option<&str>,
    media: &Path,
    known: Option<PathBuf>,
) -> Result<(PathBuf, Option<u32>), Error> {
    if let Some(known) = known.filter(|known| known.is_file()) {
        return Ok((known, None));
    }
    let downloaded = fetch(file)?;
    let path =
        save(&downloaded, language, media, &subtitle_files::cache()).map_err(Error::Write)?;
    // As the tracks are known, to tell whether it is one of them.
    Ok((crate::library::absolute(&path), downloaded.remaining))
}

/// Downloads `file`, without writing it anywhere. Blocks.
pub fn fetch(file: FileId) -> Result<Downloaded, Error> {
    let client = client()?;
    let session = account::session(false)?;
    let downloaded = match client.download(file, session.as_ref()) {
        Err(opensubtitles::Error::SessionExpired) => {
            client.download(file, account::session(true)?.as_ref())
        }
        downloaded => downloaded,
    };
    downloaded.map_err(|e| match (e, &session) {
        (
            e @ (opensubtitles::Error::Quota { .. } | opensubtitles::Error::AccountRequired),
            None,
        ) => Error::NeedsAccount(e),
        (e, _) => e.into(),
    })
}

/// `Err` if there is no key.
fn client() -> Result<&'static Client, Error> {
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    let client = CLIENT.get_or_init(|| {
        let started = std::env::var(KEY_VARIABLE).ok();
        let key = pick_key(started.as_deref(), BUILT_KEY)?;
        let application = format!("{} v{VERSION}", VARIANT.name());
        Some(Client::new(key, &application))
    });
    client.as_ref().ok_or(Error::NoKey)
}

/// That given when the application starts, else that it was compiled with.
fn pick_key<'a>(started: Option<&'a str>, built: Option<&'a str>) -> Option<&'a str> {
    let given = |key: Option<&'a str>| key.map(str::trim).filter(|key| !key.is_empty());
    given(started).or(given(built))
}

/// The codes of OpenSubtitles for a language, which tells some countries apart.
fn codes(language: Language) -> Vec<&'static str> {
    match language.code() {
        "pt" => vec!["pt-pt", "pt-br"],
        "zh" => vec!["zh-cn", "zh-tw"],
        code => vec![code],
    }
}

/// Where subtitles of `media` are kept (see [`subtitle_files::write_for`]),
/// named like it with the language, as `Subs/movie.fr.srt`, so that it is found
/// again with it. Never replaces a file, but keeps one that is the same.
pub fn save(
    downloaded: &Downloaded,
    language: Option<&str>,
    media: &Path,
    cache: &Path,
) -> io::Result<PathBuf> {
    let stem = media.file_stem().unwrap_or_default().to_string_lossy();
    let extension = (downloaded.name.as_deref())
        .map(Path::new)
        .filter(|name| is_subtitle_file(name))
        .and_then(Path::extension)
        .map_or("srt".to_owned(), |extension| {
            extension.to_string_lossy().to_lowercase()
        });
    // Only what can be in the name of a file on every system.
    let language: Option<String> = language.map(|code| {
        code.chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect()
    });
    let name = |n: usize| {
        let mut name = stem.to_string();
        for part in [language.clone(), (n > 1).then(|| n.to_string())] {
            if let Some(part) = part.filter(|part| !part.is_empty()) {
                name = format!("{name}.{part}");
            }
        }
        format!("{name}.{extension}")
    };
    subtitle_files::write_for(media, cache, name, &downloaded.bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_counts_first_then_the_hash() {
        let languages = ["en", "fr"].map(|code| Language::from_tag(code).unwrap());
        let found = |file, language: &str, matches_file, machine_translated, downloads| Found {
            file: serde_json::from_str(&format!("{file}")).unwrap(),
            language: Some(language.to_owned()),
            name: String::new(),
            downloads,
            hearing_impaired: false,
            machine_translated,
            matches_file,
        };
        let mut results = vec![
            found(1, "fr", true, false, 900),
            found(2, "en", false, false, 900),
            found(3, "en", false, true, 5000),
            found(4, "en", true, false, 10),
            found(5, "de", true, false, 9000),
            found(6, "en", false, false, 1000),
        ];
        sort(&mut results, &languages);
        let files: Vec<_> = results.iter().map(|found| found.file.to_string()).collect();
        assert_eq!(files, ["4", "6", "2", "3", "1", "5"]);
    }

    #[test]
    fn results_follow_the_order_of_the_languages() {
        let languages = ["en", "fr"].map(|code| Language::from_tag(code).unwrap());
        assert_eq!(rank(&languages, Some("fr")), 1);
        assert_eq!(rank(&languages, Some("en")), 0);
        assert_eq!(rank(&languages, Some("de")), 2);
        assert_eq!(rank(&languages, None), 2);
    }

    fn downloaded(text: &str, name: &str) -> Downloaded {
        Downloaded {
            name: Some(name.to_owned()),
            bytes: text.as_bytes().to_vec(),
            remaining: None,
        }
    }

    #[test]
    fn saved_beside_without_replacing_anything() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("Film.mkv");
        let cache = dir.path().join("cache");
        let save = |text, name, language| {
            let path = save(&downloaded(text, name), language, &media, &cache).unwrap();
            path.strip_prefix(dir.path()).unwrap().to_owned()
        };
        assert_eq!(
            save("a", "x.SRT", Some("pt-BR")),
            Path::new("Subs/Film.pt-BR.srt")
        );
        assert_eq!(
            save("a", "x.srt", Some("pt-BR")),
            Path::new("Subs/Film.pt-BR.srt"),
            "the same"
        );
        assert_eq!(
            save("b", "x.srt", Some("pt-BR")),
            Path::new("Subs/Film.pt-BR.2.srt")
        );
        assert_eq!(save("c", "x.ass", None), Path::new("Subs/Film.ass"));
        assert_eq!(
            save("d", "x.zip", Some("../fr")),
            Path::new("Subs/Film.fr.srt")
        );
    }

    #[test]
    fn an_episode_is_saved_in_a_folder_named_like_it() {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("Show.S01E01.mkv");
        let cache = dir.path().join("cache");
        let path = save(&downloaded("a", "x.srt"), Some("fr"), &media, &cache).unwrap();
        let path = path.strip_prefix(dir.path()).unwrap();
        assert_eq!(path, Path::new("Subs/Show.S01E01/Show.S01E01.fr.srt"));
    }

    #[test]
    fn the_key_given_at_start_comes_first() {
        assert_eq!(pick_key(Some(" mine "), Some("built")), Some("mine"));
        assert_eq!(pick_key(Some(""), Some("built")), Some("built"), "empty");
        assert_eq!(pick_key(None, Some(" ")), None);
    }

    #[test]
    fn typed_values_of_the_request() {
        let mut request = Request::guess(Path::new("Show.S01E04.mkv"));
        request.set(RequestField::Season, " 2 ");
        request.set(RequestField::Episode, "four");
        assert_eq!(
            (request.season, request.episode),
            (Some(2), Some(4)),
            "not a number"
        );
        request.set(RequestField::Season, "");
        request.set(RequestField::Title, "  The Show ");
        assert_eq!((request.title.as_str(), request.season), ("The Show", None));
    }

    #[cfg(unix)]
    #[test]
    fn in_the_cache_when_the_folder_is_read_only() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let videos = dir.path().join("videos");
        fs::create_dir(&videos).unwrap();
        fs::set_permissions(&videos, fs::Permissions::from_mode(0o555)).unwrap();
        // Root writes there anyway, as in the Linux CI container: nothing to check.
        if fs::write(videos.join("probe"), "").is_ok() {
            return;
        }
        let cache = dir.path().join("cache");
        let saved = save(
            &downloaded("a", "x.srt"),
            Some("fr"),
            &videos.join("Film.mkv"),
            &cache,
        );
        fs::set_permissions(&videos, fs::Permissions::from_mode(0o755)).unwrap();
        let saved = saved.unwrap();
        assert!(saved.starts_with(&cache), "{}", saved.display());
        assert_eq!(saved.file_name(), Some("Film.fr.srt".as_ref()));
    }
}
