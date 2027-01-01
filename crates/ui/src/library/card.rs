//! A folder or a media as a card: its picture, how far it was played, its place in
//! the selection, and its name. Common to the library of the desktop and that of
//! Android, which each say what a click does.

use std::sync::Arc;

use engine::MediaKind;
use gpui::{
    App, Div, Img, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Pixels,
    RenderImage, RenderOnce, SharedString, Styled as _, StyledImage as _, Window, div, img,
    prelude::FluentBuilder as _, px, rgb,
};

use super::listing::Kind;
use crate::controls::{self, glyph};
use crate::icons::icon;

/// Height of the name under the picture.
pub const NAME_HEIGHT: Pixels = px(32.0);

/// How an entry shows that the user chose it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selected {
    No,
    /// Alone, for the commands of a menu: without a place.
    #[cfg_attr(
        not(target_os = "android"),
        allow(dead_code, reason = "only on android yet")
    )]
    Alone,
    /// Its place in the selection, from 1.
    At(usize),
}

impl From<Option<usize>> for Selected {
    fn from(number: Option<usize>) -> Self {
        number.map_or(Self::No, Self::At)
    }
}

/// As wide as its parent, which says what a click does.
#[derive(IntoElement)]
pub struct Card {
    kind: Kind,
    name: SharedString,
    image: Option<Arc<RenderImage>>,
    picture_height: Pixels,
    /// How far it was played, from 0 to 1.
    done: Option<f32>,
    selected: Selected,
    /// The group whose hover lightens the picture.
    hover_group: Option<SharedString>,
    /// The keyboard is on it.
    outlined: bool,
}

impl Card {
    /// `width` is that of its parent.
    pub fn new(kind: Kind, name: SharedString, width: Pixels) -> Self {
        Self {
            kind,
            name,
            image: None,
            picture_height: picture_height(width),
            done: None,
            selected: Selected::No,
            hover_group: None,
            outlined: false,
        }
    }

    pub fn image(mut self, image: Option<Arc<RenderImage>>) -> Self {
        self.image = image;
        self
    }

    pub fn done(mut self, done: Option<f32>) -> Self {
        self.done = done;
        self
    }

    pub fn selected(mut self, selected: Selected) -> Self {
        self.selected = selected;
        self
    }

    pub fn outlined(mut self, outlined: bool) -> Self {
        self.outlined = outlined;
        self
    }

    pub fn hover_group(mut self, group: impl Into<SharedString>) -> Self {
        self.hover_group = Some(group.into());
        self
    }
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let picture = match self.image {
            Some(image) => picture(image, self.kind)
                .rounded(px(8.0))
                .into_any_element(),
            None => glyph(kind_icon(self.kind), theme::MUTED)
                .size(px(40.0))
                .into_any_element(),
        };
        div()
            .w_full()
            .child(
                div()
                    // Under the id of the entry: keeps the fade of its hover.
                    .id("picture")
                    .relative()
                    .w_full()
                    .h(self.picture_height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.0))
                    .bg(rgb(theme::SURFACE_200))
                    .when_some(self.hover_group, |area, group| {
                        area.group_hover(group, |style| style.bg(rgb(theme::SURFACE_300)))
                    })
                    .child(picture)
                    .when_some(self.done, |area, done| {
                        let bar = controls::progress(Some(done)).h(px(3.0));
                        area.child(bar.absolute().bottom_0().left_0())
                    })
                    .when(self.selected != Selected::No, |area| {
                        area.child(selection_mark(self.selected).rounded(px(8.0)))
                    })
                    .when(self.outlined, |area| {
                        let outline = div().absolute().inset_0().rounded(px(8.0)).border_2();
                        area.child(outline.border_color(rgb(theme::BRAND)))
                    }),
            )
            .child(
                div()
                    .w_full()
                    .h(NAME_HEIGHT)
                    .line_height(NAME_HEIGHT)
                    .truncate()
                    .child(self.name),
            )
    }
}

/// The `image` of an entry of that `kind`, over its whole frame, which is in 16:9; a cover,
/// or a video taller than wide, is whole in the middle of it instead, as little of it
/// would be seen otherwise.
pub fn picture(image: Arc<RenderImage>, kind: Kind) -> Img {
    let shape = image.size(0);
    let fit = match kind {
        Kind::Media(MediaKind::Audio) => ObjectFit::Contain,
        Kind::Media(MediaKind::Video) if shape.height > shape.width => ObjectFit::Contain,
        Kind::Media(MediaKind::Video) | Kind::Folder | Kind::Device => ObjectFit::Cover,
    };
    img(image).size_full().object_fit(fit)
}

/// Of a card `width` wide, as a video is.
pub fn picture_height(width: Pixels) -> Pixels {
    width * (9.0 / 16.0)
}

/// Over a picture: its border, and its place in the selection if it has one.
pub fn selection_mark(selected: Selected) -> Div {
    let mark = div()
        .absolute()
        .inset_0()
        .p_2()
        .flex()
        .items_start()
        .border_2()
        .border_color(rgb(theme::BRAND));
    match selected {
        Selected::At(number) => mark.child(badge(number)),
        Selected::No | Selected::Alone => mark,
    }
}

/// The place of an entry in the selection.
pub fn badge(number: usize) -> Div {
    div()
        .flex_none()
        .min_w(px(20.0))
        .h(px(20.0))
        .px_1()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(rgb(theme::BRAND))
        .text_color(rgb(theme::ON_BRAND))
        .text_xs()
        .child(number.to_string())
}

pub fn kind_icon(kind: Kind) -> &'static [u8] {
    match kind {
        Kind::Folder => icon!("folder"),
        Kind::Media(MediaKind::Video) => icon!("video"),
        Kind::Media(MediaKind::Audio) => icon!("music"),
        Kind::Device => icon!("streaming"),
    }
}
