//! The page of the settings, over the whole screen. It only changes the same
//! [`Settings`] as on the desktop, which the player follows, and the folders of the
//! library.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, DispatchPhase, Entity, EventEmitter, IntoElement, LongPressEvent,
    Render, SharedString, TouchPhase, Window, canvas, div, prelude::*, px, rgb,
};

use crate::controls::{glyph, switch};
use crate::icons::icon;
use crate::mobile::{java, size};
use crate::settings::{Color, FontSize, Settings, Speakers};
use crate::state::State;
use crate::store::{self, Store};

/// Sent to the view that shows the page.
pub enum SettingsEvent {
    Closed,
}

pub struct SettingsPage {
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
}

/// A setting that is on or off.
struct Toggle {
    id: &'static str,
    name: &'static str,
    on: bool,
    change: fn(&mut Settings),
}

impl SettingsPage {
    pub fn new(
        state: Entity<Store<State>>,
        settings: Entity<Store<Settings>>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state, settings }
    }

    fn toggle(&self, toggle: Toggle, cx: &mut Context<Self>) -> AnyElement {
        let Toggle {
            id,
            name,
            on,
            change,
        } = toggle;
        row(id)
            .on_click(cx.listener(move |page, _, _, cx| {
                store::update(&page.settings, cx, change);
            }))
            .child(div().flex_1().child(name))
            .child(div().id((id, 1usize)).child(switch(on)))
            .into_any_element()
    }

    /// A setting with several values: a tap chooses the next one.
    fn cycle(
        &self,
        id: &'static str,
        name: &'static str,
        value: &'static str,
        change: fn(&mut Settings),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        row(id)
            .on_click(cx.listener(move |page, _, _, cx| {
                store::update(&page.settings, cx, change);
            }))
            .child(div().flex_1().child(name))
            .child(div().text_color(rgb(theme::BRAND)).child(value))
            .into_any_element()
    }

    /// A colour among those offered, as on the desktop: a tap chooses the next one.
    fn color(
        &self,
        id: &'static str,
        name: &'static str,
        current: Color,
        change: fn(&mut Settings, Color),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let choices = theme::SUBTITLE_CHOICES;
        let index = choices
            .iter()
            .position(|&(_, color)| Color(color) == current);
        let (_, after) = choices[index.map_or(0, |index| (index + 1) % choices.len())];
        let label: SharedString = match index {
            Some(index) => choices[index].0.into(),
            None => current.to_string().into(),
        };
        row(id)
            .on_click(cx.listener(move |page, _, _, cx| {
                store::update(&page.settings, cx, |settings| {
                    change(settings, Color(after))
                });
            }))
            .child(div().flex_1().child(name))
            .child(div().text_color(rgb(theme::BRAND)).child(label))
            .child(
                div()
                    .size(px(24.0))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .bg(rgb(current.0)),
            )
            .into_any_element()
    }

    fn folder(&self, index: usize, folder: PathBuf, cx: &mut Context<Self>) -> AnyElement {
        let name = crate::library::name(&folder);
        let path: SharedString = folder.display().to_string().into();
        row(("folder", index))
            .child(glyph(icon!("folder"), theme::BRAND).size(size::ROW_ICON))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(name)
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(rgb(theme::MUTED))
                            .child(path),
                    ),
            )
            .child(
                div()
                    .id(("remove-folder", index))
                    .size(size::TOUCH)
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .active(|style| style.bg(rgb(theme::SURFACE_300)))
                    .on_click(cx.listener(move |page, _, _, cx| {
                        store::update(&page.state, cx, |state| state.folders.remove(&folder));
                    }))
                    .child(glyph(icon!("remove"), theme::MUTED).size(size::ROW_ICON)),
            )
            .into_any_element()
    }
}

