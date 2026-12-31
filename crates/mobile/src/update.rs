//! The popup of an update: what changed, then the button that downloads it, or
//! installs it once downloaded.

use common::variant::{VARIANT, Variant};
use gpui::{
    Context, Entity, EventEmitter, IntoElement, Render, SharedString, Window, div, prelude::*, px,
    rgb,
};

use ui::controls::progress;
use ui::popup;
use ui::update::{Status, Updater};

/// Sent to the shell, which shows the popup.
pub enum UpdatePopupEvent {
    Close,
    /// The user wants the update downloaded: the shell asks the system for the
    /// permission, then installs it.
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
        // Within the screen, all of it scrolls.
        let card = popup::card(VARIANT.name(), cx, |_, _, cx| {
            cx.emit(UpdatePopupEvent::Close)
        })
        .id("update-popup")
        .min_h_0()
        .overflow_y_scroll();
        let Some(update) = status.update().cloned() else {
            return card.child(muted("No update for now."));
        };
        let (about, notes_title) = match VARIANT {
            // A debug build sees only the fake update, of the release.
            Variant::Debug | Variant::Release => (
                format!("Version {} is available.", update.version),
                "What's New",
            ),
            Variant::Nightly => (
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
                            // Shrinks, for its text to wrap.
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(SharedString::from(item.clone())),
                            )
                    }))
            });
        let has_notes = update.notes.iter().any(|notes| !notes.items.is_empty());
        let later = popup::wide_button("Later", true).on_click(cx.listener(|popup, _, _, cx| {
            popup.updater.update(cx, Updater::skip);
            cx.emit(UpdatePopupEvent::Close);
        }));
        let actions = match &status {
            Status::Downloading { progress: done, .. } => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(muted(format!("Downloading… {:.0} %", done * 100.0)))
                .child(progress(Some(*done)).h(px(4.0)))
                .child(pair(
                    popup::wide_button("Stop", true).on_click(cx.listener(|popup, _, _, cx| {
                        popup.updater.update(cx, |updater, _| updater.stop());
                    })),
                    // The download goes on: the home tells when it is ready.
                    popup::wide_button("In Background", true)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(UpdatePopupEvent::Close))),
                )),
            Status::Installing { .. } => div().child(popup::wide_button("Installing…", false)),
            Status::Ready { .. } | Status::InstallFailed { .. } => pair(
                later,
                popup::wide_button("Install", true)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(UpdatePopupEvent::Install))),
            ),
            Status::Available(_)
            | Status::DownloadFailed { .. }
            | Status::Unknown
            | Status::Checking
            | Status::UpToDate
            | Status::CheckFailed(_) => pair(
                later,
                popup::wide_button("Download", true).on_click(cx.listener(|popup, _, _, cx| {
                    popup.updater.update(cx, Updater::download);
                })),
            ),
        };
        card.child(div().child(about))
            .when(has_notes, |card| {
                card.child(div().pt_2().text_base().child(notes_title))
                    .child(div().flex().flex_col().gap_3().children(notes))
            })
            .when_some(
                match &status {
                    Status::DownloadFailed { error, .. } | Status::InstallFailed { error, .. } => {
                        Some(error.clone())
                    }
                    _ => None,
                },
                |card, error| card.child(div().text_color(rgb(theme::DANGER)).child(error)),
            )
            .child(div().pt_2().child(actions))
    }
}

/// Two buttons side by side, sharing the width.
fn pair(left: impl IntoElement, right: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .gap_3()
        .child(div().flex_1().child(left))
        .child(div().flex_1().child(right))
}

fn muted(text: impl Into<SharedString>) -> gpui::Div {
    div().text_color(rgb(theme::MUTED)).child(text.into())
}
