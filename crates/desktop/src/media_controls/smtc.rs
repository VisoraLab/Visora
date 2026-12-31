//! SMTC (`SystemMediaTransportControls`), the media controls of Windows: beside the
//! volume, on the lock screen, and the media keys of the keyboard. They belong to a
//! window: a hidden one, as in Firefox, since the main one closes for the picture in
//! picture.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Once;
use std::time::{Duration, Instant};

use common::library::thumbnail_jpeg;
use common::settings::Repeat;
use engine::MediaKind;
use gpui::{BackgroundExecutor, ForegroundExecutor, Task};
use log::{debug, warn};
use ui::media_session::{Command, Session};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::{
    AutoRepeatModeChangeRequestedEventArgs, MediaPlaybackAutoRepeatMode, MediaPlaybackStatus,
    MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
    PlaybackRateChangeRequestedEventArgs, SystemMediaTransportControls,
    SystemMediaTransportControlsButton as Button,
    SystemMediaTransportControlsButtonPressedEventArgs, SystemMediaTransportControlsDisplayUpdater,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::Streams::{
    DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WA_INACTIVE, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_ACTIVATE, WNDCLASSW,
};
use windows::core::{HSTRING, PCWSTR, Result, factory, w};

use super::{Request, Shown, jumped};

/// How often the position is given again while playing, as Microsoft asks: not
/// everything that shows it moves it on by itself.
const TIMELINE_PERIOD: Duration = Duration::from_secs(5);

const CLASS: PCWSTR = w!("VisoraMediaControls");

thread_local! {
    /// Where each hidden window of this thread sends what is asked from it, by its handle.
    static REQUESTS: RefCell<HashMap<usize, async_channel::Sender<Request>>> = RefCell::default();
}

/// A window never shown, which only holds the controls. Windows activates it when the
/// user clicks what plays: it then asks to show the player. It must be dropped on the
/// thread that made it.
struct HiddenWindow(HWND);

/// The controls, taken off the system when dropped.
struct Controls {
    smtc: SystemMediaTransportControls,
    /// After `smtc`, which belongs to it.
    _window: HiddenWindow,
}

/// What was last given to the controls.
#[derive(Default)]
struct Applied {
    shown: Option<Shown>,
    /// When it was given.
    at: Option<Instant>,
    /// When the position was.
    timeline_at: Option<Instant>,
    /// Reads the picture of the media. Dropped, so stopped, when it changes.
    picture: Option<Task<()>>,
}

/// Shows each of `updates`, and sends what the user asks to `requests`, until
/// `updates` closes.
pub async fn serve(
    updates: async_channel::Receiver<Shown>,
    requests: async_channel::Sender<Request>,
    executor: ForegroundExecutor,
    background: BackgroundExecutor,
) {
    let controls = match Controls::new(&requests) {
        Ok(controls) => controls,
        Err(e) => return warn!("cannot show the media controls: {e}"),
    };
    // Only those of the controls: the receiver closes with them.
    drop(requests);
    debug!("showing the media controls of windows");
    let mut applied = Applied::default();
    while let Ok(mut shown) = updates.recv().await {
        // Only the last one matters.
        while let Ok(newer) = updates.try_recv() {
            shown = newer;
        }
        if let Err(e) = apply(&controls.smtc, shown, &mut applied, &executor, &background) {
            warn!("cannot update the media controls: {e}");
        }
    }
}

impl HiddenWindow {
    #[allow(unsafe_code)]
    fn new(requests: &async_channel::Sender<Request>) -> Result<Self> {
        static REGISTER: Once = Once::new();
        REGISTER.call_once(|| {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                lpszClassName: CLASS,
                ..Default::default()
            };
            // SAFETY: the name is static, and `window_proc` has the signature of a window
            // procedure. If it fails, so does the window below.
            unsafe { RegisterClassW(&class) };
        });
        // SAFETY: both texts are static, and the window has no parent, menu nor data. Its
        // messages come from the event loop of GPUI, on this thread.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                w!("Visora Media Controls"),
                WINDOW_STYLE::default(), // without WS_VISIBLE
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }?;
        REQUESTS.with_borrow_mut(|all| all.insert(window.0 as usize, requests.clone()));
        Ok(Self(window))
    }

    #[allow(unsafe_code)]
    fn controls(&self) -> Result<SystemMediaTransportControls> {
        let interop =
            factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        // SAFETY: the window is one of this process, and exists until `self` is dropped.
        unsafe { interop.GetForWindow(self.0) }
    }
}

