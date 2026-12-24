//! The menu of the options, opened by the button with three dots: speed, zoom,
//! repeat, the delays of the sound and of the subtitles, and the statistics. A choice among several
//! opens a page of its own, with a way back.

use gpui::{
    AnyElement, Context, Div, ElementId, IntoElement, SharedString, Stateful, Window, div,
    prelude::*, px, rgb,
};

use super::{PlayerEvent, PlayerView};
use crate::controls::{glyph, switch};
use crate::framing::Zoom;
use crate::icons::icon;
use crate::mobile::size;
use crate::playback::{SPEEDS, speed_name};
use crate::settings::Repeat;
use crate::store;

/// What a tap on − or + adds to the delay of the sound, in seconds.
const AUDIO_DELAY_STEP: f64 = 0.05;
/// What a tap on − or + adds to the delay of the subtitles, in seconds.
const SUBTITLE_DELAY_STEP: f64 = 0.1;

/// A page of the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Main,
    Speed,
    Zoom,
}

/// The menu, above the button that opened it.
pub fn menu(
    view: &PlayerView,
    page: Page,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let safe = window.insets().safe_area;
    let rows = match page {
        Page::Main => main(view, cx),
        Page::Speed => speeds(view, cx),
        Page::Zoom => zooms(view, cx),
    };
    div()
        .id("options")
        .occlude()
        .absolute()
        .right(safe.right + px(8.0))
        // Above the button that opens it, with a gap.
        .bottom(safe.bottom + super::controls::above_buttons() + px(12.0))
        .w(px(340.0))
        .max_h(window.viewport_size().height * 0.7)
        .overflow_y_scroll()
        .py_1()
        .rounded(px(12.0))
        .bg(rgb(theme::SURFACE_200))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .text_color(rgb(theme::INK))
        .children(rows)
}

fn main(view: &PlayerView, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
    let Some(media) = &view.media else {
        return Vec::new();
    };
    let player = &media.player;
    let repeat = view.settings.read(cx).data().repeat;
    let statistics = view.settings.read(cx).data().playback.statistics;
    let audio_delay = player.audio_delay();
    let subtitle_delay = player.subtitle_timing().delay;
    vec![
        row(
            "speed",
            icon!("speed"),
            "Speed",
            Some(speed_name(player.speed())),
            cx,
            |view, _, cx| {
                view.menu = Some(Page::Speed);
                cx.notify();
            },
        ),
        row(
            "zoom",
            icon!("zoom"),
            "Zoom",
            Some(media.chosen.framing.zoom.name().into()),
            cx,
            |view, _, cx| {
                view.menu = Some(Page::Zoom);
                cx.notify();
            },
        ),
        row(
            "repeat",
            icon!("repeat-right"),
            "Repeat",
            Some(repeat_name(repeat).into()),
            cx,
            |view, _, cx| {
                store::update(&view.settings, cx, |settings| {
                    settings.repeat = settings.repeat.next()
                });
            },
        ),
        stepper(
            "audio-delay",
            icon!("audio"),
            "Audio delay",
            audio_delay,
            player.can_delay_audio(),
            cx,
            |view, step, window, cx| {
                let Some(media) = &mut view.media else {
                    return;
                };
                let delay = media.player.audio_delay() + step * AUDIO_DELAY_STEP;
                media.player.set_audio_delay(delay);
                view.choose(cx, |chosen| chosen.audio_delay = delay);
                view.tick(window, cx);
            },
        ),
        stepper(
            "subtitle-delay",
            icon!("subtitles"),
            "Subtitle delay",
            subtitle_delay,
            player.subtitle_track().is_some(),
            cx,
            |view, step, window, cx| {
                let Some(media) = &mut view.media else {
                    return;
                };
                let mut timing = media.player.subtitle_timing();
                timing.delay += step * SUBTITLE_DELAY_STEP;
                media.player.set_subtitle_timing(timing);
                view.choose(cx, |chosen| chosen.subtitle_timing = timing);
                view.tick(window, cx);
            },
        ),
        toggle(
            "statistics",
            icon!("info"),
            "Statistics",
            statistics,
            cx,
            |view, cx| {
                store::update(&view.settings, cx, |settings| {
                    settings.playback.statistics ^= true
                });
            },
        ),
        row(
            "settings",
            icon!("settings"),
            "Settings",
            None,
            cx,
            |view, _, cx| {
                view.menu = None;
                cx.emit(PlayerEvent::OpenSettings);
                cx.notify();
            },
        ),
    ]
}

fn speeds(view: &PlayerView, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
    let current = view.media.as_ref().map(|media| media.player.speed());
    let mut rows = vec![back(cx)];
    let choices = SPEEDS.iter().map(|&speed| {
        choice(
            ("speed", (speed * 100.0) as usize),
            speed_name(speed),
            current == Some(speed),
            cx,
            move |view, window, cx| {
                if let Some(media) = &mut view.media {
                    media.player.set_speed(speed);
                }
                view.session = None;
                view.menu = Some(Page::Main);
                view.tick(window, cx);
            },
        )
    });
    rows.extend(choices);
    rows
}

