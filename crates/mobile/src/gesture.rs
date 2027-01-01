//! What a finger does on the video: taps, counted when they follow each other, and
//! drags, named after where they start. GPUI gives the raw drag of one finger; the
//! player decides what each gesture does.

use std::time::{Duration, Instant};

use gpui::{Pixels, Point, Size};

/// Further than that, a touch is a drag and not a tap.
pub const SLOP: f32 = 12.0;
/// The [`SLOP`] of a finger already known to slide: whatever it does is a drag.
pub const NO_SLOP: f32 = 0.0;
/// Two taps closer in time than that are counted together: what a single tap did is
/// undone that long after it, if it was a double one.
pub const MULTI_TAP: Duration = Duration::from_millis(300);
/// After a double tap, which seeks, the next tap on the same side seeks again if it
/// comes before that: longer, for a finger that taps on to seek further.
const SEEKING_TAP: Duration = Duration::from_millis(600);
/// Held still that long, a finger is held rather than a tap.
pub const HOLD_AFTER: Duration = Duration::from_millis(400);
/// The width of each side, in fraction of the width: the middle is wider, as the
/// finger aims for it less precisely.
const SIDE: f32 = 0.1;

/// A side of the screen, or its middle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Left,
    Middle,
    Right,
}

/// The half of the screen a tap is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// What a drag changes, decided once the finger has moved far enough.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragKind {
    /// Up or down on the left of the screen.
    Brightness,
    /// Up or down on the right of the screen.
    Volume,
    /// Down in the middle of the screen, or anywhere on a box, or up too in the middle
    /// of an upright screen: the player shrinks.
    Shrink,
    /// Up on a box: the video goes over the whole screen.
    Grow,
    /// Up in the middle of the screen.
    Queue,
}

/// Where the video is, which says what its drags change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// Over the whole screen: its sides change the brightness and the volume.
    Screen,
    /// The same, upright: up in the middle goes back to the box, as down.
    UprightScreen,
    /// In a box above the rest: up or down anywhere.
    Box,
}

/// Where a drag is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Moved,
    /// The finger left the screen.
    Ended,
    /// The system took the touch: what it changed is to be undone.
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    Started,
    /// The finger left, or the system took the touch.
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
    /// The finger left without moving, on the left or right half. `count` is 2 for
    /// a double tap, 3 for the next one, and so on.
    Tap { side: Side, count: u32 },
    /// The finger stayed down without moving, then left: see [`Recognizer::hold`].
    Hold(Hold),
    /// `travel` is how far up the finger went since the start, in fraction of
    /// the height: negative when it went down.
    Drag {
        kind: DragKind,
        travel: f32,
        phase: Phase,
    },
}

/// Follows one finger at a time.
#[derive(Debug, Default)]
pub struct Recognizer {
    /// The touch under way.
    touch: Option<Touch>,
    last_tap: Option<Tap>,
}

#[derive(Debug, Clone, Copy)]
struct Touch {
    start: Point<Pixels>,
    room: Room,
    /// Further than that, it is a drag.
    slop: f32,
    /// `None` while it may still be a tap, or if the drag means nothing.
    kind: Option<DragKind>,
    /// It moved too far to be a tap.
    moved: bool,
    /// It was held: it is no longer a tap, nor a drag.
    held: bool,
}

#[derive(Debug, Clone, Copy)]
struct Tap {
    at: Instant,
    side: Side,
    count: u32,
}

impl Tap {
    /// How long the next tap has to be counted with this one.
    fn window(self) -> Duration {
        match self.count {
            1 => MULTI_TAP,
            _ => SEEKING_TAP,
        }
    }
}

impl Recognizer {
    /// A finger came down at `at`, on a video in `room`. It drags once further than
    /// `slop` from there: [`SLOP`], or [`NO_SLOP`].
    pub fn start(&mut self, at: Point<Pixels>, room: Room, slop: f32) {
        self.touch = Some(Touch {
            start: at,
            room,
            slop,
            kind: None,
            moved: false,
            held: false,
        });
    }

