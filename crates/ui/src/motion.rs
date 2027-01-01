//! How things appear, move and disappear. All of it is immediate when the user
//! turns animations off: see [`App::reduce_motion`].

use crate::store::Store;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use common::settings::Settings;
use gpui::Entity;
use gpui::{
    Animation, AnimationElement, AnimationExt as _, App, ElementId, Interpolate, IntoElement,
    Pixels, SpringConfig, StateTransitions, Styled, Svg, TimedTransformation, Transformation,
    Window, px, turns,
};

/// Long enough to be seen, too short to be waited for.
const DURATION: Duration = Duration::from_millis(180);

/// For what a tap shows and hides over and over, which must not keep it waiting.
const QUICK: Duration = Duration::from_millis(100);

/// For what shows over the video and hides at a tap, long enough to be seen fading.
const FADE: Duration = Duration::from_millis(200);

/// For a press to show: short, as a tap is.
const PRESS: Duration = Duration::from_millis(60);

/// For what crosses the window, such as the video.
const GLIDE: Duration = Duration::from_millis(300);

/// For what crosses the whole window while the rest of it changes.
const SLOW: Duration = Duration::from_millis(400);
/// One turn of an icon, to show that something was done.
const TURN: Duration = Duration::from_millis(500);

/// One turn of an icon that shows that something is being done.
const SPIN: Duration = Duration::from_millis(900);

/// How far below its place something starts.
const RISE: Pixels = px(8.0);

/// The least of its time something let go by a finger takes to go the rest of its
/// way, in fraction of a whole change.
const RELEASED_LEAST: f32 = 0.4;

/// How many times slower than they should the animations play, to look at them
/// closely: `VISORA_SLOW_MOTION=10` at launch, or else when it was compiled, for
/// Android, where the app has no environment of its own. Only in a debug build.
static SLOW_MOTION: LazyLock<f32> = LazyLock::new(|| {
    let launched = std::env::var("VISORA_SLOW_MOTION").ok();
    let factor = cfg!(debug_assertions)
        .then(|| {
            let factor = launched.as_deref().or(option_env!("VISORA_SLOW_MOTION"))?;
            factor.parse::<f32>().ok()
        })
        .flatten();
    factor
        .filter(|factor| factor.is_finite() && *factor > 0.0)
        .unwrap_or(1.0)
});

/// For what the user moves from one place to another. Never goes past the end.
/// Through [`spring`].
pub const SPRING: SpringConfig = SpringConfig::new(1200.0, 69.3, 1.0);

/// How long an animation of `duration` lasts, slowed down by [`SLOW_MOTION`].
fn slowed(duration: Duration) -> Duration {
    duration.mul_f32(*SLOW_MOTION)
}

/// `config`, slowed down by [`SLOW_MOTION`]: the same motion, as many times longer.
/// Every spring goes through it, as it has no duration to slow.
pub fn spring(config: SpringConfig) -> SpringConfig {
    slowed_by(config, *SLOW_MOTION)
}

/// `config`, `factor` times slower: stiffness pulls back in time squared, damping in time.
fn slowed_by(config: SpringConfig, factor: f32) -> SpringConfig {
    SpringConfig::new(
        config.stiffness / (factor * factor),
        config.damping / factor,
        config.mass,
    )
}

/// A speed that starts a [`spring`], slowed down as it is.
#[cfg_attr(
    not(target_os = "android"),
    allow(dead_code, reason = "only the android app uses it")
)]
pub fn slowed_speed(speed: f32) -> f32 {
    speed / *SLOW_MOTION
}

/// Fast at first, to answer the user at once.
fn ease_out(time: f32) -> f32 {
    1.0 - (1.0 - time).powi(3)
}

/// Fades `element` in when it is first drawn, and again for each new `id`.
pub fn appear<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    element: E,
) -> AnimationElement<E> {
    let animation = Animation::new(slowed(DURATION)).with_easing(ease_out);
    element.with_animation(id, animation, Styled::opacity)
}

/// The same, and moves it up to its place. Its position must be relative.
pub fn rise<E: Styled + IntoElement + 'static>(
    id: impl Into<ElementId>,
    element: E,
) -> AnimationElement<E> {
    let animation = Animation::new(slowed(DURATION)).with_easing(ease_out);
    element.with_animation(id, animation, risen)
}

/// Turns `icon` once when it is first drawn, and again for each new `id`.
pub fn turn(id: impl Into<ElementId>, icon: Svg) -> AnimationElement<Svg> {
    let animation = Animation::new(slowed(TURN)).with_easing(ease_out);
    icon.with_animation(id, animation, |icon, done| {
        icon.with_transformation(Transformation::rotate(turns(done)))
    })
}

/// Turns `icon` until it is not drawn anymore, to show that something is
/// being done. GPUI moves it without drawing the view again.
pub fn spin(icon: Svg) -> Svg {
    icon.with_timed_transformation(TimedTransformation::rotation(
        slowed(SPIN),
        Transformation::default(),
    ))
}

