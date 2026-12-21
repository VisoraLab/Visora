//! The player: runs the threads and decides what to show when.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded, unbounded};
use ffmpeg_next::{self as ffmpeg, format::stream::Disposition, media};
use log::{debug, info, warn};

use crate::audio::clock::AudioClock;
use crate::audio::decode::AudioDecoder;
use crate::audio::track::{AudioTrack, AudioTrackId, AudioTracks};
use crate::audio::{self, Change, OpenCard};
use crate::clock::{Clock, WallClock};
use crate::control::Control;
use crate::demux::{Demuxer, Role, Route, Seek};
use crate::packets::{self, QueuedBytes};
use crate::subtitles::{Cue, SubtitleFile, Subtitles, Track, TrackId, decode};
use crate::timeline::{self, Timeline};
use crate::{
    AudioInfo, AudioMode, ClockKind, Error, HwMode, MediaInfo, Options, Poll, Result, State,
    VideoFrame, VideoInfo, aspect, present, video,
};

/// Decoded frames buffered ahead of presentation. Small on purpose: a 4K
/// BGRA frame weighs about 33 MB.
const FRAME_QUEUE: usize = 4;
/// How long to wait before polling again when the decoder is behind.
const STARVED_RETRY: Duration = Duration::from_millis(5);
/// Poll period when only the end of the audio is awaited.
const AUDIO_ONLY_POLL: Duration = Duration::from_millis(50);
/// A sound card silent for that long is considered gone.
const CARD_TIMEOUT: Duration = Duration::from_secs(2);

/// The clock everything is synchronized to.
enum Master {
    /// `None` until the first video frame says where the video starts.
    Wall(Option<WallClock>),
    Audio(AudioClock),
}

impl Master {
    fn set_running(&mut self, running: bool, now: Instant) {
        match self {
            Master::Wall(Some(clock)) => clock.set_running(running, now),
            Master::Wall(None) => {}
            Master::Audio(clock) => clock.set_running(running),
        }
    }
}

impl Master {
    /// Whether the clock, told to stop, really has. A sound card first plays
    /// what it was already given, for as long as its latency.
    fn has_stopped(&self, now: Instant) -> bool {
        match self {
            Master::Wall(_) => true,
            Master::Audio(clock) => clock.is_stalled(now),
        }
    }
}

impl Clock for Master {
    fn position(&self, now: Instant) -> f64 {
        match self {
            Master::Wall(clock) => clock.map_or(0.0, |c| c.position(now)),
            Master::Audio(clock) => clock.position(now),
        }
    }

    fn deadline(&self, target: f64, now: Instant) -> Instant {
        match self {
            Master::Wall(Some(clock)) => clock.deadline(target, now),
            Master::Wall(None) => now + STARVED_RETRY,
            Master::Audio(clock) => clock.deadline(target, now),
        }
    }
}

/// The sound card in use, and what it takes to replace it.
struct Audio {
    open: OpenCard,
    /// Keeps the card open; `None` while replacing it.
    guard: Option<Box<dyn Send>>,
    /// To the decoder.
    changes: Sender<Change>,
    /// The track being played.
    track: Option<AudioTrackId>,
    /// Number of callbacks seen, and when it last changed.
    alive: (u64, Option<Instant>),
}

/// A media being played.
///
/// The front-end calls [`poll`](Self::poll) whenever `next_deadline` says so,
/// and right after any command ([`play`](Self::play), [`pause`](Self::pause),
/// [`seek`](Self::seek)): that is when commands take effect.
///
/// Dropping it stops the sound and joins the background threads.
pub struct Player {
    info: MediaInfo,
    control: Arc<Control>,
    /// Requests to the demuxer; `None` only while dropping.
    seeks: Option<Sender<Seek>>,
    /// Frames from the video decoder; `None` without video.
    frames: Option<Receiver<video::Output>>,
    queue: VecDeque<VideoFrame>,
    current: Option<VideoFrame>,
    master: Master,
    audio: Option<Audio>,
    audio_tracks: AudioTracks,
    /// The video is more than the cover of an album.
    has_motion: bool,
    paused: bool,
    /// The first picture after opening or seeking is not there yet. Sound and
    /// clock wait for it, so that both start together.
    loading: bool,
    /// Position at which playback ended.
    ended: Option<f64>,
    error: Option<Error>,
    video_done: bool,
    dropped: u64,
    volume: f32,
    muted: bool,
    subtitles: Subtitles,
    threads: Vec<JoinHandle<()>>,
}

