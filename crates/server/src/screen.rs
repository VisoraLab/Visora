//! Locks the session, from the tray or when the lid closes, while the machine
//! stays awake to share the library.
//!
//! Through logind, as `loginctl lock-session` does: the desktop (GNOME, Plasma…)
//! locks, then turns the screen off itself, after a few seconds, and on again
//! at the first touch of the mouse or keyboard. Turning it off behind its back
//! would leave nobody to turn it on again. The screen saver of freedesktop is
//! no way: GNOME answers there only to keep the screen on.
//!
//! Under Windows, `LockWorkStation`, as Win + L does, then `SC_MONITORPOWER`:
//! Windows alone would only turn the screen off a minute later. The mouse or the
//! keyboard turns it on again.

use std::thread;
#[cfg(windows)]
use std::time::Duration;

use log::warn;
#[cfg(target_os = "linux")]
use zbus::Connection;

/// Between locking and turning the screen off: Windows locks a little after it is
/// asked, and the hand leaving the mouse would turn the screen on again.
#[cfg(windows)]
const LOCKING: Duration = Duration::from_secs(1);

/// Locks the session, which turns the screen off, from a thread of its own.
pub fn lock() {
    let spawned = thread::Builder::new().name("screen".into()).spawn(|| {
        if let Err(e) = activate() {
            warn!("cannot lock the screen: {e}");
        }
    });
    if let Err(e) = spawned {
        warn!("cannot lock the screen: {e}");
    }
}

/// Locks the session, then turns the screen off. Blocks meanwhile.
#[cfg(windows)]
#[allow(unsafe_code)]
fn activate() -> std::io::Result<()> {
    use std::io::Error;
    use std::ptr;

    use windows_sys::Win32::System::Shutdown::LockWorkStation;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, SC_MONITORPOWER, WM_SYSCOMMAND,
    };
    use windows_sys::w;

    /// What `SC_MONITORPOWER` takes to turn the screen off.
    const OFF: isize = 2;

    // SAFETY: takes nothing, and only tells whether it started.
    if unsafe { LockWorkStation() } == 0 {
        return Err(Error::last_os_error());
    }
    thread::sleep(LOCKING);
    // SAFETY: the class is one of the system, and null is allowed for the others.
    // The window, never shown, is only used and destroyed here, by its own thread.
    unsafe {
        let window = CreateWindowExW(
            0,
            w!("STATIC"),
            ptr::null(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null(),
        );
        if window.is_null() {
            return Err(Error::last_os_error());
        }
        DefWindowProcW(window, WM_SYSCOMMAND, SC_MONITORPOWER as usize, OFF);
        DestroyWindow(window);
    }
    Ok(())
}

/// The session of the server, or else the graphical one of the user (`auto`):
/// the app may start it outside of the session.
#[cfg(target_os = "linux")]
fn activate() -> zbus::Result<()> {
    zbus::block_on(async {
        let bus = Connection::system().await?;
        bus.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1/session/auto",
            Some("org.freedesktop.login1.Session"),
            "Lock",
            &(),
        )
        .await?;
        Ok(())
    })
}
