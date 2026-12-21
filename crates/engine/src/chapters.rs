//! The parts a media is divided into.

use ffmpeg_next::format::context::Input;

use crate::label::tag;

#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub title: Option<String>,
    /// Where it starts, in seconds.
    pub start: f64,
}

/// The chapters of `input` in the order they are played. `origin` is where the
/// media starts, in seconds of the container's timeline.
pub(crate) fn list(input: &Input, origin: f64) -> Vec<Chapter> {
    let mut chapters: Vec<_> = (input.chapters())
        .map(|chapter| Chapter {
            title: tag(&chapter.metadata(), "title"),
            start: (chapter.start() as f64 * f64::from(chapter.time_base()) - origin).max(0.0),
        })
        .filter(|chapter| chapter.start.is_finite()) // a broken time base
        .collect();
    chapters.sort_by(|a, b| a.start.total_cmp(&b.start));
    chapters
}
