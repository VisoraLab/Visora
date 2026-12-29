//! The options of playback, and their part of the panel.

use std::time::{Duration, Instant};

use common::settings::{PlaybackSettings, Visualizer};
use engine::{MAX_SPEED, MIN_SPEED};
use gpui::{
    AnyElement, Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _, Task,
    div, px, relative, rgb,
};

use crate::controls::{self, Slider};
use crate::layout;
use crate::menu::Item;
use crate::options::{Typed, Typing, dropdown, number, row, switch_row, typed_field};
use crate::shell::Command;
use crate::view::PlayerView;

/// Those written below the slider.
pub const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
/// Speeds chosen with the slider are multiples of this.
const SPEED_STEP: f64 = 0.05;
/// Width of the name of a speed, centred on its place.
const SPEED_LABEL: f32 = 32.0;

/// When to pause without being asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepTimer {
    After {
        minutes: u64,
    },
    /// Instead of playing the next media.
    EndOfMedia,
}

impl SleepTimer {
    const CHOICES: [Option<Self>; 8] = [
        None,
        Some(Self::After { minutes: 15 }),
        Some(Self::After { minutes: 30 }),
        Some(Self::After { minutes: 45 }),
        Some(Self::After { minutes: 60 }),
        Some(Self::After { minutes: 90 }),
        Some(Self::After { minutes: 120 }),
        Some(Self::EndOfMedia),
    ];

    /// How long it lasts, if that is known.
    pub fn duration(self) -> Option<Duration> {
        match self {
            Self::After { minutes } => Some(Duration::from_secs(minutes * 60)),
            Self::EndOfMedia => None,
        }
    }

    fn name(self) -> SharedString {
        match self {
            Self::After { minutes } => format!("{minutes} Minutes").into(),
            Self::EndOfMedia => "End of Media".into(),
        }
    }
}

/// A timer the user has set.
pub struct Sleep {
    pub timer: SleepTimer,
    pub started: Instant,
    /// Pauses in time. `None` if something else does.
    pub _task: Option<Task<()>>,
}

impl Sleep {
    fn left(&self) -> SharedString {
        match self.timer.duration() {
            Some(duration) => {
                let left = duration.saturating_sub(self.started.elapsed());
                format!("{} left", layout::rounded_time(left.as_secs_f64())).into()
            }
            None => self.timer.name(),
        }
    }
}

/// What the panel shows.
pub struct Playback {
    pub settings: PlaybackSettings,
    pub reversed: bool,
    pub can_reverse: bool,
    pub speed: f64,
    pub typing: Option<Typing>,
}

impl Playback {
    pub fn rows(&self, sleep: Option<&Sleep>, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
        let PlaybackSettings {
            subtitle_timeline,
            statistics,
            visualizer,
            ..
        } = self.settings;
        let timer = sleep.map(|sleep| sleep.timer);
        let timers = SleepTimer::CHOICES.map(|choice| {
            let name = choice.map_or("Off".into(), SleepTimer::name);
            Item::new(name, Command::SleepTimer(choice)).checked(choice == timer)
        });
        let visualizers = Visualizer::ALL.map(|choice| {
            let command = Command::change(move |settings| settings.playback.visualizer = choice);
            Item::new(choice.name(), command).checked(choice == visualizer)
        });
        vec![
            switch_row(
                "Show Subtitle Timeline on Seekbar",
                subtitle_timeline,
                true,
                cx,
                |view, _, cx| {
                    view.change_settings(cx, |settings| {
                        settings.subtitle_timeline = !settings.subtitle_timeline;
                    });
                },
            )
            .into_any_element(),
            switch_row("Show Statistics", statistics, true, cx, |view, _, cx| {
                view.change_settings(cx, |settings| {
                    settings.statistics = !settings.statistics;
                });
            })
            .into_any_element(),
            switch_row(
                "Reverse",
                self.reversed,
                self.can_reverse,
                cx,
                PlayerView::toggle_reversed,
            )
            .into_any_element(),
            row("Sleep Timer")
                .child(dropdown(
                    "sleep-timer",
                    sleep.map_or("Off".into(), Sleep::left),
                    move |_| timers.clone().into(),
                    cx,
                ))
                .into_any_element(),
            row("Audio Visualizer")
                .child(dropdown(
                    "visualizer",
                    visualizer.name().into(),
                    move |_| visualizers.clone().into(),
                    cx,
                ))
                .into_any_element(),
            row("Speed")
                .child(typed_field(
                    "speed",
                    Typed::Speed,
                    speed_name(self.speed),
                    self.typing.as_ref(),
                    cx,
                ))
                .into_any_element(),
            speed_slider(self.speed, cx).into_any_element(),
        ]
    }
}

