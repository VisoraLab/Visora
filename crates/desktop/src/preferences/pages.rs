//! What each page holds.

use common::paths;
use common::settings::{
    AwakeUnread, Color, FontSize, Outline, PictureSettings, Repeat, Settings, SleepTimer, Speakers,
    SubtitleChange, Visualizer, Wheel,
};
use common::variant::{VARIANT, Variant};
use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};
use i18n::tr;
use ui::command::Command;
use ui::controls;
use ui::controls::Reachable as _;
use ui::equalizer::Preset;
use ui::fonts::default_font;
use ui::menu::{Item, Shortcut};
use ui::names::Named as _;
use ui::options::{self, Typing};
use ui::page::Page;
use ui::speed::speed_slider;
use ui::update::{Status, Updater};

use super::graph::graph;
use super::quantity::Quantity;
use super::{Erase, Preferences, PreferencesEvent, Slider, Typed};
use crate::audio_options::audio_language;
use crate::library::Folders;
use crate::subtitle_options::{SubtitleField, SubtitleSlider, colors, fonts, place_of};
use crate::translation;
use crate::video_options::ColorField;

use ui::online_subtitles;

pub struct Group {
    pub name: SharedString,
    pub lines: Vec<Line>,
}

pub struct Line {
    pub name: SharedString,
    /// What the name does not say.
    pub note: Option<SharedString>,
    pub control: Control,
}

/// What changes a setting.
pub enum Control {
    Switch {
        on: bool,
        place: fn(&mut Settings) -> &mut bool,
    },
    /// On the right of the name.
    Beside(AnyElement),
    /// The same, for the many lines of a list: closer to each other, and the name,
    /// written as a note, takes the room that the control leaves.
    Listed(AnyElement),
    /// Takes the whole line.
    Below(AnyElement),
}

impl Line {
    fn beside(name: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self {
            name: name.into(),
            note: None,
            control: Control::Beside(control.into_any_element()),
        }
    }

    fn listed(name: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self {
            name: name.into(),
            note: None,
            control: Control::Listed(control.into_any_element()),
        }
    }

    fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }
}

/// Makes the lines from the current settings.
pub struct Builder<'a, 'b> {
    pub settings: Settings,
    pub folders: Folders,
    /// Who is signed in to OpenSubtitles.
    pub account: Option<String>,
    /// What is known of a newer build, if this one updates itself.
    pub update: Option<Status>,
    pub confirming: Option<Erase>,
    pub typing: Option<Typing<Typed>>,
    pub cx: &'a mut Context<'b, Preferences>,
}

impl Builder<'_, '_> {
    pub fn groups(&mut self, page: Page) -> Vec<Group> {
        let groups = match page {
            Page::General => self.general(),
            Page::Interface => self.interface(),
            Page::Playback => self.playback(),
            Page::Player => self.player(),
            Page::Video => self.video(),
            Page::Audio => self.audio(),
            Page::Subtitles => self.subtitles(),
            Page::Controls => self.controls(),
            Page::Library => self.library(),
            Page::Sharing => self.sharing(),
        };
        let groups = groups.into_iter().map(|(name, lines)| Group {
            name: name.into(),
            lines,
        });
        groups.collect()
    }

    fn general(&mut self) -> Vec<(String, Vec<Line>)> {
        let file = paths::settings().join("settings.json");
        let updates = (self.updates().into_iter()).map(|lines| (tr!("updates"), lines));
        let timers = SleepTimer::CHOICES.map(|timer| (timer.name(), timer));
        let playback = vec![
            self.choice("sleep-timer", tr!("sleep-timer"), timers, |s| {
                &mut s.sleep_timer
            })
            .note(tr!("sleep-timer-about")),
        ];
        let groups = vec![
            (tr!("playback"), playback),
            (
                tr!("files"),
                vec![
                    Line::beside(
                        tr!("configuration-file"),
                        self.runs(tr!("show-in-folder"), Command::Reveal(file)),
                    ),
                    Line::beside(
                        tr!("reset-all-settings"),
                        self.erases(tr!("reset"), Erase::Settings),
                    )
                    .note(tr!("reset-all-settings-about")),
                ],
            ),
        ];
        (updates.chain(self.default_player()))
            .chain(groups)
            .collect()
    }

