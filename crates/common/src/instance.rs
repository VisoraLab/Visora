//! A single running application: a second one gives what it was asked to open
//! to the first, and stops. Both would otherwise overwrite each other's files.

use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, ensure};
use interprocess::local_socket::{
    Listener, ListenerOptions, Name, Stream,
    traits::{ListenerExt as _, Stream as _},
};
use log::{debug, warn};
use serde::{Deserialize, Serialize};

/// How long the first application has to answer: it may be starting.
const PATIENCE: Duration = Duration::from_secs(5);
/// Between two attempts to reach it.
const RETRY: Duration = Duration::from_millis(50);
/// How long the socket of a process that has just ended may take to close.
const CLOSING: Duration = Duration::from_secs(1);
/// Longest request read, in bytes. A path is written as a list of numbers.
const MAX_REQUEST: u64 = 1 << 24;
const TAKEN: &str = "taken\n";
/// That of the lock and of the socket of the application.
const NAME: &str = "instance";

/// What a second application asks the first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// What to open, if anything. Not relative to the folder of the asker. Not
    /// `PathBuf`s, which would have to be valid text.
    pub open: Vec<OsString>,
    /// Given by Wayland to the application the user starts: the right to bring
    /// a window to the front.
    pub activation_token: Option<String>,
}

impl Request {
    /// Asks for what `next` does too, which came just after.
    pub fn join(&mut self, next: Self) {
        self.open.extend(next.open);
        self.activation_token = next.activation_token.or(self.activation_token.take());
    }
}

/// A request from another application, which waits for [`Self::take`]. If this
/// is dropped instead, it tries again, and may become the first.
pub struct Received {
    request: Request,
    taken: mpsc::Sender<()>,
}

impl Received {
    pub fn take(self) -> Request {
        // An error only means that the other one no longer waits.
        let _ = self.taken.send(());
        self.request
    }
}

pub type Requests = async_channel::Receiver<Received>;

/// Held by the first application. The system releases it when the process
/// ends, whatever the reason. `None` if there is no way to lock.
pub struct Lock {
    _file: Option<File>,
}

/// What this process is.
pub enum Role {
    /// The only one, as long as it holds the lock.
    First { lock: Lock, requests: Requests },
    /// The first one took the request: there is nothing left to do.
    Forwarded,
    /// The first one does not answer. This one must not write its files.
    Extra,
}

/// Finds the role of this process among those that keep their files in
/// `folder`. Blocks.
pub fn claim(folder: &Path, request: &Request) -> Role {
    claim_within(PATIENCE, folder, request)
}

fn claim_within(patience: Duration, folder: &Path, request: &Request) -> Role {
    let deadline = Instant::now() + patience;
    loop {
        match lock(folder) {
            Ok(file) => return first(folder, Some(file)),
            Err(TryLockError::Error(e)) => {
                warn!("cannot tell if the application is already running: {e}");
                return first(folder, None);
            }
            Err(TryLockError::WouldBlock) => {}
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            warn!("the application already running does not answer: nothing will be saved");
            return Role::Extra;
        }
        match forward(folder, request, left) {
            Ok(()) => return Role::Forwarded,
            // It is starting or stopping.
            Err(e) => debug!("cannot reach the application already running: {e:#}"),
        }
        thread::sleep(RETRY.min(left));
    }
}

fn first(folder: &Path, file: Option<File>) -> Role {
    let requests = listen(folder).unwrap_or_else(|e| {
        warn!("cannot receive files from other applications: {e}");
        async_channel::bounded(1).1 // closed
    });
    Role::First {
        lock: Lock { _file: file },
        requests,
    }
}

fn lock(folder: &Path) -> Result<File, TryLockError> {
    let open = || {
        fs::create_dir_all(folder)?;
        File::create(folder.join("instance.lock"))
    };
    let file = open().map_err(TryLockError::Error)?;
    file.try_lock()?;
    Ok(file)
}

/// Where the process named `name` (`instance`, `server`) listens. Others in
/// the same `folder` find the same name.
pub(crate) fn socket_name(folder: &Path, name: &str) -> io::Result<Name<'static>> {
    #[cfg(windows)]
    {
        use std::hash::{DefaultHasher, Hash as _, Hasher as _};

        use interprocess::local_socket::{GenericNamespaced, ToNsName as _};

        // Pipes are not files: the name has to tell the folders apart.
        let mut hasher = DefaultHasher::new();
        folder.hash(&mut hasher);
        format!("visora-{name}-{:016x}", hasher.finish()).to_ns_name::<GenericNamespaced>()
    }
    #[cfg(not(windows))]
    {
        use interprocess::local_socket::{GenericFilePath, ToFsName as _};

        (folder.join(format!("{name}.sock"))).to_fs_name::<GenericFilePath>()
    }
}

/// The socket of the process named `name`. To be called with its lock: this
/// replaces the socket of a previous process. Blocks.
pub(crate) fn listener(folder: &Path, name: &str) -> io::Result<Listener> {
    let name = socket_name(folder, name)?;
    let deadline = Instant::now() + CLOSING;
    loop {
        let created = ListenerOptions::new()
            .name(name.clone())
            .try_overwrite(true)
            // By then, it may be the socket of the next process.
            .reclaim_name(false)
            .create_sync();
        match created {
            // Windows may release the lock of a process that ends before it
            // closes its pipe, which cannot be replaced until then.
            Err(e)
                if cfg!(windows)
                    && e.kind() == io::ErrorKind::PermissionDenied
                    && Instant::now() < deadline =>
            {
                thread::sleep(RETRY);
            }
            created => return created,
        }
    }
}

