//! Subtitles in files of their own, such as `movie.srt`.

use std::borrow::Cow;
use std::fs::File;
use std::io::{Cursor, Read as _};
use std::path::{Path, PathBuf};

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{Encoding, UTF_8};
use ffmpeg_next::{self as ffmpeg, Packet, format::context::StreamIo, media};
use log::{debug, warn};

use super::decode::TextDecoder;
use super::{Cues, Origin};
use crate::media::{MediaKind, has_extension};
use crate::{Error, Result};

const EXTENSIONS: [&str; 4] = ["srt", "ass", "ssa", "vtt"];
/// Usual names of the folders that hold the subtitles of a video.
const FOLDERS: [&str; 4] = ["sub", "subs", "subtitle", "subtitles"];
/// The largest file to read: far more than any real one.
const MAX_BYTES: u64 = 32 * 1024 * 1024;

/// A subtitle file, fully read.
#[derive(Debug)]
pub struct SubtitleFile {
    /// [`Origin::File`] or [`Origin::Given`].
    pub(super) origin: Origin,
    pub(super) cues: Cues,
}

impl SubtitleFile {
    /// Where it was read from: [`Origin::File`] or [`Origin::Given`].
    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// Reads subtitles that the front-end got from elsewhere, such as another
    /// device, known by their `name`, whose extension says their format: to be
    /// called away from the UI thread.
    pub fn read(name: String, bytes: &[u8]) -> Result<Self> {
        ffmpeg::init().map_err(Error::Init)?;
        let cues = parse(bytes, &name, Path::new(&name))?;
        Ok(Self {
            origin: Origin::Given(name),
            cues,
        })
    }

    /// Reads the whole file: to be called away from the UI thread.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        ffmpeg::init().map_err(Error::Init)?;
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
            .map_err(|source| Error::ReadSubtitles {
                path: path.to_owned(),
                source,
            })?;
        let name = path.file_name().unwrap_or(path.as_os_str());
        let cues = parse(&bytes, &name.to_string_lossy(), path)?;
        Ok(Self {
            origin: Origin::File(path.to_owned()),
            cues,
        })
    }
}

/// The cues of a whole file, named `name`, at `path` for the errors.
fn parse(bytes: &[u8], name: &str, path: &Path) -> Result<Cues> {
    let not_subtitles = || Error::NotSubtitles(path.to_owned());
    if bytes.len() as u64 > MAX_BYTES {
        return Err(not_subtitles());
    }
    let cues = read(bytes, name).map_err(|e| {
        warn!("cannot read {name} as subtitles: {e}");
        not_subtitles()
    })?;
    if cues.0.is_empty() {
        return Err(not_subtitles());
    }
    Ok(cues)
}

fn read(bytes: &[u8], name: &str) -> std::result::Result<Cues, ffmpeg::Error> {
    let text = to_utf8(bytes).into_owned();
    let io = StreamIo::from_read_seek(Cursor::new(text.into_bytes()))?;
    let mut input = ffmpeg::format::input_from_stream(io, Some(&name.replace('\0', "")), None)?;
    let (index, mut decoder) = {
        let stream = input
            .streams()
            .best(media::Type::Subtitle)
            .ok_or(ffmpeg::Error::StreamNotFound)?;
        (stream.index(), TextDecoder::open(&stream, 0.0)?)
    };
    let mut cues = Cues::default();
    loop {
        let mut packet = Packet::empty();
        match packet.read(&mut input) {
            Ok(()) if packet.stream() == index => {
                if let Some(cue) = decoder.decode(&packet) {
                    cues.insert(cue);
                }
            }
            Ok(()) => {}
            Err(ffmpeg::Error::Eof) => return Ok(cues),
            Err(e) => return Err(e),
        }
    }
}

/// FFmpeg only reads UTF-8, while old files use the encoding of their country,
/// without saying which: guess it from the letters.
fn to_utf8(bytes: &[u8]) -> Cow<'_, str> {
    let encoding = if Encoding::for_bom(bytes).is_some() || std::str::from_utf8(bytes).is_ok() {
        UTF_8 // `decode` obeys the mark at the start, if any
    } else {
        let mut detector = EncodingDetector::new(Iso2022JpDetection::Allow);
        detector.feed(bytes, true);
        detector.guess(None, Utf8Detection::Deny)
    };
    let (text, used, _) = encoding.decode(bytes);
    debug!("subtitles in {}", used.name());
    text
}

