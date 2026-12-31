//! Keeps the machine from going to sleep while the library is read, as the
//! loop of the server asks ([`Stay`](crate::Stay)). The screen may still turn off.
//!
//! Under Linux, an inhibitor lock of logind (`systemd-inhibit --list` shows
//! it, with why), which a Flatpak reaches on the system bus; the lid too, by
//! the lock that logind takes before it acts on it. Then nothing turns the
//! screen off behind the closed lid: locking does, as logind tells it closes.
//! Elsewhere, `keepawake`, which cannot keep the lid from putting the machine
//! to sleep. Not on Android, where the `ShareService` holds a wake lock.

#[cfg(target_os = "linux")]
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::SystemTime;

#[cfg(target_os = "linux")]
use futures_lite::StreamExt as _;
use log::{debug, warn};

use crate::{Awake, Lid, Stay, Why};

/// Holds what the system gives on a thread of its own: asking it can block,
/// and on Windows the request belongs to the thread that made it.
pub struct System {
    wanted: Sender<Awake>,
}

impl System {
    pub fn new() -> Self {
        let (wanted, to_hold) = mpsc::channel::<Awake>();
        let spawned = thread::Builder::new().name("awake".into()).spawn(move || {
            let mut system = Inhibitor::default();
            for awake in to_hold {
                system.hold(awake);
            }
            system.hold(Awake::Sleeps);
        });
        if let Err(e) = spawned {
            warn!("cannot keep the machine awake: {e}");
        }
        Self { wanted }
    }
}

impl Default for System {
    fn default() -> Self {
        Self::new()
    }
}

impl Stay for System {
    fn stay(&mut self, awake: Awake) {
        let _ = self.wanted.send(awake);
    }
}

/// The locks of logind, which last as long as their file descriptors.
#[cfg(target_os = "linux")]
#[derive(Default)]
struct Inhibitor {
    bus: Option<zbus::Connection>,
    held: Option<zbus::OwnedFd>,
    /// Set while closing the lid does not put the machine to sleep; watched
    /// from the first time it is.
    lid: Option<Arc<AtomicBool>>,
}

#[cfg(target_os = "linux")]
impl Inhibitor {
    fn hold(&mut self, awake: Awake) {
        let lid_awake = matches!(
            awake,
            Awake::Stays {
                lid: Lid::TurnsTheScreenOff,
                ..
            }
        );
        match &self.lid {
            Some(lid) => lid.store(lid_awake, Ordering::Relaxed),
            None if lid_awake => self.lid = Some(watch_lid()),
            None => {}
        }
        let (what, why) = match awake {
            Awake::Sleeps => {
                if self.held.take().is_some() {
                    debug!("letting the machine sleep");
                }
                return;
            }
            Awake::Stays {
                lid: Lid::Sleeps,
                why,
            } => ("sleep", reason(&why)),
            Awake::Stays {
                lid: Lid::TurnsTheScreenOff,
                why,
            } => ("sleep:handle-lid-switch", reason(&why)),
        };
        // The new one before the old one goes: the machine never sleeps in between.
        match self.inhibit(what, &why) {
            Ok(fd) => {
                debug!("keeping the machine awake ({what}): {why}");
                self.held = Some(fd);
            }
            Err(e) => {
                warn!("cannot keep the machine awake: {e}");
                self.bus = None; // connected again next time
            }
        }
    }

    fn inhibit(&mut self, what: &str, why: &str) -> zbus::Result<zbus::OwnedFd> {
        let bus = match &self.bus {
            Some(bus) => bus,
            None => self.bus.insert(zbus::block_on(zbus::Connection::system())?),
        };
        let who = common::variant::VARIANT.name();
        let reply = zbus::block_on(bus.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &(what, who, why, "block"),
        ))?;
        reply.body().deserialize()
    }
}

/// Locks the screen each time the lid closes while the returned flag is set,
/// which it is at first. From a thread of its own, for as long as the process.
#[cfg(target_os = "linux")]
fn watch_lid() -> Arc<AtomicBool> {
    let lid_awake = Arc::new(AtomicBool::new(true));
    let watched = lid_awake.clone();
    let spawned = thread::Builder::new().name("lid".into()).spawn(move || {
        if let Err(e) = follow_lid(&watched) {
            warn!("cannot lock the screen when the lid closes: {e}");
        }
    });
    if let Err(e) = spawned {
        warn!("cannot lock the screen when the lid closes: {e}");
    }
    lid_awake
}

#[cfg(target_os = "linux")]
fn follow_lid(lid_awake: &AtomicBool) -> zbus::Result<()> {
    zbus::block_on(async {
        let bus = zbus::Connection::system().await?;
        let login = zbus::Proxy::new(
            &bus,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )
        .await?;
        let mut changes = login.receive_property_changed::<bool>("LidClosed").await;
        while let Some(change) = changes.next().await {
            if change.get().await? && lid_awake.load(Ordering::Relaxed) {
                debug!("the lid closed: locking the screen");
                crate::screen::lock();
            }
        }
        Ok(())
    })
}

#[cfg(not(target_os = "linux"))]
#[derive(Default)]
struct Inhibitor {
    held: Option<keepawake::KeepAwake>,
}

#[cfg(not(target_os = "linux"))]
impl Inhibitor {
    fn hold(&mut self, awake: Awake) {
        let Awake::Stays { lid, why } = awake else {
            if self.held.take().is_some() {
                debug!("letting the machine sleep");
            }
            return;
        };
        if lid == Lid::TurnsTheScreenOff {
            debug!("closing the lid may still put the machine to sleep here");
        }
        let why = reason(&why);
        // The new one before the old one goes: the machine never sleeps in between.
        let request = keepawake::Builder::default()
            .idle(true)
            .sleep(true)
            .reason(&why)
            .app_name(common::variant::VARIANT.name())
            .app_reverse_domain(common::variant::VARIANT.app_id())
            .create();
        match request {
            Ok(held) => {
                debug!("keeping the machine awake: {why}");
                self.held = Some(held);
            }
            Err(e) => warn!("cannot keep the machine awake: {e}"),
        }
    }
}

/// What the system shows the user.
fn reason(why: &Why) -> String {
    match why {
        Why::Read { by } => match by.as_slice() {
            [] => "Sharing videos".to_owned(),
            [one] => format!("Sharing videos with {one}"),
            [one, other] => format!("Sharing videos with {one} and {other}"),
            all => format!("Sharing videos with {} devices", all.len()),
        },
        Why::Waits { until: Some(until) } => {
            format!(
                "Sharing videos, no device connected, until {}",
                clock(*until)
            )
        }
        Why::Waits { until: None } => "Sharing videos, waiting for a device".to_owned(),
    }
}

/// The hour and minute of `time`, where the machine is.
fn clock(time: SystemTime) -> String {
    match jiff::Timestamp::try_from(time) {
        Ok(time) => (time.to_zoned_datetime(jiff::tz::TimeZone::system()))
            .strftime("%H:%M")
            .to_string(),
        Err(e) => {
            warn!("cannot read the time: {e}");
            "later".to_owned()
        }
    }
}
