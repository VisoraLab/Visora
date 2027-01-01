//! Two nodes on this machine: a server and its client.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::node::Network;
use crate::{
    Catalog, Chosen, ClientError, Decision, Kept, Kind, Library, Listed, Node, Peer, Progress,
    Refusal, RelPath, Remembered, SecretKey, ServerEvent,
};

/// Every file is a video: the application shows what it wants. The subtitles
/// of a video are the files of `Subs` beside it.
#[derive(Default)]
struct Plain {
    remembered: Mutex<HashMap<PathBuf, Remembered>>,
}

impl Catalog for Plain {
    fn list(&self, folder: &Path) -> io::Result<Vec<Listed>> {
        let entries = fs::read_dir(folder)?;
        Ok(entries
            .flatten()
            .map(|entry| listed(entry.path()))
            .collect())
    }

    fn thumbnail(&self, _: &Path) -> Option<Vec<u8>> {
        None
    }

    fn remembered(&self, media: &Path) -> Remembered {
        let remembered = self.remembered.lock().unwrap();
        remembered.get(media).cloned().unwrap_or_default()
    }

    fn record(&self, media: &Path, position: f64, duration: f64) {
        let mut remembered = self.remembered.lock().unwrap();
        remembered.entry(media.to_owned()).or_default().progress = Some(Progress {
            position,
            duration,
            last_played: 0,
            watched: false,
        });
    }

    fn choose(&self, media: &Path, chosen: Chosen) {
        let mut remembered = self.remembered.lock().unwrap();
        remembered.entry(media.to_owned()).or_default().chosen = Some(chosen);
    }

    fn subtitles(&self, video: &Path) -> Vec<PathBuf> {
        let folder = video.with_file_name("Subs");
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        entries.map(|entry| entry.path()).collect()
    }

    fn keep_subtitles(&self, video: &Path, kept: Kept, bytes: &[u8]) -> io::Result<PathBuf> {
        let Kept::Chosen { name } = kept else {
            return Err(io::ErrorKind::Unsupported.into());
        };
        let folder = video.with_file_name("Subs");
        fs::create_dir_all(&folder)?;
        let path = folder.join(name);
        fs::write(&path, bytes)?;
        Ok(path)
    }

    fn siblings(&self, media: &Path) -> Vec<PathBuf> {
        let folder = media.parent().unwrap();
        let mut siblings: Vec<_> = (self.list(folder).unwrap().into_iter())
            .map(|listed| listed.path)
            .collect();
        siblings.sort();
        siblings
    }

    fn search(&self, folders: &[PathBuf], query: &str, _: &AtomicBool) -> Vec<Listed> {
        let mut found = Vec::new();
        let mut to_read = folders.to_vec();
        while let Some(folder) = to_read.pop() {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    to_read.push(path.clone());
                }
                if path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().contains(query))
                {
                    found.push(listed(path));
                }
            }
        }
        found
    }
}

fn listed(path: PathBuf) -> Listed {
    Listed {
        kind: if path.is_dir() {
            Kind::Folder
        } else {
            Kind::Video
        },
        path,
        size: 0,
        modified: None,
        progress: None,
    }
}

fn node() -> Node {
    Node::start_on(SecretKey::generate(), Network::Local).unwrap()
}

fn wait<T>(pending: impl Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(pending)
}

/// Like [`wait`], for what must not wait for the user of the server.
fn wait_briefly<T>(pending: impl Future<Output = T>) -> T {
    let late = wait(async { tokio::time::timeout(Duration::from_secs(10), pending).await });
    late.expect("still waiting after 10 s")
}

fn serve(server: &Node, folder: &Path) {
    server.serve(Library {
        name: "server".into(),
        roots: vec![folder.to_owned()],
        allowed: HashSet::new(),
        catalog: Arc::new(Plain::default()),
    });
}

/// Connects `client`, and lets it in from the server.
fn let_in(server: &Node, client: &Node) -> Peer {
    let connecting = client.connect(server.addr(), "client".into());
    let events = server.events();
    let asked = events.recv_blocking().unwrap();
    assert_eq!(
        asked,
        ServerEvent::Asks {
            client: client.id(),
            device: "client".into()
        }
    );
    // Told before the user decides.
    wait_briefly(connecting.waiting.recv()).unwrap();
    server.answer(client.id(), Decision::Accept);
    wait(connecting.peer).unwrap()
}

fn names(path: &[&str]) -> RelPath {
    let names: Vec<String> = path.iter().map(|&name| name.to_owned()).collect();
    RelPath::try_from(names).unwrap()
}