/// Draws `element` on its way to its place: `shown` goes from 0 to 1.
pub fn risen<E: Styled>(element: E, shown: f32) -> E {
    element.relative().top(RISE * (1.0 - shown)).opacity(shown)
}

/// How much of something is shown, which is still drawn while it disappears.
pub struct Presence {
    duration: Duration,
    /// How its time becomes a way when it disappears.
    hiding: fn(f32) -> f32,
    /// How long the last change lasts: `duration`, or less for the rest of the way
    /// from where a finger let go.
    lasts: Duration,
    shown: bool,
    /// How much of it was shown at the last change.
    from: f32,
    /// `None` once it does not move anymore.
    changed: Option<Instant>,
}

impl Presence {
    pub fn new(shown: bool) -> Self {
        Self::lasting(slowed(DURATION), shown)
    }

    /// For what a tap shows and hides, faster than the rest.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only the android app uses it")
    )]
    pub fn quick(shown: bool) -> Self {
        Self::lasting(slowed(QUICK), shown)
    }

    /// For what a tap shows and hides over the video, which fades where it is.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only the android app uses it")
    )]
    pub fn fade(shown: bool) -> Self {
        Self::lasting(slowed(FADE), shown)
    }

    /// For what crosses the window, as long as a [`Glide`].
    pub fn wide(shown: bool) -> Self {
        Self::lasting(slowed(GLIDE), shown)
    }

    /// For what crosses the whole window while the rest of it changes, longer, for
    /// what goes with it to be seen.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only the android app uses it")
    )]
    pub fn slow(shown: bool) -> Self {
        Self::lasting(slowed(SLOW), shown)
    }

    fn lasting(duration: Duration, shown: bool) -> Self {
        Self {
            duration,
            hiding: ease_out,
            lasts: duration,
            shown,
            from: 0.0,
            changed: None,
        }
    }

    /// The same, which disappears at one speed, from the start to the end.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only the android app uses it")
    )]
    pub fn hiding_evenly(self) -> Self {
        Self {
            hiding: |time| time,
            ..self
        }
    }

    /// Shows it or hides it at once.
    pub fn jump(&mut self, shown: bool) {
        *self = Self {
            hiding: self.hiding,
            ..Self::lasting(self.duration, shown)
        };
    }

    /// Moves it toward `shown` from `amount`, where the user's finger left it.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only the android app drags it")
    )]
    pub fn release(&mut self, shown: bool, amount: f32) {
        self.shown = shown;
        self.from = amount.clamp(0.0, 1.0);
        self.changed = Some(Instant::now());
        // As fast as a whole change for what is left of the way, but not too short
        // to be seen.
        let end = if shown { 1.0 } else { 0.0 };
        let left = (end - self.from).abs().max(RELEASED_LEAST);
        self.lasts = self.duration.mul_f32(left);
    }

    /// To be called for each picture of the window, with what is wanted. Returns
    /// how much of it to draw, from 0 to 1, and asks for the next picture.
    pub fn follow(&mut self, shown: bool, window: &Window, cx: &App) -> f32 {
        if cx.reduce_motion() {
            self.jump(shown);
        }
        let amount = self.step(shown, Instant::now());
        if self.changed.is_some() {
            window.request_animation_frame();
        }
        amount
    }

    fn step(&mut self, shown: bool, now: Instant) -> f32 {
        if shown != self.shown {
            self.from = self.at(now); // from where it is, even on its way
            self.shown = shown;
            self.changed = Some(now);
            self.lasts = self.duration;
        }
        if (self.changed).is_some_and(|changed| now.duration_since(changed) >= self.lasts) {
            self.changed = None;
        }
        self.at(now)
    }

    /// How much of it is shown, at the pace of time rather than that of the ease, from
    /// where it last started: for what follows it at its own pace. Read after `follow`.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only the android app uses it")
    )]
    pub fn paced(&self) -> f32 {
        self.moved(Instant::now(), |time| time)
    }

    fn at(&self, now: Instant) -> f32 {
        let ease = if self.shown { ease_out } else { self.hiding };
        self.moved(now, ease)
    }

    /// Where it is at `now`, its time made a way by `ease`.
    fn moved(&self, now: Instant, ease: fn(f32) -> f32) -> f32 {
        let end = if self.shown { 1.0 } else { 0.0 };
        let Some(changed) = self.changed else {
            return end;
        };
        let time = now.duration_since(changed).as_secs_f32() / self.lasts.as_secs_f32();
        self.from + (end - self.from) * ease(time.min(1.0))
    }
}

/// Something that closes at once for the rest of the application, but is still drawn
/// while it fades away.
pub struct Closing<T> {
    /// What is drawn, open or on its way out.
    drawn: Option<T>,
    presence: Presence,
}

