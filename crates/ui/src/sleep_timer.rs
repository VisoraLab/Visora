//! The sleep timer of the player: that of the settings, or the one the user chose
//! there, which is only kept in memory.

use std::time::{Duration, Instant};

use common::settings::SleepTimer;
use gpui::SharedString;
use i18n::tr;

use crate::layout;
use crate::names::Named as _;

/// The timer of a player, which pauses when [`Self::left`] is over.
#[derive(Default)]
pub struct Sleep {
    /// What the user chose in the player, `Some(None)` for no timer. Without it, the
    /// settings decide.
    chosen: Option<Option<SleepTimer>>,
    running: Option<Running>,
}

struct Running {
    timer: SleepTimer,
    started: Instant,
}

impl Running {
    fn new(timer: SleepTimer) -> Self {
        Self {
            timer,
            started: Instant::now(),
        }
    }
}

impl Sleep {
    /// Starts `timer` now, or none, whatever the settings say.
    pub fn choose(&mut self, timer: Option<SleepTimer>) {
        self.chosen = Some(timer);
        self.running = timer.map(Running::new);
    }

    /// Follows the timer of the settings, which counts from when playback started or
    /// went on. Returns whether what runs changed.
    pub fn follow(&mut self, setting: Option<SleepTimer>, playing: bool) -> bool {
        if self.chosen.is_some() {
            return false;
        }
        let wanted = setting.filter(|_| playing);
        let changed = wanted != self.running.as_ref().map(|running| running.timer);
        if changed {
            self.running = wanted.map(Running::new);
        }
        changed
    }

    /// Done, or given up: the settings decide for what plays next.
    pub fn finish(&mut self) {
        *self = Self::default();
    }

    /// What the user chose, or else that of the settings, even if it is not running.
    pub fn timer(&self, setting: Option<SleepTimer>) -> Option<SleepTimer> {
        self.chosen.unwrap_or(setting)
    }

    pub fn ends_with_media(&self) -> bool {
        (self.running.as_ref()).is_some_and(|running| running.timer == SleepTimer::EndOfMedia)
    }

    /// How long until it pauses. `None` if it does not run, or waits for the end of
    /// the media.
    pub fn left(&self) -> Option<Duration> {
        let Running { timer, started } = self.running.as_ref()?;
        Some(timer.duration()?.saturating_sub(started.elapsed()))
    }

    /// The time left, or the name of the timer.
    pub fn label(&self, setting: Option<SleepTimer>) -> SharedString {
        match self.left() {
            Some(left) => {
                let time = layout::rounded_time(left.as_secs_f64());
                tr!("sleep-timer-left", time = time).into()
            }
            None => self.timer(setting).name(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_of_the_player_passes_before_the_settings() {
        let setting = Some(SleepTimer::After { minutes: 30 });
        let mut sleep = Sleep::default();
        assert!(!sleep.follow(setting, false), "nothing plays");
        assert!(sleep.follow(setting, true));
        assert!(!sleep.follow(setting, true), "it goes on");
        assert!(sleep.left().is_some());
        assert!(
            sleep.follow(setting, false),
            "paused, it starts again later"
        );
        assert!(sleep.left().is_none());

        sleep.choose(None);
        assert!(!sleep.follow(setting, true));
        assert_eq!(sleep.timer(setting), None);

        sleep.choose(Some(SleepTimer::EndOfMedia));
        assert!(!sleep.follow(setting, false));
        assert!(sleep.ends_with_media());
        sleep.finish();
        assert!(sleep.follow(setting, true));
    }
}
