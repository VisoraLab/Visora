//! The pages where one value of a setting is chosen among several, or several
//! languages among all.

use std::sync::Arc;

use common::language::Language;
use common::settings::{AwakeUnread, Color, FontSize, Outline, Settings, SleepTimer, Speakers};
use gpui::SharedString;

use i18n::tr;
use ui::fonts::default_font;
use ui::names::{self, Named as _};
use ui::online_subtitles::languages_name;
use ui::options::Unset;
use ui::speed::{SPEEDS, speed_name};
use ui::translation;

/// A setting whose value is chosen on a page of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    SleepTimer,
    /// That of playback while a finger is held on the video.
    HoldSpeed,
    Speakers,
    AudioLanguage,
    SubtitleLanguage,
    Font,
    Size,
    TextColor,
    OutlineColor,
    Outline,
    /// Several at once, in order.
    SearchLanguages,
    AwakeUnread,
    /// That of the interface.
    Language,
}

/// What a tap on a line of a choice does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// The current value or not: a tap chooses it and goes back.
    Check(bool),
    /// Its place among the chosen ones, from 1: a tap gives or takes it away and the
    /// page stays.
    Rank(Option<usize>),
}

/// A line of a choice.
pub struct Choosable {
    pub name: SharedString,
    pub mark: Mark,
    /// The colour itself, beside its name.
    pub swatch: Option<Color>,
    pub change: Arc<dyn Fn(&mut Settings) + Send + Sync>,
}

impl Choice {
    pub fn title(self) -> String {
        match self {
            Self::SleepTimer => tr!("sleep-timer"),
            Self::HoldSpeed => tr!("hold-speed"),
            Self::Speakers => tr!("speakers"),
            Self::AudioLanguage => tr!("preferred-audio-language"),
            Self::SubtitleLanguage => tr!("preferred-subtitle-language"),
            Self::Font => tr!("font"),
            Self::Size => tr!("font-size"),
            Self::TextColor => tr!("text-color"),
            Self::OutlineColor => tr!("outline-color"),
            Self::Outline => tr!("outline-thickness"),
            Self::SearchLanguages => tr!("search-languages"),
            Self::AwakeUnread => tr!("stay-awake"),
            Self::Language => tr!("interface-language-of-app"),
        }
    }

    /// Under its name, on the page of the section.
    pub fn note(self) -> Option<String> {
        match self {
            Self::HoldSpeed => Some(tr!("hold-speed-about-phone")),
            Self::AwakeUnread => Some(tr!("stay-awake-about")),
            _ => None,
        }
    }

    /// The current value, as its line on the page of the section shows it.
    pub fn value(self, settings: &Settings) -> SharedString {
        let subtitles = &settings.subtitles;
        match self {
            Self::SleepTimer => settings.sleep_timer.name(),
            Self::HoldSpeed => speed_name(settings.controls.hold_speed),
            Self::Speakers => settings.audio.stereo.name(),
            Self::AudioLanguage => language_name(settings.audio.language, Unset::Original),
            Self::SubtitleLanguage => language_name(subtitles.language, Unset::System),
            Self::Font => (subtitles.font.clone()).map_or_else(default_font, SharedString::from),
            Self::Size => subtitles.size.name(),
            Self::TextColor => color_name(subtitles.color),
            Self::OutlineColor => color_name(subtitles.outline_color),
            Self::Outline => subtitles.outline.name(),
            Self::SearchLanguages => languages_name(&subtitles.search_languages),
            Self::AwakeUnread => settings.sharing.awake_unread.name(),
            Self::Language => (translation::choices().into_iter())
                .find(|(_, language)| *language == settings.window.language)
                .map(|(name, _)| name)
                .unwrap_or_default(),
        }
    }

