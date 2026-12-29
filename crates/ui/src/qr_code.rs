//! A QR code, to give a text to a phone by its camera.

use std::rc::Rc;

use gpui::{
    App, Bounds, IntoElement, Pixels, RenderOnce, Styled as _, Window, canvas, div, fill, point,
    prelude::*, px, rgb, size,
};
use qrcode::types::{Color, QrError};

/// The light margin around the code, in modules: scanners need it to find the code.
const QUIET_ZONE: usize = 4;

/// A text drawn as a QR code, in a square of `size`. Dark modules on a light
/// background, as scanners expect, whatever the theme.
#[derive(IntoElement)]
pub struct QrCode {
    /// The modules, row by row.
    modules: Rc<[Color]>,
    /// The modules of a row, without the quiet zone.
    width: usize,
    size: Pixels,
}

impl QrCode {
    /// Fails only when the text is too long for a QR code.
    pub fn new(text: &str, size: Pixels) -> Result<Self, QrError> {
        let code = qrcode::QrCode::new(text)?;
        Ok(Self {
            width: code.width(),
            modules: code.into_colors().into(),
            size,
        })
    }
}

impl RenderOnce for QrCode {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self {
            modules,
            width,
            size: side,
        } = self;
        div()
            .size(side)
            .flex_none()
            .rounded(px(6.0))
            .bg(rgb(theme::INK))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| paint(&modules, width, bounds, window),
                )
                .size_full(),
            )
    }
}

/// Paints the dark modules, each run of a row as one quad. A module is a whole
/// number of device pixels, so that no seam shows between two of them.
fn paint(modules: &[Color], width: usize, bounds: Bounds<Pixels>, window: &mut Window) {
    let scale = window.scale_factor();
    let across = (width + 2 * QUIET_ZONE) as f32;
    let module = px((f32::from(bounds.size.width) * scale / across)
        .floor()
        .max(1.0)
        / scale);
    // Centered: the rounding leaves a little more margin.
    let drawn = module * width as f32;
    // On a device pixel too, for the same reason.
    let snap = |at: Pixels| px((f32::from(at) * scale).round() / scale);
    let origin = point(
        snap(bounds.left() + (bounds.size.width - drawn) / 2.0),
        snap(bounds.top() + (bounds.size.height - drawn) / 2.0),
    );
    for (y, row) in modules.chunks(width).enumerate() {
        let mut x = 0;
        while x < width {
            if row[x] == Color::Light {
                x += 1;
                continue;
            }
            let start = x;
            while x < width && row[x] == Color::Dark {
                x += 1;
            }
            let corner = point(
                origin.x + module * start as f32,
                origin.y + module * y as f32,
            );
            let run = Bounds::new(corner, size(module * (x - start) as f32, module));
            window.paint_quad(fill(run, rgb(theme::SURFACE_100)));
        }
    }
}
