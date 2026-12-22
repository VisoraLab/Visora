//! The audio tracks of a media.

use ffmpeg_next::{
    self as ffmpeg, Rational,
    codec::{self, Parameters, decoder},
    format::context::Input,
    media,
};
use log::warn;

use crate::label::Label;
use crate::timeline::Timeline;
use crate::{AudioInfo, Location};

/// Names an audio track of one [`Player`](crate::Player).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AudioTrackId(usize);

impl AudioTrackId {
    /// Its position among the audio tracks, from 0.
    pub fn index(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioTrack {
    pub id: AudioTrackId,
    pub label: Label,
    /// FFmpeg can decode it.
    pub supported: bool,
}

/// What it takes to decode a track, at any time and without the file.
#[derive(Clone)]
struct Stream {
    location: Location,
    index: usize,
    parameters: Parameters,
    time_base: Rational,
    timeline: Timeline,
}

/// A track ready to be decoded.
pub(crate) struct Source {
    pub decoder: decoder::Audio,
    pub timeline: Timeline,
    stream: Stream,
}

impl Source {
    /// The file it comes from.
    pub(crate) fn location(&self) -> &Location {
        &self.stream.location
    }

    /// Its index in the file.
    pub(crate) fn stream(&self) -> usize {
        self.stream.index
    }

    /// The same track, with another decoder.
    pub(crate) fn reopen(&self) -> Result<Self, ffmpeg::Error> {
        self.stream.open()
    }

    pub(crate) fn info(&self) -> AudioInfo {
        AudioInfo {
            codec: self.decoder.id().name().to_owned(),
            rate: self.decoder.rate(),
            channels: self.decoder.channels(),
        }
    }
}

/// All the audio tracks of a media.
pub(crate) struct AudioTracks(Vec<(AudioTrack, Stream)>);

impl AudioTracks {
    pub(crate) fn list(location: &Location, input: &Input, origin: f64) -> Self {
        let streams = input
            .streams()
            .filter(|stream| stream.parameters().medium() == media::Type::Audio);
        let tracks = streams.enumerate().map(|(id, stream)| {
            let time_base = stream.time_base();
            let source = Stream {
                location: location.clone(),
                index: stream.index(),
                // A deep copy: the original belongs to the file.
                parameters: stream.parameters().clone(),
                time_base,
                timeline: Timeline::new(time_base, origin, stream.avg_frame_rate()),
            };
            let supported = source
                .open()
                .inspect_err(|e| warn!("cannot decode audio {}: {e}", source.index))
                .is_ok();
            let track = AudioTrack {
                id: AudioTrackId(id),
                label: Label::of(&stream),
                supported,
            };
            (track, source)
        });
        Self(tracks.collect())
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &AudioTrack> {
        self.0.iter().map(|(track, _)| track)
    }

    /// The track to start with: the one of stream `best` if it can be decoded.
    pub(crate) fn default(&self, best: usize) -> Option<AudioTrackId> {
        let supported = || self.0.iter().filter(|(track, _)| track.supported);
        supported()
            .find(|(_, stream)| stream.index == best)
            .or_else(|| supported().next())
            .map(|(track, _)| track.id)
    }

    /// Index of the stream of `id` in the file. `None` for an unknown track.
    pub(crate) fn stream(&self, id: AudioTrackId) -> Option<usize> {
        self.0.get(id.0).map(|(_, stream)| stream.index)
    }

    /// Indexes of all of them in the file.
    pub(crate) fn streams(&self) -> Vec<usize> {
        self.0.iter().map(|(_, stream)| stream.index).collect()
    }

    /// A new decoder for `id`. `None` for an unknown track.
    pub(crate) fn open(&self, id: AudioTrackId) -> Option<Result<Source, ffmpeg::Error>> {
        self.0.get(id.0).map(|(_, stream)| stream.open())
    }
}

impl Stream {
    fn open(&self) -> Result<Source, ffmpeg::Error> {
        let mut decoder = codec::Context::from_parameters(self.parameters.clone())?.decoder();
        decoder.set_packet_time_base(self.time_base);
        Ok(Source {
            decoder: decoder.audio()?,
            timeline: self.timeline,
            stream: self.clone(),
        })
    }
}
