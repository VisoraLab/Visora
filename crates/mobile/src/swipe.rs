//! A finger that slides sideways to open or close a drawer, from the scroll events GPUI
//! makes of it. As in Material 3, a fast slide goes its way, and a slow one, or one that
//! stopped, goes to the nearest end, unless it was going back. Every sheet and every
//! move of the player that a finger slides lets go by the same rule. Plain rules,
//! tested on the desktop too.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui::{Pixels, Point, TouchPhase, point, px};

/// Faster than that, in pixels per second, the slide goes its way wherever it stops.
const FLING_SPEED: f32 = 400.0;
/// The movements the speed is measured over, before the last one.
const SPEED_WINDOW: Duration = Duration::from_millis(100);
/// A finger that did not move for that long before leaving had stopped.
const STOPPED: Duration = Duration::from_millis(50);
/// Faster than that, in pixels per second, a finger going back toward where it started
/// takes back what it began.
const BACK_SPEED: f32 = 100.0;

/// What a slide of the finger does to the drawer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// The finger shows that much of it.
    Moved(f32),
    /// The finger left: the drawer goes to `open`, from `shown`, at `speed` in widths
    /// per second. Nothing must fling after it.
    Released { open: bool, shown: f32, speed: f32 },
}

/// How fast a finger moves, from where it was lately.
#[derive(Debug, Default)]
pub struct Speed {
    /// When the finger was where, lately.
    samples: VecDeque<(Instant, Point<Pixels>)>,
}

/// Follows a finger that slides sideways, from the scroll events GPUI makes of it: they
/// carry the movement only on the axis the slide started along.
#[derive(Debug, Default)]
pub struct Swipe {
    state: SwipeState,
}

#[derive(Debug, Default)]
enum SwipeState {
    #[default]
    Idle,
    /// The finger came down on content that was still moving: GPUI starts the slide
    /// before it moves, and its first movement says which way it goes.
    Caught,
    Following {
        /// How much of the drawer was shown when it started.
        from: f32,
        moved: Pixels,
        speed: Speed,
    },
}

impl Swipe {
    /// A step `dx`, `dy` of the finger at `now`, for a drawer `width` wide. `None` when
    /// the drawer has nothing to do with it, which goes on to the content.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        phase: TouchPhase,
        dx: Pixels,
        dy: Pixels,
        now: Instant,
        width: Pixels,
        open: bool,
        may_start: impl FnOnce() -> bool,
    ) -> Option<Step> {
        let shown = |from: f32, moved: Pixels| (from + moved / width).clamp(0.0, 1.0);
        let start = |state: &mut SwipeState| {
            *state = SwipeState::Idle;
            let sideways = dy == Pixels::ZERO && dx != Pixels::ZERO;
            // Toward the right to open, the other way to close.
            if !sideways || (dx > Pixels::ZERO) == open || !may_start() {
                return None;
            }
            let from = if open { 1.0 } else { 0.0 };
            let mut speed = Speed::default();
            speed.record(now, point(dx, px(0.0)));
            *state = SwipeState::Following {
                from,
                moved: dx,
                speed,
            };
            Some(Step::Moved(shown(from, dx)))
        };
        match (&mut self.state, phase) {
            (_, TouchPhase::Started) if dx == Pixels::ZERO && dy == Pixels::ZERO => {
                self.state = SwipeState::Caught;
                None
            }
            (_, TouchPhase::Started) | (SwipeState::Caught, TouchPhase::Moved) => {
                start(&mut self.state)
            }
            (SwipeState::Following { from, moved, speed }, TouchPhase::Moved) => {
                *moved += dx;
                speed.record(now, point(*moved, px(0.0)));
                Some(Step::Moved(shown(*from, *moved)))
            }
            (SwipeState::Following { from, moved, speed }, TouchPhase::Ended) => {
                // The last step corrects where GPUI guessed the finger would be: it
                // says nothing about its speed.
                let shown = shown(*from, *moved + dx);
                let toward_open = speed.per_second(now).x;
                let open = match *from == 1.0 {
                    true => !goes_on(1.0 - shown, 0.5, -toward_open),
                    false => goes_on(shown, 0.5, toward_open),
                };
                let speed = toward_open / f32::from(width).max(1.0);
                self.state = SwipeState::Idle;
                Some(Step::Released { open, shown, speed })
            }
            (SwipeState::Following { from, moved, .. }, TouchPhase::Cancelled) => {
                let released = Step::Released {
                    open: *from == 1.0,
                    shown: shown(*from, *moved),
                    speed: 0.0,
                };
                self.state = SwipeState::Idle;
                Some(released)
            }
            (SwipeState::Caught, TouchPhase::Ended | TouchPhase::Cancelled) => {
                self.state = SwipeState::Idle;
                None
            }
            (SwipeState::Idle, _) => None,
        }
    }
}

