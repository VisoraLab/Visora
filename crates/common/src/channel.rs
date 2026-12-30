//! Which app this is: the stable one, or the nightly, a second app beside it
//! with its own name, icon and files.

/// The app that was built. The `debug` and `release` variants of the justfile
/// are both the stable one; `nightly` is the other (`build.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Nightly,
}

/// `26.12-release-1a2b3c4`: the release, the variant and the commit (`build.rs`).
pub const VERSION: &str = env!("VISORA_FULL_VERSION");

/// A debug build, which never updates itself and keeps its own secrets.
pub const DEBUG: bool = cfg!(visora_variant = "debug");

pub const CHANNEL: Channel = if cfg!(visora_variant = "nightly") {
    Channel::Nightly
} else {
    Channel::Stable
};

impl Channel {
    /// As the launcher of Android names it: a debug build says so.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Stable if cfg!(visora_variant = "debug") => "Visora Debug",
            Self::Stable => "Visora",
            Self::Nightly => "Visora Nightly",
        }
    }

    /// Also names the launcher and the icon, in `assets/linux`.
    pub const fn app_id(self) -> &'static str {
        match self {
            Self::Stable => "io.github.VisoraLab.Visora",
            Self::Nightly => "io.github.VisoraLab.Visora.Nightly",
        }
    }

    /// The logo, in SVG: the nightly's is yellow, a debug build's purple, as
    /// on Android. The launcher of a debug build on Linux keeps the release's,
    /// the only one installed.
    pub const fn icon(self) -> &'static [u8] {
        match self {
            Self::Stable if cfg!(visora_variant = "debug") => {
                include_bytes!("../../../assets/linux/io.github.VisoraLab.Visora.Debug.svg")
            }
            Self::Stable => include_bytes!("../../../assets/linux/io.github.VisoraLab.Visora.svg"),
            Self::Nightly => {
                include_bytes!("../../../assets/linux/io.github.VisoraLab.Visora.Nightly.svg")
            }
        }
    }

    /// Names the folders of the app in those of the system, so that the two
    /// apps never read each other's files.
    pub const fn folder(self) -> &'static str {
        match self {
            Self::Stable => "visora",
            Self::Nightly => "visora-nightly",
        }
    }

    /// Names the secrets of the app in the keychain. A debug build has its own,
    /// so as never to touch those of the installed app.
    pub const fn keychain_service(self, secret: Secret) -> &'static str {
        match (self, secret) {
            (Self::Stable, Secret::OpenSubtitles) if cfg!(visora_variant = "debug") => {
                "io.github.VisoraLab.Visora.Debug.opensubtitles"
            }
            (Self::Stable, Secret::OpenSubtitles) => "io.github.VisoraLab.Visora.opensubtitles",
            (Self::Nightly, Secret::OpenSubtitles) => {
                "io.github.VisoraLab.Visora.Nightly.opensubtitles"
            }
            (Self::Stable, Secret::DeviceKey) if cfg!(visora_variant = "debug") => {
                "io.github.VisoraLab.Visora.Debug.device"
            }
            (Self::Stable, Secret::DeviceKey) => "io.github.VisoraLab.Visora.device",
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
