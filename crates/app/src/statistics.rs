//! What the engine is doing, written over the video.

use std::time::Instant;

use engine::{AudioInfo, Player, VideoInfo};
use gpui::{Div, ParentElement as _, Styled as _, div, px, rgb, rgba};

use crate::playback::speed_name;
use crate::{layout, theme};

pub fn overlay(player: &Player) -> Div {
    let stats = player.stats();
    let info = player.info();
    let mut lines = Vec::new();
    if let Some(video) = &info.video {
        let VideoInfo {
            width,
            height,
            codec,
            frame_rate,
        } = video;
        let decoder = if stats.hardware { "GPU" } else { "CPU" };
        lines.push(("Video", format!("{codec}, {width} × {height}, {decoder}")));
        if let Some(rate) = frame_rate {
            lines.push(("Frame Rate", format!("{rate:.3} fps")));
        }
        let frames = format!("{} shown, {} dropped", stats.shown, stats.dropped);
        lines.push(("Frames", frames));
    }
    if let Some(audio) = &info.audio {
        let AudioInfo {
            codec,
            rate,
            channels,
        } = audio;
        let sound = format!("{codec}, {rate} Hz, {channels} ch");
        lines.push(("Audio", sound));
    }
    if let Some(rate) = info.bit_rate {
        lines.push(("Bitrate", format!("{:.2} Mb/s", rate as f64 / 1e6)));
    }
    lines.push(("Buffered", format!("{:.2} MB", stats.buffered as f64 / 1e6)));
    let direction = if player.is_reversed() {
        ", backward"
    } else {
        ""
    };
    lines.push((
        "Speed",
        format!("{}{direction}", speed_name(player.speed())),
    ));
    let position = player.position(Instant::now());
    lines.push(("Position", layout::precise_time(position)));

    div()
        .absolute()
        .top_4()
        .left_4()
        .p_3()
        .rounded(px(8.0))
        .bg(rgba(theme::PANEL))
        .text_xs()
        .text_color(rgb(theme::INK))
        .children(lines.into_iter().map(|(name, value)| {
            div()
                .flex()
                .gap_2()
                .child(
                    div()
                        .w(px(72.0))
                        .flex_none()
                        .text_color(rgb(theme::MUTED))
                        .child(name),
                )
                .child(value)
        }))
}
