//! Files that follow what the application changes in them, shared by the
//! processes of a profile: the app and its server write the same files.

use std::fmt::Debug;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::iter;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use anyhow::Context as _;
use atomicwrites::{AtomicFile, OverwriteBehavior};
use log::{debug, error};
use serde::{Serialize, de::DeserializeOwned};

/// How often the file is looked at, for what another process wrote in it.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// Whether changes reach the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    ReadWrite,
    /// They are lost at the end: the file belongs to another process.
    ReadOnly,
}

/// Data and its JSON file. The only way to change one also writes the other,
/// from a thread: the interface never waits for the disk. Another process may
/// write the same file: each change is applied again to what the file holds
/// when it is written, and what the other wrote comes back with [`Store::refresh`].
/// Dropping it waits for the last change to be written.
pub struct Store<T> {
    data: T,
    /// Changes not yet in a copy read back from the writer, by number.
    pending: Vec<(u64, Change<T>)>,
    /// The number of the last change.
    last: u64,
    /// Where changes go to be written. `None` once closed, or if nothing is written.
    changes: Option<Sender<(u64, Change<T>)>>,
    fresh: Arc<Mutex<Option<Fresh<T>>>>,
    /// Told when another process changed the file.
    refreshed: async_channel::Receiver<()>,
    writer: Option<JoinHandle<()>>,
}

/// A change of the data: applied in memory, then again to what the file
/// holds when it is written, and again in memory over a copy from the file.
type Change<T> = Arc<dyn Fn(&mut T) + Send + Sync>;

/// What the writer last left in the file.
struct Fresh<T> {
    /// The data, if another process changed it since it was last taken.
    data: Option<T>,
    /// The number of the last change of this store that it holds.
    applied: u64,
}

/// Which version of the file was last read or written here: another one was
/// written by another process. Its time alone is not enough, as two writes may
/// fall within the same tick of the clock of the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    len: u64,
    /// Each write is a new file, renamed over the old one.
    #[cfg(unix)]
    inode: u64,
}

impl Stamp {
    /// `None` if the file is not there.
    fn of(path: &Path) -> Option<Self> {
        let metadata = fs::metadata(path).ok()?;
        Some(Self {
            modified: metadata.modified().ok()?,
            len: metadata.len(),
            #[cfg(unix)]
            inode: std::os::unix::fs::MetadataExt::ino(&metadata),
        })
    }
}