    /// To be called [`HOLD_AFTER`] the start: a finger still down where it came
    /// is now held.
    pub fn hold(&mut self) -> Option<Gesture> {
        let touch = self
            .touch
            .as_mut()
            .filter(|touch| !touch.moved && !touch.held)?;
        touch.held = true;
        self.last_tap = None;
        Some(Gesture::Hold(Hold::Started))
    }

    /// The finger is now at `at`, in an area of that `size` whose corner is at 0, 0.
    pub fn moved(&mut self, at: Point<Pixels>, size: Size<Pixels>) -> Option<Gesture> {
        let touch = self.touch.as_mut().filter(|touch| !touch.held)?;
        let delta = at - touch.start;
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        if !touch.moved && dx.hypot(dy) > touch.slop {
            touch.moved = true;
            touch.kind = kind(touch.start, touch.room, dx, dy, size);
        }
        let kind = touch.kind?;
        Some(Gesture::Drag {
            kind,
            travel: travel(touch.start, at, size),
            phase: Phase::Moved,
        })
    }

    /// The finger left at `at`, at the time `now`.
    pub fn ended(
        &mut self,
        at: Point<Pixels>,
        size: Size<Pixels>,
        now: Instant,
    ) -> Option<Gesture> {
        let touch = self.touch.take()?;
        if touch.held {
            return Some(Gesture::Hold(Hold::Ended));
        }
        if touch.moved {
            self.last_tap = None;
            return touch.kind.map(|kind| Gesture::Drag {
                kind,
                travel: travel(touch.start, at, size),
                phase: Phase::Ended,
            });
        }
        // Taps have no middle: each half seeks its way, with a double tap.
        let side = match touch.start.x < size.width / 2.0 {
            true => Side::Left,
            false => Side::Right,
        };
        let count = match self.last_tap {
            Some(tap) if tap.side == side && now.duration_since(tap.at) <= tap.window() => {
                tap.count + 1
            }
            _ => 1,
        };
        self.last_tap = Some(Tap {
            at: now,
            side,
            count,
        });
        Some(Gesture::Tap { side, count })
    }

    pub fn cancelled(&mut self, at: Point<Pixels>, size: Size<Pixels>) -> Option<Gesture> {
        let touch = self.touch.take()?;
        if touch.held {
            return Some(Gesture::Hold(Hold::Ended));
        }
        touch.kind.map(|kind| Gesture::Drag {
            kind,
            travel: travel(touch.start, at, size),
            phase: Phase::Cancelled,
        })
    }
}

fn zone(x: Pixels, width: Pixels) -> Zone {
    let side = width * SIDE;
    if x < side {
        Zone::Left
    } else if x > width - side {
        Zone::Right
    } else {
        Zone::Middle
    }
}

/// What a drag from `start` in `room` that first moved by `dx`, `dy` changes.
fn kind(
    start: Point<Pixels>,
    room: Room,
    dx: f32,
    dy: f32,
    size: Size<Pixels>,
) -> Option<DragKind> {
    if dy.abs() <= dx.abs() {
        return None; // sideways: nothing yet
    }
    let down = dy > 0.0;
    Some(match (room, zone(start.x, size.width)) {
        (Room::Box, _) if down => DragKind::Shrink,
        (Room::Box, _) => DragKind::Grow,
        (Room::Screen | Room::UprightScreen, Zone::Left) => DragKind::Brightness,
        (Room::Screen | Room::UprightScreen, Zone::Right) => DragKind::Volume,
        (Room::UprightScreen, Zone::Middle) => DragKind::Shrink,
        (Room::Screen, Zone::Middle) if down => DragKind::Shrink,
        (Room::Screen, Zone::Middle) => DragKind::Queue,
    })
}

