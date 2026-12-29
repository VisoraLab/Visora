//! Subtitle files written for a media, where they are found again with it:
//! in its folder of subtitles, or, if that cannot be written, in a folder of the
//! cache that stands for it.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use engine::subtitles as engine_subtitles;
use log::warn;

use crate::{lists, paths};

/// How many files of the same name can be in a folder.
const MAX_NAMES: usize = 10;

/// Writes `bytes` in `folder`, created if needed, under the first name that
/// `name` gives for 1, 2… that is free, or that holds these very bytes. Never
/// replaces a file.
pub fn write_new(
    folder: &Path,
    name: impl Fn(usize) -> String,
    bytes: &[u8],
) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    for n in 1..=MAX_NAMES {
        let path = folder.join(name(n));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(bytes)?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if fs::read(&path).is_ok_and(|existing| existing == bytes) {
                    return Ok(path);
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("cannot find a free name in {}", folder.display()),
    ))
}

/// Where the folders of the cache that stand for those of the videos are.
pub fn cache() -> PathBuf {
    paths::cache().join("subtitles")
}

/// The subtitle files that go with `media`: those found beside it (see
/// [`engine_subtitles::beside`]), then all those of its folder in `cache`.
/// Blocks.
pub fn found_with(media: &Path, cache: &Path) -> Vec<PathBuf> {
    let mut found = engine_subtitles::beside(media);
    let mut cached: Vec<_> = match fs::read_dir(cache_folder(media, cache)) {
        Ok(entries) => (entries.filter_map(|entry| Some(entry.ok()?.path())))
            .filter(|path| engine_subtitles::is_subtitle_file(path) && path.is_file())
            .collect(),
        Err(_) => Vec::new(), // none was written there
    };
    cached.sort();
    found.extend(cached);
    found
}

/// Writes `bytes` for `media` where they are found again with it: in its
/// folder of subtitles (see [`folder_for`]), or in its folder of `cache` if that
/// one cannot be written. `name` is as for [`write_new`]. Blocks.
pub fn write_for(
    media: &Path,
    cache: &Path,
    name: impl Fn(usize) -> String,
    bytes: &[u8],
) -> io::Result<PathBuf> {
    match write_new(&folder_for(media), &name, bytes) {
        Ok(path) => return Ok(path),
        Err(e) => warn!("cannot write subtitles beside {}: {e}", media.display()),
    }
    write_new(&cache_folder(media, cache), name, bytes)
}

/// Copies a subtitle file that the user chose for `media` where it is found
/// again with it (see [`write_for`]), under its name. Returns where the file is
/// now: `path` itself if it is already found with the media. Blocks.
pub fn keep_with(path: &Path, media: &Path, cache: &Path) -> io::Result<PathBuf> {
    let Some(name) = path.file_name() else {
        return Ok(path.to_owned());
    };
    if found_with(media, cache).iter().any(|found| found == path) {
        return Ok(path.to_owned());
    }
    let bytes = fs::read(path)?;
    keep_bytes(&name.to_string_lossy(), &bytes, media, cache)
}

