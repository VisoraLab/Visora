//! The key of this device, which others know it by.

use anyhow::{Context as _, ensure};
use share::SecretKey;

use crate::channel::{CHANNEL, Secret};
use crate::{keychain, paths};

const SERVICE: &str = CHANNEL.keychain_service(Secret::DeviceKey);

/// The key of this device, made the first time and kept in the keychain. A
/// profile has its own: two profiles can run beside each other, as two
/// devices. Blocks.
pub fn load() -> anyhow::Result<SecretKey> {
    let name = match paths::profile() {
        Some(profile) => format!("device-{profile}"),
        None => "device".to_owned(),
    };
    let entry = keychain::entry(SERVICE, &name).context("cannot open the keychain")?;
    match entry.get_password() {
        Ok(hex) => decode(&hex),
        Err(keychain::Error::NoEntry) => {
            let key = SecretKey::generate();
            (entry.set_password(&encode(&key))).context("cannot keep the key of this device")?;
            Ok(key)
        }
        Err(e) => Err(e).context("cannot read the key of this device"),
    }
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
