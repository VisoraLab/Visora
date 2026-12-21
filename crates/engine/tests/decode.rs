//! End-to-end tests on small files generated with the `ffmpeg` CLI.
//!
//! Skipped (with a message) when `ffmpeg` is not installed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use engine::{AudioMode, ClockKind, Error, HwMode, Options, Player, VideoFrame};

/// Runs `ffmpeg` with `args` to create `name` in `dir`. `None` if the CLI is missing.
fn generate(dir: &Path, name: &str, args: &[&str]) -> Option<PathBuf> {
    let out = dir.join(name);
    let status = match Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .arg(&out)
        .status()
    {
        Ok(status) => status,
        Err(e) => {
            eprintln!("skipping: cannot run ffmpeg ({e})");
            return None;
        }
    };
    assert!(status.success(), "ffmpeg failed to generate {name}");
    Some(out)
}

/// 2 s of the `testsrc` pattern at 10 fps, 320x240, VP9 in WebM.
fn testsrc(dir: &Path) -> Option<PathBuf> {
    generate(
        dir,
        "testsrc.webm",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=10:duration=2",
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
        ],
    )
}

/// Tests must not need (or use) a sound card.
const NO_AUDIO: Options = Options {
    audio: AudioMode::Disabled,
    // Same results on every machine.
    hw: HwMode::Disabled,
};

fn open(path: &Path) -> Player {
    Player::open_with(path, NO_AUDIO).expect("must open")
}

/// Plays the whole file on a simulated clock: time jumps straight to each
/// frame's deadline, so the test runs as fast as the decoder.
fn play_all(player: &mut Player) -> Vec<(f64, u32, u32, usize)> {
    let mut now = Instant::now();
    let mut shown = Vec::new();
    let give_up = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < give_up, "playback did not end");
        let poll = player.poll(now);
        if poll.changed {
            let f = poll.frame.expect("changed implies a frame");
            shown.push((f.pts, f.width, f.height, f.data.len()));
        }
        if poll.ended {
            return shown;
        }
        if poll.starved {
            // Wait for the decoder in real time, without moving the clock.
            std::thread::sleep(Duration::from_millis(1));
        } else {
            now = poll
                .next_deadline
                .expect("not ended, not starved: a deadline");
        }
    }
}

#[test]
fn decodes_every_frame_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = testsrc(dir.path()) else {
        return;
    };

    let mut player = open(&path);
    let info = player.info().clone();
    let video = info.video.expect("a video stream");
    assert_eq!((video.width, video.height), (320, 240));
    assert_eq!(video.codec, "vp9");
    assert_eq!(info.clock, ClockKind::Wall);
    let duration = info.duration.expect("webm knows its duration");
    assert!((duration - 2.0).abs() < 0.1, "duration {duration}");

    let shown = play_all(&mut player);
    assert_eq!(shown.len(), 20, "frames shown: {shown:?}");
    assert_eq!(player.dropped_frames(), 0);
    for (i, &(pts, w, h, len)) in shown.iter().enumerate() {
        assert!(
            (pts - i as f64 * 0.1).abs() < 1e-3,
            "frame {i} has pts {pts}"
        );
        assert_eq!((w, h, len), (320, 240, 320 * 240));
    }
}

#[test]
fn frames_have_real_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = testsrc(dir.path()) else {
        return;
    };

    let mut player = open(&path);
    let now = Instant::now();
    let frame = loop {
        let poll = player.poll(now);
        if let Some(f) = poll.frame {
            break f.clone();
        }
        assert!(!poll.ended, "no frame decoded");
        std::thread::sleep(Duration::from_millis(1));
    };
    // testsrc is colourful: the frame is neither black nor uniform, and the
    // alpha byte is cleared.
    assert!(frame.data.iter().any(|&p| p != frame.data[0]));
    assert!(frame.data.iter().all(|&p| p >> 24 == 0));
}

#[test]
fn late_frames_are_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = testsrc(dir.path()) else {
        return;
    };

    let mut player = open(&path);
    let start = Instant::now();
    // Start the clock on the first frame.
    while player.poll(start).frame.is_none() {
        std::thread::sleep(Duration::from_millis(1));
    }
    // Jump 1.05 s ahead: frames 0.1 ... 0.9 are late, 1.0 is due.
    let later = start + Duration::from_millis(1050);
    let mut shown = Vec::new();
    for _ in 0..1000 {
        let poll = player.poll(later);
        if poll.changed {
            shown.push(poll.frame.expect("changed implies a frame").pts);
        }
        // Not starved: the queue holds a future frame (1.1), so 1.0 is final.
        if !poll.starved {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let last = *shown.last().expect("a frame at 1.05 s");
    assert!((last - 1.0).abs() < 1e-3, "showing {last}");
    // While the decoder catches up, some late frames may be handed out by one
    // poll and replaced by the next; the others are dropped unseen. Either
    // way, the 9 late frames are skipped past.
    assert_eq!(
        player.dropped_frames() + shown.len() as u64 - 1,
        9,
        "shown {shown:?}"
    );
}

#[test]
fn missing_file_is_an_open_error() {
    let err = Player::open("/nonexistent/file.webm")
        .err()
        .expect("must fail");
    assert!(matches!(err, Error::Open { .. }), "{err}");
}

#[test]
fn file_with_sound_plays_without_sound_card() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = generate(
        dir.path(),
        "av.webm",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=10:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=2",
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
            "-c:a",
            "libopus",
        ],
    ) else {
        return;
    };
    let mut player = open(&path);
    assert!(player.info().audio.is_none(), "audio is disabled");
    assert_eq!(play_all(&mut player).len(), 20);
}

