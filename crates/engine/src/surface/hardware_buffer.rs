//! Pictures of MediaCodec left in GPU memory, as `AHardwareBuffer`s: Android's
//! memory shared by the decoders, the camera and the GPU.
//!
//! MediaCodec does not lend its buffers: it draws its pictures to a window. An
//! `AImageReader` owns that window, and gives each picture drawn to it as an
//! `AImage`, whose memory is an `AHardwareBuffer`. Its layout is often one only
//! the phone's GPU knows, such as compressed YUV.
#![allow(unsafe_code)]

use std::fmt;
use std::sync::{Arc, Condvar, Mutex, Once};
use std::time::{Duration, Instant};

use ffmpeg_next::{
    self as ffmpeg, Rational,
    util::{
        color::{Primaries, Range, Space, TransferCharacteristic},
        frame,
    },
};
use log::debug;
use ndk::data_space::{DataSpace, DataSpaceRange, DataSpaceStandard, DataSpaceTransfer};
use ndk::hardware_buffer::{HardwareBufferRef, HardwareBufferUsage};
use ndk::media::image_reader::{AcquireResult, Image, ImageFormat, ImageReader};
use ndk::media_error::MediaError;
use ndk::native_window::NativeWindow;

use super::{GpuSurface, Sampling};
use crate::look::{ColorChange, Look};
use crate::mediacodec;

/// Pictures that can be held at once: waiting to be shown (about 7, see
/// `FRAME_QUEUE`), on screen, still being converted by the GPU, or kept by the
/// compositor until it shows the next one, and by the last scene that GPUI drew,
/// which it does not draw again for each picture shown by the compositor alone.
/// MediaCodec waits when they are all held.
const HELD_IMAGES: i32 = 14;
/// How long a picture may take to reach the reader once MediaCodec is told to
/// draw it, or to be released when all are held. It usually takes 2 ms.
const IMAGE_TIMEOUT: Duration = Duration::from_millis(500);
/// How far the time of an image may be from that of its frame: MediaCodec gives
/// microseconds, and the reader nanoseconds.
const TIME_TOLERANCE: i64 = 1_000_000;

/// Where MediaCodec draws its pictures, and where they are read back as
/// [`GpuSurface`]s. Lives as long as the decoder and its pictures.
pub(crate) struct Images {
    reader: Reader,
    /// Counts the images that have arrived, to wait for the next one.
    arrived: Arc<(Mutex<u64>, Condvar)>,
    /// Of the timestamps of the decoder's frames.
    time_base: Rational,
    /// Bits per value of the stream.
    bits: u32,
    /// Logs the layout of the first image only.
    described: Once,
}

/// The memory of a [`GpuSurface`] under Android.
pub(super) struct Memory {
    /// Dropped before `_images`: deleting the reader would take the image back.
    image: SharedImage,
    _images: Arc<Images>,
    bits: u32,
    /// How Android's compositor reads its colors, if it can.
    data_space: Option<DataSpace>,
}

/// An `AImageReader`.
struct Reader(ImageReader);

// SAFETY: the functions of `AImageReader` may be called from any thread, as
// `AImageReader_setImageListener` says of its own callback.
unsafe impl Send for Reader {}
// SAFETY: see `Send`. Acquiring an image is synchronized by the reader itself.
unsafe impl Sync for Reader {}

/// An `AImage`, which keeps the reader from giving its buffer to MediaCodec again.
struct SharedImage(Image);

// SAFETY: an `AImage` is only read, through `AImage_*` functions that may be
// called from any thread, and deleted once.
unsafe impl Send for SharedImage {}
// SAFETY: see `Send`. Shared access only reads it.
unsafe impl Sync for SharedImage {}

