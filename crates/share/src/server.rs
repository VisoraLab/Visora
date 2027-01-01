//! The side that shares its library: who may come in, and what they are given.

use std::collections::{HashMap, HashSet};
use std::io::{self, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use iroh::EndpointId;
use iroh::endpoint::{Connection, Incoming, RecvStream, SendStream, VarInt};
use log::{debug, info, warn};
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};
use tokio::sync::oneshot;

use crate::protocol::{
    self, ALPN, Access, Broken, Chosen, Entry, Found, Kept, Kind, Progress, Refusal, RelPath,
    Remembered, Request, Response, Root, RootId,
};

/// What a [`Request::Read`] sends at once.
const CHUNK: usize = 64 * 1024;

/// The largest subtitle file sent: far more than any real one, and well within
/// a message.
const MAX_SUBTITLES: u64 = 8 * 1024 * 1024;

/// Closes a connection when the server stops or forgets its client.
const GOODBYE: VarInt = VarInt::from_u32(0);

/// What the server shares, and with whom.
#[derive(Clone)]
pub struct Library {
    /// The name of this device, shown to clients.
    pub name: String,
    /// The folders shared.
    pub roots: Vec<PathBuf>,
    /// The clients let in before, who are not asked again.
    pub allowed: HashSet<EndpointId>,
    /// How its folders are read.
    pub catalog: Arc<dyn Catalog>,
}

/// Reads the folders of the library as the application shows them, and keeps
/// what is played as it does, for the clients to see and change the same. The
/// server only keeps them in the library. Its paths are those of the library,
/// as its folders were added. Each method may block.
pub trait Catalog: Send + Sync + 'static {
    /// The folders and the media of `folder`, in any order.
    fn list(&self, folder: &Path) -> io::Result<Vec<Listed>>;

    /// The folders and the media below `folders` whose name has every word of
    /// `query`. Stops early once `cancelled`.
    fn search(&self, folders: &[PathBuf], query: &str, cancelled: &AtomicBool) -> Vec<Listed>;

    /// The picture of a media, a JPEG, if it has one.
    fn thumbnail(&self, media: &Path) -> Option<Vec<u8>>;

    fn remembered(&self, media: &Path) -> Remembered;

    fn record(&self, media: &Path, position: f64, duration: f64);

    fn choose(&self, media: &Path, chosen: Chosen);

    /// The subtitle files that go with a video.
    fn subtitles(&self, video: &Path) -> Vec<PathBuf>;

    /// Writes a subtitle file where it is found again with a video. Returns
    /// where it was written.
    fn keep_subtitles(&self, video: &Path, kept: Kept, bytes: &[u8]) -> io::Result<PathBuf>;

    /// The media of the same folder that go with `media`, itself included, in the
    /// order to play them.
    fn siblings(&self, media: &Path) -> Vec<PathBuf>;
}

/// A folder or a media, as a [`Catalog`] finds it.
#[derive(Debug, Clone)]
pub struct Listed {
    pub path: PathBuf,
    pub kind: Kind,
    /// In bytes. 0 for a folder.
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// For a media played before.
    pub progress: Option<Progress>,
}

/// What happens on the server, for its user to see or decide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerEvent {
    /// An unknown device wants in: answer with
    /// [`Node::answer`](crate::Node::answer).
    Asks { client: EndpointId, device: String },
    /// A client is in.
    Connected { client: EndpointId, device: String },
    /// A client, in or still asking, is gone.
    Disconnected { client: EndpointId },
}

/// The answer of the user to [`ServerEvent::Asks`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Lets it in, now and next time.
    Accept,
    /// Not this time.
    Refuse,
}

/// The state of the server, shared by the tasks of its connections.
pub(crate) struct Server {
    state: Mutex<State>,
    events: async_channel::Sender<ServerEvent>,
}

#[derive(Default)]
struct State {
    /// `None` while not serving.
    library: Option<Library>,
    /// The clients that wait for a [`Decision`].
    waiting: HashMap<EndpointId, Vec<oneshot::Sender<Decision>>>,
    connections: HashMap<EndpointId, Vec<Connection>>,
}

impl Server {
    pub(crate) fn new(events: async_channel::Sender<ServerEvent>) -> Self {
        Self {
            state: Mutex::default(),
            events,
        }
    }

    pub(crate) fn serve(&self, library: Library) {
        info!("sharing {} folders", library.roots.len());
        self.state().library = Some(library);
    }

    /// Lets everybody go.
    pub(crate) fn stop(&self) {
        let mut state = self.state();
        state.library = None;
        // Dropping the senders refuses those who wait.
        state.waiting.clear();
        for connection in state.connections.values().flatten() {
            connection.close(GOODBYE, b"the server stopped");
        }
    }

