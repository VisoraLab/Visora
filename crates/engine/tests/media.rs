//! What a file says of itself, on one generated with the `ffmpeg` CLI.
//!
//! Skipped (with a message) when `ffmpeg` is not installed.

use std::fs;
use std::process::Command;

use engine::{AudioMode, Options, Player};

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
