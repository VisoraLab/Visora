//! Pictures of VAAPI shared as dma-bufs: file descriptors that stand for GPU
//! memory, and that another graphics API, such as Vulkan, can open.
#![allow(unsafe_code)]

use std::fmt;
use std::os::fd::BorrowedFd;

use ffmpeg_next::{self as ffmpeg, ffi, util::frame};

use super::{GpuSurface, Sampling};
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

/// The memory of a [`GpuSurface`] under Linux.
pub(super) struct Memory {
    /// The decoder's picture.
    surface: frame::Video,
    /// The same as dma-bufs: `data[0]` is an `AVDRMFrameDescriptor`, checked
    /// by `export`. It owns the file descriptors.
    exported: frame::Video,
    format: SurfaceFormat,
}

impl Memory {
    pub(super) fn sampling(&self) -> Sampling {
        // A 10-bit value is in the high bits of 16: 1023 reads as 0.99.
        match self.format {
            SurfaceFormat::Nv12 => Sampling {
                bits: 8,
                scale: 1.0,
            },
            SurfaceFormat::P010 => Sampling {
                bits: 10,
                scale: 65535.0 / (1023.0 * 64.0),
            },
        }
    }
}

impl fmt::Debug for Memory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Memory")
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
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
        let memory = Memory {
            // Another reference to the same picture, not a copy.
            surface: reference(surface)?,
            exported,
            format,
        };
        Ok(Self::new(memory, surface, look))
    }

    pub fn format(&self) -> SurfaceFormat {
        self.memory.format
    }

    /// The luma plane, then the chroma plane.
    pub fn planes(&self) -> [Plane<'_>; 2] {
        let descriptor = descriptor(&self.memory.exported);
        [0, 1].map(|layer| {
            let plane = &descriptor.layers[layer].planes[0];
            let object = &descriptor.objects[plane.object_index as usize];
            Plane {
                // SAFETY: open for as long as `self.memory.exported` lives, which
                // the lifetime of the result does not exceed.
                fd: unsafe { BorrowedFd::borrow_raw(object.fd) },
                modifier: object.format_modifier,
                offset: plane.offset as u64,
                stride: plane.pitch as u64,
            }
        })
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
