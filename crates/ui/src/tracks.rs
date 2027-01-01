//! The audio and the subtitles to choose from.

use common::choices::TrackFile;
use common::language::Language;
use engine::subtitles::{Origin, Track, TrackId};
use engine::{AudioTrack, AudioTrackId, Label, Player, VideoInfo};
use gpui::{
    AnyElement, App, Context, Div, ElementId, Entity, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rems, rgb,
};
use i18n::tr;

use crate::command::Command;
use crate::controls::Reachable as _;
use crate::controls::{button, glyph, turning_button, unavailable};
use crate::icons::icon;
use crate::menu::Item;
use crate::names::Named;
use crate::online_subtitles::Rows;
use crate::tooltip::tooltip;
use crate::track_sources::{Input, SourcesEvent, TrackSources};

/// The rows of the panel, one by child of the list.
pub struct TrackRows {
    pub rows: Vec<AnyElement>,
    /// The first of the online tracks, whose title it is.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only the android app keeps it in place")
    )]
    pub online: Option<usize>,
}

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
        /// How many times the files were looked for again.
        refreshes: usize,
        /// What was found on the internet. Only in the panel.
        online: Option<Box<Rows>>,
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

    pub fn subtitles(player: Option<&Player>, refreshes: usize, online: Option<Box<Rows>>) -> Self {
        Self::Subtitles {
            list: (player.into_iter())
                .flat_map(|player| player.subtitle_tracks().cloned())
                .collect(),
            selected: player.and_then(Player::subtitle_track),
            can_add: player.is_some(),
            refreshes,
            online,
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
                let none = choose(tr!("track-none").into(), Selection::Audio(None))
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
                let none = choose(tr!("track-none").into(), Selection::Subtitles(None))
                    .checked(selected.is_none());
                let tracks = list.iter().map(|track| {
                    choose(subtitle_name(track), Selection::Subtitles(Some(track.id)))
                        .checked(*selected == Some(track.id))
                        .enabled(track.supported)
                });
                std::iter::once(none).chain(tracks).collect()
            }
        }
    }

    /// The rows of the panel. Their clicks go to `sources`, which tells the
    /// player.
    pub fn rows(&self, sources: &Entity<TrackSources>, cx: &mut App) -> TrackRows {
        sources.update(cx, |sources, cx| self.rows_in(sources.input(), cx))
    }

    fn rows_in(&self, input: Input, cx: &mut Context<TrackSources>) -> TrackRows {
        match self {
            Self::Audio {
                list,
                selected,
                can_play,
                can_disable,
            } => TrackRows {
                rows: audio(list, *selected, *can_play, *can_disable, input, cx),
                online: None,
            },
            Self::Subtitles {
                list,
                selected,
                can_add,
                refreshes,
                online,
            } => subtitles(
                list,
                *selected,
                *can_add,
                *refreshes,
                online.as_deref(),
                input,
                cx,
            ),
        }
    }
}

/// What the user chooses to play or to show.
#[derive(Debug, Clone, Copy)]
pub enum Selection {
    Audio(Option<AudioTrackId>),
    Subtitles(Option<TrackId>),
}

/// The video being played: there is no choice yet.
pub fn video(info: Option<&VideoInfo>, input: Input) -> Vec<AnyElement> {
    let name = match info {
        Some(info) => format!("{}, {} × {}", info.codec, info.width, info.height).into(),
        None => tr!("track-none").into(),
    };
    vec![
        heading(tr!("embedded-tracks")).into_any_element(),
        track("video-track", name, true, input).into_any_element(),
    ]
}

fn audio(
    list: &[AudioTrack],
    selected: Option<AudioTrackId>,
    can_play: bool,
    can_disable: bool,
    input: Input,
    cx: &mut Context<TrackSources>,
) -> Vec<AnyElement> {
    let none = choice(
        ("no-audio", 0),
        tr!("track-none").into(),
        selected.is_none(),
        can_disable.then_some(Selection::Audio(None)),
        input,
        cx,
    );
    let rows = list.iter().map(|track| {
        choice(
            ("audio-track", track.id.index()),
            audio_name(track),
            selected == Some(track.id),
            (can_play && track.supported).then_some(Selection::Audio(Some(track.id))),
            input,
            cx,
        )
    });
    let mut content = vec![
        heading(tr!("embedded-tracks")).into_any_element(),
        none.into_any_element(),
    ];
    content.extend(rows.map(IntoElement::into_any_element));
    if !can_play && !list.is_empty() {
        content.push(heading(tr!("no-sound-output")).into_any_element());
    }
    content
}

