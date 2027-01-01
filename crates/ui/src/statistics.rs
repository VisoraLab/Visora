//! What the engine is doing, written over the video.

use std::time::Instant;

use engine::{AudioInfo, Player, VideoInfo};
use gpui::{
    Div, FontFeatureTag, FontFeatures, ParentElement as _, Pixels, Styled as _, div, px, rgb, rgba,
};
use i18n::tr;

use crate::layout;
use crate::speed::speed_name;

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
        lines.push((
            tr!("video"),
            format!("{codec}, {width} × {height}, {decoder}"),
        ));
        if let Some(rate) = frame_rate {
            lines.push((tr!("stats-frame-rate"), format!("{rate:.3} fps")));
        }
        // Apart: nothing after a number that grows, which would move.
        lines.push((tr!("stats-shown"), stats.shown.to_string()));
        lines.push((tr!("stats-dropped"), stats.dropped.to_string()));
    }
    if let Some(audio) = &info.audio {
        let AudioInfo {
            codec,
            rate,
            channels,
        } = audio;
        let sound = format!("{codec}, {rate} Hz, {channels} ch");
        lines.push((tr!("audio"), sound));
    }
    if let Some(rate) = info.bit_rate {
        lines.push((
            tr!("stats-bitrate"),
            format!("{:.2} Mb/s", rate as f64 / 1e6),
        ));
    }
    lines.push((
        tr!("stats-buffered"),
        format!("{:.2} MB", stats.buffered as f64 / 1e6),
    ));
    let speed = speed_name(player.speed()).to_string();
    let speed = match player.is_reversed() {
        true => tr!("stats-speed-backward", speed = speed),
        false => speed,
    };
    lines.push((tr!("speed"), speed));
    let position = player.position(Instant::now());
    lines.push((tr!("position"), layout::precise_time(position)));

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
