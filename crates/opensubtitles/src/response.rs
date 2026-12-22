//! What the API answers, as JSON. Every field may be missing or `null`: only
//! what is needed is read, and nothing is trusted to be there.

use serde::Deserialize;

use crate::{FileId, Found, HOST, Rights, Session};

/// The answer to `GET /subtitles`.
#[derive(Debug, Deserialize)]
pub struct SearchAnswer {
    #[serde(default)]
    data: Vec<Subtitle>,
}

#[derive(Debug, Deserialize)]
struct Subtitle {
    attributes: Attributes,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Attributes {
    language: Option<String>,
    release: Option<String>,
    download_count: Option<u64>,
    hearing_impaired: Option<bool>,
    ai_translated: Option<bool>,
    machine_translated: Option<bool>,
    moviehash_match: Option<bool>,
    files: Vec<File>,
}

#[derive(Debug, Deserialize)]
struct File {
    file_id: u64,
    file_name: Option<String>,
}

/// The answer to `POST /download`.
#[derive(Debug, Deserialize)]
pub struct DownloadAnswer {
    /// Where to get the file, for a short time.
    pub link: String,
    pub file_name: Option<String>,
    pub remaining: Option<i64>,
}

/// The answer to `POST /login`.
#[derive(Debug, Deserialize)]
pub struct LoginAnswer {
    token: String,
    /// The server of the account, without `https://`.
    base_url: Option<String>,
    user: Option<User>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct User {
    allowed_downloads: Option<i64>,
    vip: Option<bool>,
}

/// The answer to `GET /infos/user`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct InfoAnswer {
    data: Info,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Info {
    remaining_downloads: Option<i64>,
}

impl InfoAnswer {
    pub fn remaining(&self) -> Option<u32> {
        let Info {
            remaining_downloads,
        } = self.data;
        remaining_downloads.and_then(|left| u32::try_from(left.max(0)).ok())
    }
}

/// The answer to a request that failed.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ErrorAnswer {
    pub message: Option<String>,
    pub errors: Vec<String>,
    pub remaining: Option<i64>,
    pub reset_time: Option<String>,
}

impl LoginAnswer {
    pub fn session(self) -> Session {
        let Self {
            token,
            base_url,
            user,
        } = self;
        let User {
            allowed_downloads,
            vip,
        } = user.unwrap_or_default();
        Session {
            token,
            host: server(base_url.as_deref()),
            rights: Rights {
                downloads: allowed_downloads.and_then(|n| u32::try_from(n).ok()),
                vip: vip.unwrap_or(false),
            },
        }
    }
}

/// The server to send the token to: only one of OpenSubtitles.
fn server(base_url: Option<&str>) -> String {
    let host = base_url.map(|url| {
        let url = url.trim().trim_start_matches("https://");
        url.split('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    });
    let is_theirs =
        |host: &String| host == "opensubtitles.com" || host.ends_with(".opensubtitles.com");
    host.filter(is_theirs).unwrap_or_else(|| HOST.to_owned())
}

impl SearchAnswer {
    /// One for each file: subtitles in several parts, for a film on two CDs,
    /// are as many files.
    pub fn found(self) -> Vec<Found> {
        let mut found = Vec::new();
        for Subtitle { attributes } in self.data {
            let Attributes {
                language,
                release,
                download_count,
                hearing_impaired,
                ai_translated,
                machine_translated,
                moviehash_match,
                files,
            } = attributes;
            for File { file_id, file_name } in files {
                let name = (release.clone().filter(|release| !release.trim().is_empty()))
                    .or(file_name)
                    .unwrap_or_else(|| format!("File {file_id}"));
                found.push(Found {
                    file: FileId(file_id),
                    language: language.clone(),
                    name,
                    downloads: download_count.unwrap_or(0),
                    hearing_impaired: hearing_impaired.unwrap_or(false),
                    machine_translated: ai_translated.unwrap_or(false)
                        || machine_translated.unwrap_or(false),
                    matches_file: moviehash_match.unwrap_or(false),
                });
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_only_goes_to_opensubtitles() {
        let json = r#"{"user": {"allowed_downloads": 1000, "vip": true, "level": "VIP"},
            "base_url": "vip-api.opensubtitles.com", "token": "abc", "status": 200}"#;
        let session = serde_json::from_str::<LoginAnswer>(json).unwrap().session();
        assert_eq!(session.host, "vip-api.opensubtitles.com");
        let rights = Rights {
            downloads: Some(1000),
            vip: true,
        };
        assert_eq!(session.rights, rights);
        assert_eq!(
            server(Some("https://API.opensubtitles.com/")),
            "api.opensubtitles.com"
        );
        assert_eq!(server(Some("evil.com/opensubtitles.com")), HOST);
        assert_eq!(server(Some("notopensubtitles.com")), HOST);
        assert_eq!(server(None), HOST);
    }

    #[test]
    fn reads_what_is_there_and_ignores_the_rest() {
        let json = r#"{
            "total_count": 2, "page": 1,
            "data": [
                {"id": "1", "type": "subtitle", "attributes": {
                    "language": "fr", "release": "Show.S01E04.1080p", "download_count": 120,
                    "hearing_impaired": null, "ai_translated": false, "machine_translated": true,
                    "moviehash_match": true, "uploader": {"name": "someone"},
                    "files": [{"file_id": 7, "cd_number": 1, "file_name": "show.srt"}]
                }},
                {"id": "2", "type": "subtitle", "attributes": {
                    "language": null, "release": " ",
                    "files": [{"file_id": 8, "file_name": "cd1.srt"}, {"file_id": 9}]
                }}
            ]
        }"#;
        let answer: SearchAnswer = serde_json::from_str(json).unwrap();
        let found = answer.found();
        let names: Vec<_> = found.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Show.S01E04.1080p", "cd1.srt", "File 9"]);
        assert_eq!(found[0].file, FileId(7));
        assert!(found[0].matches_file && found[0].machine_translated);
        assert!(!found[0].hearing_impaired);
        assert_eq!(found[1].language, None);
        assert_eq!(found[1].downloads, 0);
    }
}
