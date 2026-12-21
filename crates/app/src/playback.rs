//! The options of playback, and their part of the panel.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use engine::{MAX_SPEED, MIN_SPEED};
use gpui::{
    AnyElement, Bounds, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Task,
    canvas, div, prelude::FluentBuilder as _, px, relative, rgb,
};

use crate::controls::{self, Slider, glyph};
use crate::icons::icon;
use crate::menu::Item;
use crate::settings::{PlaybackSettings, Visualizer};
use crate::shell::Command;
use crate::text_field::TextField;
use crate::view::{PlayerEvent, PlayerView};
use crate::{layout, theme};

/// Those written below the slider.
const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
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
    /// The user is typing a speed.
    pub typing: Option<Entity<TextField>>,
}

impl Playback {
    pub fn rows(&self, sleep: Option<&Sleep>, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
        let PlaybackSettings {
            subtitle_timeline,
            statistics,
            visualizer,
        } = self.settings;
        let timer = sleep.map(|sleep| sleep.timer);
        let timers = SleepTimer::CHOICES.map(|choice| {
            let name = choice.map_or("Off".into(), SleepTimer::name);
            Item::new(name, Command::SleepTimer(choice)).checked(choice == timer)
        });
        let visualizers = Visualizer::ALL.map(|choice| {
            Item::new(choice.name(), Command::Visualizer(choice)).checked(choice == visualizer)
        });
        vec![
            switch_row(
                "Show Subtitle Timeline on Seekbar",
                subtitle_timeline,
                true,
                cx,
                |view, window, cx| {
                    view.change_settings(window, cx, |settings| {
                        settings.subtitle_timeline = !settings.subtitle_timeline;
                    });
                },
            )
            .into_any_element(),
            switch_row(
                "Show Statistics",
                statistics,
                true,
                cx,
                |view, window, cx| {
                    view.change_settings(window, cx, |settings| {
                        settings.statistics = !settings.statistics;
                    });
                },
            )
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
                    timers.into(),
                    cx,
                ))
                .into_any_element(),
            row("Audio Visualizer")
                .child(dropdown(
                    "visualizer",
                    visualizer.name().into(),
                    visualizers.into(),
                    cx,
                ))
                .into_any_element(),
            row("Speed").child(self.speed_field(cx)).into_any_element(),
            speed_slider(self.speed, cx).into_any_element(),
        ]
    }

    /// Shows the speed, and lets the user type another one once clicked.
    fn speed_field(&self, cx: &mut Context<PlayerView>) -> Stateful<Div> {
        field("speed").w(px(64.0)).map(|field| match &self.typing {
            Some(typing) => field.child(typing.clone()),
            None => field
                .cursor_text()
                .on_click(cx.listener(|view, _, window, cx| view.type_speed(window, cx)))
                .child(speed_name(self.speed)),
        })
    }
}

/// `1.25x`
pub fn speed_name(speed: f64) -> SharedString {
    format!("{}x", (speed * 100.0).round() / 100.0).into()
}

/// The speed that the user typed, with or without the final `x`.
pub fn parse_speed(text: &str) -> Option<f64> {
    let number = text.trim().trim_end_matches(['x', 'X', '×']).trim_end();
    let speed: f64 = number.replace(',', ".").parse().ok()?;
    (speed.is_finite() && speed > 0.0).then(|| speed.clamp(MIN_SPEED, MAX_SPEED))
}

/// The speed at a place of the slider, from 0 to 1.
pub fn speed_at(fraction: f32) -> f64 {
    let speed = MIN_SPEED + f64::from(fraction) * (MAX_SPEED - MIN_SPEED);
    ((speed / SPEED_STEP).round() * SPEED_STEP).clamp(MIN_SPEED, MAX_SPEED)
}

fn place_of(speed: f64) -> f32 {
    ((speed - MIN_SPEED) / (MAX_SPEED - MIN_SPEED)) as f32
}

fn row(name: &'static str) -> Div {
    div()
        .min_h(px(36.0))
        .flex()
        .items_center()
        .gap_2()
        .child(div().flex_1().min_w_0().truncate().child(name))
}

/// An option to turn on or off.
fn switch_row(
    name: &'static str,
    on: bool,
    enabled: bool,
    cx: &mut Context<PlayerView>,
    toggle: impl Fn(&mut PlayerView, &mut gpui::Window, &mut Context<PlayerView>) + 'static,
) -> Stateful<Div> {
    row(name)
        .id(name)
        .child(controls::switch(on))
        .map(|row| match enabled {
            true => row
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, window, cx| toggle(view, window, cx))),
            false => row.opacity(0.5),
        })
}

/// A box with a value that the user can change.
fn field(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(28.0))
        .px_2()
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_100))
}

/// Shows `value`, and opens a menu of `items` below once clicked.
fn dropdown(
    id: &'static str,
    value: SharedString,
    items: Vec<Item>,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let bounds = Rc::new(Cell::new(Bounds::default()));
    let measure = canvas(
        {
            let bounds = bounds.clone();
            move |drawn, _, _| bounds.set(drawn)
        },
        |_, (), _, _| {},
    );
    field(id)
        .relative()
        .w(px(144.0))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(PlayerEvent::Choose {
                items: items.clone(),
                at: bounds.get().bottom_left(),
            });
        }))
        .child(measure.absolute().inset_0())
        .child(div().flex_1().min_w_0().truncate().child(value))
        .child(glyph(icon!("chevron-down"), theme::MUTED))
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
