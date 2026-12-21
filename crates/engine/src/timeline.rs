//! Stream timestamps → seconds on a common media timeline.

use ffmpeg_next::{self as ffmpeg, Rational};

/// Converts the timestamps of one stream (integer ticks of its `time_base`)
/// into seconds from the start of the media.
///
/// `origin` is shared by all streams: each stream may start at a slightly
/// different time, and subtracting each one's own start would shift audio
/// against video.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timeline {
    /// Seconds per tick (the stream's `time_base` as a float).
    seconds_per_tick: f64,
    /// Media time 0, in seconds of the container's timeline.
    origin: f64,
    /// Expected duration of one frame, used when a frame carries no timestamp.
    pub(crate) frame_duration: f64,
}

impl Timeline {
    pub(crate) fn new(time_base: Rational, origin: f64, frame_rate: Rational) -> Self {
        let fps = f64::from(frame_rate);
        let frame_duration = if fps.is_finite() && fps > 0.0 {
            1.0 / fps
        } else {
            1.0 / 25.0
        };
        Self {
            seconds_per_tick: f64::from(time_base),
            origin,
            frame_duration,
        }
    }

    pub(crate) fn seconds(&self, ticks: i64) -> f64 {
        ticks as f64 * self.seconds_per_tick - self.origin
    }

    /// Where to seek to in the container, in its own unit.
    pub(crate) fn container_time(&self, position: f64) -> i64 {
        container_time(position, self.origin)
    }
}

/// Where to seek to in a container whose media starts at `origin`, in
/// `AV_TIME_BASE` units.
pub(crate) fn container_time(position: f64, origin: f64) -> i64 {
    ((position + origin) * f64::from(ffmpeg::ffi::AV_TIME_BASE)) as i64
}

/// Start of a stream in seconds, `None` if the container does not say.
pub(crate) fn start_seconds(stream: &ffmpeg::Stream) -> Option<f64> {
    let start = stream.start_time();
    (start != ffmpeg::ffi::AV_NOPTS_VALUE).then(|| start as f64 * f64::from(stream.time_base()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_share_the_origin() {
        // Video starts at 1.0 s, audio at 1.02 s in the container.
        let video = Timeline::new(Rational(1, 1000), 1.0, Rational(25, 1));
        let audio = Timeline::new(Rational(1, 48000), 1.0, Rational(0, 1));
        assert!((video.seconds(1000) - 0.0).abs() < 1e-9);
        assert!((audio.seconds(48960) - 0.02).abs() < 1e-9);
        assert_eq!(video.frame_duration, 0.04);
        assert_eq!(audio.frame_duration, 0.04); // fallback
    }
}
