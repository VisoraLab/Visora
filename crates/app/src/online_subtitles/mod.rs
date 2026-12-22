//! Subtitles found on OpenSubtitles.com, for the media being played.
//!
//! Nothing is sent before the user asks: the search tells OpenSubtitles the
//! name of the file and its hash.

mod guess;
mod rows;

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::OnceLock;

use engine::subtitles::is_subtitle_file;
use gpui::{SharedString, Task};
use log::warn;
use opensubtitles::{Client, Downloaded, FileId, Found, MovieHash, Query};

use crate::language::Language;

pub use guess::Guess;
pub use rows::Rows;

/// Where to find the key of the API, until it is a setting. OpenSubtitles
/// answers nothing without one.
const KEY_VARIABLE: &str = "VISORA_OPENSUBTITLES_KEY";
/// How many files of the same name can be beside the media.
const MAX_NAMES: usize = 10;

/// The search for the current media: what to ask, and what came of it.
pub struct Online {
    pub request: Request,
    /// The request is shown, to be changed.
    pub edits: bool,
    /// `None` before the first search.
    pub answer: Option<Answer>,
    /// The file being downloaded, while it is.
    pub downloading: Option<FileId>,
    /// Why the last download failed.
    pub failure: Option<SharedString>,
    pub searching: Option<Task<()>>,
    pub download: Option<Task<()>>,
}

/// What to ask OpenSubtitles. Guessed from the name of the file, then changed
/// by the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Not asked if empty.
    pub title: String,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// Any language if empty.
    pub languages: Vec<Language>,
    /// Asks for subtitles made for this very file too: see [`MovieHash`].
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
            edits: false,
            answer: None,
            downloading: None,
            failure: None,
            searching: None,
            download: None,
        }
    }
}

impl Request {
    /// From the name of `media`, in `languages`.
    pub fn guess(media: &Path, languages: Vec<Language>) -> Self {
        let Guess {
            title,
            season,
            episode,
        } = Guess::of(media);
        Self {
            title,
            season,
            episode,
            languages,
            by_hash: true,
        }
    }

    /// Adds the language, or removes it.
    pub fn toggle(&mut self, language: Language) {
        match self.languages.iter().position(|known| *known == language) {
            Some(index) => {
                self.languages.remove(index);
            }
            None => self.languages.push(language),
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

/// The subtitles that fit `request`, for `media`. Blocks.
pub fn search(media: &Path, request: &Request) -> Result<Vec<Found>, SharedString> {
    let Request {
        title,
        season,
        episode,
        languages,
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
    client()?.search(&query).map_err(|e| e.to_string().into())
}

/// Downloads `file` and writes it where it will be found with `media`.
/// Returns where it is, and how many more can be downloaded today. Blocks.
pub fn download(
    file: FileId,
    language: Option<&str>,
    media: &Path,
) -> Result<(PathBuf, Option<u32>), SharedString> {
    let client = client()?;
    let downloaded = client.download(file).map_err(|e| e.to_string())?;
    let cache = crate::paths::cache()
        .join("subtitles")
        .join(file.to_string());
    let path = save(&downloaded, language, media, &cache)
        .map_err(|e| format!("cannot write the subtitles: {e}"))?;
    Ok((path, downloaded.remaining))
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
        let key = std::env::var(KEY_VARIABLE)
            .ok()
            .filter(|key| !key.trim().is_empty())?;
        let application = format!("{} v{}", crate::NAME, env!("CARGO_PKG_VERSION"));
        Some(Client::new(key.trim(), &application))
    });
    let missing = || format!("OpenSubtitles needs an API key: set {KEY_VARIABLE}").into();
    client.as_ref().ok_or_else(missing)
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
    fn typed_values_of_the_request() {
        let mut request = Request::guess(Path::new("Show.S01E04.mkv"), Vec::new());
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