    /// A button to the page of Windows where the user makes Visora the default
    /// player, which no app can do by itself.
    fn default_player(&mut self) -> Option<(String, Vec<Line>)> {
        if !cfg!(windows) {
            return None;
        }
        // The name the installer registers: a debug build has none, and gets the
        // page of all the apps.
        let url = match VARIANT {
            Variant::Debug => "ms-settings:defaultapps",
            Variant::Release => "ms-settings:defaultapps?registeredAppUser=Visora",
            Variant::Nightly => "ms-settings:defaultapps?registeredAppUser=Visora%20Nightly",
        };
        let button = push_button(tr!("choose-in-windows"))
            .reachable()
            .on_click(move |_, _, cx| cx.open_url(url));
        let line = Line::beside(tr!("default-player"), button).note(tr!("default-player-about"));
        Some((tr!("default-player-group"), vec![line]))
    }

    /// Whether to look for a newer build each day, and a button to look now, which shows
    /// what was found. `None` if this build does not update itself.
    fn updates(&mut self) -> Option<Vec<Line>> {
        let status = self.update.clone()?;
        let found = status.update().is_some();
        let button = push_button(if found {
            tr!("update-whats-new")
        } else {
            tr!("check-now")
        })
        .reachable()
        .on_click((self.cx).listener(move |view, _, _, cx| match found {
            true => cx.emit(PreferencesEvent::ShowUpdate),
            false => view.updater.update(cx, Updater::check),
        }));
        let label = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_right()
            .text_color(rgb(theme::MUTED))
            .children(status.label());
        let control = (div().w_full().flex().items_center().gap_2())
            .child(label)
            .child(button);
        let mut check = Line::beside(tr!("check-for-updates"), control);
        if let Status::CheckFailed(error) = &status {
            check = check.note(error.clone());
        }
        Some(vec![
            self.switch(tr!("check-automatically"), |s| &mut s.updates.automatic)
                .note(tr!("check-automatically-about")),
            check,
        ])
    }

    fn interface(&mut self) -> Vec<(String, Vec<Line>)> {
        let choices = translation::choices();
        vec![
            (
                tr!("interface-language"),
                vec![
                    self.choice("language", tr!("interface-language-of-app"), choices, |s| {
                        &mut s.window.language
                    }),
                ],
            ),
            (
                tr!("window"),
                vec![
                    self.switch(tr!("remember-window"), |s| &mut s.window.remember_bounds),
                    self.switch(tr!("start-in-fullscreen"), |s| &mut s.window.fullscreen),
                ],
            ),
            (
                tr!("motion"),
                vec![
                    self.switch(tr!("animations"), |s| &mut s.window.animations)
                        .note(tr!("animations-about")),
                ],
            ),
        ]
    }

    fn playback(&mut self) -> Vec<(String, Vec<Line>)> {
        vec![
            (
                tr!("start"),
                vec![self.switch(tr!("resume"), |s| &mut s.history.resume)],
            ),
            (
                tr!("order"),
                vec![
                    self.switch(tr!("play-next-automatically"), |s| {
                        &mut s.playback.play_next
                    }),
                    self.segments(
                        tr!("repeat"),
                        [
                            (tr!("off"), Repeat::Off),
                            (tr!("all"), Repeat::All),
                            (tr!("one"), Repeat::One),
                        ],
                        |s| &mut s.repeat,
                    ),
                ],
            ),
        ]
    }

