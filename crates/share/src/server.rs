//! The side that shares its library: who may come in, and what they are given.

use std::collections::{HashMap, HashSet};
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use engine::MediaKind;
use iroh::EndpointId;
use iroh::endpoint::{Connection, Incoming, RecvStream, SendStream, VarInt};
use log::{debug, info, warn};
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};
use tokio::sync::oneshot;

use crate::protocol::{
    self, ALPN, Access, Broken, Entry, Kind, Refusal, RelPath, Request, Response, Root, RootId,
};

/// What a [`Request::Read`] sends at once.
const CHUNK: usize = 64 * 1024;

/// Closes a connection when the server stops or forgets its client.
const GOODBYE: VarInt = VarInt::from_u32(0);

/// What the server shares, and with whom.
#[derive(Debug, Clone, Default)]
pub struct Library {
    /// The name of this device, shown to clients.
    pub name: String,
    /// The folders shared.
    pub roots: Vec<PathBuf>,
    /// The clients let in before, who are not asked again.
    pub allowed: HashSet<EndpointId>,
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
                let roots = self.roots().into_iter().enumerate();
                let roots: Vec<Root> = roots
                    .map(|(index, path)| Root {
                        id: RootId(index as u32),
                        name: name(&path),
                    })
                    .collect();
                protocol::send(&mut send, &Response::Ok(roots)).await?;
            }
            Request::List { root, path } => {
                let listed = match self.resolve(root, &path) {
                    Ok(folder) => tokio::task::spawn_blocking(move || list(&folder))
                        .await
                        .unwrap_or(Err(Refusal::Unreadable)),
                    Err(refusal) => Err(refusal),
                };
                protocol::send(&mut send, &listed).await?;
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

    fn roots(&self) -> Vec<PathBuf> {
        let state = self.state();
        state
            .library
            .as_ref()
            .map(|library| library.roots.clone())
            .unwrap_or_default()
    }

    /// Where `path` is on the disk, if it stays in its root, even through links.
    fn resolve(&self, root: RootId, path: &RelPath) -> Result<PathBuf, Refusal> {
        let roots = self.roots();
        let root = roots.get(root.0 as usize).ok_or(Refusal::NotFound)?;
        let root = root.canonicalize().map_err(|_| Refusal::NotFound)?;
        let mut target = root.clone();
        target.extend(path.names());
        let target = target.canonicalize().map_err(|_| Refusal::NotFound)?;
        match target.starts_with(&root) {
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

/// The name of a folder, as shown to clients.
fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// The folders, media and subtitles of `folder`. Hidden files are not shared.
fn list(folder: &Path) -> Result<Vec<Entry>, Refusal> {
    let entries = std::fs::read_dir(folder).map_err(|_| Refusal::Unreadable)?;
    Ok(entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            if name.starts_with('.') {
                return None;
            }
            // Through links, like the files that are read.
            let metadata = std::fs::metadata(entry.path()).ok()?;
            let path = entry.path();
            let kind = match MediaKind::of(&path) {
                _ if metadata.is_dir() => Kind::Folder,
                Some(MediaKind::Video) => Kind::Video,
                Some(MediaKind::Audio) => Kind::Audio,
                None if engine::subtitles::is_subtitle_file(&path) => Kind::Subtitles,
                None => return None,
            };
            let modified = metadata.modified().ok();
            let modified = modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
            Some(Entry {
                name,
                kind,
                size: if metadata.is_dir() { 0 } else { metadata.len() },
                modified: modified.map(|since| since.as_secs()),
            })
        })
        .collect())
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