impl<T> Store<T>
where
    T: Debug + Clone + Default + Serialize + DeserializeOwned + Send + 'static,
{
    /// Reads the file, or starts with the default data. Blocks.
    pub fn open(path: PathBuf, access: Access) -> Self {
        // Before reading: a write in between is then seen as one, and read again.
        let seen = Stamp::of(&path);
        let data = match read(&path) {
            Ok(data) => data.unwrap_or_default(),
            Err(e) => {
                // Replaced at the first change, as if there were none.
                error!("cannot read {}: {e:#}", path.display());
                T::default()
            }
        };
        let file = data.clone();
        let fresh = Arc::new(Mutex::new(None));
        let (tell, refreshed) = async_channel::bounded(1);
        let mut store = Self {
            data,
            pending: Vec::new(),
            last: 0,
            changes: None,
            fresh: fresh.clone(),
            refreshed,
            writer: None,
        };
        if access == Access::ReadOnly {
            return store;
        }
        let (changes, to_write) = channel();
        store.writer = thread::Builder::new()
            .name("store".into())
            .spawn(move || keep(&path, file, seen, &to_write, &fresh, &tell))
            .inspect_err(|e| error!("nothing will be saved: {e}"))
            .ok();
        if store.writer.is_some() {
            store.changes = Some(changes);
        }
        store
    }

    pub fn data(&self) -> &T {
        &self.data
    }

    /// Changes the data, then the file. `change` may be applied again later,
    /// to what another process wrote in the meantime.
    pub fn update<R>(&mut self, change: impl Fn(&mut T) -> R + Send + Sync + 'static) -> R {
        self.refresh();
        let result = change(&mut self.data);
        let Some(changes) = &self.changes else {
            debug!("a change will not be saved");
            return result;
        };
        self.last += 1;
        let change: Change<T> = Arc::new(move |data| {
            change(data);
        });
        if changes.send((self.last, change.clone())).is_ok() {
            self.pending.push((self.last, change));
        } else {
            debug!("a change will not be saved");
        }
        result
    }

    /// Takes what another process wrote in the file since the last time, with
    /// the changes of this store that are not written yet. Whether the data changed.
    pub fn refresh(&mut self) -> bool {
        let fresh = (self.fresh.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(Fresh { data, applied }) = fresh else {
            return false;
        };
        self.pending.retain(|(number, _)| *number > applied);
        let Some(mut data) = data else {
            return false;
        };
        for (_, change) in &self.pending {
            change(&mut data);
        }
        self.data = data;
        true
    }

    /// Receives a message each time [`Store::refresh`] would bring what
    /// another process wrote.
    pub fn refreshed(&self) -> async_channel::Receiver<()> {
        self.refreshed.clone()
    }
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

/// Writes the changes as they come, each time over what the file holds, and
/// reads it again when another process wrote it. `file` is what it held when
/// it was `seen`.
fn keep<T>(
    path: &Path,
    mut file: T,
    mut seen: Option<Stamp>,
    changes: &Receiver<(u64, Change<T>)>,
    fresh: &Mutex<Option<Fresh<T>>>,
    tell: &async_channel::Sender<()>,
) where
    T: Clone + Serialize + DeserializeOwned,
{
    let lock = lock_path(path);
    let mut applied = 0;
    loop {
        let external = match changes.recv_timeout(LOOK_EVERY) {
            Ok(first) => {
                // Those that came during the last write are written together.
                let batch: Vec<_> = iter::once(first).chain(changes.try_iter()).collect();
                let _lock = locked(&lock);
                // Under the lock: nobody writes between this reading and the writing.
                let external = Stamp::of(path) != seen && reload(path, &mut file);
                for (number, change) in &batch {
                    change(&mut file);
                    applied = *number;
                }
                if let Err(e) = write(path, &file) {
                    error!("cannot write {}: {e:#}", path.display());
                }
                seen = Stamp::of(path);
                external
            }
            Err(RecvTimeoutError::Timeout) => {
                let now = Stamp::of(path);
                if now == seen {
                    continue;
                }
                seen = now;
                reload(path, &mut file)
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let mut fresh = fresh.lock().unwrap_or_else(PoisonError::into_inner);
        // Another process wrote what has not been taken yet: what the file holds now has it too.
        let external = external || fresh.as_ref().is_some_and(|fresh| fresh.data.is_some());
        *fresh = Some(Fresh {
            data: external.then(|| file.clone()),
            applied,
        });
        drop(fresh);
        if external {
            let _ = tell.try_send(()); // full: a message is already waiting
        }
    }
}

/// Reads the file again into `file`. Whether it could: an unreadable or
/// removed file keeps the data known here, which replaces it at the next change.
fn reload<T: DeserializeOwned>(path: &Path, file: &mut T) -> bool {
    match read(path) {
        Ok(Some(data)) => {
            *file = data;
            true
        }
        Ok(None) => false,
        Err(e) => {
            error!("cannot read {}: {e:#}", path.display());
            false
        }
    }
}

/// What the file holds, `None` if it is not there.
fn read<T: DeserializeOwned>(path: &Path) -> anyhow::Result<Option<T>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    Ok(Some(serde_json::from_slice(&bytes)?))
}

/// Replaces the file with `data` at once: a process that reads it, or a crash,
/// never sees half of it.
fn write<T: Serialize>(path: &Path, data: &T) -> anyhow::Result<()> {
    let json = serde_json::to_vec_pretty(data)?;
    let folder = path
        .parent()
        .context("cannot write a file without a folder")?;
    fs::create_dir_all(folder)?;
    AtomicFile::new(path, OverwriteBehavior::AllowOverwrite).write(|file| file.write_all(&json))?;
    Ok(())
}

/// The file locked by the process that writes `path`: `state.json.lock` for `state.json`.
fn lock_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".lock");
    path.with_file_name(name)
}

/// Takes the lock, waiting for the other process to write. Released when dropped.
/// Without it, the file is written all the same.
fn locked(path: &Path) -> Option<File> {
    let file = (path.parent().map_or(Ok(()), fs::create_dir_all))
        .and_then(|()| {
            File::options()
                .create(true)
                .write(true)
                .truncate(false)
                .open(path)
        })
        .and_then(|file| file.lock().map(|()| file));
    file.inspect_err(|e| error!("cannot lock {}: {e}", path.display()))
        .ok()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    struct Data {
        app: u32,
        server: u32,
    }

    /// Waits for the other process to be seen, at most as long as a test may wait.
    fn wait_for_refresh(store: &mut Store<Data>) {
        let refreshed = store.refreshed();
        let start = Instant::now();
        while !store.refresh() {
            assert!(start.elapsed() < Duration::from_secs(10), "never refreshed");
            let _ = refreshed.recv_blocking();
        }
    }

    #[test]
    fn two_processes_lose_none_of_their_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let mut app = Store::<Data>::open(path.clone(), Access::ReadWrite);
        let mut server = Store::<Data>::open(path.clone(), Access::ReadWrite);
        for _ in 0..20 {
            app.update(|data| data.app += 1);
            server.update(|data| data.server += 1);
        }
        drop(app);
        drop(server);

        let data = Store::<Data>::open(path, Access::ReadOnly).data.clone();
        assert_eq!((data.app, data.server), (20, 20));
    }

    #[test]
    fn what_another_process_writes_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let mut app = Store::<Data>::open(path.clone(), Access::ReadWrite);
        let mut server = Store::<Data>::open(path, Access::ReadWrite);

        server.update(|data| data.server = 7);
        server.close();
        wait_for_refresh(&mut app);
        assert_eq!(app.data().server, 7);

        app.update(|data| data.app = 3);
        assert_eq!((app.data().app, app.data().server), (3, 7));
    }
}
