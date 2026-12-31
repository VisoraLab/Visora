//! Locks the session, from the tray or when the lid closes, while the machine
//! stays awake to share the library.
//!
//! Through logind, as `loginctl lock-session` does: the desktop (GNOME, Plasma…)
//! locks, then turns the screen off itself, after a few seconds, and on again
//! at the first touch of the mouse or keyboard. Turning it off behind its back
//! would leave nobody to turn it on again. The screen saver of freedesktop is
//! no way: GNOME answers there only to keep the screen on.
//!
//! Under Windows, `LockWorkStation`, as Win + L does: Windows then turns the
//! screen off after a minute, unless told otherwise.

#[cfg(target_os = "linux")]
use std::thread;

use log::warn;
#[cfg(target_os = "linux")]
use zbus::Connection;

/// Locks the session, from a thread of its own.
#[cfg(target_os = "linux")]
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

/// Asks Windows to lock the session, which it does a little later.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn lock() {
    // SAFETY: takes nothing, and only tells whether it started.
    if unsafe { windows_sys::Win32::System::Shutdown::LockWorkStation() } == 0 {
        warn!(
            "cannot lock the screen: {}",
            std::io::Error::last_os_error()
        );
    }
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
