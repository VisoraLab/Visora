//! The controls of the player of the desktop: its bars, over the video and in
//! the picture in picture.

use std::ops::Range;

use gpui::{
    AnyElement, Bounds, Context, Div, InteractiveElement, IntoElement, ParentElement as _,
    PathBuilder, Pixels, Stateful, StatefulInteractiveElement, Styled, Window, canvas, div, fill,
    linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px, relative, rgb,
    rgba, size,
};
use ui::controls::{HANDLE, bar, button, clickable, colored_button, icon_box, slider, unavailable};
use ui::icons::icon;
use ui::layout;
use ui::tab::{SettingsTab, Tab, TracksTab};
use ui::tooltip::tooltip;

use crate::subtitle_options::SubtitleSlider;
use crate::video_options::ColorField;
use crate::view::{PlayerEvent, PlayerView};

/// Height of the bottom bar in full screen, where it covers the video.
pub const BAR_OVER_VIDEO: Pixels = px(46.0);

/// What the mouse can drag in the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slider {
    Timeline,
    Volume,
    Speed,
    AudioDelay,
    Color(ColorField),
    Subtitles(SubtitleSlider),
}

/// What the bottom bar shows.
pub struct Status {
    pub playing: bool,
    /// Where playback is. `None` without a file.
    pub position: Option<f64>,
    pub duration: Option<f64>,
    /// Shows the time left instead of the position.
    pub time_left: bool,
    pub volume: f32,
    /// The loudest that the user can choose.
    pub max_volume: f32,
    pub muted: bool,
    /// What the panel over the video shows, if it is open.
    pub panel_open: Option<Tab>,
    /// The page that the button of the settings opens.
    pub settings_tab: SettingsTab,
}

/// What the bottom bar shows of the lists beside the video.
pub struct Around {
    pub has_previous: bool,
    pub has_next: bool,
    pub lists_open: bool,
}

impl Status {
    /// How much was played, from 0 to 1. `None` without a duration.
    pub fn done(&self) -> Option<f32> {
        match (self.position, self.duration) {
            (Some(position), Some(duration)) if duration > 0.0 => {
                Some((position / duration).clamp(0.0, 1.0) as f32)
            }
            _ => None,
        }
    }

    /// Where playback is, or the time left.
    fn time(&self) -> String {
        match (self.position, self.duration) {
            (Some(position), Some(duration)) if self.time_left => {
                format!("−{}", layout::time(duration - position))
            }
            (Some(position), _) => layout::time(position),
            (None, _) => "--:--:--".into(),
        }
    }
}

/// Over the video, in the window of the picture in picture: the way back in
/// the top right corner, playback in the middle, and a bar at the bottom.
pub fn pip_controls(
    status: &Status,
    cues: Vec<Range<f32>>,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let view = cx.entity();
    let (speaker, filled) = speaker(status);
    let leave = div()
        .absolute()
        .top_2()
        .right_2()
        .rounded(px(6.0))
        .bg(rgba(theme::PANEL))
        .occlude()
        .child(
            button("leave-pip", icon!("pip"), cx, |_, _, cx| {
                cx.emit(PlayerEvent::LeavePip);
            })
            .tooltip(tooltip("Back to the Window (Esc)")),
        );
    let (play, play_name) = play_icon(status.playing);
    let middle = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            icon_box(play, theme::INK)
                .id("play")
                .size(px(48.0))
                .rounded_full()
                .bg(rgba(theme::PANEL))
                .cursor_pointer()
                .occlude()
                .hover(|style| style.bg(rgb(theme::SURFACE_300)))
                .tooltip(tooltip(play_name))
                .on_click(cx.listener(|view, _, window, cx| view.toggle_play(window, cx))),
        );
    let (screen, _) = fullscreen_icon(window);
    let bar = bar("pip-controls")
        .absolute()
        .bottom_0()
        .left_0()
        .h(BAR_OVER_VIDEO)
        .gap_2()
        .bg(rgba(theme::PANEL))
        .child(clock("position", status.time(), status, cx))
        .child(
            slider(
                Slider::Timeline,
                timeline(status.done(), cues),
                view.clone(),
            )
            .flex_1()
            .min_w_0(),
        )
        .child(button("mute", speaker, cx, PlayerView::toggle_mute))
        .child(
            slider(Slider::Volume, volume_wedge(filled), view)
                .flex_none()
                .w(px(40.0)),
        )
        .child(button("fullscreen", screen, cx, |_, window, _| {
            window.toggle_fullscreen()
        }));
    // Not a place to click: the window moves from the video below.
    div()
        .absolute()
        .inset_0()
        .child(middle)
        .child(leave)
        .child(bar)
        .into_any_element()
}

