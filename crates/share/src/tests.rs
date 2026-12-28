//! Two nodes on this machine: a server and its client.

use std::collections::HashSet;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

use crate::node::Network;
use crate::{
    ClientError, Decision, Entry, Kind, Library, Node, Peer, Refusal, RelPath, SecretKey,
    ServerEvent,
};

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
fn a_folder_shows_its_media_and_subtitles_only() {
    let folder = tempfile::tempdir().unwrap();
    for file in ["film.mkv", "film.fr.srt", "notes.txt", ".hidden.mkv"] {
        fs::write(folder.path().join(file), b"...").unwrap();
    }
    fs::create_dir(folder.path().join("Series")).unwrap();
    let (server, client) = (node(), node());
    serve(&server, folder.path());
    let peer = let_in(&server, &client);

    let roots = wait(peer.roots()).unwrap();
    assert_eq!(roots.len(), 1);
    let mut entries = wait(peer.list(roots[0].id, RelPath::root())).unwrap();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let kinds: Vec<_> = entries
        .iter()
        .map(|Entry { name, kind, .. }| (name.as_str(), *kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("Series", Kind::Folder),
            ("film.fr.srt", Kind::Subtitles),
            ("film.mkv", Kind::Video),
        ]
    );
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
