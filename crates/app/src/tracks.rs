//! The panel to choose the subtitles.

use engine::subtitles::{Origin, Track, TrackId};
use gpui::{
    Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rgb,
};

use crate::controls::{button, glyph, unavailable};
use crate::icons::icon;
use crate::theme;
use crate::view::PlayerView;

/// What the panel shows.
pub struct Tracks {
    pub list: Vec<Track>,
    pub selected: Option<TrackId>,
    /// There is a media to add subtitles to.
    pub can_add: bool,
}

pub fn panel(tracks: &Tracks, cx: &mut Context<PlayerView>) -> impl IntoElement {
    let row = |track: &Track, cx: &mut Context<PlayerView>| {
        let id = track.id;
        let selected = tracks.selected == Some(id);
        choice(
            ("track", id.index()),
            name(track),
            selected,
            track.supported.then_some(Some(id)),
            cx,
        )
    };
    let (files, embedded): (Vec<_>, Vec<_>) = tracks
        .list
        .iter()
        .partition(|track| matches!(track.origin, Origin::File(_)));
    let none = choice(
        ("no-track", 0),
        "None".into(),
        tracks.selected.is_none(),
        Some(None),
        cx,
    );
    let embedded: Vec<_> = embedded.into_iter().map(|track| row(track, cx)).collect();
    let files: Vec<_> = files.into_iter().map(|track| row(track, cx)).collect();

    div()
        .id("tracks")
        .w(px(320.0))
        .h(px(400.0))
        // In a small window, as high as the video.
        .max_h_full()
        .flex()
        .flex_col()
        .rounded(px(12.0))
        .overflow_hidden()
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_200))
        .text_color(rgb(theme::INK))
        .text_sm()
        .occlude()
        .child(
            div()
                .flex_none()
                .h(px(40.0))
                .px_3()
                .flex()
                .bg(rgb(theme::SURFACE_100))
                .child(tab(icon!("video"), "Video", false))
                .child(tab(icon!("audio"), "Audio", false))
                .child(tab(icon!("subtitles"), "Subtitles", true)),
        )
        .child(
            div()
                .id("track-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_3()
                .py_2()
                .child(heading("Embedded Tracks"))
                .child(none)
                .children(embedded)
                .child(
                    heading("External Tracks")
                        .mt_3()
                        .child(div().flex_1())
                        .child(unavailable(icon!("edit")))
                        .child(if tracks.can_add {
                            button("add-track", icon!("add"), cx, PlayerView::ask_subtitles)
                                .into_any_element()
                        } else {
                            unavailable(icon!("add")).into_any_element()
                        }),
                )
                .children(files),
        )
        .child(
            div()
                .flex_none()
                .m_3()
                .h(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(rgb(theme::SURFACE_100))
                .text_color(rgb(theme::MUTED))
                .opacity(0.5) // there are none yet
                .child("Show Preferences"),
        )
}

fn tab(icon: &'static [u8], name: &'static str, active: bool) -> Div {
    let color = if active { theme::BRAND } else { theme::MUTED };
    div()
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .border_b_2()
        .map(|tab| {
            if active {
                tab.border_color(rgb(theme::BRAND))
            } else {
                tab.border_color(rgb(theme::SURFACE_100)).opacity(0.5)
            }
        })
        .child(glyph(icon, color))
        .child(name)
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

/// A line that selects `track` once clicked. `None` if it cannot be.
fn choice(
    id: (&'static str, usize),
    name: SharedString,
    selected: bool,
    track: Option<Option<TrackId>>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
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
        .map(|row| match track {
            Some(track) => row
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.select_subtitles(track, window, cx);
                })),
            None => row.text_color(rgb(theme::MUTED)).opacity(0.5),
        })
}

fn name(track: &Track) -> SharedString {
    let name = match &track.origin {
        Origin::File(name) => name.clone(),
        Origin::Embedded { language, title } => {
            match (language.as_deref().map(language_name), title) {
                (Some(language), Some(title)) if !title.contains(language) => {
                    format!("{language} - {title}")
                }
                (_, Some(title)) => title.clone(),
                (Some(language), None) => language.to_owned(),
                (None, None) => format!("Track {}", track.id.index() + 1),
            }
        }
    };
    if track.supported {
        name.into()
    } else {
        format!("{name} (not supported yet)").into()
    }
}

/// The name of a language from its ISO 639 code, or the code if it is rare.
fn language_name(code: &str) -> &str {
    match code {
        "ar" | "ara" => "Arabic",
        "cs" | "cze" | "ces" => "Czech",
        "da" | "dan" => "Danish",
        "de" | "ger" | "deu" => "German",
        "el" | "gre" | "ell" => "Greek",
        "en" | "eng" => "English",
        "es" | "spa" => "Spanish",
        "fi" | "fin" => "Finnish",
        "fr" | "fre" | "fra" => "French",
        "he" | "heb" => "Hebrew",
        "hi" | "hin" => "Hindi",
        "hu" | "hun" => "Hungarian",
        "id" | "ind" => "Indonesian",
        "it" | "ita" => "Italian",
        "ja" | "jpn" => "Japanese",
        "ko" | "kor" => "Korean",
        "nl" | "dut" | "nld" => "Dutch",
        "no" | "nor" | "nob" => "Norwegian",
        "pl" | "pol" => "Polish",
        "pt" | "por" => "Portuguese",
        "ro" | "rum" | "ron" => "Romanian",
        "ru" | "rus" => "Russian",
        "sv" | "swe" => "Swedish",
        "th" | "tha" => "Thai",
        "tr" | "tur" => "Turkish",
        "uk" | "ukr" => "Ukrainian",
        "vi" | "vie" => "Vietnamese",
        "zh" | "chi" | "zho" => "Chinese",
        _ => code,
    }
}
