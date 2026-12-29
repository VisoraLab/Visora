//! The keys of this device, which others know it by.
//!
//! Two processes cannot be on the network under the same key: the server has
//! the key of the device, the id that the user gives to others, and the app
//! reads the library of others with a key of its own.

use std::fs;
use std::io::Write as _;
use std::path::Path;

use anyhow::{Context as _, ensure};
use log::warn;
use share::SecretKey;

use crate::channel::{CHANNEL, Secret};
use crate::{keychain, paths};

const SERVICE: &str = CHANNEL.keychain_service(Secret::DeviceKey);

/// Which key of this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// That of the server of the library, which others add.
    Server,
    /// That of the app that reads the library of others, which they let in.
    Reader,
}

impl Key {
    /// Its name in the keychain, and of its file: a profile has its own keys,
    /// as another device.
    fn name(self) -> String {
        let name = match self {
            Self::Server => "device",
            Self::Reader => "reader",
        };
        match paths::profile() {
            Some(profile) => format!("{name}-{profile}"),
            None => name.to_owned(),
        }
    }
}

/// The key, made the first time and kept in the keychain. Without a keychain
/// (a server without a session), in a file that only the user can read, in the
/// folder of the state: once there, the file is used. Blocks.
pub fn load(key: Key) -> anyhow::Result<SecretKey> {
    let name = key.name();
    let file = paths::state().join(format!("{name}.key"));
    if file.exists() {
        let hex = fs::read_to_string(&file).context("cannot read the key of this device")?;
        return decode(hex.trim());
    }
    let entry = match keychain::entry(SERVICE, &name) {
        Ok(entry) => entry,
        Err(e) => {
            warn!("no keychain, the key of this device is kept in a file: {e}");
            return kept_in_file(&file);
        }
    };
    match entry.get_password() {
        Ok(hex) => decode(&hex),
        Err(keychain::Error::NoEntry) => {
            let new = SecretKey::generate();
            match entry.set_password(&encode(&new)) {
                Ok(()) => Ok(new),
                Err(e) => {
                    warn!("cannot keep the key of this device in the keychain: {e}");
                    kept_in_file(&file)
                }
            }
        }
        Err(e) => {
            warn!("cannot read the keychain, the key of this device is kept in a file: {e}");
            kept_in_file(&file)
        }
    }
}

/// A new key, written in `file`, which only the user can read.
fn kept_in_file(file: &Path) -> anyhow::Result<SecretKey> {
    let key = SecretKey::generate();
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut options = fs::File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut written = options
        .open(file)
        .context("cannot keep the key of this device")?;
    written.write_all(encode(&key).as_bytes())?;
    Ok(key)
}

fn encode(key: &SecretKey) -> String {
    key.to_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn decode(hex: &str) -> anyhow::Result<SecretKey> {
    ensure!(
        hex.len() == 64 && hex.is_ascii(),
        "the key of this device is damaged"
    );
    let mut bytes = [0; 32];
    for (byte, pair) in bytes.iter_mut().zip(hex.as_bytes().chunks(2)) {
        let pair = std::str::from_utf8(pair)?;
        *byte = u8::from_str_radix(pair, 16).context("the key of this device is damaged")?;
    }
    Ok(SecretKey::from_bytes(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_key_is_the_same_key() {
        let key = SecretKey::generate();
        assert_eq!(decode(&encode(&key)).unwrap().public(), key.public());
        assert!(decode("not hex").is_err());
    }
}
