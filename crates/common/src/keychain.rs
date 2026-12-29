//! The keychain of the system, where the secrets of the app are kept: never in
//! a file.

#[cfg(not(target_os = "android"))]
pub use keyring::{Entry, Error, Result};
#[cfg(target_os = "android")]
pub use keyring_core::{Entry, Error, Result};

/// The name of the store of this process, under Android.
#[cfg(target_os = "android")]
static STORE_NAME: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// The secret `name` of `service`. Blocks.
#[cfg(not(target_os = "android"))]
pub fn entry(service: &str, name: &str) -> Result<Entry> {
    keyring::Entry::new(service, name)
}

/// Keeps the secrets of this process in the store `name`, under Android: a
/// file of its own, as two processes that write the same preferences lose what
/// the other wrote. To be called before any secret is read, always with the
/// same name; without it, the store is `default`.
#[cfg(target_os = "android")]
pub fn use_store(name: &'static str) {
    if STORE_NAME.set(name).is_err() && STORE_NAME.get() != Some(&name) {
        log::warn!("the store of passwords was already chosen");
    }
}

/// The secret `name` of `service`, in the encrypted preferences of the app.
/// Blocks.
#[cfg(target_os = "android")]
pub fn entry(service: &str, name: &str) -> Result<Entry> {
    static STORE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        let name = STORE_NAME.get().copied().unwrap_or("default");
        let configuration = std::collections::HashMap::from([("name", name)]);
        android_native_keyring_store::Store::new_with_configuration(&configuration)
            .inspect_err(|e| log::warn!("cannot open the store of passwords: {e}"))
            .map(|store| keyring_core::set_default_store(store))
            .is_ok()
    });
    if !*STORE {
        return Err(keyring_core::Error::NoDefaultStore);
    }
    keyring_core::Entry::new(service, name)
}
