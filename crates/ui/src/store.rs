//! The files of `common` shared by the views, which follow what changes in them.

use std::fmt::Debug;

use gpui::{App, Entity};
use serde::{Serialize, de::DeserializeOwned};

pub use common::store::{Access, Store};

/// Changes data that several views share, and tells those that observe it.
pub fn update<T, R>(store: &Entity<Store<T>>, cx: &mut App, change: impl FnOnce(&mut T) -> R) -> R
where
    T: Debug + Clone + Default + Serialize + DeserializeOwned + Send + 'static,
{
    store.update(cx, |store, cx| {
        cx.notify();
        store.update(change)
    })
}