    pub(crate) fn is_serving(&self) -> bool {
        self.state().library.is_some()
    }

    pub(crate) fn set_roots(&self, roots: Vec<PathBuf>) {
        if let Some(library) = &mut self.state().library {
            library.roots = roots;
        }
    }

    pub(crate) fn answer(&self, client: EndpointId, decision: Decision) {
        let mut state = self.state();
        if decision == Decision::Accept
            && let Some(library) = &mut state.library
        {
            library.allowed.insert(client);
        }
        for waiting in state.waiting.remove(&client).into_iter().flatten() {
            let _ = waiting.send(decision);
        }
    }

    /// Lets `client` out, and asks again next time.
    pub(crate) fn forget(&self, client: EndpointId) {
        let mut state = self.state();
        if let Some(library) = &mut state.library {
            library.allowed.remove(&client);
        }
        for connection in state.connections.get(&client).into_iter().flatten() {
            connection.close(GOODBYE, b"the server forgot this device");
        }
    }

    /// Serves a connection until it closes.
    pub(crate) async fn handle(self: Arc<Self>, incoming: Incoming) {
        let connection = match incoming.await {
            Ok(connection) => connection,
            Err(e) => {
                debug!("a connection failed: {e}");
                return;
            }
        };
        if connection.alpn() != ALPN || !self.is_serving() {
            connection.close(GOODBYE, b"not serving");
            return;
        }
        let client = connection.remote_id();
        info!("{} connected", client.fmt_short());
        (self.state().connections.entry(client).or_default()).push(connection.clone());
        let granted = Arc::new(tokio::sync::OnceCell::new());
        while let Ok((send, recv)) = connection.accept_bi().await {
            let (server, connection) = (self.clone(), connection.clone());
            let granted = granted.clone();
            tokio::spawn(async move {
                if let Err(e) = server.exchange(&connection, &granted, send, recv).await {
                    debug!("an exchange with {} failed: {e}", client.fmt_short());
                }
            });
        }
        let gone = {
            let mut state = self.state();
            let connections = state.connections.entry(client).or_default();
            connections.retain(|other| other.stable_id() != connection.stable_id());
            let gone = connections.is_empty();
            if gone {
                state.connections.remove(&client);
                state.waiting.remove(&client);
            }
            gone
        };
        info!("{} disconnected", client.fmt_short());
        if gone {
            let _ = self.events.try_send(ServerEvent::Disconnected { client });
        }
    }