impl Player {
    /// Opens `path` and starts playing it, with sound if possible.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(path, Options::default())
    }

    /// Like [`open`](Self::open), with options.
    pub fn open_with(path: impl AsRef<Path>, options: Options) -> Result<Self> {
        let open_card: Option<OpenCard> = match options.audio {
            AudioMode::Device => Some(Box::new(audio::output::open_default)),
            AudioMode::Disabled => None,
        };
        Self::open_on(path.as_ref(), &options, open_card)
    }

    fn open_on(path: &Path, options: &Options, open_card: Option<OpenCard>) -> Result<Self> {
        ffmpeg::init().map_err(Error::Init)?;
        let input = ffmpeg::format::input(path).map_err(|source| Error::Open {
            path: path.to_owned(),
            source,
        })?;
        let player = Self::start(input, path, options, open_card)?;
        info!("opened {}: {:?}", path.display(), player.info);
        Ok(player)
    }

    fn start(
        input: ffmpeg::format::context::Input,
        path: &Path,
        options: &Options,
        open_card: Option<OpenCard>,
    ) -> Result<Self> {
        let video_stream = input.streams().best(media::Type::Video);
        let audio_stream = input.streams().best(media::Type::Audio);
        if video_stream.is_none() && audio_stream.is_none() {
            return Err(Error::NoPlayableStream(path.to_owned()));
        }
        // Media time 0 is where the earliest stream starts.
        let origin = [&video_stream, &audio_stream]
            .into_iter()
            .flatten()
            .filter_map(timeline::start_seconds)
            .reduce(f64::min)
            .unwrap_or(0.0);

        let control = Arc::new(Control::default());
        control
            .gpu_pictures
            .store(options.gpu_pictures, Ordering::Relaxed);
        let has_motion = (video_stream.as_ref())
            .is_some_and(|s| !s.disposition().contains(Disposition::ATTACHED_PIC));
        let video = video_stream
            .map(|s| open_video(&s, origin, options, &control))
            .transpose()?;
        let audio_tracks = AudioTracks::list(&input, origin);
        let audio = match (&audio_stream, open_card) {
            (Some(stream), Some(open)) => {
                match open_audio(&audio_tracks, stream.index(), open, &control) {
                    Ok(audio) => Some(audio),
                    Err(e) if video.is_some() => {
                        warn!("playing without sound: {e}");
                        None
                    }
                    Err(e) => return Err(e),
                }
            }
            _ => None,
        };

        let duration = (input.duration() > 0)
            .then(|| input.duration() as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE));
        let info = MediaInfo {
            video: video.as_ref().map(|(_, _, info)| info.clone()),
            audio: audio.as_ref().map(|a| a.info.clone()),
            duration,
            clock: if audio.is_some() {
                ClockKind::Audio
            } else {
                ClockKind::Wall
            },
        };

        let (subtitles, subtitle_decoder) = decode::open(&input, origin);
        let subtitle_streams = subtitle_decoder.streams();

        let (seek_tx, seek_rx) = unbounded();
        // Built before spawning anything, so an error leaves no thread behind
        // that `Drop` does not know about.
        let mut player = Self {
            info,
            control: control.clone(),
            seeks: Some(seek_tx),
            frames: None,
            queue: VecDeque::new(),
            current: None,
            master: Master::Wall(None),
            audio: None,
            audio_tracks,
            has_motion,
            paused: false,
            loading: video.is_some(),
            ended: None,
            error: None,
            video_done: video.is_none(),
            dropped: 0,
            volume: 1.0,
            muted: false,
            subtitles,
            threads: Vec::new(),
        };

        let queued = QueuedBytes::default();
        let mut routes = Vec::new();
        if let Some((stream, decoder, _)) = video {
            let (queue, messages) = packets::queue(&queued);
            routes.push(Route {
                stream: Some(stream),
                queue,
                role: Role::Video,
            });
            let (frame_tx, frame_rx) = bounded(FRAME_QUEUE);
            player.frames = Some(frame_rx);
            player.spawn("video", move || decoder.run(messages, frame_tx))?;
        }
        if let Some(setup) = audio {
            let (queue, messages) = packets::queue(&queued);
            routes.push(Route {
                stream: Some(setup.stream),
                queue,
                role: Role::Audio,
            });
            player.master = Master::Audio(setup.clock);
            player.audio = Some(setup.audio);
            let decoder = setup.decoder;
            player.spawn("audio", move || decoder.run(messages))?;
        }
        if !subtitle_streams.is_empty() {
            let (queue, messages) = packets::queue(&queued);
            routes.extend(subtitle_streams.into_iter().map(|stream| Route {
                stream: Some(stream),
                queue: queue.clone(),
                role: Role::Subtitles,
            }));
            player.spawn("subtitles", move || subtitle_decoder.run(messages))?;
        }
        let demuxer = Demuxer {
            input,
            routes,
            queued,
            seeks: seek_rx,
            origin,
            control,
        };
        player.spawn("demux", move || demuxer.run())?;
        Ok(player)
    }

    fn spawn(&mut self, name: &str, body: impl FnOnce() + Send + 'static) -> Result<()> {
        let handle = thread::Builder::new()
            .name(name.into())
            .spawn(body)
            .map_err(Error::Thread)?;
        self.threads.push(handle);
        Ok(())
    }

    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    pub fn state(&self) -> State {
        if self.ended.is_some() {
            match self.error {
                Some(_) => State::Failed,
                None => State::Ended,
            }
        } else if self.loading {
            State::Loading
        } else if self.paused {
            State::Paused
        } else {
            State::Playing
        }
    }

    /// Why playback stopped, in [`State::Failed`].
    pub fn error(&self) -> Option<&Error> {
        self.error.as_ref()
    }

    /// Current position, in seconds. During a seek, the position asked for.
    pub fn position(&self, now: Instant) -> f64 {
        self.ended.unwrap_or_else(|| self.master.position(now))
    }

    /// Whether playback is, or will be once loaded, paused.
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Resumes playback, from the beginning if it had ended.
    pub fn play(&mut self) {
        self.paused = false;
        if self.ended.is_some() {
            self.seek(0.0);
        }
    }

    /// Pauses playback. With a sound card, the picture stops with the last
    /// sound already on its way to the speakers.
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Moves to `position`, in seconds. Clamped to the media's duration.
    ///
    /// Can be called again before the previous seek is over, which cancels it.
    /// If playback is paused, it stays so and shows the new picture.
    pub fn seek(&mut self, position: f64) {
        if !position.is_finite() {
            return;
        }
        let position = position.clamp(0.0, self.info.duration.unwrap_or(f64::MAX));
        let generation = self.control.next_generation();
        match &mut self.master {
            Master::Wall(clock) => *clock = Some(WallClock::stopped_at(position)),
            Master::Audio(clock) => clock.seek(generation, position),
        }
        self.queue.clear();
        self.ended = None;
        self.error = None;
        self.video_done = self.frames.is_none();
        self.loading = self.frames.is_some();
        self.subtitles.expect_more();
        let request = Seek {
            generation,
            position,
            audio: (self.audio_track()).and_then(|id| self.audio_tracks.stream(id)),
        };
        // Without a demuxer (all decoders gone), there is nothing to play.
        if self.seeks.as_ref().is_none_or(|s| s.send(request).is_err()) {
            debug!("seek ignored: nothing is being read");
        }
    }

    /// From 0 to 1.
    pub fn volume(&self) -> f32 {
        self.volume
    }

    /// Sets the volume, from 0 to 1.
    pub fn set_volume(&mut self, volume: f32) {
        if volume.is_finite() {
            self.volume = volume.clamp(0.0, 1.0);
            self.update_gain();
        }
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// Silences the sound without forgetting the volume.
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        self.update_gain();
    }

    fn update_gain(&self) {
        // We hear loudness roughly logarithmically: a cube makes the whole
        // range of the volume useful, instead of only its lower end.
        let volume = if self.muted { 0.0 } else { self.volume };
        self.control.gain.set(volume.powi(3));
    }

    /// The audio tracks of the media.
    pub fn audio_tracks(&self) -> impl Iterator<Item = &AudioTrack> {
        self.audio_tracks.iter()
    }

    /// The track being played.
    pub fn audio_track(&self) -> Option<AudioTrackId> {
        self.audio.as_ref()?.track
    }

    /// Whether there is a sound card to play audio tracks on.
    pub fn has_sound_card(&self) -> bool {
        self.audio.is_some()
    }

    /// Whether something is left to play without any audio track.
    pub fn can_disable_audio(&self) -> bool {
        self.has_motion
    }

    /// Plays another audio track, or none, from the current position.
    ///
    /// Works like a [`seek`](Self::seek) there: what was read ahead only holds
    /// the previous track. Ignored if the track cannot be played, or if
    /// nothing would be left to play.
    pub fn select_audio(&mut self, track: Option<AudioTrackId>) {
        let Some(audio) = &mut self.audio else { return };
        if audio.track == track || track.is_none() && !self.has_motion {
            return;
        }
        let source = match track.map(|id| self.audio_tracks.open(id)) {
            None => None,
            Some(Some(Ok(source))) => Some(source),
            Some(None) => return,
            Some(Some(Err(e))) => {
                warn!("cannot change the audio track: {e}");
                return;
            }
        };
        audio.track = track;
        self.info.audio = source.as_ref().map(|source| source.info());
        let position = self.position(Instant::now());
        // First of all, so that the new decoder gets no packet of the old track.
        self.control.next_generation();
        if let (Some(source), Some(audio)) = (source, &self.audio) {
            let _ = audio.changes.send(Change::Source(source));
        }
        let error = self.error.take();
        let ended = self.ended.is_some();
        self.seek(position);
        if ended {
            self.ended = Some(position);
            self.error = error;
        }
    }

    /// The subtitle tracks: those of the media, then the files added.
    pub fn subtitle_tracks(&self) -> impl Iterator<Item = &Track> {
        self.subtitles.tracks()
    }

    /// The track being shown.
    pub fn subtitle_track(&self) -> Option<TrackId> {
        self.subtitles.selected()
    }

    /// Shows another track, or none. Ignored if it is not text.
    pub fn select_subtitles(&mut self, track: Option<TrackId>) {
        self.subtitles.select(track);
    }

    /// Adds a track, without showing it.
    pub fn add_subtitles(&mut self, file: SubtitleFile) -> TrackId {
        self.subtitles.add(file)
    }

    /// What is to be read on screen now, as of the last [`poll`](Self::poll).
    pub fn subtitles(&self) -> &[Arc<Cue>] {
        self.subtitles.shown()
    }

    /// Takes the current frame out of the player, which saves copying it.
    /// Until the next one, polling returns no frame.
    pub fn take_frame(&mut self) -> Option<VideoFrame> {
        self.current.take()
    }

    /// Undoes [`Options::gpu_pictures`], for when they cannot be drawn: the
    /// next pictures are pixels, except a few that are already decoded.
    pub fn stop_gpu_pictures(&mut self) {
        self.control.gpu_pictures.store(false, Ordering::Relaxed);
    }

    /// The frame that should currently be on screen, as of the last [`poll`](Self::poll).
    pub fn current_frame(&self) -> Option<&VideoFrame> {
        self.current.as_ref()
    }

    /// Number of frames dropped because they were late.
    pub fn dropped_frames(&self) -> u64 {
        self.dropped
    }

    fn is_running(&self) -> bool {
        !self.paused && !self.loading && self.ended.is_none()
    }

    /// Pictures must follow the clock: playing, or paused so recently that
    /// the last sound is still being heard.
    fn is_moving(&self, now: Instant) -> bool {
        self.is_running()
            || self.paused && !self.loading && self.ended.is_none() && !self.master.has_stopped(now)
    }

    /// Advances playback to `now` and says which frame to show.
    pub fn poll(&mut self, now: Instant) -> Poll<'_> {
        self.check_card(now);
        self.fill_queue(now);

        let mut changed = false;
        if self.loading {
            if let Some(first) = self.queue.pop_front() {
                if let Master::Wall(clock @ None) = &mut self.master {
                    *clock = Some(WallClock::stopped_at(first.pts));
                }
                debug!("first frame at pts {:.3}", first.pts);
                self.current = Some(first);
                changed = true;
                self.loading = false;
            } else if self.video_done {
                self.loading = false; // no picture there
            }
        }
        self.master.set_running(self.is_running(), now);

        let moving = self.is_moving(now);
        if moving {
            self.fill_queue(now);
            let sel = present::select(self.queue.make_contiguous(), self.master.position(now));
            if let Some(show) = sel.show {
                self.dropped += show as u64;
                self.current = self.queue.drain(..sel.consumed).next_back();
                changed = true;
            }
            if self.is_running() && self.video_done && self.queue.is_empty() && self.audio_done(now)
            {
                self.ended = Some(self.master.position(now));
                self.error = self.error.take().or_else(|| self.control.take_error());
                self.master.set_running(false, now);
            }
        }

        let position = self.position(now);
        // During a seek, the picture is still that of the old position.
        let subtitles_changed = self.subtitles.update((!self.loading).then_some(position));

        let (mut next_deadline, starved) = if self.loading {
            (Some(now + STARVED_RETRY), true)
        } else if !moving || self.ended.is_some() {
            (None, false)
        } else if let Some(next) = self.queue.front() {
            (Some(self.master.deadline(next.pts, now)), false)
        } else if !self.video_done {
            // The decoder has not produced the next frame yet.
            (Some(now + STARVED_RETRY), true)
        } else {
            (Some(now + AUDIO_ONLY_POLL), false)
        };

        if moving && !self.loading && self.ended.is_none() {
            // Pictures can be rarer than subtitles, or missing.
            if let Some(at) = self.subtitles.next_change(position) {
                let at = self.master.deadline(at, now);
                next_deadline = next_deadline.map(|deadline| deadline.min(at));
            }
        } else if next_deadline.is_none() {
            next_deadline = self.subtitles.late_ones(now);
        }

        Poll {
            changed,
            next_deadline,
            ended: self.ended.is_some(),
            starved,
            position,
            subtitles_changed,
            frame: self.current.as_ref(),
        }
    }

    fn audio_done(&self, now: Instant) -> bool {
        match &self.master {
            Master::Audio(clock) => clock.finished(now),
            Master::Wall(_) => true,
        }
    }

    /// Pulls frames from the decoder until one lies in the future.
    ///
    /// Not pulling further keeps the bounded channel full, which is what
    /// pauses the decoder instead of letting it race ahead.
    fn fill_queue(&mut self, now: Instant) {
        let Some(rx) = &self.frames else { return };
        if !self.loading && !self.is_moving(now) {
            return;
        }
        let position = self.master.position(now);
        // While loading, one frame is enough: the first picture.
        while self
            .queue
            .back()
            .is_none_or(|last| !self.loading && last.pts <= position)
        {
            match rx.try_recv() {
                Ok((generation, _)) if generation != self.control.generation() => {}
                Ok((_, Some(frame))) => self.queue.push_back(frame),
                Ok((_, None)) => {
                    self.video_done = true;
                    return;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.video_done = true;
                    return;
                }
            }
        }
    }

    /// Replaces the sound card if it is gone.
    fn check_card(&mut self, now: Instant) {
        let running = self.is_running();
        let (Some(audio), Master::Audio(clock)) = (&mut self.audio, &self.master) else {
            return;
        };
        let callbacks = clock.shared().callbacks.load(Ordering::Relaxed);
        let silent = match audio.alive {
            (seen, Some(since)) if running && seen == callbacks => {
                now.saturating_duration_since(since) > CARD_TIMEOUT
            }
            _ => {
                // Polling can stop during a pause: only count time while playing.
                audio.alive = (callbacks, running.then_some(now));
                false
            }
        };
        if !silent && !clock.shared().failed.load(Ordering::Acquire) {
            return;
        }

        let position = self.position(now);
        warn!("the sound card is gone at {position:.3} s, opening the default one");
        let Some(mut audio) = self.audio.take() else {
            return;
        };
        audio.guard = None; // close the old one first
        match (audio.open)(&self.control) {
            Ok(card) => {
                self.master = Master::Audio(AudioClock::new(
                    card.sink.shared.clone(),
                    self.control.generation(),
                    position,
                ));
                audio.guard = Some(card.guard);
                audio.alive = (0, None);
                // Taken by the decoder at the seek below.
                let _ = audio.changes.send(Change::Card(card.sink));
                self.audio = Some(audio);
            }
            Err(e) => {
                warn!("continuing without sound: {e}");
                let _ = audio.changes.send(Change::Stop);
                self.master = Master::Wall(None);
                self.info.audio = None;
                self.info.clock = ClockKind::Wall;
            }
        }
        // The lost card took with it the sound it had not played: start again
        // from what was last heard.
        let ended = self.ended.is_some();
        self.seek(position);
        if self.info.video.is_none() && self.audio.is_none() {
            self.error = Some(Error::Audio("the sound card is gone".into()));
        } else if ended {
            self.ended = Some(position);
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // Silence first, then unblock every thread: `stop` for the audio
        // decoder, the closed channels for the demuxer and video decoder.
        // Queues close as threads exit, which stops the others.
        self.audio = None;
        self.control.stop();
        self.seeks = None;
        self.frames = None;
        for handle in self.threads.drain(..) {
            let name = handle.thread().name().unwrap_or("?").to_owned();
            if handle.join().is_err() {
                log::error!("thread {name} panicked");
            }
        }
    }
}

