//! The icon of the server in the tray of the system, when the app started it:
//! the way back to the app once it is closed. Its menu opens the app, locks the
//! screen and turns it off while the machine stays awake, or stops sharing. Its
//! tooltip says how many devices are connected, and so does the first line of the
//! menu under Linux, where GNOME shows no tooltip.
//!
//! It cannot change thread: it lives on a thread of its own. Under Linux, it is
//! a StatusNotifierItem on D-Bus (`tray-icon` with `ksni`), and removing it waits
//! for its D-Bus service to stop. Under Windows, its thread handles the messages
//! of its window (`message_loop`), and it is removed before the server ends, or
//! it would stay in the tray until the mouse goes over it.

#[cfg(windows)]
mod message_loop;

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
#[cfg(windows)]
use std::time::Duration;

use common::language::Language;
use common::launch::{self, Program};
use common::paths;
use common::sharing::server::{Ask, Status};
use common::variant::VARIANT;
use i18n::tr;
use log::warn;
use resvg::{tiny_skia, usvg};
#[cfg(target_os = "linux")]
use tray_icon::menu::PredefinedMenuItem;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// The size of the icon, in pixels.
const SIZE: u32 = 64;
const OPEN: &str = "open";
const STOP: &str = "stop";
const LOCK: &str = "lock";
/// How long the server waits for its icon to be removed: an open menu holds it.
#[cfg(windows)]
const REMOVAL: Duration = Duration::from_secs(1);

/// What the icon says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shown {
    /// The devices that read the library now.
    connected: usize,
    /// That of the texts, which [`tr!`] already writes in: here so that another one is a change.
    language: Option<Language>,
}

/// The icon, on its thread.
pub struct Tray {
    shown: Option<Shown>,
    language: Option<Language>,
    /// The icon is removed once it is dropped.
    updates: Option<Sender<Shown>>,
    #[cfg(windows)]
    thread: Option<IconThread>,
}

/// The thread of the icon under Windows.
#[cfg(windows)]
struct IconThread {
    waker: message_loop::Waker,
    /// Disconnected once the icon is removed.
    ended: Receiver<()>,
}

/// The icon in the tray, and the lines of its menu. Windows has none for the
/// status: it greys one that does nothing, and highlights it all the same.
struct Built {
    icon: TrayIcon,
    open: MenuItem,
    lock: MenuItem,
    stop: MenuItem,
    #[cfg(target_os = "linux")]
    status: MenuItem,
}

impl Tray {
    /// Shows nothing yet. What the user asks the server comes on the receiver;
    /// the app is opened by the tray itself.
    pub fn start() -> (Self, async_channel::Receiver<Ask>) {
        let (asks, asked) = async_channel::unbounded();
        follow(asks);
        let (updates, to_apply) = mpsc::channel::<Shown>();
        #[cfg(windows)]
        let (ready, prepared) = mpsc::channel();
        let spawned = thread::Builder::new().name("tray".into()).spawn(move || {
            #[cfg(windows)]
            let _ended = {
                let (ending, ended) = mpsc::channel::<()>();
                let waker = message_loop::prepare();
                let _ = ready.send(IconThread { waker, ended });
                ending
            };
            keep(&to_apply);
        });
        if let Err(e) = spawned {
            warn!("cannot show the icon in the tray: {e}");
        }
        let tray = Self {
            shown: None,
            language: None,
            updates: Some(updates),
            // At once, or never if the thread did not start.
            #[cfg(windows)]
            thread: prepared.recv().ok(),
        };
        (tray, asked)
    }
}

impl Tray {
    fn update(&mut self, shown: Shown) {
        if self.shown == Some(shown) {
            return;
        }
        self.shown = Some(shown);
        let sent = (self.updates.as_ref()).is_some_and(|updates| updates.send(shown).is_ok());
        if !sent {
            warn!("the icon in the tray has stopped");
        }
        #[cfg(windows)]
        if let Some(thread) = &self.thread {
            thread.waker.wake();
        }
    }
}

#[cfg(windows)]
impl Drop for Tray {
    fn drop(&mut self) {
        self.updates = None;
        if let Some(IconThread { waker, ended }) = &self.thread {
            waker.wake();
            let _ = ended.recv_timeout(REMOVAL);
        }
    }
}

impl ::server::Show for Tray {
    /// Shows the icon, with what it says.
    fn show(&mut self, status: &Status) {
        self.update(Shown {
            connected: status.connected.len(),
            language: self.language,
        });
    }

    fn speak(&mut self, language: Option<Language>) {
        i18n::choose(language.map(Language::code));
        self.language = language;
        if let Some(shown) = self.shown {
            self.update(Shown { language, ..shown });
        }
    }
}