impl EventEmitter<SettingsEvent> for SettingsPage {}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let safe = window.insets().safe_area;
        let settings = self.settings.read(cx).data().clone();
        let folders: Vec<PathBuf> = self
            .state
            .read(cx)
            .data()
            .folders
            .iter()
            .map(Path::to_owned)
            .collect();
        let playback = [
            Toggle {
                id: "play-next",
                name: "Play the next media at the end",
                on: settings.playback.play_next,
                change: |settings| settings.playback.play_next ^= true,
            },
            Toggle {
                id: "statistics",
                name: "Show the statistics over the video",
                on: settings.playback.statistics,
                change: |settings| settings.playback.statistics ^= true,
            },
            Toggle {
                id: "resume",
                name: "Resume where I left off",
                on: settings.history.resume,
                change: |settings| settings.history.resume ^= true,
            },
            Toggle {
                id: "remember",
                name: "Remember the positions",
                on: settings.history.remember,
                change: |settings| settings.history.remember ^= true,
            },
        ];
        let video = [
            Toggle {
                id: "hardware",
                name: "Decode on the GPU",
                on: settings.video.hardware,
                change: |settings| settings.video.hardware ^= true,
            },
            Toggle {
                id: "keep-screen-on",
                name: "Keep the screen on during a video",
                on: settings.video.keep_screen_on,
                change: |settings| settings.video.keep_screen_on ^= true,
            },
        ];
        let night_mode = Toggle {
            id: "night-mode",
            name: "Night mode",
            on: settings.audio.night_mode,
            change: |settings| settings.audio.night_mode ^= true,
        };
        let subtitles = [
            Toggle {
                id: "subtitles-enabled",
                name: "Show subtitles",
                on: settings.subtitles.enabled,
                change: |settings| settings.subtitles.enabled ^= true,
            },
            Toggle {
                id: "subtitle-files",
                name: "Load the subtitle files beside a media",
                on: settings.subtitles.load_files,
                change: |settings| settings.subtitles.load_files ^= true,
            },
        ];
        let mut rows = vec![heading("Playback")];
        rows.extend(playback.into_iter().map(|toggle| self.toggle(toggle, cx)));
        rows.push(heading("Video"));
        rows.extend(video.into_iter().map(|toggle| self.toggle(toggle, cx)));
        rows.push(heading("Audio"));
        rows.push(self.toggle(night_mode, cx));
        rows.push(self.cycle(
            "speakers",
            "Speakers",
            settings.audio.stereo.name(),
            |settings| settings.audio.stereo = next(&Speakers::ALL, settings.audio.stereo),
            cx,
        ));
        rows.push(heading("Subtitles"));
        rows.extend(subtitles.into_iter().map(|toggle| self.toggle(toggle, cx)));
        rows.push(self.cycle(
            "subtitle-size",
            "Size",
            settings.subtitles.size.name(),
            |settings| settings.subtitles.size = next(&FontSize::ALL, settings.subtitles.size),
            cx,
        ));
        rows.push(self.color(
            "subtitle-color",
            "Color",
            settings.subtitles.color,
            |settings, color| settings.subtitles.color = color,
            cx,
        ));
        rows.push(self.color(
            "subtitle-outline",
            "Outline color",
            settings.subtitles.outline_color,
            |settings, color| settings.subtitles.outline_color = color,
            cx,
        ));
        rows.push(heading("Library"));
        if folders.is_empty() {
            rows.push(
                div()
                    .px_4()
                    .py_3()
                    .text_color(rgb(theme::MUTED))
                    .child("No folder yet.")
                    .into_any_element(),
            );
        }
        rows.extend(
            folders
                .into_iter()
                .enumerate()
                .map(|(index, folder)| self.folder(index, folder, cx)),
        );
        rows.push(heading("About"));
        rows.push(
            row("version")
                .relative()
                // A long press copies it, for a bug report.
                .child(long_press(|_, _| java::copy_text(crate::VERSION)))
                .child(div().flex_1().child(crate::NAME))
                .child(div().text_color(rgb(theme::MUTED)).child(crate::VERSION))
                .into_any_element(),
        );
        div()
            .id("settings")
            .occlude()
            .size_full()
            .flex()
            .flex_col()
            .pt(safe.top)
            .pb(safe.bottom)
            .pl(safe.left)
            .pr(safe.right)
            .bg(rgb(theme::SURFACE_100))
            .text_color(rgb(theme::INK))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(size::BAR)
                    .px_1()
                    .child(
                        div()
                            .id("close-settings")
                            .size(size::TOUCH)
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .active(|style| style.bg(rgb(theme::SURFACE_300)))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::Closed)))
                            .child(glyph(icon!("arrow-left"), theme::INK).size(size::ICON)),
                    )
                    .child(div().text_xl().child("Settings")),
            )
            .child(
                div()
                    .id("settings-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .pb_4()
                    .children(rows),
            )
    }
}

fn heading(name: &'static str) -> AnyElement {
    div()
        .px_4()
        .pt_6()
        .pb_2()
        .text_sm()
        .text_color(rgb(theme::BRAND))
        .child(name)
        .into_any_element()
}

fn row(id: impl Into<gpui::ElementId>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .min_h(size::ROW)
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
}

/// Over its parent, which must be `relative`: calls `action` when a finger stays on it.
/// Scrolling still works, as only a press that stays is claimed.
fn long_press(action: impl Fn(&mut Window, &mut App) + 'static) -> impl IntoElement {
    let action = Rc::new(action);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let action = action.clone();
            window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble
                    && event.phase == TouchPhase::Started
                    && bounds.contains(&event.start_position)
                {
                    window.prevent_default();
                    action(window, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// The value after `current` in `all`, and the first after the last.
fn next<T: Copy + PartialEq>(all: &[T], current: T) -> T {
    let index = all.iter().position(|value| *value == current).unwrap_or(0);
    all[(index + 1) % all.len()]
}
