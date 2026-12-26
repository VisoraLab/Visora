//! The OpenSubtitles account of the user, so that downloads count on it.
//!
//! The name is remembered in the state, the password in the keychain of the
//! system, and the session only while the application runs. Every function
//! that talks to OpenSubtitles or to the keychain blocks.

use std::sync::Mutex;

use gpui::SharedString;
use log::warn;
use opensubtitles::{Rights, Session};

use super::client;
use crate::channel::CHANNEL;

/// What an account changes, as OpenSubtitles counts.
pub const LIMITS: &str = "5 downloads a day without an account, 20 with a free one";

/// Names the passwords of Visora in the keychain: the nightly and a debug build
/// have their own account.
const SERVICE: &str = CHANNEL.keychain_service();

/// Who is signed in, and their session once it is open.
struct Account {
    username: String,
    session: Option<Session>,
}

static ACCOUNT: Mutex<Option<Account>> = Mutex::new(None);

/// What came of signing in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignedIn {
    pub rights: Rights,
    /// The password is in the keychain: no need to type it again.
    pub kept: bool,
}

/// To be called when the application starts, with the user remembered in the
/// state. Nothing is sent before a download.
pub fn remember(username: Option<String>) {
    let account = username.map(|username| Account {
        username,
        session: None,
    });
    *lock() = account;
}

/// Opens a session, and keeps the password in the keychain. Blocks.
pub fn sign_in(username: &str, password: &str) -> Result<SignedIn, SharedString> {
    let session = (client()?.sign_in(username, password)).map_err(|e| e.to_string())?;
    let rights = session.rights;
    let kept = keychain(username)
        .and_then(|entry| entry.set_password(password))
        .inspect_err(|e| warn!("cannot keep the opensubtitles password: {e}"))
        .is_ok();
    *lock() = Some(Account {
        username: username.to_owned(),
        session: Some(session),
    });
    Ok(SignedIn { rights, kept })
}

/// Closes the session and forgets the password. Blocks.
pub fn sign_out() {
    let Some(Account { username, session }) = lock().take() else {
        return;
    };
    if let (Some(session), Ok(client)) = (session, client()) {
        let _ = (client.sign_out(&session)).inspect_err(|e| warn!("{e}"));
    }
    let deleted = keychain(&username).and_then(|entry| entry.delete_credential());
    if let Err(e) = deleted {
        warn!("cannot forget the opensubtitles password: {e}");
    }
}

/// The session to download with, `None` if nobody signed in. Opened with the
/// password of the keychain if there is none yet, or if `renew`. Blocks.
pub fn session(renew: bool) -> Result<Option<Session>, SharedString> {
    let username = match lock().as_ref() {
        None => return Ok(None),
        Some(Account {
            session: Some(session),
            ..
        }) if !renew => return Ok(Some(session.clone())),
        Some(account) => account.username.clone(),
    };
    let password = keychain(&username)
        .and_then(|entry| entry.get_password())
        .map_err(|e| {
            warn!("cannot read the opensubtitles password: {e}");
            "Sign in to OpenSubtitles again, in the settings"
        })?;
    let session = (client()?.sign_in(&username, &password)).map_err(|e| e.to_string())?;
    if let Some(account) = lock()
        .as_mut()
        .filter(|account| account.username == username)
    {
        account.session = Some(session.clone());
    }
    Ok(Some(session))
}

/// How many files the account may still download today, `None` if nobody
/// signed in or if it is not told. Does not count as a download. Blocks.
pub fn remaining() -> Result<Option<u32>, SharedString> {
    let Some(open) = session(false)? else {
        return Ok(None);
    };
    let client = client()?;
    let remaining = match client.remaining(&open) {
        Err(opensubtitles::Error::SessionExpired) => match session(true)? {
            Some(renewed) => client.remaining(&renewed),
            None => return Ok(None),
        },
        remaining => remaining,
    };
    remaining.map_err(|e| e.to_string().into())
}

/// Who signed in, if someone did.
pub fn username() -> Option<String> {
    lock().as_ref().map(|account| account.username.clone())
}

#[cfg(not(target_os = "android"))]
fn keychain(username: &str) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, username)
}

/// The password of `username`, in the encrypted preferences of the app.
#[cfg(target_os = "android")]
fn keychain(username: &str) -> keyring_core::Result<keyring_core::Entry> {
    static STORE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        android_native_keyring_store::Store::new()
            .inspect_err(|e| warn!("cannot open the store of passwords: {e}"))
            .map(|store| keyring_core::set_default_store(store))
            .is_ok()
    });
    if !*STORE {
        return Err(keyring_core::Error::NoDefaultStore);
    }
    keyring_core::Entry::new(SERVICE, username)
}

/// Nothing is left half changed under the lock: it cannot be poisoned for long.
fn lock() -> std::sync::MutexGuard<'static, Option<Account>> {
    ACCOUNT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
