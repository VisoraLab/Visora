//! Tooltips on a phone: there is no mouse to stay over what they explain, so a finger
//! held on it shows them, until a moment after it lets go, or until anything else
//! happens.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Anchor, AnyElement, App, Context, DispatchPhase, Div, IntoElement, KeyDownEvent,
    LongPressEvent, MouseDownEvent, ParentElement as _, Pixels, Point, ScrollEvent, SharedString,
    Stateful, Styled as _, Task, TouchDragEvent, WeakEntity, anchored, canvas, deferred, point,
    prelude::FluentBuilder as _, px,
};
use ui::tooltip::bubble;

use crate::touch::{Held, held_area};

/// How long the tooltip stays once the finger let go, as on Android.
const SHOWN_AFTER: Duration = Duration::from_millis(1500);
/// How far above the finger it is, not to be under it.
const ABOVE_FINGER: Pixels = px(48.0);

/// The tooltip a view shows, if any.
#[derive(Default)]
pub struct Hint {
    /// What it says, and where the finger is.
    shown: Option<(SharedString, Point<Pixels>)>,
    /// Hides it, once the finger let go.
    hiding: Option<Task<()>>,
}

impl Hint {
    /// Lays over `line` what shows `text` while a finger is held on it, and the
    /// tooltip if it shows. `field` finds this in the view.
    pub fn over<V: 'static>(
        &self,
        line: Stateful<Div>,
        text: SharedString,
        field: fn(&mut V) -> &mut Hint,
        cx: &mut Context<V>,
    ) -> Stateful<Div> {
        let view = cx.entity().downgrade();
        let held_text = text.clone();
        let area = held_area(move |held, _, cx| {
            let text = held_text.clone();
            let _ = view.update(cx, |view, cx| field(view).hold(held, text, field, cx));
        });
        let at = (self.shown.as_ref()).and_then(|(shown, at)| (*shown == text).then_some(*at));
        let released = self.hiding.is_some();
        let view = cx.entity().downgrade();
        line.relative()
            .child(area.absolute().inset_0())
            .when_some(at, |line, at| line.child(tooltip(text, at)))
            .when(at.is_some() && released, |line| {
                line.child(dismissed_by_anything(view, field))
            })
    }

    fn hold<V: 'static>(
        &mut self,
        held: Held,
        text: SharedString,
        field: fn(&mut V) -> &mut Hint,
        cx: &mut Context<V>,
    ) {
        match held {
            Held::Started(at) => {
                self.shown = Some((text, at));
                self.hiding = None;
                cx.notify();
            }
            // Every area hears it: the first one starts hiding it.
            Held::Released if self.shown.is_some() && self.hiding.is_none() => {
                self.hiding = Some(cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(SHOWN_AFTER).await;
                    let _ = view.update(cx, |view, cx| {
                        *field(view) = Hint::default();
                        cx.notify();
                    });
                }));
                cx.notify(); // to hear what comes next
            }
            Held::Released => {}
        }
    }
}

/// Hides the tooltip at the first event that comes, once the finger let go, which
/// still does what it does.
fn dismissed_by_anything<V: 'static>(
    view: WeakEntity<V>,
    field: fn(&mut V) -> &mut Hint,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            let dismiss = move |phase: DispatchPhase, cx: &mut App| {
                if phase == DispatchPhase::Capture {
                    let _ = view.update(cx, |view, cx| {
                        *field(view) = Hint::default();
                        cx.notify();
                    });
                }
            };
            let dismiss = Rc::new(dismiss);
            let d = dismiss.clone();
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| d(phase, cx));
            let d = dismiss.clone();
            window.on_mouse_event(move |_: &TouchDragEvent, phase, _, cx| d(phase, cx));
            let d = dismiss.clone();
            window.on_mouse_event(move |_: &LongPressEvent, phase, _, cx| d(phase, cx));
            let d = dismiss.clone();
            window.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| d(phase, cx));
            window.on_key_event(move |_: &KeyDownEvent, phase, _, cx| dismiss(phase, cx));
        },
    )
    .absolute()
}

/// Above the finger, over everything, kept in the window.
fn tooltip(text: SharedString, finger: Point<Pixels>) -> AnyElement {
    let at = point(finger.x, finger.y - ABOVE_FINGER);
    deferred(
        anchored()
            .position(at)
            .anchor(Anchor::BottomCenter)
            .snap_to_window_with_margin(px(8.0))
            .child(bubble(text)),
    )
    .with_priority(1)
    .into_any_element()
}
