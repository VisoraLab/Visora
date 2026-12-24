//! The subtitles found on the internet, below the tracks in the panel.

use std::path::PathBuf;

use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, ScrollAnchor, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, div, prelude::FluentBuilder as _, px, rgb, rgba,
};
use opensubtitles::{FileId, Found};

use super::{Answer, Online, Request, RequestField, language_items, language_name, languages_name};
use crate::choices::DownloadedFile;
use crate::controls::{button, colored_button, glyph};
use crate::icons::icon;
use crate::language::Language;
use crate::motion;
use crate::options::{self, Typing, row};
use crate::tooltip::tooltip;
use crate::track_sources::{Input, SourcesEvent, TrackSources};
use crate::tracks::heading;

/// That of the values of the request.
const WIDTH: gpui::Pixels = px(200.0);

/// What the panel shows of the search, made or not.
pub struct Rows {
    request: Request,
    edits: bool,
    answer: Option<Answer>,
    downloading: Option<FileId>,
    failure: Option<SharedString>,
    /// Those to search in, a setting.
    languages: Vec<Language>,
    /// Those downloaded for this media before: a click shows them.
    downloaded: Vec<DownloadedFile>,
    /// How many more files can be downloaded today, once it is known.
    left: Option<u32>,
    input: Input,
    /// The value of the request being typed.
    typing: Option<Typing<RequestField>>,
    /// Lets the panel show the request and the results.
    anchor: ScrollAnchor,
}

/// What the player adds to the search: what it knows of the media.
#[derive(Clone, Default)]
pub struct Known {
    /// Those downloaded for it before.
    pub downloaded: Vec<DownloadedFile>,
    /// The value of the request being typed, in the field of the player.
    pub typing: Option<Typing<RequestField>>,
}

impl Rows {
    /// `None` without a media.
    pub fn new(sources: &TrackSources, known: Known, cx: &App) -> Option<Self> {
        let Online {
            request,
            edits,
            answer,
            downloading,
            failure,
            searching: _,
            download: _,
        } = sources.online()?;
        let Known { downloaded, typing } = known;
        Some(Self {
            request: request.clone(),
            edits: *edits,
            answer: answer.clone(),
            downloading: *downloading,
            failure: failure.clone(),
            languages: (sources.settings(cx).subtitles.search_languages).clone(),
            downloaded,
            left: sources.downloads_left(),
            input: sources.input(),
            typing,
            anchor: sources.anchor().clone(),
        })
    }