type VideoSetup = (usize, video::VideoDecoder, VideoInfo);

fn open_video(
    stream: &ffmpeg::Stream,
    origin: f64,
    options: &Options,
    control: &Arc<Control>,
) -> Result<VideoSetup> {
    let source = video::Source {
        // A deep copy: the original belongs to the file, which the demuxer
        // will be reading from another thread.
        parameters: stream.parameters().clone(),
        time_base: stream.time_base(),
        pixel_aspect: aspect::of_stream(stream),
    };
    let timeline = Timeline::new(stream.time_base(), origin, stream.avg_frame_rate());
    let video = video::VideoDecoder::open(
        source,
        timeline,
        options.hw == HwMode::Auto,
        control.clone(),
    )
    .map_err(Error::Decoder)?;
    let decoder = video.decoder();
    let info = VideoInfo {
        width: decoder.width(),
        height: decoder.height(),
        codec: decoder.id().name().to_owned(),
    };
    Ok((stream.index(), video, info))
}

/// An audio stream ready to be played.
struct AudioSetup {
    stream: usize,
    decoder: AudioDecoder,
    audio: Audio,
    clock: AudioClock,
    info: AudioInfo,
}

/// Gets ready to play the track of stream `best`, or another one if it cannot
/// be decoded.
fn open_audio(
    tracks: &AudioTracks,
    best: usize,
    mut open: OpenCard,
    control: &Arc<Control>,
) -> Result<AudioSetup> {
    let (track, stream, source) = tracks
        .default(best)
        .and_then(|id| Some((id, tracks.stream(id)?, tracks.open(id)?.ok()?)))
        .ok_or_else(|| Error::Audio("no track can be decoded".into()))?;

    let info = source.info();
    let card = open(control).map_err(Error::Audio)?;
    let clock = AudioClock::new(card.sink.shared.clone(), 0, 0.0);
    // Nothing plays until the first poll.
    clock.set_running(false);
    let (change_tx, change_rx) = unbounded();
    Ok(AudioSetup {
        stream,
        decoder: AudioDecoder::new(source, card.sink, change_rx, control.clone()),
        audio: Audio {
            open,
            guard: Some(card.guard),
            changes: change_tx,
            track: Some(track),
            alive: (0, None),
        },
        clock,
        info,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::output::fake::{self, Room};
    use std::io::{self, Read, SeekFrom};
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::atomic::AtomicU64;

    const ON_CPU: Options = Options {
        audio: AudioMode::Disabled,
        hw: HwMode::Disabled,
        gpu_pictures: false,
    };

    const MS: Duration = Duration::from_millis(1);
    const LATENCY: f64 = fake::LATENCY.as_millis() as f64 / 1000.0;

    /// 4 s of video at 10 fps with a key frame every 2 s, and `audio` seconds
    /// of sound: silent up to 2 s, loud after. `None` without `ffmpeg`.
    fn generate(dir: &Path, audio: f64) -> Option<PathBuf> {
        let path = dir.join("av.mkv");
        let sound = format!("aevalsrc='if(gte(t,2),0.5*sin(3000*t),0)':s=44100:d={audio}");
        let status = Command::new("ffmpeg")
            .args(["-loglevel", "error", "-f", "lavfi"])
            .args(["-i", "testsrc=size=160x120:rate=10:duration=4"])
            .args(["-f", "lavfi", "-i", &sound])
            .args(["-pix_fmt", "yuv420p", "-c:v", "libvpx-vp9", "-g", "20"])
            .args(["-deadline", "realtime", "-c:a", "pcm_s16le"])
            .arg(&path)
            .status();
        match status {
            Ok(status) => {
                assert!(status.success());
                Some(path)
            }
            Err(e) => {
                eprintln!("skipping: cannot run ffmpeg ({e})");
                None
            }
        }
    }

    /// 4 s of video with two audio tracks: a silent one, then a loud one.
    fn generate_two_tracks(dir: &Path) -> Option<PathBuf> {
        let video = generate(dir, 4.0)?;
        let path = dir.join("two.mkv");
        let status = Command::new("ffmpeg")
            .args(["-loglevel", "error", "-i"])
            .arg(video)
            .args(["-f", "lavfi", "-i", "aevalsrc=0:s=44100:d=4"])
            .args(["-f", "lavfi", "-i"])
            .arg("aevalsrc='0.5*sin(3000*t)':s=22050:d=4")
            .args(["-map", "0:v", "-map", "1:a", "-map", "2:a", "-c:v", "copy"])
            .args(["-c:a:0", "pcm_s16le", "-c:a:1", "flac"])
            .args(["-metadata:s:a:1", "language=jpn"])
            .args(["-disposition:a:0", "default", "-disposition:a:1", "0"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        Some(path)
    }

    fn open(path: &Path, room: Option<&Arc<Room>>) -> Player {
        let card = room.cloned().map(|room| -> OpenCard {
            Box::new(move |control: &Arc<Control>| fake::open(&room, control))
        });
        Player::open_on(path, &ON_CPU, card).unwrap()
    }

    /// Plays in real time until `done`, like a front-end. Returns the PTS of
    /// the pictures shown.
    fn run(player: &mut Player, mut done: impl FnMut(&Player) -> bool) -> Vec<f64> {
        let give_up = Instant::now() + Duration::from_secs(10);
        let mut shown = Vec::new();
        loop {
            let now = Instant::now();
            assert!(now < give_up, "timeout in state {:?}", player.state());
            let poll = player.poll(now);
            if poll.changed {
                shown.push(poll.frame.unwrap().pts);
            }
            let wake = poll.next_deadline.unwrap_or(now + 5 * MS);
            if done(player) {
                return shown;
            }
            thread::sleep(wake.saturating_duration_since(now).min(5 * MS));
        }
    }

    fn run_for(player: &mut Player, time: Duration) -> Vec<f64> {
        let end = Instant::now() + time;
        run(player, |_| Instant::now() >= end)
    }

    fn close(a: f64, b: f64, tolerance: f64) {
        assert!((a - b).abs() <= tolerance, "{a} is not close to {b}");
    }

    #[test]
    fn pause_stops_everything_and_loses_no_time() {
        let dir = tempfile::tempdir().unwrap();
        let Some(path) = generate(dir.path(), 4.0) else {
            return;
        };
        for room in [None, Some(Arc::new(Room::default()))] {
            // The sound, and so the clock, starts after the card's latency.
            let latency = room.as_ref().map_or(0.0, |_| LATENCY);
            let mut player = open(&path, room.as_ref());
            let mut shown = run(&mut player, |p| p.state() == State::Playing);
            shown.extend(run_for(&mut player, 400 * MS));

            player.pause();
            // What the card already has is still heard, and seen.
            shown.extend(run_for(&mut player, 250 * MS));
            assert_eq!(player.state(), State::Paused);
            let paused_at = player.position(Instant::now());
            close(paused_at, 0.4, 0.08);
            assert!(run_for(&mut player, 300 * MS).is_empty());
            assert_eq!(player.position(Instant::now()), paused_at);
            assert_eq!(player.poll(Instant::now()).next_deadline, None, "sleeps");

            player.play();
            let resumed = Instant::now();
            shown.extend(run_for(&mut player, 600 * MS));
            let now = Instant::now();
            let expected = paused_at + (now - resumed).as_secs_f64() - latency;
            close(player.position(now), expected, 0.06);
            assert_eq!(player.dropped_frames(), 0);
            for (i, pts) in shown.iter().enumerate() {
                close(*pts, i as f64 * 0.1, 1e-3); // none missing
            }
        }
    }

    #[test]
    fn seek_shows_the_exact_picture() {
        let dir = tempfile::tempdir().unwrap();
        let Some(path) = generate(dir.path(), 4.0) else {
            return;
        };
        let mut player = open(&path, None);
        player.pause();
        run(&mut player, |p| p.state() == State::Paused);
        // Between two frames, on a frame, on a key frame, backwards, past
        // the end, and before the start.
        for (target, picture) in [
            (2.55, 2.5),
            (3.7, 3.7),
            (2.0, 2.0),
            (1.99, 1.9),
            (0.0, 0.0),
            (99.0, 3.9),
            (-5.0, 0.0),
        ] {
            player.seek(target);
            assert_eq!(player.state(), State::Loading);
            let shown = run(&mut player, |p| p.state() != State::Loading);
            assert_eq!(player.state(), State::Paused, "stays paused");
            assert_eq!(shown.len(), 1, "{target}: {shown:?}");
            close(shown[0], picture, 1e-3);
        }
    }

    #[test]
    fn only_the_last_of_many_seeks_counts() {
        let dir = tempfile::tempdir().unwrap();
        let Some(path) = generate(dir.path(), 4.0) else {
            return;
        };
        let room = Arc::new(Room::default());
        let mut player = open(&path, Some(&room));
        run(&mut player, |p| p.state() == State::Playing);
        for i in 0..50 {
            player.seek(f64::from(i % 7) * 0.5);
            if i % 10 == 0 {
                player.poll(Instant::now());
                thread::sleep(3 * MS);
            }
        }
        player.seek(1.0);
        assert_eq!(player.position(Instant::now()), 1.0);
        let shown = run(&mut player, |p| p.position(Instant::now()) > 1.35);
        let expected = [1.0, 1.1, 1.2, 1.3];
        assert_eq!(shown.len(), expected.len(), "{shown:?}");
        shown
            .iter()
            .zip(expected)
            .for_each(|(a, b)| close(*a, b, 1e-3));
    }

    #[test]
    fn sound_and_picture_agree_after_a_seek() {
        let dir = tempfile::tempdir().unwrap();
        let Some(path) = generate(dir.path(), 4.0) else {
            return;
        };
        let room = Arc::new(Room::default());
        let mut player = open(&path, Some(&room));
        run(&mut player, |p| p.state() == State::Playing);
        player.seek(3.0); // into the loud part
        run_for(&mut player, 200 * MS);
        player.seek(1.6);
        run(&mut player, |p| p.state() == State::Playing);
        room.peaks.lock().unwrap().clear();

        // The sound that starts at 2 s must reach the card one latency before
        // the clock says 2 s.
        let is_loud = |_: &Player| room.peaks.lock().unwrap().iter().any(|&p| p > 0.1);
        let shown = run(&mut player, is_loud);
        let heard_at = player.position(Instant::now()) + LATENCY;
        close(heard_at, 2.0, 0.03);
        close(*shown.last().unwrap(), 1.8, 1e-3); // on screen at 1.85 s
    }

    #[test]
    fn volume_is_applied_without_clicks() {
        let dir = tempfile::tempdir().unwrap();
        let Some(path) = generate(dir.path(), 4.0) else {
            return;
        };
        let room = Arc::new(Room::default());
        let mut player = open(&path, Some(&room));
        run(&mut player, |p| p.state() == State::Playing);
        player.seek(2.5); // loud: peaks at 0.5
        let peak = |player: &mut Player| {
            run_for(player, 100 * MS);
            room.peaks.lock().unwrap().clear();
            run_for(player, 100 * MS);
            let peaks = room.peaks.lock().unwrap();
            peaks.iter().copied().fold(0.0, f32::max)
        };
        close(peak(&mut player).into(), 0.5, 0.02);
        player.set_volume(0.5);
        close(peak(&mut player).into(), 0.5 / 8.0, 0.01);
        player.set_muted(true);
        assert_eq!(peak(&mut player), 0.0);
        player.set_muted(false);
        player.set_volume(7.0);
        assert_eq!(player.volume(), 1.0);
        close(peak(&mut player).into(), 0.5, 0.02);
    }

    #[test]
    fn changes_the_audio_track_where_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let Some(path) = generate_two_tracks(dir.path()) else {
            return;
        };
        let room = Arc::new(Room::default());
        let mut player = open(&path, Some(&room));
        let tracks: Vec<_> = player.audio_tracks().cloned().collect();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[1].label.language.as_deref(), Some("jpn"));
        let (silent, loud) = (Some(tracks[0].id), Some(tracks[1].id));
        assert_eq!(player.audio_track(), silent);
        // The loudest sample of the next 200 ms, once what precedes is gone.
        let peak = |player: &mut Player| {
            run(player, |p| p.state() != State::Loading);
            run_for(player, 100 * MS);
            room.peaks.lock().unwrap().clear();
            run_for(player, 200 * MS);
            let peaks = room.peaks.lock().unwrap();
            peaks.iter().copied().fold(0.0, f32::max)
        };
        run(&mut player, |p| p.position(Instant::now()) > 0.5);
        assert_eq!(peak(&mut player), 0.0);

        let before = player.position(Instant::now());
        player.select_audio(loud);
        close(player.position(Instant::now()), before, 1e-3);
        assert_eq!(player.audio_track(), loud);
        assert_eq!(player.info().audio.as_ref().unwrap().codec, "flac");
        close(peak(&mut player).into(), 0.5, 0.02);

        // While paused, it stays there, and the new track is heard later.
        player.select_audio(silent);
        player.pause();
        run_for(&mut player, 300 * MS);
        let paused_at = player.position(Instant::now());
        player.select_audio(loud);
        run(&mut player, |p| p.state() == State::Paused);
        assert_eq!(peak(&mut player), 0.0);
        close(player.position(Instant::now()), paused_at, 1e-3);
        player.play();
        close(peak(&mut player).into(), 0.5, 0.02);

        // Without any track, the video goes on to its end, even after a seek.
        player.select_audio(None);
        assert_eq!(player.audio_track(), None);
        assert_eq!(peak(&mut player), 0.0);
        player.seek(3.0);
        let start = Instant::now();
        let shown = run(&mut player, |p| p.state() == State::Ended);
        assert_eq!(shown.len(), 10, "{shown:?}");
        close(start.elapsed().as_secs_f64(), 1.0, 0.3);

        // Once ended, it stays so.
        player.select_audio(loud);
        run_for(&mut player, 100 * MS);
        assert_eq!(player.state(), State::Ended);
        player.seek(2.0);
        close(peak(&mut player).into(), 0.5, 0.02);
    }

    #[test]
    fn restarts_after_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let Some(path) = generate(dir.path(), 4.0) else {
            return;
        };
        let room = Arc::new(Room::default());
        let mut player = open(&path, Some(&room));
        run(&mut player, |p| p.state() == State::Playing);
        player.seek(3.6);
        let shown = run(&mut player, |p| p.state() == State::Ended);
        assert_eq!(shown.len(), 4, "{shown:?}");
        let end = player.position(Instant::now());
        close(end, 4.0, 0.06);
        run_for(&mut player, 100 * MS);
        assert_eq!(player.position(Instant::now()), end, "the clock stops");

        player.seek(end - 0.4);
        run(&mut player, |p| p.state() == State::Ended);
        player.play();
        let shown = run(&mut player, |p| p.position(Instant::now()) > 0.15);
        close(shown[0], 0.0, 1e-3);
    }

    #[test]
    fn video_longer_than_its_audio() {
        let dir = tempfile::tempdir().unwrap();
        let Some(path) = generate(dir.path(), 0.5) else {
            return;
        };
        let room = Arc::new(Room::default());
        let mut player = open(&path, Some(&room));
        let start = Instant::now();
        let shown = run(&mut player, |p| p.position(Instant::now()) > 1.05);
        assert_eq!(shown.len(), 11, "{shown:?}");
        close(start.elapsed().as_secs_f64(), 1.05, 0.25);
        // Where there is no sound at all.
        player.seek(3.5);
        let shown = run(&mut player, |p| p.state() == State::Ended);
        assert_eq!(shown.len(), 5, "{shown:?}");
    }

    #[test]
    fn survives_losing_the_sound_card() {
        let dir = tempfile::tempdir().unwrap();
        let Some(path) = generate(dir.path(), 4.0) else {
            return;
        };
        let room = Arc::new(Room::default());
        let mut player = open(&path, Some(&room));
        run(&mut player, |p| p.position(Instant::now()) > 1.7);

        // Another card takes over, at the same position.
        room.unplug.store(true, Ordering::Relaxed);
        let is_loud = |_: &Player| room.peaks.lock().unwrap().iter().any(|&p| p > 0.1);
        run(&mut player, is_loud);
        assert_eq!(player.info().clock, ClockKind::Audio);
        close(player.position(Instant::now()), 2.0 - LATENCY, 0.03);

        // No card left: the video goes on alone.
        room.empty.store(true, Ordering::Relaxed);
        room.unplug.store(true, Ordering::Relaxed);
        run(&mut player, |p| p.info().clock == ClockKind::Wall);
        close(player.position(Instant::now()), 2.0 - LATENCY, 0.06);
        run(&mut player, |p| p.state() == State::Ended);
        // Still controllable.
        player.seek(3.5);
        let shown = run(&mut player, |p| p.state() == State::Ended);
        assert_eq!(shown.len(), 5, "{shown:?}");
    }

    /// A file on a disk that fails past some offset.
    struct FailingDisk {
        file: std::fs::File,
        limit: Arc<AtomicU64>,
    }

    impl Read for FailingDisk {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if io::Seek::stream_position(&mut self.file)? >= self.limit.load(Ordering::Relaxed) {
                return Err(io::Error::from_raw_os_error(5)); // EIO
            }
            self.file.read(buf)
        }
    }

    impl io::Seek for FailingDisk {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.file.seek(to)
        }
    }

    #[test]
    fn a_read_error_is_not_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let Some(path) = generate(dir.path(), 4.0) else {
            return;
        };
        ffmpeg::init().unwrap();
        let limit = Arc::new(AtomicU64::new(u64::MAX));
        let file = std::fs::File::open(&path).unwrap();
        let size = file.metadata().unwrap().len();
        let disk = FailingDisk {
            file,
            limit: limit.clone(),
        };
        let io = ffmpeg::format::context::StreamIo::from_read_seek(disk).unwrap();
        let input = ffmpeg::format::input_from_stream(io, None, None).unwrap();
        limit.store(size / 2, Ordering::Relaxed);
        let mut player = Player::start(input, &path, &ON_CPU, None).unwrap();

        // What was read before the error is still played.
        let shown = run(&mut player, |p| p.state() == State::Failed);
        assert!(shown.len() > 5, "{shown:?}");
        assert!(matches!(player.error(), Some(Error::Read(_))));

        // The disk works again: so does playback.
        limit.store(u64::MAX, Ordering::Relaxed);
        player.seek(3.5);
        assert!(player.error().is_none());
        let shown = run(&mut player, |p| p.ended.is_some());
        assert_eq!(player.state(), State::Ended);
        assert_eq!(shown.len(), 5, "{shown:?}");
    }
}
