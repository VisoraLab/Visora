//! The new builds of the application, from its GitHub releases: looked for once a
//! day at launch, or when the user asks, then downloaded. Installing one is left to
//! each system, which [`UpdaterEvent::Downloaded`] tells.

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use gpui::{AppContext as _, Context, Entity, EventEmitter, SharedString, Task};
use log::{info, warn};
use updates::{Arch, Build, Check, Client, Installed, Manifest, Platform, Progress, Update};

use crate::channel::{CHANNEL, Channel};
use crate::settings::Settings;
use crate::state::State;
use crate::store::{self, Store};

/// How long a check is trusted before the next launch looks again.
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// What the feature `fake-update` reads instead of the releases, to show its
/// popup: written by `just fake-update`, whose files cannot be downloaded.
#[cfg(feature = "fake-update")]
const FAKE_MANIFEST: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../debug/update.json"
));

/// What the application knows of a newer build.
#[derive(Debug, Clone)]
pub enum Status {
    /// Not looked for since the launch.
    Unknown,
    Checking,
    UpToDate,
    /// Why it could not find out.
    CheckFailed(SharedString),
    Available(Rc<Update>),
    /// From 0 to 1.
    Downloading {
        update: Rc<Update>,
        progress: f32,
    },
    /// Given to the system, which replaces the application.
    Installing(Rc<Update>),
    /// The download or the installation failed: it can be tried again.
    InstallFailed {
        update: Rc<Update>,
        error: SharedString,
    },
}

pub enum UpdaterEvent {
    /// The file of the update, whole and checked, for the system to install.
    Downloaded(PathBuf),
}

/// Finds and downloads the updates. Kept for as long as the app runs.
pub struct Updater {
    state: Entity<Store<State>>,
    settings: Entity<Store<Settings>>,
    /// `None` for a build that does not update itself: a debug build without the
    /// fake update, or a system whose packages update it.
    installed: Option<Installed>,
    client: Option<Arc<Client>>,
    status: Status,
    /// The check or the download going on.
    task: Option<Task<()>>,
    /// Stops the download going on.
    stop: Arc<AtomicBool>,
}

impl Status {
    /// The update it is about, if one was found.
    pub fn update(&self) -> Option<&Rc<Update>> {
        match self {
            Self::Available(update)
            | Self::Downloading { update, .. }
            | Self::Installing(update)
            | Self::InstallFailed { update, .. } => Some(update),
            Self::Unknown | Self::Checking | Self::UpToDate | Self::CheckFailed(_) => None,
        }
    }
}

