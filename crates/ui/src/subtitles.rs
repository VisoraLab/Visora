//! Draws the subtitles over the video.

use std::sync::Arc;

use engine::subtitles::{Cue, Text};
use gpui::{
    App, Div, FontStyle, FontWeight, HighlightStyle, IntoElement, ParentElement as _, Pixels,
    RenderOnce, SharedString, Styled as _, StyledText, Window, div, prelude::FluentBuilder as _,
    px, relative, rgb, rgba,
};

use common::settings::{Color, SubtitleSettings};

/// The height of the area for which the sizes below are given.
const REFERENCE: f32 = 1080.0;
/// The letters, for an area of [`REFERENCE`] height. Below 1, the growth makes
/// them a bigger share of a smaller area, still read in the picture in
/// picture, but not so big as to cover its video.
const LETTERS: Proportion = Proportion {
    at_reference: 54.0,
    growth: 0.88,
};
/// Between the texts and the bottom, before the offset chosen by the user.
const MARGIN: Proportion = Proportion {
    at_reference: 54.0,
    growth: 0.6,
};
/// The biggest letters, on a large screen.
const BIGGEST: Pixels = px(80.0);
/// On each side of the texts, for a width of the area of 1: a fixed margin
/// would leave little room in a small window.
const SIDES: f32 = 0.025;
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

/// Room left under a picture for its subtitles to be read there rather than
/// over it, in letters of their size: two lines and their margins.
const ROOM_UNDER: f32 = 4.0;

/// A length that follows the height of the area, less than proportionally.
struct Proportion {
    at_reference: f32,
    /// 1 is proportional to the height, 0 does not change with it.
    growth: f32,
}

impl Proportion {
    fn of(&self, height: Pixels) -> Pixels {
        px(self.at_reference * (f32::from(height) / REFERENCE).powf(self.growth))
    }
}

/// The texts to read, at the bottom of an area of that height, which must be
/// positioned (`relative`).
#[derive(IntoElement)]
pub struct Subtitles {
    cues: Vec<Arc<Cue>>,
    settings: SubtitleSettings,
    height: Pixels,
    raised: Pixels,
    picture: Option<PictureEdge>,
    scale: f32,
}

/// The bottom of the picture in the area, when it does not reach that of the area.
#[derive(Clone, Copy)]
struct PictureEdge {
    bottom: Pixels,
    area: Pixels,
}

impl Subtitles {
    pub fn new(cues: &[Arc<Cue>], settings: &SubtitleSettings, height: Pixels) -> Self {
        Self {
            cues: cues.to_vec(),
            settings: settings.clone(),
            height,
            raised: Pixels::ZERO,
            picture: None,
            scale: 1.0,
        }
    }

    /// Leaves that room below them, for what covers the bottom of the area.
    pub fn raised(mut self, raised: Pixels) -> Self {
        self.raised = raised;
        self
    }

    /// Follows the picture, whose bottom is that far from the top of the area,
    /// of `area` height: under it if the bar below has room for them, else at
    /// its bottom rather than at that of the area. For a tall screen, where
    /// the picture sits in the middle.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only phones are upright")
    )]
    pub fn under_picture(mut self, bottom: Pixels, area: Pixels) -> Self {
        self.picture = Some(PictureEdge { bottom, area });
        self
    }

    /// Makes the letters bigger, by that factor, where they are read beside
    /// the text of the interface rather than over a video in its own window.
    pub fn scaled(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }
}

impl RenderOnce for Subtitles {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self {
            cues,
            settings,
            height,
            raised,
            picture,
            scale,
        } = self;
        let size = LETTERS.of(height).min(BIGGEST) * scale * settings.size.scale();
        let offset = px(settings.offset as f32);
        // Their top just under the picture, moved by the offset but kept in the bar.
        let under = picture
            .filter(|edge| edge.area - edge.bottom >= size * ROOM_UNDER)
            .map(|edge| {
                (edge.bottom + size * 0.5 - offset).clamp(edge.bottom, edge.area - size * 2.5)
            });
        // Below the picture, what covers the bottom of the area is under the bar.
        let raised = match picture {
            Some(edge) => raised.max(edge.area - edge.bottom),
            None => raised,
        };
        // Whatever the offset, they stay in the area.
        let bottom = (MARGIN.of(height) + offset).clamp(Pixels::ZERO, height * 0.85);
        div()
            .absolute()
            // Over the area, wherever the elements before it end.
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .px(relative(SIDES))
            .map(|area| match under {
                Some(top) => area.justify_start().pt(top),
                None => area.justify_end().pb(bottom + raised),
            })
            .text_size(size)
            .line_height(relative(1.25))
            .font_weight(FontWeight::MEDIUM)
            .text_center()
            .when_some(settings.font.clone(), |area, font| area.font_family(font))
            .children(
                cues.iter()
                    .map(|cue| outlined(&cue.text, size * settings.outline.width(), &settings)),
            )
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Sizes tried by eye: a full HD screen, the picture in picture at 480 by
    /// 270, and the smallest one, at 200 by 112.
    #[test]
    fn smaller_areas_get_relatively_bigger_letters() {
        let size = |height: f32| f32::from(LETTERS.of(px(height)));
        let margin = |height: f32| f32::from(MARGIN.of(px(height)));
        assert_eq!(size(1080.0), 54.0);
        assert!((15.5..17.0).contains(&size(270.0)), "{}", size(270.0));
        assert!((7.0..8.5).contains(&size(112.0)), "{}", size(112.0));
        assert_eq!(margin(1080.0), 54.0);
        assert!((22.0..25.0).contains(&margin(270.0)), "{}", margin(270.0));
    }
}
