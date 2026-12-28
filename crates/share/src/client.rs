//! The side that browses the library of another device and reads its files.

use std::future::Future;
use std::io::{self, Read, Seek, SeekFrom};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use engine::{Remote, RemoteFile, RemoteReader};
use iroh::EndpointId;
use iroh::endpoint::{Connection, RecvStream};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::protocol::{
    self, Access, Broken, Entry, Refusal, RelPath, Request, Response, Root, RootId,
};

/// How long a read waits before it lets FFmpeg check whether the player is
/// still there (see [`RemoteFile::reader`]).
const WAIT: Duration = Duration::from_millis(100);

/// Forward, what is cheaper to skip than to ask for again: about a round trip
/// of a slow network.
const SKIP: u64 = 512 * 1024;

/// Why a request to a server failed.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("cannot reach the device: {0}")]
    Connect(String),
    #[error("the device did not let this one in")]
    Refused,
    #[error("the connection to the device was lost: {0}")]
    Lost(String),
    #[error("{0}")]
    Refusal(#[from] Refusal),
    #[error("the request was cancelled")]
    Cancelled,
}

/// A connection to a server that let this device in.
#[derive(Debug, Clone)]
pub struct Peer {
    connection: Connection,
    runtime: Handle,
    name: String,
}

/// The answer of a request, which comes later. Awaited on any executor;
/// dropping it cancels the request.
#[must_use]
pub struct Pending<T>(JoinHandle<Result<T, ClientError>>);

/// A file of a server, read by FFmpeg.
#[derive(Clone)]
struct File {
    connection: Connection,
    runtime: Handle,
    root: RootId,
    path: RelPath,
    len: u64,
}

/// A position of its own in a [`File`]. Keeps reading the stream of its last
/// request as long as FFmpeg reads forward.
struct Reader {
    file: File,
    position: u64,
    incoming: Incoming,
}

/// The bytes that come to a [`Reader`].
#[derive(Default)]
enum Incoming {
    #[default]
    None,
    /// A request is on its way, for the bytes from `at`.
    Asked {
        at: u64,
        answer: JoinHandle<Result<RecvStream, ClientError>>,
    },
    /// The bytes from `at` arrive on `stream`.
    Flowing { at: u64, stream: RecvStream },
}

impl Peer {
    /// Connects to `server` and introduces this device as `device`. Waits until
    /// the user of the server decides, the first time.
    pub(crate) async fn connect(
        endpoint: iroh::Endpoint,
        server: iroh::EndpointAddr,
        device: String,
    ) -> Result<Self, ClientError> {
        let connection = (endpoint.connect(server, protocol::ALPN).await)
            .map_err(|e| ClientError::Connect(e.to_string()))?;
        match exchange(&connection, &Request::Hello { device }).await? {
            Access::Granted { server } => Ok(Self {
                connection,
                runtime: Handle::current(),
                name: server,
            }),
            Access::Refused => Err(ClientError::Refused),
        }
    }

    /// The name of the device that serves.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn id(&self) -> EndpointId {
        self.connection.remote_id()
    }

    /// The folders of its library.
    pub fn roots(&self) -> Pending<Vec<Root>> {
        let connection = self.connection.clone();
        self.spawn(async move { ask(&connection, &Request::Roots).await })
    }

    /// What a folder of its library holds.
    pub fn list(&self, root: RootId, path: RelPath) -> Pending<Vec<Entry>> {
        let connection = self.connection.clone();
        self.spawn(async move { ask(&connection, &Request::List { root, path }).await })
    }

    /// A file of `len` bytes, for the engine to play. `name` is shown in
    /// messages, and its extension helps FFmpeg.
    pub fn file(&self, root: RootId, path: RelPath, len: u64) -> Remote {
        let id = format!("{}/{}{path}", self.id(), root.0);
        let name = path.name().unwrap_or_default().to_owned();
        let file = File {
            connection: self.connection.clone(),
            runtime: self.runtime.clone(),
            root,
            path,
            len,
        };
        Remote {
            id,
            name,
            file: Arc::new(file),
        }
    }

    /// The connection was closed, by either side or the network.
    pub fn is_closed(&self) -> bool {
        self.connection.close_reason().is_some()
    }

    fn spawn<T: Send + 'static>(
        &self,
        task: impl Future<Output = Result<T, ClientError>> + Send + 'static,
    ) -> Pending<T> {
        Pending(self.runtime.spawn(task))
    }
}

impl<T> Pending<T> {
    pub(crate) fn new(task: JoinHandle<Result<T, ClientError>>) -> Self {
        Self(task)
    }
}

impl<T> Future for Pending<T> {
    type Output = Result<T, ClientError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0)
            .poll(cx)
            .map(|joined| joined.unwrap_or(Err(ClientError::Cancelled)))
    }
}

