//! What each page holds.

use common::paths;
use common::settings::{
    Arrangement, AwakeUnread, Color, FontSize, Outline, PictureSettings, Repeat, Settings,
    Speakers, SubtitleChange, Visualizer, Wheel,
};
use common::variant::{VARIANT, Variant};
use gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, div, px, rgb,
};
use ui::command::Command;
use ui::controls;
use ui::controls::Reachable as _;
use ui::equalizer::Preset;
use ui::fonts::DEFAULT_FONT;
use ui::menu::{Item, Shortcut};
use ui::online_subtitles::account;
use ui::options::{self, Typing};
use ui::page::Page;
use ui::speed::{SPEEDS, speed_name};
use ui::update::{Status, Updater};

use super::graph::graph;
use super::quantity::Quantity;
use super::{Erase, Preferences, PreferencesEvent, Slider, Typed};
use crate::audio_options::audio_language;
use crate::library::Folders;
use crate::subtitle_options::{SubtitleField, SubtitleSlider, colors, fonts, place_of};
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

    fn general(&mut self) -> Vec<(&'static str, Vec<Line>)> {
        let file = paths::settings().join("settings.json");
        let updates = (self.updates().into_iter()).map(|lines| ("Updates", lines));
        let groups = vec![
            (
                "Diagnostics",
                vec![
                    self.switch("Show Statistics", |s| &mut s.playback.statistics)
                        .note("Writes what the player is doing over the video"),
                ],
            ),
            (
                "Files",
                vec![
                    Line::beside(
                        "Configuration File",
                        self.runs("Show in Folder", Command::Reveal(file)),
                    ),
                    Line::beside("Reset All Settings", self.erases("Reset", Erase::Settings))
                        .note("The library, the queue and the bookmarks stay as they are"),
                ],
            ),
        ];
        (updates.chain(self.default_player()))
            .chain(groups)
            .collect()
    }

    /// A button to the page of Windows where the user makes Visora the default
    /// player, which no app can do by itself.
    fn default_player(&mut self) -> Option<(&'static str, Vec<Line>)> {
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
        let button = push_button("Choose in Windows…")
            .reachable()
            .on_click(move |_, _, cx| cx.open_url(url));
        let line = Line::beside("Default Player", button)
            .note("Opens the settings of Windows, for each type of file");
        Some(("Files Opened with Visora", vec![line]))
    }

    /// Whether to look for a newer build each day, and a button to look now, which shows
    /// what was found. `None` if this build does not update itself.
    fn updates(&mut self) -> Option<Vec<Line>> {
        let status = self.update.clone()?;
        let found = status.update().is_some();
        let button = push_button(if found { "See What's New" } else { "Check Now" })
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
        let mut check = Line::beside("Check for Updates", control);
        if let Status::CheckFailed(error) = &status {
            check = check.note(error.clone());
        }
        Some(vec![
            self.switch("Check Automatically", |s| &mut s.updates.automatic)
                .note("Once a day, in the releases on GitHub"),
            check,
        ])
    }

    fn interface(&mut self) -> Vec<(&'static str, Vec<Line>)> {
        vec![
            (
                "Window",
                vec![
                    self.switch("Remember Size and Position", |s| {
                        &mut s.window.remember_bounds
                    }),
                    self.switch("Start Videos in Full Screen", |s| &mut s.window.fullscreen),
                ],
            ),
            (
                "Motion",
                vec![
                    self.switch("Animations", |s| &mut s.window.animations)
                        .note("Menus, panels and pages move and fade"),
                ],
            ),
            (
                "Playback Controls",
                vec![
                    self.quantity("Hide After", Quantity::HideAfter)
                        .note("The mouse, and the bar in full screen, without a move"),
                ],
            ),
        ]
    }

    fn playback(&mut self) -> Vec<(&'static str, Vec<Line>)> {
        let speeds = SPEEDS.map(|speed| (speed_name(speed), speed));
        vec![
            (
                "Start",
                vec![
                    self.switch("Continue Where You Left Off", |s| &mut s.history.resume),
                    self.choice("speed", "Speed at Startup", speeds, |s| {
                        &mut s.playback.speed
                    }),
                ],
            ),
            (
                "Order",
                vec![
                    self.switch("Play the Next Media Automatically", |s| {
                        &mut s.playback.play_next
                    }),
                    self.segments(
                        "Repeat",
                        [
                            ("Off", Repeat::Off),
                            ("All", Repeat::All),
                            ("One", Repeat::One),
                        ],
                        |s| &mut s.repeat,
                    ),
                ],
            ),
            (
                "Timeline",
                vec![self.switch("Show Where There Are Subtitles", |s| {
                    &mut s.playback.subtitle_timeline
                })],
            ),
        ]
    }

    fn video(&mut self) -> Vec<(&'static str, Vec<Line>)> {
        let mut colors: Vec<_> = (ColorField::ALL.into_iter())
            .map(|field| self.quantity(field.name(), Quantity::Color(field)))
            .collect();
        let reset = Command::change(|settings| settings.picture = PictureSettings::default());
        colors.push(Line::beside("Reset Colors", self.runs("Reset", reset)));
        vec![
            (
                "Output",
                vec![
                    self.switch("Hardware Decoding", |s| &mut s.video.hardware)
                        .note("Uses the graphics card when it can, from the next media"),
                    self.switch("Keep the Screen On", |s| &mut s.video.keep_screen_on)
                        .note("While a video plays"),
                ],
            ),
            ("Colors", colors),
        ]
    }

    fn audio(&mut self) -> Vec<(&'static str, Vec<Line>)> {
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
            current.map_or("Custom", Preset::name).into(),
            presets,
            self.cx,
        );
        let equalizer = vec![
            self.switch("Enable Equalizer", |s| &mut s.audio.equalizer.enabled),
            Line::beside("Preset", preset.w_full()),
            Line {
                name: "Bands and Preamp".into(),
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
                "Volume",
                vec![
                    self.quantity("Maximum Volume", Quantity::MaxVolume)
                        .note("Above 100 %, the sound is louder than in the media"),
                    self.quantity("Volume Step", Quantity::VolumeStep)
                        .note("For each notch of the mouse wheel"),
                    self.switch("Remember the Volume", |s| &mut s.audio.remember_volume),
                    self.switch("Night Mode", |s| &mut s.audio.night_mode)
                        .note("Loud sounds are quieter, and voices louder"),
                ],
            ),
            ("Equalizer", equalizer),
            (
                "Output",
                vec![self.choice(
                    "stereo",
                    "Stereo Mode",
                    Speakers::ALL.map(|mode| (mode.name().into(), mode)),
                    |s| &mut s.audio.stereo,
                )],
            ),
            (
                "Tracks",
                vec![Line::beside("Preferred Audio Language", language)],
            ),
            (
                "Visualization",
                vec![self.choice(
                    "visualizer",
                    "Audio Visualizer",
                    Visualizer::ALL.map(|kind| (kind.name().into(), kind)),
                    |s| &mut s.playback.visualizer,
                )],
            ),
        ]
    }

    fn subtitles(&mut self) -> Vec<(&'static str, Vec<Line>)> {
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
            (subtitles.font.clone()).map_or(DEFAULT_FONT.into(), SharedString::from),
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
                "Tracks",
                vec![
                    self.switch("Show Subtitles", |s| &mut s.subtitles.enabled)
                        .note("As soon as a media that has some is opened"),
                    self.switch("Load Subtitle Files", |s| &mut s.subtitles.load_files)
                        .note("Those beside the video, with the same name"),
                    Line::beside("Preferred Subtitle Language", language.w_full()),
                ],
            ),
            (
                "Appearance",
                vec![
                    Line::beside("Font", font.w_full()),
                    self.subtitle_slider(
                        "Font Size",
                        SubtitleSlider::Size,
                        place_of(&FontSize::ALL, &subtitles.size),
                        subtitles.size.name().into(),
                    ),
                    self.color(
                        "Text Color",
                        ["text-color", "text-swatch"],
                        SubtitleField::TextColor,
                        subtitles.color,
                        SubtitleChange::Color,
                    ),
                    self.color(
                        "Outline Color",
                        ["outline-color", "outline-swatch"],
                        SubtitleField::OutlineColor,
                        subtitles.outline_color,
                        SubtitleChange::OutlineColor,
                    ),
                    self.subtitle_slider(
                        "Outline Thickness",
                        SubtitleSlider::Outline,
                        place_of(&Outline::ALL, &subtitles.outline),
                        subtitles.outline.name().into(),
                    ),
                    self.subtitle_slider(
                        "Background Opacity",
                        SubtitleSlider::Background,
                        f32::from(subtitles.background) / 100.0,
                        format!("{} %", subtitles.background).into(),
                    ),
                    Line::beside("Vertical Offset", offset)
                        .note("Above their usual place, or below if negative"),
                ],
            ),
            (
                "OpenSubtitles",
                vec![
                    Line::beside("Search Languages", search_languages.w_full())
                        .note("Any language if none is chosen"),
                ]
                .into_iter()
                .chain(self.account())
                .collect(),
            ),
        ]
    }

    fn controls(&mut self) -> Vec<(&'static str, Vec<Line>)> {
        let controls = self.settings.controls;
        let (short, long) = (controls.short_skip, controls.long_skip);
        vec![
            (
                "Mouse",
                vec![
                    self.switch("Click to Play or Pause", |s| &mut s.controls.click_plays),
                    self.switch("Double Click for Full Screen", |s| {
                        &mut s.controls.double_click_fullscreen
                    }),
                    self.segments(
                        "Scroll Wheel",
                        [
                            ("Volume", Wheel::Volume),
                            ("Position", Wheel::Position),
                            ("Nothing", Wheel::Nothing),
                        ],
                        |s| &mut s.controls.wheel,
                    ),
                    self.switch("Reverse Scroll Direction", |s| {
                        &mut s.controls.wheel_reversed
                    }),
                ],
            ),
            (
                "Hold to Play Faster",
                vec![
                    self.switch("Hold Space or Click", |s| &mut s.controls.hold_faster)
                        .note("On the video, as long as it is held"),
                    self.quantity("Speed", Quantity::HoldSpeed),
                ],
            ),
            (
                "Skip Amounts",
                vec![
                    self.quantity("Short Skip", Quantity::ShortSkip)
                        .note("Left and right keys"),
                    self.quantity("Long Skip", Quantity::LongSkip)
                        .note("Up and down keys"),
                ],
            ),
            (
                "Keyboard Shortcuts",
                vec![
                    self.shortcut("Play or Pause", &[Shortcut::Key("Space")]),
                    self.shortcut("Play Faster", &[Shortcut::Key("Hold Space")]),
                    self.shortcut("Stop", &[Shortcut::Key("W")]),
                    self.shortcut("Previous Item", &[Shortcut::Key("P")]),
                    self.shortcut("Next Item", &[Shortcut::Key("N")]),
                    self.shortcut(
                        format!("Back or Forward {short} s"),
                        &[Shortcut::Key("←"), Shortcut::Key("→")],
                    ),
                    self.shortcut(
                        format!("Back or Forward {long} s"),
                        &[Shortcut::Secondary("←"), Shortcut::Secondary("→")],
                    ),
                    self.shortcut("From the Beginning", &[Shortcut::Key("Home")]),
                    self.shortcut("Mute", &[Shortcut::Key("M")]),
                    self.shortcut("Louder", &[Shortcut::Key("↑")]),
                    self.shortcut("Softer", &[Shortcut::Key("↓")]),
                    self.shortcut("Faster", &[Shortcut::Key("]")]),
                    self.shortcut("Slower", &[Shortcut::Key("[")]),
                    self.shortcut("Normal Speed", &[Shortcut::Key("=")]),
                    self.shortcut("Full Screen", &[Shortcut::Key("F")]),
                    self.shortcut("Minimize or Maximize the Player", &[Shortcut::Key("Q")]),
                    self.shortcut("Hide or Show UI", &[Shortcut::Key("H")]),
                    self.shortcut("Library Beside the Video", &[Shortcut::Key("B")]),
                    self.shortcut("Queue", &[Shortcut::Key("L")]),
                    self.shortcut("Audio Tracks", &[Shortcut::Key("A")]),
                    self.shortcut("Subtitle Tracks", &[Shortcut::Key("S")]),
                    self.shortcut("Quick Settings", &[Shortcut::Key(",")]),
                    self.shortcut("Recent", &[Shortcut::Secondary("H")]),
                    self.shortcut("Back in the Library", &[Shortcut::Alt("←")]),
                    self.shortcut("Forward in the Library", &[Shortcut::Alt("→")]),
                    self.shortcut(
                        "Move Through the Library, the Panel or the Settings",
                        &[Shortcut::Key("Tab"), Shortcut::Shift("Tab")],
                    ),
                    self.shortcut("Open or Choose", &[Shortcut::Key("Enter")]),
                    self.shortcut("Open Files", &[Shortcut::Secondary("O")]),
                    self.shortcut("Open Folder", &[Shortcut::SecondaryShift("O")]),
                    self.shortcut("Search", &[Shortcut::Secondary("F")]),
                    self.shortcut("Settings", &[Shortcut::Secondary(",")]),
                    self.shortcut("Share the Library", &[Shortcut::SecondaryShift("S")]),
                    self.shortcut("Undo in the Equalizer", &[Shortcut::Secondary("Z")]),
                    self.shortcut("Redo in the Equalizer", &[Shortcut::SecondaryShift("Z")]),
                    self.shortcut("Quit", &[Shortcut::Secondary("Q")]),
                ],
            ),
        ]
    }

    fn sharing(&mut self) -> Vec<(&'static str, Vec<Line>)> {
        vec![
            (
                "Start",
                vec![
                    self.switch("Share When the App Starts", |s| &mut s.sharing.automatic)
                        .note("With the devices you let in"),
                ],
            ),
            (
                "Window",
                vec![
                    self.switch("Stop Sharing When Quitting", |s| {
                        &mut s.sharing.stop_on_quit
                    })
                    .note("Otherwise, the library stays shared once the app is closed"),
                    self.switch("Icon in the Tray While Sharing", |s| {
                        &mut s.sharing.tray_icon
                    })
                    .note("To open the app again or stop sharing. From the next start of sharing"),
                ],
            ),
            ("Sleep", self.sleep()),
        ]
    }

    /// While a device reads the library, the machine never sleeps.
    fn sleep(&mut self) -> Vec<Line> {
        let choices = AwakeUnread::ALL.map(|awake| (awake.name().into(), awake));
        let mut lines = vec![
            self.choice("awake-unread", "Stay Awake With No Device", choices, |s| {
                &mut s.sharing.awake_unread
            })
            .note("After the last one leaves, or since sharing started. The screen may turn off"),
        ];
        if cfg!(target_os = "linux") {
            lines.push(
                self.switch("Stay Awake With the Lid Closed", |s| {
                    &mut s.sharing.awake_lid_closed
                })
                .note(
                    "While the machine stays awake for the devices. The screen locks and turns off",
                ),
            );
        }
        lines
    }

    fn library(&mut self) -> Vec<(&'static str, Vec<Line>)> {
        let folders: Vec<_> = self.folders.iter().map(ToOwned::to_owned).collect();
        let mut lines: Vec<_> = (folders.into_iter())
            .map(|folder| {
                let name = folder.display().to_string();
                Line::beside(name, self.runs("Remove", Command::RemoveFolder(folder)))
            })
            .collect();
        let removed = self.folders.removed_defaults().into_iter().map(|folder| {
            let name = folder.display().to_string();
            Line::beside(name, self.runs("Add", Command::AddThisFolder(folder)))
                .note("In the library at first, then removed")
        });
        lines.extend(removed.collect::<Vec<_>>());
        lines.push(
            Line::beside("Add a Folder", self.runs("Add…", Command::AddFolder))
                .note("The files themselves are never touched"),
        );
        let arrangements = [("Grid", Arrangement::Grid), ("List", Arrangement::List)];
        vec![
            ("Folders", lines),
            (
                "Folders Display",
                vec![
                    self.segments("In the Whole Window", arrangements, |s| {
                        &mut s.library.folders_full
                    }),
                    self.segments("Beside the Video", arrangements, |s| {
                        &mut s.library.folders_panel
                    }),
                ],
            ),
            (
                "Recent Display",
                vec![
                    self.segments("In the Whole Window", arrangements, |s| {
                        &mut s.library.recent.full
                    }),
                    self.segments("Beside the Video", arrangements, |s| {
                        &mut s.library.recent.panel
                    }),
                ],
            ),
        ]
    }

    // The kinds of lines.

    fn switch(&mut self, name: &'static str, place: fn(&mut Settings) -> &mut bool) -> Line {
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
    fn choice<T: Copy + PartialEq + Send + Sync + 'static, const N: usize>(
        &mut self,
        id: &'static str,
        name: &'static str,
        choices: [(SharedString, T); N],
        place: fn(&mut Settings) -> &mut T,
    ) -> Line {
        let current = *place(&mut self.settings);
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
        name: &'static str,
        choices: [(&'static str, T); N],
        place: fn(&mut Settings) -> &mut T,
    ) -> Line {
        let current = *place(&mut self.settings);
        let choices = choices.map(|(name, value)| (name, value == current, (value, place)));
        let segments = options::segments(choices, self.cx, |view, (value, place), _, cx| {
            view.change(cx, move |settings| *place(settings) = value);
        });
        Line::beside(name, segments.w_full())
    }

    fn quantity(&mut self, name: &'static str, quantity: Quantity) -> Line {
        let look = controls::track_from(quantity.start(), quantity.place(&self.settings));
        let slider = options::slider(Slider::Quantity(quantity), look, self.cx);
        let field = options::typed_field(
            name,
            Typed::Quantity(quantity),
            quantity.text(&self.settings),
            self.typing.as_ref(),
            self.cx,
        );
        Line::beside(name, beside(slider, field))
    }

    fn subtitle_slider(
        &mut self,
        name: &'static str,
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
        name: &'static str,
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
            Some(user) => (div().truncate().child(user.clone()), "Sign Out…"),
            None => (
                div().text_color(rgb(theme::MUTED)).child("Not signed in"),
                "Sign In…",
            ),
        };
        let control = (div().w_full().flex().items_center().gap_2())
            .child(user.flex_1().min_w_0())
            .child(self.runs(button, Command::SignIn));
        vec![Line::beside("Account", control).note(account::LIMITS)]
    }

    fn runs(&mut self, name: &'static str, command: Command) -> Stateful<Div> {
        push_button(name)
            .reachable()
            .on_click((self.cx).listener(move |_, _, _, cx| {
                cx.emit(PreferencesEvent::Run(command.clone()));
            }))
    }

    fn erases(&mut self, name: &'static str, what: Erase) -> Stateful<Div> {
        erase_button(name, what, self.confirming, self.cx)
    }

    fn shortcut(&self, name: impl Into<SharedString>, keys: &[Shortcut]) -> Line {
        let is_mac = self.cx.platform_info().is_mac();
        let keys = keys.iter().map(|key| {
            div()
                .h(px(26.0))
                .min_w(px(26.0))
                .px_2()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .bg(rgb(theme::SURFACE_100))
                .text_color(rgb(theme::MUTED))
                .child(key.label(is_mac))
        });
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
    name: &'static str,
    what: Erase,
    confirming: Option<Erase>,
    cx: &mut Context<Preferences>,
) -> Stateful<Div> {
    let button = if confirming == Some(what) {
        push_button("Click Again to Confirm").text_color(rgb(theme::DANGER))
    } else {
        push_button(name)
    };
    button
        .reachable()
        .on_click(cx.listener(move |view, _, _, cx| view.erase(what, cx)))
}

fn push_button(name: &'static str) -> Stateful<Div> {
    div()
        .id(name)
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
