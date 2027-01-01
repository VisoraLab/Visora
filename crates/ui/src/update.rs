//! The new builds of the application, from its GitHub releases: looked for once a
//! day at launch, or when the user asks, then downloaded, by itself if the system
//! lets it ([`UpdaterEvent::Found`]). Installing one waits for the user, and is
//! left to each system ([`Updater::install`]).

pub mod popup;

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use common::settings::Settings;
use common::state::State;
use common::variant::VARIANT;
use gpui::{AppContext as _, Context, Entity, EventEmitter, SharedString, Task};
use i18n::tr;
use log::{info, warn};
use updates::{Arch, Build, Check, Client, Installed, Platform, Progress, Update};

use crate::store::{self, Store};

/// How long a check is trusted before the next launch looks again.
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// What the feature `fake-update` reads instead of the releases: the server of
/// `just fake-update` on the computer, which `adb reverse` brings to the phone.
/// Its port is also `fake-update-port` of the justfile.
const FAKE_MANIFEST: &str = "http://127.0.0.1:8899/update.json";

/// What the application knows of a newer build.
#[derive(Debug, Clone)]
pub enum Status {
    /// Not looked for since the launch.
    Unknown,
    Checking,
    UpToDate,
    /// Why it could not find out.
    CheckFailed(SharedString),
    /// Found, not downloaded yet.
    Available(Rc<Update>),
    /// From 0 to 1.
    Downloading {
        update: Rc<Update>,
        progress: f32,
    },
    /// It can be tried again.
    DownloadFailed {
        update: Rc<Update>,
        error: SharedString,
    },
    /// Its file is whole and checked, for the user to install.
    Ready {
        update: Rc<Update>,
        path: PathBuf,
    },
    /// Given to the system, which replaces the application.
    Installing {
        update: Rc<Update>,
        path: PathBuf,
    },
    /// The file is kept, to try again.
    InstallFailed {
        update: Rc<Update>,
        path: PathBuf,
        error: SharedString,
    },
}

pub enum UpdaterEvent {
    /// An update was found and not downloaded before: the system says whether to
    /// download it now ([`Updater::download`]), or to wait for the user.
    Found,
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
            | Self::DownloadFailed { update, .. }
            | Self::Ready { update, .. }
            | Self::Installing { update, .. }
            | Self::InstallFailed { update, .. } => Some(update),
            Self::Unknown | Self::Checking | Self::UpToDate | Self::CheckFailed(_) => None,
        }
    }

    /// What the settings show of it, in a word or two: without the version, as that of
    /// a nightly is long.
    pub fn label(&self) -> Option<SharedString> {
        Some(match self {
            Self::Unknown => return None,
            Self::Checking => tr!("update-checking").into(),
            Self::UpToDate => tr!("update-up-to-date").into(),
            Self::CheckFailed(_) => tr!("update-failed").into(),
            Self::Available(_) | Self::DownloadFailed { .. } => tr!("update-available").into(),
            Self::Downloading { progress, .. } => {
                tr!("update-downloading", percent = percent(*progress)).into()
            }
            Self::Ready { .. } | Self::InstallFailed { .. } => tr!("update-ready").into(),
            Self::Installing { .. } => tr!("update-installing").into(),
        })
    }
}

/// From 0 to 1, without decimals.
fn percent(progress: f32) -> String {
    format!("{:.0}", progress * 100.0)
}