fn travel(start: Point<Pixels>, at: Point<Pixels>, size: Size<Pixels>) -> f32 {
    let height = f32::from(size.height).max(1.0);
    f32::from(start.y - at.y) / height
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    const SCREEN: Size<Pixels> = size(px(900.0), px(400.0));

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    fn drag(from: Point<Pixels>, to: Point<Pixels>) -> Option<Gesture> {
        drag_in(Room::Screen, from, to)
    }

    fn drag_in(room: Room, from: Point<Pixels>, to: Point<Pixels>) -> Option<Gesture> {
        let mut recognizer = Recognizer::default();
        recognizer.start(from, room, SLOP);
        recognizer.moved(to, SCREEN);
        recognizer.ended(to, SCREEN, Instant::now())
    }

    #[test]
    fn taps_close_in_time_and_place_are_counted() {
        let mut recognizer = Recognizer::default();
        let now = Instant::now();
        let mut tap = |x, after| {
            recognizer.start(at(x, 200.0), Room::Screen, SLOP);
            recognizer.ended(at(x, 200.0), SCREEN, now + after)
        };
        let ms = Duration::from_millis;
        let count = |gesture| match gesture {
            Some(Gesture::Tap { count, .. }) => count,
            other => panic!("not a tap: {other:?}"),
        };
        assert_eq!(count(tap(800.0, ms(0))), 1);
        assert_eq!(count(tap(800.0, ms(150))), 2);
        assert_eq!(count(tap(800.0, ms(300))), 3, "each tap seeks again");
        assert_eq!(count(tap(100.0, ms(400))), 1, "another side starts again");
        assert_eq!(count(tap(100.0, ms(1000))), 1, "too late");
    }

    #[test]
    fn taps_after_a_double_one_have_longer_to_seek_again() {
        let mut recognizer = Recognizer::default();
        let now = Instant::now();
        let mut tap = |after| {
            recognizer.start(at(800.0, 200.0), Room::Screen, SLOP);
            match recognizer.ended(at(800.0, 200.0), SCREEN, now + after) {
                Some(Gesture::Tap { count, .. }) => count,
                other => panic!("not a tap: {other:?}"),
            }
        };
        let ms = Duration::from_millis;
        assert_eq!(tap(ms(0)), 1);
        assert_eq!(tap(ms(500)), 1, "too late for a double tap");
        assert_eq!(tap(ms(700)), 2);
        assert_eq!(tap(ms(1200)), 3, "seeking on");
        assert_eq!(tap(ms(2000)), 1, "too late even then");
    }

    #[test]
    fn a_finger_known_to_slide_never_taps_nor_holds() {
        let mut recognizer = Recognizer::default();
        recognizer.start(at(450.0, 200.0), Room::Box, NO_SLOP);
        let moved = recognizer.moved(at(450.0, 203.0), SCREEN);
        assert!(matches!(
            moved,
            Some(Gesture::Drag {
                kind: DragKind::Shrink,
                ..
            })
        ));
        assert_eq!(recognizer.hold(), None);
        let ended = recognizer.ended(at(450.0, 200.0), SCREEN, Instant::now());
        assert!(matches!(ended, Some(Gesture::Drag { .. })));
    }

    #[test]
    fn a_drag_is_named_after_where_it_starts() {
        let kind = |gesture| match gesture {
            Some(Gesture::Drag { kind, .. }) => Some(kind),
            _ => None,
        };
        assert_eq!(
            kind(drag(at(60.0, 300.0), at(60.0, 200.0))),
            Some(DragKind::Brightness)
        );
        assert_eq!(
            kind(drag(at(840.0, 100.0), at(840.0, 200.0))),
            Some(DragKind::Volume)
        );
        assert_eq!(
            kind(drag(at(120.0, 300.0), at(120.0, 200.0))),
            Some(DragKind::Queue),
            "the sides are narrow"
        );
        assert_eq!(
            kind(drag(at(450.0, 20.0), at(450.0, 150.0))),
            Some(DragKind::Shrink)
        );
        assert_eq!(
            kind(drag(at(450.0, 390.0), at(450.0, 250.0))),
            Some(DragKind::Queue)
        );
        assert_eq!(
            kind(drag(at(200.0, 200.0), at(200.0, 300.0))),
            Some(DragKind::Shrink),
            "the middle is wider than a third"
        );
        assert_eq!(
            kind(drag(at(100.0, 200.0), at(300.0, 210.0))),
            None,
            "sideways"
        );
    }

    #[test]
    fn a_box_has_no_sides() {
        let kind = |from, to| match drag_in(Room::Box, from, to) {
            Some(Gesture::Drag { kind, .. }) => Some(kind),
            _ => None,
        };
        assert_eq!(
            kind(at(100.0, 300.0), at(100.0, 200.0)),
            Some(DragKind::Grow),
            "on the left"
        );
        assert_eq!(
            kind(at(800.0, 100.0), at(800.0, 200.0)),
            Some(DragKind::Shrink),
            "on the right"
        );
        assert_eq!(
            kind(at(450.0, 300.0), at(450.0, 200.0)),
            Some(DragKind::Grow)
        );
        assert_eq!(kind(at(100.0, 200.0), at(300.0, 210.0)), None, "sideways");
    }

    #[test]
    fn an_upright_screen_has_no_queue() {
        let kind = |from, to| match drag_in(Room::UprightScreen, from, to) {
            Some(Gesture::Drag { kind, .. }) => Some(kind),
            _ => None,
        };
        assert_eq!(
            kind(at(450.0, 300.0), at(450.0, 200.0)),
            Some(DragKind::Shrink),
            "up"
        );
        assert_eq!(
            kind(at(450.0, 100.0), at(450.0, 200.0)),
            Some(DragKind::Shrink),
            "down"
        );
        assert_eq!(
            kind(at(60.0, 300.0), at(60.0, 200.0)),
            Some(DragKind::Brightness)
        );
    }

    #[test]
    fn travel_is_upward_and_relative_to_the_height() {
        let Some(Gesture::Drag { travel, phase, .. }) = drag(at(100.0, 300.0), at(100.0, 100.0))
        else {
            panic!("not a drag");
        };
        assert_eq!(travel, 0.5);
        assert_eq!(phase, Phase::Ended);
    }

    #[test]
    fn a_held_finger_is_neither_a_tap_nor_a_drag() {
        let mut recognizer = Recognizer::default();
        let now = Instant::now();
        recognizer.start(at(800.0, 200.0), Room::Screen, SLOP);
        recognizer.ended(at(800.0, 200.0), SCREEN, now);
        recognizer.start(at(800.0, 200.0), Room::Screen, SLOP);
        assert_eq!(recognizer.hold(), Some(Gesture::Hold(Hold::Started)));
        assert_eq!(recognizer.hold(), None, "once");
        assert_eq!(recognizer.moved(at(800.0, 100.0), SCREEN), None);
        assert_eq!(
            recognizer.ended(at(800.0, 100.0), SCREEN, now),
            Some(Gesture::Hold(Hold::Ended))
        );
        recognizer.start(at(800.0, 200.0), Room::Screen, SLOP);
        assert_eq!(
            recognizer.ended(at(800.0, 200.0), SCREEN, now),
            Some(Gesture::Tap {
                side: Side::Right,
                count: 1
            }),
            "the hold between them breaks the count"
        );
        // A drag is not held, even if it stops.
        recognizer.start(at(800.0, 200.0), Room::Screen, SLOP);
        recognizer.moved(at(800.0, 100.0), SCREEN);
        assert_eq!(recognizer.hold(), None);
    }

    #[test]
    fn a_drag_is_not_a_tap() {
        let mut recognizer = Recognizer::default();
        let now = Instant::now();
        recognizer.start(at(800.0, 200.0), Room::Screen, SLOP);
        recognizer.ended(at(800.0, 200.0), SCREEN, now);
        recognizer.start(at(800.0, 200.0), Room::Screen, SLOP);
        recognizer.moved(at(800.0, 100.0), SCREEN);
        recognizer.ended(at(800.0, 100.0), SCREEN, now);
        recognizer.start(at(800.0, 200.0), Room::Screen, SLOP);
        assert_eq!(
            recognizer.ended(at(800.0, 200.0), SCREEN, now),
            Some(Gesture::Tap {
                side: Side::Right,
                count: 1
            }),
            "the drag between them breaks the count"
        );
    }
}
