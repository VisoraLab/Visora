//! Previous, play or pause, and next, under the preview that Windows shows of a
//! window over its button in the taskbar (`ITaskbarList3`).

// The taskbar and the messages of a window are only offered through COM and C.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

use anyhow::{Context as _, anyhow, ensure};
use gpui::{App, Window};
use i18n::tr;
use log::debug;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use ui::icons::icon;
use ui::media_session::Command;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{
    ITaskbarList3, THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_DISABLED, THBF_ENABLED, THBF_HIDDEN,
    THBN_CLICKED, THUMBBUTTON, TaskbarList,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateIconFromResourceEx, DefWindowProcW, DestroyIcon, GWLP_WNDPROC,
    GetSystemMetrics, HICON, LR_DEFAULTCOLOR, RegisterWindowMessageW, SM_CXSMICON,
    SetWindowLongPtrW, WM_COMMAND, WM_NCDESTROY, WNDPROC,
};
use windows::core::w;

use super::Request;

/// The numbers of the buttons, from left to right.
const PREVIOUS: u32 = 0;
const TOGGLE: u32 = 1;
const NEXT: u32 = 2;
/// The only version of the format of icons.
const ICON_VERSION: u32 = 0x0003_0000;

/// Sent to a window once it has its button in the taskbar, which can only then
/// take ours, and again if the taskbar starts again.
static TASKBAR_READY: LazyLock<u32> = LazyLock::new(|| {
    // SAFETY: the name is static.
    unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) }
});

thread_local! {
    /// Of each window of this thread with buttons, by its handle.
    static BARS: RefCell<HashMap<usize, Rc<Bar>>> = RefCell::default();
}

/// What the buttons show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    /// `None` when nothing is open: the buttons are hidden.
    pub playing: Option<bool>,
    pub can_next: bool,
    pub can_previous: bool,
}

/// The buttons of a window, hidden when dropped. Windows cannot remove them.
pub struct Buttons {
    bar: Rc<Bar>,
}

struct Bar {
    window: HWND,
    list: ITaskbarList3,
    icons: Icons,
    look: Cell<Look>,
    requests: async_channel::Sender<Request>,
    /// What handled the messages of the window before [`window_proc`].
    handler: Cell<isize>,
}

struct Icons {
    previous: Icon,
    play: Icon,
    pause: Icon,
    next: Icon,
}

struct Icon(HICON);

impl Buttons {
    pub fn new(
        window: &Window,
        look: Look,
        requests: async_channel::Sender<Request>,
        cx: &App,
    ) -> anyhow::Result<Self> {
        let handle =
            HasWindowHandle::window_handle(window).map_err(|e| anyhow!("no handle: {e}"))?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            anyhow::bail!("not a window of Windows");
        };
        let window = HWND(handle.hwnd.get() as *mut _);
        // SAFETY: GPUI initialized COM on this thread, and the interface is that of the class.
        let list: ITaskbarList3 =
            unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) }?;
        // SAFETY: takes nothing. To be called before the others.
        unsafe { list.HrInit() }?;
        let bar = Rc::new(Bar {
            window,
            list,
            icons: Icons::new(cx)?,
            look: Cell::new(look),
            requests,
            handler: Cell::new(0),
        });
        let key = window.0 as usize;
        // Attached twice: the handler of the window is still ours.
        let before = BARS.with_borrow_mut(|bars| bars.insert(key, bar.clone()));
        match before {
            Some(before) => bar.handler.set(before.handler.get()),
            None => {
                // SAFETY: the window is one of this thread, and `window_proc` has the
                // signature of a window procedure.
                let handler = unsafe {
                    SetWindowLongPtrW(window, GWLP_WNDPROC, window_proc as *const () as isize)
                };
                if handler == 0 {
                    BARS.with_borrow_mut(|bars| bars.remove(&key));
                    anyhow::bail!(windows::core::Error::from_thread());
                }
                bar.handler.set(handler);
            }
        }
        // It may already have its button in the taskbar. Otherwise, this does nothing.
        bar.add();
        Ok(Self { bar })
    }

    pub fn show(&self, look: Look) {
        self.bar.look.set(look);
        // SAFETY: the texts and the icons outlive the call. A window that is gone is an error.
        let shown =
            unsafe { (self.bar.list).ThumbBarUpdateButtons(self.bar.window, &self.bar.buttons()) };
        if let Err(e) = shown {
            debug!("cannot change the buttons in the taskbar: {e}");
        }
    }
}

impl Drop for Buttons {
    fn drop(&mut self) {
        self.show(Look::default());
    }
}

impl Bar {
    fn add(&self) {
        // SAFETY: as in `Buttons::show`.
        if let Err(e) = unsafe { self.list.ThumbBarAddButtons(self.window, &self.buttons()) } {
            debug!("the taskbar does not take the buttons yet, or has them already: {e}");
        }
    }

    fn buttons(&self) -> [THUMBBUTTON; 3] {
        let look = self.look.get();
        let button = |id, icon: &Icon, name: String, enabled: bool| {
            let mut button = THUMBBUTTON {
                dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
                iId: id,
                hIcon: icon.0,
                dwFlags: match (look.playing, enabled) {
                    (None, _) => THBF_HIDDEN,
                    (Some(_), true) => THBF_ENABLED,
                    (Some(_), false) => THBF_DISABLED,
                },
                ..Default::default()
            };
            for (to, from) in button.szTip.iter_mut().zip(name.encode_utf16()) {
                *to = from;
            }
            button
        };
        let icons = &self.icons;
        let (toggle, name) = match look.playing {
            Some(true) => (&icons.pause, tr!("pause")),
            _ => (&icons.play, tr!("play")),
        };
        [
            button(
                PREVIOUS,
                &icons.previous,
                tr!("previous"),
                look.can_previous,
            ),
            button(TOGGLE, toggle, name, true),
            button(NEXT, &icons.next, tr!("next"), look.can_next),
        ]
    }
}