impl Speed {
    /// Forgets the finger before, for a new one.
    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// The finger is `at` at `now`. Not where GPUI guesses it to be once it left.
    pub fn record(&mut self, now: Instant, at: Point<Pixels>) {
        self.samples.push_back((now, at));
        while self.samples.len() > 2
            && (self.samples)
                .front()
                .is_some_and(|(at, _)| *at + SPEED_WINDOW < now)
        {
            self.samples.pop_front();
        }
    }

    /// In pixels per second, toward the right and the bottom: 0 if the finger had
    /// stopped by `now`.
    pub fn per_second(&self, now: Instant) -> Point<f32> {
        let still = point(0.0, 0.0);
        let (Some((first_at, first)), Some((last_at, last))) =
            (self.samples.front(), self.samples.back())
        else {
            return still;
        };
        let time = last_at.duration_since(*first_at).as_secs_f32();
        if now.duration_since(*last_at) > STOPPED || time <= 0.0 {
            return still;
        }
        let moved = *last - *first;
        point(f32::from(moved.x) / time, f32::from(moved.y) / time)
    }
}

/// Whether what a finger moved goes on to its end when it lets go, rather than back:
/// fast its way, or past `at` of the way, its `progress`, unless it was going back.
/// `speed` is in pixels per second, toward the end.
pub fn goes_on(progress: f32, at: f32, speed: f32) -> bool {
    if speed >= FLING_SPEED {
        true
    } else if speed <= -BACK_SPEED {
        false
    } else {
        progress > at
    }
}