fn zooms(view: &PlayerView, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
    let current = view.media.as_ref().map(|media| media.chosen.framing.zoom);
    let mut rows = vec![back(cx)];
    let choices = Zoom::ALL.iter().enumerate().map(|(index, &zoom)| {
        choice(
            ("zoom", index),
            zoom.name().into(),
            current == Some(zoom),
            cx,
            move |view, _, cx| {
                view.change_framing(cx, |framing| framing.zoom = zoom);
                view.menu = Some(Page::Main);
            },
        )
    });
    rows.extend(choices);
    rows
}

fn repeat_name(repeat: Repeat) -> &'static str {
    match repeat {
        Repeat::Off => "Off",
        Repeat::All => "All",
        Repeat::One => "One",
    }
}

/// A line with an icon, a name and its value, which does something when tapped.
fn row(
    id: &'static str,
    icon: &'static [u8],
    name: &'static str,
    value: Option<SharedString>,
    cx: &mut Context<PlayerView>,
    action: impl Fn(&mut PlayerView, &mut Window, &mut Context<PlayerView>) + 'static,
) -> AnyElement {
    line(id)
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(move |view, _, window, cx| action(view, window, cx)))
        .child(glyph(icon, theme::MUTED).size(size::ROW_ICON))
        .child(div().flex_1().child(name))
        .when_some(value, |row, value| {
            row.child(div().text_color(rgb(theme::MUTED)).child(value))
        })
        .into_any_element()
}

/// A choice that is on or off, with its switch.
fn toggle(
    id: &'static str,
    icon: &'static [u8],
    name: &'static str,
    on: bool,
    cx: &mut Context<PlayerView>,
    action: impl Fn(&mut PlayerView, &mut Context<PlayerView>) + 'static,
) -> AnyElement {
    line(id)
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(move |view, _, _, cx| action(view, cx)))
        .child(glyph(icon, theme::MUTED).size(size::ROW_ICON))
        .child(div().flex_1().child(name))
        .child(switch(on))
        .into_any_element()
}

/// A delay, in seconds, with − and + on each side.
fn stepper(
    id: &'static str,
    icon: &'static [u8],
    name: &'static str,
    value: f64,
    enabled: bool,
    cx: &mut Context<PlayerView>,
    step: impl Fn(&mut PlayerView, f64, &mut Window, &mut Context<PlayerView>) + Clone + 'static,
) -> AnyElement {
    let button = |label: &'static str, sign: f64, cx: &mut Context<PlayerView>| {
        let step = step.clone();
        div()
            .id((id, usize::from(sign > 0.0)))
            .size(px(48.0))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .text_lg()
            .bg(rgb(theme::SURFACE_300))
            .when(enabled, |button| {
                button
                    .active(|style| style.bg(rgb(theme::BORDER)))
                    .on_click(cx.listener(move |view, _, window, cx| step(view, sign, window, cx)))
            })
            .child(label)
    };
    line(id)
        .when(!enabled, |line| line.opacity(0.5))
        .child(glyph(icon, theme::MUTED).size(size::ROW_ICON))
        .child(div().flex_1().child(name))
        .child(button("−", -1.0, cx))
        .child(
            div()
                .w(px(72.0))
                .text_center()
                .child(format!("{:+.2} s", value)),
        )
        .child(button("+", 1.0, cx))
        .into_any_element()
}

/// One of several values, checked if it is the current one.
fn choice(
    id: impl Into<ElementId>,
    name: SharedString,
    checked: bool,
    cx: &mut Context<PlayerView>,
    action: impl Fn(&mut PlayerView, &mut Window, &mut Context<PlayerView>) + 'static,
) -> AnyElement {
    line(id)
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(move |view, _, window, cx| action(view, window, cx)))
        .child(div().w(size::ROW_ICON).when(checked, |mark| {
            mark.child(glyph(icon!("check-active"), theme::BRAND).size(size::ROW_ICON))
        }))
        .child(
            div()
                .flex_1()
                .when(checked, |name| name.text_color(rgb(theme::BRAND)))
                .child(name),
        )
        .into_any_element()
}

/// Back to the first page.
fn back(cx: &mut Context<PlayerView>) -> AnyElement {
    line("back")
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(|view, _, _, cx| {
            view.menu = Some(Page::Main);
            cx.notify();
        }))
        .border_b_1()
        .border_color(rgb(theme::BORDER))
        .child(glyph(icon!("chevron-left"), theme::MUTED).size(size::ROW_ICON))
        .child("Back")
        .into_any_element()
}

fn line(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .min_h(size::TOUCH)
}
