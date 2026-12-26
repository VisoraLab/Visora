//! The popup of an update: what changed, then the button that installs it.

use gpui::{
    Context, Entity, EventEmitter, IntoElement, Render, SharedString, Window, div, prelude::*, px,
    rgb,
};

use crate::channel::{CHANNEL, Channel};
use crate::controls::progress;
use crate::popup;
use crate::update::{Status, Updater};

/// Sent to the shell, which shows the popup.
pub enum UpdatePopupEvent {
    Close,
    /// The user wants it: the shell asks the system for the permission, then
    /// downloads it.
    Install,
}

pub struct UpdatePopup {
    updater: Entity<Updater>,
}

impl UpdatePopup {
    pub fn new(updater: Entity<Updater>, cx: &mut Context<Self>) -> Self {
        cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        Self { updater }
    }
}

impl EventEmitter<UpdatePopupEvent> for UpdatePopup {}

impl Render for UpdatePopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.updater.read(cx).status().clone();
        // Within the screen: the notes take what is left, and scroll.
        let card = popup::card(CHANNEL.name(), cx, |_, _, cx| {
            cx.emit(UpdatePopupEvent::Close)
        })
        .min_h_0();
        let Some(update) = status.update().cloned() else {
            return card.child(muted("No update for now."));
        };
        let (about, notes_title) = match CHANNEL {
            Channel::Stable => (
                format!("Version {} is available.", update.version),
                "What's New",
            ),
            Channel::Nightly => (
                format!(
                    "A newer nightly is available, {}. Built from the latest changes, it may break.",
                    update.version
                ),
                "Changes Since the Last Release",
            ),
        };
        let notes = (update.notes.iter())
            .filter(|notes| !notes.items.is_empty())
            .enumerate()
            .map(|(index, notes)| {
                div()
                    .id(("notes", index))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_color(rgb(theme::BRAND))
                            .child(SharedString::from(notes.section.clone())),
                    )
                    .children(notes.items.iter().map(|item| {
                        div()
                            .flex()
                            .gap_2()
                            .child(div().flex_none().child("•"))
                            .child(div().flex_1().child(SharedString::from(item.clone())))
                    }))
            });
        let has_notes = update.notes.iter().any(|notes| !notes.items.is_empty());
        let actions =
            match &status {
                Status::Downloading { progress: done, .. } => div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(muted(format!("Downloading… {:.0} %", done * 100.0)))
                    .child(progress(Some(*done)).h(px(4.0)))
                    .child(popup::wide_button("Stop", true).on_click(cx.listener(
                        |popup, _, _, cx| {
                            popup.updater.update(cx, |updater, _| updater.stop());
                        },
                    ))),
                Status::Installing(_) => div().child(popup::wide_button("Installing…", false)),
                Status::Available(_)
                | Status::InstallFailed { .. }
                | Status::Unknown
                | Status::Checking
                | Status::UpToDate
                | Status::CheckFailed(_) => div()
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .child(popup::wide_button("Later", true).on_click(cx.listener(
                                |popup, _, _, cx| {
                                    popup.updater.update(cx, Updater::skip);
                                    cx.emit(UpdatePopupEvent::Close);
                                },
                            ))),
                    )
                    .child(div().flex_1().child(
                        popup::wide_button("Install", true).on_click(
                            cx.listener(|_, _, _, cx| cx.emit(UpdatePopupEvent::Install)),
                        ),
                    )),
            };
        card.child(div().child(about))
            .when(has_notes, |card| {
                card.child(div().pt_2().text_base().child(notes_title))
                    .child(
                        div()
                            .id("update-notes")
                            .min_h_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .children(notes),
                    )
            })
            .when_some(
                match &status {
                    Status::InstallFailed { error, .. } => Some(error.clone()),
                    _ => None,
                },
                |card, error| card.child(div().text_color(rgb(theme::DANGER)).child(error)),
            )
            .child(div().pt_2().child(actions))
    }
}

fn muted(text: impl Into<SharedString>) -> gpui::Div {
    div().text_color(rgb(theme::MUTED)).child(text.into())
}
