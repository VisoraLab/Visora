//! What GPUI makes of a finger, taken by an area of the screen.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, Canvas, DispatchPhase, Hitbox, HitboxBehavior, LongPressEvent, Pixels, Point,
    TouchDragEvent, TouchPhase, Window, canvas,
};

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
