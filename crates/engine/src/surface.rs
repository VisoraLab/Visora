//! Pictures left in GPU memory, for front-ends that draw with the GPU.
//!
//! Copying a picture to main memory, converting it and sending it back to the
//! GPU is most of the CPU cost of playing a video. A dma-buf avoids it: it is
//! a file descriptor that stands for GPU memory, and that another graphics
//! API, such as Vulkan, can open.
//!
//! The picture is still YUV, in two planes: the front-end's shader has to
//! convert it, using [`GpuSurface::yuv_to_rgb`].
#![allow(unsafe_code)]

use std::fmt;
use std::os::fd::BorrowedFd;

use ffmpeg_next::{self as ffmpeg, ffi, util::chroma, util::frame};

use crate::color::Colors;
use crate::hw::SurfaceReader;
use crate::look::Look;
use crate::video::Converter;

/// How the pixels of a [`GpuSurface`] are stored: a plane of luma (Y), then a
/// plane of interleaved chroma (U, V) with half the width and height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceFormat {
    /// 8 bits per value.
    Nv12,
    /// 10 bits per value, in the high bits of 16.
    P010,
}

/// Where one plane of a [`GpuSurface`] is.
#[derive(Debug, Clone, Copy)]
pub struct Plane<'a> {
    /// The dma-buf. Both planes can be in the same one.
    pub fd: BorrowedFd<'a>,
    /// How pixels are arranged in memory: GPUs rarely store them row by row.
    /// One of the `DRM_FORMAT_MOD_*` constants of Linux.
    pub modifier: u64,
    /// Start of the plane, in bytes.
    pub offset: u64,
    /// Bytes from one row to the next.
    pub stride: u64,
}

/// A decoded picture in GPU memory.
///
/// The decoder writes to that memory again once this is dropped, so it must be
/// kept until the GPU has finished drawing it. Not much longer though: the
/// decoder only has a few of them, and stops when it runs out.
pub struct GpuSurface {
    /// The decoder's picture.
    surface: frame::Video,
    /// The same as dma-bufs: `data[0]` is an `AVDRMFrameDescriptor`, checked
    /// by `export`. It owns the file descriptors.
    exported: frame::Video,
    format: SurfaceFormat,
    colors: Colors,
    look: Look,
}

impl GpuSurface {
    /// Shares the memory of `surface`, once the GPU has finished decoding it.
    pub(crate) fn export(surface: &frame::Video, look: Look) -> Result<Self, ffmpeg::Error> {
        let mut exported = frame::Video::empty();
        // Reading requires the picture to be complete: FFmpeg waits for that.
        let flags = ffi::AV_HWFRAME_MAP_READ as i32 | ffi::AV_HWFRAME_MAP_DIRECT as i32;
        // SAFETY: both frames are valid, and `exported` is empty apart from
        // the wanted format, as required.
        let ret = unsafe {
            (*exported.as_mut_ptr()).format = ffi::AVPixelFormat::AV_PIX_FMT_DRM_PRIME as i32;
            ffi::av_hwframe_map(exported.as_mut_ptr(), surface.as_ptr(), flags)
        };
        if ret < 0 {
            return Err(ffmpeg::Error::from(ret));
        }
        let format = check(descriptor(&exported)).ok_or(ffmpeg::Error::PatchWelcome)?;
        Ok(Self {
            // Another reference to the same picture, not a copy.
            surface: reference(surface)?,
            exported,
            format,
            colors: Colors::of(surface),
            look,
        })
    }

    /// Width and height of the luma plane, before any rotation.
    pub fn size(&self) -> (u32, u32) {
        (self.surface.width(), self.surface.height())
    }

    /// Rows of the matrix from `(x, y, 1)`, a place on screen, to the place of the
    /// planes to show there. Both from 0 to 1, from the top left.
    pub fn position_matrix(&self) -> [[f32; 3]; 2] {
        self.look
            .orientation
            .matrix()
            .map(|row| row.map(|value| value as f32))
    }

    pub fn format(&self) -> SurfaceFormat {
        self.format
    }

    /// The luma plane, then the chroma plane.
    pub fn planes(&self) -> [Plane<'_>; 2] {
        let descriptor = descriptor(&self.exported);
        [0, 1].map(|layer| {
            let plane = &descriptor.layers[layer].planes[0];
            let object = &descriptor.objects[plane.object_index as usize];
            Plane {
                // SAFETY: open for as long as `self.exported` lives, which the
                // lifetime of the result does not exceed.
                fd: unsafe { BorrowedFd::borrow_raw(object.fd) },
                modifier: object.format_modifier,
                offset: plane.offset as u64,
                stride: plane.pitch as u64,
            }
        })
    }

    /// Rows of the matrix that turns `(y, u, v, 1)` into red, green and blue.
    /// Everything goes from 0 to 1, as when a shader reads and writes it.
    pub fn yuv_to_rgb(&self) -> [[f32; 4]; 3] {
        // A 10-bit value is in the high bits of 16: 1023 reads as 0.99.
        let (bits, scale) = match self.format {
            SurfaceFormat::Nv12 => (8, 1.0),
            SurfaceFormat::P010 => (10, 65535.0 / (1023.0 * 64.0)),
        };
        self.look
            .colors
            .after(self.colors.matrix(bits))
            .map(|[y, u, v, one]| [y * scale, u * scale, v * scale, one].map(|value| value as f32))
    }