/// Writes a subtitle file named `name`, read elsewhere, where it is found again
/// with `media`, as [`keep_with`] does. Returns where it was written. Blocks.
pub fn keep_bytes(name: &str, bytes: &[u8], media: &Path, cache: &Path) -> io::Result<PathBuf> {
    // Never a folder nor another kind of file, whoever gave the name.
    let name = Path::new(name)
        .file_name()
        .ok_or(io::ErrorKind::InvalidInput)?;
    if !engine_subtitles::is_subtitle_file(Path::new(name)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let stem = Path::new(name)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy();
    let extension = Path::new(name)
        .extension()
        .unwrap_or_default()
        .to_string_lossy();
    let name = |n: usize| match n {
        1 => name.to_string_lossy().into_owned(),
        n => format!("{stem}.{n}.{extension}"),
    };
    write_for(media, cache, name, bytes)
}

/// The folder of subtitles of `media`, beside it, and there a folder named
/// like it for an episode of a series. It may not exist yet.
fn folder_for(media: &Path) -> PathBuf {
    let folder = match media.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    let mut folder = engine_subtitles::subtitles_folder(folder);
    if lists::is_series(media) {
        folder.push(media.file_stem().unwrap_or_default());
    }
    folder
}

/// The folder of `cache` that stands for the folder of subtitles of `media`:
/// named like it, with a hash of its path that never changes, unlike the one of
/// the standard library, for the files to be found again after an update.
fn cache_folder(media: &Path, cache: &Path) -> PathBuf {
    // FNV-1a.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in media.as_os_str().as_encoded_bytes() {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    let stem = media.file_stem().unwrap_or_default().to_string_lossy();
    cache.join(format!("{stem}-{hash:016x}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder holding `files`, empty.
    fn folder(files: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for file in files {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::File::create(path).unwrap();
        }
        dir
    }

    /// Writes a subtitle file of this name and text in `elsewhere/` of `dir`.
    fn chosen(dir: &Path, folder: &str, name: &str, text: &str) -> PathBuf {
        let folder = dir.join("elsewhere").join(folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(name);
        fs::write(&path, text).unwrap();
        path
    }

    /// The cache of the tests, in `dir`.
    fn cache(dir: &Path) -> PathBuf {
        dir.join("cache")
    }

    fn relative(dir: &Path, path: &Path) -> String {
        let path = path.strip_prefix(dir).unwrap();
        path.to_string_lossy().replace('\\', "/")
    }

    #[test]
    fn a_film_gets_its_copy_in_the_folder_of_subtitles() {
        let dir = folder(&["Film.mkv"]);
        let media = dir.path().join("Film.mkv");
        let chosen = chosen(dir.path(), "", "English.srt", "a");
        let copy = keep_with(&chosen, &media, &cache(dir.path())).unwrap();
        assert_eq!(relative(dir.path(), &copy), "Subs/English.srt");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "a");
        assert!(engine_subtitles::beside(&media).contains(&copy));
    }

    #[test]
    fn an_episode_gets_its_copy_in_a_folder_named_like_it() {
        let dir = folder(&["Show.S01E01.mkv", "Show.S01E02.mkv"]);
        let (first, second) = (
            dir.path().join("Show.S01E01.mkv"),
            dir.path().join("Show.S01E02.mkv"),
        );
        let chosen = chosen(dir.path(), "", "English.srt", "a");
        let copy = keep_with(&chosen, &first, &cache(dir.path())).unwrap();
        assert_eq!(relative(dir.path(), &copy), "Subs/Show.S01E01/English.srt");
        assert!(engine_subtitles::beside(&first).contains(&copy));
        assert!(!engine_subtitles::beside(&second).contains(&copy));
    }

    #[test]
    fn the_folder_of_subtitles_that_is_there_is_used() {
        let dir = folder(&["Film.mkv", "subtitles/French.srt"]);
        let media = dir.path().join("Film.mkv");
        let chosen = chosen(dir.path(), "", "English.srt", "a");
        let copy = keep_with(&chosen, &media, &cache(dir.path())).unwrap();
        assert_eq!(relative(dir.path(), &copy), "subtitles/English.srt");
    }

    #[test]
    fn a_file_found_with_the_media_is_not_copied() {
        let dir = folder(&["Film.mkv", "Film.fr.srt"]);
        let media = dir.path().join("Film.mkv");
        let path = dir.path().join("Film.fr.srt");
        assert_eq!(keep_with(&path, &media, &cache(dir.path())).unwrap(), path);
        assert!(!dir.path().join("Subs").exists());
    }

    #[test]
    fn a_copy_never_replaces_another_file() {
        let dir = folder(&["Film.mkv"]);
        let media = dir.path().join("Film.mkv");
        let keep = |folder, text| {
            let chosen = chosen(dir.path(), folder, "English.srt", text);
            relative(
                dir.path(),
                &keep_with(&chosen, &media, &cache(dir.path())).unwrap(),
            )
        };
        assert_eq!(keep("a", "first"), "Subs/English.srt");
        assert_eq!(keep("b", "second"), "Subs/English.2.srt");
        assert_eq!(keep("c", "first"), "Subs/English.srt", "the same");
    }

    #[test]
    fn the_cache_stands_for_a_folder_that_cannot_be_written() {
        // A file where the folder would be: it cannot be created, even by root.
        let dir = folder(&["Film.mkv", "Other.mkv", "Subs"]);
        let (media, other) = (dir.path().join("Film.mkv"), dir.path().join("Other.mkv"));
        let cache = cache(dir.path());
        let chosen = chosen(dir.path(), "", "English.srt", "a");
        let copy = keep_with(&chosen, &media, &cache).unwrap();
        assert!(copy.starts_with(&cache), "{}", copy.display());
        assert!(found_with(&media, &cache).contains(&copy));
        assert!(!found_with(&other, &cache).contains(&copy));
        assert_eq!(keep_with(&copy, &media, &cache).unwrap(), copy, "not again");
    }

    #[test]
    fn the_folder_of_the_cache_never_changes() {
        // Or the files written there would no longer be found after an update.
        let folder = cache_folder(Path::new("/videos/Film.mkv"), Path::new("/cache"));
        assert_eq!(folder, Path::new("/cache/Film-0674ceeda81a565d"));
    }
}
