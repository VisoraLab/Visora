//! Pictures of D3D11VA shared with another Direct3D device, such as the one
//! that draws the window.
//!
//! The decoder draws all its pictures in one array of textures: what is shared
//! is that array, once, and each picture is an index in it.
#![allow(unsafe_code)]

use std::fmt;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::sync::Arc;

use ffmpeg_next::{ffi, util::frame};
use windows::Win32::Foundation::{
    E_FAIL, E_INVALIDARG, E_OUTOFMEMORY, E_POINTER, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_DECODER, D3D11_BIND_SHADER_RESOURCE, D3D11_FENCE_FLAG_NONE,
    D3D11_FORMAT_SUPPORT_DECODER_OUTPUT, D3D11_RESOURCE_MISC_SHARED,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11Device5, ID3D11DeviceContext4, ID3D11Fence, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{DXGI_SHARED_RESOURCE_READ, IDXGIResource1};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Error, Interface as _, Result};

use super::{GpuSurface, SurfaceFormat, reference};
use crate::look::Look;

/// What lets another device open the textures of a decoder: a handle of its
/// own (NT), which keeps them alive.
pub(crate) const SHARED: u32 =
    (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0) as u32;

/// How long the GPU may take to decode a picture, in milliseconds.
const DECODING_TIMEOUT: u32 = 2000;

/// The memory of a [`GpuSurface`] under Windows.
pub(super) struct Memory {
    /// The decoder's picture.
    pub(super) surface: frame::Video,
    pub(super) format: SurfaceFormat,
    texture: Arc<OwnedHandle>,
    texture_size: (u32, u32),
    index: u32,
}

impl fmt::Debug for Memory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Memory")
            .field("format", &self.format)
            .field("texture_size", &self.texture_size)
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}

impl GpuSurface {
    /// The array of textures that holds the picture, in the format
    /// `DXGI_FORMAT_NV12` or `DXGI_FORMAT_P010`: a handle for
    /// `ID3D11Device1::OpenSharedResource1`, on a device of the same GPU.
    ///
    /// The pictures of a decoder have the same `Arc`: open it only once.
    pub fn texture(&self) -> &Arc<OwnedHandle> {
        &self.memory.texture
    }

    /// Where the picture is in [`Self::texture`].
    pub fn texture_index(&self) -> u32 {
        self.memory.index
    }

    /// Width and height of [`Self::texture`]. Decoders need sizes that are
    /// multiples of 16 or more: the picture is at the top left, and the rest
    /// is not to be shown.
    pub fn texture_size(&self) -> (u32, u32) {
        self.memory.texture_size
    }
}

/// Shares the pictures of a decoder.
#[derive(Default)]
pub(crate) struct Exporter {
    /// That of the last picture. Another decoder has another one, as the same
    /// decoder does when the size changes.
    shared: Option<SharedTexture>,
}

impl Exporter {
    /// Shares the memory of `surface`, once the GPU has finished decoding it.
    pub(crate) fn export(&mut self, surface: &frame::Video, look: Look) -> Result<GpuSurface> {
        // SAFETY: the frame is valid. A D3D11 frame holds its texture in
        // `data[0]`, which outlives the borrow of `surface`, and the index in
        // the array, not a pointer, in `data[1]`.
        let (texture, index) = unsafe {
            let data = &(*surface.as_ptr()).data;
            let texture = ID3D11Texture2D::from_raw_borrowed(&*(&raw const data[0]).cast());
            (texture.ok_or(E_POINTER)?, data[1] as usize as u32)
        };
        let shared = match &mut self.shared {
            Some(shared) if shared.texture == *texture => shared,
            slot => slot.insert(SharedTexture::new(texture)?),
        };
        shared.wait_until_decoded(surface)?;
        let memory = Memory {
            // Another reference to the same picture, not a copy.
            surface: reference(surface).map_err(|_| E_OUTOFMEMORY)?,
            format: shared.format,
            texture: shared.handle.clone(),
            texture_size: shared.size,
            index,
        };
        Ok(GpuSurface::new(memory, surface, look))
    }
}

/// The textures of a decoder, and what tells when the GPU has written them.
struct SharedTexture {
    texture: ID3D11Texture2D,
    handle: Arc<OwnedHandle>,
    format: SurfaceFormat,
    size: (u32, u32),
    context: ID3D11DeviceContext4,
    fence: ID3D11Fence,
    /// Set when `fence` reaches the value waited for.
    reached: OwnedHandle,
    /// The last one that `fence` was asked to reach.
    value: u64,
}