/// How a finger that scrolls by `delta` the page under the video shares it between the
/// video, already `pushed` up of `most` at most, and the list, `scrolled` that far down:
/// up, it pushes the video first; down, the list goes back to its top first. Returns how
/// far both then are.
pub fn share_scroll(
    delta: Pixels,
    pushed: Pixels,
    most: Pixels,
    scrolled: Pixels,
) -> (Pixels, Pixels) {
    if delta < Pixels::ZERO {
        let taken = (-delta).min(most - pushed).max(Pixels::ZERO);
        (pushed + taken, scrolled - delta - taken)
    } else {
        let back = delta.min(scrolled);
        let released = (delta - back).min(pushed);
        (pushed - released, scrolled - back)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    const WIDTH: Pixels = px(300.0);

    /// Steps one after the other, `ms` after the start.
    struct Finger {
        swipe: Swipe,
        start: Instant,
    }

    impl Finger {
        fn new() -> Self {
            Self {
                swipe: Swipe::default(),
                start: Instant::now(),
            }
        }

        fn step(&mut self, phase: TouchPhase, ms: u64, dx: f32, dy: f32) -> Option<Step> {
            let now = self.start + Duration::from_millis(ms);
            (self.swipe).step(phase, px(dx), px(dy), now, WIDTH, false, || true)
        }

        fn released(&mut self, ms: u64) -> bool {
            match self.step(TouchPhase::Ended, ms, 0.0, 0.0) {
                Some(Step::Released { open, .. }) => open,
                other => panic!("not released: {other:?}"),
            }
        }
    }

    #[test]
    fn only_a_slide_toward_where_it_goes_is_taken() {
        let mut swipe = Swipe::default();
        let now = Instant::now();
        let mut step = |dx: f32, dy: f32, open: bool| {
            swipe.step(
                TouchPhase::Started,
                px(dx),
                px(dy),
                now,
                WIDTH,
                open,
                || true,
            )
        };
        assert_eq!(step(0.0, 20.0, false), None, "the content scrolls");
        assert_eq!(step(-20.0, 0.0, false), None);
        assert_eq!(step(20.0, 0.0, true), None);
        assert_eq!(step(30.0, 0.0, false), Some(Step::Moved(0.1)));
        assert_eq!(
            swipe.step(
                TouchPhase::Started,
                px(20.0),
                px(0.0),
                now,
                WIDTH,
                false,
                || false
            ),
            None,
            "where the system takes it"
        );
    }

    #[test]
    fn a_slide_that_stopped_goes_to_the_nearest_end() {
        let mut finger = Finger::new();
        finger.step(TouchPhase::Started, 0, 30.0, 0.0);
        finger.step(TouchPhase::Moved, 16, 90.0, 0.0);
        assert!(!finger.released(300), "it stopped before half way");

        let mut finger = Finger::new();
        finger.step(TouchPhase::Started, 0, 30.0, 0.0);
        finger.step(TouchPhase::Moved, 16, 150.0, 0.0);
        assert!(finger.released(300), "it stopped past half way");
    }

    #[test]
    fn a_fast_slide_goes_its_way() {
        let mut finger = Finger::new();
        finger.step(TouchPhase::Started, 0, 20.0, 0.0);
        finger.step(TouchPhase::Moved, 16, 20.0, 0.0);
        finger.step(TouchPhase::Moved, 32, 20.0, 0.0);
        assert!(finger.released(40), "barely a fifth, but fast");

        let mut finger = Finger::new();
        finger.step(TouchPhase::Started, 0, 30.0, 0.0);
        finger.step(TouchPhase::Moved, 16, 200.0, 0.0);
        finger.step(TouchPhase::Moved, 300, 0.0, 0.0);
        finger.step(TouchPhase::Moved, 316, -20.0, 0.0);
        finger.step(TouchPhase::Moved, 332, -20.0, 0.0);
        assert!(!finger.released(340), "back fast from three quarters");
    }

    #[test]
    fn a_finger_going_back_takes_back_what_it_began() {
        assert!(
            goes_on(0.6, 0.15, -50.0),
            "barely back: where it is decides"
        );
        assert!(!goes_on(0.6, 0.15, -150.0), "back past the threshold");
        assert!(goes_on(0.05, 0.15, 500.0), "a fling, not far yet");
        assert!(!goes_on(0.1, 0.15, 0.0), "stopped before the threshold");
    }

    #[test]
    fn the_video_is_pushed_before_the_list_and_back_after_it() {
        let share = |delta: f32, pushed: f32, scrolled: f32| {
            share_scroll(px(delta), px(pushed), px(100.0), px(scrolled))
        };
        assert_eq!(share(-30.0, 0.0, 0.0), (px(30.0), px(0.0)));
        assert_eq!(share(-30.0, 90.0, 0.0), (px(100.0), px(20.0)), "the limit");
        assert_eq!(share(30.0, 100.0, 50.0), (px(100.0), px(20.0)));
        assert_eq!(share(30.0, 100.0, 20.0), (px(90.0), px(0.0)));
        assert_eq!(share(30.0, 10.0, 0.0), (px(0.0), px(0.0)), "no further");
    }

    #[test]
    fn a_finger_that_catches_a_fling_starts_with_its_first_movement() {
        let mut finger = Finger::new();
        assert_eq!(finger.step(TouchPhase::Started, 0, 0.0, 0.0), None);
        assert_eq!(
            finger.step(TouchPhase::Moved, 16, 30.0, 0.0),
            Some(Step::Moved(0.1))
        );
    }
}
