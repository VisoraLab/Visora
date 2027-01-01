//! The options of playback, a tab of the panel of the tracks opened by the gear: speed,
//! the sleep timer, zoom, crop, repeat, the delays of the sound and of the subtitles, and the statistics. A
//! choice among several opens a page of its own in the tab, with a way back.

use common::settings::{Repeat, SleepTimer};
use gpui::{
    AnyElement, Context, Div, ElementId, IntoElement, SharedString, Stateful, Window, div,
    prelude::*, rgb,
};
use i18n::tr;
use ui::controls::{glyph, switch};
use ui::framing::{Crop, Zoom};
use ui::icons::icon;
use ui::names::{Explained as _, Named as _};
use ui::speed::{SPEEDS, speed_name};
use ui::store;

use super::{PlayerEvent, PlayerView};
use crate::{size, stepper};

/// What a tap on − or + adds to the delay of the sound, in seconds.
const AUDIO_DELAY_STEP: f64 = 0.05;
/// What a tap on − or + adds to the delay of the subtitles, in seconds.
const SUBTITLE_DELAY_STEP: f64 = 0.1;
/// A page of the tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Main,
    Speed,
    SleepTimer,
    Zoom,
    Crop,
}

/// What stays above the rows of the tab while they scroll: on a page of choices,
/// the way back to the first page.
pub fn header(view: &PlayerView, cx: &mut Context<PlayerView>) -> Option<AnyElement> {
    match view.options_page {
        Page::Main => None,
        Page::Speed | Page::SleepTimer | Page::Zoom | Page::Crop => Some(back(cx)),
    }
}

/// The rows of the tab, on the page it is at.
pub fn rows(view: &PlayerView, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
    match view.options_page {
        Page::Main => main(view, cx),
        Page::Speed => speeds(view, cx),
        Page::SleepTimer => sleep_timers(view, cx),
        Page::Zoom => zooms(view, cx),
        Page::Crop => crops(view, cx),
    }
}

fn main(view: &PlayerView, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
    let Some(media) = &view.media else {
        return Vec::new();
    };
    let player = &media.player;
    let repeat = view.settings.read(cx).data().repeat;
    let sleep_timer = view.settings.read(cx).data().sleep_timer;
    let statistics = view.settings.read(cx).data().playback.statistics;
    let audio_delay = player.audio_delay();
    let subtitle_delay = player.subtitle_timing().delay;
    vec![
        row(
            "speed",
            icon!("speed"),
            tr!("speed"),
            Some(speed_name(player.speed())),
            cx,
            |view, _, cx| {
                view.options_page = Page::Speed;
                cx.notify();
            },
        )
        .into_any_element(),
        row(
            "sleep-timer",
            icon!("recent"),
            tr!("sleep-timer"),
            Some(view.sleep.label(sleep_timer)),
            cx,
            |view, _, cx| {
                view.options_page = Page::SleepTimer;
                cx.notify();
            },
        )
        .into_any_element(),
        explained(
            view,
            row(
                "zoom",
                icon!("zoom"),
                tr!("zoom"),
                Some(media.chosen.framing.zoom.name()),
                cx,
                |view, _, cx| {
                    view.options_page = Page::Zoom;
                    cx.notify();
                },
            ),
            Some(tr!("zoom-about").into()),
            cx,
        ),
        explained(
            view,
            row(
                "crop",
                icon!("crop"),
                tr!("crop"),
                Some(media.chosen.framing.crop.name()),
                cx,
                |view, _, cx| {
                    view.options_page = Page::Crop;
                    cx.notify();
                },
            ),
            Some(tr!("crop-about").into()),
            cx,
        ),
        row(
            "repeat",
            icon!("repeat-right"),
            tr!("repeat"),
            Some(repeat_name(repeat).into()),
            cx,
            |view, _, cx| {
                store::update(&view.settings, cx, |settings| {
                    settings.repeat = settings.repeat.next()
                });
            },
        )
        .into_any_element(),
        stepper(
            "audio-delay",
            icon!("audio"),
            tr!("audio-delay"),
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
            tr!("subtitle-delay"),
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
            tr!("statistics"),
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
            tr!("more-settings"),
            None,
            cx,
            |_, _, cx| {
                cx.emit(PlayerEvent::OpenSettings);
                cx.notify();
            },
        )
        .into_any_element(),
    ]
}

fn speeds(view: &PlayerView, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
    let current = view.media.as_ref().map(|media| media.player.speed());
    SPEEDS
        .iter()
        .map(|&speed| {
            choice(
                view,
                ("speed", (speed * 100.0) as usize),
                speed_name(speed),
                None,
                current == Some(speed),
                cx,
                move |view, window, cx| {
                    if let Some(media) = &mut view.media {
                        media.player.set_speed(speed);
                    }
                    view.session = None;
                    view.options_page = Page::Main;
                    view.tick(window, cx);
                },
            )
        })
        .collect()
}

/// Kept until the app quits, instead of that of the settings.
fn sleep_timers(view: &PlayerView, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
    let current = (view.sleep).timer(view.settings.read(cx).data().sleep_timer);
    SleepTimer::CHOICES
        .iter()
        .enumerate()
        .map(|(index, &timer)| {
            choice(
                view,
                ("sleep-timer", index),
                timer.name(),
                None,
                current == timer,
                cx,
                move |view, window, cx| {
                    view.sleep.choose(timer);
                    view.plan_sleep(window, cx);
                    view.options_page = Page::Main;
                },
            )
        })
        .collect()
}

