//! What the types of `common` are called in the language of the user: that crate has no texts.

use common::framing::{Crop, Zoom};
use common::language::Language;
use common::settings::{AwakeUnread, FontSize, Outline, SleepTimer, Speakers, Visualizer};
use gpui::SharedString;
use i18n::tr;
use theme::SubtitleColor;

/// A value that the user chooses, as a menu shows it.
pub trait Named {
    fn name(self) -> SharedString;
}

/// A value whose name may not say what it does.
pub trait Explained: Named {
    fn about(self) -> Option<SharedString>;
}

impl Named for Option<SleepTimer> {
    fn name(self) -> SharedString {
        match self {
            None => tr!("off"),
            Some(SleepTimer::After { minutes }) => tr!("minutes", count = minutes),
            Some(SleepTimer::EndOfMedia) => tr!("sleep-timer-end-of-media"),
        }
        .into()
    }
}

impl Named for Visualizer {
    fn name(self) -> SharedString {
        match self {
            Self::Disabled => tr!("disabled"),
            Self::Spectrum => tr!("visualizer-spectrum"),
            Self::Waveform => tr!("visualizer-waveform"),
        }
        .into()
    }
}

impl Named for Speakers {
    fn name(self) -> SharedString {
        match self {
            Self::Stereo => tr!("speakers-stereo"),
            Self::Mono => tr!("speakers-mono"),
            Self::Swapped => tr!("speakers-swapped"),
            Self::Left => tr!("speakers-left"),
            Self::Right => tr!("speakers-right"),
        }
        .into()
    }
}

impl Named for FontSize {
    fn name(self) -> SharedString {
        match self {
            Self::Smallest => tr!("size-smallest"),
            Self::Smaller => tr!("size-smaller"),
            Self::Small => tr!("size-small"),
            Self::Auto => tr!("size-auto"),
            Self::Large => tr!("size-large"),
            Self::Larger => tr!("size-larger"),
        }
        .into()
    }
}

impl Named for Outline {
    fn name(self) -> SharedString {
        match self {
            Self::None => tr!("outline-none"),
            Self::Thin => tr!("outline-thin"),
            Self::Normal => tr!("outline-normal"),
            Self::Thick => tr!("outline-thick"),
        }
        .into()
    }
}

impl Named for AwakeUnread {
    fn name(self) -> SharedString {
        match self {
            Self::No => tr!("stay-awake-no"),
            Self::Minutes(60) => tr!("one-hour"),
            Self::Minutes(minutes) => tr!("minutes", count = minutes),
            Self::Always => tr!("stay-awake-always"),
        }
        .into()
    }
}

impl Named for Zoom {
    fn name(self) -> SharedString {
        match self {
            Self::Fit => tr!("zoom-fit"),
            Self::Fill => tr!("zoom-fill"),
            Self::Quarter => tr!("zoom-quarter"),
            Self::Half => tr!("zoom-half"),
            Self::Original => tr!("zoom-original"),
            Self::Double => tr!("zoom-double"),
        }
        .into()
    }
}

impl Explained for Zoom {
    fn about(self) -> Option<SharedString> {
        match self {
            Self::Fit => Some(tr!("zoom-fit-about").into()),
            Self::Fill => Some(tr!("zoom-fill-about").into()),
            Self::Quarter | Self::Half | Self::Original | Self::Double => None,
        }
    }
}

impl Named for Crop {
    fn name(self) -> SharedString {
        match self {
            Self::Bars => tr!("crop-bars").into(),
            Self::Nothing => tr!("crop-none").into(),
            Self::Ratio(ratio) => ratio.name.into(),
        }
    }
}

impl Explained for Crop {
    fn about(self) -> Option<SharedString> {
        match self {
            Self::Bars => Some(tr!("crop-bars-about").into()),
            Self::Nothing => Some(tr!("crop-none-about").into()),
            Self::Ratio(_) => None,
        }
    }
}

impl Named for Language {
    fn name(self) -> SharedString {
        match self.code() {
            "ar" => tr!("language-ar"),
            "cs" => tr!("language-cs"),
            "da" => tr!("language-da"),
            "de" => tr!("language-de"),
            "el" => tr!("language-el"),
            "en" => tr!("language-en"),
            "es" => tr!("language-es"),
            "fi" => tr!("language-fi"),
            "fr" => tr!("language-fr"),
            "he" => tr!("language-he"),
            "hi" => tr!("language-hi"),
            "hu" => tr!("language-hu"),
            "id" => tr!("language-id"),
            "it" => tr!("language-it"),
            "ja" => tr!("language-ja"),
            "ko" => tr!("language-ko"),
            "nl" => tr!("language-nl"),
            "no" => tr!("language-no"),
            "pl" => tr!("language-pl"),
            "pt" => tr!("language-pt"),
            "ro" => tr!("language-ro"),
            "ru" => tr!("language-ru"),
            "sv" => tr!("language-sv"),
            "th" => tr!("language-th"),
            "tr" => tr!("language-tr"),
            "uk" => tr!("language-uk"),
            "vi" => tr!("language-vi"),
            "zh" => tr!("language-zh"),
            // Added to `common` without a text.
            _ => return self.english_name().into(),
        }
        .into()
    }
}

/// The name of one of [`theme::SUBTITLE_CHOICES`].
pub fn color_name(color: SubtitleColor) -> SharedString {
    match color {
        SubtitleColor::White => tr!("color-white"),
        SubtitleColor::LightGray => tr!("color-light-gray"),
        SubtitleColor::Yellow => tr!("color-yellow"),
        SubtitleColor::Orange => tr!("color-orange"),
        SubtitleColor::Green => tr!("color-green"),
        SubtitleColor::Cyan => tr!("color-cyan"),
        SubtitleColor::DarkGray => tr!("color-dark-gray"),
        SubtitleColor::Black => tr!("color-black"),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_a_text() {
        for language in Language::all() {
            let text = format!("language-{}", language.code());
            assert!(i18n::has(&text), "{text}");
        }
    }
}
