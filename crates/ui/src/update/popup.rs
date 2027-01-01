//! The popup of an update: what changed, then the button that downloads it, or
//! installs it once downloaded.

use common::variant::{VARIANT, Variant};
use gpui::{
    Context, Entity, EventEmitter, IntoElement, Pixels, Render, SharedString, Window, canvas, div,
    prelude::*, px, rgb,
};
use i18n::tr;

use super::{Status, Updater};
use crate::controls::{Reachable as _, glyph, progress};
use crate::icons::icon;
use crate::motion::Presence;
use crate::popup;
use crate::scrollbar::Scrollbar;

/// Wide enough to read whole sentences, in a window that has the room.
const WIDTH: Pixels = px(600.0);

/// What is left on each side in a narrower one, such as a phone.
const MARGIN: Pixels = if cfg!(target_os = "android") {
    px(20.0)
} else {
    px(12.0)
};

/// The button to the end goes away this close to it, before it covers the others.
const NEAR_END: Pixels = px(24.0);

/// Sent to the shell, which shows the popup.
pub enum UpdatePopupEvent {
    Close,
    /// The user wants the update downloaded: the shell installs it, as its system
    /// lets it.
    Install,
}

pub struct UpdatePopup {
    updater: Entity<Updater>,
    scrollbar: Scrollbar,
    /// The button that goes to the end.
    to_end: Presence,
}

impl UpdatePopup {
    pub fn new(updater: Entity<Updater>, cx: &mut Context<Self>) -> Self {
        cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        Self {
            updater,
            scrollbar: Scrollbar::default(),
            to_end: Presence::new(false),
        }
    }

    /// To call when it is shown: it starts at the top, wherever it was left.
    pub fn opened(&mut self, cx: &mut Context<Self>) {
        self.scrollbar = Scrollbar::default();
        self.to_end.jump(false);
        cx.notify();
    }

    /// Holds `card`, which scrolls, with its bar and the button that goes to its end,
    /// for those who do not read it all.
    fn scrolling(
        &mut self,
        card: impl IntoElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let has_more = self.scrollbar.below() > NEAR_END;
        let to_end_shown = self.to_end.follow(has_more, window, cx);
        let scroll = self.scrollbar.handle().clone();
        // The card is laid out after this: what it holds may be known only then.
        let check = canvas(
            move |_, window, _| {
                let below = scroll.max_offset().y + scroll.offset().y;
                if (below > NEAR_END) != has_more {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        );
        let to_end = div()
            .id("to-end")
            .size(px(44.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(rgb(theme::BRAND))
            .shadow_lg()
            .opacity(to_end_shown)
            .child(glyph(icon!("arrow-down"), theme::ON_BRAND).size(px(26.0)))
            // On its way out, it lets through to what it was over.
            .when(has_more, |button| {
                button
                    .reachable()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::BRAND_STRONG)))
                    .active(|style| style.bg(rgb(theme::BRAND_STRONG)))
                    // A finger or the wheel still scrolls from it.
                    .block_mouse_except_scroll()
                    .on_click(cx.listener(|popup, _, _, cx| {
                        popup.scrollbar.handle().scroll_to_bottom();
                        cx.notify();
                    }))
            });
        div()
            .relative()
            .min_h_0()
            .flex()
            .flex_col()
            .child(card)
            .child(check.absolute().size_0())
            .child(self.scrollbar.bar(window, cx))
            .when(to_end_shown > 0.0, |popup| {
                popup.child(
                    div()
                        .absolute()
                        .bottom_3()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(to_end),
                )
            })
    }
}

impl EventEmitter<UpdatePopupEvent> for UpdatePopup {}

impl Render for UpdatePopup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.updater.read(cx).status().clone();
        let screen = window.viewport_size();
        // Within the screen, all of it scrolls.
        let card = popup::card(VARIANT.name(), cx, |_, _, cx| {
            cx.emit(UpdatePopupEvent::Close)
        })
        .id("update-popup")
        .w(WIDTH.min(screen.width - MARGIN * 2.0))
        // On a phone, long notes would take the whole screen.
        .when(cfg!(target_os = "android"), |card| {
            let most = if screen.height > screen.width {
                0.85
            } else {
                0.9
            };
            card.max_h(screen.height * most)
        })
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(self.scrollbar.handle());
        let Some(update) = status.update().cloned() else {
            return self.scrolling(card.child(muted(tr!("update-none"))), window, cx);
        };
        let (about, notes_title) = match VARIANT {
            // A debug build sees only the fake update, of the release.
            Variant::Debug | Variant::Release => (
                tr!("update-version", version = update.version.to_string()),
                tr!("update-notes"),
            ),
            Variant::Nightly => (
                tr!("update-nightly", version = update.version.to_string()),
                tr!("update-notes-nightly"),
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
        let later = popup::wide_button(tr!("update-later"), true).on_click(cx.listener(
            |popup, _, _, cx| {
                popup.updater.update(cx, Updater::skip);
                cx.emit(UpdatePopupEvent::Close);
            },
        ));
        let actions = match &status {
            Status::Downloading { progress: done, .. } => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(muted(tr!(
                    "update-downloading-popup",
                    percent = super::percent(*done)
                )))
                .child(progress(Some(*done)).h(px(4.0)))
                .child(pair(
                    popup::wide_button(tr!("stop"), true).on_click(cx.listener(
                        |popup, _, _, cx| {
                            popup.updater.update(cx, |updater, _| updater.stop());
                        },
                    )),
                    // The download goes on: the home tells when it is ready.
                    popup::wide_button(tr!("update-in-background"), true)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(UpdatePopupEvent::Close))),
                )),
            Status::Installing { .. } => {
                div().child(popup::wide_button(tr!("update-installing"), false))
            }
            Status::Ready { .. } | Status::InstallFailed { .. } => pair(
                later,
                popup::wide_button(tr!("update-install"), true)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(UpdatePopupEvent::Install))),
            ),
            Status::Available(_)
            | Status::DownloadFailed { .. }
            | Status::Unknown
            | Status::Checking
            | Status::UpToDate
            | Status::CheckFailed(_) => pair(
                later,
                popup::wide_button(tr!("update-download"), true).on_click(cx.listener(
                    |popup, _, _, cx| {
                        popup.updater.update(cx, Updater::download);
                    },
                )),
            ),
        };
        let card =
            card.child(div().child(about))
                .when(has_notes, |card| {
                    card.child(div().pt_2().text_base().child(notes_title))
                        .child(div().flex().flex_col().gap_3().children(notes))
                })
                .when_some(
                    match &status {
                        Status::DownloadFailed { error, .. }
                        | Status::InstallFailed { error, .. } => Some(error.clone()),
                        _ => None,
                    },
                    |card, error| card.child(div().text_color(rgb(theme::DANGER)).child(error)),
                )
                .child(div().pt_2().child(actions));
        self.scrolling(card, window, cx)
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
