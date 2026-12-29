//! The pictures of the media: which ones to make, and those kept in memory
//! and on the disk.

use std::collections::HashMap;
use std::fs;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use engine::Thumbnail;
use gpui::{ImageFrame, RenderImage};
use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage};
use log::{debug, warn};

use super::Address;

/// Largest size of a picture, in pixels.
const WIDTH: u32 = 400;
const HEIGHT: u32 = 225;
const QUALITY: u8 = 80;
/// Pictures made at the same time: leaves most of the CPU to the player.
const WORKERS: usize = 2;
/// Pictures kept in memory, at most 360 kB each, unless more are visible.
const MAX_KEPT: usize = 256;

enum Thumb {
    /// Being made.
    Pending,
    Ready {
        image: Arc<RenderImage>,
        /// When it was last visible, in calls to [`Thumbnails::want`].
        used: u64,
    },
    /// There is no picture in the file.
    Missing,
}

#[derive(Default)]
pub struct Thumbnails {
    thumbs: HashMap<Address, Thumb>,
    /// What is visible and not made yet, the first one last.
    wanted: Vec<Address>,
    /// Counts the calls to [`Self::want`].
    clock: u64,
    working: usize,
}

impl Thumbnails {
    /// To be called with all the media on screen, whenever that changes. Those
    /// that were asked for before and are no longer visible are forgotten.
    pub fn want<'a>(&mut self, visible: impl DoubleEndedIterator<Item = &'a Address>) {
        self.clock += 1;
        self.wanted.clear();
        for media in visible.rev() {
            match self.thumbs.get_mut(media) {
                Some(Thumb::Ready { used, .. }) => *used = self.clock,
                Some(Thumb::Pending | Thumb::Missing) => {}
                None => self.wanted.push(media.clone()),
            }
        }
    }

    /// The next media to make the picture of, if it is time for it.
    /// [`Self::finish`] must follow.
    pub fn start(&mut self) -> Option<Address> {
        if self.working == WORKERS {
            return None;
        }
        let media = self.wanted.pop()?;
        self.working += 1;
        self.thumbs.insert(media.clone(), Thumb::Pending);
        Some(media)
    }

    /// Takes the picture made. Gives back the images to free, those that have
    /// not been visible for the longest time.
    pub fn finish(
        &mut self,
        media: Address,
        image: Option<Arc<RenderImage>>,
    ) -> Vec<Arc<RenderImage>> {
        self.working -= 1;
        let thumb = match image {
            Some(image) => Thumb::Ready {
                image,
                used: self.clock,
            },
            None => Thumb::Missing,
        };
        self.thumbs.insert(media, thumb);

        let mut hidden: Vec<_> = (self.thumbs.iter())
            .filter_map(|(media, thumb)| match thumb {
                Thumb::Ready { used, .. } => Some((*used, media)),
                Thumb::Pending | Thumb::Missing => None,
            })
            .collect();
        let excess = hidden.len().saturating_sub(MAX_KEPT);
        hidden.retain(|(used, _)| *used < self.clock);
        hidden.sort_unstable_by_key(|(used, _)| *used);
        let old: Vec<_> = (hidden.into_iter().take(excess))
            .map(|(_, media)| media.clone())
            .collect();
        old.iter()
            .filter_map(|media| match self.thumbs.remove(media)? {
                Thumb::Ready { image, .. } => Some(image),
                Thumb::Pending | Thumb::Missing => None,
            })
            .collect()
    }

    pub fn image(&self, media: &Address) -> Option<Arc<RenderImage>> {
        match self.thumbs.get(media)? {
            Thumb::Ready { image, .. } => Some(image.clone()),
            Thumb::Pending | Thumb::Missing => None,
        }
    }

    /// Gives another chance to the files without a picture: they may have been
    /// incomplete.
    pub fn retry(&mut self) {
        self.thumbs
            .retain(|_, thumb| !matches!(thumb, Thumb::Missing));
    }
}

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

/// The picture to show, from a JPEG made by [`jpeg`], here or on another
/// device. `None` if it is damaged. Blocks.
pub fn image(jpeg: &[u8]) -> Option<Arc<RenderImage>> {
    let Thumbnail {
        width,
        height,
        pixels,
    } = decode(jpeg)?;
    ImageFrame::from_bgra(width, height, pixels, Duration::ZERO)
        .inspect_err(|e| warn!("cannot show a thumbnail: {e:#}"))
        .ok()
        .map(|frame| Arc::new(RenderImage::from_frames([frame])))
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

/// `None` if it is damaged.
fn decode(jpeg: &[u8]) -> Option<Thumbnail> {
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

    fn image() -> Option<Arc<RenderImage>> {
        let frame = ImageFrame::from_bgra(1, 1, vec![0; 4], Duration::ZERO).unwrap();
        Some(Arc::new(RenderImage::from_frames([frame])))
    }

    fn media(name: &str) -> Address {
        Address::Local(name.into())
    }

    fn want(thumbnails: &mut Thumbnails, names: &[&str]) {
        let media: Vec<_> = names.iter().map(|name| media(name)).collect();
        thumbnails.want(media.iter());
    }

    #[test]
    fn makes_what_is_visible_first() {
        let mut thumbnails = Thumbnails::default();
        want(&mut thumbnails, &["a", "b", "c", "d"]);
        assert_eq!(thumbnails.start(), Some(media("a")));
        assert_eq!(thumbnails.start(), Some(media("b")));
        assert_eq!(thumbnails.start(), None, "enough at the same time");

        want(&mut thumbnails, &["b", "y", "z"]); // scrolled
        thumbnails.finish(media("a"), None);
        assert_eq!(thumbnails.start(), Some(media("y")));
        want(&mut thumbnails, &["a"]);
        thumbnails.finish(media("b"), image());
        assert_eq!(thumbnails.start(), None, "a has no picture");
        thumbnails.retry();
        want(&mut thumbnails, &["a"]);
        assert_eq!(thumbnails.start(), Some(media("a")));
    }

    #[test]
    fn frees_only_what_is_hidden() {
        let mut thumbnails = Thumbnails::default();
        let names: Vec<_> = (0..MAX_KEPT + 2).map(|i| i.to_string()).collect();
        let visible = |thumbnails: &mut Thumbnails, names: &[String]| {
            let media: Vec<_> = names.iter().map(|name| media(name)).collect();
            thumbnails.want(media.iter());
        };
        visible(&mut thumbnails, &names);
        let mut freed = 0;
        while let Some(path) = thumbnails.start() {
            freed += thumbnails.finish(path, image()).len();
        }
        assert_eq!(freed, 0, "all of them are visible");

        visible(&mut thumbnails, &names[1..]);
        want(&mut thumbnails, &["new"]);
        let path = thumbnails.start().unwrap();
        assert_eq!(thumbnails.finish(path, image()).len(), 3);
        assert!(thumbnails.image(&media("0")).is_none(), "the oldest");
        assert!(thumbnails.image(&media("new")).is_some());
    }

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