/// The command of the button clicked, if that is what the message says.
fn clicked(message: u32, wparam: WPARAM) -> Option<Command> {
    // The high word says what happened, the low one to which button.
    let (what, button) = ((wparam.0 >> 16) as u32 & 0xffff, wparam.0 as u32 & 0xffff);
    if message != WM_COMMAND || what != THBN_CLICKED {
        return None;
    }
    match button {
        PREVIOUS => Some(Command::Previous),
        TOGGLE => Some(Command::Toggle),
        NEXT => Some(Command::Next),
        _ => None,
    }
}

/// Takes the clicks on the buttons, and leaves every other message to GPUI.
extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let key = window.0 as usize;
    // Not borrowed any longer: handling a message can send others here.
    let Some(bar) = BARS.with_borrow(|bars| bars.get(&key).cloned()) else {
        // SAFETY: given as received from Windows.
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    };
    if let Some(command) = clicked(message, wparam) {
        let _ = bar.requests.try_send(Request::Player(command));
        return LRESULT(0);
    }
    if message == *TASKBAR_READY {
        bar.add();
    }
    if message == WM_NCDESTROY {
        BARS.with_borrow_mut(|bars| bars.remove(&key));
    }
    // SAFETY: `handler` is what `SetWindowLongPtrW` returned for this window, to be called
    // in this way only. The message is given as received from Windows.
    unsafe {
        let handler = std::mem::transmute::<isize, WNDPROC>(bar.handler.get());
        CallWindowProcW(handler, window, message, wparam, lparam)
    }
}

impl Icons {
    fn new(cx: &App) -> anyhow::Result<Self> {
        Ok(Self {
            previous: Icon::new(icon!("previous"), cx)?,
            play: Icon::new(icon!("play"), cx)?,
            pause: Icon::new(icon!("pause"), cx)?,
            next: Icon::new(icon!("next"), cx)?,
        })
    }
}

impl Icon {
    /// Draws `svg` in the size of the small icons of Windows, in a grey seen on a light
    /// taskbar as on a dark one.
    fn new(svg: &[u8], cx: &App) -> anyhow::Result<Self> {
        // SAFETY: takes and returns a number.
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
        let renderer = cx.svg_renderer();
        let natural = renderer.render_single_frame(svg, 1.0)?.size(0).width.0;
        let image = renderer.render_single_frame(svg, size as f32 / natural as f32)?;
        let drawn = image.size(0);
        let pixels = image.as_bytes(0).context("no picture")?;
        let resource = resource(drawn.width.0 as u32, drawn.height.0 as u32, pixels)?;
        // SAFETY: the bytes are those of an icon, which Windows copies.
        let icon = unsafe {
            CreateIconFromResourceEx(&resource, true, ICON_VERSION, size, size, LR_DEFAULTCOLOR)
        }?;
        Ok(Self(icon))
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        // SAFETY: made by `new`, and destroyed only here. The taskbar has its own copy.
        if let Err(e) = unsafe { DestroyIcon(self.0) } {
            debug!("cannot free an icon: {e}");
        }
    }
}

/// An icon as in an executable: a header (`BITMAPINFOHEADER`), the pixels from the
/// bottom row to the top one, then a mask that the alpha replaces. Only the alpha of
/// `pixels`, in BGRA, is read.
fn resource(width: u32, height: u32, pixels: &[u8]) -> anyhow::Result<Vec<u8>> {
    let row = width as usize * 4;
    ensure!(
        row > 0 && pixels.len() == row * height as usize,
        "the picture has another size"
    );
    let [_, red, green, blue] = theme::MUTED.to_be_bytes();
    let mut icon = Vec::new();
    // Its height counts the mask.
    for field in [40, width, height * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        icon.extend(u32::to_le_bytes(field));
    }
    for pixel in pixels
        .chunks_exact(row)
        .rev()
        .flat_map(|row| row.as_chunks::<4>().0)
    {
        icon.extend([blue, green, red, pixel[3]]);
    }
    // One bit for each pixel, in rows of whole 32 bits.
    let mask = width.div_ceil(32) as usize * 4 * height as usize;
    icon.resize(icon.len() + mask, 0);
    Ok(icon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_takes_the_icon() {
        let resource = resource(20, 20, &[255; 20 * 20 * 4]).unwrap();
        // SAFETY: as in `Icon::new`.
        let icon = unsafe {
            CreateIconFromResourceEx(&resource, true, ICON_VERSION, 20, 20, LR_DEFAULTCOLOR)
        };
        drop(Icon(icon.unwrap()));
    }

    #[test]
    fn only_a_click_on_a_button_is_a_command() {
        let click = |what: u32, button: u32| WPARAM((what << 16 | button) as usize);
        let next = click(THBN_CLICKED, NEXT);
        assert_eq!(clicked(WM_COMMAND, next), Some(Command::Next));
        assert_eq!(clicked(WM_NCDESTROY, next), None);
        assert_eq!(clicked(WM_COMMAND, click(0, NEXT)), None);
        assert_eq!(clicked(WM_COMMAND, click(THBN_CLICKED, 9)), None);
    }
}
