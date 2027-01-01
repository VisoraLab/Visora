//! The options of the sound, and their part of the panel.

use common::language::Language;
use common::settings::{AudioSettings, Speakers};
use gpui::{
    AnyElement, App, Context, Div, IntoElement, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _,
};
use i18n::tr;
use ui::command::Command;
use ui::menu::Item;
use ui::names::Named as _;
use ui::options::{self, row, section, separator};

use crate::player_controls::Slider;
use crate::player_options::{self, Typed, Typing};
use crate::view::PlayerView;

/// What the panel shows.
pub struct AudioOptions {
    pub settings: AudioSettings,
    /// Only for this media, in seconds. `None` if it cannot be changed.
    pub delay: Option<f64>,
    pub typing: Option<Typing>,
}

impl AudioOptions {
    pub fn rows(&self, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
        let AudioSettings {
            language, stereo, ..
        } = self.settings;
        vec![
            section(tr!("defaults")).into_any_element(),
            row(tr!("audio-language"))
                .child(options::language(
                    "audio-language",
                    language,
                    options::Unset::Original,
                    audio_language,
                    cx,
                ))
                .into_any_element(),
            row(tr!("stereo-mode"))
                .child(options::dropdown(
                    "stereo-mode",
                    stereo.name(),
                    move |_: &App| stereo_modes(stereo),
                    cx,
                ))
                .into_any_element(),
            separator().into_any_element(),
            section(tr!("synchronization")).into_any_element(),
            self.synchronization(cx).into_any_element(),
        ]
    }

    fn synchronization(&self, cx: &mut Context<PlayerView>) -> Div {
        let delay = self.delay.unwrap_or_default();
        div()
            .when(self.delay.is_none(), |group| group.opacity(0.5))
            .child(row(tr!("audio-track-delay")).child(options::typed_field(
                "audio-delay",
                Typed::AudioDelay,
                player_options::delay_text(delay),
                self.typing.as_ref(),
                cx,
            )))
            .child(player_options::delay_slider(Slider::AudioDelay, delay, cx))
    }
}

/// Chooses the language of the sound.
pub fn audio_language(language: Option<Language>) -> Command {
    Command::change(move |settings| settings.audio.language = language)
}

fn stereo_modes(current: Speakers) -> Vec<Item> {
    let choice = |mode: Speakers| {
        let command = Command::change(move |settings| settings.audio.stereo = mode);
        Item::new(mode.name(), command).checked(mode == current)
    };
    Speakers::ALL.map(choice).into()
}