impl SharedTexture {
    fn new(texture: &ID3D11Texture2D) -> Result<Self> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc` is a valid place to write to.
        unsafe { texture.GetDesc(&mut desc) };
        let format = match desc.Format {
            DXGI_FORMAT_NV12 => SurfaceFormat::Nv12,
            DXGI_FORMAT_P010 => SurfaceFormat::P010,
            format => {
                let message = format!("pictures of format {} cannot be shared", format.0);
                return Err(Error::new(E_INVALIDARG, message));
            }
        };
        let handle = share(texture)?;
        // SAFETY: plain calls on a live device, with valid places for what they
        // return. The event is new, and owned by nothing else.
        unsafe {
            let device: ID3D11Device5 = texture.GetDevice()?.cast()?;
            let mut fence = None;
            device.CreateFence(0, D3D11_FENCE_FLAG_NONE, &mut fence)?;
            Ok(Self {
                texture: texture.clone(),
                handle: Arc::new(handle),
                format,
                size: (desc.Width, desc.Height),
                context: device.GetImmediateContext()?.cast()?,
                fence: fence.ok_or(E_POINTER)?,
                reached: OwnedHandle::from_raw_handle(CreateEventW(None, false, false, None)?.0),
                value: 0,
            })
        }
    }

    /// Waits for the GPU to finish what the decoder asked for so far, `surface`
    /// included: another device does not wait for it by itself.
    fn wait_until_decoded(&mut self, surface: &frame::Video) -> Result<()> {
        self.value += 1;
        {
            let _lock = ContextLock::new(surface)?;
            // SAFETY: the context is only used under FFmpeg's lock, held here.
            unsafe {
                self.context.Signal(&self.fence, self.value)?;
                self.context.Flush();
            }
        }
        // SAFETY: the fence and the event are alive for the whole calls.
        unsafe {
            let event = HANDLE(self.reached.as_raw_handle());
            self.fence.SetEventOnCompletion(self.value, event)?;
            if WaitForSingleObject(event, DECODING_TIMEOUT) != WAIT_OBJECT_0
                || self.fence.GetCompletedValue() < self.value
            {
                return Err(Error::new(E_FAIL, "the GPU takes too long to decode"));
            }
        }
        Ok(())
    }
}

/// FFmpeg's lock on the context of a device, which the threads of the decoder
/// use too.
struct ContextLock<'a>(&'a ffi::AVD3D11VADeviceContext);

impl<'a> ContextLock<'a> {
    /// That of the device that decoded `surface`.
    fn new(surface: &'a frame::Video) -> Result<Self> {
        // SAFETY: a D3D11 frame refers to its `AVHWFramesContext`, which refers
        // to its device: both live at least as long as the frame.
        unsafe {
            let frames = (*surface.as_ptr())
                .hw_frames_ctx
                .as_ref()
                .ok_or(E_POINTER)?;
            let frames = &*frames.data.cast::<ffi::AVHWFramesContext>();
            let device = &*(*frames.device_ctx)
                .hwctx
                .cast::<ffi::AVD3D11VADeviceContext>();
            if let Some(lock) = device.lock {
                lock(device.lock_ctx);
            }
            Ok(Self(device))
        }
    }
}

impl Drop for ContextLock<'_> {
    fn drop(&mut self) {
        if let Some(unlock) = self.0.unlock {
            // SAFETY: locked by `new`, on this thread.
            unsafe { unlock(self.0.lock_ctx) };
        }
    }
}

/// A new handle to `texture`, which other devices of the same GPU can open.
fn share(texture: &ID3D11Texture2D) -> Result<OwnedHandle> {
    let resource: IDXGIResource1 = texture.cast()?;
    // SAFETY: the handle returned is new, and owned by nothing else.
    unsafe {
        let handle = resource.CreateSharedHandle(None, DXGI_SHARED_RESOURCE_READ.0, None)?;
        Ok(OwnedHandle::from_raw_handle(handle.0))
    }
}

/// Checks that `device` can share the textures its decoders draw in.
///
/// To be known before decoding: when FFmpeg cannot create these textures, it
/// decodes on the CPU.
pub(crate) fn check_sharing(device: &ID3D11Device) -> Result<()> {
    for format in [DXGI_FORMAT_NV12, DXGI_FORMAT_P010] {
        // SAFETY: plain calls on a live device, with a valid description and a
        // valid place for the texture.
        let texture = unsafe {
            let support = device.CheckFormatSupport(format).unwrap_or(0);
            if support & D3D11_FORMAT_SUPPORT_DECODER_OUTPUT.0 as u32 == 0 {
                continue; // it decodes nothing to this format
            }
            let desc = D3D11_TEXTURE2D_DESC {
                Width: 256,
                Height: 256,
                MipLevels: 1,
                ArraySize: 2,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_DECODER.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: SHARED,
            };
            let mut texture = None;
            device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            texture.ok_or(E_POINTER)?
        };
        SharedTexture::new(&texture)?;
    }
    Ok(())
}
