//! Pictures left in GPU memory, for front-ends that draw with the GPU.
//!
//! Copying a picture to main memory, converting it and sending it back to the
//! GPU is most of the CPU cost of playing a video. Sharing the GPU memory
//! avoids it: as dma-bufs under Linux (`dma_buf.rs`), as an `AHardwareBuffer`
//! under Android (`hardware_buffer.rs`), as a shared texture under Windows
//! (`d3d11.rs`).
//!
//! The picture is still YUV: the front-end's shader has to convert it, using
//! [`GpuSurface::yuv_to_rgb`].

#[cfg(windows)]
mod d3d11;
#[cfg(target_os = "linux")]
mod dma_buf;
#[cfg(target_os = "android")]
mod hardware_buffer;

use std::fmt;

use ffmpeg_next::util::{chroma, frame};
#[cfg(any(target_os = "linux", windows))]
use ffmpeg_next::{self as ffmpeg, ffi};

use crate::color::Colors;
#[cfg(any(target_os = "linux", windows))]
use crate::hw::SurfaceReader;
use crate::look::Look;
#[cfg(any(target_os = "linux", windows))]
use crate::video::Converter;

#[cfg(windows)]
pub(crate) use d3d11::{Exporter, SHARED, check_sharing};
#[cfg(target_os = "linux")]
pub use dma_buf::Plane;
#[cfg(target_os = "android")]
pub(crate) use hardware_buffer::Images;

#[cfg(windows)]
use d3d11::Memory;
#[cfg(target_os = "linux")]
use dma_buf::Memory;
#[cfg(target_os = "android")]
use hardware_buffer::Memory;

/// A decoded picture in GPU memory.
///
/// The decoder writes to that memory again once this is dropped, so it must be
/// kept until the GPU has finished drawing it. Not much longer though: the
/// decoder only has a few of them, and stops when it runs out.
pub struct GpuSurface {
    memory: Memory,
    /// Of the luma plane, before any rotation.
    size: (u32, u32),
    chroma_location: chroma::Location,
    colors: Colors,
    look: Look,
}

/// How a shader reads the values of a [`GpuSurface`], from 0 to 1.
#[derive(Debug, Clone, Copy)]
struct Sampling {
    /// Bits per value in the picture.
    bits: u32,
    /// What turns a value as read into the value out of `(1 << bits) - 1`.
    scale: f64,
}

/// How the pixels of a [`GpuSurface`] are stored: a plane of luma (Y), then a
/// plane of interleaved chroma (U, V) with half the width and height.
#[cfg(any(target_os = "linux", windows))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceFormat {
    /// 8 bits per value.
    Nv12,
    /// 10 bits per value, in the high bits of 16.
    P010,
}

#[cfg(any(target_os = "linux", windows))]
impl SurfaceFormat {
    fn sampling(self) -> Sampling {
        // A 10-bit value is in the high bits of 16: 1023 reads as 0.99.
        match self {
            Self::Nv12 => Sampling {
                bits: 8,
                scale: 1.0,
            },
            Self::P010 => Sampling {
                bits: 10,
                scale: 65535.0 / (1023.0 * 64.0),
            },
        }
    }
}

impl GpuSurface {
    fn new(memory: Memory, decoded: &frame::Video, look: Look) -> Self {
        Self {
            memory,
            size: (decoded.width(), decoded.height()),
            chroma_location: decoded.chroma_location(),
            colors: Colors::of(decoded),
            look,
        }
    }

    /// Width and height of the luma plane, before any rotation.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Rows of the matrix from `(x, y, 1)`, a place on screen, to the place of the
    /// planes to show there. Both from 0 to 1, from the top left.
    pub fn position_matrix(&self) -> [[f32; 3]; 2] {
        self.look
            .orientation
            .matrix()
            .map(|row| row.map(|value| value as f32))
    }

    /// Rows of the matrix that turns `(y, u, v, 1)` into red, green and blue.
    /// Everything goes from 0 to 1, as when a shader reads and writes it.
    pub fn yuv_to_rgb(&self) -> [[f32; 4]; 3] {
        #[cfg(target_os = "android")]
        let sampling = self.memory.sampling();
        #[cfg(any(target_os = "linux", windows))]
        let sampling = self.memory.format.sampling();
        let Sampling { bits, scale } = sampling;
        self.look
            .colors
            .after(self.colors.matrix(bits))
            .map(|[y, u, v, one]| [y * scale, u * scale, v * scale, one].map(|value| value as f32))
    }

    /// How far chroma samples are to the left and to the top of the center of
    /// the 2x2 pixels they color, in pixels.
    pub fn chroma_offset(&self) -> [f32; 2] {
        match self.chroma_location {
            chroma::Location::Center => [0.0, 0.0],
            chroma::Location::TopLeft => [0.5, 0.5],
            chroma::Location::Top => [0.0, 0.5],
            // The usual one, also when it is not specified.
            _ => [0.5, 0.0],
        }
    }
}

#[cfg(any(target_os = "linux", windows))]
impl GpuSurface {
    pub fn format(&self) -> SurfaceFormat {
        self.memory.format
    }

    /// Copies the picture to main memory, as opaque pixels, oriented as displayed,
    /// each the bytes B, G, R, A. Slow: this is for when the GPU that draws
    /// cannot use the surface.
    pub fn read(&self) -> Result<Vec<u8>, crate::Error> {
        let pixels = SurfaceReader::default()
            .read(&self.memory.surface)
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
            .field("size", &self.size)
            .field("memory", &self.memory)
            .finish_non_exhaustive()
    }
}

/// Another reference to the same picture.
#[cfg(any(target_os = "linux", windows))]
#[allow(unsafe_code)]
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