impl Drop for HiddenWindow {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        REQUESTS.with_borrow_mut(|all| all.remove(&(self.0.0 as usize)));
        // SAFETY: made by `new`, on this thread, and destroyed only here.
        if let Err(e) = unsafe { DestroyWindow(self.0) } {
            warn!("cannot close the window of the media controls: {e}");
        }
    }
}

/// Asks to show the player when Windows activates the hidden window: this process then
/// has the right to bring its other windows to the front.
#[allow(unsafe_code)]
extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // The low word says how, the high one whether the window is minimized.
    if message == WM_ACTIVATE && (wparam.0 & 0xffff) as u32 != WA_INACTIVE {
        let requests = REQUESTS.with_borrow(|all| all.get(&(window.0 as usize)).cloned());
        if let Some(requests) = requests {
            let _ = requests.try_send(Request::Player(Command::Show));
        }
    }
    // SAFETY: given as received from Windows, which calls this for a window that exists.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

impl Controls {
    fn new(requests: &async_channel::Sender<Request>) -> Result<Self> {
        let window = HiddenWindow::new(requests)?;
        let smtc = window.controls()?;
        smtc.SetIsEnabled(false)?; // until there is a media
        smtc.SetIsPlayEnabled(true)?;
        smtc.SetIsPauseEnabled(true)?;
        smtc.SetIsStopEnabled(true)?;
        connect(&smtc, requests)?;
        Ok(Self {
            smtc,
            _window: window,
        })
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        let _ = self.smtc.SetIsEnabled(false);
    }
}

/// Sends what the user asks from the controls to `requests`. Windows calls these
/// from threads of its own.
fn connect(
    smtc: &SystemMediaTransportControls,
    requests: &async_channel::Sender<Request>,
) -> Result<()> {
    let r = requests.clone();
    smtc.ButtonPressed(&TypedEventHandler::new(
        move |_, args: windows::core::Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
            let command = match args.ok()?.Button()? {
                Button::Play => Command::Play,
                Button::Pause => Command::Pause,
                Button::Stop => Command::Stop,
                Button::Next => Command::Next,
                Button::Previous => Command::Previous,
                _ => return Ok(()), // not enabled
            };
            let _ = r.try_send(Request::Player(command));
            Ok(())
        },
    ))?;
    let r = requests.clone();
    smtc.PlaybackPositionChangeRequested(&TypedEventHandler::new(
        move |_, args: windows::core::Ref<PlaybackPositionChangeRequestedEventArgs>| {
            let position = Duration::from(args.ok()?.RequestedPlaybackPosition()?);
            let _ = r.try_send(Request::Player(Command::Seek(position.as_secs_f64())));
            Ok(())
        },
    ))?;
    let r = requests.clone();
    smtc.PlaybackRateChangeRequested(&TypedEventHandler::new(
        move |_, args: windows::core::Ref<PlaybackRateChangeRequestedEventArgs>| {
            let rate = args.ok()?.RequestedPlaybackRate()?;
            if rate > 0.0 {
                let _ = r.try_send(Request::Speed(rate));
            }
            Ok(())
        },
    ))?;
    let r = requests.clone();
    smtc.AutoRepeatModeChangeRequested(&TypedEventHandler::new(
        move |_, args: windows::core::Ref<AutoRepeatModeChangeRequestedEventArgs>| {
            let repeat = match args.ok()?.RequestedAutoRepeatMode()? {
                MediaPlaybackAutoRepeatMode::Track => Repeat::One,
                MediaPlaybackAutoRepeatMode::List => Repeat::All,
                _ => Repeat::Off,
            };
            let _ = r.try_send(Request::Repeat(repeat));
            Ok(())
        },
    ))?;
    Ok(())
}

