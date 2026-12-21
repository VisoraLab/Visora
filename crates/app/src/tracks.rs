//! The audio and the subtitles to choose from.

use engine::subtitles::{Origin, Track, TrackId};
use engine::{AudioTrack, AudioTrackId, Label, Player, VideoInfo};
use gpui::{
    AnyElement, Context, Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px, rgb,
};

use crate::controls::{button, glyph, unavailable};
use crate::icons::icon;
use crate::language::Language;
use crate::menu::Item;
use crate::shell::Command;
use crate::theme;
use crate::view::PlayerView;

/// The tracks of a kind, and the one being played.
pub enum Tracks {
    Audio {
        list: Vec<AudioTrack>,
        selected: Option<AudioTrackId>,
        /// There is a sound card to play them on.
        can_play: bool,
        /// "None" can be chosen.
        can_disable: bool,
    },
    Subtitles {
        list: Vec<Track>,
        selected: Option<TrackId>,
        /// There is a media to add subtitles to.
        can_add: bool,
    },
}

impl Tracks {
    pub fn audio(player: Option<&Player>) -> Self {
        Self::Audio {
            list: (player.into_iter())
                .flat_map(|player| player.audio_tracks().cloned())
                .collect(),
            selected: player.and_then(Player::audio_track),
            can_play: player.is_some_and(Player::has_sound_card),
            can_disable: player.is_none_or(Player::can_disable_audio),
        }
    }

    pub fn subtitles(player: Option<&Player>) -> Self {
        Self::Subtitles {
            list: (player.into_iter())
                .flat_map(|player| player.subtitle_tracks().cloned())
                .collect(),
            selected: player.and_then(Player::subtitle_track),
            can_add: player.is_some(),
        }
    }

    /// The same choices, for a menu.
    pub fn items(&self) -> Vec<Item> {
        let choose = |name: SharedString, selection| Item::new(name, Command::Select(selection));
        match self {
            Self::Audio {
                list,
                selected,
                can_play,
                can_disable,
            } => {
                let none = choose("None".into(), Selection::Audio(None))
                    .checked(selected.is_none())
                    .enabled(*can_disable);
                let tracks = list.iter().map(|track| {
                    choose(audio_name(track), Selection::Audio(Some(track.id)))
                        .checked(*selected == Some(track.id))
                        .enabled(*can_play && track.supported)
                });
                std::iter::once(none).chain(tracks).collect()
            }
            Self::Subtitles { list, selected, .. } => {
                let none =
                    choose("None".into(), Selection::Subtitles(None)).checked(selected.is_none());
                let tracks = list.iter().map(|track| {
                    choose(subtitle_name(track), Selection::Subtitles(Some(track.id)))
                        .checked(*selected == Some(track.id))
                        .enabled(track.supported)
                });
                std::iter::once(none).chain(tracks).collect()
            }
        }
    }

    pub fn rows(&self, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
        match self {
            Self::Audio {
                list,
                selected,
                can_play,
                can_disable,
            } => audio(list, *selected, *can_play, *can_disable, cx),
            Self::Subtitles {
                list,
                selected,
                can_add,
            } => subtitles(list, *selected, *can_add, cx),
        }
    }
}

/// What the user chooses to play or to show.
#[derive(Debug, Clone, Copy)]
pub enum Selection {
    Audio(Option<AudioTrackId>),
    Subtitles(Option<TrackId>),
}

/// The track of the media to hear in `language`: the usual one if it can be, and
/// comments about the media last.
pub fn audio_in(language: Language, player: &Player) -> Option<AudioTrackId> {
    let is_extra = |label: &Label| {
        let title = label.title.as_deref().unwrap_or_default().to_lowercase();
        title.contains("comment") || title.contains("descri")
    };
    let is_spoken = |track: &&AudioTrack| {
        let tag = track.label.language.as_deref();
        track.supported && tag.and_then(Language::from_tag) == Some(language)
    };
    (player.audio_tracks().filter(is_spoken))
        .min_by_key(|track| {
            (
                is_extra(&track.label),
                player.audio_track() != Some(track.id),
            )
        })
        .map(|track| track.id)
}

/// The first track of the media in `language`. One that only translates signs is
/// the last choice.
pub fn subtitles_in(language: Language, player: &Player) -> Option<TrackId> {
    let tracks = player.subtitle_tracks().filter(|track| track.supported);
    let candidates = tracks.filter_map(|track| match &track.origin {
        Origin::Embedded(Label {
            language: Some(tag),
            title,
        }) if Language::from_tag(tag) == Some(language) => {
            let is_forced = |title: &String| title.to_lowercase().contains("forced");
            Some((track.id, title.as_ref().is_some_and(is_forced)))
        }
        Origin::Embedded(_) | Origin::File(_) => None,
    });
    (candidates.min_by_key(|(_, is_forced)| *is_forced)).map(|(id, _)| id)
}

