//! What the user chose for each media, to find it again the next time.

use std::path::{Path, PathBuf};

use engine::Player;
use engine::subtitles::{Origin, Timing, TrackId};
use engine::{AudioTrackId, Bars, Flip, Orientation, Rotation};
use serde::{Deserialize, Serialize};

use opensubtitles::FileId;

use crate::framing::Framing;

/// The media changed the longest ago are forgotten.
const MAX_KEPT: usize = 1000;

/// What was chosen for one media. By default, nothing: the settings decide.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chosen {
    /// `None` if the user did not choose.
    pub audio: Option<AudioChoice>,
    /// `None` if the user did not choose.
    pub subtitles: Option<SubtitleChoice>,
    /// Of the sound, in seconds.
    pub audio_delay: f64,
    #[serde(with = "TimingFields")]
    pub subtitle_timing: Timing,
    pub framing: Framing,
    /// The subtitles downloaded from OpenSubtitles for it, not to download
    /// them twice.
    pub downloaded: Vec<DownloadedFile>,
    /// The black bars the engine found in its pictures, not to look for them
    /// again. `None` until they are found.
    #[serde(with = "known_bars")]
    pub bars: Option<Bars>,
}

/// A file of subtitles downloaded from OpenSubtitles, and where it was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadedFile {
    pub file: FileId,
    /// Written as `"path"` for a file of this machine, as before there were
    /// others.
    #[serde(flatten)]
    pub at: TrackFile,
}

/// The file of a subtitle track: on this machine, or kept by the device that
/// shares the media, known by its name there.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackFile {
    Path(PathBuf),
    Given(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioChoice {
    Off,
    /// Its position among the audio tracks, from 0.
    Track(usize),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleChoice {
    Off,
    /// Its position among the tracks of the media, from 0.
    Embedded(usize),
    /// A file of this machine.
    File(PathBuf),
    /// A file of the device that shares the media, by its name there.
    Given(String),
}

impl TrackFile {
    /// That of a track read from a file.
    pub fn of(origin: &Origin) -> Option<Self> {
        match origin {
            Origin::Embedded(_) => None,
            Origin::File(path) => Some(Self::Path(path.clone())),
            Origin::Given(name) => Some(Self::Given(name.clone())),
        }
    }

    /// The file of this machine, if it is one.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Path(path) => Some(path),
            Self::Given(_) => None,
        }
    }

    /// As a path, for what only looks at the name of the file.
    pub fn as_path(&self) -> &Path {
        match self {
            Self::Path(path) => path,
            Self::Given(name) => Path::new(name),
        }
    }

    /// As another device is told it: by its name alone. `None` if that is not
    /// text.
    fn named(&self) -> Option<Self> {
        match self {
            Self::Path(path) => Some(Self::Given(path.file_name()?.to_str()?.to_owned())),
            Self::Given(_) => Some(self.clone()),
        }
    }

    /// What a device was told, as one of its `files`: never a path that it
    /// was given.
    fn found(&self, files: &[PathBuf]) -> Option<Self> {
        let Self::Given(name) = self else {
            return None;
        };
        let file =
            (files.iter()).find(|file| file.file_name().and_then(|n| n.to_str()) == Some(name));
        file.map(|file| Self::Path(file.clone()))
    }
}

impl AudioChoice {
    pub fn of(track: Option<AudioTrackId>) -> Self {
        track.map_or(Self::Off, |track| Self::Track(track.index()))
    }

    /// Plays it, unless the media does not have it anymore.
    pub fn apply(self, player: &mut Player) {
        match self {
            Self::Off => player.select_audio(None),
            Self::Track(index) => {
                let track = (player.audio_tracks())
                    .find(|track| track.id.index() == index && track.supported)
                    .map(|track| track.id);
                if track.is_some() {
                    player.select_audio(track);
                }
            }
        }
    }
}

impl Chosen {
    /// Forgets a downloaded file that the user threw away.
    pub fn forget_download(&mut self, at: &TrackFile) {
        self.downloaded.retain(|downloaded| downloaded.at != *at);
    }