    fn player(&mut self) -> Vec<(String, Vec<Line>)> {
        vec![
            (
                tr!("mouse"),
                vec![
                    self.switch(tr!("click-to-play"), |s| &mut s.controls.click_plays),
                    self.segments(
                        tr!("scroll-wheel"),
                        [
                            (tr!("volume"), Wheel::Volume),
                            (tr!("position"), Wheel::Position),
                            (tr!("nothing"), Wheel::Nothing),
                        ],
                        |s| &mut s.controls.wheel,
                    ),
                    self.switch(tr!("reverse-scroll"), |s| &mut s.controls.wheel_reversed),
                ],
            ),
            (
                tr!("hold-speed"),
                vec![self.hold_speed().note(tr!("hold-speed-about"))],
            ),
            (
                tr!("skip-amounts"),
                vec![
                    self.quantity(tr!("short-skip"), Quantity::ShortSkip)
                        .note(tr!("short-skip-about")),
                    self.quantity(tr!("long-skip"), Quantity::LongSkip)
                        .note(tr!("long-skip-about")),
                ],
            ),
            (
                tr!("playback-controls"),
                vec![
                    self.quantity(tr!("hide-after"), Quantity::HideAfter)
                        .note(tr!("hide-after-about")),
                ],
            ),
        ]
    }

    fn video(&mut self) -> Vec<(String, Vec<Line>)> {
        let mut colors: Vec<_> = (ColorField::ALL.into_iter())
            .map(|field| self.quantity(field.name(), Quantity::Color(field)))
            .collect();
        let reset = Command::change(|settings| settings.picture = PictureSettings::default());
        colors.push(Line::beside(
            tr!("reset-colors"),
            self.runs(tr!("reset"), reset),
        ));
        vec![
            (
                tr!("output"),
                vec![
                    self.switch(tr!("hardware-decoding"), |s| &mut s.video.hardware)
                        .note(tr!("hardware-decoding-about")),
                ],
            ),
            (tr!("colors"), colors),
        ]
    }

    fn audio(&mut self) -> Vec<(String, Vec<Line>)> {
        let audio = self.settings.audio;
        let current = Preset::of(&audio.equalizer);
        let presets = move |_: &gpui::App| {
            let choice = |preset: Preset| {
                let command =
                    Command::change(move |settings| settings.audio.equalizer = preset.settings());
                Item::new(preset.name(), command)
                    .icon(preset.icon())
                    .checked(current == Some(preset))
            };
            Preset::ALL.map(choice).into()
        };
        let preset = options::dropdown(
            "preset",
            current.map_or_else(|| tr!("custom"), Preset::name).into(),
            presets,
            self.cx,
        );
        let equalizer = vec![
            self.switch(tr!("enable-equalizer"), |s| &mut s.audio.equalizer.enabled),
            Line::beside(tr!("preset"), preset.w_full()),
            Line {
                name: tr!("bands-and-preamp").into(),
                note: None,
                control: Control::Below(
                    graph(&self.settings, self.typing.as_ref(), self.cx).into_any_element(),
                ),
            },
        ];
        let language = options::language(
            "audio-language",
            audio.language,
            options::Unset::Original,
            audio_language,
            self.cx,
        )
        .w_full();
        vec![
            (
                tr!("volume"),
                vec![
                    self.quantity(tr!("maximum-volume"), Quantity::MaxVolume)
                        .note(tr!("maximum-volume-about")),
                    self.quantity(tr!("volume-step"), Quantity::VolumeStep)
                        .note(tr!("volume-step-about")),
                    self.switch(tr!("remember-volume"), |s| &mut s.audio.remember_volume),
                    self.switch(tr!("night-mode"), |s| &mut s.audio.night_mode)
                        .note(tr!("night-mode-about")),
                ],
            ),
            (tr!("equalizer"), equalizer),
            (
                tr!("output"),
                vec![self.choice(
                    "stereo",
                    tr!("stereo-mode"),
                    Speakers::ALL.map(|mode| (mode.name(), mode)),
                    |s| &mut s.audio.stereo,
                )],
            ),
            (
                tr!("tracks"),
                vec![Line::beside(tr!("preferred-audio-language"), language)],
            ),
            (
                tr!("visualization"),
                vec![self.choice(
                    "visualizer",
                    tr!("audio-visualizer"),
                    Visualizer::ALL.map(|kind| (kind.name(), kind)),
                    |s| &mut s.playback.visualizer,
                )],
            ),
        ]
    }

