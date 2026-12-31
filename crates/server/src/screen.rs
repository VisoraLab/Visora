//! Locks the session, from the tray or when the lid closes, while the machine
//! stays awake to share the library.
//!
//! Through logind, as `loginctl lock-session` does: the desktop (GNOME, Plasma…)
//! locks, then turns the screen off itself, after a few seconds, and on again
//! at the first touch of the mouse or keyboard. Turning it off behind its back
//! would leave nobody to turn it on again. The screen saver of freedesktop is
//! no way: GNOME answers there only to keep the screen on.

use std::thread;

use log::warn;
use zbus::Connection;

/// Locks the session, from a thread of its own.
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

/// The session of the server, or else the graphical one of the user (`auto`):
/// the app may start it outside of the session.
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