    /// Remembers where `file` was written, in place of where it was before.
    pub fn remember_download(&mut self, file: FileId, at: TrackFile) {
        self.downloaded.retain(|downloaded| downloaded.file != file);
        self.downloaded.push(DownloadedFile { file, at });
    }

    /// As the device that shares the media tells it to another: its files by
    /// their names alone.
    pub fn named(mut self) -> Self {
        self.subtitles = self.subtitles.and_then(|choice| match choice {
            SubtitleChoice::File(path) => match TrackFile::Path(path).named()? {
                TrackFile::Given(name) => Some(SubtitleChoice::Given(name)),
                TrackFile::Path(_) => None,
            },
            choice => Some(choice),
        });
        self.downloaded = (self.downloaded.into_iter())
            .filter_map(|DownloadedFile { file, at }| {
                let at = at.named()?;
                Some(DownloadedFile { file, at })
            })
            .collect();
        self
    }

    /// What another device chose, on the device that shares the media, whose
    /// subtitle `files` it named: those it did not name are forgotten.
    pub fn found(mut self, files: &[PathBuf]) -> Self {
        self.subtitles = self.subtitles.and_then(|choice| match choice {
            SubtitleChoice::Off => Some(SubtitleChoice::Off),
            SubtitleChoice::Embedded(index) => Some(SubtitleChoice::Embedded(index)),
            SubtitleChoice::File(_) => None,
            SubtitleChoice::Given(name) => match TrackFile::Given(name).found(files)? {
                TrackFile::Path(path) => Some(SubtitleChoice::File(path)),
                TrackFile::Given(_) => None,
            },
        });
        self.downloaded = (self.downloaded.into_iter())
            .filter_map(|DownloadedFile { file, at }| {
                let at = at.found(files)?;
                Some(DownloadedFile { file, at })
            })
            .collect();
        self
    }
}

impl SubtitleChoice {
    /// The file of the track, if it is one.
    pub fn file(&self) -> Option<TrackFile> {
        match self {
            Self::Off | Self::Embedded(_) => None,
            Self::File(path) => Some(TrackFile::Path(path.clone())),
            Self::Given(name) => Some(TrackFile::Given(name.clone())),
        }
    }

