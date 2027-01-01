//! The sliders of the equalizer, and what they do to each note.

use common::settings::Settings;
use engine::Equalizer;
use gpui::{
    Bounds, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder,
    Pixels, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, canvas, div,
    fill, point, prelude::FluentBuilder as _, px, rgb, size,
};
use i18n::tr;
use log::warn;
use ui::controls;
use ui::options::{self, Typing};

use super::quantity::Quantity;
use super::{Preferences, Slider, Typed};

/// Height of the sliders.
const HEIGHT: Pixels = px(200.0);
/// Below that, values would not fit.
const NARROWEST: Pixels = px(680.0);
/// Lines behind the sliders, in decibels.
const LINES: [f32; 5] = [20.0, 10.0, 0.0, -10.0, -20.0];
/// Between two points of the curve.
const STEP: Pixels = px(3.0);

pub fn graph(
    settings: &Settings,
    typing: Option<&Typing<Typed>>,
    cx: &mut Context<Preferences>,
) -> Stateful<Div> {
    let equalizer = settings.audio.equalizer;
    let color = if equalizer.enabled {
        theme::BRAND
    } else {
        theme::MUTED
    };
    let bands = (Equalizer::FREQUENCIES.into_iter().enumerate()).map(|(band, frequency)| {
        let id = [
            "60", "170", "310", "600", "1k", "3k", "6k", "12k", "14k", "16k",
        ][band];
        let name = match frequency {
            f if f < 1000.0 => format!("{f} Hz"),
            f => format!("{} kHz", f / 1000.0),
        };
        let quantity = Quantity::Band(band);
        column(id, name.into(), quantity, color, settings, typing, cx).into_any_element()
    });
    let bands: Vec<_> = bands.collect();
    let preamp = column(
        "preamp",
        tr!("preamp").into(),
        Quantity::Preamp,
        color,
        settings,
        typing,
        cx,
    );
    let graph = div()
        .w_full()
        .min_w(NARROWEST)
        .p_4()
        .flex()
        .gap_2()
        .rounded(px(8.0))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .text_xs()
        .child(preamp.flex_none().w(px(60.0)))
        .child(scale())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .relative()
                .child(
                    curve(equalizer.values(), equalizer.enabled)
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(HEIGHT),
                )
                .child(div().relative().w_full().flex().children(bands)),
        );
    // It scrolls in a small window.
    div()
        .id("equalizer")
        .w_full()
        .overflow_x_scroll()
        .child(graph)
}

/// A slider, its name and its value.
fn column(
    id: &'static str,
    name: SharedString,
    quantity: Quantity,
    color: u32,
    settings: &Settings,
    typing: Option<&Typing<Typed>>,
    cx: &mut Context<Preferences>,
) -> Div {
    let bar = controls::vertical_track(quantity.place(settings), color).h(HEIGHT);
    let field = options::typed_field(
        id,
        Typed::Quantity(quantity),
        quantity.text(settings),
        typing,
        cx,
    );
    div()
        .flex_1()
        .min_w_0()
        .px(px(2.0))
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .child(controls::vertical_slider(
            Slider::Quantity(quantity),
            // Easier to aim at than the bar alone.
            div().px_2().child(bar),
            cx.entity(),
        ))
        .child(div().mt_1().text_color(rgb(theme::MUTED)).child(name))
        .child(field.w_full().max_w(px(64.0)).px_1().justify_center())
}

/// The names of the lines.
fn scale() -> impl IntoElement {
    div()
        .flex_none()
        .relative()
        .w(px(40.0))
        .h(HEIGHT)
        .text_color(rgb(theme::MUTED))
        .children(LINES.map(|decibels| {
            let line = px(16.0);
            div()
                .absolute()
                .right_0()
                .top(HEIGHT * from_top(decibels) - line / 2.0)
                .h(line)
                .line_height(line)
                .whitespace_nowrap()
                .child(match decibels {
                    0.0 => "0 dB".into(),
                    _ => format!("{decibels:+} dB"),
                })
                .when(decibels == 0.0, |name| name.text_color(rgb(theme::INK)))
        }))
}

/// From 0 to 1.
fn from_top(decibels: f32) -> f32 {
    0.5 - decibels / Equalizer::LIMIT / 2.0
}

/// The note at a place of the graph, counted in bands: 0 in the middle of the
/// first one, 1 in the middle of the next.
fn note_at(place: f32) -> f32 {
    let notes = Equalizer::FREQUENCIES;
    // The ends go on like the bands beside them.
    let before = (place.max(0.0) as usize).min(notes.len() - 2);
    let (low, high) = (notes[before], notes[before + 1]);
    low * (high / low).powf(place - before as f32)
}

/// How much louder each note is, on top of a few lines.
fn curve(equalizer: Equalizer, enabled: bool) -> gpui::Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            for decibels in LINES {
                let y = bounds.top() + bounds.size.height * from_top(decibels);
                let line = Bounds::new(point(bounds.left(), y), size(bounds.size.width, px(1.0)));
                window.paint_quad(fill(line, rgb(theme::BORDER)));
            }
            let curve = equalizer.curve();
            let bands = Equalizer::FREQUENCIES.len() as f32;
            let mut path = PathBuilder::stroke(px(2.0));
            let steps = ((bounds.size.width / STEP) as usize).max(1);
            for step in 0..=steps {
                let along = step as f32 / steps as f32;
                let decibels = curve.at(note_at(along * bands - 0.5));
                let height = from_top(decibels).clamp(0.0, 1.0);
                let at = point(
                    bounds.left() + bounds.size.width * along,
                    bounds.top() + bounds.size.height * height,
                );
                match step {
                    0 => path.move_to(at),
                    _ => path.line_to(at),
                }
            }
            let color = if enabled { theme::ACCENT } else { theme::MUTED };
            match path.build() {
                Ok(path) => window.paint_path(path, rgb(color)),
                Err(e) => warn!("cannot draw the equalizer: {e}"),
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_are_at_their_note() {
        for (band, frequency) in Equalizer::FREQUENCIES.into_iter().enumerate() {
            assert!((note_at(band as f32) / frequency - 1.0).abs() < 1e-3);
        }
        assert!(note_at(-0.5) > 20.0 && note_at(9.5) < 20_000.0);
    }
}
