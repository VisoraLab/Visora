//! The queue: in full screen, over the bottom of the video, pulled up by a finger
//! sliding up the middle, pushed back down by a finger sliding down anywhere; upright,
//! under the box of the video and its title, which scroll with it. Each media is a card, its
//! picture above its name: in a row in landscape, as wide as the window in portrait.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use engine::MediaKind;
use gpui::{
    AnyElement, Context, Div, Hsla, Pixels, ScrollHandle, SharedString, Stateful, Window, div,
    linear_color_stop, linear_gradient, point, prelude::*, px, relative, rgb, rgba,
};
use i18n::tr;
use ui::command::Command;
use ui::controls::glyph;
use ui::icons::icon;
use ui::library::{self, Address, listing::Kind};
use ui::menu::Item;

use super::{PlayerEvent, PlayerView, long_press_area, push_area, touch_area};

/// The width of a card, and of its picture.
const CARD_WIDTH: Pixels = px(224.0);
/// Between two cards.
const CARD_GAP: Pixels = px(12.0);

/// How far down a finger must push the queue to close it, in fraction of its height.
pub const CLOSE_AT: f32 = 0.3;
/// How far the queue rises before the buttons of the controls are gone, in fraction of
/// its way: they are back only as it ends going down.
pub const BUTTONS_GONE: f32 = 0.3;
/// How dark the shade is at the top of the screen, under the title; in the middle,
/// where the video is still to be seen; and at the bottom, under the names of the
/// cards.
const SHADE_TOP: u8 = 0xC0;
const SHADE_MIDDLE: u8 = 0x80;
const SHADE_BOTTOM: u8 = 0xE6;

/// On each side of a card, in portrait, where it is as wide as the window lets it.
const SIDE_MARGIN: Pixels = px(16.0);

/// The height of the sheet once open, in a window of `viewport`. In landscape: a
/// picture in 16:9, two lines of name and the margins. In portrait, a list over most
/// of the screen.
pub fn height(viewport: gpui::Size<Pixels>) -> Pixels {
    match viewport.width > viewport.height {
        true => (CARD_WIDTH * 9.0 / 16.0 + px(84.0)).min(viewport.height * 0.8),
        false => viewport.height * 0.6,
    }
}

/// Darkens the video under the sheet as much as it is open, `shown` from 0 to 1, and
/// takes its touches: a tap closes the queue, a finger sliding down pushes it down.
pub fn shade(shown: f32, finger: Rc<Cell<bool>>, cx: &mut Context<PlayerView>) -> Div {
    let entity = cx.entity();
    div()
        .absolute()
        .inset_0()
        // Darker at the top and the bottom, where the title and the cards are read.
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .opacity(shown)
                .child(div().w_full().h(relative(0.5)).bg(linear_gradient(
                    180.0,
                    linear_color_stop(dark(SHADE_TOP), 0.0),
                    linear_color_stop(dark(SHADE_MIDDLE), 1.0),
                )))
                .child(div().w_full().h(relative(0.5)).bg(linear_gradient(
                    180.0,
                    linear_color_stop(dark(SHADE_MIDDLE), 0.0),
                    linear_color_stop(dark(SHADE_BOTTOM), 1.0),
                ))),
        )
        .child(
            touch_area(finger, move |event, _, window, cx| {
                entity.update(cx, |view, cx| view.queue_dragged(event, window, cx));
            })
            .absolute()
            .inset_0(),
        )
}

/// The queue, risen by `shown`, from 0 to 1: sideways, cards right over the video;
/// upright, a list on a sheet. A finger sliding down on it pushes it down; along it,
/// it scrolls it.
pub fn sheet(
    view: &PlayerView,
    shown: f32,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let safe = window.insets().safe_area;
    let viewport = window.viewport_size();
    let height = height(viewport);
    let landscape = viewport.width > viewport.height;
    let entity = cx.entity().downgrade();
    let list = list(view, landscape, None, window, cx);
    div()
        .id("queue")
        .occlude()
        .absolute()
        .left_0()
        .bottom(-height * (1.0 - shown))
        .w_full()
        .h(height)
        .flex()
        .flex_col()
        .pb(safe.bottom)
        .pt_4()
        // Sideways, right over the video; upright, a list on a sheet.
        .when(!landscape, |sheet| {
            sheet.rounded_t(px(16.0)).bg(rgb(theme::SURFACE_200))
        })
        .text_color(rgb(theme::INK))
        // Before the cards, which would scroll.
        .child(
            push_area(move |event, inside, window, cx| {
                (entity.update(cx, |view, cx| view.queue_pushed(event, inside, window, cx)))
                    .unwrap_or(false)
            })
            .absolute()
            .inset_0(),
        )
        .child(list)
}

