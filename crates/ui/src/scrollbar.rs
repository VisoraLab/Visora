//! The bar that shows how far something is scrolled, and scrolls it with the mouse.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, DispatchPhase, HitboxBehavior, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, ScrollHandle, Styled as _, canvas, fill, point, px, rgb,
    size,
};

/// Where the mouse can take the bar, wider than what is drawn.
const WIDTH: Pixels = px(12.0);

/// Width of the thumb.
const THUMB: Pixels = px(5.0);

/// Small enough for a long text, large enough to be taken.
const SHORTEST_THUMB: Pixels = px(28.0);

/// The scroll of an element and its bar, kept by the view from one frame to the next.
#[derive(Default)]
pub struct Scrollbar {
    scroll: ScrollHandle,
    /// Where the mouse holds the thumb, from its top.
    held: Rc<Cell<Option<Pixels>>>,
}

/// The part of the bar that moves, from the top of the bar.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Thumb {
    top: Pixels,
    height: Pixels,
}

impl Scrollbar {
    /// For `.track_scroll(…)` of what scrolls.
    pub fn handle(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// How much is left below what is seen, as of the last layout.
    pub fn below(&self) -> Pixels {
        self.scroll.max_offset().y + self.scroll.offset().y
    }

    /// The bar, along the right side of its `relative` parent, and drawn after what
    /// scrolls, a child of the same parent. Nothing when it all fits.
    pub fn bar(&self) -> impl IntoElement + use<> {
        let scroll = self.scroll.clone();
        let held = self.held.clone();
        canvas(
            {
                let scroll = scroll.clone();
                // What scrolls was just laid out: its size is that of this frame.
                move |bounds, window, _| {
                    let hidden = scroll.max_offset().y;
                    let thumb = thumb(bounds.size.height, hidden, -scroll.offset().y)?;
                    // The wheel still scrolls what is under it.
                    let hitbox =
                        window.insert_hitbox(bounds, HitboxBehavior::BlockMouseExceptScroll);
                    Some((thumb, hitbox))
                }
            },
            move |bounds, shown, window, _| {
                let Some((thumb, hitbox)) = shown else {
                    held.set(None);
                    return;
                };
                let color = match held.get() {
                    Some(_) => theme::BRAND,
                    None => theme::MUTED,
                };
                let place = Bounds::new(
                    bounds.origin + point((bounds.size.width - THUMB) / 2.0, thumb.top),
                    size(THUMB, thumb.height),
                );
                window.paint_quad(fill(place, rgb(color)).corner_radii(THUMB / 2.0));

                let view = window.current_view();
                let scroll_to = move |top: Pixels| {
                    let hidden = scroll.max_offset().y;
                    let y = -scrolled(bounds.size.height, hidden, thumb.height, top);
                    scroll.set_offset(point(scroll.offset().x, y));
                };
                window.on_mouse_event({
                    let (held, scroll_to) = (held.clone(), scroll_to.clone());
                    move |event: &MouseDownEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble
                            || event.button != MouseButton::Left
                            || !hitbox.is_hovered(window)
                        {
                            return;
                        }
                        let y = event.position.y - bounds.origin.y;
                        let on_thumb = y >= thumb.top && y <= thumb.top + thumb.height;
                        if on_thumb {
                            held.set(Some(y - thumb.top));
                        } else {
                            // Its middle comes under the mouse.
                            held.set(Some(thumb.height / 2.0));
                            scroll_to(y - thumb.height / 2.0);
                        }
                        cx.stop_propagation();
                        cx.notify(view);
                    }
                });
                // Followed everywhere, not only over the bar.
                window.on_mouse_event({
                    let held = held.clone();
                    move |event: &MouseMoveEvent, phase, _, cx| {
                        let (DispatchPhase::Capture, Some(from_top)) = (phase, held.get()) else {
                            return;
                        };
                        if event.dragging() {
                            scroll_to(event.position.y - bounds.origin.y - from_top);
                        } else {
                            held.set(None); // released outside of the window
                        }
                        cx.notify(view);
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture
                        && event.button == MouseButton::Left
                        && held.take().is_some()
                    {
                        cx.notify(view);
                    }
                });
            },
        )
        .absolute()
        .top_2()
        .bottom_2()
        .right(px(2.0))
        .w(WIDTH)
    }
}

/// The thumb of a bar as tall as `track`, with `hidden` more to see than what fits,
/// `scrolled` of it above. None if it all fits, or if the bar is too short.
fn thumb(track: Pixels, hidden: Pixels, scrolled: Pixels) -> Option<Thumb> {
    if hidden < px(1.0) || track <= SHORTEST_THUMB {
        return None;
    }
    let height = (track * (track / (track + hidden))).max(SHORTEST_THUMB);
    let top = (track - height) * (scrolled / hidden).clamp(0.0, 1.0);
    Some(Thumb { top, height })
}

/// The inverse: how much is above once a thumb of `height` is moved to `top`.
fn scrolled(track: Pixels, hidden: Pixels, height: Pixels, top: Pixels) -> Pixels {
    hidden * (top / (track - height)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_thumb_when_all_fits() {
        assert_eq!(thumb(px(200.0), px(0.0), px(0.0)), None);
        assert_eq!(thumb(px(10.0), px(500.0), px(0.0)), None);
    }

    #[test]
    fn the_thumb_reaches_both_ends_of_the_bar() {
        // The second one is so long that its thumb is the shortest.
        for hidden in [px(200.0), px(20_000.0)] {
            let track = px(200.0);
            let first = thumb(track, hidden, px(0.0)).unwrap();
            let last = thumb(track, hidden, hidden).unwrap();
            assert_eq!(first.top, px(0.0));
            assert!(first.height >= SHORTEST_THUMB);
            assert_eq!(last.top + last.height, track);
            assert_eq!(scrolled(track, hidden, last.height, last.top), hidden);
            // Pulled further than the bar.
            assert_eq!(scrolled(track, hidden, last.height, px(900.0)), hidden);
            assert_eq!(scrolled(track, hidden, last.height, px(-9.0)), px(0.0));
        }
    }
}
