//! Thumbnails of small files generated with the `ffmpeg` CLI.
//!
//! Skipped (with a message) when `ffmpeg` is not installed.

use std::path::{Path, PathBuf};
use std::process::Command;

use engine::{Error, Thumbnail};

fn generate(out: PathBuf, args: &[&str]) -> Option<PathBuf> {
    let status = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y"])
        .args(args)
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

/// B, G and R in the middle of the picture.
fn middle(thumbnail: &Thumbnail) -> [u8; 3] {
    let (w, h) = (thumbnail.width as usize, thumbnail.height as usize);
    assert_eq!(thumbnail.pixels.len(), w * h * 4);
    let at = (h / 2 * w + w / 2) * 4;
    thumbnail.pixels[at..at + 3].try_into().unwrap()
}

#[test]
fn skips_the_start_and_keeps_the_displayed_proportions() {
    let dir = tempfile::tempdir().unwrap();
    // Black for 0.5 s, then red. Pixels twice as wide as they are high.
    let Some(path) = generate(
        dir.path().join("movie.webm"),
        &[
            "-f",
            "lavfi",
            "-i",
            "color=black:size=320x320:rate=10:duration=0.5[a];\
             color=red:size=320x320:rate=10:duration=9.5[b];\
             [a][b]concat,setsar=2",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
            "-g",
            "5",
        ],
    ) else {
        return;
    };
    let thumbnail = Thumbnail::of(&path, 200, 200).unwrap();
    assert_eq!((thumbnail.width, thumbnail.height), (200, 100));
    let [b, g, r] = middle(&thumbnail);
    assert!(r > 200 && g < 50 && b < 50, "{:?}", (r, g, b));

    let whole = Thumbnail::of(&path, 5000, 5000).unwrap();
    assert_eq!((whole.width, whole.height), (640, 320), "never enlarged");
}

#[test]
fn shows_the_cover_of_an_audio_file() {
    let dir = tempfile::tempdir().unwrap();
    let args = "-f lavfi -i sine=duration=5 -f lavfi -i color=blue:size=64x64:duration=0.04 \
                -c:a flac -c:v png -disposition:v attached_pic";
    let args: Vec<_> = args.split_whitespace().collect();
    let Some(path) = generate(dir.path().join("song.flac"), &args) else {
        return;
    };
    let [b, _, r] = middle(&Thumbnail::of(&path, 200, 200).unwrap());
    assert!(b > 200 && r < 50);
}

#[test]
fn a_file_without_picture_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let args = ["-f", "lavfi", "-i", "sine=duration=1"];
    let Some(path) = generate(dir.path().join("song.wav"), &args) else {
        return;
    };
    let result = Thumbnail::of(&path, 200, 200);
    assert!(matches!(result, Err(Error::NoPicture(_))));
    let missing = Thumbnail::of(Path::new("missing.mp4"), 200, 200);
    assert!(matches!(missing, Err(Error::Open { .. })));
}