impl Updater {
    pub fn new(state: Entity<Store<State>>, settings: Entity<Store<Settings>>) -> Self {
        let installed = installed();
        let client = installed.and_then(|_| {
            let application = format!("{}/{}", crate::app_info::NAME, crate::app_info::VERSION);
            if cfg!(feature = "fake-update") {
                return Some(Arc::new(Client::with_manifest(
                    FAKE_MANIFEST.into(),
                    &application,
                )));
            }
            Some(Arc::new(Client::new(
                crate::app_info::REPOSITORY,
                VARIANT.update_channel()?,
                &application,
            )))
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
    /// failed. One being downloaded or installed is always told.
    pub fn announced(&self, cx: &gpui::App) -> Option<&Rc<Update>> {
        let skipped = self.state.read(cx).data().updates.skipped;
        match &self.status {
            Status::Available(update)
            | Status::DownloadFailed { update, .. }
            | Status::Ready { update, .. }
            | Status::InstallFailed { update, .. }
                if Some(update.build) == skipped =>
            {
                None
            }
            status => status.update(),
        }
    }

    /// Looks for an update if the user lets it, at most once a day. The fake
    /// update is found, told and downloaded again at each launch, even put off
    /// by the last one.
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
        if let Status::Checking | Status::Downloading { .. } | Status::Installing { .. } =
            self.status
        {
            return;
        }
        self.status = Status::Checking;
        cx.notify();
        let checking = cx.background_spawn(async move {
            let checked = client.check(&installed);
            // What was downloaded before is now installed, or the fake update,
            // to be downloaded again.
            if cfg!(feature = "fake-update") || matches!(checked, Ok(Check::UpToDate)) {
                let _ = std::fs::remove_dir_all(folder());
            }
            // A file there was checked by a download before.
            checked.map(|check| match check {
                Check::Available(update) => {
                    let path = file(&update);
                    let downloaded = path.exists();
                    (Check::Available(update), downloaded.then_some(path))
                }
                Check::UpToDate => (Check::UpToDate, None),
            })
        });
        self.task = Some(cx.spawn(async move |updater, cx| {
            let checked = checking.await;
            let _ = updater.update(cx, |updater, cx| {
                updater.status = match checked {
                    Ok((Check::UpToDate, _)) => Status::UpToDate,
                    Ok((Check::Available(update), Some(path))) => {
                        info!("update {} already downloaded", update.version);
                        Status::Ready {
                            update: Rc::new(update),
                            path,
                        }
                    }
                    Ok((Check::Available(update), None)) => {
                        info!("update {} available", update.version);
                        cx.emit(UpdaterEvent::Found);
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

    /// Downloads the update found, which is then ready to install.
    pub fn download(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let update = match &self.status {
            Status::Available(update) | Status::DownloadFailed { update, .. } => update.clone(),
            Status::Unknown
            | Status::Checking
            | Status::UpToDate
            | Status::CheckFailed(_)
            | Status::Downloading { .. }
            | Status::Ready { .. }
            | Status::Installing { .. }
            | Status::InstallFailed { .. } => return,
        };
        let path = file(&update);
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
                // Only the last update is kept, with what a download of it left.
                keep_only(&path);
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
                        info!("update {} downloaded", update.version);
                        updater.status = Status::Ready { update, path };
                    }
                    Err(updates::Error::Stopped) => updater.status = Status::Available(update),
                    Err(e) => {
                        warn!("{e}");
                        updater.status = Status::DownloadFailed {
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

    /// The file of the update downloaded, for the system to install, which is then
    /// told as being installed. `None` if it is not ready.
    pub fn install(&mut self, cx: &mut Context<Self>) -> Option<PathBuf> {
        let (Status::Ready { update, path } | Status::InstallFailed { update, path, .. }) =
            &self.status
        else {
            return None;
        };
        let (update, path) = (update.clone(), path.clone());
        self.status = Status::Installing {
            update,
            path: path.clone(),
        };
        cx.notify();
        Some(path)
    }

    /// The system did not install the update: `error` says why, `None` if the user
    /// refused it, which leaves it to install later.
    pub fn not_installed(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        let (Status::Ready { update, path }
        | Status::Installing { update, path }
        | Status::InstallFailed { update, path, .. }) = &self.status
        else {
            return;
        };
        let (update, path) = (update.clone(), path.clone());
        self.status = match error {
            None => Status::Ready { update, path },
            Some(error) => Status::InstallFailed {
                update,
                path,
                error,
            },
        };
        cx.notify();
    }

    /// Hides the update found until a newer one comes.
    pub fn skip(&mut self, cx: &mut Context<Self>) {
        let Some(update) = self.status.update() else {
            return;
        };
        let build = update.build;
        store::update(&self.state, cx, move |state| {
            state.updates.skipped = Some(build)
        });
        cx.notify();
    }
}

impl EventEmitter<UpdaterEvent> for Updater {}

/// What runs, if it updates itself (`Variant::update_channel`), whose build
/// the justfile gives, or any build with the fake update.
fn installed() -> Option<Installed> {
    let build = if cfg!(feature = "fake-update") {
        // Older than the fake update.
        0
    } else if VARIANT.update_channel().is_none() {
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

/// Where the updates are downloaded: only the last one is kept, until it is
/// installed.
fn folder() -> PathBuf {
    common::paths::cache().join("updates")
}

/// Removes from [`folder`] all but `path` and what a download of it left.
fn keep_only(path: &Path) {
    let partial = path.with_extension("part");
    let Ok(entries) = std::fs::read_dir(folder()) else {
        return;
    };
    for entry in entries.flatten() {
        let other = entry.path();
        if other != path && other != partial {
            let _ = std::fs::remove_file(&other).or_else(|_| std::fs::remove_dir_all(&other));
        }
    }
}

/// Where `update` is downloaded.
fn file(update: &Update) -> PathBuf {
    folder().join(format!("visora-{}.{}", update.build.0, extension()))
}

/// That of the files the system installs.
fn extension() -> &'static str {
    match Platform::CURRENT {
        Some(Platform::Windows) => "exe",
        Some(Platform::Android | Platform::Other) | None => "apk",
    }
}