    fn subtitles(&mut self) -> Vec<(String, Vec<Line>)> {
        let subtitles = self.settings.subtitles.clone();
        let language = options::language(
            "subtitle-language",
            subtitles.language,
            options::Unset::System,
            |language| Command::Subtitles(SubtitleChange::Language(language)),
            self.cx,
        );
        let current = subtitles.font.clone();
        let font = options::dropdown(
            "subtitle-font",
            (subtitles.font.clone()).map_or_else(default_font, SharedString::from),
            move |cx| fonts(current.as_ref(), cx),
            self.cx,
        );
        let offset = self.typed_subtitles("subtitle-offset", SubtitleField::Offset);
        let chosen = subtitles.search_languages.clone();
        let search_languages = options::dropdown(
            "search-languages",
            online_subtitles::languages_name(&subtitles.search_languages),
            move |_| online_subtitles::language_items(&chosen),
            self.cx,
        );
        vec![
            (
                tr!("tracks"),
                vec![
                    self.switch(tr!("show-subtitles"), |s| &mut s.subtitles.enabled)
                        .note(tr!("show-subtitles-about")),
                    self.switch(tr!("load-subtitle-files"), |s| &mut s.subtitles.load_files)
                        .note(tr!("load-subtitle-files-about")),
                    Line::beside(tr!("preferred-subtitle-language"), language.w_full()),
                ],
            ),
            (
                tr!("appearance"),
                vec![
                    Line::beside(tr!("font"), font.w_full()),
                    self.subtitle_slider(
                        tr!("font-size"),
                        SubtitleSlider::Size,
                        place_of(&FontSize::ALL, &subtitles.size),
                        subtitles.size.name(),
                    ),
                    self.color(
                        tr!("text-color"),
                        ["text-color", "text-swatch"],
                        SubtitleField::TextColor,
                        subtitles.color,
                        SubtitleChange::Color,
                    ),
                    self.color(
                        tr!("outline-color"),
                        ["outline-color", "outline-swatch"],
                        SubtitleField::OutlineColor,
                        subtitles.outline_color,
                        SubtitleChange::OutlineColor,
                    ),
                    self.subtitle_slider(
                        tr!("outline-thickness"),
                        SubtitleSlider::Outline,
                        place_of(&Outline::ALL, &subtitles.outline),
                        subtitles.outline.name(),
                    ),
                    self.subtitle_slider(
                        tr!("background-opacity"),
                        SubtitleSlider::Background,
                        f32::from(subtitles.background) / 100.0,
                        format!("{} %", subtitles.background).into(),
                    ),
                    Line::beside(tr!("vertical-offset"), offset).note(tr!("vertical-offset-about")),
                ],
            ),
            (
                "OpenSubtitles".to_owned(),
                vec![
                    Line::beside(tr!("search-languages"), search_languages.w_full())
                        .note(tr!("search-languages-about")),
                ]
                .into_iter()
                .chain(self.account())
                .collect(),
            ),
        ]
    }

