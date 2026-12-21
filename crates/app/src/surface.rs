//! Hands pictures from the engine to GPUI without copying them.

use std::io;
use std::sync::Arc;

use engine::{GpuSurface, SurfaceFormat};
use gpui::{DevicePixels, DmaBufFormat, DmaBufFrame, DmaBufPlane, size};

/// Describes `surface` to GPUI. The result keeps
/// it alive: GPUI drops it once the GPU has finished drawing it.
pub fn share(surface: &Arc<GpuSurface>) -> io::Result<Arc<DmaBufFrame>> {
    let [luma, chroma] = surface.planes().map(|plane| {
        Ok::<_, io::Error>(DmaBufPlane {
            fd: plane.fd.try_clone_to_owned()?,
            modifier: plane.modifier,
            offset: plane.offset,
            stride: plane.stride,
        })
    });
    let (width, height) = surface.size();
    Ok(Arc::new(DmaBufFrame {
        size: size(DevicePixels(width as i32), DevicePixels(height as i32)),
        format: match surface.format() {
            SurfaceFormat::Nv12 => DmaBufFormat::Nv12,
            SurfaceFormat::P010 => DmaBufFormat::P010,
        },
        planes: [luma?, chroma?],
        color_matrix: surface.yuv_to_rgb(),
        chroma_offset: surface.chroma_offset(),
        position_matrix: surface.position_matrix(),
        owner: Box::new(surface.clone()),
    }))
}