impl Built {
    /// Shows the icon the first time, then changes what it says.
    fn apply(built: &mut Option<Self>, shown: Shown) {
        match built {
            Some(built) => {
                if let Err(e) = built.icon.set_tooltip(Some(tooltip(shown))) {
                    warn!("cannot change the tooltip of the tray: {e}");
                }
                built.open.set_text(open_text());
                built.lock.set_text(tr!("tray-lock"));
                built.stop.set_text(tr!("sharing-stop"));
                #[cfg(target_os = "linux")]
                built.status.set_text(status(shown));
            }
            None => *built = Self::new(shown),
        }
    }

    fn new(shown: Shown) -> Option<Self> {
        let (rgba, width, height) = picture()?;
        let icon = Icon::from_rgba(rgba, width, height)
            .inspect_err(|e| warn!("cannot draw the icon in the tray: {e}"))
            .ok()?;
        let menu = Menu::new();
        #[cfg(target_os = "linux")]
        let status = MenuItem::new(status(shown), false, None);
        let open = MenuItem::with_id(OPEN, open_text(), true, None);
        let lock = MenuItem::with_id(LOCK, tr!("tray-lock"), true, None);
        let stop = MenuItem::with_id(STOP, tr!("sharing-stop"), true, None);
        let items = menu.append_items(&[
            #[cfg(target_os = "linux")]
            &status,
            #[cfg(target_os = "linux")]
            &PredefinedMenuItem::separator(),
            &open,
            &lock,
            &stop,
        ]);
        if let Err(e) = items {
            warn!("cannot fill the menu of the tray: {e}");
        }
        let tray = TrayIconBuilder::new()
            .with_id(VARIANT.app_id())
            .with_title(title())
            .with_tooltip(tooltip(shown))
            .with_icon(icon)
            .with_menu(Box::new(menu))
            // It opens the app, and the right one the menu.
            .with_menu_on_left_click(false)
            .build()
            .inspect_err(|e| warn!("cannot show the icon in the tray: {e}"))
            .ok()?;
        Some(Self {
            icon: tray,
            open,
            lock,
            stop,
            #[cfg(target_os = "linux")]
            status,
        })
    }
}

/// Keeps the icon as the server says on `to_apply`, until it is disconnected.
#[cfg(target_os = "linux")]
fn keep(to_apply: &Receiver<Shown>) {
    let mut built = None;
    for shown in to_apply {
        Built::apply(&mut built, shown);
    }
}

/// Keeps the icon as the server says on `to_apply`, until it is disconnected.
#[cfg(windows)]
fn keep(to_apply: &Receiver<Shown>) {
    use std::ops::ControlFlow;
    use std::sync::mpsc::TryRecvError;

    let mut built = None;
    message_loop::run(|| {
        loop {
            match to_apply.try_recv() {
                Ok(shown) => Built::apply(&mut built, shown),
                Err(TryRecvError::Empty) => return ControlFlow::Continue(()),
                Err(TryRecvError::Disconnected) => return ControlFlow::Break(()),
            }
        }
    });
}

/// Opens the app, or sends to `asks` what the user asks the server in the
/// tray, from any thread.
fn follow(asks: async_channel::Sender<Ask>) {
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        match event.id.0.as_str() {
            OPEN => open_app(None),
            LOCK => ::server::screen::lock(),
            STOP => {
                let _ = asks.try_send(Ask::Stop);
            }
            _ => {}
        }
    })));
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            activation_token,
            ..
        } = event
        {
            open_app(activation_token);
        }
    }));
}

/// With the right that Wayland gives to bring a window to the front.
fn open_app(activation_token: Option<String>) {
    let env: Vec<_> = (activation_token.into_iter())
        .map(|token| ("XDG_ACTIVATION_TOKEN", token))
        .collect();
    if let Err(e) = launch::start(Program::App, &[], &env) {
        warn!("{e:#}");
    }
}

/// The icon of the app, in RGBA, with its width and height.
fn picture() -> Option<(Vec<u8>, u32, u32)> {
    let options = usvg::Options::default();
    let tree = usvg::Tree::from_data(VARIANT.icon(), &options, &usvg::Resolvers::default())
        .inspect_err(|e| warn!("cannot read the icon: {e}"))
        .ok()?;
    let scale = SIZE as f32 / tree.size().width().max(tree.size().height());
    let mut pixmap = tiny_skia::Pixmap::new(SIZE, SIZE)?;
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let rgba = (pixmap.pixels().iter())
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    Some((rgba, SIZE, SIZE))
}

/// That of the app, with the profile, to tell it apart from the others.
fn title() -> String {
    match paths::profile() {
        Some(profile) => format!("{} ({profile})", VARIANT.name()),
        None => VARIANT.name().to_owned(),
    }
}

fn open_text() -> String {
    tr!("tray-open", name = VARIANT.name())
}

fn tooltip(shown: Shown) -> String {
    format!("{}\n{}", title(), status(shown))
}

fn status(shown: Shown) -> String {
    match shown.connected {
        0 => tr!("tray-unread"),
        n => tr!("tray-read", count = n),
    }
}
