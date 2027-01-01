//! Where the tracks of the panel come from, beyond the media: subtitle files,
//! beside it or chosen by the user, and those found on OpenSubtitles. Kept by the
//! players of the desktop and of Android, which own the [`Player`]: the entity
//! reads, searches and downloads, and tells them what to do with it.

use std::path::{Path, PathBuf};

use common::choices::TrackFile;
use common::settings::Settings;
use common::subtitle_files;
use engine::Player;
use engine::subtitles::{SubtitleFile, TrackId};
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, Pixels, Point, ScrollAnchor, SharedString,
    Task, Window, px,
};
use i18n::tr;
use log::warn;
use opensubtitles::{Downloaded, FileId, MovieHash};
use share::{Kept, Peer};

use crate::library::RemotePath;
use crate::online_subtitles::{self, Answer, Online, Request, RequestField};
use crate::store::Store;
use crate::tracks::Selection;

/// The largest subtitle file sent to another device: far more than any real
/// one.
const MAX_SENT: u64 = 8 * 1024 * 1024;

/// What the user has to act with, which decides what the panel offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// The desktop: a right click opens the menu of a file.
    KeyboardAndMouse,
    /// Android: taps only, no right click.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only Android is touched")
    )]
    Touch,
}

impl Input {
    /// The height of a row to choose, `mouse` with a mouse, enough for a finger
    /// otherwise.
    pub fn row(self, mouse: Pixels) -> Pixels {
        match self {
            Self::KeyboardAndMouse => mouse,
            Self::Touch => px(48.0),
        }
    }

    /// The side of a button with only an icon.
    pub fn button(self) -> Pixels {
        match self {
            Self::KeyboardAndMouse => crate::controls::BUTTON,
            Self::Touch => px(40.0),
        }
    }
}

/// The media whose subtitles are looked for.
#[derive(Clone)]
pub enum Media {
    /// A file of this machine, whose subtitles lie beside it.
    Local(PathBuf),
    /// A file of another device, which keeps its subtitles: those read are
    /// only kept in memory here.
    Remote { peer: Peer, path: RemotePath },
    /// A document of another app: nothing can be found or kept beside it, and
    /// the subtitles the user adds only last as long as it is played.
    Document(Document),
}

/// A media that another app of Android gives to open, known by its URI alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// What opens it, for as long as the activity it was given to lives.
    pub uri: String,
    /// What the user calls it, its extension included if the other app told it.
    pub name: String,
}

/// Sent to the player that keeps the entity.
pub enum SourcesEvent {
    /// Subtitle files were read: [`TrackSources::take_read`] gives them.
    Read,
    /// The user chose tracks in the panel.
    Select(Selection),
    /// `file` was downloaded and kept `at`: to be remembered for the media.
    Downloaded { file: FileId, at: TrackFile },
    /// Something the user asked for went wrong.
    Failed(SharedString),
    /// Only with [`Input::KeyboardAndMouse`]: the menu of a track read from a
    /// file, at `at`.
    TrackMenu { track: TrackId, at: Point<Pixels> },
    /// Lets the user sign in to OpenSubtitles, or out.
    SignIn,
    /// Lets the user change the request, in the popup of the shell.
    EditRequest,
}

/// Subtitle files read, to be added as tracks unless they already are (see
/// [`add_files`]).
pub struct Read {
    files: Vec<SubtitleFile>,
    /// The file of the one to show, if any.
    show: Option<TrackFile>,
    merge: Merge,
}

/// What files read do to the tracks of files that the player already has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Merge {
    /// They are added to them.
    Add,
    /// They take their place: the files of the media, looked for again.
    Replace,
}

pub struct TrackSources {
    settings: Entity<Store<Settings>>,
    input: Input,
    /// Where the panel shows the search on the internet.
    anchor: ScrollAnchor,
    /// The media being played.
    media: Option<Media>,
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

impl Media {
    /// Its file as a path, for what only looks at its name: its title, the
    /// language of its subtitle files.
    pub fn named(&self) -> PathBuf {
        match self {
            Self::Local(path) => path.clone(),
            Self::Remote { path, .. } => PathBuf::from(path.name()),
            Self::Document(document) => PathBuf::from(&document.name),
        }
    }

