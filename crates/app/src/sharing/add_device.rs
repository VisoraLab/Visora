//! The popup to add a device whose library to read, by its id.

use std::str::FromStr as _;

use gpui::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, rgb,
};
use share::EndpointId;

use crate::text_field::{FieldEvent, TextField};
use crate::{options, popup};

pub enum AddDeviceEvent {
    /// The user added this device: to show its library.
    Added(EndpointId),
    /// The user is done with it.
    Close,
    /// The user left the field with Escape.
    Typed,
}

pub struct AddDevice {
    field: Entity<TextField>,
    /// What is wrong with what was typed.
    invalid: Option<SharedString>,
    _field: Subscription,
}

impl EventEmitter<AddDeviceEvent> for AddDevice {}

impl AddDevice {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextField::new("Id of the device", cx));
        let events = cx.subscribe(&field, |view, _, event, cx| match event {
            FieldEvent::Changed => {
                view.invalid = None;
                cx.notify();
            }
            FieldEvent::Confirmed => view.add(cx),
            FieldEvent::Left => cx.emit(AddDeviceEvent::Typed),
        });
        Self {
            field,
            invalid: None,
            _field: events,
        }
    }

    /// Called as it is shown: lets the user type, from an empty field.
    pub fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.invalid = None;
        self.field.update(cx, |field, cx| {
            field.clear(cx);
            field.focus(window, cx);
        });
        window.request_virtual_keyboard();
    }

    /// Letters are not shortcuts.
    pub fn is_typing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.field.read(cx).is_focused(window)
    }

    /// Puts the id that the user copied in the field: too long to type on a phone,
    /// whose clipboard GPUI cannot reach yet.
    #[cfg(target_os = "android")]
    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = crate::mobile::java::pasted_text() else {
            return;
        };
        let text = text.trim().to_owned();
        self.field
            .update(cx, |field, cx| field.set_text(text.into(), cx));
        self.invalid = None;
        cx.notify();
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let typed = self.field.read(cx).text().trim().to_owned();
        match EndpointId::from_str(&typed) {
            Ok(server) => cx.emit(AddDeviceEvent::Added(server)),
            Err(_) => {
                self.invalid = Some("This is not the id of a device".into());
                cx.notify();
            }
        }
    }
}

impl Render for AddDevice {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let explained = "On the other device, choose Share the Library… in the menu, \
            start sharing, then copy its id here. Its user lets this device in once.";
        popup::card("Add a Device", cx, |_, _, cx| {
            cx.emit(AddDeviceEvent::Close)
        })
        .child(div().text_color(rgb(theme::MUTED)).child(explained))
        .child(
            options::field("device-id")
                .w_full()
                .child(self.field.clone()),
        )
        .children(
            (self.invalid.clone())
                .map(|invalid| div().text_color(rgb(theme::DANGER)).child(invalid)),
        )
        .children(paste_button(cx))
        .child(
            popup::wide_button("Add", true).on_click(cx.listener(|view, _, _, cx| {
                view.add(cx);
            })),
        )
    }
}

/// Puts what the user copied in the field, on a phone. The desktop pastes with
/// its keys.
fn paste_button(cx: &mut Context<AddDevice>) -> Option<impl IntoElement + use<>> {
    #[cfg(target_os = "android")]
    return Some(
        popup::text_button("paste", "Paste", popup::Emphasis::Secondary, true)
            .on_click(cx.listener(|view, _, _, cx| view.paste(cx))),
    );
    #[cfg(not(target_os = "android"))]
    {
        let _ = cx;
        None::<gpui::Div>
    }
}
