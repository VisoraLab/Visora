//! What only Java knows on the phone: the `mobile` crate gives it with
//! [`give`] as it starts, for the code shared with the desktop.

use std::path::PathBuf;
use std::sync::OnceLock;

use log::error;

/// The calls into Java that the shared code makes.
pub struct Phone {
    /// The name that the user gave the phone.
    pub device_name: fn() -> Option<String>,
    /// The text in the clipboard, which GPUI cannot reach yet.
    pub pasted_text: fn() -> Option<String>,
    /// Asks the system to let the user choose a subtitle file: the answer
    /// comes later, `None` if the user chose nothing.
    pub pick_subtitles: fn() -> anyhow::Result<async_channel::Receiver<Option<PathBuf>>>,
    /// Opens the camera to read a QR code: its text comes later, `None` if the
    /// user went back.
    pub scan_code: fn() -> anyhow::Result<async_channel::Receiver<Option<String>>>,
    /// Starts the service that shares the library, in a process of its own.
    pub share: fn() -> anyhow::Result<()>,
}

static PHONE: OnceLock<Phone> = OnceLock::new();

/// Gives the calls into Java, once, before the first window.
pub fn give(phone: Phone) {
    if PHONE.set(phone).is_err() {
        error!("the calls into java were given twice");
    }
}

pub fn device_name() -> Option<String> {
    (phone()?.device_name)()
}

pub fn pasted_text() -> Option<String> {
    (phone()?.pasted_text)()
}

pub fn pick_subtitles() -> anyhow::Result<async_channel::Receiver<Option<PathBuf>>> {
    let phone = phone().ok_or_else(|| anyhow::anyhow!("cannot reach java"))?;
    (phone.pick_subtitles)()
}

pub fn scan_code() -> anyhow::Result<async_channel::Receiver<Option<String>>> {
    let phone = phone().ok_or_else(|| anyhow::anyhow!("cannot reach java"))?;
    (phone.scan_code)()
}

pub fn share() -> anyhow::Result<()> {
    let phone = phone().ok_or_else(|| anyhow::anyhow!("cannot reach java"))?;
    (phone.share)()
}

fn phone() -> Option<&'static Phone> {
    let phone = PHONE.get();
    if phone.is_none() {
        error!("the calls into java were not given");
    }
    phone
}
