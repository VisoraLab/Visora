//! The icon of the app in the tray of the system, while the library is shared:
//! the way back to the window once it is closed. Its menu opens the app, stops
//! sharing or quits.
//!
//! Under Linux, it is a StatusNotifierItem on D-Bus (`tray-icon` with `ksni`).
//! Removing it waits for its D-Bus service to stop, and it cannot change
//! thread: it lives on a thread of its own. Windows and macOS want it on the
//! thread of their event loop, that of GPUI. Android has none.

use gpui::App;

/// What the icon says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    /// The devices that read the library now.
    pub connected: usize,
}

/// What the user chose in the tray.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Click {
    /// With the right that Wayland gives to bring a window to the front.
    Open {
        activation_token: Option<String>,
    },
    StopSharing,
    Quit,
}

/// The icon, shown or not.
pub struct Tray {
    shown: Option<Shown>,
    #[cfg(target_os = "linux")]
    updates: std::sync::mpsc::Sender<Update>,
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    built: Option<desktop::Built>,
}

/// Sent to the thread of the icon.
#[cfg(target_os = "linux")]
enum Update {
    Show(Shown, desktop::Picture),
    /// Already shown.
    Say(Shown),
    Hide,
}

impl Tray {
    /// Shows nothing yet. What the user chooses comes on the receiver.
    pub fn start(cx: &mut App) -> (Self, async_channel::Receiver<Click>) {
        let (clicks, clicked) = async_channel::unbounded();
        #[cfg(not(target_os = "android"))]
        desktop::follow(clicks);
        #[cfg(target_os = "android")]
        drop(clicks);
        let _ = cx;
        let tray = Self {
            shown: None,
            #[cfg(target_os = "linux")]
            updates: desktop::spawn(),
            #[cfg(not(any(target_os = "linux", target_os = "android")))]
            built: None,
        };
        (tray, clicked)
    }

    /// Shows the icon with what it says, or removes it (`None`).
    pub fn show(&mut self, shown: Option<Shown>, cx: &App) {
        if shown == self.shown {
            return;
        }
        let before = std::mem::replace(&mut self.shown, shown);
        #[cfg(target_os = "linux")]
        {
            let update = match (shown, before) {
                (Some(shown), Some(_)) => Update::Say(shown),
                (Some(shown), None) => match desktop::picture(cx) {
                    Some(picture) => Update::Show(shown, picture),
                    None => return,
                },
                (None, _) => Update::Hide,
            };
            if self.updates.send(update).is_err() {
                log::warn!("the icon in the tray has stopped");
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        match (shown, &mut self.built) {
            (None, built) => *built = None,
            (Some(shown), Some(built)) => built.say(shown),
            (Some(shown), built) => {
                *built =
                    desktop::picture(cx).and_then(|picture| desktop::Built::new(shown, picture))
            }
        }
        #[cfg(target_os = "android")]
        let _ = (cx, before);
    }
}

#[cfg(not(target_os = "android"))]
mod desktop {
    use gpui::App;
    use log::warn;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    };

    use super::{Click, Shown};

    const OPEN: &str = "open";
    const STOP: &str = "stop";
    const QUIT: &str = "quit";

    /// The icon of the app, in RGBA.
    pub struct Picture {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    }

    /// The icon in the tray, and the line of its menu that changes.
    pub struct Built {
        _icon: TrayIcon,
        status: MenuItem,
    }

    impl Built {
        pub fn new(shown: Shown, picture: Picture) -> Option<Self> {
            let icon = Icon::from_rgba(picture.rgba, picture.width, picture.height)
                .inspect_err(|e| warn!("cannot draw the icon in the tray: {e}"))
                .ok()?;
            let status = MenuItem::new(status(shown), false, None);
            let menu = Menu::new();
            let items = menu.append_items(&[
                &status,
                &PredefinedMenuItem::separator(),
                &MenuItem::with_id(OPEN, format!("Open {}", ui::app_info::NAME), true, None),
                &MenuItem::with_id(STOP, "Stop Sharing", true, None),
                &MenuItem::with_id(QUIT, "Quit", true, None),
            ]);
            if let Err(e) = items {
                warn!("cannot fill the menu of the tray: {e}");
            }
            let tray = TrayIconBuilder::new()
                .with_id(ui::app_info::APP_ID)
                .with_title(crate::window_title())
                .with_tooltip(format!("{} shares the library", crate::window_title()))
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

        pub fn say(&mut self, shown: Shown) {
            self.status.set_text(status(shown));
        }
    }

    /// Sends what the user chooses in the tray to `clicks`, from any thread.
    pub fn follow(clicks: async_channel::Sender<Click>) {
        let menu_clicks = clicks.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            let click = match event.id.0.as_str() {
                OPEN => Click::Open {
                    activation_token: None,
                },
                STOP => Click::StopSharing,
                QUIT => Click::Quit,
                _ => return,
            };
            let _ = menu_clicks.try_send(click);
        })));
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                activation_token,
                ..
            } = event
            {
                let _ = clicks.try_send(Click::Open { activation_token });
            }
        }));
    }

    /// The icon of the app at the size of a tray.
    pub fn picture(cx: &App) -> Option<Picture> {
        let (width, height, mut rgba) = crate::icon_bgra(1.0, cx)?;
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Some(Picture {
            rgba,
            width,
            height,
        })
    }

    /// Starts the thread that holds the icon.
    #[cfg(target_os = "linux")]
    pub fn spawn() -> std::sync::mpsc::Sender<super::Update> {
        let (updates, to_apply) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || {
                let mut built: Option<Built> = None;
                for update in to_apply {
                    match (update, &mut built) {
                        (super::Update::Hide, built) => *built = None,
                        (super::Update::Say(shown), Some(built)) => built.say(shown),
                        (super::Update::Say(_), None) => {} // it could not be shown
                        (super::Update::Show(shown, picture), built) => {
                            *built = Built::new(shown, picture)
                        }
                    }
                }
            });
        if let Err(e) = spawned {
            warn!("cannot show the icon in the tray: {e}");
        }
        updates
    }

    fn status(shown: Shown) -> String {
        match shown.connected {
            0 => "Shared, no device connected".to_owned(),
            1 => "Shared with 1 device".to_owned(),
            n => format!("Shared with {n} devices"),
        }
    }
}