#[test]
fn audio_only_file_opens() {
    let dir = tempfile::tempdir().unwrap();
    let Some(path) = generate(
        dir.path(),
        "tone.wav",
        &["-f", "lavfi", "-i", "sine=duration=0.5"],
    ) else {
        return;
    };
    let mut player = open(&path);
    assert!(player.info().video.is_none());
    assert!(play_all(&mut player).is_empty());
}

#[test]
fn file_without_audio_or_video() {
    let dir = tempfile::tempdir().unwrap();
    let subtitles = dir.path().join("only.srt");
    std::fs::write(&subtitles, "1\n00:00:00,000 --> 00:00:01,000\nhello\n").unwrap();
    let err = Player::open_with(&subtitles, NO_AUDIO)
        .err()
        .expect("must fail");
    assert!(matches!(err, Error::NoPlayableStream(_)), "{err}");
}

/// Every frame of `path`, on a simulated clock.
fn all_frames(path: &Path, hw: HwMode) -> Vec<VideoFrame> {
    let options = Options { hw, ..NO_AUDIO };
    let mut player = Player::open_with(path, options).expect("must open");
    let mut now = Instant::now();
    let mut frames = Vec::new();
    let give_up = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < give_up, "playback did not end");
        let poll = player.poll(now);
        if poll.changed {
            frames.push(poll.frame.expect("changed implies a frame").clone());
        }
        if poll.ended {
            return frames;
        }
        if poll.starved {
            std::thread::sleep(Duration::from_millis(1));
        } else {
            now = poll.next_deadline.expect("a deadline");
        }
    }
}

#[test]
fn gpu_and_cpu_give_the_same_pictures() {
    let dir = tempfile::tempdir().unwrap();
    // 4:2:0, the only layout GPUs commonly decode. The height is not a
    // multiple of 16, so the GPU surface is taller than the picture.
    let Some(path) = generate(
        dir.path(),
        "yuv420.webm",
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=640x360:rate=10:duration=2",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
        ],
    ) else {
        return;
    };

    let gpu = all_frames(&path, HwMode::Auto);
    let cpu = all_frames(&path, HwMode::Disabled);
    assert!(cpu.iter().all(|f| !f.hardware));
    assert_eq!((gpu.len(), cpu.len()), (20, 20));
    if !gpu.iter().all(|f| f.hardware) {
        eprintln!("skipping: no GPU able to decode VP9");
        return;
    }
    for (g, c) in gpu.iter().zip(&cpu) {
        assert_eq!((g.pts, g.width, g.height), (c.pts, c.width, c.height));
        let worst = g
            .data
            .iter()
            .zip(&c.data)
            .flat_map(|(a, b)| a.to_le_bytes().into_iter().zip(b.to_le_bytes()))
            .map(|(a, b)| a.abs_diff(b))
            .max();
        // The same YUV values, converted from two memory layouts.
        assert!(worst <= Some(4), "pts {}: off by {worst:?}", g.pts);
    }
}

#[test]
fn hd_colors_are_right() {
    let dir = tempfile::tempdir().unwrap();
    // Pure colours, encoded with the matrix of each standard. Files often do
    // not name it: players are expected to guess from the size.
    for (size, matrix, name) in [("1280x720", "bt709", "hd"), ("640x480", "bt601", "sd")] {
        for (color, rgb) in [("red", 0xFF0000), ("lime", 0x00FF00), ("blue", 0x0000FF)] {
            let source = format!("color={color}:size={size}:rate=10:duration=0.2");
            let convert = format!(
                "scale=out_color_matrix={matrix}:out_range=tv,format=yuv420p,setparams=colorspace=unknown"
            );
            let Some(path) = generate(
                dir.path(),
                &format!("{name}-{color}.webm"),
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    &source,
                    "-vf",
                    &convert,
                    "-c:v",
                    "libvpx-vp9",
                    "-deadline",
                    "realtime",
                ],
            ) else {
                return;
            };
            for hw in [HwMode::Disabled, HwMode::Auto] {
                let frame = &all_frames(&path, hw)[0];
                let pixel: u32 = frame.data[frame.data.len() / 2];
                let worst = pixel
                    .to_le_bytes()
                    .into_iter()
                    .zip(u32::to_le_bytes(rgb))
                    .map(|(a, b)| a.abs_diff(b))
                    .max();
                assert!(worst <= Some(4), "{name} {color} {hw:?}: {pixel:06x}");
            }
        }
    }
}
