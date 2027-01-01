//! What the page of each section holds.

use std::path::{Path, PathBuf};

use common::settings::{AudioSettings, Settings, SharingSettings};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px, rgb};
use i18n::tr;
use ui::controls::glyph;
use ui::icons::icon;
use ui::update::{Status, Updater};

use super::choices::Choice;
use super::{Page, Reset, SettingsPage, heading, row};
use crate::{size, stepper::stepper};

/// What a tap on − or + adds to the opacity behind the subtitles, in percent.
const OPACITY_STEP: i32 = 10;
/// What a tap on − or + moves the subtitles, in pixels.
const OFFSET_STEP: i32 = 5;

/// A group of settings, with a page of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    General,
    Interface,
    Playback,
    Video,
    Audio,
    Subtitles,
    Library,
    Sharing,
}

/// A setting that is on or off.
struct Toggle {
    id: &'static str,
    name: String,
    note: Option<String>,
    on: bool,
    change: fn(&mut Settings),
}

impl Section {
    pub const ALL: [Self; 8] = [
        Self::General,
        Self::Interface,
        Self::Playback,
        Self::Video,
        Self::Audio,
        Self::Subtitles,
        Self::Library,
        Self::Sharing,
    ];

    pub fn name(self) -> String {
        match self {
            Self::General => tr!("page-general"),
            Self::Interface => tr!("page-interface"),
            Self::Playback => tr!("playback"),
            Self::Video => tr!("video"),
            Self::Audio => tr!("audio"),
            Self::Subtitles => tr!("subtitles"),
            Self::Library => tr!("library"),
            Self::Sharing => tr!("sharing"),
        }
    }

    pub fn icon(self) -> &'static [u8] {
        match self {
            Self::General => icon!("settings"),
            Self::Interface => icon!("interface"),
            Self::Playback => icon!("playback"),
            Self::Video => icon!("video"),
            Self::Audio => icon!("audio"),
            Self::Subtitles => icon!("subtitles"),
            Self::Library => icon!("folder"),
            Self::Sharing => icon!("streaming"),
        }
    }

    /// Gives their first value to the settings that its page shows, and to no other:
    /// those that only the desktop shows stay as they are. `None` for the pages
    /// without one.
    pub fn reset(self) -> Option<fn(&mut Settings)> {
        Some(match self {
            Self::General | Self::Library => return None,
            Self::Interface => |settings| {
                let first = Settings::default();
                settings.window.language = first.window.language;
                settings.window.animations = first.window.animations;
            },
            Self::Playback => |settings| {
                let first = Settings::default();
                settings.history.resume = first.history.resume;
                settings.playback.play_next = first.playback.play_next;
                settings.controls.hold_speed = first.controls.hold_speed;
            },
            Self::Video => |settings| settings.video = Default::default(),
            Self::Audio => |settings| {
                let first = AudioSettings::default();
                settings.audio.night_mode = first.night_mode;
                settings.audio.stereo = first.stereo;
                settings.audio.language = first.language;
            },
            Self::Subtitles => |settings| settings.subtitles = Default::default(),
            Self::Sharing => |settings| {
                let first = SharingSettings::default();
                settings.sharing.automatic = first.automatic;
                settings.sharing.awake_unread = first.awake_unread;
            },
        })
    }
}