/// Gives the controls what changed since `applied`.
fn apply(
    smtc: &SystemMediaTransportControls,
    shown: Shown,
    applied: &mut Applied,
    executor: &ForegroundExecutor,
    background: &BackgroundExecutor,
) -> Result<()> {
    let before = applied.shown.take();
    let now = Instant::now();
    let Some(session) = &shown.session else {
        applied.picture = None;
        smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed)?;
        smtc.DisplayUpdater()?.ClearAll()?;
        smtc.SetIsEnabled(false)?;
        applied.shown = Some(shown);
        return Ok(());
    };
    let before = before.filter(|before| before.same_media(&shown));
    let last = before.as_ref().and_then(|before| before.session.as_ref());
    if last.is_none() {
        applied.picture = None;
        let display = smtc.DisplayUpdater()?;
        describe(&display, &shown, session)?;
        smtc.SetIsEnabled(true)?;
        if let Some(media) = shown.media.clone() {
            let picture = background.spawn(async move {
                let jpeg = thumbnail_jpeg(&media)?;
                stream(&jpeg)
                    .inspect_err(|e| warn!("cannot give a picture to the media controls: {e}"))
                    .ok()
            });
            applied.picture = Some(executor.spawn(async move {
                let Some(picture) = picture.await else {
                    return;
                };
                if let Err(e) = (display.SetThumbnail(&picture)).and_then(|()| display.Update()) {
                    warn!("cannot show a picture in the media controls: {e}");
                }
            }));
        }
    }

    smtc.SetPlaybackStatus(match session.playing {
        true => MediaPlaybackStatus::Playing,
        false => MediaPlaybackStatus::Paused,
    })?;
    smtc.SetIsNextEnabled(shown.can_next)?;
    smtc.SetIsPreviousEnabled(shown.can_previous)?;
    smtc.SetPlaybackRate(session.speed)?;
    smtc.SetAutoRepeatMode(match shown.repeat {
        Repeat::Off => MediaPlaybackAutoRepeatMode::None,
        Repeat::One => MediaPlaybackAutoRepeatMode::Track,
        Repeat::All => MediaPlaybackAutoRepeatMode::List,
    })?;
    let as_expected = last.zip(applied.at).is_some_and(|(last, at)| {
        last.playing == session.playing
            && last.speed == session.speed
            && last.duration == session.duration
            && !jumped(last, session, now.duration_since(at))
    });
    let due = (applied.timeline_at).is_none_or(|at| now.duration_since(at) >= TIMELINE_PERIOD);
    if !as_expected || due {
        smtc.UpdateTimelineProperties(&timeline(session)?)?;
        applied.timeline_at = Some(now);
    }
    applied.at = Some(now);
    applied.shown = Some(shown);
    Ok(())
}

/// Shows the title and the folder of the media, without its picture.
fn describe(
    display: &SystemMediaTransportControlsDisplayUpdater,
    shown: &Shown,
    session: &Session,
) -> Result<()> {
    let title = HSTRING::from(&session.title);
    let subtitle = HSTRING::from(&session.subtitle);
    display.ClearAll()?;
    match shown.media.as_deref().and_then(MediaKind::of) {
        Some(MediaKind::Audio) => {
            display.SetType(MediaPlaybackType::Music)?;
            let music = display.MusicProperties()?;
            music.SetTitle(&title)?;
            music.SetArtist(&subtitle)?;
        }
        _ => {
            display.SetType(MediaPlaybackType::Video)?;
            let video = display.VideoProperties()?;
            video.SetTitle(&title)?;
            video.SetSubtitle(&subtitle)?;
        }
    }
    display.Update()
}

fn timeline(session: &Session) -> Result<SystemMediaTransportControlsTimelineProperties> {
    let end = time(session.duration);
    let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
    timeline.SetStartTime(TimeSpan::default())?;
    timeline.SetMinSeekTime(TimeSpan::default())?;
    timeline.SetEndTime(end)?;
    timeline.SetMaxSeekTime(end)?;
    timeline.SetPosition(time(session.position.min(session.duration)))?;
    Ok(timeline)
}

/// An image file, as the controls read it. Blocks.
fn stream(image: &[u8]) -> Result<RandomAccessStreamReference> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(image)?;
    writer.StoreAsync()?.join()?;
    writer.DetachStream()?; // or the writer closes it
    stream.Seek(0)?;
    RandomAccessStreamReference::CreateFromStream(&stream)
}

fn time(seconds: f64) -> TimeSpan {
    TimeSpan {
        Duration: (seconds.max(0.0) * 10_000_000.0) as i64, // in 100 ns
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_the_player_when_its_window_is_activated() {
        let (requests, requested) = async_channel::unbounded();
        let window = HiddenWindow::new(&requests).unwrap();
        let activate = |how: u32| {
            window_proc(window.0, WM_ACTIVATE, WPARAM(how as usize), LPARAM(0));
            // More than once: the default procedure gives it the focus, which activates it.
            std::iter::from_fn(|| requested.try_recv().ok()).last()
        };
        assert_eq!(activate(1), Some(Request::Player(Command::Show)));
        assert_eq!(activate(WA_INACTIVE), None);
        // The receiver closes with the controls.
        drop((window, requests));
        assert!(requested.is_closed());
    }
}