/// Receives requests, from threads that last as long as the process. To be
/// called with the lock.
fn listen(folder: &Path) -> io::Result<Requests> {
    let listener = listener(folder, NAME)?;
    let (sender, requests) = async_channel::unbounded();
    thread::Builder::new()
        .name("instance".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let sender = sender.clone();
                // One thread each: one that hangs does not block the others.
                let spawned = stream.and_then(|stream| {
                    thread::Builder::new()
                        .name("instance-request".into())
                        .spawn(move || {
                            if let Err(e) = receive(stream, &sender) {
                                debug!("ignoring a request: {e:#}");
                            }
                        })
                });
                if let Err(e) = spawned {
                    warn!("cannot receive a request: {e}");
                    thread::sleep(RETRY); // it may fail again at once
                }
            }
        })?;
    Ok(requests)
}

fn receive(stream: Stream, requests: &async_channel::Sender<Received>) -> anyhow::Result<()> {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.by_ref().take(MAX_REQUEST).read_line(&mut line)?;
    let request = serde_json::from_str(&line)?;
    let (taken, answer) = mpsc::channel();
    requests
        .send_blocking(Received { request, taken })
        .ok()
        .context("the window is closed")?;
    answer.recv().context("the window is closing")?;
    stream.get_mut().write_all(TAKEN.as_bytes())?;
    Ok(())
}

/// Gives `request` to the first application. An error if it did not take it.
fn forward(folder: &Path, request: &Request, patience: Duration) -> anyhow::Result<()> {
    let name = socket_name(folder, NAME)?;
    let mut line = serde_json::to_string(request)?;
    line.push('\n');
    let (done, answer) = mpsc::channel();
    // Not every system can limit how long to wait for a socket.
    thread::Builder::new()
        .name("instance-forward".into())
        .spawn(move || {
            let ask = || {
                let mut stream = BufReader::new(Stream::connect(name)?);
                #[cfg(windows)]
                if let Err(e) = give_foreground(stream.get_ref()) {
                    debug!("cannot let the application already running come to the front: {e:#}");
                }
                stream.get_mut().write_all(line.as_bytes())?;
                let mut answer = String::new();
                stream.read_line(&mut answer)?;
                ensure!(answer == TAKEN, "the request was not taken");
                Ok(())
            };
            let _ = done.send(ask());
        })?;
    answer.recv_timeout(patience).context("no answer")?
}

/// Lets the process at the other end bring its window to the front. Windows only gives
/// that right to a process that the user has just started, or that such a one names.
#[cfg(windows)]
#[allow(unsafe_code)]
fn give_foreground(first: &Stream) -> anyhow::Result<()> {
    use interprocess::local_socket::traits::StreamCommon as _;
    use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

    let process = first.peer_creds()?.pid().context("unknown process")?;
    // SAFETY: it only takes the number of a process, and fails if there is none.
    unsafe { AllowSetForegroundWindow(process) }?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Request {
        #[cfg(unix)]
        let path = {
            use std::os::unix::ffi::OsStringExt as _;
            OsString::from_vec(b"/films/\xff.mkv".to_vec()) // not valid text
        };
        #[cfg(not(unix))]
        let path = OsString::from("C:\\films\\a.mkv");
        Request {
            open: vec![path],
            activation_token: Some("token".into()),
        }
    }

    fn expect_first(role: Role) -> (Lock, Requests) {
        match role {
            Role::First { lock, requests } => (lock, requests),
            Role::Forwarded => panic!("forwarded"),
            Role::Extra => panic!("extra"),
        }
    }

    #[test]
    fn the_first_one_takes_the_request() {
        let dir = tempfile::tempdir().unwrap();
        let (_lock, requests) = expect_first(claim(dir.path(), &Request::default()));
        let window = thread::spawn(move || requests.recv_blocking().unwrap().take());
        assert!(matches!(claim(dir.path(), &request()), Role::Forwarded));
        assert_eq!(window.join().unwrap(), request());
    }

    // The pipes of Windows end with their process, and the first one is this
    // process too: its pipe would never let the next one listen.
    #[cfg(unix)]
    #[test]
    fn replaces_one_that_is_closing() {
        let dir = tempfile::tempdir().unwrap();
        let (lock, requests) = expect_first(claim(dir.path(), &Request::default()));
        let window = thread::spawn(move || {
            drop(requests.recv_blocking().unwrap()); // too late for this one
            drop(lock);
        });
        // Its socket is still there.
        let (_lock, requests) = expect_first(claim(dir.path(), &request()));
        window.join().unwrap();

        let window = thread::spawn(move || requests.recv_blocking().unwrap().take());
        assert!(matches!(claim(dir.path(), &request()), Role::Forwarded));
        window.join().unwrap();
    }

    #[test]
    fn listens_once_the_previous_one_has_ended() {
        let dir = tempfile::tempdir().unwrap();
        // The system released its lock before closing its socket.
        let previous = listener(dir.path(), NAME).unwrap();
        let ending = thread::spawn(move || {
            thread::sleep(RETRY * 3);
            drop(previous);
        });
        let (_lock, requests) = expect_first(claim(dir.path(), &Request::default()));
        ending.join().unwrap();

        let window = thread::spawn(move || requests.recv_blocking().unwrap().take());
        assert!(matches!(claim(dir.path(), &request()), Role::Forwarded));
        window.join().unwrap();
    }

    #[test]
    fn does_not_wait_forever() {
        let dir = tempfile::tempdir().unwrap();
        let _frozen = expect_first(claim(dir.path(), &Request::default()));
        let role = claim_within(Duration::from_millis(200), dir.path(), &request());
        assert!(matches!(role, Role::Extra));
    }
}
