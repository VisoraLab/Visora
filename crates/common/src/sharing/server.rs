//! The process that shares the library, `visora-server`, and how the app and
//! the command line talk to it: one JSON line per message, on a local socket
//! in the folder of the state. A profile has at most one server, beside its app.

use std::fs::{self, File, TryLockError};
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::path::Path;
use std::thread;
use std::time::Duration;

use anyhow::Context as _;
use interprocess::local_socket::{
    Listener, ListenerOptions, Stream,
    traits::{ListenerExt as _, Stream as _},
};
use log::{debug, warn};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use share::EndpointId;

use super::Device;
use crate::{instance, paths};

/// That of the lock and of the socket of the server.
const NAME: &str = "server";
/// Longest line read, in bytes.
const MAX_LINE: u64 = 1 << 20;
/// Between two attempts to receive, when the system refuses for a moment.
const RETRY: Duration = Duration::from_millis(50);

/// What the app or the command line asks the server. It answers each with its
/// [`Status`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ask {
    Status,
    /// Lets in a device that asks, now and next time.
    Accept(EndpointId),
    Refuse(EndpointId),
    /// Lets a device out, to be asked about again if it comes back.
    Forget(EndpointId),
    /// Stops sharing: the server ends.
    Stop,
    /// Keeps the connection open, to hear the status each time it changes.
    Follow,
}

/// What the server is, told after each [`Ask`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub network: Network,
    /// Unknown devices that want in, the first first.
    pub asking: Vec<Device>,
    /// The devices that read the library now.
    pub connected: Vec<EndpointId>,
}

/// Where the network of the server is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Network {
    #[default]
    Starting,
    /// Shared, with the id that others dial.
    On(EndpointId),
    /// It could not start: the server ends.
    Failed(String),
}

/// An ask that reached the server, with the connection to answer on.
pub struct Incoming {
    pub ask: Ask,
    pub connection: Stream,
}

/// Held by the server that runs. The system releases it when the process
/// ends, whatever the reason.
pub struct Lock {
    _file: File,
}

/// The lock of the server of this profile, `None` if another one holds it. Blocks.
pub fn claim() -> anyhow::Result<Option<Lock>> {
    let folder = paths::state();
    fs::create_dir_all(&folder)?;
    let file = File::create(folder.join(format!("{NAME}.lock")))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lock { _file: file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e).context("cannot lock the server"),
    }
}

/// Receives the asks, from threads that last as long as the process. To be
/// called with the lock: this replaces the socket of a previous server.
pub fn listen() -> io::Result<async_channel::Receiver<Incoming>> {
    listen_in(&paths::state())
}

/// Answers on `connection` with `status`.
pub fn tell(connection: &mut Stream, status: &Status) -> io::Result<()> {
    send(connection, status)
}

/// Asks the server of this profile, and returns its answer. An error if none
/// runs. Blocks.
pub fn ask(ask: &Ask) -> anyhow::Result<Status> {
    ask_in(&paths::state(), ask)
}

/// The status of the server of this profile, each time it changes, the first
/// one at once. Ends when the server does. An error if none runs. Blocks.
pub fn follow() -> anyhow::Result<impl Iterator<Item = Status> + use<>> {
    follow_in(&paths::state())
}

fn listen_in(folder: &Path) -> io::Result<async_channel::Receiver<Incoming>> {
    let listener: Listener = ListenerOptions::new()
        .name(instance::socket_name(folder, NAME)?)
        .try_overwrite(true)
        // By then, it may be the socket of the next server.
        .reclaim_name(false)
        .create_sync()?;
    let (sender, incoming) = async_channel::unbounded();
    thread::Builder::new()
        .name("server-socket".into())
        .spawn(move || {
            for connection in listener.incoming() {
                let sender = sender.clone();
                // One thread each: one that hangs does not block the others.
                let spawned = connection.and_then(|connection| {
                    thread::Builder::new()
                        .name("server-ask".into())
                        .spawn(move || match receive(connection) {
                            Ok(incoming) => {
                                let _ = sender.send_blocking(incoming);
                            }
                            Err(e) => debug!("ignoring an ask: {e:#}"),
                        })
                });
                if let Err(e) = spawned {
                    warn!("cannot receive an ask: {e}");
                    thread::sleep(RETRY); // it may fail again at once
                }
            }
        })?;
    Ok(incoming)
}

fn receive(connection: Stream) -> anyhow::Result<Incoming> {
    // The asker sends one line, then waits: nothing of the next one is read here.
    let mut reader = BufReader::new(connection);
    let ask = read(&mut reader)?.context("nothing was asked")?;
    Ok(Incoming {
        ask,
        connection: reader.into_inner(),
    })
}

fn ask_in(folder: &Path, ask: &Ask) -> anyhow::Result<Status> {
    let mut reader = connect(folder, ask)?;
    read(&mut reader)?.context("the server did not answer")
}

fn follow_in(folder: &Path) -> anyhow::Result<impl Iterator<Item = Status> + use<>> {
    let mut reader = connect(folder, &Ask::Follow)?;
    Ok(std::iter::from_fn(move || {
        read(&mut reader)
            .inspect_err(|e| debug!("the server is no longer heard: {e:#}"))
            .ok()
            .flatten()
    }))
}

fn connect(folder: &Path, ask: &Ask) -> anyhow::Result<BufReader<Stream>> {
    let name = instance::socket_name(folder, NAME)?;
    let mut connection = Stream::connect(name).context("no server runs")?;
    send(&mut connection, ask)?;
    Ok(BufReader::new(connection))
}

/// The next message, `None` once the other side has closed.
fn read<T: DeserializeOwned>(reader: &mut BufReader<Stream>) -> anyhow::Result<Option<T>> {
    let mut line = String::new();
    if reader.by_ref().take(MAX_LINE).read_line(&mut line)? == 0 {
        return Ok(None);
    }
    Ok(Some(serde_json::from_str(&line)?))
}

fn send<T: Serialize>(connection: &mut Stream, message: &T) -> io::Result<()> {
    let mut line = serde_json::to_string(message)?;
    line.push('\n');
    connection.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_follower_hears_each_change_until_the_server_ends() {
        let dir = tempfile::tempdir().unwrap();
        let incoming = listen_in(dir.path()).unwrap();
        let id = share::SecretKey::generate().public();
        let server = thread::spawn(move || {
            let mut followers = Vec::new();
            let mut status = Status::default();
            while let Ok(Incoming {
                ask,
                mut connection,
            }) = incoming.recv_blocking()
            {
                match ask {
                    Ask::Follow => {
                        tell(&mut connection, &status).unwrap();
                        followers.push(connection);
                    }
                    Ask::Status => {
                        status.network = Network::On(id);
                        tell(&mut connection, &status).unwrap();
                        for follower in &mut followers {
                            tell(follower, &status).unwrap();
                        }
                    }
                    Ask::Stop => return, // drops the followers
                    other => panic!("{other:?}"),
                }
            }
        });

        let mut heard = follow_in(dir.path()).unwrap();
        assert_eq!(heard.next().unwrap().network, Network::Starting);
        assert_eq!(
            ask_in(dir.path(), &Ask::Status).unwrap().network,
            Network::On(id)
        );
        assert_eq!(heard.next().unwrap().network, Network::On(id));
        // Its answer may be lost: it ends at once.
        let _ = ask_in(dir.path(), &Ask::Stop);
        server.join().unwrap();
        assert_eq!(heard.next(), None);
    }
}
