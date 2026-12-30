//! Subtitles of small files generated with the `ffmpeg` CLI.
//!
//! Skipped (with a message) when `ffmpeg` is not installed.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use engine::subtitles::{Origin, SubtitleFile, TextStyle, Timing, TrackId, beside};
use engine::{AudioMode, Error, HwMode, Label, Options, Player, State};

const ENGLISH: &str = "1\n00:00:00,500 --> 00:00:01,000\nHello, <i>you</i>\n\n\
                       2\n00:00:02,000 --> 00:00:03,500\nTwo\nlines\n";
const JAPANESE: &str = "1\n00:00:00,000 --> 00:00:03,900\nこんにちは\n";

/// 4 s of video at 10 fps with a key frame every second, and two tracks: the
/// English one is the default. `None` without `ffmpeg`.
fn movie(dir: &Path) -> Option<PathBuf> {
    fs::write(dir.join("en"), ENGLISH).unwrap();
    fs::write(dir.join("ja"), JAPANESE).unwrap();
    let out = dir.join("movie.mkv");
    let status = Command::new("ffmpeg")
        .current_dir(dir)
        .args(["-loglevel", "error", "-f", "lavfi"])
        .args(["-i", "testsrc=size=160x120:rate=10:duration=4"])
        .args(["-f", "srt", "-i", "ja", "-f", "srt", "-i", "en"])
        .args(["-map", "0", "-map", "1", "-map", "2"])
        .args(["-pix_fmt", "yuv420p", "-c:v", "libvpx-vp9", "-g", "10"])
        .args(["-deadline", "realtime", "-c:s:0", "ass", "-c:s:1", "srt"])
        .args(["-metadata:s:s:0", "language=jpn"])
        .args(["-metadata:s:s:0", "title=Full"])
        .args(["-metadata:s:s:1", "language=eng"])
        .args(["-disposition:s:0", "0", "-disposition:s:1", "default"])
        .arg(&out)
        .status();
    match status {
        Ok(status) => {
            assert!(status.success());
            Some(out)
        }
        Err(e) => {
            eprintln!("skipping: cannot run ffmpeg ({e})");
            None
        }
    }
}

fn open(path: &Path) -> Player {
    let options = Options {
        audio: AudioMode::Disabled,
        hw: HwMode::Disabled,
        gpu_pictures: false,
        known_bars: None,
    };
    Player::open_with(path, options).unwrap()
}

fn shown(player: &Player) -> Vec<String> {
    let cues = player.subtitles().iter();
    cues.map(|cue| cue.text.text.clone()).collect()
}

/// Polls only when asked to, until `done` or nothing more is planned. Returns
/// each change of subtitles with its position.
fn run(player: &mut Player, done: impl Fn(&Player) -> bool) -> Vec<(f64, Vec<String>)> {
    let give_up = Instant::now() + Duration::from_secs(10);
    let mut changes = Vec::new();
    loop {
        let now = Instant::now();
        assert!(now < give_up, "timeout in state {:?}", player.state());
        let poll = player.poll(now);
        let (changed, position, next) = (poll.subtitles_changed, poll.position, poll.next_deadline);
        if changed {
            changes.push((position, shown(player)));
        }
        let Some(next) = next.filter(|_| !done(player)) else {
            return changes;
        };
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
}

fn track(player: &Player, code: &str) -> TrackId {
    let is = |origin: &Origin| matches!(origin, Origin::Embedded(label) if label.language.as_deref() == Some(code));
    player.subtitle_tracks().find(|t| is(&t.origin)).unwrap().id
}

#[test]
fn subtitles_follow_the_clock() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = movie(dir.path()) else {
        return;
    };
    let mut player = open(&path);
    let tracks: Vec<_> = player.subtitle_tracks().cloned().collect();
    assert_eq!(tracks.len(), 2);
    assert!(tracks.iter().all(|t| t.supported));
    let japanese = Origin::Embedded(Label {
        language: Some("jpn".into()),
        title: Some("Full".into()),
        ..Label::default()
    });
    assert_eq!(tracks[0].origin, japanese);
    // The media asks for the English one.
    assert_eq!(player.subtitle_track(), Some(track(&player, "eng")));

    let changes = run(&mut player, |p| p.state() == State::Ended);
    let expected: [(f64, &[&str]); 4] = [
        (0.5, &["Hello, you"]),
        (1.0, &[]),
        (2.0, &["Two\nlines"]),
        (3.5, &[]),
    ];
    assert_eq!(changes.len(), expected.len(), "{changes:?}");
    for ((at, texts), (expected_at, expected)) in changes.iter().zip(expected) {
        assert!((at - expected_at).abs() < 0.08, "{at} for {expected_at}");
        assert_eq!(texts, expected);
    }
}