#[test]
fn a_client_let_in_once_is_not_asked_again() {
    let folder = tempfile::tempdir().unwrap();
    let (server, client) = (node(), node());
    serve(&server, folder.path());
    let peer = let_in(&server, &client);
    assert_eq!(peer.name(), "server");
    let events = server.events();
    let connected = events.recv_blocking().unwrap();
    assert!(matches!(connected, ServerEvent::Connected { .. }));

    // A new connection, as after a restart of the client.
    drop(peer);
    let again = client.connect(server.addr(), "client".into());
    assert!(wait_briefly(again.peer).is_ok());
    assert!(again.waiting.try_recv().is_err());
    let not_asked = std::iter::from_fn(|| events.try_recv().ok());
    assert!(
        !not_asked
            .into_iter()
            .any(|e| matches!(e, ServerEvent::Asks { .. }))
    );
}

#[test]
fn a_refused_client_reads_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let (server, client) = (node(), node());
    serve(&server, folder.path());
    let connecting = client.connect(server.addr(), "client".into());
    let _asked = server.events().recv_blocking().unwrap();
    server.answer(client.id(), Decision::Refuse);
    assert!(matches!(wait(connecting.peer), Err(ClientError::Refused)));
}

#[test]
fn a_server_that_does_not_serve_lets_nobody_in() {
    let folder = tempfile::tempdir().unwrap();
    let (server, client) = (node(), node());
    serve(&server, folder.path());
    server.stop_serving();
    let peer = wait(client.connect(server.addr(), "client".into()).peer);
    assert!(matches!(peer, Err(ClientError::Connect(_))));
}

#[test]
fn a_search_finds_below_a_folder_with_the_path_from_its_root() {
    let folder = tempfile::tempdir().unwrap();
    let season = folder.path().join("Series").join("S01");
    fs::create_dir_all(&season).unwrap();
    fs::write(season.join("wand E04.mkv"), b"...").unwrap();
    fs::write(folder.path().join("wand film.mkv"), b"...").unwrap();
    let (server, client) = (node(), node());
    serve(&server, folder.path());
    let peer = let_in(&server, &client);
    let root = wait(peer.roots()).unwrap()[0].clone();

    let search = |root: Option<_>, path: RelPath| {
        let found = wait(peer.search(root, path, "wand".into())).unwrap();
        let mut paths: Vec<_> = found.iter().map(|found| found.path.to_string()).collect();
        paths.sort();
        paths
    };
    let everywhere = ["/Series/S01/wand E04.mkv", "/wand film.mkv"];
    assert_eq!(search(None, RelPath::root()), everywhere);
    let below = search(Some(root.id), names(&["Series"]));
    assert_eq!(
        below,
        ["/Series/S01/wand E04.mkv"],
        "from the root, not the folder"
    );
    // What it found can be opened.
    let file = wait(peer.open(root.id, names(&["Series", "S01", "wand E04.mkv"])));
    assert!(file.is_ok());
}

#[test]
fn what_a_client_plays_and_keeps_stays_on_the_server() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("film.mkv"), b"...").unwrap();
    let (server, client) = (node(), node());
    serve(&server, folder.path());
    let peer = let_in(&server, &client);
    let root = wait(peer.roots()).unwrap()[0].id;
    let film = || names(&["film.mkv"]);

    wait(peer.record(root, film(), 12.0, 60.0)).unwrap();
    let chosen = Chosen("{}".into());
    wait(peer.choose(root, film(), chosen.clone())).unwrap();
    let remembered = wait(peer.remembered(root, film())).unwrap();
    assert_eq!(
        remembered.progress.map(|progress| progress.position),
        Some(12.0)
    );
    assert_eq!(remembered.chosen, Some(chosen));

    let kept = Kept::Chosen {
        name: "film.fr.srt".into(),
    };
    let name = wait(peer.keep_subtitles(root, film(), kept, b"text".to_vec())).unwrap();
    assert_eq!(
        wait(peer.subtitles(root, film())).unwrap(),
        std::slice::from_ref(&name)
    );
    assert_eq!(
        wait(peer.read_subtitles(root, film(), name)).unwrap(),
        b"text"
    );
    // Only a file found with the video is read, whatever its name says.
    let elsewhere = wait(peer.read_subtitles(root, film(), "../film.mkv".into()));
    assert!(matches!(
        elsewhere,
        Err(ClientError::Refusal(Refusal::NotFound))
    ));
}

