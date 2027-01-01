//! Changes the speed of the sound without changing its pitch.

use ffmpeg_next::{
    self as ffmpeg, ChannelLayout, filter,
    format::{Sample, sample::Type as SampleLayout},
    util::frame,
};

use crate::audio::DeviceFormat;

const INPUT: &str = "in";
const OUTPUT: &str = "out";
/// The slowest that one `atempo` filter can do.
const SLOWEST: f64 = 0.5;

/// FFmpeg's `atempo` filter: it repeats or skips short bits of sound, and
/// blends them so that it is not heard.
pub(crate) struct Stretcher {
    graph: filter::Graph,
    format: DeviceFormat,
}

impl Stretcher {
    pub(crate) fn new(speed: f64, format: DeviceFormat) -> Result<Self, ffmpeg::Error> {
        let find = |name| filter::find(name).ok_or(ffmpeg::Error::FilterNotFound);
        let rate = format.rate;
        let mut graph = filter::Graph::new();
        let input = format!(
            "time_base=1/{rate}:sample_rate={rate}:sample_fmt=flt:channel_layout={}c",
            format.channels
        );
        graph.add(&find("abuffer")?, INPUT, &input)?;
        graph.add(&find("abuffersink")?, OUTPUT, "")?;
        let tempo = if speed < SLOWEST {
            format!("atempo={SLOWEST},atempo={}", speed / SLOWEST)
        } else {
            format!("atempo={speed}")
        };
        // The names are those of the other side: what the text reads from.
        graph.output(INPUT, 0)?.input(OUTPUT, 0)?.parse(&tempo)?;
        graph.validate()?;
        Ok(Self { graph, format })
    }

    /// Gives interleaved samples, then get the result with [`Self::next`].
    pub(crate) fn feed(&mut self, samples: &[f32]) -> Result<(), ffmpeg::Error> {
        let channels = usize::from(self.format.channels).max(1);
        let format = Sample::F32(SampleLayout::Packed);
        let layout = ChannelLayout::default(i32::from(self.format.channels));
        let mut frame = frame::Audio::new(format, samples.len() / channels, layout);
        frame.set_rate(self.format.rate);
        let bytes = frame.data_mut(0).as_chunks_mut::<4>().0;
        for (to, sample) in bytes.iter_mut().zip(samples) {
            *to = sample.to_ne_bytes();
        }
        self.context(INPUT)?.source().add(&frame)
    }

    /// Nothing more to feed: what is left inside comes out.
    pub(crate) fn finish(&mut self) -> Result<(), ffmpeg::Error> {
        self.context(INPUT)?.source().flush()
    }

    /// Interleaved samples that are ready. `None` if more must be fed first.
    pub(crate) fn next(&mut self) -> Option<Vec<f32>> {
        let mut frame = frame::Audio::empty();
        let mut output = self.context(OUTPUT).ok()?;
        output.sink().frame(&mut frame).ok()?; // EAGAIN, or the end
        let count = frame.samples() * usize::from(self.format.channels).max(1);
        let bytes = frame.data(0).as_chunks::<4>().0;
        Some(
            (bytes.iter().take(count))
                .map(|b| f32::from_ne_bytes(*b))
                .collect(),
        )
    }

    fn context(&mut self, name: &str) -> Result<filter::Context, ffmpeg::Error> {
        self.graph.get(name).ok_or(ffmpeg::Error::FilterNotFound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_the_duration_and_not_the_pitch() {
        const SECONDS: u32 = 4;
        ffmpeg::init().unwrap();
        let format = DeviceFormat {
            rate: 48_000,
            channels: 2,
        };
        // At 480 Hz, long enough for the few hundredths of a second that the filter
        // gains or loses at the ends not to count.
        let sound: Vec<_> = (0..SECONDS * 48_000)
            .map(|i| (i as f32 / 100.0 * std::f32::consts::TAU).sin())
            .flat_map(|sample| [sample, sample])
            .collect();
        for speed in [0.25, 0.7, 1.5, 2.0, 4.0] {
            let mut stretcher = Stretcher::new(speed, format).unwrap();
            let mut result = Vec::new();
            for part in sound.chunks(2048) {
                stretcher.feed(part).unwrap();
                result.extend(std::iter::from_fn(|| stretcher.next()).flatten());
            }
            stretcher.finish().unwrap();
            result.extend(std::iter::from_fn(|| stretcher.next()).flatten());

            let left: Vec<_> = result.iter().step_by(2).collect();
            let seconds = left.len() as f64 / 48_000.0;
            assert!(
                (seconds * speed / f64::from(SECONDS) - 1.0).abs() < 0.05,
                "{speed}: {seconds} s"
            );
            let periods = left
                .windows(2)
                .filter(|w| *w[0] < 0.0 && *w[1] >= 0.0)
                .count();
            let pitch = periods as f64 / seconds;
            assert!((pitch - 480.0).abs() < 15.0, "{speed}: {pitch} Hz");
        }
    }
}
