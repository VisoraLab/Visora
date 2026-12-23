//! Hands pictures from the engine to GPUI without copying them: as dma-bufs on
//! Linux, as hardware buffers on Android.

#[cfg(target_os = "linux")]
mod dma_buf;
#[cfg(target_os = "android")]
mod hardware_buffer;

#[cfg(target_os = "linux")]
pub use dma_buf::share;
/// A picture that GPUI draws from GPU memory.
#[cfg(target_os = "linux")]
pub type Frame = gpui::DmaBufFrame;

#[cfg(target_os = "android")]
pub use hardware_buffer::share;
/// A picture that GPUI draws from GPU memory.
#[cfg(target_os = "android")]
pub type Frame = gpui::HardwareBufferFrame;
