//! The options of subtitles, and their part of the panel.

use engine::subtitles::Timing;
use std::sync::Arc;

use common::settings::{Color, FontSize, Outline, SubtitleChange, SubtitleSettings};
use gpui::{
    AnyElement, App, Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _,
};
use i18n::tr;
use ui::command::Command;
use ui::controls;
use ui::menu::Item;
use ui::names::{Named as _, color_name};
use ui::options::{self, number, place, row, section, separator, value_at};

use crate::player_controls::Slider;
use crate::player_options::{self, Typed, Typing};
use crate::view::PlayerView;

use ui::fonts::{default_font, font_names};

/// The slider of the speed goes that far on both sides of 1. The usual mistakes, between 24, 25 and
/// 23.976 pictures per second, are about 0.04.
const SPEED: f64 = 0.1;

const SPEED_STEP: f64 = 0.001;

const SHORTEST: f64 = 0.5;

const LONGEST: f64 = 3.0;

const DURATION_STEP: f64 = 0.05;

/// Steps of the opacity of the background, in percent.
const OPACITY_STEP: f32 = 10.0;

/// A value that the user can type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleField {
    Delay,
    Speed,
    Duration,
    TextColor,
    OutlineColor,
    Offset,
}

/// A value that the user can slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleSlider {
    Delay,
    Speed,
    Duration,
    Size,
    Outline,
    Background,
}

/// What the user changes in the panel.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Only for this media.
    Timing(TimingChange),
    /// For all of them.
    Settings(SubtitleChange),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimingChange {
    Delay(f64),
    Speed(f64),
    Duration(f64),
}

impl TimingChange {
    pub fn apply(self, timing: Timing) -> Timing {
        match self {
            Self::Delay(delay) => Timing { delay, ..timing },
            Self::Speed(speed) => Timing { speed, ..timing },
            Self::Duration(duration) => Timing { duration, ..timing },
        }
    }
}

impl SubtitleField {
    pub fn text(self, settings: &SubtitleSettings, timing: Timing) -> SharedString {
        match self {
            Self::Delay => return player_options::delay_text(timing.delay),
            Self::Speed => format!("{:.3}x", timing.speed),
            Self::Duration => format!("{:.2}x", timing.duration),
            Self::TextColor => settings.color.to_string(),
            Self::OutlineColor => settings.outline_color.to_string(),
            Self::Offset => format!("{} px", settings.offset),
        }
        .into()
    }

    /// `None` if the text makes no sense there.
    pub fn parse(self, text: &str) -> Option<Edit> {
        let factor = || number(text).filter(|factor| *factor > 0.0);
        Some(match self {
            Self::Delay => Edit::Timing(TimingChange::Delay(number(text)?)),
            Self::Speed => Edit::Timing(TimingChange::Speed(factor()?)),
            Self::Duration => Edit::Timing(TimingChange::Duration(factor()?)),
            Self::TextColor => Edit::Settings(SubtitleChange::Color(text.parse().ok()?)),
            Self::OutlineColor => Edit::Settings(SubtitleChange::OutlineColor(text.parse().ok()?)),
            Self::Offset => Edit::Settings(SubtitleChange::Offset(number(text)?.round() as i32)),
        })
    }
}

impl SubtitleSlider {
    /// What a place of the slider means, from 0 to 1.
    pub fn at(self, place: f32) -> Edit {
        match self {
            Self::Delay => Edit::Timing(TimingChange::Delay(player_options::delay_at(place))),
            Self::Speed => Edit::Timing(TimingChange::Speed(value_at(
                place,
                1.0 - SPEED,
                1.0 + SPEED,
                SPEED_STEP,
            ))),
            Self::Duration => Edit::Timing(TimingChange::Duration(value_at(
                place,
                SHORTEST,
                LONGEST,
                DURATION_STEP,
            ))),
            Self::Size => Edit::Settings(SubtitleChange::Size(step_at(&FontSize::ALL, place))),
            Self::Outline => Edit::Settings(SubtitleChange::Outline(step_at(&Outline::ALL, place))),
            Self::Background => {
                let percent = (place * 100.0 / OPACITY_STEP).round() * OPACITY_STEP;
                Edit::Settings(SubtitleChange::Background(percent as u8))
            }
        }
    }
}

