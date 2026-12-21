//! The options of subtitles, and their part of the panel.

use engine::subtitles::Timing;
use gpui::{
    AnyElement, App, Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div,
    prelude::FluentBuilder as _, px, rgb,
};

use crate::controls::{self, Slider};
use crate::language::Language;
use crate::menu::Item;
use crate::options::{self, Typed, Typing, number, row};
use crate::settings::{Color, FontSize, Outline, SubtitleChange, SubtitleSettings};
use crate::shell::Command;
use crate::theme;
use crate::view::PlayerView;

/// The slider of the delay goes that far on both sides, in seconds.
const DELAY: f64 = 10.0;
const DELAY_STEP: f64 = 0.1;
/// The same for the speed, around 1. The usual mistakes, between 24, 25 and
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
            Self::Delay => format!("{:.3} s", timing.delay),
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
        let between = |from: f64, to: f64, step: f64| {
            let value = from + f64::from(place) * (to - from);
            (value / step).round() * step + 0.0 // not -0
        };
        match self {
            Self::Delay => Edit::Timing(TimingChange::Delay(between(-DELAY, DELAY, DELAY_STEP))),
            Self::Speed => Edit::Timing(TimingChange::Speed(between(
                1.0 - SPEED,
                1.0 + SPEED,
                SPEED_STEP,
            ))),
            Self::Duration => Edit::Timing(TimingChange::Duration(between(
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

fn place_of<T: PartialEq>(steps: &[T], value: &T) -> f32 {
    let index = steps.iter().position(|step| step == value).unwrap_or(0);
    index as f32 / (steps.len() - 1) as f32
}

/// The place of a value on a slider, at its end if it is further.
fn place(value: f64, from: f64, to: f64) -> f32 {
    ((value - from) / (to - from)).clamp(0.0, 1.0) as f32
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
            section("Defaults").into_any_element(),
            self.language(cx).into_any_element(),
            separator().into_any_element(),
            section("Synchronization").into_any_element(),
            self.synchronization(cx).into_any_element(),
            separator().into_any_element(),
            section("Appearance").into_any_element(),
            self.appearance(cx).into_any_element(),
        ]
    }

    fn language(&self, cx: &mut Context<PlayerView>) -> Div {
        const AUTO: &str = "Auto"; // what the media asks for
        let current = self.settings.language;
        let items = move |_: &App| {
            let choice = |name, language| {
                Item::new(name, Command::Subtitles(SubtitleChange::Language(language)))
                    .checked(language == current)
            };
            let known = Language::all().map(|language| choice(language.name(), Some(language)));
            std::iter::once(choice(AUTO, None)).chain(known).collect()
        };
        row("Subtitle Language").child(options::dropdown(
            "subtitle-language",
            current.map_or(AUTO, Language::name).into(),
            items,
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
            .child(self.typed_row("Subtitle Track Delay", SubtitleField::Delay, cx))
            .child(slider(
                SubtitleSlider::Delay,
                controls::track_from(0.5, place(delay, -DELAY, DELAY)),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .children(["-10 s", "0 s", "+10 s"]),
            )
            .child(self.typed_row("Subtitle Speed", SubtitleField::Speed, cx))
            .child(slider(
                SubtitleSlider::Speed,
                controls::track_from(0.5, place(speed, 1.0 - SPEED, 1.0 + SPEED)),
                cx,
            ))
            .child(self.typed_row("Subtitle Duration Factor", SubtitleField::Duration, cx))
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
            language: _,
            font,
            color,
            outline_color,
            offset: _,
            size,
            outline,
            background,
        } = &self.settings;
        div()
            .child(row("Subtitle Font").child(options::dropdown(
                "subtitle-font",
                font.clone().unwrap_or(DEFAULT_FONT.into()),
                {
                    let current = font.clone();
                    move |cx| fonts(current.as_ref(), cx)
                },
                cx,
            )))
            .child(
                self.typed_row("Text Color", SubtitleField::TextColor, cx)
                    .child(options::swatch(
                        "subtitle-color",
                        color.0,
                        colors(*color, SubtitleChange::Color),
                        cx,
                    )),
            )
            .child(
                self.typed_row("Outline Color", SubtitleField::OutlineColor, cx)
                    .child(options::swatch(
                        "subtitle-outline-color",
                        outline_color.0,
                        colors(*outline_color, SubtitleChange::OutlineColor),
                        cx,
                    )),
            )
            .child(self.typed_row("Subtitle Offset", SubtitleField::Offset, cx))
            .child(row("Font Size").child(size.name()))
            .child(slider(
                SubtitleSlider::Size,
                controls::track(place_of(&FontSize::ALL, size)),
                cx,
            ))
            .child(row("Outline Thickness").child(outline.name()))
            .child(slider(
                SubtitleSlider::Outline,
                controls::track(place_of(&Outline::ALL, outline)),
                cx,
            ))
            .child(row("Background Opacity").child(format!("{background} %")))
            .child(slider(
                SubtitleSlider::Background,
                controls::track(place(f64::from(*background), 0.0, 100.0)),
                cx,
            ))
    }

    fn typed_row(
        &self,
        name: &'static str,
        field: SubtitleField,
        cx: &mut Context<PlayerView>,
    ) -> Div {
        row(name).child(options::typed_field(
            name,
            Typed::Subtitles(field),
            field.text(&self.settings, self.timing.unwrap_or_default()),
            self.typing.as_ref(),
            cx,
        ))
    }
}

/// The font of the application.
const DEFAULT_FONT: &str = "Default";

fn fonts(current: Option<&SharedString>, cx: &App) -> Vec<Item> {
    let choice = |name: SharedString, font: Option<SharedString>| {
        let checked = font.as_ref() == current;
        Item::new(name, Command::Subtitles(SubtitleChange::Font(font))).checked(checked)
    };
    let mut names = cx.text_system().all_font_names();
    names.retain(|name| !name.starts_with('.')); // private to the system
    names.sort_by_cached_key(|name| name.to_lowercase());
    names.dedup();
    let known = names.into_iter().map(|name| {
        let name = SharedString::from(name);
        choice(name.clone(), Some(name))
    });
    std::iter::once(choice(DEFAULT_FONT.into(), None))
        .chain(known)
        .collect()
}

fn colors(
    current: Color,
    change: fn(Color) -> SubtitleChange,
) -> impl Fn(&App) -> Vec<Item> + 'static {
    move |_| {
        let choices = theme::SUBTITLE_CHOICES.iter().map(|&(name, color)| {
            let color = Color(color);
            Item::new(name, Command::Subtitles(change(color))).checked(color == current)
        });
        choices.collect()
    }
}

fn section(name: &'static str) -> Div {
    div()
        .h(px(32.0))
        .flex()
        .items_center()
        .text_color(rgb(theme::MUTED))
        .child(name)
}

fn separator() -> Div {
    div().h(px(1.0)).my_2().bg(rgb(theme::BORDER))
}

fn slider(kind: SubtitleSlider, look: Div, cx: &mut Context<PlayerView>) -> Div {
    // The mark goes past the ends.
    div()
        .px_2()
        .child(controls::slider(Slider::Subtitles(kind), look, cx.entity()))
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