/// Whether the name of the file is that of subtitles.
pub fn is_subtitle_file(path: &Path) -> bool {
    has_extension(path, &EXTENSIONS)
}

/// The subtitle files that go with `media`:
///
/// - next to it and named like it, possibly with a language: `movie.fr.srt`;
/// - in a folder such as `Subs`, those named like it, those in a folder named
///   like it, and all the others if there is no other video they could be for.
pub fn beside(media: &Path) -> Vec<PathBuf> {
    let (Some(folder), Some(stem)) = (media.parent(), media.file_stem()) else {
        return Vec::new();
    };
    let folder = if folder.as_os_str().is_empty() {
        Path::new(".")
    } else {
        folder
    };
    let stem = stem.to_string_lossy();
    let is_named_like_it = |path: &PathBuf| {
        path.file_stem().is_some_and(|name| {
            let name = name.to_string_lossy();
            name.strip_prefix(&*stem)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        })
    };

    let entries = list(folder);
    let only_video = !entries.iter().any(|path| {
        MediaKind::of(path) == Some(MediaKind::Video) && path.file_name() != media.file_name()
    });
    let is_subtitles = |path: &PathBuf| is_subtitle_file(path) && path.is_file();
    let mut found: Vec<_> = (entries.iter())
        .filter(|path| is_subtitles(path) && is_named_like_it(path))
        .cloned()
        .collect();
    let folders = entries.iter().filter(|path| {
        let name = path.file_name().unwrap_or_default();
        FOLDERS.iter().any(|known| name.eq_ignore_ascii_case(known)) && path.is_dir()
    });
    for folder in folders {
        for path in list(folder) {
            if is_subtitles(&path) {
                if only_video || is_named_like_it(&path) {
                    found.push(path);
                }
            } else if path.file_name().is_some_and(|name| *name == *stem) && path.is_dir() {
                found.extend(list(&path).into_iter().filter(is_subtitles));
            }
        }
    }
    found
}

/// The folder of `folder` in which [`beside`] looks for subtitles: the one
/// that is there, `Subs` if there is none. It may not exist yet.
pub fn subtitles_folder(folder: &Path) -> PathBuf {
    let is_known = |path: &PathBuf| {
        let name = path.file_name().unwrap_or_default();
        FOLDERS.iter().any(|known| name.eq_ignore_ascii_case(known)) && path.is_dir()
    };
    (list(folder).into_iter())
        .find(is_known)
        .unwrap_or_else(|| folder.join("Subs"))
}

/// What `folder` contains, by name. Nothing if it cannot be read.
fn list(folder: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = match std::fs::read_dir(folder) {
        Ok(entries) => entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .collect(),
        Err(e) => {
            debug!("cannot look for subtitles in {}: {e}", folder.display());
            Vec::new()
        }
    };
    paths.sort();
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files found for `media`, once those of `files` are created.
    fn found(files: &[&str], media: &str) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        for file in files {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            File::create(path).unwrap();
        }
        let paths = beside(&dir.path().join(media));
        let relative = paths.iter().map(|p| p.strip_prefix(dir.path()).unwrap());
        relative
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect()
    }

    #[test]
    fn a_movie_with_a_folder_of_subtitles() {
        let files = [
            "Subs/Canadian.fre.srt",
            "Subs/English.srt",
            "Subs/SDH.eng.HI.srt",
            "Subs/notes.txt",
            "Extras/Other.srt",
            "The.Movie.mp4",
            "The.Movie.srt",
            "Unrelated.srt",
            "Official site.jpg",
        ];
        let expected = [
            "The.Movie.srt",
            "Subs/Canadian.fre.srt",
            "Subs/English.srt",
            "Subs/SDH.eng.HI.srt",
        ];
        assert_eq!(found(&files, "The.Movie.mp4"), expected);
    }

    #[test]
    fn a_folder_shared_by_several_episodes() {
        let files = [
            "E1.mkv",
            "E2.mkv",
            "subtitles/E1.en.srt",
            "subtitles/E2.en.srt",
            "subtitles/E1/2_French.srt",
            "subtitles/E2/2_French.srt",
            "subtitles/Unknown.srt",
        ];
        let expected = ["subtitles/E1/2_French.srt", "subtitles/E1.en.srt"];
        assert_eq!(found(&files, "E1.mkv"), expected);
    }
}