#[test]
fn what_a_client_remembers_outlives_a_change_of_the_library() {
    let (folder, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let season = folder.path().join("S01");
    fs::create_dir(&season).unwrap();
    for name in ["E01.mkv", "E02.mkv"] {
        fs::write(season.join(name), b"...").unwrap();
    }
    let (server, client) = (node(), node());
    serve(&server, folder.path());
    let peer = let_in(&server, &client);
    let root = wait(peer.roots()).unwrap()[0].id;
    let siblings = || wait(peer.siblings(root, names(&["S01", "E02.mkv"])));
    let expected = [names(&["S01", "E01.mkv"]), names(&["S01", "E02.mkv"])];
    assert_eq!(siblings().unwrap(), expected);

    // Another folder takes its place.
    let (folder, other) = (folder.path().to_owned(), other.path().to_owned());
    server.set_roots(vec![other.clone(), folder]);
    assert_eq!(siblings().unwrap(), expected);
    server.set_roots(vec![other]);
    assert!(matches!(
        siblings(),
        Err(ClientError::Refusal(Refusal::NotFound))
    ));
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_library_is_refused() {
    let (folder, secret) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::os::unix::fs::symlink(secret.path(), folder.path().join("out")).unwrap();
    let (server, client) = (node(), node());
    serve(&server, folder.path());
    let peer = let_in(&server, &client);
    let root = wait(peer.roots()).unwrap()[0].id;
    let listed = wait(peer.list(root, names(&["out"])));
    assert!(matches!(
        listed,
        Err(ClientError::Refusal(Refusal::Forbidden))
    ));
}

#[test]
fn a_file_reads_the_same_after_any_seek() {
    let folder = tempfile::tempdir().unwrap();
    let bytes: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 + i / 251) as u8).collect();
    fs::write(folder.path().join("film.mkv"), &bytes).unwrap();
    let (server, client) = (node(), node());
    serve(&server, folder.path());
    let peer = let_in(&server, &client);
    let root = wait(peer.roots()).unwrap()[0].id;
    let remote = wait(peer.open(root, names(&["film.mkv"]))).unwrap();
    let mut reader = remote.file.reader();

    let mut read_at = |offset: u64, len: usize| {
        reader.seek(SeekFrom::Start(offset)).unwrap();
        let mut read = vec![0; len];
        let mut filled = 0;
        while filled < len {
            match reader.read(&mut read[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => panic!("{e}"),
            }
        }
        read.truncate(filled);
        read
    };
    // From the start, a little further (skipped), back, far, past the end.
    for (offset, len) in [
        (0, 100_000),
        (150_000, 1000),
        (10, 50),
        (2_500_000, 600_000),
    ] {
        let expected = &bytes[offset as usize..(offset as usize + len).min(bytes.len())];
        assert!(read_at(offset, len) == expected, "at {offset}");
    }
}

#[test]
fn a_video_of_another_device_plays_and_seeks() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("film.mkv");
    let generated = std::process::Command::new("ffmpeg")
        .args(["-loglevel", "error", "-f", "lavfi"])
        .args(["-i", "testsrc=size=160x120:rate=10:duration=4"])
        .args(["-pix_fmt", "yuv420p", "-c:v", "libvpx-vp9", "-g", "20"])
        .args(["-deadline", "realtime"])
        .arg(&path)
        .status();
    match generated {
        Ok(status) => assert!(status.success()),
        Err(e) => {
            eprintln!("skipping: cannot run ffmpeg ({e})");
            return;
        }
    }
    let (server, client) = (node(), node());
    serve(&server, folder.path());
    let peer = let_in(&server, &client);
    let root = wait(peer.roots()).unwrap()[0].id;
    let remote = wait(peer.open(root, names(&["film.mkv"]))).unwrap();
    let options = engine::Options {
        audio: engine::AudioMode::Disabled,
        hw: engine::HwMode::Disabled,
        gpu_pictures: false,
        known_bars: None,
    };
    let mut player = engine::Player::open_with(engine::Location::Remote(remote), options).unwrap();

    // Plays from the start, then from near the end.
    let shown = |player: &mut engine::Player| {
        let give_up = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            assert!(std::time::Instant::now() < give_up, "no picture");
            let poll = player.poll(std::time::Instant::now());
            if let Some(frame) = poll.frame.filter(|_| poll.changed) {
                return frame.pts;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    assert!(shown(&mut player) < 0.5);
    player.seek(3.5);
    let after_seek = shown(&mut player);
    assert!(after_seek >= 3.4, "{after_seek}");
}
