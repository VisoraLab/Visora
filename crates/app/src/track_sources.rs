//! Where the tracks of the panel come from, beyond the media: subtitle files,
//! beside it or chosen by the user, and those found on OpenSubtitles. Kept by the
//! players of the desktop and of Android, which own the [`Player`]: the entity
//! reads, searches and downloads, and tells them what to do with it.

use std::path::{Path, PathBuf};

use engine::Player;
use engine::subtitles::{self as engine_subtitles, SubtitleFile, TrackId};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, Pixels, Point, ScrollAnchor, SharedString,
    Task, Window,
};
use log::warn;
use opensubtitles::FileId;

use crate::menu::Item;
use crate::online_subtitles::{self, Answer, Online, Request, RequestField};
use crate::options::Form;
use crate::settings::Settings;
use crate::store::Store;
use crate::tracks::Selection;

/// What the user has to act with, which decides what the panel offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// The desktop: the request can be typed, an account signed in to, and a
    /// right click opens the menu of a file.
    KeyboardAndMouse,
    /// Android, for now: no keyboard, no menu. The guessed request is searched
    /// as is.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only Android has no keyboard yet")
    )]
    Touch,
}

/// Sent to the player that keeps the entity.
pub enum SourcesEvent {
    /// Subtitle files were read: [`TrackSources::take_read`] gives them.
    Read,
    /// The user chose tracks in the panel.
    Select(Selection),
    /// `file` was downloaded to `path`: to be remembered for the media.
    Downloaded { file: FileId, path: PathBuf },
    /// Something the user asked for went wrong.
    Failed(SharedString),
    /// Only with [`Input::KeyboardAndMouse`]: the menu of a track read from a
    /// file, at `at`.
    TrackMenu { track: TrackId, at: Point<Pixels> },
    /// Only with [`Input::KeyboardAndMouse`]: lets the user sign in to
    /// OpenSubtitles, or out.
    SignIn,
    /// Only with [`Input::KeyboardAndMouse`]: lets the user type a value of the
    /// request, in the field of the player.
    Type(RequestField),
    /// Only with [`Input::KeyboardAndMouse`]: opens a menu with its corner there.
    Choose { items: Vec<Item>, at: Point<Pixels> },
}

/// Subtitle files read, to be added as tracks unless they already are (see
/// [`add_files`]).
pub struct Read {
    pub files: Vec<SubtitleFile>,
    /// The path of the one to show, if any.
    pub show: Option<PathBuf>,
}

pub struct TrackSources {
    settings: Entity<Store<Settings>>,
    input: Input,
    /// Where the panel shows the search on the internet.
    anchor: ScrollAnchor,
    /// The file being played.
    media: Option<PathBuf>,
    /// The search on the internet. `None` without a media.
    online: Option<Online>,
    /// How many times the files were looked for again, to show it.
    refreshes: usize,
    /// How many more subtitles can be downloaded today, once it is known.
    downloads_left: Option<u32>,
    /// Subtitle files being read for the current media.
    reading: Vec<Task<()>>,
    /// Those read, until the player takes them.
    read: Vec<Read>,
}

impl TrackSources {
    pub fn new(settings: Entity<Store<Settings>>, input: Input, anchor: ScrollAnchor) -> Self {
        Self {
            settings,
            input,
            anchor,
            media: None,
            online: None,
            refreshes: 0,
            downloads_left: None,
            reading: Vec::new(),
            read: Vec::new(),
        }
    }

    pub fn input(&self) -> Input {
        self.input
    }

    pub fn anchor(&self) -> &ScrollAnchor {
        &self.anchor
    }

    pub fn online(&self) -> Option<&Online> {
        self.online.as_ref()
    }

    pub fn refreshes(&self) -> usize {
        self.refreshes
    }

    pub fn downloads_left(&self) -> Option<u32> {
        self.downloads_left
    }

