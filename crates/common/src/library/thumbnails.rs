//! The pictures of the media, made once and kept on the disk as JPEG, for the
//! library of this machine and for the devices it shares it with.

use std::fs;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::Cursor;
use std::path::Path;

use anyhow::Context as _;
use engine::Thumbnail;
use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage};
use log::{debug, warn};

/// Largest size of a picture, in pixels.
const WIDTH: u32 = 400;
const HEIGHT: u32 = 225;
const QUALITY: u8 = 80;

/// The picture of `media`, a JPEG: read from `cache`, or made and written
/// there. `None` if there is none. Blocks.
pub fn jpeg(media: &Path, cache: &Path) -> Option<Vec<u8>> {
    let file = cache_name(media).map(|name| cache.join(name));
    if let Some(bytes) = file.as_deref().and_then(|file| fs::read(file).ok()) {
        return Some(bytes);
    }
    let made = Thumbnail::of(media, WIDTH, HEIGHT)
        .inspect_err(|e| debug!("no thumbnail: {e}"))
        .ok()?;
    let bytes = encode(&made)
        .inspect_err(|e| warn!("cannot encode a thumbnail: {e:#}"))
        .ok()?;
    if let Some(file) = &file
        && let Err(e) = write(&bytes, file)
    {
        warn!("cannot write the thumbnail {}: {e:#}", file.display());
    }
    Some(bytes)
}

/// Changes with the file, so that an old picture is never shown. The hash may
/// differ in another version of Rust: pictures are then made again.
fn cache_name(media: &Path) -> Option<String> {
    let data = fs::metadata(media).ok()?;
    let mut hasher = DefaultHasher::new();
    (media, data.len(), data.modified().ok()?).hash(&mut hasher);
    (WIDTH, HEIGHT, QUALITY).hash(&mut hasher);
    Some(format!("{:016x}.jpg", hasher.finish()))
}

/// The pixels of a JPEG made by [`jpeg`], in BGRA. `None` if it is damaged.
pub fn decode(jpeg: &[u8]) -> Option<Thumbnail> {
    let image = image::load(Cursor::new(jpeg), ImageFormat::Jpeg)
        .inspect_err(|e| warn!("cannot read a thumbnail: {e}"))
        .ok()?
        .into_rgb8();
    Some(Thumbnail {
        width: image.width(),
        height: image.height(),
        pixels: (image.pixels())
            .flat_map(|pixel| {
                let [r, g, b] = pixel.0;
                [b, g, r, 0xFF]
            })
            .collect(),
    })
}

fn encode(thumbnail: &Thumbnail) -> anyhow::Result<Vec<u8>> {
    let rgb = (thumbnail.pixels.as_chunks::<4>().0.iter())
        .flat_map(|&[b, g, r, _]| [r, g, b])
        .collect();
    let image = RgbImage::from_raw(thumbnail.width, thumbnail.height, rgb)
        .context("the picture is incomplete")?;
    let mut bytes = Vec::new();
    image.write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, QUALITY))?;
    Ok(bytes)
}

fn write(bytes: &[u8], file: &Path) -> anyhow::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    // Never leaves half a file behind, even with two windows.
    let partial = file.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&partial, bytes)?;
    fs::rename(&partial, file)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cached_picture_keeps_its_colours() {
        let orange = [0x20, 0x80, 0xF0, 0xFF]; // B, G, R, A
        let made = Thumbnail {
            width: 16,
            height: 8,
            pixels: orange.repeat(16 * 8),
        };
        let read = decode(&encode(&made).unwrap()).unwrap();
        assert_eq!((read.width, read.height), (16, 8));
        let close = |(a, b): (&u8, &u8)| a.abs_diff(*b) < 8;
        assert!(read.pixels.iter().zip(&made.pixels).all(close));
    }
}