impl<T> Default for Closing<T> {
    fn default() -> Self {
        Self {
            drawn: None,
            presence: Presence::new(false),
        }
    }
}

impl<T: Copy + PartialEq> Closing<T> {
    /// To be called for each picture of the window, with what is open. Returns what
    /// to draw and how much of it, as [`Presence::follow`].
    pub fn follow(&mut self, open: Option<T>, window: &Window, cx: &App) -> Option<(T, f32)> {
        self.take(open);
        let shown = self.presence.follow(open.is_some(), window, cx);
        if open.is_none() && shown <= 0.0 {
            self.drawn = None;
        }
        self.drawn.map(|drawn| (drawn, shown))
    }

    /// What opens in the place of something else appears from the start.
    fn take(&mut self, open: Option<T>) {
        if open.is_some() && open != self.drawn {
            self.presence.jump(false);
            self.drawn = open;
        }
    }

    /// Draws it no more, without waiting for it to fade.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Something that goes from one place to another. Only what is drawn moves: the
/// mouse already finds it at the end.
#[derive(Debug, Clone, Copy)]
pub struct Glide<T> {
    from: T,
    /// `None` until it is first drawn: the window may take a while to be ready.
    started: Option<Instant>,
}

impl<T: Interpolate> Glide<T> {
    pub fn new(from: T) -> Self {
        Self {
            from,
            started: None,
        }
    }

    /// To be called for each picture of the window. `None` once it is at its place.
    pub fn follow(mut self, window: &Window, cx: &App) -> Option<Self> {
        let started = *self.started.get_or_insert_with(Instant::now);
        if cx.reduce_motion() || started.elapsed() >= slowed(GLIDE) {
            return None;
        }
        window.request_animation_frame();
        Some(self)
    }

    /// Where it is now. `to` may itself be moving.
    pub fn toward(self, to: T) -> T {
        let elapsed = self.started.map_or(Duration::ZERO, |at| at.elapsed());
        let time = elapsed.as_secs_f32() / slowed(GLIDE).as_secs_f32();
        T::interpolate(self.from, to, ease_out(time.min(1.0)))
    }
}

/// How long a text takes to fade into another one in its place.
pub fn fade_time() -> Duration {
    slowed(FADE)
}

/// Turns the animations on or off, as the settings say. Every hover and press
/// style fades in and out, which GPUI does for all of them.
pub fn apply_motion(settings: &Entity<Store<Settings>>, cx: &mut App) {
    let animations = settings.read(cx).data().window.animations;
    cx.set_reduce_motion(!animations);
    cx.set_state_transitions(StateTransitions {
        hover: slowed(QUICK),
        press: slowed(PRESS),
        // Long enough for a quick tap to be seen going.
        release: slowed(FADE),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::SpringState;

    #[test]
    fn slowed_springs_move_the_same_way_later() {
        let factor = 10.0;
        let slowed = slowed_by(SPRING, factor);
        let mut normal = SpringState::default();
        let mut slow = SpringState::default();
        for _ in 0..30 {
            normal = SPRING.step(normal, 1.0, 0.004);
            slow = slowed.step(slow, 1.0, 0.004 * factor);
            assert!((normal.position - slow.position).abs() < 1e-4);
        }
        assert!(normal.position > 0.5, "it moved");
    }

    #[test]
    fn turns_back_from_where_it_is() {
        let start = Instant::now();
        let mut presence = Presence::new(false);
        assert_eq!(presence.step(false, start), 0.0);
        assert_eq!(presence.step(true, start), 0.0);
        let half = start + DURATION / 2;
        let reached = presence.step(true, half);
        assert!(reached > 0.0 && reached < 1.0);
        assert_eq!(presence.step(false, half), reached, "no jump");
        // Exactly nothing at the end, for it not to be drawn anymore.
        assert_eq!(presence.step(false, half + DURATION), 0.0);
        assert!(presence.changed.is_none(), "asks for no more pictures");
    }

    #[test]
    fn what_opens_over_what_closes_appears_from_the_start() {
        let mut closing = Closing::default();
        closing.take(Some("first"));
        closing.presence.jump(true);
        closing.take(None);
        assert_eq!(closing.drawn, Some("first"), "still drawn while it closes");
        closing.take(Some("first"));
        assert!(closing.presence.shown, "opened again, from where it is");
        closing.take(Some("second"));
        assert_eq!(closing.drawn, Some("second"));
        assert!(!closing.presence.shown, "not as far as the first was");
    }

    #[test]
    fn hides_evenly_even_after_a_jump() {
        let start = Instant::now();
        let mut presence = Presence::new(false).hiding_evenly();
        presence.jump(true);
        assert_eq!(presence.step(false, start), 1.0);
        let quarter = presence.step(false, start + presence.lasts / 4);
        assert!((quarter - 0.75).abs() < 1e-3);
    }
}