    /// The lines of its page. `fonts` are those of the system.
    pub fn choosables(self, settings: &Settings, fonts: &[SharedString]) -> Vec<Choosable> {
        let subtitles = &settings.subtitles;
        match self {
            Self::SleepTimer => checks(
                SleepTimer::CHOICES.map(|timer| (timer.name(), timer)),
                settings.sleep_timer,
                |settings, timer| settings.sleep_timer = timer,
            ),
            Self::HoldSpeed => checks(
                SPEEDS.map(|speed| (speed_name(speed), speed)),
                settings.controls.hold_speed,
                |settings, speed| settings.controls.hold_speed = speed,
            ),
            Self::Speakers => checks(
                Speakers::ALL.map(|mode| (mode.name(), mode)),
                settings.audio.stereo,
                |settings, mode| settings.audio.stereo = mode,
            ),
            Self::AudioLanguage => languages(
                settings.audio.language,
                Unset::Original,
                |settings, language| settings.audio.language = language,
            ),
            Self::SubtitleLanguage => {
                languages(subtitles.language, Unset::System, |settings, language| {
                    settings.subtitles.language = language
                })
            }
            Self::Font => {
                let names =
                    (fonts.iter()).map(|name| (name.clone(), Some(Arc::from(name.as_ref()))));
                checks(
                    std::iter::once((default_font(), None)).chain(names),
                    subtitles.font.clone(),
                    |settings, font| settings.subtitles.font = font,
                )
            }
            Self::Size => checks(
                FontSize::ALL.map(|size| (size.name(), size)),
                subtitles.size,
                |settings, size| settings.subtitles.size = size,
            ),
            Self::TextColor => colors(subtitles.color, |settings, color| {
                settings.subtitles.color = color
            }),
            Self::OutlineColor => colors(subtitles.outline_color, |settings, color| {
                settings.subtitles.outline_color = color
            }),
            Self::Outline => checks(
                Outline::ALL.map(|outline| (outline.name(), outline)),
                subtitles.outline,
                |settings, outline| settings.subtitles.outline = outline,
            ),
            Self::SearchLanguages => {
                let chosen = &subtitles.search_languages;
                let ranked = Language::all().map(|language| Choosable {
                    name: language.name(),
                    mark: Mark::Rank(
                        (chosen.iter())
                            .position(|known| *known == language)
                            .map(|rank| rank + 1),
                    ),
                    swatch: None,
                    change: Arc::new(move |settings: &mut Settings| {
                        settings.subtitles.toggle_search_language(language)
                    }),
                });
                ranked.collect()
            }
            Self::AwakeUnread => checks(
                AwakeUnread::ALL.map(|awake| (awake.name(), awake)),
                settings.sharing.awake_unread,
                |settings, awake| settings.sharing.awake_unread = awake,
            ),
            Self::Language => checks(
                translation::choices(),
                settings.window.language,
                |settings, language| settings.window.language = language,
            ),
        }
    }
}

/// One line per value, the current one checked.
fn checks<T: Clone + PartialEq + Send + Sync + 'static>(
    values: impl IntoIterator<Item = (SharedString, T)>,
    current: T,
    set: fn(&mut Settings, T),
) -> Vec<Choosable> {
    let lines = values.into_iter().map(|(name, value)| Choosable {
        name,
        mark: Mark::Check(value == current),
        swatch: None,
        change: Arc::new(move |settings: &mut Settings| set(settings, value.clone())),
    });
    lines.collect()
}

/// What `unset` means first, then every language.
fn languages(
    current: Option<Language>,
    unset: Unset,
    set: fn(&mut Settings, Option<Language>),
) -> Vec<Choosable> {
    let known = Language::all().map(|language| (language.name(), Some(language)));
    checks(
        std::iter::once((unset.name(), None)).chain(known),
        current,
        set,
    )
}

/// The colours offered, as on the desktop.
fn colors(current: Color, set: fn(&mut Settings, Color)) -> Vec<Choosable> {
    let lines = theme::SUBTITLE_CHOICES.iter().map(|&(name, color)| {
        let color = Color(color);
        Choosable {
            name: names::color_name(name),
            mark: Mark::Check(color == current),
            swatch: Some(color),
            change: Arc::new(move |settings: &mut Settings| set(settings, color)),
        }
    });
    lines.collect()
}

fn language_name(language: Option<Language>, unset: Unset) -> SharedString {
    language.map_or_else(|| unset.name(), |language| language.name())
}

/// Its name if it is one of those offered, else `#RRGGBB`.
fn color_name(color: Color) -> SharedString {
    let offered = theme::SUBTITLE_CHOICES
        .iter()
        .find(|&&(_, known)| Color(known) == color);
    match offered {
        Some((name, _)) => names::color_name(*name),
        None => color.to_string().into(),
    }
}