    /// The subtitle files that go with it, read whole: those found with it
    /// if `found`, and `wanted`, wherever it is for a file of this machine.
    /// To be awaited away from the UI thread.
    pub async fn files(self, found: bool, wanted: Option<TrackFile>) -> Vec<SubtitleFile> {
        match self {
            Self::Local(media) => {
                let mut paths = match found {
                    true => subtitle_files::found_with(&media, &subtitle_files::cache()),
                    false => Vec::new(),
                };
                // The user may have found it anywhere.
                let wanted = wanted.as_ref().and_then(TrackFile::path);
                paths.extend(
                    wanted
                        .filter(|file| !paths.iter().any(|p| p == file))
                        .map(Path::to_owned),
                );
                (paths.iter())
                    .filter_map(|path| {
                        SubtitleFile::open(path)
                            .inspect_err(|e| warn!("ignoring subtitles: {e}"))
                            .ok()
                    })
                    .collect()
            }
            Self::Remote { peer, path } => {
                let names = match peer.subtitles(path.root.id, path.path.clone()).await {
                    Ok(names) => names,
                    Err(e) => {
                        warn!("cannot list the subtitles of {}: {e}", path.path);
                        return Vec::new();
                    }
                };
                let wanted = match &wanted {
                    Some(TrackFile::Given(name)) => Some(name.as_str()),
                    Some(TrackFile::Path(_)) | None => None,
                };
                let mut files = Vec::new();
                for name in names {
                    if found || wanted == Some(name.as_str()) {
                        files.extend(read_given(&peer, &path, name).await);
                    }
                }
                files
            }
            Self::Document(_) => Vec::new(),
        }
    }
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
    pub fn media_changed(&mut self, media: Option<Media>, cx: &mut Context<Self>) {
        self.online = media
            .as_ref()
            .map(|media| Online::new(Request::guess(&media.named())));
        self.media = media;
        self.reading.clear();
        self.read.clear();
        cx.notify();
    }

    /// Reads a subtitle file of this machine and shows it, or tells why it
    /// cannot be read. Once read, it is copied where it is found again with
    /// the media, if it can be: beside it, or on the device that shares it.
    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let path = crate::library::absolute(&path); // to find it again next time
        let media = self.media.clone();
        let file = cx.background_spawn(async move {
            match media {
                None | Some(Media::Document(_)) => {
                    SubtitleFile::open(&path).map_err(|e| e.to_string().into())
                }
                Some(Media::Local(media)) => {
                    keep_beside(&path, &media).map_err(|e| e.to_string().into())
                }
                Some(Media::Remote { peer, path: media }) => send(&path, &peer, &media).await,
            }
        });
        self.reading.push(cx.spawn(async move |sources, cx| {
            let result = file.await;
            let _ = sources.update(cx, |sources, cx| match result {
                Ok(file) => {
                    let show = TrackFile::of(file.origin());
                    let (files, merge) = (vec![file], Merge::Add);
                    sources.done(Read { files, show, merge }, cx);
                }
                Err(message) => cx.emit(SourcesEvent::Failed(message)),
            });
        }));
    }