fn step_at<T: Copy>(steps: &[T], place: f32) -> T {
    let last = steps.len() - 1;
    steps[((place * last as f32).round() as usize).min(last)]
}

pub fn place_of<T: PartialEq>(steps: &[T], value: &T) -> f32 {
    let index = steps.iter().position(|step| step == value).unwrap_or(0);
    index as f32 / (steps.len() - 1) as f32
}

/// What the panel shows.
pub struct SubtitleOptions {
    pub settings: SubtitleSettings,
    /// `None` without a media.
    pub timing: Option<Timing>,
    pub typing: Option<Typing>,
}

impl SubtitleOptions {
    pub fn rows(&self, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
        vec![
            section(tr!("defaults")).into_any_element(),
            self.language(cx).into_any_element(),
            separator().into_any_element(),
            section(tr!("synchronization")).into_any_element(),
            self.synchronization(cx).into_any_element(),
            separator().into_any_element(),
            section(tr!("appearance")).into_any_element(),
            self.appearance(cx).into_any_element(),
        ]
    }

    fn language(&self, cx: &mut Context<PlayerView>) -> Div {
        row(tr!("subtitle-language")).child(options::language(
            "subtitle-language",
            self.settings.language,
            options::Unset::System,
            |language| Command::Subtitles(SubtitleChange::Language(language)),
            cx,
        ))
    }

    fn synchronization(&self, cx: &mut Context<PlayerView>) -> Div {
        let Timing {
            delay,
            speed,
            duration,
        } = self.timing.unwrap_or_default();
        div()
            .when(self.timing.is_none(), |group| group.opacity(0.5))
            .child(self.typed_row(tr!("subtitle-track-delay"), SubtitleField::Delay, cx))
            .child(player_options::delay_slider(
                Slider::Subtitles(SubtitleSlider::Delay),
                delay,
                cx,
            ))
            .child(self.typed_row(tr!("subtitle-speed"), SubtitleField::Speed, cx))
            .child(slider(
                SubtitleSlider::Speed,
                controls::track_from(0.5, place(speed, 1.0 - SPEED, 1.0 + SPEED)),
                cx,
            ))
            .child(self.typed_row(tr!("subtitle-duration"), SubtitleField::Duration, cx))
            .child(slider(
                SubtitleSlider::Duration,
                controls::track_from(
                    place(1.0, SHORTEST, LONGEST),
                    place(duration, SHORTEST, LONGEST),
                ),
                cx,
            ))
    }

    fn appearance(&self, cx: &mut Context<PlayerView>) -> Div {
        let SubtitleSettings {
            enabled: _,
            load_files: _,
            language: _,
            font,
            color,
            outline_color,
            offset: _,
            size,
            outline,
            background,
            search_languages: _,
        } = &self.settings;
        div()
            .child(row(tr!("subtitle-font")).child(options::dropdown(
                "subtitle-font",
                font.clone().map_or_else(default_font, SharedString::from),
                {
                    let current = font.clone();
                    move |cx| fonts(current.as_ref(), cx)
                },
                cx,
            )))
            .child(
                self.typed_row(tr!("text-color"), SubtitleField::TextColor, cx)
                    .child(options::swatch(
                        "subtitle-color",
                        color.0,
                        colors(*color, SubtitleChange::Color),
                        cx,
                    )),
            )
            .child(
                self.typed_row(tr!("outline-color"), SubtitleField::OutlineColor, cx)
                    .child(options::swatch(
                        "subtitle-outline-color",
                        outline_color.0,
                        colors(*outline_color, SubtitleChange::OutlineColor),
                        cx,
                    )),
            )
            .child(self.typed_row(tr!("subtitle-offset"), SubtitleField::Offset, cx))
            .child(row(tr!("font-size")).child(size.name()))
            .child(slider(
                SubtitleSlider::Size,
                controls::track(place_of(&FontSize::ALL, size)),
                cx,
            ))
            .child(row(tr!("outline-thickness")).child(outline.name()))
            .child(slider(
                SubtitleSlider::Outline,
                controls::track(place_of(&Outline::ALL, outline)),
                cx,
            ))
            .child(row(tr!("background-opacity")).child(format!("{background} %")))
            .child(slider(
                SubtitleSlider::Background,
                controls::track(place(f64::from(*background), 0.0, 100.0)),
                cx,
            ))
    }

