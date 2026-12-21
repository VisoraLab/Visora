//! Draws the subtitles over the video.

use std::sync::Arc;

use engine::subtitles::{Cue, Text};
use gpui::{
    Div, FontStyle, FontWeight, HighlightStyle, ParentElement as _, Pixels, SharedString,
    Styled as _, StyledText, div, prelude::FluentBuilder as _, px, relative, rgb, rgba,
};

use crate::settings::{Color, SubtitleSettings};
use crate::theme;

/// Size of the letters for a height of the video of 1.
const SCALE: f32 = 0.05;
/// Where to draw the dark copies of a text that make its outline: GPUI cannot
/// draw one.
const AROUND: [(f32, f32); 8] = [
    (-1.0, 0.0),
    (1.0, 0.0),
    (0.0, -1.0),
    (0.0, 1.0),
    (-0.7, -0.7),
    (0.7, -0.7),
    (-0.7, 0.7),
    (0.7, 0.7),
];

/// The texts to read, at the bottom of an area of that height. `raised` leaves
/// room below them.
pub fn overlay(
    cues: &[Arc<Cue>],
    settings: &SubtitleSettings,
    height: Pixels,
    raised: Pixels,
) -> Div {
    let size = (height * SCALE).clamp(px(14.0), px(80.0)) * settings.size.scale();
    // Whatever the offset, they stay in the area.
    let bottom = (height * 0.05 + px(settings.offset as f32)).clamp(Pixels::ZERO, height * 0.85);
    div()
        .absolute()
        .size_full()
        .flex()
        .flex_col()
        .justify_end()
        .items_center()
        .px_8()
        .pb(bottom + raised)
        .text_size(size)
        .line_height(relative(1.25))
        .font_weight(FontWeight::MEDIUM)
        .text_center()
        .when_some(settings.font.clone(), |area, font| area.font_family(font))
        .children(
            cues.iter()
                .map(|cue| outlined(&cue.text, size * settings.outline.width(), settings)),
        )
}

fn outlined(text: &Text, width: Pixels, settings: &SubtitleSettings) -> Div {
    let background = u32::from(settings.background.min(100)) * 0xFF / 100;
    let content = SharedString::from(text.text.clone());
    let copy = |Color(color)| {
        let highlights = text.styles.iter().map(|(range, style)| {
            let highlight = HighlightStyle {
                font_weight: style.bold.then_some(FontWeight::BOLD),
                font_style: style.italic.then_some(FontStyle::Italic),
                ..HighlightStyle::default()
            };
            (range.clone(), highlight)
        });
        div()
            .w_full()
            .text_color(rgb(color))
            .child(StyledText::new(content.clone()).with_highlights(highlights))
    };
    div()
        .relative()
        .max_w_full()
        .when(background > 0, |text| {
            text.bg(rgba(theme::SUBTITLE_OUTLINE << 8 | background))
        })
        .when(width > Pixels::ZERO, |text| {
            text.children(AROUND.map(|(x, y)| {
                copy(settings.outline_color)
                    .absolute()
                    .left(width * x)
                    .top(width * y)
            }))
        })
        .child(copy(settings.color))
}