/// Why a picture could not be read back.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ImageError {
    #[error("cannot draw the picture of MediaCodec: {0}")]
    Render(#[source] ffmpeg::Error),
    #[error("cannot read the image reader: {0}")]
    Reader(#[source] MediaError),
    #[error("no picture from MediaCodec after {IMAGE_TIMEOUT:?}")]
    Timeout,
}

impl Images {
    /// A reader for pictures of `width` by `height`, whose frames have
    /// timestamps in `time_base`, and `bits` bits per value.
    pub(crate) fn new(
        width: u32,
        height: u32,
        time_base: Rational,
        bits: u32,
    ) -> Result<Self, MediaError> {
        let size = |value: u32| i32::try_from(value).map_err(|_| MediaError::ErrorUnsupported);
        let mut reader = ImageReader::new_with_usage(
            size(width)?,
            size(height)?,
            // The layout MediaCodec chooses, which the GPU knows.
            ImageFormat::PRIVATE,
            HardwareBufferUsage::GPU_SAMPLED_IMAGE,
            HELD_IMAGES,
        )?;
        let arrived = Arc::new((Mutex::new(0), Condvar::new()));
        let notified = Arc::clone(&arrived);
        reader.set_image_listener(Box::new(move |_| {
            let (count, condvar) = &*notified;
            *count.lock().unwrap_or_else(|e| e.into_inner()) += 1;
            condvar.notify_all();
        }))?;
        Ok(Self {
            reader: Reader(reader),
            arrived,
            time_base,
            bits,
            described: Once::new(),
        })
    }

    /// The window to give MediaCodec.
    pub(crate) fn window(&self) -> Result<NativeWindow, MediaError> {
        self.reader.0.window()
    }

    /// Draws `decoded`, a frame of MediaCodec drawing to [`Self::window`], and
    /// returns the picture it becomes.
    pub(crate) fn render(
        self: &Arc<Self>,
        decoded: &frame::Video,
        look: Look,
    ) -> Result<GpuSurface, ImageError> {
        mediacodec::render(decoded).map_err(ImageError::Render)?;
        let expected = decoded.pts().map(|pts| self.nanoseconds(pts));
        let image = self.next_image(expected)?;
        self.described.call_once(|| match image.hardware_buffer() {
            Ok(buffer) => debug!(
                "video: first image from MediaCodec: {:?}",
                buffer.describe()
            ),
            Err(e) => debug!("video: cannot describe the first image from MediaCodec: {e}"),
        });
        let memory = Memory {
            image: SharedImage(image),
            _images: Arc::clone(self),
            bits: self.bits,
            data_space: data_space(decoded),
        };
        Ok(GpuSurface::new(memory, decoded, look))
    }

    /// The image of the frame shown at `expected` nanoseconds, if known. Earlier
    /// images are dropped: they came too late for their frame.
    fn next_image(&self, expected: Option<i64>) -> Result<Image, ImageError> {
        let deadline = Instant::now() + IMAGE_TIMEOUT;
        let (count, condvar) = &*self.arrived;
        let mut arrived = *count.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match self.reader.0.acquire_next_image() {
                Ok(AcquireResult::Image(image)) => {
                    let late = matches!(
                        (expected, image.timestamp()),
                        (Some(expected), Ok(time)) if time < expected - TIME_TOLERANCE
                    );
                    if !late {
                        return Ok(image);
                    }
                    continue;
                }
                // Wait for another image, or for one to be released.
                Ok(AcquireResult::NoBufferAvailable | AcquireResult::MaxImagesAcquired) => {}
                Err(e) => return Err(ImageError::Reader(e)),
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(ImageError::Timeout);
            }
            // Released images are not counted: wake up now and then to see them.
            let wait = (deadline - now).min(Duration::from_millis(5));
            let guard = count.lock().unwrap_or_else(|e| e.into_inner());
            let (guard, _) = condvar
                .wait_timeout_while(guard, wait, |count| *count == arrived)
                .unwrap_or_else(|e| e.into_inner());
            arrived = *guard;
        }
    }

    fn nanoseconds(&self, pts: i64) -> i64 {
        let (numerator, denominator) = (
            i128::from(self.time_base.numerator()),
            i128::from(self.time_base.denominator()),
        );
        if denominator == 0 {
            return 0;
        }
        let nanoseconds = i128::from(pts) * numerator * 1_000_000_000 / denominator;
        i64::try_from(nanoseconds).unwrap_or(i64::MAX)
    }
}

impl Memory {
    pub(super) fn sampling(&self) -> Sampling {
        // The GPU reads values from 0 to 1 whatever their size.
        Sampling {
            bits: self.bits,
            scale: 1.0,
        }
    }
}

impl fmt::Debug for Memory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Memory")
            .field("image", &self.image.0)
            .field("bits", &self.bits)
            .field("data_space", &self.data_space)
            .finish_non_exhaustive()
    }
}

impl GpuSurface {
    /// The memory of the picture. The picture may only fill its top left part.
    /// Keep `self` alive while using it: MediaCodec writes to it again once it
    /// is dropped.
    pub fn hardware_buffer(&self) -> Result<HardwareBufferRef, crate::Error> {
        let buffer =
            (self.memory.image.0.hardware_buffer()).map_err(crate::Error::HardwareBuffer)?;
        Ok(buffer.acquire())
    }

    /// How Android's compositor reads the colors of the picture, for it to show the
    /// picture itself, without the front-end's shader. `None` when only the shader
    /// can, as when the user changes the colors.
    pub fn data_space(&self) -> Option<DataSpace> {
        if self.look.colors != ColorChange::default() {
            return None;
        }
        self.memory.data_space
    }
}

/// The colors of `decoded` as Android names them, if it can: its primaries and
/// matrix (the standard), its transfer function and its range.
fn data_space(decoded: &frame::Video) -> Option<DataSpace> {
    let standard = match decoded.color_space() {
        Space::BT709 => DataSpaceStandard::Bt709,
        Space::BT470BG => DataSpaceStandard::Bt601_625,
        Space::SMPTE170M => DataSpaceStandard::Bt601_525,
        Space::BT2020NCL => DataSpaceStandard::Bt2020,
        Space::BT2020CL => DataSpaceStandard::Bt2020ConstantLuminance,
        // Not specified: as `Colors::of` does, HD is BT.709 and SD is BT.601,
        // whose primaries tell which.
        Space::Unspecified if decoded.width() >= 1280 || decoded.height() > 576 => {
            DataSpaceStandard::Bt709
        }
        Space::Unspecified => match decoded.color_primaries() {
            Primaries::BT470BG => DataSpaceStandard::Bt601_625,
            _ => DataSpaceStandard::Bt601_525,
        },
        // Android has no name for the others: the shader converts them.
        _ => return None,
    };
    let transfer = match decoded.color_transfer_characteristic() {
        TransferCharacteristic::SMPTE2084 => DataSpaceTransfer::St2084,
        TransferCharacteristic::ARIB_STD_B67 => DataSpaceTransfer::HLG,
        TransferCharacteristic::Linear => DataSpaceTransfer::Linear,
        TransferCharacteristic::IEC61966_2_1 => DataSpaceTransfer::Srgb,
        TransferCharacteristic::GAMMA22 => DataSpaceTransfer::Gamma2_2,
        TransferCharacteristic::GAMMA28 => DataSpaceTransfer::Gamma2_8,
        // That of SDR video: BT.709, BT.601 and BT.2020 share it.
        _ => DataSpaceTransfer::Smpte170M,
    };
    let range = match decoded.color_range() {
        Range::JPEG => DataSpaceRange::Full,
        _ => DataSpaceRange::Limited,
    };
    Some(DataSpace::from_parts(standard, transfer, range))
}
