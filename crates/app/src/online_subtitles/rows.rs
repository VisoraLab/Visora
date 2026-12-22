//! The subtitles found on the internet, below the tracks in the panel.

use gpui::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px, rgb,
};
use opensubtitles::{FileId, Found};

use super::{Answer, Online, Request, RequestField, language_name};
use crate::controls::{button, colored_button};
use crate::icons::icon;
use crate::language::Language;
use crate::menu::Item;
use crate::options::{self, Typed, Typing, row};
use crate::shell::Command;
use crate::theme;
use crate::tooltip::tooltip;
use crate::tracks::heading;
use crate::view::PlayerView;

/// That of the values of the request.
const WIDTH: gpui::Pixels = px(200.0);

/// What the panel shows of the search, made or not.
pub struct Rows {
    request: Request,
    edits: bool,
    answer: Option<Answer>,
    downloading: Option<FileId>,
    failure: Option<SharedString>,
    /// How many more files can be downloaded today, once it is known.
    left: Option<u32>,
    typing: Option<Typing>,
}

impl Rows {
    pub fn new(online: &Online, left: Option<u32>, typing: Option<Typing>) -> Self {
        let Online {
            request,
            edits,
            answer,
            downloading,
            failure,
            searching: _,
            download: _,
        } = online;
        Self {
            request: request.clone(),
            edits: *edits,
            answer: answer.clone(),
            downloading: *downloading,
            failure: failure.clone(),
            left,
            typing,
        }
    }

    pub fn rows(&self, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
        let mut content = vec![self.header(cx).into_any_element()];
        if self.edits {
            content.extend(self.form(cx));
        }
        let Some(answer) = &self.answer else {
            return content;
        };
        let note = |text: SharedString| remark(text).into_any_element();
        match answer {
            Answer::Pending => content.push(note("Searching…".into())),
            Answer::Failed(message) => content.push(note(message.clone())),
            Answer::Found(found) if found.is_empty() => {
                content.push(note("No subtitles found".into()));
            }
            Answer::Found(found) => {
                if let Some(failure) = &self.failure {
                    content.push(note(failure.clone()));
                }
                for (index, found) in found.iter().enumerate() {
                    content.push(result(index, found, self.downloading, cx));
                }
                let mut source = String::from("From OpenSubtitles.com");
                if let Some(left) = self.left {
                    source.push_str(&format!(", {left} downloads left today"));
                }
                content.push(note(source.into()));
            }
        }
        content
    }

    /// The title, and the two things to do: change the request, search.
    fn header(&self, cx: &mut Context<PlayerView>) -> Div {
        let color = match self.edits {
            true => theme::BRAND,
            false => theme::INK,
        };
        let edit = colored_button("online-edit", icon!("edit"), color, cx, |view, _, cx| {
            view.toggle_request_editing(cx);
        })
        .tooltip(tooltip(match self.edits {
            true => "Hide the Search Options",
            false => "Change the Search Options",
        }));
        let search = button("online-search", icon!("search"), cx, |view, window, cx| {
            view.search_subtitles(window, cx);
        })
        .tooltip(tooltip("Search OpenSubtitles.com"));
        heading("Online Tracks")
            .mt_3()
            .child(div().flex_1())
            .child(edit)
            .child(search)
    }

    /// What is asked, to be changed.
    fn form(&self, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
        let Request {
            title: _,
            season: _,
            episode: _,
            languages,
            by_hash,
        } = &self.request;
        let typing = self.typing.as_ref();
        let mut field = |name, id, field: RequestField| {
            let value = self.request.text(field);
            let typed = Typed::Online(field);
            row(name)
                .child(options::typed_field(id, typed, value, typing, cx).w(WIDTH))
                .into_any_element()
        };
        let mut content = vec![
            field("Title", "online-title", RequestField::Title),
            field("Season", "online-season", RequestField::Season),
            field("Episode", "online-episode", RequestField::Episode),
        ];
        let chosen = languages.clone();
        let items = move |_: &App| {
            (Language::all())
                .map(|language| {
                    Item::toggle(language.name(), Command::ToggleSearchLanguage(language))
                        .checked(chosen.contains(&language))
                })
                .collect()
        };
        let names: Vec<_> = languages.iter().map(|language| language.name()).collect();
        let names = match names.is_empty() {
            true => "Any".to_owned(),
            false => names.join(", "),
        };
        let languages = options::dropdown("online-languages", names.into(), items, cx);
        content.push(
            row("Languages")
                .child(languages.w(WIDTH))
                .into_any_element(),
        );
        let by_hash =
            options::switch_row("Search by File Hash", *by_hash, true, cx, |view, _, cx| {
                view.toggle_search_by_hash(cx);
            });
        content.push(by_hash.into_any_element());
        content
    }
}

/// A file that is downloaded and shown once clicked.
fn result(
    index: usize,
    found: &Found,
    downloading: Option<FileId>,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let Found {
        file,
        language,
        name,
        downloads,
        hearing_impaired,
        machine_translated,
        matches_file,
    } = found;
    let is_downloading = downloading == Some(*file);
    let mut about = vec![language_name(language.as_deref())];
    if is_downloading {
        about.push("Downloading…".into());
    } else {
        about.push(format!("{downloads} downloads").into());
        if *hearing_impaired {
            about.push("Hearing Impaired".into());
        }
        if *machine_translated {
            about.push("Machine Translated".into());
        }
    }
    let about = about.join(" · ");
    let (file, language) = (*file, language.clone());
    div()
        .id(("online-result", index))
        .py_1()
        .px_2()
        .rounded(px(6.0))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .when(*matches_file, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(rgb(theme::BRAND))
                            .child("Hash Match"),
                    )
                }),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::MUTED))
                .truncate()
                .child(about),
        )
        .map(|row| match downloading {
            Some(_) => row.when(!is_downloading, |row| row.opacity(0.5)),
            None => row
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.download_subtitles(file, language.clone(), window, cx);
                })),
        })
        .into_any_element()
}

/// A line of text that tells how things are.
fn remark(text: SharedString) -> Div {
    div()
        .py_2()
        .text_xs()
        .text_color(rgb(theme::MUTED))
        .child(text)
}
