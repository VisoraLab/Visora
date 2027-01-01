//! The options of playback, and their part of the panel.

use common::settings::{PlaybackSettings, SleepTimer, Visualizer};
use gpui::{AnyElement, Context, IntoElement, ParentElement as _};
use i18n::tr;
use ui::command::Command;
use ui::menu::Item;
use ui::names::Named as _;
use ui::options::{dropdown, row, switch_row, typed_field};
use ui::sleep_timer::Sleep;
use ui::speed::{speed_name, speed_slider};

use crate::player_controls::Slider;
use crate::player_options::{Typed, Typing};
use crate::view::PlayerView;

/// What the panel shows.
pub struct Playback {
    pub settings: PlaybackSettings,
    /// The timer of the settings.
    pub sleep_timer: Option<SleepTimer>,
    pub reversed: bool,
    pub can_reverse: bool,
    pub speed: f64,
    pub typing: Option<Typing>,
}

impl Playback {
    pub fn rows(&self, sleep: &Sleep, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
        let PlaybackSettings {
            subtitle_timeline,
            statistics,
            visualizer,
            ..
        } = self.settings;
        let timer = sleep.timer(self.sleep_timer);
        let timers = SleepTimer::CHOICES.map(|choice| {
            Item::new(choice.name(), Command::SleepTimer(choice)).checked(choice == timer)
        });
        let visualizers = Visualizer::ALL.map(|choice| {
            let command = Command::change(move |settings| settings.playback.visualizer = choice);
            Item::new(choice.name(), command).checked(choice == visualizer)
        });
        vec![
            switch_row(
                tr!("subtitle-timeline"),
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
            switch_row(
                tr!("show-statistics"),
                statistics,
                true,
                cx,
                |view, _, cx| {
                    view.change_settings(cx, |settings| {
                        settings.statistics = !settings.statistics;
                    });
                },
            )
            .into_any_element(),
            switch_row(
                tr!("reverse"),
                self.reversed,
                self.can_reverse,
                cx,
                PlayerView::toggle_reversed,
            )
            .into_any_element(),
            row(tr!("sleep-timer"))
                .child(dropdown(
                    "sleep-timer",
                    sleep.label(self.sleep_timer),
                    move |_| timers.clone().into(),
                    cx,
                ))
                .into_any_element(),
            row(tr!("audio-visualizer"))
                .child(dropdown(
                    "visualizer",
                    visualizer.name(),
                    move |_| visualizers.clone().into(),
                    cx,
                ))
                .into_any_element(),
            row(tr!("speed"))
                .child(typed_field(
                    "speed",
                    Typed::Speed,
                    speed_name(self.speed),
                    self.typing.as_ref(),
                    cx,
                ))
                .into_any_element(),
            speed_slider(Slider::Speed, self.speed, cx).into_any_element(),
        ]
    }
}
