//! What the engine is doing, written over the video.

use std::time::Instant;

use engine::{AudioInfo, Player, VideoInfo};
use gpui::{
    Div, FontFeatureTag, FontFeatures, ParentElement as _, Pixels, Styled as _, div, px, rgb, rgba,
};

use crate::playback::speed_name;
use crate::{layout, theme};

/// Fixed: it would follow the numbers.
const WIDTH: Pixels = px(280.0);
/// Gives all digits the same width, if the font can.
const TABULAR: FontFeatureTag = FontFeatureTag::expect_valid(*b"tnum");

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
        // Apart: nothing after a number that grows, which would move.
        lines.push(("Shown", stats.shown.to_string()));
        lines.push(("Dropped", stats.dropped.to_string()));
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
        .w(WIDTH)
        .p_3()
        .rounded(px(8.0))
        .bg(rgba(theme::PANEL))
        .text_xs()
        .font_features(FontFeatures::new([(TABULAR, 1)]))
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
                .child(div().flex_1().min_w_0().child(value))
        }))
}