impl<T> Drop for Pending<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl RemoteFile for File {
    fn reader(&self) -> Box<dyn RemoteReader> {
        Box::new(Reader {
            file: self.clone(),
            position: 0,
            incoming: Incoming::None,
        })
    }
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let runtime = self.file.runtime.clone();
        loop {
            if self.position >= self.file.len || buf.is_empty() {
                return Ok(0);
            }
            match std::mem::take(&mut self.incoming) {
                Incoming::Flowing { at, mut stream } if at == self.position => {
                    let read = runtime.block_on(async { timeout(WAIT, stream.read(buf)).await });
                    let read = match read {
                        Err(_) => {
                            self.incoming = Incoming::Flowing { at, stream };
                            return Err(io::ErrorKind::Interrupted.into());
                        }
                        Ok(read) => read.map_err(io::Error::other)?,
                    };
                    // The file got shorter on the server: its end is there.
                    let Some(read) = read else { return Ok(0) };
                    self.position += read as u64;
                    self.incoming = Incoming::Flowing {
                        at: self.position,
                        stream,
                    };
                    return Ok(read);
                }
                Incoming::Flowing { at, mut stream }
                    if at < self.position && self.position - at <= SKIP =>
                {
                    let mut skipped = vec![0; (self.position - at) as usize];
                    let read =
                        runtime.block_on(async { timeout(WAIT, stream.read(&mut skipped)).await });
                    match read {
                        Err(_) => {
                            self.incoming = Incoming::Flowing { at, stream };
                            return Err(io::ErrorKind::Interrupted.into());
                        }
                        Ok(Ok(Some(read))) => {
                            let at = at + read as u64;
                            self.incoming = Incoming::Flowing { at, stream };
                        }
                        Ok(Ok(None)) => return Ok(0),
                        Ok(Err(e)) => return Err(io::Error::other(e)),
                    }
                }
                Incoming::Asked { at, mut answer } if at == self.position => {
                    let answered = runtime.block_on(async { timeout(WAIT, &mut answer).await });
                    match answered {
                        Err(_) => {
                            self.incoming = Incoming::Asked { at, answer };
                            return Err(io::ErrorKind::Interrupted.into());
                        }
                        Ok(Ok(Ok(stream))) => self.incoming = Incoming::Flowing { at, stream },
                        Ok(Ok(Err(e))) => return Err(io::Error::other(e)),
                        Ok(Err(_)) => return Err(io::Error::other(ClientError::Cancelled)),
                    }
                }
                Incoming::Asked { answer, .. } => {
                    answer.abort();
                    self.incoming = self.ask();
                }
                // Dropping the stream stops it.
                Incoming::Flowing { .. } | Incoming::None => self.incoming = self.ask(),
            }
        }
    }
}

impl Reader {
    /// Asks for the bytes from the current position.
    fn ask(&self) -> Incoming {
        let file = self.file.clone();
        let at = self.position;
        let answer = self.file.runtime.spawn(async move {
            let request = Request::Read {
                root: file.root,
                path: file.path.clone(),
                offset: at,
            };
            let (mut send, mut recv) = (file.connection.open_bi().await).map_err(lost)?;
            protocol::send(&mut send, &request).await.map_err(lost)?;
            let _ = send.finish();
            let answer: Response<u64> = protocol::receive(&mut recv).await.map_err(lost)?;
            answer?;
            Ok(recv)
        });
        Incoming::Asked { at, answer }
    }
}

impl Seek for Reader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let position = match to {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(delta) => self.file.len.checked_add_signed(delta),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
        };
        let Some(position) = position else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        self.position = position;
        Ok(position)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if let Incoming::Asked { answer, .. } = &self.incoming {
            answer.abort();
        }
    }
}

/// Sends `request` and reads its answer.
async fn exchange<T: serde::de::DeserializeOwned>(
    connection: &Connection,
    request: &Request,
) -> Result<T, ClientError> {
    let (mut send, mut recv) = connection.open_bi().await.map_err(lost)?;
    protocol::send(&mut send, request).await.map_err(lost)?;
    let _ = send.finish();
    protocol::receive(&mut recv).await.map_err(lost)
}

/// Like [`exchange`], for a request that the server can refuse.
async fn ask<T: serde::de::DeserializeOwned>(
    connection: &Connection,
    request: &Request,
) -> Result<T, ClientError> {
    let answer: Response<T> = exchange(connection, request).await?;
    Ok(answer?)
}

fn lost(error: impl Into<LostError>) -> ClientError {
    ClientError::Lost(error.into().0)
}

/// Any error of the connection, as [`ClientError::Lost`] says it.
struct LostError(String);

impl From<Broken> for LostError {
    fn from(error: Broken) -> Self {
        Self(error.to_string())
    }
}

impl From<iroh::endpoint::ConnectionError> for LostError {
    fn from(error: iroh::endpoint::ConnectionError) -> Self {
        Self(error.to_string())
    }
}
