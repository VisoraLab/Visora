//! Subtitles found on OpenSubtitles.com, for the media being played.
//!
//! Nothing is sent before the user asks: the search tells OpenSubtitles the
//! name of the file and its hash.

pub mod account;
mod guess;
pub mod request_form;
mod rows;
pub mod sign_in;

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;

use engine::subtitles::is_subtitle_file;
use gpui::{
    Context, Div, InteractiveElement as _, ParentElement as _, SharedString, Styled as _, Task,
    Window, div, px, rgb,
};
use log::warn;
use opensubtitles::{Client, Downloaded, FileId, Found, MovieHash, Query};

use crate::controls::button;
use crate::icons::icon;
use crate::language::Language;
use crate::menu::Item;
use crate::shell::Command;

pub use guess::Guess;
pub use rows::{Known, Rows};

/// Holds the key of the API, which OpenSubtitles requires for everything.
/// Read when the application is compiled (the CI gives it from a secret), and
/// again when it starts, to use another one.
const KEY_VARIABLE: &str = "VISORA_OPENSUBTITLES_KEY";
/// The key given when the application was compiled, if any.
const BUILT_KEY: Option<&str> = option_env!("VISORA_OPENSUBTITLES_KEY");
/// How many files of the same name can be beside the media.
const MAX_NAMES: usize = 10;

/// The search for the current media: what to ask, and what came of it.
pub struct Online {
    pub request: Request,
    /// `None` before the first search.
    pub answer: Option<Answer>,
    /// The file being downloaded, while it is.
    pub downloading: Option<FileId>,
    /// Why the last download failed.
    pub failure: Option<SharedString>,
    pub searching: Option<Task<()>>,
    pub download: Option<Task<()>>,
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

/// What OpenSubtitles answered.
#[derive(Clone)]
pub enum Answer {
    /// Nothing yet.
    Pending,
    Found(Rc<[Found]>),
    Failed(SharedString),
}

impl Online {
    pub fn new(request: Request) -> Self {
        Self {
            request,
            answer: None,
            downloading: None,
            failure: None,
            searching: None,
            download: None,
        }
    }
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
    pub fn text(&self, field: RequestField) -> SharedString {
        let number = |n: Option<u32>| n.map(|n| n.to_string()).unwrap_or_default();
        match field {
            RequestField::Title => self.title.clone(),
            RequestField::Season => number(self.season),
            RequestField::Episode => number(self.episode),
        }
        .into()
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

/// The subtitles that fit `request`, for `media`, in `languages` (any if
/// empty). Blocks.
pub fn search(
    media: &Path,
    request: &Request,
    languages: &[Language],
) -> Result<Vec<Found>, SharedString> {
    let Request {
        title,
        season,
        episode,
        by_hash,
    } = request;
    let hash = match by_hash {
        true => MovieHash::of(media)
            .inspect_err(|e| warn!("cannot hash {}: {e}", media.display()))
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
    let mut found = client()?.search(&query).map_err(|e| e.to_string())?;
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
) -> Result<(PathBuf, Option<u32>), SharedString> {
    if let Some(known) = known.filter(|known| known.is_file()) {
        return Ok((known, None));
    }
    let client = client()?;
    let session = account::session(false)?;
    let downloaded = match client.download(file, session.as_ref()) {
        Err(opensubtitles::Error::SessionExpired) => {
            client.download(file, account::session(true)?.as_ref())
        }
        downloaded => downloaded,
    };
    let downloaded = downloaded.map_err(|e| match (e, &session) {
        (
            e @ (opensubtitles::Error::Quota { .. } | opensubtitles::Error::AccountRequired),
            None,
        ) => format!("{e} ({})", account::LIMITS).into(),
        (e, _) => SharedString::from(e.to_string()),
    })?;
    let cache = crate::paths::cache()
        .join("subtitles")
        .join(file.to_string());
    let path = save(&downloaded, language, media, &cache)
        .map_err(|e| format!("cannot write the subtitles: {e}"))?;
    // As the tracks are known, to tell whether it is one of them.
    Ok((crate::library::absolute(&path), downloaded.remaining))
}

/// The card of a popup, with its title and a button that calls `close`.
fn popup<V: 'static>(
    title: &'static str,
    cx: &mut Context<V>,
    close: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Div {
    let close = button("popup-close", icon!("close"), cx, close);
    div()
        .w(px(360.0))
        .p_5()
        .flex()
        .flex_col()
        .gap_3()
        .rounded(px(12.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .text_sm()
        .occlude()
        .child(
            div()
                .flex()
                .items_center()
                .child(div().flex_1().text_lg().child(title))
                .child(close),
        )
}

/// The languages to search in, for a menu where several can be chosen.
pub fn language_items(chosen: &[Language]) -> Vec<Item> {
    (Language::all())
        .map(|language| {
            let rank = chosen.iter().position(|known| *known == language);
            let command = Command::ToggleSearchLanguage(language);
            Item::ranked(language.name(), command, rank.map(|rank| rank + 1))
        })
        .collect()
}

/// The languages to search in, as a menu shows them.
pub fn languages_name(chosen: &[Language]) -> SharedString {
    match chosen.is_empty() {
        true => "Any".into(),
        false => {
            let names: Vec<_> = chosen.iter().map(|language| language.name()).collect();
            names.join(", ").into()
        }
    }
}

/// The name of the language of a result, from its code.
pub fn language_name(code: Option<&str>) -> SharedString {
    match code {
        Some(code) => match Language::from_tag(code) {
            Some(language) => language.name().into(),
            None => code.to_owned().into(),
        },
        None => "Unknown Language".into(),
    }
}

/// `Err` with what to tell the user if there is no key.
fn client() -> Result<&'static Client, SharedString> {
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    let client = CLIENT.get_or_init(|| {
        let started = std::env::var(KEY_VARIABLE).ok();
        let key = pick_key(started.as_deref(), BUILT_KEY)?;
        let application = format!("{} v{}", crate::NAME, crate::VERSION);
        Some(Client::new(key, &application))
    });
    let missing = || format!("This build has no OpenSubtitles API key: set {KEY_VARIABLE}").into();
    client.as_ref().ok_or_else(missing)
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

/// Beside `media`, named like it with the language, as `movie.fr.srt`, so that
/// it is found again with it. In `cache` if that folder cannot be written.
/// Never replaces a file, but keeps one that is the same.
fn save(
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
    let folder = media.parent().unwrap_or(Path::new("."));
    for n in 1..=MAX_NAMES {
        let path = folder.join(name(n));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(&downloaded.bytes)?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if fs::read(&path).is_ok_and(|bytes| bytes == downloaded.bytes) {
                    return Ok(path);
                }
            }
            Err(e) => {
                warn!("cannot write beside {}: {e}", media.display());
                break;
            }
        }
    }
    fs::create_dir_all(cache)?;
    let path = cache.join(name(1));
    fs::write(&path, &downloaded.bytes)?;
    Ok(path)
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
            Path::new("Film.pt-BR.srt")
        );
        assert_eq!(
            save("a", "x.srt", Some("pt-BR")),
            Path::new("Film.pt-BR.srt"),
            "the same"
        );
        assert_eq!(
            save("b", "x.srt", Some("pt-BR")),
            Path::new("Film.pt-BR.2.srt")
        );
        assert_eq!(save("c", "x.ass", None), Path::new("Film.ass"));
        assert_eq!(save("d", "x.zip", Some("../fr")), Path::new("Film.fr.srt"));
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
        assert_eq!(saved.unwrap(), cache.join("Film.fr.srt"));
    }
}