impl SettingsPage {
    /// The lines of the page of `section`.
    pub(super) fn section(
        &mut self,
        section: Section,
        settings: &Settings,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = match section {
            Section::General => self.general(settings, cx),
            Section::Interface => vec![
                heading(tr!("interface-language")),
                self.link(Choice::Language, settings, None, cx),
                heading(tr!("motion")),
                self.toggle(
                    Toggle {
                        id: "animations",
                        name: tr!("animations"),
                        note: Some(tr!("animations-about")),
                        on: settings.window.animations,
                        change: |settings| settings.window.animations ^= true,
                    },
                    cx,
                ),
            ],
            Section::Playback => vec![
                heading(tr!("start")),
                self.toggle(
                    Toggle {
                        id: "resume",
                        name: tr!("resume"),
                        note: None,
                        on: settings.history.resume,
                        change: |settings| settings.history.resume ^= true,
                    },
                    cx,
                ),
                heading(tr!("order")),
                self.toggle(
                    Toggle {
                        id: "play-next",
                        name: tr!("play-next-automatically"),
                        note: None,
                        on: settings.playback.play_next,
                        change: |settings| settings.playback.play_next ^= true,
                    },
                    cx,
                ),
                heading(tr!("speed")),
                self.link(Choice::HoldSpeed, settings, None, cx),
            ],
            Section::Video => vec![
                heading(tr!("output")),
                self.toggle(
                    Toggle {
                        id: "hardware",
                        name: tr!("hardware-decoding"),
                        note: Some(tr!("hardware-decoding-about-phone")),
                        on: settings.video.hardware,
                        change: |settings| settings.video.hardware ^= true,
                    },
                    cx,
                ),
            ],
            Section::Audio => vec![
                heading(tr!("volume")),
                self.toggle(
                    Toggle {
                        id: "night-mode",
                        name: tr!("night-mode"),
                        note: Some(tr!("night-mode-about")),
                        on: settings.audio.night_mode,
                        change: |settings| settings.audio.night_mode ^= true,
                    },
                    cx,
                ),
                heading(tr!("output")),
                self.link(Choice::Speakers, settings, None, cx),
                heading(tr!("tracks")),
                self.link(Choice::AudioLanguage, settings, None, cx),
            ],
            Section::Subtitles => self.subtitles(settings, cx),
            Section::Library => self.library(cx),
            Section::Sharing => vec![
                heading(tr!("start")),
                self.toggle(
                    Toggle {
                        id: "share-on-start",
                        name: tr!("share-at-start"),
                        note: Some(tr!("share-at-start-about")),
                        on: settings.sharing.automatic,
                        change: |settings| settings.sharing.automatic ^= true,
                    },
                    cx,
                ),
                heading(tr!("sleep")),
                self.link(Choice::AwakeUnread, settings, None, cx),
            ],
        };
        if section.reset().is_some() {
            rows.push(div().h_4().into_any_element());
            rows.push(self.erase_button(
                Reset::Section(section),
                None,
                tr!("reset-to-default"),
                cx,
            ));
        }
        rows
    }

    fn general(&mut self, settings: &Settings, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let updates = match self.updater.read(cx).is_supported() {
            true => self.updates(settings, cx),
            false => Vec::new(),
        };
        let rows = vec![
            heading(tr!("playback")),
            self.link(Choice::SleepTimer, settings, None, cx),
            heading(tr!("settings")),
            self.erase_button(
                Reset::All,
                Some((tr!("reset-all-settings"), tr!("reset-all-settings-about"))),
                tr!("reset"),
                cx,
            ),
        ];
        updates.into_iter().chain(rows).collect()
    }

    /// Whether to look for a newer build each day, and a line to look now, which
    /// shows what was found.
    fn updates(&mut self, settings: &Settings, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let status = self.updater.read(cx).status().clone();
        let error = match &status {
            Status::CheckFailed(error) => Some(error.clone()),
            _ => None,
        };
        let found = status.update().is_some();
        let check = row("check-updates")
            .on_click(cx.listener(move |page, _, _, cx| match found {
                true => cx.emit(super::SettingsEvent::ShowUpdate),
                false => page.updater.update(cx, Updater::check),
            }))
            .child(
                named(tr!("check-for-updates"), None).when_some(error, |named, error| {
                    named.child(div().text_sm().text_color(rgb(theme::DANGER)).child(error))
                }),
            )
            .when_some(status.label(), |row, label| row.child(value(label)))
            .when(found, |row| {
                row.child(glyph(icon!("chevron-right"), theme::MUTED).size(size::ROW_ICON))
            })
            .into_any_element();
        vec![
            heading(tr!("updates")),
            self.toggle(
                Toggle {
                    id: "updates-automatic",
                    name: tr!("check-automatically"),
                    note: Some(tr!("check-automatically-about")),
                    on: settings.updates.automatic,
                    change: |settings| settings.updates.automatic ^= true,
                },
                cx,
            ),
            check,
        ]
    }

