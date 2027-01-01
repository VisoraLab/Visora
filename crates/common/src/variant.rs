//! Which app this is: a debug build, the release, or the nightly, each with its
//! own name, icon and secrets, so that they run side by side.

/// The variant the justfile built (`build.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// Built by a developer: it never updates itself.
    Debug,
    Release,
    /// A release build beside the release, with its own id and files.
    Nightly,
}

/// `26.12-release-1a2b3c4`: the release, the variant and the commit (`build.rs`).
pub const VERSION: &str = env!("VISORA_FULL_VERSION");

pub const VARIANT: Variant = if cfg!(visora_variant = "debug") {
    Variant::Debug
} else if cfg!(visora_variant = "nightly") {
    Variant::Nightly
} else {
    Variant::Release
};

impl Variant {
    /// As the launcher of Android names it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Debug => "Visora Debug",
            Self::Release => "Visora",
            Self::Nightly => "Visora Nightly",
        }
    }

    /// What tells it from the release, in a name that the others see.
    pub const fn tag(self) -> Option<&'static str> {
        match self {
            Self::Debug => Some("Debug"),
            Self::Release => None,
            Self::Nightly => Some("Nightly"),
        }
    }

    /// Also names the launcher and the icon, in `assets/linux`. A debug build
    /// has the release's: on Linux, its launcher is the only one installed, and
    /// the desktop finds the icon of a window by this id. Not on Windows, where
    /// the taskbar would show the icon of the installed release instead of its own.
    pub const fn app_id(self) -> &'static str {
        match self {
            Self::Debug if cfg!(windows) => "io.github.VisoraLab.Visora.Debug",
            Self::Debug | Self::Release => "io.github.VisoraLab.Visora",
            Self::Nightly => "io.github.VisoraLab.Visora.Nightly",
        }
    }

    /// The logo, in SVG, of the color of the Android launcher's icon: purple
    /// for a debug build, yellow for the nightly.
    pub const fn icon(self) -> &'static [u8] {
        match self {
            Self::Debug => {
                include_bytes!("../../../assets/linux/io.github.VisoraLab.Visora.Debug.svg")
            }
            Self::Release => include_bytes!("../../../assets/linux/io.github.VisoraLab.Visora.svg"),
            Self::Nightly => {
                include_bytes!("../../../assets/linux/io.github.VisoraLab.Visora.Nightly.svg")
            }
        }
    }

    /// Names the folders of the app in those of the system, so that the release
    /// and the nightly never read each other's files. A debug build has its own
    /// elsewhere (`paths.rs`).
    pub const fn folder(self) -> &'static str {
        match self {
            Self::Debug | Self::Release => "visora",
            Self::Nightly => "visora-nightly",
        }
    }

    /// The builds it updates to, if it updates itself.
    pub const fn update_channel(self) -> Option<updates::Channel> {
        match self {
            Self::Debug => None,
            Self::Release => Some(updates::Channel::Stable),
            Self::Nightly => Some(updates::Channel::Nightly),
        }
    }

    /// Names the secrets of the app in the keychain. A debug build has its own,
    /// so as never to touch those of the installed app.
    pub const fn keychain_service(self, secret: Secret) -> &'static str {
        match (self, secret) {
            (Self::Debug, Secret::OpenSubtitles) => {
                "io.github.VisoraLab.Visora.Debug.opensubtitles"
            }
            (Self::Release, Secret::OpenSubtitles) => "io.github.VisoraLab.Visora.opensubtitles",
            (Self::Nightly, Secret::OpenSubtitles) => {
                "io.github.VisoraLab.Visora.Nightly.opensubtitles"
            }
            (Self::Debug, Secret::DeviceKey) => "io.github.VisoraLab.Visora.Debug.device",
            (Self::Release, Secret::DeviceKey) => "io.github.VisoraLab.Visora.device",
            (Self::Nightly, Secret::DeviceKey) => "io.github.VisoraLab.Visora.Nightly.device",
        }
    }
}

/// What the app keeps in the keychain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Secret {
    /// The password of the OpenSubtitles account.
    OpenSubtitles,
    /// The key that tells this device from others, to share the library.
    DeviceKey,
}