    /// `None` if it cannot be found again: JSON only holds valid text.
    pub fn of(track: Option<TrackId>, player: &Player) -> Option<Self> {
        let Some(id) = track else {
            return Some(Self::Off);
        };
        let track = player.subtitle_tracks().find(|track| track.id == id)?;
        match &track.origin {
            Origin::Embedded(_) => Some(Self::Embedded(id.index())),
            Origin::File(path) => path.to_str().map(|_| Self::File(path.clone())),
            Origin::Given(name) => Some(Self::Given(name.clone())),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    media: PathBuf,
    chosen: Chosen,
}

/// Those of each media, the last one changed at the end.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Choices(Vec<Entry>);

impl Choices {
    pub fn of(&self, media: &Path) -> Chosen {
        let entry = self.0.iter().find(|entry| entry.media == media);
        entry.map(|entry| entry.chosen.clone()).unwrap_or_default()
    }

    /// Replaces what was chosen for `media`, whose path must be valid text.
    pub fn set(&mut self, media: &Path, chosen: Chosen) {
        self.forget(media);
        if chosen == Chosen::default() {
            return;
        }
        let media = media.to_owned();
        self.0.push(Entry { media, chosen });
        let excess = self.0.len().saturating_sub(MAX_KEPT);
        self.0.drain(..excess);
    }

    pub fn forget(&mut self, media: &Path) {
        self.0.retain(|entry| entry.media != media);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

// How to write the types of the engine, which knows nothing about files of the
// application. The compiler checks that they have the same fields.

#[derive(Serialize, Deserialize)]
#[serde(remote = "Timing")]
struct TimingFields {
    delay: f64,
    speed: f64,
    duration: f64,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Bars")]
struct BarsFields {
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
}

/// [`Chosen::bars`], which serde cannot write by itself: a remote type in an
/// `Option`.
mod known_bars {
    use engine::Bars;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::BarsFields;

    #[derive(Serialize, Deserialize)]
    struct Known(#[serde(with = "BarsFields")] Bars);

    pub fn serialize<S: Serializer>(bars: &Option<Bars>, serializer: S) -> Result<S::Ok, S::Error> {
        bars.map(Known).serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Bars>, D::Error> {
        let known = Option::<Known>::deserialize(deserializer)?;
        Ok(known.map(|Known(bars)| bars))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Orientation")]
pub struct OrientationFields {
    #[serde(with = "RotationNames")]
    rotation: Rotation,
    #[serde(with = "FlipNames")]
    flip: Flip,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Rotation", rename_all = "snake_case")]
enum RotationNames {
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Flip", rename_all = "snake_case")]
enum FlipNames {
    None,
    Horizontal,
    Vertical,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framing::{Crop, Ratio, Zoom};

    #[test]
    fn written_then_read() {
        let film = Path::new("film.mkv");
        let chosen = Chosen {
            audio: Some(AudioChoice::Track(1)),
            subtitles: Some(SubtitleChoice::File("film.fr.srt".into())),
            audio_delay: -0.5,
            subtitle_timing: Timing {
                delay: 2.0,
                ..Timing::default()
            },
            framing: Framing {
                orientation: Orientation {
                    rotation: Rotation::Quarter,
                    flip: Flip::Vertical,
                },
                zoom: Zoom::Fill,
                aspect: Some(Ratio::ALL[2]),
                crop: Crop::Ratio(Ratio::ALL[0]),
            },
            downloaded: vec![DownloadedFile {
                file: serde_json::from_str("7").unwrap(),
                at: TrackFile::Path("film.fr.srt".into()),
            }],
            bars: Some(Bars {
                top: 0.05,
                bottom: 0.06,
                ..Bars::default()
            }),
        };
        let mut choices = Choices::default();
        choices.set(film, chosen.clone());
        let json = serde_json::to_string(&choices).unwrap();
        let read: Choices = serde_json::from_str(&json).unwrap();
        assert_eq!(read.of(film), chosen);
        assert_eq!(read.of(Path::new("other.mkv")), Chosen::default());
    }

    #[test]
    fn a_download_is_read_as_it_was_written_before_other_devices() {
        let json = r#"{"file":7,"path":"Subs/film.fr.srt"}"#;
        let read: DownloadedFile = serde_json::from_str(json).unwrap();
        assert_eq!(read.at, TrackFile::Path("Subs/film.fr.srt".into()));
        assert_eq!(serde_json::to_string(&read).unwrap(), json);
    }

    #[test]
    fn another_device_names_only_the_files_of_the_media() {
        let files = [PathBuf::from("/films/Subs/film.fr.srt")];
        let told = Chosen {
            subtitles: Some(SubtitleChoice::File(files[0].clone())),
            ..Chosen::default()
        }
        .named();
        assert_eq!(
            told.subtitles,
            Some(SubtitleChoice::Given("film.fr.srt".into()))
        );
        assert_eq!(
            told.clone().found(&files).subtitles,
            Some(SubtitleChoice::File(files[0].clone()))
        );

        let elsewhere = Chosen {
            subtitles: Some(SubtitleChoice::File("/etc/passwd".into())),
            ..Chosen::default()
        };
        assert_eq!(
            elsewhere.found(&files).subtitles,
            None,
            "a path is never taken"
        );
        let unknown = Chosen {
            subtitles: Some(SubtitleChoice::Given("other.srt".into())),
            ..Chosen::default()
        };
        assert_eq!(unknown.found(&files).subtitles, None);
    }

    #[test]
    fn keeps_the_last_ones_changed() {
        let chosen = Chosen {
            subtitles: Some(SubtitleChoice::Off),
            ..Chosen::default()
        };
        let name = |i: usize| PathBuf::from(format!("{i}.mkv"));
        let mut choices = Choices::default();
        for i in 0..MAX_KEPT {
            choices.set(&name(i), chosen.clone());
        }
        choices.set(&name(0), chosen.clone());
        choices.set(&name(MAX_KEPT), chosen.clone());
        assert_eq!(choices.of(&name(0)), chosen, "changed again");
        assert_eq!(choices.of(&name(1)), Chosen::default());
        choices.set(&name(0), Chosen::default());
        assert_eq!(choices.0.len(), MAX_KEPT - 1, "nothing is kept for nothing");
    }
}