fn subtitles(
    list: &[Track],
    selected: Option<TrackId>,
    can_add: bool,
    refreshes: usize,
    online: Option<&Rows>,
    input: Input,
    cx: &mut Context<TrackSources>,
) -> TrackRows {
    let none = choice(
        ("no-track", 0),
        tr!("track-none").into(),
        selected.is_none(),
        Some(Selection::Subtitles(None)),
        input,
        cx,
    );
    let (mut embedded, mut files) = (Vec::new(), Vec::new());
    for track in list {
        let rows = match &track.origin {
            Origin::Embedded(_) => &mut embedded,
            Origin::File(_) | Origin::Given(_) => &mut files,
        };
        let row = choice(
            ("track", track.id.index()),
            subtitle_name(track),
            selected == Some(track.id),
            (track.supported).then_some(Selection::Subtitles(Some(track.id))),
            input,
            cx,
        );
        let id = track.id;
        let row = match (&track.origin, input) {
            // The file of another device is not to be thrown away from here.
            (Origin::Embedded(_) | Origin::Given(_), _) | (Origin::File(_), Input::Touch) => row,
            (Origin::File(_), Input::KeyboardAndMouse) => row.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                    cx.emit(SourcesEvent::TrackMenu {
                        track: id,
                        at: event.position,
                    });
                }),
            ),
        };
        rows.push(row.into_any_element());
    }
    // Read again with those beside the media, for those found elsewhere to stay.
    let paths: Vec<TrackFile> = (list.iter())
        .filter_map(|track| TrackFile::of(&track.origin))
        .collect();
    let (refresh, add) = if can_add {
        let refresh = turning_button(
            "refresh-tracks",
            icon!("refresh"),
            refreshes,
            cx,
            move |sources, _, cx| sources.refresh(paths.clone(), cx),
        );
        let add = button("add-track", icon!("add"), cx, TrackSources::ask_file);
        let (refresh, add) = (refresh.size(input.button()), add.size(input.button()));
        (
            refresh
                .tooltip(tooltip(tr!("refresh-files")))
                .into_any_element(),
            add.tooltip(tooltip(tr!("add-file"))).into_any_element(),
        )
    } else {
        (
            unavailable(icon!("refresh"))
                .size(input.button())
                .into_any_element(),
            unavailable(icon!("add"))
                .size(input.button())
                .into_any_element(),
        )
    };
    let external = heading(tr!("external-tracks"))
        .mt_3()
        .child(div().flex_1())
        .child(refresh)
        .child(add);

    let mut content = vec![
        heading(tr!("embedded-tracks")).into_any_element(),
        none.into_any_element(),
    ];
    content.append(&mut embedded);
    content.push(external.into_any_element());
    content.append(&mut files);
    let start = content.len();
    let online = online.map(|online| {
        content.extend(online.rows(cx));
        start
    });
    TrackRows {
        rows: content,
        online,
    }
}

pub fn heading(text: impl Into<SharedString>) -> Div {
    div()
        // In rems: it grows with the text, larger on a phone.
        .h(rems(2.0))
        .flex()
        .items_center()
        .gap_2()
        .text_color(rgb(theme::MUTED))
        .child(text.into())
}

fn track(
    id: impl Into<ElementId>,
    name: SharedString,
    selected: bool,
    input: Input,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(input.row(px(32.0)))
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
    input: Input,
    cx: &mut Context<TrackSources>,
) -> Stateful<Div> {
    track(id, name, selected, input).map(|row| match selection {
        Some(selection) => row
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_300)))
            .reachable()
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(SourcesEvent::Select(selection));
            })),
        None => row.text_color(rgb(theme::MUTED)).opacity(0.5),
    })
}

pub fn audio_name(track: &AudioTrack) -> SharedString {
    track_name(&track.label, track.id.index(), track.supported)
}

pub fn subtitle_name(track: &Track) -> SharedString {
    match &track.origin {
        Origin::Embedded(label) => track_name(label, track.id.index(), track.supported),
        Origin::File(path) => {
            let name = path.file_name().unwrap_or(path.as_os_str());
            name.to_string_lossy().into_owned().into()
        }
        Origin::Given(name) => name.clone().into(),
    }
}

fn track_name(label: &Label, index: usize, supported: bool) -> SharedString {
    let Label {
        language, title, ..
    } = label;
    let name = match (language.as_deref().map(language_name), title) {
        (Some(language), Some(title)) if !title.contains(&*language) => {
            format!("{language} - {title}")
        }
        (_, Some(title)) => title.clone(),
        (Some(language), None) => language.to_string(),
        (None, None) => tr!("track-number", number = (index + 1)),
    };
    if supported {
        name.into()
    } else {
        tr!("track-unsupported", name = name).into()
    }
}

/// The name of a language from its ISO 639 code, or the code if it is rare.
fn language_name(code: &str) -> SharedString {
    Language::from_code(code).map_or_else(|| code.to_owned().into(), Named::name)
}
