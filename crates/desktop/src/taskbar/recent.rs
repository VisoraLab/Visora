//! The last videos played, in the menu that Windows opens with a right click on the
//! icon of the app in the taskbar or in the start menu (its jump list). Ours rather
//! than the one Windows fills by itself, which is as long as it wants.

// The menu is only offered through COM.
#![allow(unsafe_code)]

use std::env;
use std::path::{Path, PathBuf};

use i18n::tr;
use log::{debug, warn};
use ui::app_info::APP_ID;
use windows::Win32::Storage::EnhancedStorage::PKEY_Title;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW, ShellLink,
};
use windows::core::{HSTRING, Interface as _, Result};

use super::Request;

/// The most videos in the menu.
const SHOWN: usize = 3;
/// The longest command line of Windows.
const LONGEST: usize = 32_768;

/// Shows the first of each of `updates`, until it closes, and sends to `requests` those
/// that the user removed.
pub async fn serve(
    updates: async_channel::Receiver<Vec<PathBuf>>,
    requests: async_channel::Sender<Request>,
) {
    while let Ok(mut videos) = updates.recv().await {
        // Only the last ones matter.
        while let Ok(newer) = updates.try_recv() {
            videos = newer;
        }
        match show(&videos) {
            Ok(removed) if removed.is_empty() => {}
            Ok(removed) => {
                let _ = requests.try_send(Request::Forget(removed));
            }
            Err(e) => warn!("cannot show the recent videos in the taskbar: {e}"),
        }
    }
}

/// COM on this thread, until dropped.
struct Com;

impl Com {
    fn start() -> Result<Self> {
        // SAFETY: undone by `drop`, on the same thread: `show` does not change it.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: after a `CoInitializeEx` that worked.
        unsafe { CoUninitialize() };
    }
}

/// Writes the menu again, and returns what the user removed from it since the last
/// time, which Windows refuses to take back at once. Blocks.
fn show(videos: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let _com = Com::start()?;
    // SAFETY: each interface is that of its class, and what is given outlives the calls.
    unsafe {
        let list: ICustomDestinationList =
            CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        list.SetAppID(&HSTRING::from(APP_ID))?;
        let mut slots = 0;
        let removed: IObjectArray = list.BeginList(&mut slots)?;
        let removed: Vec<_> = (0..removed.GetCount()?)
            .filter_map(|i| video_of(&removed.GetAt(i).ok()?))
            .collect();

        let links: IObjectCollection =
            CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        for video in chosen(videos, &removed, |video| video.exists()) {
            links.AddObject(&link(video)?)?;
        }
        if links.GetCount()? > 0
            // Refused if the user turned off recent files in the settings of Windows.
            && let Err(e) = list.AppendCategory(&HSTRING::from(tr!("recent")), &links)
        {
            debug!("windows does not take the recent videos: {e}");
        }
        list.CommitList()?;
        Ok(removed)
    }
}

/// Those to show: the first ones still there that the user did not remove.
fn chosen<'a>(
    videos: &'a [PathBuf],
    removed: &[PathBuf],
    exists: impl Fn(&Path) -> bool,
) -> Vec<&'a Path> {
    (videos.iter().map(PathBuf::as_path))
        .filter(|video| !removed.iter().any(|removed| removed == video) && exists(video))
        .take(SHOWN)
        .collect()
}

/// Opens `video` with this program, under the name of its file.
fn link(video: &Path) -> Result<IShellLinkW> {
    let name = video.file_name().unwrap_or(video.as_os_str());
    let program = env::current_exe()?;
    // SAFETY: as in `show`.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(program.as_os_str()))?;
        // No path of Windows has a quote.
        link.SetArguments(&HSTRING::from(format!("\"{}\"", video.display())))?;
        let store: IPropertyStore = link.cast()?;
        let title = PROPVARIANT::from(name.to_string_lossy().as_ref());
        store.SetValue(&PKEY_Title, &title)?;
        store.Commit()?;
        Ok(link)
    }
}

/// The video that a link made by [`link`] opens.
fn video_of(link: &IShellLinkW) -> Option<PathBuf> {
    let mut arguments = vec![0; LONGEST];
    // SAFETY: Windows writes at most the length of the buffer.
    unsafe { link.GetArguments(&mut arguments) }.ok()?;
    let end = arguments.iter().position(|&unit| unit == 0)?;
    let arguments = String::from_utf16(&arguments[..end]).ok()?;
    let path = arguments.strip_prefix('"')?.strip_suffix('"')?;
    Some(PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_tells_its_video() {
        let _com = Com::start().unwrap();
        let video = PathBuf::from(r"C:\films\l'été à deux.mkv");
        assert_eq!(video_of(&link(&video).unwrap()), Some(video));
    }

    #[test]
    fn shows_three_videos_that_are_there() {
        let videos = ["a", "gone", "removed", "b", "c", "d"].map(PathBuf::from);
        let removed = [PathBuf::from("removed")];
        let chosen = chosen(&videos, &removed, |video| video != Path::new("gone"));
        assert_eq!(chosen, ["a", "b", "c"].map(Path::new));
    }
}
