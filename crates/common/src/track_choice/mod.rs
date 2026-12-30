//! Which tracks to play when nothing was chosen for a media: the original
//! version, with subtitles in the languages of the user unless the sound is
//! already in the first one. The tracks of the media come before files.

mod title;
mod variant;

use std::path::Path;

use engine::subtitles::{Origin, TrackId};
use engine::{AudioTrack, AudioTrackId, Player};

use crate::language::Language;
use variant::{Closeness, Variant};

/// How well a file of subtitles suits the user, the best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FileRank {
    /// In the list of languages of [`SubtitlePlan::files`].
    language: usize,
    closeness: Closeness,
}

/// What to show when nothing was chosen for a media.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultSubtitles {
    Show(TrackId),
    /// The sound is already in the language of the user.
    Hide,
    /// The media has none in that language: it decides.
    Unknown,
}

/// The track of the media to hear in `language`, for a user who speaks its
/// variant `user`: the usual one if it can be, and comments about the media
/// last.
fn audio_in(language: Language, user: Option<&Variant>, player: &Player) -> Option<AudioTrackId> {
    let is_spoken = |track: &&AudioTrack| {
        let tag = track.label.language.as_deref();
        track.supported && tag.and_then(Language::from_tag) == Some(language)
    };
    (player.audio_tracks().filter(is_spoken))
        .min_by_key(|track| {
            (
                title::is_extra(&track.label),
                Variant::closeness(title::variant(&track.label, language).as_ref(), user),
                player.audio_track() != Some(track.id),
            )
        })
        .map(|track| track.id)
}

/// The track in the language the media was made in: the one the file says, or
/// whose title says so, else the first that is not dubbed. Never comments
/// about the media, unless there is nothing else.
fn original_audio(player: &Player) -> Option<AudioTrackId> {
    (player.audio_tracks().filter(|track| track.supported))
        .enumerate()
        .min_by_key(|(position, track)| {
            let label = &track.label;
            let says_original = label.original || title::has(label, title::ORIGINAL);
            (
                title::is_extra(label),
                !says_original,
                title::has(label, title::DUBBED),
                *position,
            )
        })
        .map(|(_, track)| track.id)
}

/// The language of the sound being played, if the media tells it.
fn audio_language(player: &Player) -> Option<Language> {
    let id = player.audio_track()?;
    let track = player.audio_tracks().find(|track| track.id == id)?;
    Language::from_tag(track.label.language.as_deref()?)
}

/// The subtitles of the media to show to a user who speaks `language`, in its
/// variant `user`, while the sound is in `audio`. If it is the same, only
/// those for what is not in that language, if the media has them. Those of
/// another variant, such as French of Canada in France, only if there are no
/// others.
fn default_subtitles(
    language: Language,
    user: Option<&Variant>,
    audio: Option<Language>,
    player: &Player,
) -> DefaultSubtitles {
    let tracks = player.subtitle_tracks().filter(|track| track.supported);
    let in_language = tracks.filter_map(|track| match &track.origin {
        Origin::Embedded(label)
            if label.language.as_deref().and_then(Language::from_tag) == Some(language) =>
        {
            let is_forced = label.forced || title::has(label, title::FORCED);
            let closeness = Variant::closeness(title::variant(label, language).as_ref(), user);
            Some((track.id, is_forced, closeness))
        }
        Origin::Embedded(_) | Origin::File(_) | Origin::Given(_) => None,
    });
    let only_forced = audio == Some(language);
    let chosen = in_language
        .filter(|(_, is_forced, _)| *is_forced || !only_forced)
        .min_by_key(|(_, is_forced, closeness)| (*is_forced, *closeness));
    match (chosen, only_forced) {
        (Some((track, _, _)), _) => DefaultSubtitles::Show(track),
        (None, true) => DefaultSubtitles::Hide,
        (None, false) => DefaultSubtitles::Unknown,
    }
}

/// Where to find subtitles for a user who reads `languages`, the preferred
/// first, while the sound is in `audio`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitlePlan {
    /// What the media holds in the first language it has, or `Unknown`.
    pub embedded: DefaultSubtitles,
    /// The languages before it, that only files may have, in that order.
    pub files: Vec<Language>,
}