    /// Answers one request. `granted` is set once the client is in.
    async fn exchange(
        &self,
        connection: &Connection,
        granted: &tokio::sync::OnceCell<()>,
        mut send: SendStream,
        mut recv: RecvStream,
    ) -> Result<(), Broken> {
        let request: Request = protocol::receive(&mut recv).await?;
        let client = connection.remote_id();
        match request {
            Request::Hello { device } => {
                let access = self.admit(connection, &device, &mut send).await?;
                if let Access::Granted { .. } = access {
                    let _ = granted.set(());
                    let _ = (self.events).try_send(ServerEvent::Connected { client, device });
                }
                protocol::send(&mut send, &access).await?;
            }
            _ if granted.get().is_none() => {
                protocol::send(&mut send, &Response::<()>::Err(Refusal::Forbidden)).await?;
            }
            Request::Roots => {
                let roots: Vec<Root> = self.roots().iter().map(|folder| root_of(folder)).collect();
                protocol::send(&mut send, &Response::Ok(roots)).await?;
            }
            Request::List { root, path } => {
                let listed = self.ask(root, &path, |catalog, folder| {
                    let listed = catalog.list(&folder).map_err(|_| Refusal::Unreadable)?;
                    Ok(listed.into_iter().filter_map(entry).collect::<Vec<_>>())
                });
                protocol::send(&mut send, &listed.await).await?;
            }
            Request::Thumbnail { root, path } => {
                let picture = self.ask(root, &path, |catalog, media| Ok(catalog.thumbnail(&media)));
                protocol::send(&mut send, &picture.await).await?;
            }
            Request::Remembered { root, path } => {
                let remembered =
                    self.ask(root, &path, |catalog, media| Ok(catalog.remembered(&media)));
                protocol::send(&mut send, &remembered.await).await?;
            }
            Request::Record {
                root,
                path,
                position,
                duration,
            } => {
                let recorded = self.ask(root, &path, move |catalog, media| {
                    catalog.record(&media, position, duration);
                    Ok(())
                });
                protocol::send(&mut send, &recorded.await).await?;
            }
            Request::Choose { root, path, chosen } => {
                let chosen = self.ask(root, &path, move |catalog, media| {
                    catalog.choose(&media, chosen);
                    Ok(())
                });
                protocol::send(&mut send, &chosen.await).await?;
            }
            Request::Subtitles { root, path } => {
                let names = self.ask(root, &path, |catalog, video| {
                    let found = catalog.subtitles(&video);
                    Ok(found
                        .iter()
                        .filter_map(|path| file_name(path))
                        .collect::<Vec<_>>())
                });
                protocol::send(&mut send, &names.await).await?;
            }
            Request::ReadSubtitles { root, path, name } => {
                let bytes = self.ask(root, &path, move |catalog, video| {
                    // Only those found with it, wherever the server keeps them.
                    let found = catalog.subtitles(&video);
                    let file = (found.into_iter())
                        .find(|found| file_name(found).as_deref() == Some(name.as_str()))
                        .ok_or(Refusal::NotFound)?;
                    read_subtitles(&file)
                });
                protocol::send(&mut send, &bytes.await).await?;
            }
            Request::KeepSubtitles {
                root,
                path,
                kept,
                bytes,
            } => {
                let kept = self.ask(root, &path, move |catalog, video| {
                    if bytes.len() as u64 > MAX_SUBTITLES {
                        return Err(Refusal::Unreadable);
                    }
                    let written = (catalog.keep_subtitles(&video, kept, &bytes))
                        .inspect_err(|e| warn!("cannot keep subtitles: {e}"))
                        .map_err(|_| Refusal::Unwritable)?;
                    file_name(&written).ok_or(Refusal::Unwritable)
                });
                protocol::send(&mut send, &kept.await).await?;
            }
            Request::Siblings { root, path } => {
                let folder = path.parent().unwrap_or_default();
                let siblings = self.ask(root, &path, move |catalog, media| {
                    let siblings = catalog.siblings(&media);
                    Ok((siblings.iter())
                        .filter_map(|sibling| folder.join(&file_name(sibling)?).ok())
                        .collect::<Vec<_>>())
                });
                protocol::send(&mut send, &siblings.await).await?;
            }
            Request::Search { root, path, query } => {
                let found = self.search(root, &path, query, &send).await;
                protocol::send(&mut send, &found).await?;
            }
            Request::Read { root, path, offset } => {
                let file = match self.resolve(root, &path) {
                    Ok(file) => open(&file, offset).await,
                    Err(refusal) => Err(refusal),
                };
                let (file, len) = match file {
                    Ok(opened) => opened,
                    Err(refusal) => {
                        protocol::send(&mut send, &Response::<u64>::Err(refusal)).await?;
                        let _ = send.finish();
                        return Ok(());
                    }
                };
                protocol::send(&mut send, &Response::Ok(len)).await?;
                stream(file, &mut send).await?;
            }
        }
        let _ = send.finish();
        Ok(())
    }

    /// Lets in the clients let in before, and asks for the others.
    /// Tells the client on `send` that it waits, if it must.
    async fn admit(
        &self,
        connection: &Connection,
        device: &str,
        send: &mut SendStream,
    ) -> Result<Access, Broken> {
        let client = connection.remote_id();
        let decided = {
            let mut state = self.state();
            let Some(library) = &state.library else {
                return Ok(Access::Refused);
            };
            if library.allowed.contains(&client) {
                return Ok(Access::Granted {
                    server: library.name.clone(),
                });
            }
            let (decide, decided) = oneshot::channel();
            state.waiting.entry(client).or_default().push(decide);
            decided
        };
        let device = device.to_owned();
        let _ = self.events.try_send(ServerEvent::Asks { client, device });
        protocol::send(send, &Access::Waiting).await?;
        let decision = tokio::select! {
            decision = decided => decision.unwrap_or(Decision::Refuse),
            _ = connection.closed() => Decision::Refuse,
        };
        let name = self
            .state()
            .library
            .as_ref()
            .map(|library| library.name.clone());
        Ok(match (decision, name) {
            (Decision::Accept, Some(server)) => Access::Granted { server },
            _ => Access::Refused,
        })
    }