/// A time beside the timeline. A click on it shows the time left instead of the
/// position, and back.
fn clock(
    id: &'static str,
    time: String,
    status: &Status,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let clock = div()
        .id(id)
        .flex_none()
        // Digits have different widths, and the time left a sign: keep the
        // timeline still.
        .min_w(px(64.0))
        .py_1()
        .rounded(px(6.0))
        .flex()
        .justify_center()
        .child(time);
    match status.position.and(status.duration) {
        Some(_) => clickable(clock, cx, PlayerView::toggle_time_left),
        None => clock,
    }
}

fn play_icon(playing: bool) -> (&'static [u8], &'static str) {
    match playing {
        true => (icon!("pause"), "Pause (Space)"),
        false => (icon!("play"), "Play (Space)"),
    }
}

/// To enter full screen, or leave it.
pub fn fullscreen_icon(window: &Window) -> (&'static [u8], &'static str) {
    match window.is_fullscreen() {
        true => (icon!("fullscreen-active"), "Exit Fullscreen (F)"),
        false => (icon!("fullscreen"), "Fullscreen (F)"),
    }
}

/// The icon of the volume, and how much of the slider is filled.
fn speaker(status: &Status) -> (&'static [u8], f32) {
    let volume = if status.muted { 0.0 } else { status.volume };
    let icon = match volume {
        v if v <= 0.0 => icon!("volume-none"),
        v if v < 0.34 => icon!("volume-low"),
        v if v < 0.67 => icon!("volume-medium"),
        _ => icon!("volume-high"),
    };
    (icon, volume / status.max_volume)
}

/// The main button, in the colour of the brand.
fn play_button(playing: bool, cx: &mut Context<PlayerView>) -> Stateful<Div> {
    let (icon, _) = play_icon(playing);
    icon_box(icon, theme::ON_BRAND)
        .id("play")
        .w(px(40.0))
        .cursor_pointer()
        .bg(rgb(theme::BRAND))
        .hover(|style| style.bg(rgb(theme::BRAND_STRONG)))
        .on_click(cx.listener(|view, _, window, cx| view.toggle_play(window, cx)))
}

/// Goes to another media, if there is one.
fn step_button(
    id: &'static str,
    icon: &'static [u8],
    step: PlayerEvent,
    enabled: bool,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    if enabled {
        button(id, icon, cx, move |_, _, cx| cx.emit(step.clone())).into_any_element()
    } else {
        unavailable(icon).into_any_element()
    }
}

/// Where there are subtitles, at the bottom of the timeline.
fn marks(ranges: Vec<Range<f32>>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            for range in &ranges {
                let left = bounds.left() + bounds.size.width * range.start;
                let width = bounds.size.width * (range.end - range.start);
                let mark = Bounds::new(
                    point(left, bounds.top()),
                    size(width.max(px(1.0)), bounds.size.height),
                );
                window.paint_quad(fill(mark, rgb(theme::ACCENT)));
            }
        },
    )
    .absolute()
    .left_0()
    .bottom_0()
    .w_full()
    .h(px(3.0))
}

/// The timeline, played up to `done`, from 0 to 1. `None` without a duration.
/// `cues` is where to mark subtitles.
fn timeline(done: Option<f32>, cues: Vec<Range<f32>>) -> Div {
    div()
        .relative()
        .w_full()
        .h(px(20.0))
        .rounded(px(4.0))
        .bg(rgb(theme::SURFACE_100))
        .when_some(done, |track, done| {
            track.child(
                div()
                    .h_full()
                    .w(relative(done))
                    .min_w(HANDLE)
                    .flex()
                    .justify_end()
                    .rounded(px(4.0))
                    .bg(rgba(theme::BRAND_DIM))
                    .child(
                        div()
                            .h_full()
                            .w(HANDLE)
                            .rounded(px(2.0))
                            .bg(rgb(theme::BRAND)),
                    ),
            )
        })
        .when(!cues.is_empty(), |track| track.child(marks(cues)))
}

