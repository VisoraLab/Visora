//! What the desktop and the phone show the same way of the library shared:
//! the id of this device, and the devices that ask or were let in.

use gpui::{
    Div, ElementId, ParentElement as _, SharedString, Styled as _, div, prelude::*, px, rgb,
};
use i18n::tr;
use share::EndpointId;

use crate::qr_code::QrCode;

/// A device, by its name and the start of its id. `connected` says whether it
/// is there now, when that means something.
pub fn device(name: String, id: EndpointId, connected: Option<bool>) -> Div {
    let details = match connected {
        Some(true) => tr!("device-connected", id = short(id).to_string()),
        Some(false) | None => short(id).to_string(),
    };
    div()
        .flex()
        .items_center()
        .gap_3()
        .p_2()
        .rounded(px(6.0))
        .bg(rgb(theme::SURFACE_200))
        .when_some(connected, |row, connected| {
            let color = if connected {
                theme::GREEN
            } else {
                theme::MUTED
            };
            row.child(div().flex_none().size_2().rounded_full().bg(rgb(color)))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().truncate().child(name))
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(details),
                ),
        )
}

/// The id as a QR code, which the phone scans instead of typing it.
pub fn id_code(id: EndpointId) -> Option<Div> {
    let code = QrCode::new(&id.to_string(), px(200.0))
        .inspect_err(|e| log::error!("cannot draw the id as a qr code: {e}"))
        .ok()?;
    Some(div().flex().justify_center().child(code))
}

/// The id of a button of the row of a device.
pub fn row_id(name: &str, id: EndpointId) -> ElementId {
    ElementId::Name(format!("{name}-{id}").into())
}

/// Enough of an id to tell two devices apart.
pub fn short(id: EndpointId) -> SharedString {
    id.fmt_short().to_string().into()
}
