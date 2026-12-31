//! MPRIS, the media controls of the Linux desktop, on D-Bus: the app is seen as
//! `org.mpris.MediaPlayer2.visora` by the media widget of the desktop and `playerctl`.

use std::time::Instant;

use common::paths;
use common::settings::Repeat;
use common::variant::{VARIANT, Variant};
use gpui::ForegroundExecutor;
use log::{debug, warn};
use mpris_server::zbus;
use mpris_server::{LoopStatus, Metadata, PlaybackStatus, Player, Time, TrackId};
use ui::media_session::{Command, Session};
use url::Url;

use super::{Request, Shown};

/// Further than this from where playback should be, in seconds, the position was
/// moved: the controls are told, to move their progress bar.
const JUMP: f64 = 1.0;

/// What was last given to the controls.
#[derive(Default)]
struct Applied {
    shown: Option<Shown>,
    /// Counts the media played, to name each one ([`TrackId`]).
    tracks: u64,
    /// Where playback was, and when.
    moving: Option<(f64, Instant)>,
}

/// Shows each of `updates`, and sends what the user asks to `requests`, until
/// `updates` closes.
pub async fn serve(
    updates: async_channel::Receiver<Shown>,
    requests: async_channel::Sender<Request>,
    executor: ForegroundExecutor,
) {
    let player = match build().await {
        Ok(player) => player,
        Err(e) => return warn!("cannot show the media controls: {e}"),
    };
    connect(&player, &requests);
    let _running = executor.spawn(player.run());
    let mut applied = Applied::default();
    while let Ok(mut shown) = updates.recv().await {
        // Only the last one matters.
        while let Ok(newer) = updates.try_recv() {
            shown = newer;
        }
        if let Err(e) = apply(&player, shown, &mut applied).await {
            warn!("cannot update the media controls: {e}");
        }
    }
}

async fn build() -> zbus::Result<Player> {
    let name = VARIANT.folder();
    // Another one may run beside it, which already has the name: the installed app
    // beside a debug build, or another profile.
    let suffix = if VARIANT == Variant::Debug || paths::profile().is_some() {
        format!("{name}.instance{}", std::process::id())
    } else {
        name.to_owned()
    };
    let player = Player::builder(&suffix)
        .identity(crate::window_title())
        .desktop_entry(ui::app_info::APP_ID)
        .can_raise(true)
        .can_quit(true)
        .can_control(true)
        .can_play(true)
        .can_pause(true)
        .playback_status(PlaybackStatus::Stopped)
        .minimum_rate(engine::MIN_SPEED)
        .maximum_rate(engine::MAX_SPEED)
        .build()
        .await?;
    debug!("showing the media controls as org.mpris.MediaPlayer2.{suffix}");
    Ok(player)
}

/// Sends what the user asks from the controls to `requests`.
fn connect(player: &Player, requests: &async_channel::Sender<Request>) {
    let send = |requests: &async_channel::Sender<Request>, request| {
        let _ = requests.try_send(request);
    };
    let on = |command| {
        let requests = requests.clone();
        move |_: &Player| send(&requests, Request::Player(command))
    };
    player.connect_play(on(Command::Play));
    player.connect_pause(on(Command::Pause));
    player.connect_play_pause(on(Command::Toggle));
    player.connect_stop(on(Command::Stop));
    player.connect_next(on(Command::Next));
    player.connect_previous(on(Command::Previous));
    player.connect_raise(on(Command::Show));
    let r = requests.clone();
    player.connect_seek(move |_, offset| {
        send(&r, Request::Player(Command::SeekBy(seconds(offset))));
    });
    let r = requests.clone();
    // Ignored if it is about a media that is not played anymore.
    player.connect_set_position(move |player, track, position| {
        if player.metadata().trackid().as_ref() == Some(track) {
            send(&r, Request::Player(Command::Seek(seconds(position))));
        }
    });
    let r = requests.clone();
    player.connect_quit(move |_| send(&r, Request::Quit));
    let r = requests.clone();
    player.connect_set_volume(move |_, volume| send(&r, Request::Volume(volume.max(0.0) as f32)));
    let r = requests.clone();
    player.connect_set_loop_status(move |_, status| send(&r, Request::Repeat(repeat(status))));
    let r = requests.clone();
    // As the specification asks: at 0, pause.
    player.connect_set_rate(move |_, rate| match rate > 0.0 {
        true => send(&r, Request::Speed(rate)),
        false => send(&r, Request::Player(Command::Pause)),
    });
}