    /// The search languages, a setting.
    pub fn settings<'a>(&self, cx: &'a App) -> &'a Settings {
        self.settings.read(cx).data()
    }

    /// Forgets what was meant for the previous media, whose files would
    /// otherwise be added to the next one. `None` once closed.
    pub fn media_changed(&mut self, media: Option<&Path>, cx: &mut Context<Self>) {
        self.media = media.map(Path::to_owned);
        self.online = media.map(|media| Online::new(Request::guess(media)));
        self.reading.clear();
        self.read.clear();
        cx.notify();
    }

    /// Reads these subtitle files in the background. `show` is that of them to
    /// show once read.
    pub fn read(&mut self, paths: Vec<PathBuf>, show: Option<PathBuf>, cx: &mut Context<Self>) {
        let files = cx.background_spawn(async move {
            (paths.into_iter())
                .filter_map(|path| {
                    SubtitleFile::open(&path)
                        .inspect_err(|e| warn!("ignoring subtitles: {e}"))
                        .ok()
                })
                .collect::<Vec<_>>()
        });
        self.reading.push(cx.spawn(async move |sources, cx| {
            let files = files.await;
            let _ = sources.update(cx, |sources, cx| sources.done(Read { files, show }, cx));
        }));
    }

    /// Reads a subtitle file and shows it, or tells why it cannot be read.
    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let path = crate::library::absolute(&path); // to find it again next time
        let file = cx.background_spawn(async move { SubtitleFile::open(path) });
        self.reading.push(cx.spawn(async move |sources, cx| {
            let result = file.await;
            let _ = sources.update(cx, |sources, cx| match result {
                Ok(file) => {
                    let show = Some(file.path().to_owned());
                    let files = vec![file];
                    sources.done(Read { files, show }, cx);
                }
                Err(e) => cx.emit(SourcesEvent::Failed(e.to_string().into())),
            });
        }));
    }

    /// Lets the user choose a subtitle file, then shows it.
    pub fn ask_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(not(target_os = "android"))]
        let choice = crate::dialog::ask(crate::dialog::Wanted::File, cx);
        #[cfg(target_os = "android")]
        let choice = crate::mobile::java::pick_subtitles();
        cx.spawn_in(window, async move |sources, cx| {
            #[cfg(not(target_os = "android"))]
            let choice = choice.await;
            #[cfg(target_os = "android")]
            let choice = match choice {
                Ok(answer) => Ok(answer.recv().await.ok().flatten()),
                Err(e) => Err(SharedString::from(format!("{e:#}"))),
            };
            let _ = sources.update(cx, |sources, cx| match choice {
                Ok(Some(path)) => sources.open(path, cx),
                Ok(None) => {}
                Err(message) => cx.emit(SourcesEvent::Failed(message)),
            });
        })
        .detach();
    }

    /// Looks again for the subtitle files that go with the media, and reads
    /// those that are not `known` yet.
    pub fn refresh(&mut self, known: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(media) = self.media.clone() else {
            return;
        };
        let found = cx.background_spawn(async move {
            let found = engine_subtitles::beside(&media);
            (found.into_iter())
                .filter(|path| !known.contains(path))
                .collect::<Vec<_>>()
        });
        self.reading.push(cx.spawn(async move |sources, cx| {
            let found = found.await;
            let _ = sources.update(cx, |sources, cx| {
                sources.refreshes += 1;
                sources.read(found, None, cx);
                cx.notify();
            });
        }));
    }

    /// Looks for subtitles of the media on the internet, as the request says.
    /// The answer is shown below the tracks.
    pub fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let languages = (self.settings(cx).subtitles.search_languages).clone();
        let (Some(online), Some(media)) = (&mut self.online, self.media.clone()) else {
            return;
        };
        let request = online.request.clone();
        let found = cx.background_spawn(async move {
            let found = online_subtitles::search(&media, &request, &languages);
            // Free, unlike a download: shown below the results.
            let left = online_subtitles::account::remaining()
                .inspect_err(|e| warn!("{e}"))
                .ok()
                .flatten();
            (found, left)
        });
        online.answer = Some(Answer::Pending);
        online.failure = None;
        online.searching = Some(cx.spawn_in(window, async move |sources, cx| {
            let (result, left) = found.await;
            let _ = sources.update_in(cx, |sources, window, cx| {
                sources.anchor.scroll_to(window, cx);
                sources.downloads_left = left.or(sources.downloads_left);
                if let Some(online) = &mut sources.online {
                    online.answer = Some(match result {
                        Ok(found) => Answer::Found(found.into()),
                        Err(message) => Answer::Failed(message),
                    });
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Downloads subtitles found on the internet, then shows them. `known` is
    /// where they were written before, if they were: they are not downloaded
    /// again while they are there.
    pub fn download(
        &mut self,
        file: FileId,
        language: Option<String>,
        known: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let (Some(online), Some(media)) = (&mut self.online, self.media.clone()) else {
            return;
        };
        if online.downloading.is_some() {
            return;
        }
        let downloaded = cx.background_spawn(async move {
            let (path, left) =
                online_subtitles::download(file, language.as_deref(), &media, known)?;
            let read = SubtitleFile::open(&path).map_err(|e| e.to_string())?;
            Ok::<_, SharedString>((read, left))
        });
        online.downloading = Some(file);
        online.failure = None;
        online.download = Some(cx.spawn(async move |sources, cx| {
            let result = downloaded.await;
            let _ = sources.update(cx, |sources, cx| {
                let Some(online) = &mut sources.online else {
                    return;
                };
                online.downloading = None;
                match result {
                    Ok((read, left)) => {
                        sources.downloads_left = left.or(sources.downloads_left);
                        let path = read.path().to_owned();
                        cx.emit(SourcesEvent::Downloaded {
                            file,
                            path: path.clone(),
                        });
                        let files = vec![read];
                        sources.done(
                            Read {
                                files,
                                show: Some(path),
                            },
                            cx,
                        );
                    }
                    Err(message) => online.failure = Some(message),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The files read since the last call.
    pub fn take_read(&mut self) -> Vec<Read> {
        std::mem::take(&mut self.read)
    }

    fn done(&mut self, read: Read, cx: &mut Context<Self>) {
        self.read.push(read);
        cx.emit(SourcesEvent::Read);
    }

    /// Shows the request to be changed, and scrolls to it, or hides it.
    pub fn toggle_request_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change_request(cx, |online| online.edits = !online.edits);
        if self.online.as_ref().is_some_and(|online| online.edits) {
            self.anchor.scroll_to(window, cx);
        }
    }

    /// Asks for subtitles made for this very file too, or not.
    pub fn toggle_search_by_hash(&mut self, cx: &mut Context<Self>) {
        self.change_request(cx, |online| {
            online.request.by_hash = !online.request.by_hash
        });
    }

    /// Takes what the user typed for a value of the request.
    pub fn set_request(&mut self, field: RequestField, text: &str, cx: &mut Context<Self>) {
        self.change_request(cx, |online| online.request.set(field, text));
    }

    fn change_request(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Online)) {
        if let Some(online) = &mut self.online {
            change(online);
            cx.notify();
        }
    }
}

impl EventEmitter<SourcesEvent> for TrackSources {}

/// The values of the request are typed in the field of the player, and the
/// menus are its own.
impl Form for TrackSources {
    type Typed = RequestField;

    fn type_value(&mut self, field: RequestField, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(SourcesEvent::Type(field));
    }

    fn choose(&mut self, items: Vec<Item>, at: Point<Pixels>, cx: &mut Context<Self>) {
        cx.emit(SourcesEvent::Choose { items, at });
    }
}

/// Adds the files read to `player`, but those it already has, and returns the
/// track of `show`, among them.
pub fn add_files(
    player: &mut Player,
    files: Vec<SubtitleFile>,
    show: Option<&Path>,
) -> Option<TrackId> {
    let mut shown = None;
    for file in files {
        let is_shown = show == Some(file.path());
        // It may have been read twice meanwhile.
        let track = match file_track(player, file.path()) {
            Some(track) => track,
            None => player.add_subtitles(file),
        };
        if is_shown {
            shown = Some(track);
        }
    }
    shown
}

/// The track of the subtitles of this file, if it is one.
pub fn file_track(player: &Player, path: &Path) -> Option<TrackId> {
    let mut tracks = player.subtitle_tracks();
    let track = tracks.find(|track| match &track.origin {
        engine_subtitles::Origin::File(file) => file == path,
        engine_subtitles::Origin::Embedded(_) => false,
    });
    track.map(|track| track.id)
}