    fn controls(&mut self) -> Vec<(String, Vec<Line>)> {
        let controls = self.settings.controls;
        let (short, long) = (controls.short_skip, controls.long_skip);
        vec![(
            tr!("shortcuts"),
            vec![
                self.shortcut(tr!("shortcut-play"), &[Shortcut::Key("Space")]),
                self.shortcut(tr!("shortcut-speed"), &[Shortcut::Key("Hold Space")]),
                self.shortcut(tr!("close-media"), &[Shortcut::Key("W")]),
                self.shortcut(tr!("previous-item"), &[Shortcut::Key("P")]),
                self.shortcut(tr!("next-item"), &[Shortcut::Key("N")]),
                self.shortcut(
                    tr!("shortcut-skip", seconds = short),
                    &[Shortcut::Key("←"), Shortcut::Key("→")],
                ),
                self.shortcut(
                    tr!("shortcut-skip", seconds = long),
                    &[Shortcut::Secondary("←"), Shortcut::Secondary("→")],
                ),
                self.shortcut(tr!("from-the-beginning"), &[Shortcut::Key("Home")]),
                self.shortcut(tr!("mute"), &[Shortcut::Key("M")]),
                self.shortcut(tr!("shortcut-louder"), &[Shortcut::Key("↑")]),
                self.shortcut(tr!("shortcut-softer"), &[Shortcut::Key("↓")]),
                self.shortcut(tr!("shortcut-faster"), &[Shortcut::Key("]")]),
                self.shortcut(tr!("shortcut-slower"), &[Shortcut::Key("[")]),
                self.shortcut(tr!("shortcut-normal-speed"), &[Shortcut::Key("=")]),
                self.shortcut(tr!("shortcut-fullscreen"), &[Shortcut::Key("F")]),
                self.shortcut(tr!("shortcut-minimize-player"), &[Shortcut::Key("Q")]),
                self.shortcut(tr!("shortcut-ui"), &[Shortcut::Key("H")]),
                self.shortcut(tr!("shortcut-library"), &[Shortcut::Key("B")]),
                self.shortcut(tr!("queue"), &[Shortcut::Key("L")]),
                self.shortcut(tr!("audio-tracks"), &[Shortcut::Key("A")]),
                self.shortcut(tr!("subtitle-tracks"), &[Shortcut::Key("S")]),
                self.shortcut(tr!("quick-settings"), &[Shortcut::Key(",")]),
                self.shortcut(tr!("recent"), &[Shortcut::Secondary("H")]),
                self.shortcut(tr!("shortcut-library-back"), &[Shortcut::Alt("←")]),
                self.shortcut(tr!("shortcut-library-forward"), &[Shortcut::Alt("→")]),
                self.shortcut(
                    tr!("shortcut-move"),
                    &[Shortcut::Key("Tab"), Shortcut::Shift("Tab")],
                ),
                self.shortcut(tr!("shortcut-choose"), &[Shortcut::Key("Enter")]),
                self.shortcut(tr!("shortcut-open-files"), &[Shortcut::Secondary("O")]),
                self.shortcut(
                    tr!("shortcut-open-folder"),
                    &[Shortcut::SecondaryShift("O")],
                ),
                self.shortcut(tr!("search"), &[Shortcut::Secondary("F")]),
                self.shortcut(tr!("settings"), &[Shortcut::Secondary(",")]),
                self.shortcut(tr!("share-the-library"), &[Shortcut::SecondaryShift("S")]),
                self.shortcut(tr!("quit"), &[Shortcut::Secondary("Q")]),
            ],
        )]
    }

    fn sharing(&mut self) -> Vec<(String, Vec<Line>)> {
        vec![
            (
                tr!("start"),
                vec![
                    self.switch(tr!("share-at-start"), |s| &mut s.sharing.automatic)
                        .note(tr!("share-at-start-about")),
                ],
            ),
            (
                tr!("window"),
                vec![
                    self.switch(tr!("stop-sharing-at-quit"), |s| &mut s.sharing.stop_on_quit)
                        .note(tr!("stop-sharing-at-quit-about")),
                    self.switch(tr!("tray-icon"), |s| &mut s.sharing.tray_icon)
                        .note(tr!("tray-icon-about")),
                ],
            ),
            (tr!("sleep"), self.sleep()),
        ]
    }

