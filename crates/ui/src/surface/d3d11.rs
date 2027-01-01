//! Hands the pictures of D3D11VA to GPUI as shared textures.

use std::convert::Infallible;
use std::sync::Arc;

use engine::{GpuSurface, SurfaceFormat};
use gpui::{D3d11Frame, D3d11FrameFormat, DevicePixels, size};

/// Describes `surface` to GPUI. The result keeps
/// it alive: GPUI drops it once the GPU has finished drawing it.
pub fn share(surface: &Arc<GpuSurface>) -> Result<Arc<D3d11Frame>, Infallible> {
    let pixels = |(width, height)| size(DevicePixels(width as i32), DevicePixels(height as i32));
    Ok(Arc::new(D3d11Frame {
        size: pixels(surface.size()),
        format: match surface.format() {
            SurfaceFormat::Nv12 => D3d11FrameFormat::Nv12,
            SurfaceFormat::P010 => D3d11FrameFormat::P010,
        },
        texture: surface.texture().clone(),
        texture_size: pixels(surface.texture_size()),
        texture_index: surface.texture_index(),
        color_matrix: surface.yuv_to_rgb(),
        chroma_offset: surface.chroma_offset(),
        position_matrix: surface.position_matrix(),
        owner: Box::new(surface.clone()),
    }))
}
