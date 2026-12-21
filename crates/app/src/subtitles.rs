//! Draws the subtitles over the video.

use std::sync::Arc;

use engine::subtitles::{Cue, Text};
use gpui::{
    Div, FontStyle, FontWeight, HighlightStyle, ParentElement as _, Pixels, SharedString,
    Styled as _, StyledText, div, px, relative, rgb,
};

use crate::theme;

/// Size of the letters for a height of the video of 1.
const SCALE: f32 = 0.05;
/// Width of the outline for letters of a size of 1.
const OUTLINE: f32 = 0.06;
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
pub fn overlay(cues: &[Arc<Cue>], height: Pixels, raised: Pixels) -> Div {
    let size = (height * SCALE).clamp(px(14.0), px(80.0));
    div()
        .absolute()
        .size_full()
        .flex()
        .flex_col()
        .justify_end()
        .items_center()
        .px_8()
        .pb(height * 0.05 + raised)
        .text_size(size)
        .line_height(relative(1.25))
        .font_weight(FontWeight::MEDIUM)
        .text_center()
        .children(cues.iter().map(|cue| outlined(&cue.text, size * OUTLINE)))
}

fn outlined(text: &Text, width: Pixels) -> Div {
    let content = SharedString::from(text.text.clone());
    let copy = |color| {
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
        .children(AROUND.map(|(x, y)| {
            copy(theme::SUBTITLE_OUTLINE)
                .absolute()
                .left(width * x)
                .top(width * y)
        }))
        .child(copy(theme::SUBTITLE))
}
