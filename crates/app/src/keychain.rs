//! The keychain of the system, where the secrets of the app are kept: never in
//! a file.

#[cfg(not(target_os = "android"))]
pub use keyring::{Entry, Error, Result};
#[cfg(target_os = "android")]
pub use keyring_core::{Entry, Error, Result};

/// The secret `name` of `service`. Blocks.
#[cfg(not(target_os = "android"))]
pub fn entry(service: &str, name: &str) -> Result<Entry> {
    keyring::Entry::new(service, name)
}

/// The secret `name` of `service`, in the encrypted preferences of the app.
/// Blocks.
#[cfg(target_os = "android")]
pub fn entry(service: &str, name: &str) -> Result<Entry> {
    static STORE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        android_native_keyring_store::Store::new()
            .inspect_err(|e| log::warn!("cannot open the store of passwords: {e}"))
            .map(|store| keyring_core::set_default_store(store))
            .is_ok()
    });
    if !*STORE {
        return Err(keyring_core::Error::NoDefaultStore);
    }
    keyring_core::Entry::new(service, name)
}
