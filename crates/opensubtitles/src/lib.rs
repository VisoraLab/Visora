//! Finds and downloads subtitles on OpenSubtitles.com, through its REST API.
//!
//! Every call blocks: run them on a thread of their own.

mod hash;
mod response;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use log::debug;
use serde::{Deserialize, Serialize};
use ureq::Agent;
use ureq::tls::TlsConfig;

pub use hash::MovieHash;

use response::{DownloadAnswer, ErrorAnswer, InfoAnswer, LoginAnswer, SearchAnswer};

/// The server of everyone. VIP accounts are given another one at sign in.
const HOST: &str = "api.opensubtitles.com";
const API: &str = "https://api.opensubtitles.com/api/v1";
/// Long enough for a slow network, short enough not to wait forever.
const TIMEOUT: Duration = Duration::from_secs(20);
/// Far more than any subtitle file.
const MAX_BYTES: u64 = 32 * 1024 * 1024;

/// Talks to the API as one application.
pub struct Client {
    agent: Agent,
    key: String,
}

/// A signed in user, whose downloads count on their account. Lasts for some
/// time only: [`Error::SessionExpired`] says when to sign in again.
#[derive(Clone)]
pub struct Session {
    token: String,
    /// The server to talk to for this account.
    host: String,
    pub rights: Rights,
}

/// What an account may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rights {
    /// How many files it may download a day, if it is told.
    pub downloads: Option<u32>,
    pub vip: bool,
}

/// Never shows the token.
impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("host", &self.host)
            .field("rights", &self.rights)
            .finish_non_exhaustive()
    }
}

/// What to look for. At least the hash or the title should be there.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub hash: Option<MovieHash>,
    /// The title of the film or of the series, in any case.
    pub title: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// Codes as OpenSubtitles writes them: `fr`, `pt-br`… Any if empty.
    pub languages: Vec<&'static str>,
}

/// A file of subtitles that can be downloaded.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub file: FileId,
    /// The code of its language, such as `en` or `pt-BR`, if it is told.
    pub language: Option<String>,
    /// The name of the release it was made for, or that of the file.
    pub name: String,
    pub downloads: u64,
    /// Describes the sounds too, for those who cannot hear them.
    pub hearing_impaired: bool,
    /// Made by a program, not by a person.
    pub machine_translated: bool,
    /// Made for this very video file: see [`MovieHash`].
    pub matches_file: bool,
}

/// Names a file of subtitles on OpenSubtitles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FileId(u64);

