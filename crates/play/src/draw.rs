//! CPU blitting into the window buffer.

use engine::VideoFrame;

/// Draws `frame` into `buf` (`width * height` pixels), scaled to fit with
/// black bars and the aspect ratio preserved. Nearest-neighbour: crude, but
/// this is a dev tool; the real app will scale on the GPU.
pub fn fit(buf: &mut [u32], width: u32, height: u32, frame: Option<&VideoFrame>) {
    buf.fill(0);
    let Some(frame) = frame else { return };
    // `play` never asks for pictures in GPU memory.
    let Some(pixels) = frame.pixels() else { return };
    let Some(rect) = Rect::fit(frame.width, frame.height, width, height) else {
        return;
    };

    // Source column for every destination column, computed once per draw.
    let src_x: Vec<usize> = (0..rect.w)
        .map(|x| (x as u64 * frame.width as u64 / rect.w as u64) as usize)
        .collect();
    let (fw, fh) = (frame.width as usize, frame.height as usize);
    let pixels = pixels.as_chunks::<4>().0;

    for y in 0..rect.h {
        let sy = (y as u64 * fh as u64 / rect.h as u64) as usize;
        let src = &pixels[sy * fw..(sy + 1) * fw];
        let start = (rect.y + y) as usize * width as usize + rect.x as usize;
        let dst = &mut buf[start..start + rect.w as usize];
        for (d, &sx) in dst.iter_mut().zip(&src_x) {
            // `softbuffer` wants 0x00RRGGBB.
            *d = u32::from_le_bytes(src[sx]) & 0x00FF_FFFF;
        }
    }
}

/// Destination rectangle of the video inside the window.
#[derive(Debug, PartialEq)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Rect {
    fn fit(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Option<Self> {
        if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
            return None;
        }
        // Compare dst_w/src_w with dst_h/src_h without floats.
        let (w, h) = if dst_w as u64 * src_h as u64 <= dst_h as u64 * src_w as u64 {
            (dst_w, (dst_w as u64 * src_h as u64 / src_w as u64) as u32)
        } else {
            ((dst_h as u64 * src_w as u64 / src_h as u64) as u32, dst_h)
        };
        (w > 0 && h > 0).then(|| Rect {
            x: (dst_w - w) / 2,
            y: (dst_h - h) / 2,
            w,
            h,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_letterbox_and_pillarbox() {
        // 16:9 into a square: bars top and bottom.
        assert_eq!(
            Rect::fit(1920, 1080, 1000, 1000),
            Some(Rect {
                x: 0,
                y: 219,
                w: 1000,
                h: 562
            })
        );
        // 4:3 into 16:9: bars left and right.
        assert_eq!(
            Rect::fit(640, 480, 1920, 1080),
            Some(Rect {
                x: 240,
                y: 0,
                w: 1440,
                h: 1080
            })
        );
        assert_eq!(Rect::fit(320, 240, 0, 100), None);
    }

    #[test]
    fn fit_copies_pixels() {
        let frame = VideoFrame {
            pts: 0.0,
            width: 2,
            height: 1,
            hardware: false,
            pixel_aspect: 1.0,
            picture: engine::Picture::Pixels(vec![0, 0, 0xFF, 0xFF, 0, 0xFF, 0, 0xFF]),
        };
        let mut buf = vec![7; 4 * 2];
        fit(&mut buf, 4, 2, Some(&frame));
        assert_eq!(
            buf,
            vec![
                0xFF0000, 0xFF0000, 0x00FF00, 0x00FF00, 0xFF0000, 0xFF0000, 0x00FF00, 0x00FF00
            ]
        );
    }
}
