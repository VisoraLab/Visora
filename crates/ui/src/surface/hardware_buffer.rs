//! Hands the pictures of MediaCodec to GPUI as hardware buffers.

use std::sync::Arc;

use engine::GpuSurface;
use gpui::{DevicePixels, HardwareBuffer, HardwareBufferFrame, size};

/// Describes `surface` to GPUI. The result keeps it alive: GPUI drops it once the
/// GPU has finished with it.
pub fn share(surface: &Arc<GpuSurface>) -> engine::Result<Arc<HardwareBufferFrame>> {
    let buffer = surface.hardware_buffer()?;
    let (width, height) = surface.size();
    Ok(Arc::new(HardwareBufferFrame {
        size: size(DevicePixels(width as i32), DevicePixels(height as i32)),
        buffer: HardwareBuffer::new(buffer),
        color_matrix: surface.yuv_to_rgb(),
        chroma_offset: surface.chroma_offset(),
        position_matrix: surface.position_matrix(),
        data_space: surface.data_space(),
        owner: Box::new(surface.clone()),
    }))
}
