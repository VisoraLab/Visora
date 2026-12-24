//! The library, shown at launch: the folders the user added, and what they hold. A
//! menu in the top right corner adds a folder or opens the settings.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use engine::MediaKind;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, IntoElement, ObjectFit, Render,
    RenderImage, SharedString, Task, Window, div, img, prelude::*, px, relative, rgb,
};
use log::{error, warn};

use crate::controls::glyph;
use crate::icons::icon;
use crate::library::listing::{self, Entry, Kind};
use crate::mobile::java::{self, Picked};
use crate::mobile::size;
use crate::settings::Settings;
use crate::state::State;
use crate::store::{self, Store};

/// What the user asks of the library.
pub enum LibraryEvent {
    /// Plays this media.
    Play(PathBuf),
    OpenSettings,
}

pub struct LibraryView {
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
    /// `None` for the folders of the user.
    folder: Option<PathBuf>,
    /// What `folder` holds, sorted.
    entries: Vec<Entry>,
    reading: Option<Task<()>>,
    /// Why `folder` cannot be read.
    error: Option<SharedString>,
    /// The app may read the media of the shared storage.
    can_read: bool,
    /// The question asked to the user: the permission, or the folder to add.
    asking: Option<Task<()>>,
    menu_open: bool,
    thumbnails: HashMap<PathBuf, Arc<RenderImage>>,
    thumbnailing: Option<Task<()>>,
    /// The bottom of the screen is left to the minimized player.
    mini_below: bool,
}