    /// While a device reads the library, the machine never sleeps.
    fn sleep(&mut self) -> Vec<Line> {
        let choices = AwakeUnread::ALL.map(|awake| (awake.name(), awake));
        let mut lines = vec![
            self.choice("awake-unread", tr!("stay-awake"), choices, |s| {
                &mut s.sharing.awake_unread
            })
            .note(tr!("stay-awake-about")),
        ];
        if cfg!(target_os = "linux") {
            lines.push(
                self.switch(tr!("stay-awake-lid"), |s| &mut s.sharing.awake_lid_closed)
                    .note(tr!("stay-awake-lid-about")),
            );
        }
        lines
    }

    fn library(&mut self) -> Vec<(String, Vec<Line>)> {
        let folders: Vec<_> = self.folders.iter().map(ToOwned::to_owned).collect();
        let mut lines: Vec<_> = (folders.into_iter())
            .map(|folder| {
                let name = folder.display().to_string();
                Line::listed(
                    name,
                    self.runs(tr!("remove"), Command::RemoveFolder(folder)),
                )
            })
            .collect();
        let removed: Vec<_> = (self.folders.removed_defaults())
            .into_iter()
            .map(|folder| {
                let name = folder.display().to_string();
                Line::listed(name, self.runs(tr!("add"), Command::AddThisFolder(folder)))
            })
            .collect();
        lines.push(
            Line::beside(
                tr!("add-a-folder"),
                self.runs(tr!("add-button"), Command::AddFolder),
            )
            .note(tr!("add-a-folder-about")),
        );
        let mut groups = vec![(tr!("folders"), lines)];
        if !removed.is_empty() {
            groups.push((tr!("removed-folders"), removed));
        }
        groups
    }

    // The kinds of lines.

    fn switch(&mut self, name: String, place: fn(&mut Settings) -> &mut bool) -> Line {
        Line {
            name: name.into(),
            note: None,
            control: Control::Switch {
                on: *place(&mut self.settings),
                place,
            },
        }
    }

