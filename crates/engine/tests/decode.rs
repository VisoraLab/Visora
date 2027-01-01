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
    gpu_pictures: false,
    known_bars: None,
};

fn pixels(frame: &VideoFrame) -> &[u8] {
    frame.pixels().expect("in main memory")
}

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
            shown.push((f.pts, f.width, f.height, pixels(f).len()));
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
        assert_eq!((w, h, len), (320, 240, 320 * 240 * 4));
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
    // testsrc is colourful: the frame is neither black nor uniform.
    let pixels = pixels(&frame).as_chunks::<4>().0;
    assert!(pixels.iter().any(|p| *p != pixels[0]));
    assert!(pixels.iter().all(|p| p[3] == 0xFF), "opaque");
    assert_eq!(frame.pixel_aspect, 1.0);
}

#[test]
fn pixels_have_the_shape_given_by_the_container() {
    let dir = tempfile::tempdir().unwrap();
    let args = "-f lavfi -i testsrc=size=64x64:rate=10:duration=0.5,setsar=2 \
                -pix_fmt yuv420p -c:v libvpx-vp9 -deadline realtime";
    let args: Vec<_> = args.split_whitespace().collect();
    let Some(path) = generate(dir.path(), "wide.webm", &args) else {
        return;
    };
    let frames = all_frames(&path, HwMode::Disabled);
    assert!(frames.iter().all(|frame| frame.pixel_aspect == 2.0));
    assert!(!frames.is_empty());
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
        let worst = pixels(g)
            .iter()
            .zip(pixels(c))
            .map(|(a, b)| a.abs_diff(*b))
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
                let pixel = u32::from_le_bytes(pixels(frame).as_chunks().0[0]) & 0xFF_FFFF;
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

/// 2 s of 4:2:0 video, in the given pixel format.
#[cfg(any(target_os = "linux", windows))]
fn yuv420(dir: &Path, format: &str) -> Option<PathBuf> {
    let source = "testsrc2=size=640x360:rate=25:duration=2";
    let name = format!("{format}.webm");
    #[rustfmt::skip]
    let args = [
        "-f", "lavfi", "-i", source, "-pix_fmt", format,
        "-c:v", "libvpx-vp9", "-deadline", "realtime", "-g", "10",
    ];
    generate(dir, &name, &args)
}

/// Pictures left in GPU memory are the same as those decoded by the CPU, and
/// stay intact while they are held, however many the decoder has made since.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn pictures_left_on_the_gpu_stay_intact() {
    use engine::{GpuSurface, Picture, SurfaceFormat};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    for (pixel_format, surface_format) in [
        ("yuv420p", SurfaceFormat::Nv12),
        ("yuv420p10le", SurfaceFormat::P010),
    ] {
        let Some(path) = yuv420(dir.path(), pixel_format) else {
            return;
        };
        let options = Options {
            hw: HwMode::Auto,
            gpu_pictures: true,
            ..NO_AUDIO
        };
        let mut player = Player::open_with(&path, options).unwrap();
        let expected = all_frames(&path, HwMode::Disabled);

        #[cfg(windows)]
        let drawing = other_device::Device::open();
        let check = |index: usize, surface: &GpuSurface| {
            let worst = surface
                .read()
                .unwrap()
                .iter()
                .zip(pixels(&expected[index]))
                .map(|(a, b)| a.abs_diff(*b))
                .max();
            assert!(worst <= Some(4), "{pixel_format} {index}: off by {worst:?}");
            #[cfg(windows)]
            drawing.check(surface, pixels(&expected[index]));
        };
        // What the application holds: the picture on screen, and the previous
        // ones until the GPU has drawn them.
        let mut held: std::collections::VecDeque<(usize, Arc<GpuSurface>)> = Default::default();
        let mut now = Instant::now();
        let mut shown = 0;
        loop {
            let poll = player.poll(now);
            let (changed, ended, starved) = (poll.changed, poll.ended, poll.starved);
            let deadline = poll.next_deadline;
            if changed {
                let frame = player.take_frame().unwrap();
                let Picture::Surface(surface) = frame.picture else {
                    eprintln!("skipping {pixel_format}: no GPU able to decode and share it");
                    break;
                };
                assert_eq!(surface.format(), surface_format);
                let index = (frame.pts * 25.0).round() as usize;
                held.push_back((index, surface));
                if held.len() > 4 {
                    let (index, surface) = held.pop_front().unwrap();
                    check(index, &surface);
                }
                shown += 1;
            }
            if ended {
                assert_eq!(shown, 50, "{pixel_format}");
                break;
            }
            if starved {
                std::thread::sleep(Duration::from_millis(1));
            } else if let Some(deadline) = deadline {
                now = deadline;
            }
        }
        // The pictures outlive their decoder.
        drop(player);
        for (index, surface) in held {
            check(index, &surface);
        }
    }
}

