//! What the application is: its name, its version, its logo, where it is made.

use std::sync::{Arc, LazyLock};

use common::variant::VARIANT;
use gpui::{Image, ImageFormat};
use i18n::tr;

pub const NAME: &str = VARIANT.name();
/// `26.12-release-1a2b3c4`: the release, the variant and the commit.
pub const VERSION: &str = common::variant::VERSION;
/// Also names the launcher and the icon, in `assets/linux`.
pub const APP_ID: &str = VARIANT.app_id();
pub const ICON: &[u8] = VARIANT.icon();

/// Where the application is made.
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

pub const LICENSE: &str = env!("CARGO_PKG_LICENSE");

/// What the application does, in a few words.
pub fn description() -> String {
    tr!("app-description")
}

/// The text of the license, on the web.
pub fn license_url() -> String {
    format!("{REPOSITORY}/blob/main/LICENSE")
}

/// Where the user reports a bug.
pub fn issues_url() -> String {
    format!("{REPOSITORY}/issues")
}

pub static LOGO: LazyLock<Arc<Image>> =
    LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::SVG, ICON.to_vec())));