/// A wedge that opens to the right, filled up to `volume`, from 0 to 1.
fn volume_wedge(volume: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            // Spread over the whole wedge, however much of it is filled.
            let filled = linear_gradient(
                90.0,
                linear_color_stop(rgb(theme::ACCENT), 0.0),
                linear_color_stop(rgb(theme::BRAND), 1.0 / volume.max(0.01)),
            );
            for (to, color) in [(1.0, rgb(theme::SURFACE_100).into()), (volume, filled)] {
                if to <= 0.0 {
                    continue;
                }
                let [start, end] = [0.0, to].map(|at| {
                    let x = bounds.origin.x + bounds.size.width * at;
                    let half = bounds.size.height * (0.15 + 0.35 * at);
                    let middle = bounds.center().y;
                    [point(x, middle - half), point(x, middle + half)]
                });
                let mut path = PathBuilder::fill();
                path.move_to(start[0]);
                path.line_to(end[0]);
                path.line_to(end[1]);
                path.line_to(start[1]);
                path.close();
                match path.build() {
                    Ok(path) => window.paint_path(path, color),
                    Err(e) => log::warn!("cannot draw the volume: {e}"),
                }
            }
        },
    )
    .w_full()
    .h(px(16.0))
}

/// A part of the bottom bar where a click closes the panel over the video, as one
/// on the video does. The buttons of the panel are not in it: they close it
/// themselves, or show another tab.
fn closes_panel(cx: &mut Context<PlayerView>) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .capture_any_mouse_down(cx.listener(|view, _, window, cx| view.pressed_around(window, cx)))
}

/// Below the video, or over it in full screen.
pub fn bottom_bar(
    status: &Status,
    cues: Vec<Range<f32>>,
    around: &Around,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> AnyElement {
    let view = cx.entity();
    let duration = (status.duration).map_or("--:--:--".into(), layout::time);
    let (speaker, filled) = speaker(status);
    bar("controls")
        .gap_3()
        .map(|bar| {
            if window.is_fullscreen() {
                bar.absolute()
                    .bottom_0()
                    .left_0()
                    .bg(rgba(theme::PANEL))
                    .h(BAR_OVER_VIDEO)
            } else {
                bar.h(px(44.0))
            }
        })
        .child(
            closes_panel(cx)
                .flex_1()
                .min_w_0()
                .child(step_button(
                    "previous",
                    icon!("previous"),
                    PlayerEvent::Previous,
                    around.has_previous,
                    cx,
                ))
                .child(play_button(status.playing, cx))
                .child(step_button(
                    "next",
                    icon!("next"),
                    PlayerEvent::Next,
                    around.has_next,
                    cx,
                ))
                .child(clock("position", status.time(), status, cx))
                .child(
                    slider(
                        Slider::Timeline,
                        timeline(status.done(), cues),
                        view.clone(),
                    )
                    .flex_1()
                    .min_w_0(),
                )
                .child(clock("duration", duration, status, cx))
                .child(button("mute", speaker, cx, PlayerView::toggle_mute))
                .child(
                    slider(Slider::Volume, volume_wedge(filled), view)
                        .flex_none()
                        .w(px(56.0)),
                ),
        )
        .children(
            [
                (
                    "audio-tracks",
                    icon!("audio"),
                    Tab::Tracks(TracksTab::Audio),
                    status.panel_open == Some(Tab::Tracks(TracksTab::Audio)),
                ),
                (
                    "subtitle-tracks",
                    icon!("subtitles"),
                    Tab::Tracks(TracksTab::Subtitles),
                    status.panel_open == Some(Tab::Tracks(TracksTab::Subtitles)),
                ),
                (
                    "settings",
                    icon!("playback-settings"),
                    Tab::Settings(status.settings_tab),
                    matches!(status.panel_open, Some(Tab::Settings(_))),
                ),
            ]
            .map(|(id, icon, tab, is_open)| {
                let color = if is_open { theme::BRAND } else { theme::INK };
                colored_button(id, icon, color, cx, move |view, window, cx| {
                    let tab = (!is_open).then_some(tab);
                    view.show_panel(tab, window, cx);
                })
            }),
        )
        .child(
            closes_panel(cx)
                .flex_none()
                .child(colored_button(
                    "lists",
                    icon!("lists"),
                    if around.lists_open {
                        theme::BRAND
                    } else {
                        theme::INK
                    },
                    cx,
                    |_, _, cx| cx.emit(PlayerEvent::ToggleLists),
                ))
                .when(window.is_fullscreen(), |bar| {
                    let (icon, _) = fullscreen_icon(window);
                    bar.child(button("windowed", icon, cx, |_, window, _| {
                        window.toggle_fullscreen()
                    }))
                }),
        )
        .into_any_element()
}
