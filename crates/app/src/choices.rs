//! What the user chose for each media, to find it again the next time.

use std::path::{Path, PathBuf};

use engine::Player;
use engine::subtitles::{Origin, Timing, TrackId};
use engine::{AudioTrackId, Flip, Orientation, Rotation};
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
}

/// A file of subtitles downloaded from OpenSubtitles, and where it was written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadedFile {
    pub file: FileId,
    pub path: PathBuf,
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
    File(PathBuf),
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
    /// Where `file` was written when it was downloaded, if it was.
    pub fn downloaded(&self, file: FileId) -> Option<&Path> {
        let downloaded = self
            .downloaded
            .iter()
            .find(|downloaded| downloaded.file == file);
        downloaded.map(|downloaded| downloaded.path.as_path())
    }

    /// Forgets a downloaded file that the user threw away.
    pub fn forget_download(&mut self, path: &Path) {
        self.downloaded.retain(|downloaded| downloaded.path != path);
    }

    /// Remembers where `file` was written, in place of where it was before.
    pub fn remember_download(&mut self, file: FileId, path: PathBuf) {
        self.downloaded.retain(|downloaded| downloaded.file != file);
        self.downloaded.push(DownloadedFile { file, path });
    }
}

impl SubtitleChoice {
    /// `None` if it cannot be found again: JSON only holds valid text.
    pub fn of(track: Option<TrackId>, player: &Player) -> Option<Self> {
        let Some(id) = track else {
            return Some(Self::Off);
        };
        let track = player.subtitle_tracks().find(|track| track.id == id)?;
        match &track.origin {
            Origin::Embedded(_) => Some(Self::Embedded(id.index())),
            Origin::File(path) => path.to_str().map(|_| Self::File(path.clone())),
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
    use crate::framing::{Ratio, Zoom};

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
                crop: None,
            },
            downloaded: vec![DownloadedFile {
                file: serde_json::from_str("7").unwrap(),
                path: "film.fr.srt".into(),
            }],
        };
        let mut choices = Choices::default();
        choices.set(film, chosen.clone());
        let json = serde_json::to_string(&choices).unwrap();
        let read: Choices = serde_json::from_str(&json).unwrap();
        assert_eq!(read.of(film), chosen);
        assert_eq!(read.of(Path::new("other.mkv")), Chosen::default());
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