/// The speed after `speed`, among those written below the slider, or the one
/// before. It stays at the ends.
pub fn stepped_speed(speed: f64, faster: bool) -> f64 {
    let next = match faster {
        true => SPEEDS.into_iter().find(|step| *step > speed + 1e-9),
        false => SPEEDS.into_iter().rev().find(|step| *step < speed - 1e-9),
    };
    next.unwrap_or(speed)
}

/// `1.25x`
pub fn speed_name(speed: f64) -> SharedString {
    format!("{}x", (speed * 100.0).round() / 100.0).into()
}

/// The speed that the user typed, with or without the final `x`.
pub fn parse_speed(text: &str) -> Option<f64> {
    number(text)
        .filter(|speed| *speed > 0.0)
        .map(|speed| speed.clamp(MIN_SPEED, MAX_SPEED))
}

/// The speed at a place of the slider, from 0 to 1.
pub fn speed_at(fraction: f32) -> f64 {
    let speed = MIN_SPEED + f64::from(fraction) * (MAX_SPEED - MIN_SPEED);
    ((speed / SPEED_STEP).round() * SPEED_STEP).clamp(MIN_SPEED, MAX_SPEED)
}

fn place_of(speed: f64) -> f32 {
    ((speed - MIN_SPEED) / (MAX_SPEED - MIN_SPEED)) as f32
}

fn speed_slider(speed: f64, cx: &mut Context<PlayerView>) -> Div {
    let done = place_of(speed);
    let labels = SPEEDS.map(|speed| {
        div()
            .absolute()
            .left(relative(place_of(speed)))
            .ml(px(-SPEED_LABEL / 2.0))
            .w(px(SPEED_LABEL))
            .flex()
            .justify_center()
            .child(speed.to_string())
    });
    div()
        // The first and last names go past the ends of the slider.
        .px(px(SPEED_LABEL / 2.0))
        .child(controls::slider(
            Slider::Speed,
            controls::track(done),
            cx.entity(),
        ))
        .child(
            div()
                .relative()
                .h(px(18.0))
                .text_xs()
                .text_color(rgb(theme::MUTED))
                .children(labels),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speed_steps_to_the_next_one_written_and_stays_at_the_ends() {
        assert_eq!(stepped_speed(1.0, true), 1.25);
        assert_eq!(stepped_speed(1.0, false), 0.75);
        // Chosen with the slider, between two.
        assert_eq!(stepped_speed(1.1, true), 1.25);
        assert_eq!(stepped_speed(1.1, false), 1.0);
        assert_eq!(stepped_speed(2.0, true), 2.0);
        assert_eq!(stepped_speed(0.25, false), 0.25);
    }

    #[test]
    fn speeds() {
        assert_eq!(speed_name(1.0), "1x");
        assert_eq!(speed_name(speed_at(place_of(1.15))), "1.15x");
        for speed in SPEEDS {
            assert_eq!(speed_at(place_of(speed)), speed);
        }
        assert_eq!(parse_speed(" 1,5 x "), Some(1.5));
        assert_eq!(parse_speed("9"), Some(MAX_SPEED));
        for wrong in ["", "x", "0", "-1", "NaN", "inf", "fast"] {
            assert_eq!(parse_speed(wrong), None, "{wrong}");
        }
    }
}
