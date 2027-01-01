//! Subtitles found on OpenSubtitles.com, for the media being played: the
//! search as the panel shows it (see `common::online_subtitles`).

pub mod request_form;
mod rows;
pub mod sign_in;

use std::rc::Rc;

use common::language::Language;
use gpui::{SharedString, Task};
use i18n::tr;
use opensubtitles::{FileId, Found};

use common::online_subtitles::{Error, KEY_VARIABLE};
pub use common::online_subtitles::{Request, RequestField, account, download, fetch, search};
pub use rows::{Known, Rows};

use crate::command::Command;
use crate::menu::Item;
use crate::names::Named as _;

/// The search for the current media: what to ask, and what came of it.
pub struct Online {
    pub request: Request,
    /// `None` before the first search.
    pub answer: Option<Answer>,
    /// The file being downloaded, while it is.
    pub downloading: Option<FileId>,
    /// Why the last download failed.
    pub failure: Option<SharedString>,
    pub searching: Option<Task<()>>,
    pub download: Option<Task<()>>,
}

/// What OpenSubtitles answered.
#[derive(Clone)]
pub enum Answer {
    /// Nothing yet.
    Pending,
    Found(Rc<[Found]>),
    Failed(SharedString),
}

impl Online {
    pub fn new(request: Request) -> Self {
        Self {
            request,
            answer: None,
            downloading: None,
            failure: None,
            searching: None,
            download: None,
        }
    }
}

/// What to tell the user of an error.
pub fn failure(error: &Error) -> SharedString {
    match error {
        Error::NoKey => tr!("online-no-key", variable = KEY_VARIABLE),
        Error::SignInAgain => tr!("online-sign-in-again"),
        Error::NeedsAccount(error) => tr!(
            "online-with-limits",
            error = refusal(error),
            limits = tr!("online-limits")
        ),
        Error::Refused(error) => refusal(error),
        Error::Write(error) => tr!("cannot-write-subtitles", error = error.to_string()),
    }
    .into()
}

fn refusal(error: &opensubtitles::Error) -> String {
    use opensubtitles::Error;
    match error {
        Error::Network(error) => tr!("online-unreachable", error = error.to_string()),
        Error::Quota { reset: _ } => tr!("online-quota"),
        Error::AccountRequired => tr!("online-account-required"),
        Error::WrongCredentials => tr!("online-wrong-credentials"),
        Error::SessionExpired => tr!("online-session-expired"),
        Error::TooFast => tr!("online-too-fast"),
        Error::Refused { status, message } => {
            tr!("online-refused", error = format!("{message} ({status})"))
        }
        Error::Unexpected(error) => tr!("online-refused", error = error.to_string()),
    }
}

/// The languages to search in, for a menu where several can be chosen.
pub fn language_items(chosen: &[Language]) -> Vec<Item> {
    (Language::all())
        .map(|language| {
            let rank = chosen.iter().position(|known| *known == language);
            let command = Command::ToggleSearchLanguage(language);
            Item::ranked(language.name(), command, rank.map(|rank| rank + 1))
        })
        .collect()
}

/// The languages to search in, as a menu shows them.
pub fn languages_name(chosen: &[Language]) -> SharedString {
    match chosen.is_empty() {
        true => tr!("language-any").into(),
        false => {
            let names: Vec<_> = chosen.iter().map(|language| language.name()).collect();
            names.join(", ").into()
        }
    }
}

/// The name of the language of a result, from its code.
pub fn language_name(code: Option<&str>) -> SharedString {
    match code {
        Some(code) => match Language::from_tag(code) {
            Some(language) => language.name(),
            None => code.to_owned().into(),
        },
        None => tr!("language-unknown").into(),
    }
}
