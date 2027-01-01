//! The drawer on the left of the library, which leads to its pages. The button in the
//! corner opens it, and so does a finger that slides toward the right anywhere on the
//! library, but where the system takes swipes; sliding back closes it.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, IntoElement, Pixels, RenderOnce, SpringConfig, SpringState, TouchPhase, Window, div,
    prelude::*, px, rgb, rgba,
};
use i18n::tr;
use ui::controls::glyph;
use ui::icons::icon;

use crate::size;
use crate::swipe::{Step, Swipe};

/// At most, beside the shade.
const WIDTH: Pixels = px(320.0);
/// Of the window, when it is narrower.
const WIDTH_SHARE: f32 = 0.8;
/// How the drawer reaches where it goes, as in Material 3: from the speed of the
/// finger, barely past its end. A damping ratio of 0.9. Through `motion::spring`.
const SETTLE: SpringConfig = SpringConfig::new(700.0, 47.6, 1.0);
/// Closer than that to where it goes, and slower, it is there.
const AT_REST: f32 = 0.001;
/// A late picture does not make it jump.
const LONGEST_FRAME: Duration = Duration::from_millis(50);

/// A page of the drawer: where the user starts browsing from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    /// The media played lately and the folders.
    Home,
    /// The folders added by the user.
    Library,
    /// Every media played, the last one first.
    History,
    /// The devices whose library the user added.
    Stream,
}

impl Destination {
    const ALL: [Self; 4] = [Self::Home, Self::Library, Self::History, Self::Stream];

    pub fn name(self) -> String {
        match self {
            Self::Home => tr!("home"),
            Self::Library => tr!("library"),
            Self::History => tr!("history"),
            Self::Stream => tr!("stream"),
        }
    }

    fn icon(self) -> &'static [u8] {
        match self {
            Self::Home => icon!("home"),
            Self::Library => icon!("folder"),
            Self::History => icon!("recent"),
            Self::Stream => icon!("streaming"),
        }
    }
}

/// Whether the drawer is open, and how much of it is drawn while it moves.
pub struct Drawer {
    open: bool,
    /// How much of it is shown, from 0 to 1, and how fast that changes.
    spring: SpringState,
    /// The last picture it moved in.
    moved_at: Option<Instant>,
    swipe: Swipe,
    /// How much of it the finger shows, while it slides.
    dragged: Option<f32>,
}

impl Drawer {
    pub fn new() -> Self {
        Self {
            open: false,
            spring: SpringState::default(),
            moved_at: None,
            swipe: Swipe::default(),
            dragged: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
        self.dragged = None;
    }

    /// How much of it to draw, from 0 to 1. Asks for the next picture while it moves.
    pub fn shown(&mut self, window: &Window, cx: &App) -> f32 {
        if let Some(shown) = self.dragged {
            return shown;
        }
        let target = if self.open { 1.0 } else { 0.0 };
        let at_rest =
            (self.spring.position - target).abs() < AT_REST && self.spring.velocity.abs() < AT_REST;
        if at_rest || cx.reduce_motion() {
            self.spring = SpringState {
                position: target,
                velocity: 0.0,
            };
            self.moved_at = None;
            return target;
        }
        let now = Instant::now();
        let elapsed = (self.moved_at).map_or(Duration::ZERO, |at| now.duration_since(at));
        let elapsed = elapsed.min(LONGEST_FRAME).as_secs_f32();
        self.spring = ui::motion::spring(SETTLE).step(self.spring, target, elapsed);
        self.moved_at = Some(now);
        window.request_animation_frame();
        self.spring.position.clamp(0.0, 1.0)
    }

    /// A step of a finger sliding on the screen, `dx` and `dy` since the last one.
    /// `may_start` says whether a slide may start where this one did. Returns whether
    /// the drawer took it, which nothing else must then see.
    pub fn slid(
        &mut self,
        phase: TouchPhase,
        dx: Pixels,
        dy: Pixels,
        window: &Window,
        may_start: impl FnOnce() -> bool,
    ) -> bool {
        let width = width(window);
        let now = Instant::now();
        let step = (self.swipe).step(phase, dx, dy, now, width, self.open, may_start);
        let Some(step) = step else {
            return false;
        };
        match step {
            Step::Moved(shown) => self.dragged = Some(shown),
            Step::Released { open, shown, speed } => {
                self.open = open;
                self.dragged = None;
                self.spring = SpringState {
                    position: shown,
                    velocity: ui::motion::slowed_speed(speed),
                };
                self.moved_at = None;
            }
        }
        true
    }
}

/// Shows the page of a destination.
type OnChoose = Rc<dyn Fn(Destination, &mut Window, &mut App)>;
type OnClose = Box<dyn Fn(&mut Window, &mut App)>;

/// The drawer over the library, with the shade beside it, `shown` from 0 to 1.
#[derive(IntoElement)]
pub struct Panel {
    shown: f32,
    current: Destination,
    on_choose: OnChoose,
    on_close: OnClose,
}

impl Panel {
    pub fn new(
        shown: f32,
        current: Destination,
        on_choose: impl Fn(Destination, &mut Window, &mut App) + 'static,
        on_close: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            shown,
            current,
            on_choose: Rc::new(on_choose),
            on_close: Box::new(on_close),
        }
    }
}

impl RenderOnce for Panel {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let width = width(window);
        let safe = window.insets().safe_area;
        let on_choose = self.on_choose;
        let items = Destination::ALL.into_iter().map(|destination| {
            let current = destination == self.current;
            let color = if current { theme::BRAND } else { theme::MUTED };
            let on_choose = on_choose.clone();
            div()
                .id(destination.name())
                .flex()
                .items_center()
                .gap_4()
                .mx_2()
                .px_4()
                .min_h(size::TOUCH)
                .rounded_full()
                .when(current, |item| item.bg(rgb(theme::SURFACE_300)))
                .active(|style| style.bg(rgb(theme::SURFACE_300)))
                .on_click(move |_, window, cx| on_choose(destination, window, cx))
                .child(glyph(destination.icon(), color).size(size::ROW_ICON))
                .child(destination.name())
        });
        let on_close = self.on_close;
        div()
            .absolute()
            .inset_0()
            .child(
                // A tap beside the drawer closes it.
                div()
                    .id("drawer-shade")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .bg(rgba(theme::SHADE))
                    .opacity(self.shown)
                    .on_click(move |_, window, cx| on_close(window, cx)),
            )
            .child(
                div()
                    .id("drawer")
                    .occlude()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(-(width + safe.left) * (1.0 - self.shown))
                    .w(width + safe.left)
                    .pt(safe.top)
                    .pb(safe.bottom)
                    .pl(safe.left)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .bg(rgb(theme::SURFACE_200))
                    .text_color(rgb(theme::INK))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(size::BAR)
                            .px_6()
                            .text_xl()
                            .child(ui::app_info::NAME),
                    )
                    .children(items),
            )
    }
}

/// The width of the drawer in this window, beside the inset on its left.
fn width(window: &Window) -> Pixels {
    let safe = window.insets().safe_area;
    let viewport = window.viewport_size().width - safe.left - safe.right;
    (viewport * WIDTH_SHARE).min(WIDTH)
}