    /// How far chroma samples are to the left and to the top of the center of
    /// the 2x2 pixels they color, in pixels.
    pub fn chroma_offset(&self) -> [f32; 2] {
        match self.surface.chroma_location() {
            chroma::Location::Center => [0.0, 0.0],
            chroma::Location::TopLeft => [0.5, 0.5],
            chroma::Location::Top => [0.0, 0.5],
            // The usual one, also when it is not specified.
            _ => [0.5, 0.0],
        }
    }

    /// Copies the picture to main memory, as opaque pixels, oriented as displayed,
    /// each the bytes B, G, R, A. Slow: this is for when the GPU that draws
    /// cannot use the surface.
    pub fn read(&self) -> Result<Vec<u8>, crate::Error> {
        let pixels = SurfaceReader::default()
            .read(&self.surface)
            .map_err(crate::Error::Surface)?;
        let pixels =
            Converter::convert(&mut None, &pixels, self.colors).map_err(crate::Error::Surface)?;
        let (width, height) = self.size();
        Ok(self.look.apply(pixels, width, height))
    }
}

impl fmt::Debug for GpuSurface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GpuSurface")
            .field("format", &self.format)
            .field("planes", &self.planes())
            .finish_non_exhaustive()
    }
}

fn descriptor(exported: &frame::Video) -> &ffi::AVDRMFrameDescriptor {
    // SAFETY: only called on frames successfully mapped to DRM_PRIME, whose
    // `data[0]` points to a descriptor living as long as the frame.
    unsafe { &*(*exported.as_ptr()).data[0].cast() }
}

/// The format, if the layout is one that [`GpuSurface`] can describe: two
/// layers of a single plane. Some GPUs add planes of compression data.
fn check(descriptor: &ffi::AVDRMFrameDescriptor) -> Option<SurfaceFormat> {
    const R8: u32 = u32::from_le_bytes(*b"R8  ");
    const GR88: u32 = u32::from_le_bytes(*b"GR88");
    const R16: u32 = u32::from_le_bytes(*b"R16 ");
    const GR32: u32 = u32::from_le_bytes(*b"GR32");
    if descriptor.nb_layers != 2 {
        return None;
    }
    let [luma, chroma, ..] = &descriptor.layers;
    for layer in [luma, chroma] {
        let object = usize::try_from(layer.planes[0].object_index).ok()?;
        if layer.nb_planes != 1 || object >= usize::try_from(descriptor.nb_objects).ok()? {
            return None;
        }
    }
    match (luma.format, chroma.format) {
        (R8, GR88) => Some(SurfaceFormat::Nv12),
        (R16, GR32) => Some(SurfaceFormat::P010),
        _ => None,
    }
}

fn reference(frame: &frame::Video) -> Result<frame::Video, ffmpeg::Error> {
    let mut copy = frame::Video::empty();
    // SAFETY: both frames are valid, and `copy` is empty as required.
    let ret = unsafe { ffi::av_frame_ref(copy.as_mut_ptr(), frame.as_ptr()) };
    if ret < 0 {
        return Err(ffmpeg::Error::from(ret));
    }
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ffmpeg_next::format::Pixel;
    use ffmpeg_next::software::scaling;
    use ffmpeg_next::util::color::{Range, Space};

    /// The matrix given to shaders converts like swscale does.
    #[test]
    fn matrix_matches_the_cpu_conversion() {
        for space in [Space::BT709, Space::SMPTE170M, Space::BT2020NCL] {
            for range in [Range::MPEG, Range::JPEG] {
                for (y, u, v) in [
                    (120, 100, 140),
                    (60, 128, 128),
                    (180, 140, 90),
                    (90, 150, 130),
                ] {
                    let mut frame = frame::Video::new(Pixel::YUV444P, 64, 64);
                    frame.set_color_space(space);
                    frame.set_color_range(range);
                    for (plane, value) in [y, u, v].into_iter().enumerate() {
                        frame.data_mut(plane).fill(value);
                    }
                    let colors = Colors::of(&frame);
                    let flags = scaling::Flags::ACCURATE_RND;
                    let mut scaler =
                        scaling::Context::get(Pixel::YUV444P, 64, 64, Pixel::BGRA, 64, 64, flags)
                            .unwrap();
                    colors.apply(&mut scaler);
                    let mut bgra = frame::Video::empty();
                    scaler.run(&frame, &mut bgra).unwrap();

                    let values = [y, u, v].map(|value| f64::from(value) / 255.0);
                    let [blue, green, red] = [0, 1, 2].map(|i| f64::from(bgra.data(0)[i]));
                    for (row, cpu) in colors.matrix(8).iter().zip([red, green, blue]) {
                        let gpu: f64 =
                            row.iter().zip(values).map(|(m, x)| m * x).sum::<f64>() + row[3];
                        let gpu = (gpu * 255.0).clamp(0.0, 255.0);
                        assert!((gpu - cpu).abs() <= 2.0, "{space:?} {range:?}: {gpu} {cpu}");
                    }
                }
            }
        }
    }
}