impl LibraryView {
    pub fn new(
        state: Entity<Store<State>>,
        settings: Entity<Store<Settings>>,
        cx: &mut Context<Self>,
    ) -> Self {
        // The progress of the media.
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            settings,
            folder: None,
            entries: Vec::new(),
            reading: None,
            error: None,
            can_read: java::can_read_media(),
            asking: None,
            menu_open: false,
            thumbnails: HashMap::new(),
            thumbnailing: None,
            mini_below: false,
        }
    }

    pub fn set_mini_below(&mut self, mini_below: bool, cx: &mut Context<Self>) {
        if self.mini_below != mini_below {
            self.mini_below = mini_below;
            cx.notify();
        }
    }

    /// Goes to the parent folder. `false` at the top, where there is none.
    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.menu_open {
            self.menu_open = false;
            cx.notify();
            return true;
        }
        let Some(folder) = &self.folder else {
            return false;
        };
        let added = self.state.read(cx).data().folders.contains(folder);
        let parent = (!added)
            .then(|| folder.parent().map(Path::to_owned))
            .flatten();
        self.go(parent, cx);
        true
    }

    /// Shows what `folder` holds, or the folders of the user.
    fn go(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        for (_, image) in self.thumbnails.drain() {
            cx.drop_image(image, None);
        }
        self.thumbnailing = None;
        self.entries.clear();
        self.error = None;
        self.folder = folder.clone();
        self.reading = folder.map(|folder| {
            let sort = self.settings.read(cx).data().library.sort;
            let reading = cx.background_spawn({
                let folder = folder.clone();
                async move {
                    listing::read(&folder).map(|mut entries| {
                        listing::sort(&mut entries, sort);
                        entries
                    })
                }
            });
            cx.spawn(async move |view, cx| {
                let result = reading.await;
                let _ = view.update(cx, |view, cx| {
                    view.reading = None;
                    match result {
                        Ok(entries) => {
                            view.entries = entries;
                            view.load_thumbnails(cx);
                        }
                        Err(e) => {
                            warn!("cannot read {}: {e}", folder.display());
                            view.error = Some(format!("cannot read this folder: {e}").into());
                        }
                    }
                    cx.notify();
                });
            })
        });
        cx.notify();
    }

    /// Makes the pictures of the media, one at a time.
    fn load_thumbnails(&mut self, cx: &mut Context<Self>) {
        let media: Vec<PathBuf> = (self.entries.iter())
            .filter(|entry| matches!(entry.kind, Kind::Media(_)))
            .map(|entry| entry.path.clone())
            .collect();
        self.thumbnailing = Some(cx.spawn(async move |view, cx| {
            for path in media {
                let image = cx
                    .background_spawn({
                        let path = path.clone();
                        async move { crate::library::thumbnail(&path) }
                    })
                    .await;
                let Some(image) = image else {
                    continue;
                };
                let kept = view.update(cx, |view, cx| {
                    view.thumbnails.insert(path, image);
                    cx.notify();
                });
                if kept.is_err() {
                    break;
                }
            }
        }));
    }

    /// Asks to read the media of the shared storage, and reads the folder again
    /// once allowed.
    fn ask_permission(&mut self, cx: &mut Context<Self>) {
        let answer = match java::request_media_permission() {
            Ok(answer) => answer,
            Err(e) => {
                error!("cannot ask for the permission: {e:#}");
                return;
            }
        };
        self.asking = Some(cx.spawn(async move |view, cx| {
            let Ok(granted) = answer.recv().await else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                view.asking = None;
                view.can_read = granted;
                let folder = view.folder.clone();
                view.go(folder, cx);
            });
        }));
    }

    /// Asks the user for a folder, adds it and shows it.
    pub fn add_folder(&mut self, cx: &mut Context<Self>) {
        self.menu_open = false;
        let answer = match java::pick_folder() {
            Ok(answer) => answer,
            Err(e) => {
                error!("cannot open the folder picker: {e:#}");
                return;
            }
        };
        self.asking = Some(cx.spawn(async move |view, cx| {
            let Ok(answer) = answer.recv().await else {
                return;
            };
            let _ = view.update(cx, |view, cx| {
                view.asking = None;
                match answer {
                    Picked::Folder(folder) => {
                        store::update(&view.state, cx, |state| state.folders.add(folder.clone()));
                        if !view.can_read {
                            view.ask_permission(cx);
                        }
                        view.go(Some(folder), cx);
                    }
                    Picked::Nothing => cx.notify(),
                    Picked::Elsewhere => {
                        view.error =
                            Some("Only a folder of the phone's storage can be added.".into());
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    fn open(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        match entry.kind {
            Kind::Folder => self.go(Some(entry.path.clone()), cx),
            Kind::Media(_) => cx.emit(LibraryEvent::Play(entry.path.clone())),
        }
    }

    /// The folders of the user, or what the current folder holds.
    fn rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.folder.is_none() {
            let folders: Vec<PathBuf> = self
                .state
                .read(cx)
                .data()
                .folders
                .iter()
                .map(Path::to_owned)
                .collect();
            return folders
                .into_iter()
                .enumerate()
                .map(|(index, folder)| {
                    let entry = Entry::folder(&folder);
                    let detail: SharedString = folder.display().to_string().into();
                    self.row(index, entry, Some(detail), cx)
                })
                .collect();
        }
        (self.entries.clone().into_iter().enumerate())
            .map(|(index, entry)| self.row(index, entry, None, cx))
            .collect()
    }

    fn row(
        &self,
        index: usize,
        entry: Entry,
        detail: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let history = &self.state.read(cx).data().history;
        let done = history.get(&entry.path).map(|progress| progress.done());
        let picture = match (self.thumbnails.get(&entry.path), entry.kind) {
            (Some(image), kind) => img(image.clone())
                .size_full()
                .object_fit(match kind {
                    Kind::Media(MediaKind::Audio) => ObjectFit::Contain,
                    Kind::Media(MediaKind::Video) | Kind::Folder => ObjectFit::Cover,
                })
                .into_any_element(),
            (None, Kind::Folder) => glyph(icon!("folder"), theme::BRAND)
                .size(px(32.0))
                .into_any_element(),
            (None, Kind::Media(MediaKind::Video)) => glyph(icon!("video"), theme::MUTED)
                .size(px(32.0))
                .into_any_element(),
            (None, Kind::Media(MediaKind::Audio)) => glyph(icon!("music"), theme::MUTED)
                .size(px(32.0))
                .into_any_element(),
        };
        let name = entry.name.clone();
        div()
            .id(("entry", index))
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .py_2()
            .active(|style| style.bg(rgb(theme::SURFACE_300)))
            .on_click(cx.listener(move |view, _, _, cx| view.open(&entry, cx)))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(128.0))
                    .h(px(72.0))
                    .rounded(px(6.0))
                    .overflow_hidden()
                    .bg(rgb(theme::SURFACE_200))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(picture)
                    .when_some(done, |picture, done| {
                        picture.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .h(px(3.0))
                                .w(relative(done))
                                .bg(rgb(theme::BRAND)),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().line_clamp(2).child(name))
                    .when_some(detail, |text, detail| {
                        text.child(
                            div()
                                .truncate()
                                .text_sm()
                                .text_color(rgb(theme::MUTED))
                                .child(detail),
                        )
                    }),
            )
            .into_any_element()
    }

    fn menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: &'static str, icon: &'static [u8], name: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .min_h(size::TOUCH)
                .active(|style| style.bg(rgb(theme::SURFACE_300)))
                .child(glyph(icon, theme::MUTED).size(size::ROW_ICON))
                .child(name)
        };
        div()
            .id("library-menu")
            .occlude()
            .absolute()
            .top(size::BAR)
            .right(px(8.0))
            .w(px(264.0))
            .py_1()
            .rounded(px(12.0))
            .bg(rgb(theme::SURFACE_200))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .child(
                item("add-folder", icon!("new-folder"), "Add a folder")
                    .on_click(cx.listener(|view, _, _, cx| view.add_folder(cx))),
            )
            .child(
                item("open-settings", icon!("settings"), "Settings").on_click(cx.listener(
                    |view, _, _, cx| {
                        view.menu_open = false;
                        cx.emit(LibraryEvent::OpenSettings);
                        cx.notify();
                    },
                )),
            )
    }
}

impl EventEmitter<LibraryEvent> for LibraryView {}

impl Render for LibraryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let safe = window.insets().safe_area;
        let title: SharedString = match &self.folder {
            Some(folder) => crate::library::name(folder),
            None => "Library".into(),
        };
        let rows = self.rows(cx);
        let empty = rows.is_empty() && self.reading.is_none();
        let at_top = self.folder.is_none();
        let header = div()
            .flex()
            .items_center()
            .gap_1()
            .h(size::BAR)
            .px_1()
            .when(!at_top, |header| {
                header.child(icon_button("up", icon!("arrow-left"), cx, |view, cx| {
                    view.back(cx);
                }))
            })
            .when(at_top, |header| header.child(div().w(px(16.0))))
            .child(div().flex_1().truncate().text_xl().child(title.clone()))
            .child(icon_button(
                "library-more",
                icon!("more"),
                cx,
                |view, cx| {
                    view.menu_open = !view.menu_open;
                    cx.notify();
                },
            ));
        let note = |text: SharedString, color: u32| {
            div()
                .px_6()
                .py_8()
                .text_center()
                .text_color(rgb(color))
                .child(text)
        };
        div()
            .id("library")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .pt(safe.top)
            .pl(safe.left)
            .pr(safe.right)
            .when(!self.mini_below, |library| library.pb(safe.bottom))
            .bg(rgb(theme::SURFACE_100))
            .text_color(rgb(theme::INK))
            .child(header)
            .when(!self.can_read, |library| {
                library.child(
                    div()
                        .mx_4()
                        .my_2()
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .rounded(px(12.0))
                        .bg(rgb(theme::SURFACE_200))
                        .child("Visora needs to read your videos and music to show the folders.")
                        .child(
                            div()
                                .id("allow")
                                .self_start()
                                .px_5()
                                .py_3()
                                .rounded_full()
                                .bg(rgb(theme::BRAND))
                                .text_color(rgb(theme::ON_BRAND))
                                .active(|style| style.bg(rgb(theme::BRAND_STRONG)))
                                .on_click(cx.listener(|view, _, _, cx| view.ask_permission(cx)))
                                .child("Allow access"),
                        ),
                )
            })
            .when_some(self.error.clone(), |library, error| {
                library.child(note(error, theme::DANGER))
            })
            .when(empty && self.error.is_none(), |library| {
                library.child(note(
                    match at_top {
                        true => "Add a folder with the menu in the top right corner.".into(),
                        false => "Nothing to play here.".into(),
                    },
                    theme::MUTED,
                ))
            })
            .child(
                div()
                    .id(SharedString::from(format!("entries-{title}")))
                    .flex_1()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .when(self.menu_open, |library| {
                library
                    .child(
                        // A tap beside the menu closes it.
                        div()
                            .id("menu-shade")
                            .occlude()
                            .absolute()
                            .inset_0()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.menu_open = false;
                                cx.notify();
                            })),
                    )
                    .child(self.menu(cx))
            })
    }
}

fn icon_button(
    id: &'static str,
    icon: &'static [u8],
    cx: &mut Context<LibraryView>,
    action: impl Fn(&mut LibraryView, &mut Context<LibraryView>) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(size::TOUCH)
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .active(|style| style.bg(rgb(theme::SURFACE_300)))
        .on_click(cx.listener(move |view, _, _, cx| action(view, cx)))
        .child(glyph(icon, theme::INK).size(size::ICON))
}
