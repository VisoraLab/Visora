//! The files of `common` shared by the views, which follow what changes in them,
//! here or in another process of the profile.

use std::fmt::Debug;

use gpui::{App, Entity};
use serde::{Serialize, de::DeserializeOwned};

pub use common::store::{Access, Store};

/// Changes data that several views share, and tells those that observe it.
/// `change` may be applied again, to what another process wrote meanwhile.
pub fn update<T, R>(
    store: &Entity<Store<T>>,
    cx: &mut App,
    change: impl Fn(&mut T) -> R + Send + Sync + 'static,
) -> R
where
    T: Debug + Clone + Default + Serialize + DeserializeOwned + Send + 'static,
{
    store.update(cx, |store, cx| {
        cx.notify();
        store.update(change)
    })
}

/// Takes what another process writes in the file of `store` as it comes, and
/// tells the views that observe it. Lasts as long as the store.
pub fn follow<T>(store: &Entity<Store<T>>, cx: &mut App)
where
    T: Debug + Clone + Default + Serialize + DeserializeOwned + Send + 'static,
{
    let refreshed = store.read(cx).refreshed();
    let store = store.downgrade();
    cx.spawn(async move |cx| {
        while refreshed.recv().await.is_ok() {
            let refreshed = store.update(cx, |store, cx| {
                if store.refresh() {
                    cx.notify();
                }
            });
            if refreshed.is_err() {
                break; // the store is gone
            }
        }
    })
    .detach();
}
