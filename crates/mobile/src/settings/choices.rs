//! The pages where one value of a setting is chosen among several, or several
//! languages among all.

use std::sync::Arc;

use common::language::Language;
use common::settings::{AwakeUnread, Color, FontSize, Outline, Settings, SleepTimer, Speakers};
use gpui::SharedString;

use ui::fonts::DEFAULT_FONT;
use ui::online_subtitles::languages_name;
use ui::options::Unset;
use ui::speed::{SPEEDS, speed_name};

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
    pub fn title(self) -> &'static str {
        match self {
            Self::SleepTimer => "Sleep Timer",
            Self::HoldSpeed => "Hold to Change the Speed",
            Self::Speakers => "Speakers",
            Self::AudioLanguage => "Preferred Audio Language",
            Self::SubtitleLanguage => "Preferred Subtitle Language",
            Self::Font => "Font",
            Self::Size => "Font Size",
            Self::TextColor => "Text Color",
            Self::OutlineColor => "Outline Color",
            Self::Outline => "Outline Thickness",
            Self::SearchLanguages => "Search Languages",
            Self::AwakeUnread => "Stay Awake With No Device",
        }
    }

    /// Under its name, on the page of the section.
    pub fn note(self) -> Option<&'static str> {
        match self {
            Self::HoldSpeed => Some("The speed while a finger is held on the video"),
            Self::AwakeUnread => {
                Some("After the last one leaves, or since sharing started. The screen may turn off")
            }
            _ => None,
        }
    }

    /// The current value, as its line on the page of the section shows it.
    pub fn value(self, settings: &Settings) -> SharedString {
        let subtitles = &settings.subtitles;
        match self {
            Self::SleepTimer => SleepTimer::name(settings.sleep_timer).into(),
            Self::HoldSpeed => speed_name(settings.controls.hold_speed),
            Self::Speakers => settings.audio.stereo.name().into(),
            Self::AudioLanguage => language_name(settings.audio.language, Unset::Original),
            Self::SubtitleLanguage => language_name(subtitles.language, Unset::System),
            Self::Font => (subtitles.font.clone()).map_or(DEFAULT_FONT.into(), SharedString::from),
            Self::Size => subtitles.size.name().into(),
            Self::TextColor => color_name(subtitles.color),
            Self::OutlineColor => color_name(subtitles.outline_color),
            Self::Outline => subtitles.outline.name().into(),
            Self::SearchLanguages => languages_name(&subtitles.search_languages),
            Self::AwakeUnread => settings.sharing.awake_unread.name().into(),
        }
    }

    /// The lines of its page. `fonts` are those of the system.
    pub fn choosables(self, settings: &Settings, fonts: &[SharedString]) -> Vec<Choosable> {
        let subtitles = &settings.subtitles;
        match self {
            Self::SleepTimer => checks(
                SleepTimer::CHOICES.map(|timer| (SleepTimer::name(timer).into(), timer)),
                settings.sleep_timer,
                |settings, timer| settings.sleep_timer = timer,
            ),
            Self::HoldSpeed => checks(
                SPEEDS.map(|speed| (speed_name(speed), speed)),
                settings.controls.hold_speed,
                |settings, speed| settings.controls.hold_speed = speed,
            ),
            Self::Speakers => checks(
                Speakers::ALL.map(|mode| (mode.name().into(), mode)),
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
                    std::iter::once((DEFAULT_FONT.into(), None)).chain(names),
                    subtitles.font.clone(),
                    |settings, font| settings.subtitles.font = font,
                )
            }
            Self::Size => checks(
                FontSize::ALL.map(|size| (size.name().into(), size)),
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
                Outline::ALL.map(|outline| (outline.name().into(), outline)),
                subtitles.outline,
                |settings, outline| settings.subtitles.outline = outline,
            ),
            Self::SearchLanguages => {
                let chosen = &subtitles.search_languages;
                let ranked = Language::all().map(|language| Choosable {
                    name: language.name().into(),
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
                AwakeUnread::ALL.map(|awake| (awake.name().into(), awake)),
                settings.sharing.awake_unread,
                |settings, awake| settings.sharing.awake_unread = awake,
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
    let known = Language::all().map(|language| (language.name().into(), Some(language)));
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
            name: name.into(),
            mark: Mark::Check(color == current),
            swatch: Some(color),
            change: Arc::new(move |settings: &mut Settings| set(settings, color)),
        }
    });
    lines.collect()
}

fn language_name(language: Option<Language>, unset: Unset) -> SharedString {
    language.map_or_else(|| unset.name(), |language| language.name().into())
}

/// Its name if it is one of those offered, else `#RRGGBB`.
fn color_name(color: Color) -> SharedString {
    let offered = theme::SUBTITLE_CHOICES
        .iter()
        .find(|&&(_, known)| Color(known) == color);
    match offered {
        Some((name, _)) => (*name).into(),
        None => color.to_string().into(),
    }
}
