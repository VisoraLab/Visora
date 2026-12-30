//! What a file says of itself, on one generated with the `ffmpeg` CLI.
//!
//! Skipped (with a message) when `ffmpeg` is not installed.

use std::fs;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use engine::{AudioMode, Bars, Look, Options, Orientation, Player, Rotation};

#[test]
fn chapters_and_duration() {
    let dir = tempfile::tempdir().unwrap();
    let chapters = dir.path().join("chapters.txt");
    fs::write(
        &chapters,
        ";FFMETADATA1\n\
         [CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=1500\ntitle=Winter\n\
         [CHAPTER]\nTIMEBASE=1/1000\nSTART=1500\nEND=3000\n",
    )
    .unwrap();
    let path = dir.path().join("sound.mka");
    let status = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-f", "lavfi"])
        .args(["-i", "sine=duration=3", "-i"])
        .arg(&chapters)
        .args(["-map_metadata", "1", "-map_chapters", "1", "-c:a", "flac"])
        .arg(&path)
        .status();
    match status {
        Ok(status) => assert!(status.success()),
        Err(e) => return eprintln!("skipping: cannot run ffmpeg ({e})"),
    }

    let duration = engine::duration(&path).unwrap().unwrap();
    assert!((duration - 3.0).abs() < 0.1, "{duration}");

    let options = Options {
        audio: AudioMode::Disabled,
        ..Options::default()
    };
    let player = Player::open_with(&path, options).unwrap();
    let chapters = &player.info().chapters;
    let found: Vec<_> = (chapters.iter())
        .map(|chapter| (chapter.title.as_deref(), chapter.start))
        .collect();
    assert_eq!(found, [(Some("Winter"), 0.0), (None, 1.5)]);
}

#[test]
fn black_bars_written_in_the_pictures() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wide.mkv");
    // A 2:1 film in a 16:9 picture, as many are sold.
    let status = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-f", "lavfi"])
        .args(["-i", "testsrc=size=320x160:rate=10:duration=6"])
        .args(["-vf", "pad=320:180:0:10:black", "-c:v", "ffv1"])
        .arg(&path)
        .status();
    match status {
        Ok(status) => assert!(status.success()),
        Err(e) => return eprintln!("skipping: cannot run ffmpeg ({e})"),
    }

    let options = Options {
        audio: AudioMode::Disabled,
        ..Options::default()
    };
    let mut player = Player::open_with(&path, options).unwrap();
    let give_up = Instant::now() + Duration::from_secs(10);
    let found = loop {
        if let Some(found) = player.poll(Instant::now()).bars_found {
            break found;
        }
        assert!(Instant::now() < give_up, "no bars found");
        thread::sleep(Duration::from_millis(5));
    };
    let bar = 10.0 / 180.0;
    let expected = Bars {
        top: bar,
        bottom: bar,
        ..Bars::default()
    };
    assert_eq!(found, expected);
    assert_eq!(player.black_bars(), Some(expected));

    player.set_look(Look {
        orientation: Orientation {
            rotation: Rotation::Quarter,
            ..Orientation::default()
        },
        ..Look::default()
    });
    let turned = player.black_bars().unwrap();
    assert_eq!((turned.left, turned.right, turned.top), (bar, bar, 0.0));

    // Known, they are not looked for again.
    let known = Options {
        known_bars: Some(Bars::default()),
        ..options
    };
    let mut player = Player::open_with(&path, known).unwrap();
    assert_eq!(player.black_bars(), None);
    let give_up = Instant::now() + Duration::from_millis(500);
    while Instant::now() < give_up {
        assert_eq!(player.poll(Instant::now()).bars_found, None);
        thread::sleep(Duration::from_millis(5));
    }
}