    fn typed_row(&self, name: String, field: SubtitleField, cx: &mut Context<PlayerView>) -> Div {
        row(name.clone()).child(options::typed_field(
            name,
            Typed::Subtitles(field),
            field.text(&self.settings, self.timing.unwrap_or_default()),
            self.typing.as_ref(),
            cx,
        ))
    }
}

pub fn fonts(current: Option<&Arc<str>>, cx: &App) -> Vec<Item> {
    let choice = |name: SharedString, font: Option<SharedString>| {
        let checked = font.as_deref() == current.map(|current| &**current);
        let font = font.map(|font| Arc::from(font.as_ref()));
        Item::new(name, Command::Subtitles(SubtitleChange::Font(font))).checked(checked)
    };
    let known = font_names(cx)
        .into_iter()
        .map(|name| choice(name.clone(), Some(name)));
    std::iter::once(choice(default_font(), None))
        .chain(known)
        .collect()
}

/// The menu of a colour.
pub fn colors(
    current: Color,
    change: fn(Color) -> SubtitleChange,
) -> impl Fn(&App) -> Vec<Item> + 'static {
    move |_| {
        let choices = theme::SUBTITLE_CHOICES.iter().map(|&(name, color)| {
            let color = Color(color);
            Item::new(color_name(name), Command::Subtitles(change(color))).checked(color == current)
        });
        choices.collect()
    }
}

fn slider(kind: SubtitleSlider, look: Div, cx: &mut Context<PlayerView>) -> Div {
    options::slider(Slider::Subtitles(kind), look, cx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_values() {
        let timing = |change| Some(Edit::Timing(change));
        assert_eq!(
            SubtitleField::Delay.parse("-4,5 s"),
            timing(TimingChange::Delay(-4.5))
        );
        assert_eq!(
            SubtitleField::Speed.parse("1.001x"),
            timing(TimingChange::Speed(1.001))
        );
        assert_eq!(SubtitleField::Speed.parse("0"), None);
        assert_eq!(
            SubtitleField::Offset.parse("-12 px"),
            Some(Edit::Settings(SubtitleChange::Offset(-12)))
        );
        assert_eq!(SubtitleField::TextColor.parse("red"), None);
    }

    #[test]
    fn sliders_reach_the_neutral_values() {
        let timing = |slider: SubtitleSlider, place| match slider.at(place) {
            Edit::Timing(change) => change.apply(Timing::default()),
            Edit::Settings(change) => panic!("{change:?}"),
        };
        assert_eq!(timing(SubtitleSlider::Delay, 0.501), Timing::default());
        assert_eq!(timing(SubtitleSlider::Speed, 0.501), Timing::default());
        let normal = place(1.0, SHORTEST, LONGEST) + 0.001;
        assert_eq!(timing(SubtitleSlider::Duration, normal), Timing::default());
        for size in FontSize::ALL {
            let at = SubtitleSlider::Size.at(place_of(&FontSize::ALL, &size));
            assert_eq!(at, Edit::Settings(SubtitleChange::Size(size)));
        }
    }
}
