//! The icon of the server in the tray of the system, when the app started it:
//! the way back to the app once it is closed. Its menu opens the app, turns the
//! screen and turns it off while the machine stays awake, or stops sharing.
//!
//! A StatusNotifierItem on D-Bus (`tray-icon` with `ksni`). Removing it waits
//! for its D-Bus service to stop, and it cannot change thread: it lives on a
//! thread of its own.

use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread;

use common::channel::CHANNEL;
use common::launch::{self, Program};
use common::paths;
use common::sharing::server::{Ask, Status};
use log::warn;
use resvg::{tiny_skia, usvg};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// The size of the icon, in pixels.
const SIZE: u32 = 64;
const OPEN: &str = "open";
const STOP: &str = "stop";
const LOCK: &str = "lock";

/// What the icon says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shown {
    /// The devices that read the library now.
    connected: usize,
}

/// The icon, on its thread.
pub struct Tray {
    shown: Option<Shown>,
    updates: Sender<Shown>,
}

/// The icon in the tray, and the line of its menu that changes.
struct Built {
    _icon: TrayIcon,
    status: MenuItem,
}

impl Tray {
    /// Shows nothing yet. What the user asks the server comes on the receiver;
    /// the app is opened by the tray itself.
    pub fn start() -> (Self, async_channel::Receiver<Ask>) {
        let (asks, asked) = async_channel::unbounded();
        follow(asks);
        let (updates, to_apply) = mpsc::channel::<Shown>();
        let spawned = thread::Builder::new().name("tray".into()).spawn(move || {
            let mut built: Option<Built> = None;
            for shown in to_apply {
                match &mut built {
                    Some(built) => built.status.set_text(status(shown)),
                    None => built = Built::new(shown),
                }
            }
        });
        if let Err(e) = spawned {
            warn!("cannot show the icon in the tray: {e}");
        }
        let tray = Self {
            shown: None,
            updates,
        };
        (tray, asked)
    }
}

impl ::server::Show for Tray {
    /// Shows the icon, with what it says.
    fn show(&mut self, status: &Status) {
        let shown = Shown {
            connected: status.connected.len(),
        };
        if self.shown == Some(shown) {
            return;
        }
        self.shown = Some(shown);
        if self.updates.send(shown).is_err() {
            warn!("the icon in the tray has stopped");
        }
    }
}

impl Built {
    fn new(shown: Shown) -> Option<Self> {
        let (rgba, width, height) = picture()?;
        let icon = Icon::from_rgba(rgba, width, height)
            .inspect_err(|e| warn!("cannot draw the icon in the tray: {e}"))
            .ok()?;
        let status = MenuItem::new(status(shown), false, None);
        let menu = Menu::new();
        let items = menu.append_items(&[
            &status,
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(OPEN, format!("Open {}", CHANNEL.name()), true, None),
            &MenuItem::with_id(LOCK, "Lock and Turn Off the Screen", true, None),
            &MenuItem::with_id(STOP, "Stop Sharing", true, None),
        ]);
        if let Err(e) = items {
            warn!("cannot fill the menu of the tray: {e}");
        }
        let tray = TrayIconBuilder::new()
            .with_id(CHANNEL.app_id())
            .with_title(title())
            .with_tooltip(format!("{} shares the library", title()))
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .build()
            .inspect_err(|e| warn!("cannot show the icon in the tray: {e}"))
            .ok()?;
        Some(Self {
            _icon: tray,
            status,
        })
    }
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
    let tree = usvg::Tree::from_data(CHANNEL.icon(), &options, &usvg::Resolvers::default())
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
        Some(profile) => format!("{} ({profile})", CHANNEL.name()),
        None => CHANNEL.name().to_owned(),
    }
}

fn status(shown: Shown) -> String {
    match shown.connected {
        0 => "Shared, no device connected".to_owned(),
        1 => "Shared with 1 device".to_owned(),
        n => format!("Shared with {n} devices"),
    }
}
