//! The subtitles found on the internet, below the tracks in the panel.

use common::choices::{DownloadedFile, TrackFile};
use common::language::Language;
use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, ScrollAnchor, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, div, prelude::FluentBuilder as _, px, rgb, rgba,
};
use opensubtitles::{FileId, Found};

use super::{Answer, Online, Request, language_name, languages_name};
use crate::controls::Reachable as _;
use crate::controls::{button, colored_button, glyph};
use crate::icons::icon;
use crate::motion;
use crate::tooltip::tooltip;
use crate::track_sources::{Input, SourcesEvent, TrackSources};
use crate::tracks::heading;

/// What the panel shows of the search, made or not.
pub struct Rows {
    request: Request,
    answer: Option<Answer>,
    downloading: Option<FileId>,
    failure: Option<SharedString>,
    /// Those to search in, a setting.
    languages: Vec<Language>,
    /// Those downloaded for this media before: a click shows them.
    downloaded: Vec<DownloadedFile>,
    /// How many more files can be downloaded today, once it is known.
    left: Option<u32>,
    /// Lets the panel show the request and the results.
    anchor: ScrollAnchor,
    input: Input,
}

/// What the player adds to the search: what it knows of the media.
#[derive(Clone, Default)]
pub struct Known {
    /// Those downloaded for it before that are still tracks.
    downloaded: Vec<DownloadedFile>,
}

impl Known {
    /// Of the files `downloaded` for the media, those that are still among the
    /// files of its tracks, `tracks`: one deleted is no longer shown as
    /// downloaded once the tracks are refreshed.
    pub fn new<'a>(
        downloaded: impl IntoIterator<Item = &'a DownloadedFile>,
        tracks: &[TrackFile],
    ) -> Self {
        let downloaded = (downloaded.into_iter())
            .filter(|downloaded| tracks.contains(&downloaded.at))
            .cloned()
            .collect();
        Self { downloaded }
    }
}

impl Rows {
    /// `None` without a media.
    pub fn new(sources: &TrackSources, known: Known, cx: &App) -> Option<Self> {
        let Online {
            request,
            answer,
            downloading,
            failure,
            searching: _,
            download: _,
        } = sources.online()?;
        let Known { downloaded } = known;
        Some(Self {
            request: request.clone(),
            answer: answer.clone(),
            downloading: *downloading,
            failure: failure.clone(),
            languages: (sources.settings(cx).subtitles.search_languages).clone(),
            downloaded,
            left: sources.downloads_left(),
            anchor: sources.anchor().clone(),
            input: sources.input(),
        })
    }

    pub fn rows(&self, cx: &mut Context<TrackSources>) -> Vec<AnyElement> {
        let mut content = vec![self.header(cx).into_any_element()];
        content.push(card().child(self.summary(cx)).into_any_element());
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
                        .map(|downloaded| downloaded.at.clone());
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

    /// The title, and the two things to do: change the request, search.
    fn header(&self, cx: &mut Context<TrackSources>) -> Stateful<Div> {
        let edit = button("online-edit", icon!("edit"), cx, |_, _, cx| {
            cx.emit(SourcesEvent::EditRequest);
        })
        .tooltip(tooltip("Change the Search Options"));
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
            .child(account.size(self.input.button()))
            .child(edit.size(self.input.button()))
            .child(search.size(self.input.button()))
    }

    /// What is asked, on one line: the title as it is typed, then a tag
    /// for each of the rest, `S01E04`, the languages, `Hash`. A click shows
    /// the popup to change it.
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
            .cursor_pointer()
            .reachable()
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SourcesEvent::EditRequest)))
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
}

/// A file that is downloaded and shown once clicked, or only shown if it
/// was downloaded before.
fn result(
    index: usize,
    found: &Found,
    downloaded: Option<TrackFile>,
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
                .reachable()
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn a_deleted_file_is_no_longer_downloaded() {
        let downloaded = |file: &str, path: &str| DownloadedFile {
            file: serde_json::from_str(file).unwrap(),
            at: TrackFile::Path(PathBuf::from(path)),
        };
        let all = [
            downloaded("1", "Subs/Film.fr.srt"),
            downloaded("2", "Subs/Film.en.srt"),
        ];
        let tracks = [TrackFile::Path(PathBuf::from("Subs/Film.en.srt"))];
        let Known { downloaded } = Known::new(&all, &tracks);
        assert_eq!(downloaded, [all[1].clone()]);
    }
}