    /// Searches below a folder, or all of them. Stops once the client gives up.
    async fn search(
        &self,
        root: Option<RootId>,
        path: &RelPath,
        query: String,
        send: &SendStream,
    ) -> Response<Vec<Found>> {
        let catalog = self.catalog().ok_or(Refusal::Forbidden)?;
        // Each with its id, as it is known to the client.
        let roots: Vec<(Root, PathBuf)> = (self.roots().into_iter())
            .map(|folder| (root_of(&folder), folder))
            .collect();
        let below = match root {
            Some(root) => vec![self.resolve(root, path)?],
            None => roots.iter().map(|(_, folder)| folder.clone()).collect(),
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let searching = tokio::task::spawn_blocking({
            let cancelled = cancelled.clone();
            move || catalog.search(&below, &query, &cancelled)
        });
        let listed = tokio::select! {
            listed = searching => listed.map_err(|_| Refusal::Unreadable)?,
            _ = send.stopped() => {
                cancelled.store(true, Ordering::Relaxed);
                return Err(Refusal::Unreadable);
            }
        };
        Ok((listed.into_iter())
            .filter_map(|listed| {
                // Its root, by the path that the search went through.
                let (root, folder) =
                    (roots.iter()).find(|(_, folder)| listed.path.starts_with(folder))?;
                let names = listed.path.strip_prefix(folder).ok()?.iter();
                let names: Option<Vec<String>> =
                    names.map(|name| name.to_str().map(str::to_owned)).collect();
                let path = RelPath::try_from(names?).ok()?;
                Some(Found {
                    root: root.clone(),
                    path,
                    entry: entry(listed)?,
                })
            })
            .collect())
    }

    /// Runs `ask` with the catalog, away from the network, on what `path` is
    /// in the library.
    async fn ask<T: Send + 'static>(
        &self,
        root: RootId,
        path: &RelPath,
        ask: impl FnOnce(&dyn Catalog, PathBuf) -> Response<T> + Send + 'static,
    ) -> Response<T> {
        let catalog = self.catalog().ok_or(Refusal::Forbidden)?;
        let target = self.resolve(root, path)?;
        tokio::task::spawn_blocking(move || ask(&*catalog, target))
            .await
            .unwrap_or(Err(Refusal::Unreadable))
    }

    fn catalog(&self) -> Option<Arc<dyn Catalog>> {
        let state = self.state();
        state
            .library
            .as_ref()
            .map(|library| library.catalog.clone())
    }

    fn roots(&self) -> Vec<PathBuf> {
        let state = self.state();
        state
            .library
            .as_ref()
            .map(|library| library.roots.clone())
            .unwrap_or_default()
    }

    /// Where `path` is in the library, as the application knows it, if it
    /// stays in its root on the disk, even through links.
    fn resolve(&self, root: RootId, path: &RelPath) -> Result<PathBuf, Refusal> {
        let roots = self.roots();
        let root = (roots.iter())
            .find(|folder| RootId::of(folder) == root)
            .ok_or(Refusal::NotFound)?;
        let mut target = root.clone();
        target.extend(path.names());
        let real_root = root.canonicalize().map_err(|_| Refusal::NotFound)?;
        let real = target.canonicalize().map_err(|_| Refusal::NotFound)?;
        match real.starts_with(&real_root) {
            true => Ok(target),
            false => {
                warn!("refused {path}: it leads out of the library");
                Err(Refusal::Forbidden)
            }
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A folder of the library, as clients know it.
fn root_of(folder: &Path) -> Root {
    Root {
        id: RootId::of(folder),
        name: name(folder),
    }
}

/// The name of a folder, as shown to clients.
fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// The name of a file, if it is text.
fn file_name(path: &Path) -> Option<String> {
    path.file_name()?.to_str().map(str::to_owned)
}

fn read_subtitles(file: &Path) -> Response<Vec<u8>> {
    let size = std::fs::metadata(file)
        .map_err(|_| Refusal::NotFound)?
        .len();
    if size > MAX_SUBTITLES {
        return Err(Refusal::Unreadable);
    }
    std::fs::read(file).map_err(|_| Refusal::Unreadable)
}

/// What a client is told of what the catalog found. `None` for a name that is
/// not text, which a [`RelPath`] cannot hold.
fn entry(listed: Listed) -> Option<Entry> {
    let modified = (listed.modified).and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    Some(Entry {
        name: listed.path.file_name()?.to_str()?.to_owned(),
        kind: listed.kind,
        size: listed.size,
        modified: modified.map(|since| since.as_secs()),
        progress: listed.progress,
    })
}

/// The file at `offset`, with its length.
async fn open(path: &Path, offset: u64) -> Result<(tokio::fs::File, u64), Refusal> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|_| Refusal::Unreadable)?;
    let metadata = file.metadata().await.map_err(|_| Refusal::Unreadable)?;
    if !metadata.is_file() {
        return Err(Refusal::NotFound);
    }
    file.seek(SeekFrom::Start(offset))
        .await
        .map_err(|_| Refusal::Unreadable)?;
    Ok((file, metadata.len()))
}

/// Sends the rest of `file`. QUIC holds the server back while the client does
/// not read; a client that stops the stream ends it.
async fn stream(mut file: tokio::fs::File, send: &mut SendStream) -> Result<(), Broken> {
    let mut buffer = vec![0; CHUNK];
    loop {
        let read = match file.read(&mut buffer).await {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(e) => {
                warn!("cannot read a shared file: {e}");
                return Ok(());
            }
        };
        send.write_all(&buffer[..read]).await?;
    }
}
