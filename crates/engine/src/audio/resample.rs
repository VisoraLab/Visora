//! Converts decoded sound to the format of the sound card.

use ffmpeg_next::{
    self as ffmpeg, ChannelLayout,
    format::{Sample, sample::Type as SampleLayout},
    software::resampling,
    util::frame,
};
use log::debug;

use crate::audio::DeviceFormat;

/// Input format of the resampler; it is rebuilt when this changes.
type SourceFormat = (Sample, u64, u16, u32);

pub(crate) struct Resampler {
    source: SourceFormat,
    context: resampling::Context,
    rate: u32,
}

impl Resampler {
    /// For frames like `input`, once [`name_speakers`] was called on it.
    pub(crate) fn new(input: &frame::Audio, format: DeviceFormat) -> Result<Self, ffmpeg::Error> {
        let source = source_format(input);
        let context = resampling::Context::get(
            input.format(),
            input.channel_layout(),
            input.rate(),
            Sample::F32(SampleLayout::Packed),
            ChannelLayout::default(i32::from(format.channels)),
            format.rate,
        )?;
        debug!("audio: resampling {source:?} -> {format:?}");
        Ok(Self {
            source,
            context,
            rate: format.rate,
        })
    }

    pub(crate) fn accepts(&self, input: &frame::Audio) -> bool {
        self.source == source_format(input)
    }

    /// Returns interleaved `f32`, and how many seconds before `input` it
    /// starts: some samples stay inside until the next call.
    pub(crate) fn convert(
        &mut self,
        input: &frame::Audio,
    ) -> Result<(frame::Audio, f64), ffmpeg::Error> {
        // Samples still inside the resampler come out before this frame's.
        let pending = self.context.delay().map_or(0, |d| d.output);
        // Fresh output each time: `swr` fills at most the frame's capacity and
        // keeps the rest, so a too small buffer would let its backlog grow.
        let capacity =
            input.samples() as u64 * u64::from(self.rate) / u64::from(input.rate().max(1));
        let mut output = self.output_frame(capacity as usize + 256);
        self.context.run(input, &mut output)?;
        Ok((output, pending as f64 / f64::from(self.rate)))
    }

    /// Some of the last samples. `None` once there are no more.
    pub(crate) fn flush(&mut self) -> Option<frame::Audio> {
        let mut output = self.output_frame(4096);
        match self.context.flush(&mut output) {
            Ok(_) if output.samples() == 0 => None,
            Ok(_) => Some(output),
            Err(e) => {
                debug!("audio: resampler flush: {e}");
                None
            }
        }
    }

    fn output_frame(&self, samples: usize) -> frame::Audio {
        let out = self.context.output();
        frame::Audio::new(out.format, samples, out.channel_layout)
    }
}

/// Some files do not say which speaker each channel is for: assume the usual
/// layout for that number of channels. Set it on the frame too, since
/// swresample rejects frames that differ from its configuration.
pub(crate) fn name_speakers(input: &mut frame::Audio) {
    let layout = input.channel_layout();
    if layout.bits() == 0 {
        input.set_channel_layout(ChannelLayout::default(layout.channels()));
    }
}

fn source_format(frame: &frame::Audio) -> SourceFormat {
    let layout = frame.channel_layout();
    (
        frame.format(),
        layout.bits(),
        layout.channels() as u16,
        frame.rate(),
    )
}