/// The media of the queue, the one that plays marked: a row of cards in `landscape`,
/// one under the other otherwise, after the `header`, which scrolls with them.
pub fn list(
    view: &PlayerView,
    landscape: bool,
    header: Option<AnyElement>,
    window: &Window,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let safe = window.insets().safe_area;
    let queue = &view.state.read(cx).data().queue;
    let current = queue.current_index();
    let entries: Vec<Address> = (queue.entries().iter())
        .map(|entry| entry.media.clone())
        .collect();
    let upright_width = window.viewport_size().width - SIDE_MARGIN * 2.0;
    let items: Vec<Stateful<Div>> = (entries.into_iter().enumerate())
        .map(|(index, media)| {
            let playing = current == Some(index);
            match landscape {
                true => card(view, index, media, playing, CARD_WIDTH, cx),
                false => card(view, index, media, playing, upright_width, cx).mx(SIDE_MARGIN),
            }
        })
        .collect();
    div()
        .id("queue-list")
        .flex_1()
        .min_h_0()
        .track_scroll(&view.queue_scroll)
        .flex()
        .map(|list| match landscape {
            true => list
                .overflow_x_scroll()
                .gap(CARD_GAP)
                .pl(safe.left + px(16.0))
                .pr(safe.right + px(16.0)),
            false => list.overflow_y_scroll().flex_col().gap_4(),
        })
        .children(header)
        .children(items)
}

/// Scrolls the queue under the title of the video, its header, for the card of the media
/// at `index` to be at the top. The first one stays under the title, already in sight.
pub fn scroll_under_title(scroll: &ScrollHandle, index: usize) {
    let item = match index {
        0 => 0,
        _ => index + 1, // after the title
    };
    scroll.scroll_to_top_of_item(item);
}

/// Scrolls the queue to the media at `index`: sideways, its card first on the left;
/// upright, its card in sight. Also before the queue was ever drawn: the cards all have
/// the same width, and GPUI keeps the offset within the list.
pub fn scroll_to(scroll: &ScrollHandle, index: usize, sideways: bool) {
    match sideways {
        true => scroll.set_offset(point(-(CARD_WIDTH + CARD_GAP) * index as f32, px(0.0))),
        false => scroll.scroll_to_item(index),
    }
}

/// A media of the queue: its picture, `width` wide, the one that plays framed, and its
/// name under it. A finger held on it shows what can be done to it.
fn card(
    view: &PlayerView,
    index: usize,
    media: Address,
    playing: bool,
    width: Pixels,
    cx: &mut Context<PlayerView>,
) -> Stateful<Div> {
    let name = SharedString::from(media.name());
    let picture = picture(view, &media, px(32.0));
    let player = cx.entity().downgrade();
    let held = media.clone();
    div()
        .id(("queue-card", index))
        .relative()
        .flex_none()
        .w(width)
        .flex()
        .flex_col()
        .gap_2()
        // Its picture covers any background.
        .active(|style| style.opacity(0.7))
        .on_click(play(media, cx))
        .child(
            div()
                .w_full()
                .h(width * 9.0 / 16.0)
                .rounded(px(8.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(theme::SURFACE_300))
                .when(playing, |frame| {
                    frame.border_2().border_color(rgb(theme::BRAND))
                })
                .child(picture),
        )
        .child(
            div()
                .text_sm()
                .line_clamp(2)
                .text_color(rgb(match playing {
                    true => theme::BRAND,
                    false => theme::INK,
                }))
                .child(name),
        )
        // Over the whole card, last.
        .child(
            long_press_area(move |window, cx| {
                let at = window.mouse_position();
                let remove = Item::new(tr!("remove-from-queue"), Command::Dequeue(held.clone()));
                // What plays cannot be removed.
                let remove = remove.icon(icon!("remove")).enabled(!playing);
                let _ = player.update(cx, |view, cx| {
                    let clear = Item::new(tr!("clear-queue"), Command::ClearQueue)
                        .icon(icon!("close"))
                        .enabled(view.state.read(cx).data().queue.has_others());
                    let items = vec![remove, clear];
                    cx.emit(PlayerEvent::Menu { items, at });
                });
            })
            .absolute()
            .inset_0(),
        )
}

/// The picture of `media`, as in the library, or the glyph of a video,
/// `glyph_size` big, while it has none.
fn picture(view: &PlayerView, media: &Address, glyph_size: Pixels) -> AnyElement {
    match view.queue_thumbnails.get(media).and_then(Option::as_ref) {
        Some(image) => {
            let kind = MediaKind::of(Path::new(&*media.name())).unwrap_or(MediaKind::Video);
            library::card::picture(image.clone(), Kind::Media(kind)).into_any_element()
        }
        None => glyph(icon!("video"), theme::MUTED)
            .size(glyph_size)
            .into_any_element(),
    }
}

/// The color of the scrim, `alpha` opaque.
fn dark(alpha: u8) -> Hsla {
    rgba(theme::SCRIM & !0xff | u32::from(alpha)).into()
}

/// Plays `media`, and closes the queue.
fn play(
    media: Address,
    cx: &mut Context<PlayerView>,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |view, _, _, cx| {
        view.hide_queue(cx);
        cx.emit(PlayerEvent::Play(media.clone()));
    })
}
