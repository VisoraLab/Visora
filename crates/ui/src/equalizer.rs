//! Known ways to set the equalizer.

use common::settings::EqualizerSettings;
use i18n::tr;

use crate::icons::icon;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Flat,
    Classical,
    Club,
    Dance,
    FullBass,
    FullBassAndTreble,
    FullTreble,
    Headphones,
    LargeHall,
    Live,
    Party,
    Pop,
    Reggae,
    Rock,
    Ska,
    Soft,
    SoftRock,
    Techno,
}

impl Preset {
    pub const ALL: [Self; 18] = [
        Self::Flat,
        Self::Classical,
        Self::Club,
        Self::Dance,
        Self::FullBass,
        Self::FullBassAndTreble,
        Self::FullTreble,
        Self::Headphones,
        Self::LargeHall,
        Self::Live,
        Self::Party,
        Self::Pop,
        Self::Reggae,
        Self::Rock,
        Self::Ska,
        Self::Soft,
        Self::SoftRock,
        Self::Techno,
    ];

    /// The one with these values. `None` if the user changed them.
    pub fn of(settings: &EqualizerSettings) -> Option<Self> {
        (Self::ALL.into_iter()).find(|preset| preset.settings().values() == settings.values())
    }

    pub fn name(self) -> String {
        match self {
            Self::Flat => tr!("preset-flat"),
            Self::Classical => tr!("preset-classical"),
            Self::Club => tr!("preset-club"),
            Self::Dance => tr!("preset-dance"),
            Self::FullBass => tr!("preset-full-bass"),
            Self::FullBassAndTreble => tr!("preset-full-bass-and-treble"),
            Self::FullTreble => tr!("preset-full-treble"),
            Self::Headphones => tr!("preset-headphones"),
            Self::LargeHall => tr!("preset-large-hall"),
            Self::Live => tr!("preset-live"),
            Self::Party => tr!("preset-party"),
            Self::Pop => tr!("preset-pop"),
            Self::Reggae => tr!("preset-reggae"),
            Self::Rock => tr!("preset-rock"),
            Self::Ska => tr!("preset-ska"),
            Self::Soft => tr!("preset-soft"),
            Self::SoftRock => tr!("preset-soft-rock"),
            Self::Techno => tr!("preset-techno"),
        }
    }

    /// The shape of its curve.
    pub fn icon(self) -> &'static [u8] {
        match self {
            Self::Flat => icon!("eq"),
            Self::Classical => icon!("eq-classical"),
            Self::Club => icon!("eq-club"),
            Self::Dance => icon!("eq-dance"),
            Self::FullBass => icon!("eq-full-bass"),
            Self::FullBassAndTreble => icon!("eq-full-bass-and-treble"),
            Self::FullTreble => icon!("eq-full-treble"),
            Self::Headphones => icon!("eq-headphones"),
            Self::LargeHall => icon!("eq-large-hall"),
            Self::Live => icon!("eq-live"),
            Self::Party => icon!("eq-party"),
            Self::Pop => icon!("eq-pop"),
            Self::Reggae => icon!("eq-reggae"),
            Self::Rock => icon!("eq-rock"),
            Self::Ska => icon!("eq-ska"),
            Self::Soft => icon!("eq-soft"),
            Self::SoftRock => icon!("eq-soft-rock"),
            Self::Techno => icon!("eq-techno"),
        }
    }

    /// Those of VLC.
    fn bands(self) -> [f32; 10] {
        match self {
            Self::Flat => [0.0; 10],
            Self::Classical => [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -7.2, -7.2, -7.2, -9.6],
            Self::Club => [0.0, 0.0, 8.0, 5.6, 5.6, 5.6, 3.2, 0.0, 0.0, 0.0],
            Self::Dance => [9.6, 7.2, 2.4, 0.0, 0.0, -5.6, -7.2, -7.2, 0.0, 0.0],
            Self::FullBass => [-8.0, 9.6, 9.6, 5.6, 1.6, -4.0, -8.0, -10.4, -11.2, -11.2],
            Self::FullBassAndTreble => [7.2, 5.6, 0.0, -7.2, -4.8, 1.6, 8.0, 11.2, 12.0, 12.0],
            Self::FullTreble => [-9.6, -9.6, -9.6, -4.0, 2.4, 11.2, 16.0, 16.0, 16.0, 16.8],
            Self::Headphones => [4.8, 11.2, 5.6, -3.2, -2.4, 1.6, 4.8, 9.6, 12.8, 14.4],
            Self::LargeHall => [10.4, 10.4, 5.6, 5.6, 0.0, -4.8, -4.8, -4.8, 0.0, 0.0],
            Self::Live => [-4.8, 0.0, 4.0, 5.6, 5.6, 5.6, 4.0, 2.4, 2.4, 2.4],
            Self::Party => [7.2, 7.2, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 7.2, 7.2],
            Self::Pop => [-1.6, 4.8, 7.2, 8.0, 5.6, 0.0, -2.4, -2.4, -1.6, -1.6],
            Self::Reggae => [0.0, 0.0, 0.0, -5.6, 0.0, 6.4, 6.4, 0.0, 0.0, 0.0],
            Self::Rock => [8.0, 4.8, -5.6, -8.0, -3.2, 4.0, 8.8, 11.2, 11.2, 11.2],
            Self::Ska => [-2.4, -4.8, -4.0, 0.0, 4.0, 5.6, 8.8, 9.6, 11.2, 9.6],
            Self::Soft => [4.8, 1.6, 0.0, -2.4, 0.0, 4.0, 8.0, 9.6, 11.2, 12.0],
            Self::SoftRock => [4.0, 4.0, 2.4, 0.0, -4.0, -5.6, -3.2, 0.0, 2.4, 8.8],
            Self::Techno => [8.0, 5.6, 0.0, -5.6, -4.8, 0.0, 8.0, 9.6, 9.6, 8.8],
        }
    }

    pub fn settings(self) -> EqualizerSettings {
        let bands = self.bands();
        let highest = bands.iter().fold(0f32, |highest, band| highest.max(*band));
        EqualizerSettings {
            enabled: true,
            // Room for the bands, without making the sound much quieter: it is
            // rarely loud everywhere at once.
            preamp: (-highest / 2.0 * 10.0).round() / 10.0,
            bands,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_recognized_once_saved() {
        for preset in Preset::ALL {
            let text = serde_json::to_string(&preset.settings()).unwrap();
            let mut read: EqualizerSettings = serde_json::from_str(&text).unwrap();
            assert_eq!(Preset::of(&read), Some(preset));
            read.bands[3] += 0.1;
            assert_eq!(Preset::of(&read), None);
        }
    }
}