/// Its number.
impl fmt::Display for FileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A downloaded file of subtitles.
#[derive(Debug, Clone)]
pub struct Downloaded {
    /// Its name on OpenSubtitles, with its extension.
    pub name: Option<String>,
    pub bytes: Vec<u8>,
    /// How many more files can be downloaded today, if it is told.
    pub remaining: Option<u32>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot reach opensubtitles: {0}")]
    Network(#[from] ureq::Error),
    /// Too many files were downloaded today.
    #[error("cannot download more subtitles today")]
    Quota {
        /// When it will be possible again, as the API words it.
        reset: Option<String>,
    },
    #[error("cannot download subtitles without an opensubtitles account")]
    AccountRequired,
    #[error("cannot sign in to opensubtitles: wrong username or password")]
    WrongCredentials,
    /// The session must be opened again.
    #[error("cannot use the opensubtitles session anymore")]
    SessionExpired,
    #[error("cannot ask opensubtitles that often")]
    TooFast,
    #[error("cannot use opensubtitles: {message} ({status})")]
    Refused { status: u16, message: String },
    #[error("cannot understand opensubtitles: {0}")]
    Unexpected(#[from] serde_json::Error),
}

impl Client {
    /// `key` comes from the account of the application on OpenSubtitles, and
    /// `application` names it and its version, such as `Visora v0.1.0`.
    pub fn new(key: &str, application: &str) -> Self {
        // `ring` builds on every target without CMake or NASM, unlike aws-lc.
        // It lacks post-quantum key exchange, which public subtitles do not need.
        #[allow(deprecated)]
        let crypto = Arc::new(rustls::crypto::ring::default_provider());
        let tls = (TlsConfig::builder())
            .unversioned_rustls_crypto_provider(crypto)
            .build();
        let config = Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .timeout_global(Some(TIMEOUT))
            .user_agent(application)
            .build();
        Self {
            agent: config.new_agent(),
            key: key.to_owned(),
        }
    }

    /// The files of subtitles that fit `query`, those made for this file
    /// first, then the most downloaded. Blocks.
    pub fn search(&self, query: &Query) -> Result<Vec<Found>, Error> {
        let url = format!("{API}/subtitles?{}", parameters(query));
        debug!("searching subtitles: {url}");
        let mut response = (self.agent.get(&url)).header("Api-Key", &self.key).call()?;
        let status = response.status().as_u16();
        let body = response.body_mut().read_to_vec()?;
        if status != 200 {
            return Err(refusal(status, &body));
        }
        let answer: SearchAnswer = serde_json::from_slice(&body)?;
        let mut found = answer.found();
        found.sort_by(|a, b| {
            (b.matches_file.cmp(&a.matches_file)).then(b.downloads.cmp(&a.downloads))
        });
        Ok(found)
    }

    /// Opens a session for this user. Blocks.
    pub fn sign_in(&self, username: &str, password: &str) -> Result<Session, Error> {
        let body = serde_json::json!({ "username": username, "password": password });
        let mut response = (self.agent.post(format!("{API}/login")))
            .header("Api-Key", &self.key)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .send(body.to_string())?;
        let status = response.status().as_u16();
        let body = response.body_mut().read_to_vec()?;
        match status {
            200 => Ok(serde_json::from_slice::<LoginAnswer>(&body)?.session()),
            401 => Err(Error::WrongCredentials),
            _ => Err(refusal(status, &body)),
        }
    }

    /// How many files the account may still download today. Free. Blocks.
    pub fn remaining(&self, session: &Session) -> Result<Option<u32>, Error> {
        let url = format!("https://{}/api/v1/infos/user", session.host);
        let mut response = (self.agent.get(&url))
            .header("Api-Key", &self.key)
            .header("Authorization", format!("Bearer {}", session.token))
            .header("Accept", "application/json")
            .call()?;
        let status = response.status().as_u16();
        let body = response.body_mut().read_to_vec()?;
        match status {
            200 => Ok(serde_json::from_slice::<InfoAnswer>(&body)?.remaining()),
            401 => Err(Error::SessionExpired),
            _ => Err(refusal(status, &body)),
        }
    }

    /// Closes the session. Blocks.
    pub fn sign_out(&self, session: &Session) -> Result<(), Error> {
        let url = format!("https://{}/api/v1/logout", session.host);
        let mut response = (self.agent.delete(&url))
            .header("Api-Key", &self.key)
            .header("Authorization", format!("Bearer {}", session.token))
            .call()?;
        let status = response.status().as_u16();
        let body = response.body_mut().read_to_vec()?;
        match status {
            200 | 401 => Ok(()), // closed already
            _ => Err(refusal(status, &body)),
        }
    }

    /// Downloads a file, which counts toward the files of the day: those of
    /// the account if there is a session, else those of the address. Blocks.
    pub fn download(&self, file: FileId, session: Option<&Session>) -> Result<Downloaded, Error> {
        let host = session.map_or(HOST, |session| &session.host);
        let mut request = (self.agent.post(format!("https://{host}/api/v1/download")))
            .header("Api-Key", &self.key)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json");
        if let Some(session) = session {
            request = request.header("Authorization", format!("Bearer {}", session.token));
        }
        let mut response = request.send(format!("{{\"file_id\":{}}}", file.0))?;
        let status = response.status().as_u16();
        let body = response.body_mut().read_to_vec()?;
        if status == 401 && session.is_some() {
            return Err(Error::SessionExpired);
        }
        if status != 200 {
            return Err(refusal(status, &body));
        }
        let answer: DownloadAnswer = serde_json::from_slice(&body)?;
        let mut response = self.agent.get(&answer.link).call()?;
        let status = response.status().as_u16();
        if status != 200 {
            let message = "the file is not there".to_owned();
            return Err(Error::Refused { status, message });
        }
        let bytes = (response.body_mut().with_config())
            .limit(MAX_BYTES)
            .read_to_vec()?;
        Ok(Downloaded {
            name: answer.file_name,
            bytes,
            remaining: answer.remaining.and_then(|left| u32::try_from(left).ok()),
        })
    }
}

/// The query of the URL. The API wants the parameters in alphabetical order
/// and their values in lowercase, or it redirects.
fn parameters(query: &Query) -> String {
    let Query {
        hash,
        title,
        season,
        episode,
        languages,
    } = query;
    let mut languages = languages.clone();
    languages.sort_unstable();
    languages.dedup();
    let parameters = [
        ("episode_number", episode.map(|n| n.to_string())),
        (
            "languages",
            Some(languages.join(",")).filter(|l| !l.is_empty()),
        ),
        ("moviehash", hash.map(|hash| hash.to_string())),
        ("query", title.clone()),
        ("season_number", season.map(|n| n.to_string())),
    ];
    (parameters.into_iter())
        .filter_map(|(name, value)| Some(format!("{name}={}", encode(&value?.to_lowercase()))))
        .collect::<Vec<_>>()
        .join("&")
}

/// Encodes a value of the query, with `+` for spaces as the API prefers.
fn encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b',' => {
                encoded.push(byte as char);
            }
            b' ' => encoded.push('+'),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// What a status other than 200 means.
fn refusal(status: u16, body: &[u8]) -> Error {
    let answer: ErrorAnswer = serde_json::from_slice(body).unwrap_or_default();
    match status {
        401 => Error::AccountRequired,
        406 if answer.remaining == Some(0) || answer.reset_time.is_some() => Error::Quota {
            reset: answer.reset_time,
        },
        429 => Error::TooFast,
        _ => Error::Refused {
            status,
            message: (answer.message.or(answer.errors.into_iter().next()))
                .unwrap_or_else(|| "no reason given".to_owned()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_are_sorted_and_in_lowercase() {
        let query = Query {
            hash: Some(MovieHash::test(0x8e24_5d96_79d3_1e12)),
            title: Some("The Wand & Co".to_owned()),
            season: Some(1),
            episode: Some(4),
            languages: vec!["pt-br", "en", "fr", "en"],
        };
        assert_eq!(
            parameters(&query),
            "episode_number=4&languages=en,fr,pt-br&moviehash=8e245d9679d31e12\
             &query=the+wand+%26+co&season_number=1"
        );
        let title = Query {
            title: Some("Amélie".to_owned()),
            ..Query::default()
        };
        assert_eq!(parameters(&title), "query=am%C3%A9lie");
    }

    #[test]
    fn a_full_quota_is_told_apart() {
        let body = br#"{"requests":6,"remaining":0,"message":"You have downloaded your allowed 5 subtitles for 24h.","reset_time":"07 hours and 30 minutes"}"#;
        let reset = Some("07 hours and 30 minutes".to_owned());
        assert!(matches!(refusal(406, body), Error::Quota { reset: r } if r == reset));
        assert!(matches!(refusal(401, b""), Error::AccountRequired));
        let refused = refusal(403, br#"{"errors":["invalid api key"]}"#);
        assert!(
            matches!(refused, Error::Refused { status: 403, message } if message == "invalid api key")
        );
    }
}
