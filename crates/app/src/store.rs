//! Files that follow what the application changes in them.

use std::fmt::Debug;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};

use gpui::{App, Entity};
use log::{debug, error};
use serde::{Serialize, de::DeserializeOwned};
use zconf::{ConfigManager, Json};

/// Whether changes reach the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    ReadWrite,
    /// They are lost at the end: the file belongs to another process.
    ReadOnly,
}

/// Data and its JSON file. The only way to change one also writes the other,
/// from a thread: the interface never waits for the disk. Dropping it waits for
/// the last change to be written.
pub struct Store<T> {
    data: T,
    /// What to write. `None` once closed, or if nothing is written.
    changes: Option<Sender<T>>,
    writer: Option<JoinHandle<()>>,
}

impl<T> Store<T>
where
    T: Debug + Clone + Default + Serialize + DeserializeOwned + Send + 'static,
{
    /// Reads the file, or starts with the default data. Blocks.
    pub fn open(path: PathBuf, access: Access) -> Self {
        let file = ConfigManager::<T, Json>::new(path);
        let data = file.data().clone();
        if access == Access::ReadOnly {
            return Self {
                data,
                changes: None,
                writer: None,
            };
        }
        let (changes, to_write) = channel();
        let writer = thread::Builder::new()
            .name("store".into())
            .spawn(move || write(file, &to_write))
            .inspect_err(|e| error!("nothing will be saved: {e}"))
            .ok();
        Self {
            data,
            changes: Some(changes),
            writer,
        }
    }

    pub fn data(&self) -> &T {
        &self.data
    }

    pub fn update<R>(&mut self, change: impl FnOnce(&mut T) -> R) -> R {
        let result = change(&mut self.data);
        let sent = (self.changes.as_ref()).is_some_and(|to| to.send(self.data.clone()).is_ok());
        if !sent {
            debug!("a change will not be saved");
        }
        result
    }
}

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

impl<T> Store<T> {
    /// Waits for the last change to be written. Later ones will not be.
    pub fn close(&mut self) {
        self.changes = None; // ends the thread
        if let Some(writer) = self.writer.take()
            && writer.join().is_err()
        {
            error!("the thread that saves files panicked");
        }
    }
}

impl<T> Drop for Store<T> {
    fn drop(&mut self) {
        self.close();
    }
}

fn write<T>(mut file: ConfigManager<T, Json>, changes: &Receiver<T>)
where
    T: Serialize + DeserializeOwned,
{
    for change in changes {
        // Those that came during the last write: only the end result counts.
        let change = changes.try_iter().last().unwrap_or(change);
        if let Err(e) = file.update_with_err(|data| *data = change) {
            error!("cannot write {}: {e:#}", file.path().display());
        }
    }
}