impl Updater {
    pub fn new(state: Entity<Store<State>>, settings: Entity<Store<Settings>>) -> Self {
        let installed = installed();
        let client = installed.map(|_| {
            let application = format!("{}/{}", crate::NAME, crate::VERSION);
            let channel = match CHANNEL {
                Channel::Stable => updates::Channel::Stable,
                Channel::Nightly => updates::Channel::Nightly,
            };
            Arc::new(Client::new(crate::about::REPOSITORY, channel, &application))
        });
        Self {
            state,
            settings,
            installed,
            client,
            status: Status::Unknown,
            task: None,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Whether this build updates itself: otherwise, nothing about updates is shown.
    pub fn is_supported(&self) -> bool {
        self.installed.is_some()
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// The update to tell the user about, unless they put it off, even after it
    /// failed to install.
    pub fn announced(&self, cx: &gpui::App) -> Option<&Rc<Update>> {
        let skipped = self.state.read(cx).data().updates.skipped;
        match &self.status {
            Status::Available(update) | Status::InstallFailed { update, .. }
                if Some(update.build) == skipped =>
            {
                None
            }
            status => status.update(),
        }
    }

    /// Looks for an update if the user lets it, at most once a day. The fake
    /// update is found and told at each launch, even put off by the last one.
    pub fn check_if_due(&mut self, cx: &mut Context<Self>) {
        if cfg!(feature = "fake-update") {
            store::update(&self.state, cx, |state| state.updates.skipped = None);
            self.check(cx);
            return;
        }
        if !self.settings.read(cx).data().updates.automatic {
            return;
        }
        let checked = self.state.read(cx).data().updates.checked;
        // A date in the future, the clock having moved back, is not trusted.
        let due = checked
            .and_then(|checked| SystemTime::now().duration_since(checked).ok())
            .is_none_or(|since| since >= CHECK_EVERY);
        if due {
            self.check(cx);
        }
    }

    /// Looks for an update now, unless one is being downloaded or installed.
    pub fn check(&mut self, cx: &mut Context<Self>) {
        let (Some(client), Some(installed)) = (self.client.clone(), self.installed) else {
            return;
        };
        if let Status::Checking | Status::Downloading { .. } | Status::Installing(_) = self.status {
            return;
        }
        self.status = Status::Checking;
        cx.notify();
        let checking = cx.background_spawn(async move {
            let checked = manifest(&client).and_then(|manifest| manifest.compare(&installed));
            // What was downloaded before is now installed.
            if let Ok(Check::UpToDate) = checked {
                let _ = std::fs::remove_dir_all(folder());
            }
            checked
        });
        self.task = Some(cx.spawn(async move |updater, cx| {
            let checked = checking.await;
            let _ = updater.update(cx, |updater, cx| {
                updater.status = match checked {
                    Ok(Check::UpToDate) => Status::UpToDate,
                    Ok(Check::Available(update)) => {
                        info!("update {} available", update.version);
                        Status::Available(Rc::new(update))
                    }
                    Err(e) => {
                        warn!("{e}");
                        Status::CheckFailed(e.to_string().into())
                    }
                };
                if !matches!(updater.status, Status::CheckFailed(_)) {
                    store::update(&updater.state, cx, |state| {
                        state.updates.checked = Some(SystemTime::now());
                    });
                }
                cx.notify();
            });
        }));
    }

    /// Downloads the update found, then tells the system to install it.
    pub fn download(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let update = match &self.status {
            Status::Available(update) | Status::InstallFailed { update, .. } => update.clone(),
            Status::Unknown
            | Status::Checking
            | Status::UpToDate
            | Status::CheckFailed(_)
            | Status::Downloading { .. }
            | Status::Installing(_) => return,
        };
        let path = folder().join(format!("visora-{}.{}", update.build.0, extension()));
        self.status = Status::Downloading {
            update: update.clone(),
            progress: 0.0,
        };
        cx.notify();
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = stop.clone();
        let (sender, progress) = async_channel::unbounded();
        let downloading = cx.background_spawn({
            let update = Update::clone(&update);
            let path = path.clone();
            async move {
                // A file there was checked by a download before.
                if path.exists() {
                    return Ok(());
                }
                // Only the last update is kept.
                let _ = std::fs::remove_dir_all(folder());
                let mut shown = 0;
                client.download(&update, &path, |Progress { received, total }| {
                    // In percent, not to redraw for each piece.
                    let percent = (received * 100).checked_div(total).unwrap_or(0);
                    if percent != shown {
                        shown = percent;
                        let _ = sender.try_send(percent as f32 / 100.0);
                    }
                    match stop.load(Ordering::Relaxed) {
                        true => ControlFlow::Break(()),
                        false => ControlFlow::Continue(()),
                    }
                })
            }
        });
        self.task = Some(cx.spawn(async move |updater, cx| {
            // Until the download drops the sender.
            while let Ok(progress) = progress.recv().await {
                let _ = updater.update(cx, |updater, cx| {
                    if let Status::Downloading {
                        progress: shown, ..
                    } = &mut updater.status
                    {
                        *shown = progress;
                        cx.notify();
                    }
                });
            }
            let downloaded = downloading.await;
            let _ = updater.update(cx, |updater, cx| {
                match downloaded {
                    Ok(()) => {
                        updater.status = Status::Installing(update);
                        cx.emit(UpdaterEvent::Downloaded(path));
                    }
                    Err(updates::Error::Stopped) => updater.status = Status::Available(update),
                    Err(e) => {
                        warn!("{e}");
                        updater.status = Status::InstallFailed {
                            update,
                            error: e.to_string().into(),
                        };
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Stops the download going on.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// The system did not install the update: `error` says why, `None` if the user
    /// refused it, which leaves it to install later.
    pub fn not_installed(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        let Some(update) = self.status.update().cloned() else {
            return;
        };
        self.status = match error {
            None => Status::Available(update),
            Some(error) => Status::InstallFailed { update, error },
        };
        cx.notify();
    }

    /// Hides the update found until a newer one comes.
    pub fn skip(&mut self, cx: &mut Context<Self>) {
        let Some(update) = self.status.update() else {
            return;
        };
        let build = update.build;
        store::update(&self.state, cx, |state| state.updates.skipped = Some(build));
        cx.notify();
    }
}

impl EventEmitter<UpdaterEvent> for Updater {}

/// What runs, if it updates itself: a release or a nightly, whose build the
/// justfile gives, or any build with the fake update.
fn installed() -> Option<Installed> {
    let build = if cfg!(feature = "fake-update") {
        // Older than the fake update.
        0
    } else if cfg!(visora_variant = "debug") {
        // The justfile gives it a build too, that of the release.
        return None;
    } else {
        option_env!("VISORA_BUILD")?.parse().ok()?
    };
    Some(Installed {
        build: Build(build),
        platform: Platform::CURRENT?,
        arch: Arch::CURRENT,
    })
}

/// The manifest of the latest build of the channel, or the fake one. Blocks.
fn manifest(client: &Client) -> Result<Manifest, updates::Error> {
    #[cfg(feature = "fake-update")]
    {
        let _ = client;
        Ok(serde_json::from_str(FAKE_MANIFEST)?)
    }
    #[cfg(not(feature = "fake-update"))]
    client.manifest()
}

/// Where the updates are downloaded, emptied at each launch.
fn folder() -> PathBuf {
    crate::paths::cache().join("updates")
}

/// That of the files the system installs.
fn extension() -> &'static str {
    match Platform::CURRENT {
        Some(Platform::Windows) => "exe",
        Some(Platform::Android | Platform::Other) | None => "apk",
    }
}
