//! What the name of a video file says of what it is.

use std::path::Path;

/// Words of a release name after the title: quality, source, encoding.
const TAGS: [&str; 22] = [
    "480p", "576p", "720p", "1080p", "1080i", "2160p", "4k", "uhd", "bluray", "bdrip", "brrip",
    "dvdrip", "webrip", "web-dl", "webdl", "web", "hdtv", "x264", "x265", "h264", "hevc", "remux",
];

/// The film or the episode a file is, as far as its name tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guess {
    /// That of the film or of the series, in lowercase.
    pub title: String,
    pub season: Option<u32>,
    pub episode: Option<u32>,
}

impl Guess {
    /// From names such as `Show.S01E04.1080p.WEB.mkv` or `Film (2019).mkv`.
    pub fn of(media: &Path) -> Self {
        let stem = media.file_stem().unwrap_or_default().to_string_lossy();
        let words = stem.to_lowercase().replace(['.', '_'], " ");
        let words: Vec<_> = words.split_whitespace().collect();
        let (mut season, mut episode) = (None, None);
        let mut title = Vec::new();
        // A year or a tag ends the title, but the episode may come after:
        // `Show (2018) - S03E02`.
        let mut title_ended = false;
        for (index, word) in words.iter().enumerate() {
            if let Some((s, e)) = episode_of(word) {
                (season, episode) = (Some(s), Some(e));
                break;
            }
            if title_ended {
                continue;
            }
            // `Anime - 05`
            let next = words.get(index + 1).and_then(|next| number(next));
            if *word == "-" && next.is_some() {
                episode = next;
                break;
            }
            // `[Group] Title`
            if word.starts_with('[') && title.is_empty() {
                continue;
            }
            let bare = word.trim_matches(|c| matches!(c, '(' | ')' | '[' | ']'));
            let is_year = bare.len() == 4
                && bare
                    .parse::<u32>()
                    .is_ok_and(|year| (1900..2100).contains(&year));
            // A film may be named after a year: "1917".
            if (is_year && index > 0) || TAGS.contains(&bare) || word.starts_with('[') {
                title_ended = true;
                continue;
            }
            title.push(*word);
        }
        let title = match title.is_empty() {
            true => words.join(" "),
            false => title.join(" "),
        };
        let title = title.trim_end_matches([' ', '-']).to_owned();
        Self {
            title,
            season,
            episode,
        }
    }
}

/// The season and the episode in `s01e04` or `1x04`.
fn episode_of(word: &str) -> Option<(u32, u32)> {
    let (season, episode) = match word.strip_prefix('s') {
        Some(rest) => rest.split_once('e')?,
        None => word.split_once('x')?,
    };
    // `s01e04e05`: the first episode.
    let episode = episode.split('e').next()?;
    Some((number(season)?, number(episode)?))
}

/// A number of one to three digits.
fn number(text: &str) -> Option<u32> {
    let is_number = (1..=3).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
    is_number.then(|| text.parse().ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guess(name: &str) -> (String, Option<u32>, Option<u32>) {
        let Guess {
            title,
            season,
            episode,
        } = Guess::of(Path::new(name));
        (title, season, episode)
    }

    #[test]
    fn episodes_and_films() {
        let episode = |title: &str, s, e| (title.to_owned(), Some(s), Some(e));
        let film = |title: &str| (title.to_owned(), None, None);
        assert_eq!(
            guess("The.Wand.S01E04.1080p.WEB.x264-GRP.mkv"),
            episode("the wand", 1, 4)
        );
        assert_eq!(
            guess("the wand - 2x10 - finale.mkv"),
            episode("the wand", 2, 10)
        );
        assert_eq!(guess("Show S03E01E02.mkv"), episode("show", 3, 1));
        assert_eq!(
            guess("Campus.Drivers.S01E05.1080p.HEVC.x265-MeGusta[EZTVx.to].mkv"),
            episode("campus drivers", 1, 5)
        );
        assert_eq!(
            guess(
                "Succession (2018) - S03E02 - Mass in Time of War (1080p AMZN WEB-DL x265 Silence).mkv"
            ),
            episode("succession", 3, 2)
        );
        assert_eq!(guess("Some.Film.2019.2160p.mkv"), film("some film"));
        assert_eq!(guess("Some Film (2019).mkv"), film("some film"));
        assert_eq!(guess("1917.2019.BluRay.mkv"), film("1917"));
        let anime = ("anime".to_owned(), None, Some(5));
        assert_eq!(guess("[Group] Anime - 05 [1080p].mkv"), anime);
        assert_eq!(
            guess("Six x Seven.mkv"),
            film("six x seven"),
            "not an episode"
        );
    }
}