    pub fn rows(&self, cx: &mut Context<TrackSources>) -> Vec<AnyElement> {
        let mut content = vec![self.header(cx).into_any_element()];
        // Each change of what the card holds rises into place.
        let request = match self.edits && self.can_edit() {
            true => motion::rise("online-form", div().children(self.form(cx))).into_any_element(),
            false => {
                motion::rise("online-summary", div().child(self.summary(cx))).into_any_element()
            }
        };
        content.push(card().child(request).into_any_element());
        let Some(answer) = &self.answer else {
            return content;
        };
        let note = |text: SharedString| remark(text).into_any_element();
        match answer {
            Answer::Pending => content.push(searching().into_any_element()),
            Answer::Failed(message) => content.push(note(message.clone())),
            Answer::Found(found) if found.is_empty() => {
                content.push(note("No subtitles found".into()));
            }
            Answer::Found(found) => {
                if let Some(failure) = &self.failure {
                    content.push(note(failure.clone()));
                }
                for (index, found) in found.iter().enumerate() {
                    let downloaded = (self.downloaded.iter())
                        .find(|downloaded| downloaded.file == found.file)
                        .map(|downloaded| downloaded.path.clone());
                    content.push(result(index, found, downloaded, self.downloading, cx));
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

    /// The account and the request need a keyboard.
    fn can_edit(&self) -> bool {
        match self.input {
            Input::KeyboardAndMouse => true,
            Input::Touch => false,
        }
    }

    /// The title, and the two things to do: change the request, search.
    fn header(&self, cx: &mut Context<TrackSources>) -> Stateful<Div> {
        let color = match self.edits {
            true => theme::BRAND,
            false => theme::INK,
        };
        let edit = colored_button(
            "online-edit",
            icon!("edit"),
            color,
            cx,
            |view, window, cx| {
                view.toggle_request_editing(window, cx);
            },
        )
        .tooltip(tooltip(match self.edits {
            true => "Hide the Search Options",
            false => "Change the Search Options",
        }));
        let (color, about) = match super::account::username() {
            Some(user) => (
                theme::BRAND,
                format!("Signed In to OpenSubtitles as {user}"),
            ),
            None => (
                theme::INK,
                format!("Sign In to OpenSubtitles: {}", super::account::LIMITS),
            ),
        };
        let account = colored_button("online-account", icon!("profile"), color, cx, |_, _, cx| {
            cx.emit(SourcesEvent::SignIn)
        })
        .tooltip(tooltip(about));
        let search = button("online-search", icon!("search"), cx, |view, window, cx| {
            view.search(window, cx);
        })
        .tooltip(tooltip("Search OpenSubtitles.com"));
        heading("Online Tracks")
            .id("online-tracks")
            .anchor_scroll(Some(self.anchor.clone()))
            .mt_3()
            .child(div().flex_1())
            .when(self.can_edit(), |heading| {
                heading.child(account).child(edit)
            })
            .child(search)
    }

    /// What is asked, on one line: the title as it is typed, then a tag
    /// for each of the rest, `S01E04`, the languages, `Hash`. A click shows
    /// it to be changed.
    fn summary(&self, cx: &mut Context<TrackSources>) -> impl IntoElement {
        let Request {
            title,
            season,
            episode,
            by_hash,
        } = &self.request;
        let title = match title.is_empty() {
            true => div()
                .italic()
                .text_color(rgb(theme::MUTED))
                .child("No title"),
            false => div().child(title.clone()),
        };
        let episode = match (season, episode) {
            (Some(s), Some(e)) => Some(format!("S{s:02}E{e:02}")),
            (Some(s), None) => Some(format!("S{s:02}")),
            (None, Some(e)) => Some(format!("E{e:02}")),
            (None, None) => None,
        };
        div()
            .id("online-summary")
            .flex()
            .items_center()
            .gap_1()
            .text_xs()
            .when(self.can_edit(), |summary| {
                summary.cursor_pointer().on_click(
                    cx.listener(|view, _, window, cx| view.toggle_request_editing(window, cx)),
                )
            })
            .child(title.pl_1().flex_1().min_w_0().truncate())
            .children(episode.map(|episode| tag(episode.into()).text_color(rgb(theme::ACCENT))))
            .child(
                tag(languages_name(&self.languages))
                    .max_w(px(96.0))
                    .truncate()
                    .bg(rgba(theme::GREEN_DIM))
                    .text_color(rgb(theme::GREEN)),
            )
            .when(*by_hash, |row| row.child(tag("Hash".into())))
    }

    /// What is asked, to be changed.
    fn form(&self, cx: &mut Context<TrackSources>) -> Vec<AnyElement> {
        let typing = self.typing.as_ref();
        let mut field = |name, id, field: RequestField| {
            let value = self.request.text(field);
            row(name)
                .child(options::typed_field(id, field, value, typing, cx).w(WIDTH))
                .into_any_element()
        };
        let mut content = vec![
            field("Title", "online-title", RequestField::Title),
            field("Season", "online-season", RequestField::Season),
            field("Episode", "online-episode", RequestField::Episode),
        ];
        let chosen = self.languages.clone();
        let items = move |_: &App| language_items(&chosen);
        let name = languages_name(&self.languages);
        let languages = options::dropdown("online-languages", name, items, cx);
        content.push(
            row("Languages")
                .child(languages.w(WIDTH))
                .into_any_element(),
        );
        let by_hash = options::switch_row(
            "Search by File Hash",
            self.request.by_hash,
            true,
            cx,
            |view, _, cx| {
                view.toggle_search_by_hash(cx);
            },
        );
        content.push(by_hash.into_any_element());
        content
    }
}

/// A file that is downloaded and shown once clicked, or only shown if it
/// was downloaded before.
fn result(
    index: usize,
    found: &Found,
    downloaded: Option<PathBuf>,
    downloading: Option<FileId>,
    cx: &mut Context<TrackSources>,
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
    let mut about: Vec<SharedString> = Vec::new();
    if is_downloading {
        about.push("Downloading…".into());
    } else if downloaded.is_some() {
        about.push("Downloaded".into());
    }
    about.push(format!("{downloads} downloads").into());
    if *hearing_impaired {
        about.push("Hearing Impaired".into());
    }
    if *machine_translated {
        about.push("Machine Translated".into());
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
                .child(
                    tag(language_name(language.as_deref()))
                        .max_w(px(112.0))
                        .truncate()
                        .bg(rgba(theme::GREEN_DIM))
                        .text_color(rgb(theme::GREEN))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD),
                )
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
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.download(file, language.clone(), downloaded.clone(), cx);
                })),
        })
        .into_any_element()
}

/// Turns while OpenSubtitles is asked.
fn searching() -> Div {
    div()
        .py_2()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .text_xs()
        .text_color(rgb(theme::MUTED))
        .child(motion::spin(glyph(icon!("loading"), theme::MUTED)))
        .child("Searching OpenSubtitles.com…")
}

/// Holds the request, apart from what it found.
fn card() -> Div {
    div()
        .mt_1()
        .mb_2()
        .px_2()
        .py_1()
        .rounded(theme::CORNER)
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_100))
}

/// A value of the request other than the title, in a small box of its own.
fn tag(text: SharedString) -> Div {
    div()
        .flex_none()
        .px_1p5()
        .rounded(px(4.0))
        .bg(rgb(theme::SURFACE_300))
        .text_color(rgb(theme::MUTED))
        .child(text)
}

/// A line of text that tells how things are.
fn remark(text: SharedString) -> Div {
    div()
        .py_2()
        .text_xs()
        .text_color(rgb(theme::MUTED))
        .child(text)
}