/// The tracks of the media come first, in each language: a file only wins in
/// a language the user prefers to any the media has.
fn plan_subtitles(
    languages: &[Language],
    audio: Option<Language>,
    player: &Player,
) -> SubtitlePlan {
    let mut files = Vec::new();
    for &language in languages {
        let user = variant::of_user(language);
        match default_subtitles(language, user.as_ref(), audio, player) {
            DefaultSubtitles::Unknown => files.push(language),
            embedded => return SubtitlePlan { embedded, files },
        }
    }
    let embedded = DefaultSubtitles::Unknown;
    SubtitlePlan { embedded, files }
}

/// The audio track to play: in `language` if the user chose one, else the
/// original version.
pub fn audio(language: Option<Language>, player: &Player) -> Option<AudioTrackId> {
    match language {
        Some(language) => audio_in(language, variant::of_user(language).as_ref(), player),
        None => original_audio(player),
    }
}

/// The subtitles to show: in `language` if the user chose one, else in those
/// of the system, the preferred first.
pub fn subtitles(language: Option<Language>, player: &Player) -> SubtitlePlan {
    let languages = language.map_or_else(Language::preferred, |language| vec![language]);
    plan_subtitles(&languages, audio_language(player), player)
}

/// How well the file of subtitles at `path`, beside `media`, suits a user who
/// reads `languages`. `None` if it is in none of them.
pub fn file_rank(path: &Path, media: &Path, languages: &[Language]) -> Option<FileRank> {
    let language = Language::of_file(path, media)?;
    let rank = languages.iter().position(|wanted| *wanted == language)?;
    let name = path.file_stem()?.to_string_lossy();
    let variant = Variant::of_title(&name, language);
    let user = variant::of_user(language);
    Some(FileRank {
        language: rank,
        closeness: Variant::closeness(variant.as_ref(), user.as_ref()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::{AudioMode, HwMode, Options};
    use std::process::Command;

    /// The original version, and subtitles only when the sound is not in the
    /// language of the user.
    #[test]
    fn original_version_with_subtitles_in_the_language_of_the_user() {
        let dir = tempfile::tempdir().unwrap();
        let srt = dir.path().join("cue.srt");
        std::fs::write(&srt, "1\n00:00:00,000 --> 00:00:00,100\nHi\n").unwrap();
        let open = |name: &str, audio: &[(&str, &str, &str)], subtitles: &[(&str, &str, &str)]| {
            let path = dir.path().join(name);
            let mut ffmpeg = Command::new("ffmpeg");
            ffmpeg.args(["-loglevel", "error", "-f", "lavfi"]);
            ffmpeg.args(["-i", "anullsrc=d=0.1"]).arg("-i").arg(&srt);
            for _ in audio {
                ffmpeg.args(["-map", "0:a"]);
            }
            for _ in subtitles {
                ffmpeg.args(["-map", "1:s"]);
            }
            ffmpeg.args(["-c:a", "pcm_s16le", "-c:s", "srt"]);
            let tracks = [("a", audio), ("s", subtitles)];
            for (kind, list) in tracks {
                for (i, (language, title, disposition)) in list.iter().enumerate() {
                    ffmpeg.arg(format!("-metadata:s:{kind}:{i}"));
                    ffmpeg.arg(format!("language={language}"));
                    ffmpeg.arg(format!("-metadata:s:{kind}:{i}"));
                    ffmpeg.arg(format!("title={title}"));
                    ffmpeg.arg(format!("-disposition:{kind}:{i}"));
                    ffmpeg.arg(if disposition.is_empty() {
                        "0"
                    } else {
                        disposition
                    });
                }
            }
            let status = ffmpeg.arg(&path).status().ok()?;
            assert!(status.success());
            let options = Options {
                audio: AudioMode::Disabled,
                hw: HwMode::Disabled,
                gpu_pictures: false,
                known_bars: None,
            };
            Some(Player::open_with(&path, options).unwrap())
        };
        let french = Language::from_code("fr").unwrap();
        let france = Variant::of_tag("fr-FR");
        let canada = Variant::of_tag("fr-CA");
        let subtitles = [
            ("fre", "Forcés", ""),
            ("fre", "Complets", ""),
            ("eng", "Full", "default"),
        ];
        let audio = [("fre", "VFF", "default"), ("eng", "English", "")];
        let Some(player) = open("dubbed.mkv", &audio, &subtitles) else {
            eprintln!("skipping: cannot run ffmpeg");
            return;
        };
        let original = original_audio(&player);
        assert_eq!(original.map(AudioTrackId::index), Some(1), "not the dub");
        let index = |chosen| match chosen {
            DefaultSubtitles::Show(track) => Some(TrackId::index(track)),
            DefaultSubtitles::Hide | DefaultSubtitles::Unknown => None,
        };
        let english = Language::from_code("en");
        let chosen = default_subtitles(french, france.as_ref(), english, &player);
        assert_eq!(index(chosen), Some(1), "all of them, not the forced ones");

        // The user listens in French: only what is not in French.
        let chosen = default_subtitles(french, france.as_ref(), Some(french), &player);
        assert_eq!(index(chosen), Some(0));
        let without_forced = &subtitles[1..];
        let player = open("french.mkv", &audio, without_forced).unwrap();
        let chosen = default_subtitles(french, france.as_ref(), Some(french), &player);
        assert_eq!(chosen, DefaultSubtitles::Hide);

        // French of Canada, only if there is nothing else.
        let english_audio = [("eng", "", "")];
        let both = [("fre", "Canadien", ""), ("fre", "Français", "")];
        let player = open("canadian.mkv", &english_audio, &both).unwrap();
        let chosen = default_subtitles(french, france.as_ref(), english, &player);
        assert_eq!(index(chosen), Some(1));
        let chosen = default_subtitles(french, canada.as_ref(), english, &player);
        assert_eq!(index(chosen), Some(0), "for a user in Canada");
        let player = open("only-canadian.mkv", &english_audio, &both[..1]).unwrap();
        let chosen = default_subtitles(french, france.as_ref(), english, &player);
        assert_eq!(index(chosen), Some(0));

        // In the second language of the user, when the media has none in the
        // first one: a file in the first one would still be better.
        let japanese_audio = [("jpn", "", "")];
        let player = open("japanese.mkv", &japanese_audio, &[("eng", "", "")]).unwrap();
        let english = english.unwrap();
        let plan = plan_subtitles(&[french, english], Language::from_code("ja"), &player);
        assert_eq!(index(plan.embedded), Some(0));
        assert_eq!(plan.files, [french]);
        // The sound is in it: the first language still asks for subtitles.
        let player = open("english.mkv", &english_audio, &both[1..]).unwrap();
        let plan = plan_subtitles(&[french, english], Some(english), &player);
        assert_eq!(index(plan.embedded), Some(0));
        assert!(plan.files.is_empty());

        // Told by the file.
        let audio = [("eng", "", ""), ("jpn", "", "original")];
        let player = open("original.mkv", &audio, &[]).unwrap();
        let original = original_audio(&player);
        assert_eq!(original.map(AudioTrackId::index), Some(1));
    }

    #[test]
    fn audio_in_a_language_is_not_a_comment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tracks.mkv");
        let tracks = [
            ("jpn", "Original"),
            ("fre", "Director's Commentary"),
            ("fra", "Stereo"),
        ];
        let mut ffmpeg = Command::new("ffmpeg");
        ffmpeg.args(["-loglevel", "error", "-f", "lavfi"]);
        ffmpeg.args(["-i", "anullsrc=d=0.1", "-c:a", "pcm_s16le"]);
        for (i, (language, title)) in tracks.iter().enumerate() {
            ffmpeg.args(["-map", "0:a"]);
            ffmpeg.arg(format!("-metadata:s:a:{i}"));
            ffmpeg.arg(format!("language={language}"));
            ffmpeg.arg(format!("-metadata:s:a:{i}"));
            ffmpeg.arg(format!("title={title}"));
        }
        match ffmpeg.arg(&path).status() {
            Ok(status) => assert!(status.success()),
            Err(e) => {
                eprintln!("skipping: cannot run ffmpeg ({e})");
                return;
            }
        }
        let options = Options {
            audio: AudioMode::Disabled,
            hw: HwMode::Disabled,
            gpu_pictures: false,
            known_bars: None,
        };
        let player = Player::open_with(&path, options).unwrap();
        let chosen = |code| {
            let language = Language::from_code(code).unwrap();
            audio_in(language, None, &player).map(AudioTrackId::index)
        };
        assert_eq!(chosen("fr"), Some(2));
        assert_eq!(chosen("ja"), Some(0));
        assert_eq!(chosen("de"), None);
    }
}