    fn subtitles(&mut self, settings: &Settings, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let subtitles = &settings.subtitles;
        let user = self.state.read(cx).data().opensubtitles_user.clone();
        let account = row("account")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(super::SettingsEvent::SignIn)))
            .child(named(tr!("account"), Some(tr!("online-limits"))))
            .child(match user {
                Some(user) => value(user.into()),
                None => value(tr!("not-signed-in").into()).text_color(rgb(theme::MUTED)),
            })
            .into_any_element();
        vec![
            heading(tr!("tracks")),
            self.toggle(
                Toggle {
                    id: "subtitles-enabled",
                    name: tr!("show-subtitles"),
                    note: Some(tr!("show-subtitles-about")),
                    on: subtitles.enabled,
                    change: |settings| settings.subtitles.enabled ^= true,
                },
                cx,
            ),
            self.toggle(
                Toggle {
                    id: "subtitle-files",
                    name: tr!("load-subtitle-files"),
                    note: Some(tr!("load-subtitle-files-about")),
                    on: subtitles.load_files,
                    change: |settings| settings.subtitles.load_files ^= true,
                },
                cx,
            ),
            self.link(Choice::SubtitleLanguage, settings, None, cx),
            heading(tr!("appearance")),
            self.link(Choice::Font, settings, None, cx),
            self.link(Choice::Size, settings, None, cx),
            self.link(Choice::TextColor, settings, Some(subtitles.color.0), cx),
            self.link(
                Choice::OutlineColor,
                settings,
                Some(subtitles.outline_color.0),
                cx,
            ),
            self.link(Choice::Outline, settings, None, cx),
            self.step(
                "subtitle-background",
                tr!("background-opacity"),
                None,
                format!("{} %", subtitles.background).into(),
                |settings, sign| {
                    let opacity = i32::from(settings.subtitles.background) + sign * OPACITY_STEP;
                    settings.subtitles.background = opacity.clamp(0, 100) as u8;
                },
                cx,
            ),
            self.step(
                "subtitle-offset",
                tr!("vertical-offset"),
                Some(tr!("vertical-offset-about")),
                format!("{} px", subtitles.offset).into(),
                |settings, sign| settings.subtitles.offset += sign * OFFSET_STEP,
                cx,
            ),
            heading("OpenSubtitles"),
            self.link(Choice::SearchLanguages, settings, None, cx),
            account,
        ]
    }

    fn library(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let folders: Vec<PathBuf> = (self.state.read(cx).data().folders.iter())
            .map(Path::to_owned)
            .collect();
        let mut rows = vec![heading(tr!("folders"))];
        if folders.is_empty() {
            rows.push(
                div()
                    .px_4()
                    .py_3()
                    .text_color(rgb(theme::MUTED))
                    .child(tr!("no-folder"))
                    .into_any_element(),
            );
        }
        rows.extend(
            folders
                .into_iter()
                .enumerate()
                .map(|(index, folder)| self.folder(index, folder, cx)),
        );
        let removed = self.state.read(cx).data().folders.removed_defaults();
        if !removed.is_empty() {
            rows.push(heading(tr!("removed")));
        }
        rows.extend(removed.into_iter().enumerate().map(|(index, folder)| {
            let add = push_button(("add-default", index), tr!("add")).on_click(cx.listener({
                let folder = folder.clone();
                move |page, _, _, cx| {
                    let folder = folder.clone();
                    ui::store::update(&page.state, cx, move |state| {
                        state.folders.add(folder.clone())
                    });
                }
            }));
            folder_row(("default", index), &folder)
                .child(add)
                .into_any_element()
        }));
        let add = push_button("add-folder", tr!("add-a-folder-button"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(super::SettingsEvent::AddFolder)));
        rows.push(div().h_4().into_any_element());
        rows.push(
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .min_h(size::ROW)
                .child(named(tr!("add-a-folder"), Some(tr!("add-a-folder-about"))))
                .child(add)
                .into_any_element(),
        );
        rows
    }

    // The kinds of lines.

    fn toggle(&self, toggle: Toggle, cx: &mut Context<Self>) -> AnyElement {
        let Toggle {
            id,
            name,
            note,
            on,
            change,
        } = toggle;
        row(id)
            .on_click(cx.listener(move |page, _, _, cx| page.change(cx, change)))
            .child(named(name, note))
            .child(div().id((id, 1usize)).child(ui::controls::switch(on)))
            .into_any_element()
    }

    /// Opens the page of `choice`. `swatch` shows the current colour.
    fn link(
        &self,
        choice: Choice,
        settings: &Settings,
        swatch: Option<u32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        row(SharedString::from(choice.title()))
            .on_click(cx.listener(move |page, _, _, cx| page.open(Page::Choice(choice), cx)))
            .child(named(choice.title(), choice.note()))
            .child(value(choice.value(settings)))
            .when_some(swatch, |row, color| row.child(super::swatch(color)))
            .child(glyph(icon!("chevron-right"), theme::MUTED).size(size::ROW_ICON))
            .into_any_element()
    }

    /// A number between − and +. `change` is given -1 or 1.
    fn step(
        &self,
        id: &'static str,
        name: String,
        note: Option<String>,
        shown: SharedString,
        change: fn(&mut Settings, i32),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        row(id)
            .child(named(name, note))
            .child(stepper(id, shown, true, cx, move |page, sign, _, cx| {
                page.change(cx, move |settings| change(settings, sign as i32));
            }))
            .into_any_element()
    }

    /// A button on the right that asks for a second tap before erasing, after what
    /// it erases and its note if `label` is given.
    fn erase_button(
        &self,
        what: Reset,
        label: Option<(String, String)>,
        button: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let confirming = self
            .confirming
            .as_ref()
            .is_some_and(|(asked, _)| *asked == what);
        let button = match confirming {
            true => tr!("tap-to-confirm"),
            false => button,
        };
        let id: SharedString = match what {
            Reset::All => "reset-all".into(),
            Reset::Section(section) => format!("reset-{}", section.name()).into(),
        };
        let button = push_button(id, button)
            .when(confirming, |button| button.text_color(rgb(theme::DANGER)))
            .on_click(cx.listener(move |page, _, _, cx| page.erase(what, cx)));
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap_3()
            .px_4()
            .min_h(size::ROW)
            .when_some(label, |row, (name, note)| {
                row.child(named(name, Some(note)))
            })
            .child(button)
            .into_any_element()
    }

    fn folder(&self, index: usize, folder: PathBuf, cx: &mut Context<Self>) -> AnyElement {
        folder_row(("folder", index), &folder)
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
                        let folder = folder.clone();
                        ui::store::update(&page.state, cx, move |state| {
                            state.folders.remove(&folder)
                        });
                    }))
                    .child(glyph(icon!("remove"), theme::MUTED).size(size::ROW_ICON)),
            )
            .into_any_element()
    }
}

/// A folder, with its name and its path, before what is done to it.
fn folder_row(id: impl Into<gpui::ElementId>, folder: &Path) -> gpui::Stateful<gpui::Div> {
    let path: SharedString = folder.display().to_string().into();
    row(id)
        .child(glyph(icon!("folder"), theme::MUTED).size(size::ROW_ICON))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(ui::library::name(folder))
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .text_color(rgb(theme::MUTED))
                        .child(path),
                ),
        )
}

/// A button drawn as on the desktop, with a border, and larger for a finger.
fn push_button(id: impl Into<gpui::ElementId>, name: String) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(44.0))
        .px_4()
        .flex()
        .items_center()
        .rounded(px(8.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_200))
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .child(name)
}

/// The name of a setting, with what it does not say below.
fn named(name: String, note: Option<String>) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .py_2()
        .flex()
        .flex_col()
        .child(name)
        .when_some(note, |named, note| {
            named.child(div().text_sm().text_color(rgb(theme::MUTED)).child(note))
        })
}

/// The current value of a setting, on the right.
fn value(value: SharedString) -> gpui::Div {
    div()
        .flex_none()
        .max_w(px(160.0))
        .truncate()
        .text_color(rgb(theme::MUTED))
        .child(value)
}