    /// A menu of values.
    fn choice<T: Copy + PartialEq + Send + Sync + 'static>(
        &mut self,
        id: &'static str,
        name: String,
        choices: impl IntoIterator<Item = (SharedString, T)>,
        place: fn(&mut Settings) -> &mut T,
    ) -> Line {
        let current = *place(&mut self.settings);
        let choices: Vec<_> = choices.into_iter().collect();
        let shown = (choices.iter())
            .find_map(|(name, value)| (*value == current).then(|| name.clone()))
            .unwrap_or_default();
        let items = move |_: &gpui::App| {
            let choices = choices.iter().map(|(name, value)| {
                let value = *value;
                let command = Command::change(move |settings| *place(settings) = value);
                Item::new(name.clone(), command).checked(value == current)
            });
            choices.collect()
        };
        Line::beside(name, options::dropdown(id, shown, items, self.cx).w_full())
    }

    /// A few values side by side.
    fn segments<T: Copy + PartialEq + Send + Sync + 'static, const N: usize>(
        &mut self,
        name: String,
        choices: [(String, T); N],
        place: fn(&mut Settings) -> &mut T,
    ) -> Line {
        let current = *place(&mut self.settings);
        let choices = choices.map(|(name, value)| (name, value == current, (value, place)));
        let segments = options::segments(choices, self.cx, |view, (value, place), _, cx| {
            view.change(cx, move |settings| *place(settings) = value);
        });
        Line::beside(name, segments.w_full())
    }

    fn quantity(&mut self, name: String, quantity: Quantity) -> Line {
        let look = controls::track_from(quantity.start(), quantity.place(&self.settings));
        let slider = options::slider(Slider::Quantity(quantity), look, self.cx);
        let field = options::typed_field(
            name.clone(),
            Typed::Quantity(quantity),
            quantity.text(&self.settings),
            self.typing.as_ref(),
            self.cx,
        );
        Line::beside(name, beside(slider, field))
    }

    /// With the slider of the speed of the player.
    fn hold_speed(&mut self) -> Line {
        let quantity = Quantity::HoldSpeed;
        let speed = self.settings.controls.hold_speed;
        let slider = speed_slider(Slider::Quantity(quantity), speed, self.cx);
        let field = options::typed_field(
            "hold-speed",
            Typed::Quantity(quantity),
            quantity.text(&self.settings),
            self.typing.as_ref(),
            self.cx,
        );
        // The value beside the slider, and not beside what is written below it.
        Line::beside(
            tr!("speed"),
            beside(slider.pt(px(2.0)), field).items_start(),
        )
    }

    fn subtitle_slider(
        &mut self,
        name: String,
        slider: SubtitleSlider,
        at: f32,
        value: SharedString,
    ) -> Line {
        let slider = options::slider(Slider::Subtitles(slider), controls::track(at), self.cx);
        Line::beside(
            name,
            beside(slider, div().flex_none().w(px(80.0)).child(value)),
        )
    }

    fn typed_subtitles(&mut self, id: &'static str, field: SubtitleField) -> Stateful<Div> {
        options::typed_field(
            id,
            Typed::Subtitles(field),
            field.text(&self.settings.subtitles, Default::default()),
            self.typing.as_ref(),
            self.cx,
        )
    }

    /// `ids` are those of the text and of the sample.
    fn color(
        &mut self,
        name: String,
        ids: [&'static str; 2],
        field: SubtitleField,
        color: Color,
        change: fn(Color) -> SubtitleChange,
    ) -> Line {
        let text = self.typed_subtitles(ids[0], field);
        let swatch = options::swatch(ids[1], color.0, colors(color, change), self.cx);
        Line::beside(name, div().flex().gap_2().child(text).child(swatch))
    }

    /// Who is signed in to OpenSubtitles: the popup signs in or out.
    fn account(&mut self) -> Vec<Line> {
        let (user, button) = match &self.account {
            Some(user) => (div().truncate().child(user.clone()), tr!("sign-out-menu")),
            None => (
                div()
                    .text_color(rgb(theme::MUTED))
                    .child(tr!("not-signed-in")),
                tr!("sign-in-menu"),
            ),
        };
        let control = (div().w_full().flex().items_center().gap_2())
            .child(user.flex_1().min_w_0())
            .child(self.runs(button, Command::SignIn));
        vec![Line::beside(tr!("account"), control).note(tr!("online-limits"))]
    }

    fn runs(&mut self, name: String, command: Command) -> Stateful<Div> {
        push_button(name)
            .reachable()
            .on_click((self.cx).listener(move |_, _, _, cx| {
                cx.emit(PreferencesEvent::Run(command.clone()));
            }))
    }

    fn erases(&mut self, name: String, what: Erase) -> Stateful<Div> {
        erase_button(name, what, self.confirming, self.cx)
    }

    fn shortcut(&self, name: impl Into<SharedString>, keys: &[Shortcut]) -> Line {
        let is_mac = self.cx.platform_info().is_mac();
        let keys = keys
            .iter()
            .map(|key| controls::key_cap(key.label(is_mac)).text_color(rgb(theme::MUTED)));
        Line::beside(name, div().flex().gap_1().children(keys))
    }
}

/// A slider and its value.
fn beside(slider: Div, value: impl IntoElement) -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .child(slider.flex_1().min_w_0())
        .child(value)
}

/// A button that asks for a second click.
pub fn erase_button(
    name: String,
    what: Erase,
    confirming: Option<Erase>,
    cx: &mut Context<Preferences>,
) -> Stateful<Div> {
    let button = if confirming == Some(what) {
        push_button(tr!("click-to-confirm")).text_color(rgb(theme::DANGER))
    } else {
        push_button(name)
    };
    button
        .reachable()
        .on_click(cx.listener(move |view, _, _, cx| view.erase(what, cx)))
}

fn push_button(name: String) -> Stateful<Div> {
    let name = SharedString::from(name);
    div()
        .id(name.clone())
        .h(px(28.0))
        .px_3()
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::SURFACE_100))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_300)))
        .child(name)
}
