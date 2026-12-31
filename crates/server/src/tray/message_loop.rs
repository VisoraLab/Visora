//! What an icon in the tray needs of its thread under Windows: the system tells
//! its clicks to a hidden window, whose messages only this thread can read.

// Windows only offers its messages through C functions.
#![allow(unsafe_code)]

use std::ops::ControlFlow;
use std::ptr;

use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    TranslateMessage, WM_NULL,
};

/// Wakes the loop of a thread, from any other.
#[derive(Debug, Clone, Copy)]
pub struct Waker {
    thread: u32,
}

impl Waker {
    /// Makes the loop call its closure soon. Does nothing once the thread ended.
    pub fn wake(self) {
        // SAFETY: only takes numbers, and fails if the thread has ended.
        unsafe { PostThreadMessageW(self.thread, WM_NULL, 0, 0) };
    }
}

/// Makes this thread ready to be woken, before it calls [`run`], and the menu
/// it shows sharp on a scaled screen.
pub fn prepare() -> Waker {
    let mut message = MSG::default();
    // SAFETY: `message` outlives the call, which only creates the queue of
    // messages of this thread. The others take no pointer to our memory.
    unsafe {
        PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_NOREMOVE);
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        Waker {
            thread: GetCurrentThreadId(),
        }
    }
}

/// Handles the messages of the windows of this thread, until `each` breaks. It
/// is called after every message, not only when woken: an open menu reads the
/// messages itself and loses those of a [`Waker`].
pub fn run(mut each: impl FnMut() -> ControlFlow<()>) {
    let mut message = MSG::default();
    loop {
        // SAFETY: `message` outlives the calls, and is filled by the first one
        // when they read it.
        unsafe {
            // 0 to quit, -1 for an error.
            if GetMessageW(&mut message, ptr::null_mut(), 0, 0) <= 0 {
                return;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if each().is_break() {
            return;
        }
    }
}