/// Reads the pictures of the decoder as the device that draws the window does.
#[cfg(windows)]
#[allow(unsafe_code)]
mod other_device {
    use std::cell::RefCell;
    use std::os::windows::io::{AsRawHandle as _, OwnedHandle};
    use std::sync::Arc;

    use engine::{GpuSurface, SurfaceFormat};
    use windows::Win32::Foundation::{HANDLE, HMODULE};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
        D3D11CreateDevice, ID3D11Device, ID3D11Device1, ID3D11DeviceContext, ID3D11Texture2D,
    };
    use windows::core::Interface as _;

    pub struct Device {
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        opened: RefCell<Option<(Arc<OwnedHandle>, ID3D11Texture2D)>>,
    }

    impl Device {
        pub fn open() -> Self {
            let (mut device, mut context) = (None, None);
            // SAFETY: valid places for what is returned.
            unsafe {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
                .unwrap();
            }
            Self {
                device: device.unwrap(),
                context: context.unwrap(),
                opened: RefCell::default(),
            }
        }

        /// Checks some pixels of `surface`, converted by its matrix, against
        /// `bgra`. Away from edges, where the chroma is not interpolated alike.
        pub fn check(&self, surface: &GpuSurface, bgra: &[u8]) {
            let (width, height) = surface.size();
            let (width, height) = (width as usize, height as usize);
            let texture = self.texture(surface);
            let wide = surface.format() == SurfaceFormat::P010;
            let matrix = surface.yuv_to_rgb();
            let (mut close, mut total) = (0, 0);
            // SAFETY: the staging texture is mapped for reading, and holds a plane
            // of `height` rows then one of half as many, each `RowPitch` apart.
            unsafe {
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                texture.GetDesc(&mut desc);
                assert_eq!(surface.texture_size(), (desc.Width, desc.Height));
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: width as u32,
                    Height: height as u32,
                    ArraySize: 1,
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                    ..desc
                };
                let mut staging = None;
                (self.device)
                    .CreateTexture2D(&desc, None, Some(&mut staging))
                    .unwrap();
                let staging = staging.unwrap();
                let visible = D3D11_BOX {
                    left: 0,
                    top: 0,
                    front: 0,
                    right: width as u32,
                    bottom: height as u32,
                    back: 1,
                };
                let index = surface.texture_index();
                self.context.CopySubresourceRegion(
                    &staging,
                    0,
                    0,
                    0,
                    0,
                    &texture,
                    index,
                    Some(&visible),
                );
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.context
                    .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .unwrap();
                let value = |row: usize, column: usize| {
                    let start = mapped
                        .pData
                        .cast::<u8>()
                        .add(row * mapped.RowPitch as usize);
                    if wide {
                        f32::from(start.cast::<u16>().add(column).read()) / 65535.0
                    } else {
                        f32::from(start.add(column).read()) / 255.0
                    }
                };
                for y in (1..height).step_by(7) {
                    for x in (0..width).step_by(6) {
                        let chroma = height + y / 2;
                        let yuv = [
                            value(y, x),
                            value(chroma, x / 2 * 2),
                            value(chroma, x / 2 * 2 + 1),
                            1.0,
                        ];
                        let pixel = &bgra[(y * width + x) * 4..][..3];
                        let near = matrix.iter().zip(pixel.iter().rev()).all(|(row, cpu)| {
                            let gpu: f32 = row.iter().zip(yuv).map(|(m, v)| m * v).sum();
                            ((gpu * 255.0).clamp(0.0, 255.0) - f32::from(*cpu)).abs() <= 6.0
                        });
                        close += usize::from(near);
                        total += 1;
                    }
                }
                self.context.Unmap(&staging, 0);
            }
            assert!(
                close * 100 >= total * 85,
                "only {close} pixels of {total} are right"
            );
        }

        fn texture(&self, surface: &GpuSurface) -> ID3D11Texture2D {
            let mut opened = self.opened.borrow_mut();
            if let Some((handle, texture)) = &*opened
                && Arc::ptr_eq(handle, surface.texture())
            {
                return texture.clone();
            }
            let handle = surface.texture();
            let device: ID3D11Device1 = self.device.cast().unwrap();
            // SAFETY: the handle is open for as long as `surface` lives.
            let texture: ID3D11Texture2D =
                unsafe { device.OpenSharedResource1(HANDLE(handle.as_raw_handle())) }.unwrap();
            *opened = Some((handle.clone(), texture.clone()));
            texture
        }
    }
}