/// The video being played: there is no choice yet.
pub fn video(info: Option<&VideoInfo>) -> Vec<AnyElement> {
    let name = match info {
        Some(info) => format!("{}, {} × {}", info.codec, info.width, info.height).into(),
        None => "None".into(),
    };
    vec![
        heading("Embedded Tracks").into_any_element(),
        track("video-track", name, true).into_any_element(),
    ]
}

fn audio(
    list: &[AudioTrack],
    selected: Option<AudioTrackId>,
    can_play: bool,
    can_disable: bool,
    cx: &mut Context<PlayerView>,
) -> Vec<AnyElement> {
    let none = choice(
        ("no-audio", 0),
        "None".into(),
        selected.is_none(),
        can_disable.then_some(Selection::Audio(None)),
        cx,
    );
    let rows = list.iter().map(|track| {
        choice(
            ("audio-track", track.id.index()),
            audio_name(track),
            selected == Some(track.id),
            (can_play && track.supported).then_some(Selection::Audio(Some(track.id))),
            cx,
        )
    });
    let mut content = vec![
        heading("Embedded Tracks").into_any_element(),
        none.into_any_element(),
    ];
    content.extend(rows.map(IntoElement::into_any_element));
    if !can_play && !list.is_empty() {
        content.push(heading("No sound output is available").into_any_element());
    }
    content
}

fn subtitles(
    list: &[Track],
    selected: Option<TrackId>,
    can_add: bool,
    cx: &mut Context<PlayerView>,
) -> Vec<AnyElement> {
    let none = choice(
        ("no-track", 0),
        "None".into(),
        selected.is_none(),
        Some(Selection::Subtitles(None)),
        cx,
    );
    let (mut embedded, mut files) = (Vec::new(), Vec::new());
    for track in list {
        let rows = match &track.origin {
            Origin::Embedded(_) => &mut embedded,
            Origin::File(_) => &mut files,
        };
        let row = choice(
            ("track", track.id.index()),
            subtitle_name(track),
            selected == Some(track.id),
            (track.supported).then_some(Selection::Subtitles(Some(track.id))),
            cx,
        );
        rows.push(row.into_any_element());
    }
    let add = if can_add {
        button("add-track", icon!("add"), cx, PlayerView::ask_subtitles).into_any_element()
    } else {
        unavailable(icon!("add")).into_any_element()
    };
    let external = heading("External Tracks")
        .mt_3()
        .child(div().flex_1())
        .child(unavailable(icon!("edit")))
        .child(add);

    let mut content = vec![
        heading("Embedded Tracks").into_any_element(),
        none.into_any_element(),
    ];
    content.append(&mut embedded);
    content.push(external.into_any_element());
    content.append(&mut files);
    content
}

fn heading(text: &'static str) -> Div {
    div()
        .h(px(32.0))
        .flex()
        .items_center()
        .gap_2()
        .text_color(rgb(theme::MUTED))
        .child(text)
}

fn track(id: impl Into<ElementId>, name: SharedString, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(32.0))
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(6.0))
        .child(div().flex_none().size(px(20.0)).when(selected, |mark| {
            mark.child(glyph(icon!("check-active"), theme::BRAND))
        }))
        .child(div().flex_1().min_w_0().truncate().child(name))
}

/// A line that applies `selection` once clicked. `None` if it cannot be.
fn choice(
    id: (&'static str, usize),
    name: SharedString,
    selected: bool,
    selection: Option<Selection>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    track(id, name, selected).map(|row| match selection {
        Some(selection) => row
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_300)))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.select(selection, window, cx);
            })),
        None => row.text_color(rgb(theme::MUTED)).opacity(0.5),
    })
}

fn audio_name(track: &AudioTrack) -> SharedString {
    track_name(&track.label, track.id.index(), track.supported)
}

fn subtitle_name(track: &Track) -> SharedString {
    match &track.origin {
        Origin::Embedded(label) => track_name(label, track.id.index(), track.supported),
        Origin::File(path) => {
            let name = path.file_name().unwrap_or(path.as_os_str());
            name.to_string_lossy().into_owned().into()
        }
    }
}

fn track_name(label: &Label, index: usize, supported: bool) -> SharedString {
    let Label { language, title } = label;
    let name = match (language.as_deref().map(language_name), title) {
        (Some(language), Some(title)) if !title.contains(language) => {
            format!("{language} - {title}")
        }
        (_, Some(title)) => title.clone(),
        (Some(language), None) => language.to_owned(),
        (None, None) => format!("Track {}", index + 1),
    };
    if supported {
        name.into()
    } else {
        format!("{name} (not supported yet)").into()
    }
}

/// The name of a language from its ISO 639 code, or the code if it is rare.
fn language_name(code: &str) -> &str {
    Language::from_code(code).map_or(code, |language| language.name())
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::{AudioMode, HwMode, Options};
    use std::process::Command;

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
        };
        let player = Player::open_with(&path, options).unwrap();
        let chosen = |code| {
            let language = Language::from_code(code).unwrap();
            audio_in(language, &player).map(AudioTrackId::index)
        };
        assert_eq!(chosen("fr"), Some(2));
        assert_eq!(chosen("ja"), Some(0));
        assert_eq!(chosen("de"), None);
    }
}