    /// Lets the user choose a subtitle file, then shows it.
    pub fn ask_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(not(target_os = "android"))]
        let choice = crate::dialog::ask(crate::dialog::Wanted::File, cx);
        #[cfg(target_os = "android")]
        let choice = crate::phone::pick_subtitles();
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

    /// Reads again in the background the subtitle files of the media and those
    /// of its tracks, `files`, to take the place of all the files read before
    /// (see [`to_read_again`]).
    pub fn refresh(&mut self, files: Vec<TrackFile>, cx: &mut Context<Self>) {
        let Some(media) = self.media.clone() else {
            return;
        };
        // Nothing to look for, and those the user added must stay.
        if let Media::Document(_) = media {
            return;
        }
        let files = cx.background_spawn(async move {
            match media {
                Media::Local(media) => {
                    let files = files.iter().filter_map(TrackFile::path).map(Path::to_owned);
                    (to_read_again(&media, &subtitle_files::cache(), files.collect()).into_iter())
                        .filter_map(|path| {
                            SubtitleFile::open(&path)
                                .inspect_err(|e| warn!("ignoring subtitles: {e}"))
                                .ok()
                        })
                        .collect::<Vec<_>>()
                }
                // All of them are kept with it.
                media @ (Media::Remote { .. } | Media::Document(_)) => {
                    media.files(true, None).await
                }
            }
        });
        self.reading.push(cx.spawn(async move |sources, cx| {
            let files = files.await;
            let _ = sources.update(cx, |sources, cx| {
                sources.refreshes += 1;
                let (show, merge) = (None, Merge::Replace);
                sources.done(Read { files, show, merge }, cx);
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
            let found = match media {
                Media::Local(media) => {
                    online_subtitles::search(|| MovieHash::of(&media), &request, &languages)
                }
                Media::Remote { peer, path } => {
                    // Reads 128 KiB of it from the device, only if asked.
                    let file = match request.by_hash {
                        true => peer.open(path.root.id, path.path.clone()).await.ok(),
                        false => None,
                    };
                    let hash = || match file {
                        Some(file) => MovieHash::read(file.file.reader()),
                        None => Ok(None),
                    };
                    online_subtitles::search(hash, &request, &languages)
                }
                Media::Document(_) => online_subtitles::search(|| Ok(None), &request, &languages),
            };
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
                        Err(e) => Answer::Failed(online_subtitles::failure(&e)),
                    });
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Downloads subtitles found on the internet, then shows them. `known` is
    /// where they were kept before, if they were: they are not downloaded
    /// again while they are there.
    pub fn download(
        &mut self,
        file: FileId,
        language: Option<String>,
        known: Option<TrackFile>,
        cx: &mut Context<Self>,
    ) {
        let (Some(online), Some(media)) = (&mut self.online, self.media.clone()) else {
            return;
        };
        if online.downloading.is_some() {
            return;
        }
        let downloaded = cx.background_spawn(async move {
            match media {
                Media::Local(media) => {
                    let known = known.as_ref().and_then(TrackFile::path).map(Path::to_owned);
                    let (path, left) =
                        online_subtitles::download(file, language.as_deref(), &media, known)
                            .map_err(|e| online_subtitles::failure(&e))?;
                    let read = SubtitleFile::open(&path).map_err(|e| e.to_string())?;
                    Ok::<_, SharedString>((read, left))
                }
                Media::Remote { peer, path } => {
                    if let Some(TrackFile::Given(name)) = known
                        && let Some(read) = read_given(&peer, &path, name).await
                    {
                        return Ok((read, None));
                    }
                    let downloaded =
                        online_subtitles::fetch(file).map_err(|e| online_subtitles::failure(&e))?;
                    let kept = Kept::Downloaded {
                        name: downloaded.name.clone(),
                        language,
                    };
                    let name = (peer.keep_subtitles(
                        path.root.id,
                        path.path,
                        kept,
                        downloaded.bytes.clone(),
                    ))
                    .await
                    .map_err(|e| {
                        tr!(
                            "cannot-keep-subtitles",
                            device = peer.name().to_string(),
                            error = e.to_string()
                        )
                    })?;
                    let read =
                        SubtitleFile::read(name, &downloaded.bytes).map_err(|e| e.to_string())?;
                    Ok((read, downloaded.remaining))
                }
                Media::Document(document) => {
                    let downloaded =
                        online_subtitles::fetch(file).map_err(|e| online_subtitles::failure(&e))?;
                    let name = given_name(&document, file, language.as_deref(), &downloaded);
                    let read =
                        SubtitleFile::read(name, &downloaded.bytes).map_err(|e| e.to_string())?;
                    Ok((read, downloaded.remaining))
                }
            }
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
                        let show = TrackFile::of(read.origin());
                        if let Some(at) = show.clone() {
                            cx.emit(SourcesEvent::Downloaded { file, at });
                        }
                        let files = vec![read];
                        sources.done(
                            Read {
                                files,
                                show,
                                merge: Merge::Add,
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

/// Adds the files read to `player`, but those it already has, or puts them in
/// the place of all its files. Returns the track of the file to show: `show`,
/// or, in place of the others, the file shown before if it is still there.
pub fn add_files(player: &mut Player, read: Read) -> Option<TrackId> {
    let Read { files, show, merge } = read;
    let show = match merge {
        Merge::Add => show,
        Merge::Replace => {
            let shown = player.subtitle_track();
            let mut before = Vec::new();
            let mut shown_file = None;
            for track in player.subtitle_tracks() {
                if let Some(file) = TrackFile::of(&track.origin) {
                    before.push(track.id);
                    if shown == Some(track.id) {
                        shown_file = Some(file);
                    }
                }
            }
            for track in before {
                player.remove_subtitles(track);
            }
            show.or(shown_file)
        }
    };
    let mut shown = None;
    for file in files {
        let read = TrackFile::of(file.origin());
        let is_shown = read.is_some() && show == read;
        // It may have been read twice meanwhile.
        let track = match read.and_then(|read| file_track(player, &read)) {
            Some(track) => track,
            None => player.add_subtitles(file),
        };
        if is_shown {
            shown = Some(track);
        }
    }
    shown
}

/// The files of the subtitle tracks of `player`, read from files.
pub fn files(player: Option<&Player>) -> Vec<TrackFile> {
    let tracks = player.into_iter().flat_map(Player::subtitle_tracks);
    tracks
        .filter_map(|track| TrackFile::of(&track.origin))
        .collect()
}

/// The track of the subtitles of this file, if it is one.
pub fn file_track(player: &Player, file: &TrackFile) -> Option<TrackId> {
    let mut tracks = player.subtitle_tracks();
    let track = tracks.find(|track| TrackFile::of(&track.origin).as_ref() == Some(file));
    track.map(|track| track.id)
}

/// Reads a subtitle file chosen by the user for a media of this machine, and
/// copies it where it is found again with it. Blocks.
fn keep_beside(path: &Path, media: &Path) -> Result<SubtitleFile, engine::Error> {
    let file = SubtitleFile::open(path)?;
    match subtitle_files::keep_with(path, media, &subtitle_files::cache()) {
        Ok(copy) if copy != path => Ok(SubtitleFile::open(&copy)
            .inspect_err(|e| warn!("cannot read the copy: {e}"))
            .unwrap_or(file)),
        Ok(_) => Ok(file),
        Err(e) => {
            warn!("cannot copy {} beside the media: {e}", path.display());
            Ok(file)
        }
    }
}

/// Reads a subtitle file chosen by the user for a media of another device, and
/// sends it to that device, which keeps it with the media: it is then known by
/// the name it got there. Shown even if it cannot be kept.
async fn send(path: &Path, peer: &Peer, media: &RemotePath) -> Result<SubtitleFile, SharedString> {
    let name = (path.file_name().and_then(|name| name.to_str()))
        .ok_or_else(|| {
            SharedString::from(tr!("cannot-send-file", file = path.display().to_string()))
        })?
        .to_owned();
    let too_big = std::fs::metadata(path).is_ok_and(|data| data.len() > MAX_SENT);
    let bytes = match too_big {
        true => return Err(tr!("subtitles-too-big", file = name).into()),
        false => std::fs::read(path).map_err(|e| {
            tr!(
                "cannot-read-file",
                file = name.clone(),
                error = e.to_string()
            )
        })?,
    };
    let file = SubtitleFile::read(name.clone(), &bytes).map_err(|e| e.to_string())?;
    let kept = Kept::Chosen { name: name.clone() };
    match peer
        .keep_subtitles(media.root.id, media.path.clone(), kept, bytes.clone())
        .await
    {
        Ok(kept) if kept == name => Ok(file),
        Ok(kept) => SubtitleFile::read(kept, &bytes).map_err(|e| e.to_string().into()),
        Err(e) => {
            warn!("cannot keep {name} on {}: {e}", peer.name());
            Ok(file)
        }
    }
}

/// The name of subtitles downloaded for a document, as if they were beside it. With
/// their number, as a track is known by its name alone, which others may share.
fn given_name(
    document: &Document,
    file: FileId,
    language: Option<&str>,
    downloaded: &Downloaded,
) -> String {
    let stem = Path::new(&document.name).file_stem().unwrap_or_default();
    let extension = (downloaded.name.as_deref())
        .and_then(|name| Path::new(name).extension())
        .unwrap_or("srt".as_ref());
    let language = language.map(|code| format!(".{code}")).unwrap_or_default();
    format!(
        "{}.{file}{language}.{}",
        stem.display(),
        extension.display()
    )
}

/// Reads one of the subtitle files that the device of `media` keeps with it.
async fn read_given(peer: &Peer, media: &RemotePath, name: String) -> Option<SubtitleFile> {
    let bytes = (peer
        .read_subtitles(media.root.id, media.path.clone(), name.clone())
        .await)
        .inspect_err(|e| warn!("cannot read {name} from {}: {e}", peer.name()))
        .ok()?;
    SubtitleFile::read(name, &bytes)
        .inspect_err(|e| warn!("ignoring subtitles: {e}"))
        .ok()
}

/// The subtitle files to read again for `media`: those found with it (see
/// [`subtitle_files::found_with`]), then those of its `tracks` that are still
/// there, wherever they are. Blocks.
fn to_read_again(media: &Path, cache: &Path, tracks: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut paths = subtitle_files::found_with(media, cache);
    for path in tracks {
        if !paths.contains(&path) && path.exists() {
            paths.push(path);
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use common::online_subtitles;

    /// A folder with a video, `Film.mkv`, and the path of the video.
    fn film() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let media = dir.path().join("Film.mkv");
        fs::File::create(&media).unwrap();
        (dir, media)
    }

    /// Writes `text` in a file of `dir`, in a folder created if needed.
    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn a_downloaded_file_stays_until_deleted() {
        let (dir, media) = film();
        let downloaded = Downloaded {
            name: Some("English.srt".to_owned()),
            bytes: b"a".to_vec(),
            remaining: None,
        };
        let cache = dir.path().join("cache");
        let path = online_subtitles::save(&downloaded, Some("en"), &media, &cache).unwrap();
        let tracks = vec![path.clone()];
        assert_eq!(
            to_read_again(&media, &dir.path().join("cache"), tracks.clone()),
            tracks
        );
        fs::remove_file(&path).unwrap();
        assert!(to_read_again(&media, &dir.path().join("cache"), tracks).is_empty());
    }

    #[test]
    fn a_file_kept_elsewhere_stays_until_deleted() {
        // Downloaded to the cache before it had a folder for each video.
        let (dir, media) = film();
        let elsewhere = write(dir.path(), "cache/12345/Film.en.srt", "a");
        let tracks = vec![elsewhere.clone()];
        assert_eq!(
            to_read_again(&media, &dir.path().join("cache"), tracks.clone()),
            tracks
        );
        fs::remove_file(&elsewhere).unwrap();
        assert!(to_read_again(&media, &dir.path().join("cache"), tracks).is_empty());
    }

    #[test]
    fn a_file_added_by_hand_stays_until_deleted() {
        let (dir, media) = film();
        let chosen = write(dir.path(), "elsewhere/English.srt", "a");
        let copy = subtitle_files::keep_with(&chosen, &media, &dir.path().join("cache")).unwrap();
        let tracks = vec![copy.clone()];
        assert_eq!(
            to_read_again(&media, &dir.path().join("cache"), tracks.clone()),
            tracks
        );
        fs::remove_file(&copy).unwrap();
        assert!(to_read_again(&media, &dir.path().join("cache"), tracks).is_empty());
    }

    #[test]
    fn a_new_file_beside_the_media_is_read_once() {
        let (dir, media) = film();
        let known = write(dir.path(), "Film.fr.srt", "a");
        let new = write(dir.path(), "Film.en.srt", "b");
        assert_eq!(
            to_read_again(&media, &dir.path().join("cache"), vec![known.clone()]),
            [new, known]
        );
    }
}