#[test]
fn styles_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = movie(dir.path()) else {
        return;
    };
    let mut player = open(&path);
    run(&mut player, |p| !p.subtitles().is_empty());
    let italic = TextStyle {
        italic: true,
        ..TextStyle::default()
    };
    assert_eq!(player.subtitles()[0].text.styles, [(7..10, italic)]);
}

#[test]
fn seeking_and_changing_track_while_paused() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = movie(dir.path()) else {
        return;
    };
    let mut player = open(&path);
    player.pause();
    player.seek(2.5);
    run(&mut player, |_| false); // until nothing more is planned
    assert_eq!(player.state(), State::Paused);
    assert_eq!(shown(&player), ["Two\nlines"]);

    player.select_subtitles(None);
    assert!(player.poll(Instant::now()).subtitles_changed);
    assert!(shown(&player).is_empty());

    // Backward, then the other track, known without reading it again.
    player.seek(0.7);
    let japanese = track(&player, "jpn");
    run(&mut player, |_| false);
    player.select_subtitles(Some(japanese));
    player.poll(Instant::now());
    assert_eq!(shown(&player), ["こんにちは"]);
}

#[test]
fn separate_files() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = movie(dir.path()) else {
        return;
    };
    let file = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        path
    };
    let body = "1\n00:00:00,000 --> 00:00:03,000\nL'été déjà passé, où êtes-vous ?\n";
    // As written by Windows in Western Europe.
    let old: Vec<u8> = body.chars().map(|c| u8::try_from(c).unwrap()).collect();
    let utf16: Vec<u8> = "\u{feff}"
        .chars()
        .chain(body.chars())
        .flat_map(|c| (c as u16).to_le_bytes())
        .collect();
    let vtt = "WEBVTT\n\n00:00.000 --> 00:03.000\nL'été déjà passé, où êtes-vous ?\n";
    let files = [
        file("movie.fr.srt", &old),
        file("movie.srt", &utf16),
        file("movie.vtt", vtt.as_bytes()),
    ];
    file("movie2.srt", body.as_bytes());
    assert_eq!(beside(&path), files);

    let mut player = open(&path);
    player.pause();
    run(&mut player, |_| false);
    for path in &files {
        let id = player.add_subtitles(SubtitleFile::open(path).unwrap());
        player.select_subtitles(Some(id));
        player.poll(Instant::now());
        assert_eq!(
            shown(&player),
            ["L'été déjà passé, où êtes-vous ?"],
            "{path:?}"
        );
    }

    let wrong = file("notes.srt", b"Nothing to see here.\n");
    let error = SubtitleFile::open(wrong).unwrap_err();
    assert!(matches!(error, Error::NotSubtitles(_)), "{error}");
    let error = SubtitleFile::open(dir.path().join("missing.srt")).unwrap_err();
    assert!(matches!(error, Error::ReadSubtitles { .. }), "{error}");
}

#[test]
fn all_of_them_are_found_without_playing() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = movie(dir.path()) else {
        return;
    };
    let mut player = open(&path);
    player.pause();
    // The first one is before what is read, unless the seek came too late.
    player.seek(2.5);
    run(&mut player, |_| false);
    player.load_all_cues();
    run(&mut player, |_| false);
    assert_eq!(player.cue_times().count(), 2, "each once");
}

#[test]
fn subtitles_follow_the_clock_backward() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = movie(dir.path()) else {
        return;
    };
    let mut player = open(&path);
    player.pause();
    player.seek(3.9);
    player.set_reversed(true);
    player.play();
    let changes = run(&mut player, |p| p.state() == State::Ended);
    let expected: [(f64, &[&str]); 4] = [
        (3.5, &["Two\nlines"]),
        (2.0, &[]),
        (1.0, &["Hello, you"]),
        (0.5, &[]),
    ];
    assert_eq!(changes.len(), expected.len(), "{changes:?}");
    for ((at, texts), (expected_at, expected)) in changes.iter().zip(expected) {
        assert!((at - expected_at).abs() < 0.08, "{at} for {expected_at}");
        assert_eq!(texts, expected);
    }
}

#[test]
fn delayed_subtitles_are_found_after_a_seek() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = movie(dir.path()) else {
        return;
    };
    let mut player = open(&path);
    player.pause();
    // The first one, that the pictures from there on do not come with.
    player.seek(3.7);
    run(&mut player, |_| false);
    assert!(shown(&player).is_empty());
    player.set_subtitle_timing(Timing {
        delay: 3.0,
        ..Timing::default()
    });
    run(&mut player, |_| false);
    assert_eq!(shown(&player), ["Hello, you"]);
}
