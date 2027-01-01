//! Keeps the screen on while a video plays.

use std::sync::mpsc;
#[cfg(not(target_os = "android"))]
use std::thread;

#[cfg(not(target_os = "android"))]
use i18n::tr;
use log::{debug, warn};

/// Keeps the screen on until dropped.
pub struct Awake {
    /// Its thread waits for this to close.
    _release: mpsc::Sender<()>,
}

impl Awake {
    /// Uses a thread of its own: asking the system can block, and on some
    /// systems the request belongs to the thread that made it.
    #[cfg(not(target_os = "android"))]
    pub fn new() -> Option<Self> {
        let (release, released) = mpsc::channel::<()>();
        let spawned = thread::Builder::new().name("awake".into()).spawn(move || {
            let request = keepawake::Builder::default()
                .display(true)
                .reason(tr!("playing-video"))
                .app_name(ui::app_info::NAME)
                .app_reverse_domain(ui::app_info::APP_ID)
                .create();
            match request {
                Ok(_guard) => {
                    debug!("keeping the screen on");
                    let _ = released.recv(); // until the sender is dropped
                    debug!("letting the screen turn off");
                }
                Err(e) => warn!("cannot keep the screen on: {e}"),
            }
        });
        match spawned {
            Ok(_) => Some(Self { _release: release }),
            Err(e) => {
                warn!("cannot keep the screen on: {e}");
                None
            }
        }
    }

    /// Does nothing: `keepawake` has no Android backend. There, the window would
    /// keep the screen on itself (`FLAG_KEEP_SCREEN_ON`).
    #[cfg(target_os = "android")]
    pub fn new() -> Option<Self> {
        None
    }
}
