//! Subtitle files written for a media, where they are found again with it.

use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use engine::subtitles as engine_subtitles;

use crate::lists;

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

/// Where to write subtitles for `media` for them to be found again with it:
/// its folder of subtitles, and there a folder named like it for an episode of
/// a series. It may not exist yet. Blocks.
pub fn folder_for(media: &Path) -> PathBuf {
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

/// Copies a subtitle file that the user chose for `media` where it is found
/// again with it (see [`folder_for`]). Returns where the file is now: `path`
/// itself if it is already found with the media. Blocks.
pub fn keep_with(path: &Path, media: &Path) -> io::Result<PathBuf> {
    let Some(name) = path.file_name() else {
        return Ok(path.to_owned());
    };
    if engine_subtitles::beside(media)
        .iter()
        .any(|found| found == path)
    {
        return Ok(path.to_owned());
    }
    let folder = folder_for(media);
    let bytes = fs::read(path)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    let name = |n: usize| match n {
        1 => name.to_string_lossy().into_owned(),
        n => format!("{stem}.{n}.{extension}"),
    };
    write_new(&folder, name, &bytes)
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

    fn relative(dir: &Path, path: &Path) -> String {
        let path = path.strip_prefix(dir).unwrap();
        path.to_string_lossy().replace('\\', "/")
    }

    #[test]
    fn a_film_gets_its_copy_in_the_folder_of_subtitles() {
        let dir = folder(&["Film.mkv"]);
        let media = dir.path().join("Film.mkv");
        let chosen = chosen(dir.path(), "", "English.srt", "a");
        let copy = keep_with(&chosen, &media).unwrap();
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
        let copy = keep_with(&chosen, &first).unwrap();
        assert_eq!(relative(dir.path(), &copy), "Subs/Show.S01E01/English.srt");
        assert!(engine_subtitles::beside(&first).contains(&copy));
        assert!(!engine_subtitles::beside(&second).contains(&copy));
    }

    #[test]
    fn the_folder_of_subtitles_that_is_there_is_used() {
        let dir = folder(&["Film.mkv", "subtitles/French.srt"]);
        let media = dir.path().join("Film.mkv");
        let chosen = chosen(dir.path(), "", "English.srt", "a");
        let copy = keep_with(&chosen, &media).unwrap();
        assert_eq!(relative(dir.path(), &copy), "subtitles/English.srt");
    }

    #[test]
    fn a_file_found_with_the_media_is_not_copied() {
        let dir = folder(&["Film.mkv", "Film.fr.srt"]);
        let media = dir.path().join("Film.mkv");
        let path = dir.path().join("Film.fr.srt");
        assert_eq!(keep_with(&path, &media).unwrap(), path);
        assert!(!dir.path().join("Subs").exists());
    }

    #[test]
    fn a_copy_never_replaces_another_file() {
        let dir = folder(&["Film.mkv"]);
        let media = dir.path().join("Film.mkv");
        let keep = |folder, text| {
            let chosen = chosen(dir.path(), folder, "English.srt", text);
            relative(dir.path(), &keep_with(&chosen, &media).unwrap())
        };
        assert_eq!(keep("a", "first"), "Subs/English.srt");
        assert_eq!(keep("b", "second"), "Subs/English.2.srt");
        assert_eq!(keep("c", "first"), "Subs/English.srt", "the same");
    }
}
