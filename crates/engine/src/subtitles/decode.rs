//! Decodes subtitle packets into cues.

use crossbeam_channel::{SendError, Sender, unbounded};
use ffmpeg_next::{
    self as ffmpeg, Packet, Rational,
    codec::{self, Id, decoder, subtitle::Rect},
    format::{context::Input, stream::Disposition},
    media,
};
use log::{debug, warn};

use super::{Cue, Cues, Origin, Subtitles, TrackId, ass};
use crate::label::Label;
use crate::packets::{Message, PacketRx};
use crate::timeline::Timeline;

/// How long to show a text that does not say, in seconds.
const DEFAULT_DURATION: f64 = 5.0;

/// The decoder of a text track.
pub(super) struct TextDecoder {
    decoder: decoder::Subtitle,
    time_base: Rational,
    timeline: Timeline,
}

impl TextDecoder {
    pub(super) fn open(stream: &ffmpeg::Stream, origin: f64) -> Result<Self, ffmpeg::Error> {
        // A deep copy: the original belongs to the file.
        let parameters = stream.parameters().clone();
        let mut decoder = codec::Context::from_parameters(parameters)?.decoder();
        decoder.set_packet_time_base(stream.time_base());
        Ok(Self {
            decoder: decoder.subtitle()?,
            time_base: stream.time_base(),
            timeline: Timeline::new(stream.time_base(), origin, stream.avg_frame_rate()),
        })
    }

    pub(super) fn decode(&mut self, packet: &Packet) -> Option<Cue> {
        let mut decoded = Decoded(ffmpeg::Subtitle::new());
        match self.decoder.decode(packet, &mut decoded.0) {
            Ok(true) => {}
            Ok(false) => return None,
            Err(e) => {
                warn!("subtitles: skipping a text: {e}");
                return None;
            }
        }
        let decoded = &decoded.0;
        let start = self.timeline.seconds(packet.pts()?) + f64::from(decoded.start()) / 1000.0;
        let duration = if packet.duration() > 0 {
            packet.duration() as f64 * f64::from(self.time_base)
        } else if (1..u32::MAX).contains(&decoded.end()) {
            f64::from(decoded.end().saturating_sub(decoded.start())) / 1000.0
        } else {
            DEFAULT_DURATION
        };
        let text = decoded
            .rects()
            .filter_map(|rect| match rect {
                Rect::Ass(event) => ass::parse(event.get()),
                Rect::Text(_) | Rect::Bitmap(_) | Rect::None(_) => None,
            })
            .reduce(|mut all, next| {
                all.text.push('\n');
                let shift = all.text.len();
                all.text.push_str(&next.text);
                let styles = next.styles.into_iter();
                all.styles
                    .extend(styles.map(|(r, style)| (r.start + shift..r.end + shift, style)));
                all
            })?;
        Some(Cue {
            start,
            end: start + duration,
            text,
        })
    }
}

/// `ffmpeg::Subtitle` does not free what the decoder allocates.
struct Decoded(ffmpeg::Subtitle);

impl Drop for Decoded {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the structure is either zeroed or filled by the decoder,
        // both of which this accepts, and nothing borrows from it any more.
        unsafe { ffmpeg::ffi::avsubtitle_free(self.0.as_mut_ptr()) }
    }
}

/// Whether the subtitles are pictures rather than text.
fn is_pictures(codec: Id) -> bool {
    matches!(
        codec,
        Id::DVD_SUBTITLE | Id::DVB_SUBTITLE | Id::XSUB | Id::HDMV_PGS_SUBTITLE | Id::DVB_TELETEXT
    )
}

/// Decodes all the text tracks of a media, on its own thread.
pub(crate) struct SubtitleDecoder {
    /// With the index of its stream.
    decoders: Vec<(usize, TrackId, TextDecoder)>,
    cues: Sender<(TrackId, Cue)>,
}

/// Lists the subtitle tracks of `input`. Shows the one the media asks for.
pub(crate) fn open(input: &Input, origin: f64) -> (Subtitles, SubtitleDecoder) {
    let (cues, incoming) = unbounded();
    let mut subtitles = Subtitles::new(cues.clone(), incoming);
    let mut decoders = Vec::new();
    let (mut default, mut forced) = (None, None);
    for stream in input.streams() {
        let parameters = stream.parameters();
        if parameters.medium() != media::Type::Subtitle {
            continue;
        }
        let decoder = if is_pictures(parameters.id()) {
            None
        } else {
            TextDecoder::open(&stream, origin)
                .inspect_err(|e| warn!("cannot decode subtitles {}: {e}", stream.index()))
                .ok()
        };
        let origin = Origin::Embedded(Label::of(&stream));
        let id = subtitles.push(origin, decoder.is_some(), Cues::default());
        if let Some(decoder) = decoder {
            decoders.push((stream.index(), id, decoder));
            let disposition = stream.disposition();
            if disposition.contains(Disposition::DEFAULT) {
                default.get_or_insert(id);
            }
            if disposition.contains(Disposition::FORCED) {
                forced.get_or_insert(id);
            }
        }
    }
    subtitles.select(default.or(forced));
    (subtitles, SubtitleDecoder { decoders, cues })
}

impl SubtitleDecoder {
    /// The streams whose packets it wants.
    pub(crate) fn streams(&self) -> Vec<usize> {
        self.decoders.iter().map(|(stream, ..)| *stream).collect()
    }

    /// Gives the cues to another player than that of [`open`].
    pub(super) fn send_to(&mut self, cues: Sender<(TrackId, Cue)>) {
        self.cues = cues;
    }

    /// Fails if the player is gone.
    pub(super) fn decode(&mut self, packet: &Packet) -> Result<(), SendError<(TrackId, Cue)>> {
        let stream = packet.stream();
        let track = self.decoders.iter_mut().find(|(s, ..)| *s == stream);
        let Some((_, id, decoder)) = track else {
            return Ok(());
        };
        match decoder.decode(packet) {
            Some(cue) => self.cues.send((*id, cue)),
            None => Ok(()),
        }
    }

    /// Runs until the demuxer or the player is gone.
    ///
    /// Generations do not matter here: a cue is right wherever playback is.
    pub(crate) fn run(mut self, messages: PacketRx) {
        for (_, message) in messages {
            match message {
                Message::Packet(packet) => {
                    if self.decode(&packet).is_err() {
                        debug!("subtitles: the player is gone");
                        return;
                    }
                }
                Message::Seek { .. } => {
                    for (.., decoder) in &mut self.decoders {
                        decoder.decoder.flush();
                    }
                }
                Message::Backward(_) | Message::End => {}
            }
        }
    }
}
