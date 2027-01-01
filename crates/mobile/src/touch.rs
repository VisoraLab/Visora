//! What GPUI makes of a finger, taken by an area of the screen.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    App, Bounds, Canvas, DispatchPhase, Hitbox, HitboxBehavior, LongPressEvent, Pixels, Point,
    ScrollEvent, ScrollSource, TouchDragEvent, TouchPhase, Window, canvas, point, px,
};

use crate::swipe::Speed;

/// A finger scrolling a sheet that pushes it away instead, once it slides the way the
/// sheet goes: the queue, the panel of the tracks.
#[derive(Default)]
pub struct Push {
    /// How far it pushed the sheet, while it does.
    pushed: Option<Pixels>,
    /// How fast it pushes it.
    speed: Speed,
}

/// What the finger did to the sheet, and how far it pushed it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pushed {
    Moved(Pixels),
    /// It let go there, going the way the sheet goes at that speed, in pixels per
    /// second.
    Released(Pixels, f32),
    /// The system took it: the sheet goes back.
    Cancelled(Pixels),
}

impl Push {
    /// Follows the finger of a scroll at `phase`, which moved `along` the way the sheet
    /// goes and `across` it. A scroll that starts only along it pushes the sheet if
    /// `may_start`. Says what it did to the sheet, `None` while it does not push it, and
    /// lets the scroll go on.
    pub fn follow(
        &mut self,
        phase: TouchPhase,
        along: Pixels,
        across: Pixels,
        may_start: bool,
    ) -> Option<Pushed> {
        let now = Instant::now();
        match (self.pushed, phase) {
            (_, TouchPhase::Started) => {
                let away = across == Pixels::ZERO && along > Pixels::ZERO;
                self.pushed = (may_start && away).then_some(along);
                self.speed.clear();
                self.speed.record(now, point(along, px(0.0)));
                self.pushed.map(Pushed::Moved)
            }
            (Some(pushed), TouchPhase::Moved) => {
                self.pushed = Some(pushed + along);
                self.speed.record(now, point(pushed + along, px(0.0)));
                self.pushed.map(Pushed::Moved)
            }
            (Some(pushed), TouchPhase::Ended) => {
                self.pushed = None;
                Some(Pushed::Released(
                    pushed + along,
                    self.speed.per_second(now).x,
                ))
            }
            (Some(pushed), TouchPhase::Cancelled) => {
                self.pushed = None;
                Some(Pushed::Cancelled(pushed))
            }
            (None, _) => None,
        }
    }

    /// Forgets the finger, which the system took.
    pub fn stop(&mut self) {
        self.pushed = None;
    }
}

/// An area that takes the drags of a finger which comes down on it, before GPUI can
/// make them a tap or a scroll. `owner` says whether it follows the finger: GPUI
/// gives every drag to every area.
pub fn touch_area(
    owner: Rc<Cell<bool>>,
    on_touch: impl Fn(&TouchDragEvent, Bounds<Pixels>, &mut Window, &mut App) + 'static,
) -> Canvas<Hitbox> {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::BlockMouse),
        move |bounds, hitbox, window, _| {
            window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                if event.phase == TouchPhase::Started {
                    if !hitbox.is_hovered(window) {
                        return;
                    }
                    owner.set(true);
                    window.prevent_default();
                } else if !owner.get() {
                    return;
                }
                if matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                    owner.set(false);
                }
                cx.stop_propagation();
                on_touch(event, bounds, window, cx);
            });
        },
    )
}

/// An area laid under a list, before it, which would scroll: `on_scroll` sees the
/// scrolls of a finger first, and whether it came down inside the area, not on what
/// covers it, and says whether it took them, for the list not to scroll, nor to fling once the finger lets go.
pub fn push_area(
    on_scroll: impl Fn(&ScrollEvent, bool, &mut Window, &mut App) -> bool + 'static,
) -> Canvas<Hitbox> {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture
                    || event.source != ScrollSource::Touch
                    || !on_scroll(event, hitbox.should_handle_scroll(window), window, cx)
                {
                    return;
                }
                cx.stop_propagation();
                if event.touch_phase == TouchPhase::Ended {
                    window.prevent_default();
                }
            });
        },
    )
}

/// An area that takes a finger held on it, which is then neither a tap nor a scroll.
/// To be laid over what it belongs to, which still sees the taps.
pub fn long_press_area(on_press: impl Fn(&mut Window, &mut App) + 'static) -> Canvas<Hitbox> {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble
                    || event.phase != TouchPhase::Started
                    || !hitbox.is_hovered(window)
                {
                    return;
                }
                // Claims it: the finger leaving is no longer a tap.
                window.prevent_default();
                cx.stop_propagation();
                on_press(window, cx);
            });
        },
    )
}

/// What a finger held on an area does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Held {
    /// It was held there long enough.
    Started(Point<Pixels>),
    /// A held finger let go, or the system took it: maybe not this one.
    Released,
}

/// Like [`long_press_area`], which also tells when the finger lets go.
pub fn held_area(on_hold: impl Fn(Held, &mut Window, &mut App) + 'static) -> Canvas<Hitbox> {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                match event.phase {
                    TouchPhase::Started if hitbox.is_hovered(window) => {
                        // Claims it: the finger leaving is no longer a tap.
                        window.prevent_default();
                        cx.stop_propagation();
                        on_hold(Held::Started(event.position), window, cx);
                    }
                    TouchPhase::Started | TouchPhase::Moved => {}
                    TouchPhase::Ended | TouchPhase::Cancelled => {
                        on_hold(Held::Released, window, cx)
                    }
                }
            });
        },
    )
}

/// Whether a touch that starts `at` is where the system takes swipes for itself (going
/// home, going back, the recent apps): the app leaves it alone, as the system would take
/// it a few frames later, after the app followed it.
pub fn in_system_band(at: Point<Pixels>, window: &Window) -> bool {
    let band = window.insets().system_gestures;
    let size = window.viewport_size();
    at.y > size.height - band.bottom
        || at.y < band.top
        || at.x < band.left
        || at.x > size.width - band.right
}
