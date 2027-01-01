//! What the user asks for: the items of the menus, the shortcuts and the
//! buttons, which the shell of the desktop or of the phone carries out.

use std::path::PathBuf;

use common::language::Language;
use common::settings::{Change, Repeat, Settings, SortBy, SubtitleChange};
use engine::subtitles::TrackId;

use crate::framing::FramingChange;
use crate::library::{Address, Place};
use crate::page::Page;
use crate::sleep_timer::SleepTimer;
use crate::tab::Tab;
use crate::text_field::TextAction;
use crate::tracks::Selection;

/// An item of a menu.
#[derive(Debug, Clone)]
pub enum Command {
    /// Edits the text of a field, from its own menu: run by the field.
    Text(TextAction),
    /// Asks for one or more files.
    OpenFiles,
    /// Asks for the folder.
    OpenFolder,
    /// Asks for the folder.
    AddFolder,
    AddThisFolder(PathBuf),
    RemoveFolder(PathBuf),
    Browse(Place),
    Refresh,
    SortBy(SortBy),
    ReverseSort,
    MarkWatched(Vec<Address>),
    /// Forgets that they were played, and where the user stopped.
    Forget(Vec<Address>),
    /// Plays one with its series, or several in that order.
    Play(Vec<Address>),
    /// Plays them after the current media.
    PlayNext(Vec<Address>),
    /// Plays them after the whole queue.
    Enqueue(Vec<Address>),
    /// Takes it out of the queue.
    Dequeue(Address),
    /// Takes everything out of the queue but what plays.
    ClearQueue,
    /// Starts a selection with this folder or media, to select others.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only on android yet")
    )]
    SelectMore(PathBuf),
    /// Shows it in the file manager of the system.
    Reveal(PathBuf),
    TogglePlay,
    /// Closes the media.
    Stop,
    Previous,
    Next,
    Restart,
    /// Goes forward by that many seconds, or back.
    SeekBy(f64),
    Repeat(Repeat),
    ToggleMute,
    /// Changes the audio or the subtitles.
    Select(Selection),
    /// Asks for the file.
    AddSubtitles,
    /// Looks for subtitles in this language on the internet too, or not
    /// anymore.
    ToggleSearchLanguage(Language),
    /// Moves the file of a track to the trash, and takes the track away.
    TrashSubtitles(TrackId),
    /// Shows the popup to sign in to OpenSubtitles, or out.
    SignIn,
    /// `None` to cancel it.
    SleepTimer(Option<SleepTimer>),
    Framing(FramingChange),
    /// Changes any setting.
    Change(Change),
    Subtitles(SubtitleChange),
    /// Writes what the engine is doing over the video, or not anymore.
    ToggleStatistics,
    ToggleFullscreen,
    /// Plays the video in a small window above the others.
    PictureInPicture,
    /// Opens the window to share the library with other devices.
    Sharing,
    /// Shows the popup to add a device whose library to read.
    AddDevice,
    /// Forgets a device whose library was read.
    RemoveDevice(share::EndpointId),
    /// Shows only the video, or everything again.
    ToggleUi,
    /// Shows the library beside the video, or not anymore.
    ToggleLibrary,
    /// Shows the lists beside the video, on their last tab, or not anymore.
    ToggleLists,
    /// Opens the panel over the video on this tab, or closes it.
    TogglePanel(Tab),
    /// Shows all the settings, from the last page or this one.
    Settings(Option<Page>),
    /// Forgets how far each media was played.
    ClearHistory,
    About,
    Quit,
}

impl Command {
    pub fn change(change: impl Fn(&mut Settings) + Send + Sync + 'static) -> Self {
        Self::Change(Change::new(change))
    }
}