/// Gives the controls what changed since `applied`.
async fn apply(player: &Player, shown: Shown, applied: &mut Applied) -> zbus::Result<()> {
    let before = applied.shown.take();
    let before = before.as_ref();
    let same_media = before.is_some_and(|before| {
        before.media == shown.media && same_track(before.session.as_ref(), shown.session.as_ref())
    });
    if !same_media {
        applied.tracks += 1;
        applied.moving = None;
    }
    let session = shown.session.as_ref();
    if !same_media || before.map(described) != Some(described(&shown)) {
        let mut metadata = Metadata::builder();
        if let Some(session) = session {
            let track = format!("/io/github/VisoraLab/Visora/Track/{}", applied.tracks);
            metadata = metadata
                .trackid(TrackId::try_from(track)?)
                .title(session.title.as_str())
                .length(time(session.duration));
            // As the subtitle of the notification of Android: the desktop shows the
            // artist under the title.
            if !session.subtitle.is_empty() {
                metadata = metadata.artist([session.subtitle.as_str()]);
            }
            let url = (shown.media.as_deref()).and_then(|path| Url::from_file_path(path).ok());
            if let Some(url) = url {
                metadata = metadata.url(url);
            }
        }
        let metadata = metadata.build();
        if *player.metadata() != metadata {
            player.set_metadata(metadata).await?;
        }
    }

    let status = match session {
        None => PlaybackStatus::Stopped,
        Some(Session { playing: true, .. }) => PlaybackStatus::Playing,
        Some(_) => PlaybackStatus::Paused,
    };
    player.set_playback_status(status).await?;
    player.set_can_seek(session.is_some()).await?;
    player.set_can_go_next(shown.can_next).await?;
    player.set_can_go_previous(shown.can_previous).await?;
    player.set_volume(shown.volume).await?;
    player.set_loop_status(loop_status(shown.repeat)).await?;
    if let Some(session) = session {
        player.set_rate(session.speed).await?;
        // The controls ask for it when they want it, and move it on by themselves:
        // they are only told when it jumps.
        player.set_position(time(session.position));
        let now = Instant::now();
        let expected = applied.moving.map(|(position, at)| {
            let speed = before
                .and_then(|before| before.session.as_ref())
                .map_or(0.0, |before| match before.playing {
                    true => before.speed,
                    false => 0.0,
                });
            position + now.duration_since(at).as_secs_f64() * speed
        });
        if expected.is_some_and(|expected| (session.position - expected).abs() > JUMP) {
            player.seeked(time(session.position)).await?;
        }
        applied.moving = Some((session.position, now));
    }
    applied.shown = Some(shown);
    Ok(())
}

/// What the metadata shows of the session.
fn described(shown: &Shown) -> Option<(&str, &str, f64)> {
    let session = shown.session.as_ref()?;
    Some((&session.title, &session.subtitle, session.duration))
}

/// Both say the same media: only its position, its speed or its duration (once
/// known) may change.
fn same_track(before: Option<&Session>, now: Option<&Session>) -> bool {
    match (before, now) {
        (Some(before), Some(now)) => before.title == now.title && before.subtitle == now.subtitle,
        (None, None) => true,
        _ => false,
    }
}

fn time(seconds: f64) -> Time {
    Time::from_micros((seconds.max(0.0) * 1_000_000.0) as i64)
}

fn seconds(time: Time) -> f64 {
    time.as_micros() as f64 / 1_000_000.0
}

fn loop_status(repeat: Repeat) -> LoopStatus {
    match repeat {
        Repeat::Off => LoopStatus::None,
        Repeat::One => LoopStatus::Track,
        Repeat::All => LoopStatus::Playlist,
    }
}

fn repeat(status: LoopStatus) -> Repeat {
    match status {
        LoopStatus::None => Repeat::Off,
        LoopStatus::Track => Repeat::One,
        LoopStatus::Playlist => Repeat::All,
    }
}