fn zooms(view: &PlayerView, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
    let current = view.media.as_ref().map(|media| media.chosen.framing.zoom);
    Zoom::ALL
        .iter()
        .enumerate()
        .map(|(index, &zoom)| {
            choice(
                view,
                ("zoom", index),
                zoom.name(),
                zoom.about(),
                current == Some(zoom),
                cx,
                move |view, _, cx| {
                    view.change_framing(cx, |framing| framing.zoom = zoom);
                    view.options_page = Page::Main;
                },
            )
        })
        .collect()
}

fn crops(view: &PlayerView, cx: &mut Context<PlayerView>) -> Vec<AnyElement> {
    let current = view.media.as_ref().map(|media| media.chosen.framing.crop);
    Crop::all()
        .enumerate()
        .map(|(index, crop)| {
            choice(
                view,
                ("crop", index),
                crop.name(),
                crop.about(),
                current == Some(crop),
                cx,
                move |view, _, cx| {
                    view.change_framing(cx, |framing| framing.crop = crop);
                    view.options_page = Page::Main;
                },
            )
        })
        .collect()
}

fn repeat_name(repeat: Repeat) -> String {
    match repeat {
        Repeat::Off => tr!("off"),
        Repeat::All => tr!("all"),
        Repeat::One => tr!("one"),
    }
}

/// A line with an icon, a name and its value, which does something when tapped.
fn row(
    id: &'static str,
    icon: &'static [u8],
    name: String,
    value: Option<SharedString>,
    cx: &mut Context<PlayerView>,
    action: impl Fn(&mut PlayerView, &mut Window, &mut Context<PlayerView>) + 'static,
) -> Stateful<Div> {
    line(id)
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(move |view, _, window, cx| action(view, window, cx)))
        .child(glyph(icon, theme::MUTED).size(size::ROW_ICON))
        .child(div().flex_1().min_w_0().child(name))
        .when_some(value, |row, value| {
            row.child(div().text_color(rgb(theme::MUTED)).child(value))
        })
}

/// `line`, with its tooltip, if it needs one, shown by a finger held on it.
fn explained(
    view: &PlayerView,
    line: Stateful<Div>,
    about: Option<SharedString>,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    match about {
        Some(about) => (view.hint)
            .over(line, about, |view: &mut PlayerView| &mut view.hint, cx)
            .into_any_element(),
        None => line.into_any_element(),
    }
}

/// A choice that is on or off, with its switch.
fn toggle(
    id: &'static str,
    icon: &'static [u8],
    name: String,
    on: bool,
    cx: &mut Context<PlayerView>,
    action: impl Fn(&mut PlayerView, &mut Context<PlayerView>) + 'static,
) -> AnyElement {
    line(id)
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(move |view, _, _, cx| action(view, cx)))
        .child(glyph(icon, theme::MUTED).size(size::ROW_ICON))
        .child(div().flex_1().min_w_0().child(name))
        .child(switch(on))
        .into_any_element()
}

/// A delay, in seconds, with − and + on each side.
fn stepper(
    id: &'static str,
    icon: &'static [u8],
    name: String,
    value: f64,
    enabled: bool,
    cx: &mut Context<PlayerView>,
    step: impl Fn(&mut PlayerView, f64, &mut Window, &mut Context<PlayerView>) + Clone + 'static,
) -> AnyElement {
    line(id)
        .when(!enabled, |line| line.opacity(0.5))
        .child(glyph(icon, theme::MUTED).size(size::ROW_ICON))
        // Wraps rather than pushing the buttons out of the panel.
        .child(div().flex_1().min_w_0().child(name))
        .child(stepper::stepper(
            id,
            format!("{:+.2} s", value),
            enabled,
            cx,
            step,
        ))
        .into_any_element()
}

/// One of several values, checked if it is the current one, with a tooltip if its
/// name does not say what it does.
fn choice(
    view: &PlayerView,
    id: impl Into<ElementId>,
    name: SharedString,
    about: Option<SharedString>,
    checked: bool,
    cx: &mut Context<PlayerView>,
    action: impl Fn(&mut PlayerView, &mut Window, &mut Context<PlayerView>) + 'static,
) -> AnyElement {
    let line = line(id)
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(move |view, _, window, cx| action(view, window, cx)))
        .child(div().w(size::ROW_ICON).when(checked, |mark| {
            mark.child(glyph(icon!("check-active"), theme::BRAND).size(size::ROW_ICON))
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(checked, |name| name.text_color(rgb(theme::BRAND)))
                .child(name),
        );
    explained(view, line, about, cx)
}

/// Back to the first page.
fn back(cx: &mut Context<PlayerView>) -> AnyElement {
    line("back")
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(|view, _, _, cx| {
            view.options_page = Page::Main;
            cx.notify();
        }))
        .border_b_1()
        .border_color(rgb(theme::BORDER))
        .child(glyph(icon!("chevron-left"), theme::MUTED).size(size::ROW_ICON))
        .child(tr!("back"))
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
