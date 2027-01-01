//! What a key just changed, written for a moment in the corner of the video.

use std::time::Duration;

use gpui::{
    App, Context, Div, ParentElement as _, Pixels, SharedString, Styled as _, Task, Window, div,
    px, rgb, rgba,
};
use i18n::tr;
use ui::controls::{glyph, key_cap};
use ui::icons::icon;
use ui::menu::Shortcut;
use ui::motion::Presence;
use ui::speed::speed_name;

use crate::view::PlayerView;

/// How long it stays after the last change.
const STAYS: Duration = Duration::from_millis(1200);

/// What changed, as it is now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    Muted,
    /// Heard again, this loud: 1 is the normal volume.
    Unmuted(f32),
    Speed(f64),
    UiHidden,
    UiShown,
}

impl Change {
    fn icon(self) -> &'static [u8] {
        match self {
            Self::Muted => icon!("volume-none"),
            Self::Unmuted(_) => icon!("volume-high"),
            Self::Speed(_) => icon!("speed"),
            Self::UiHidden | Self::UiShown => icon!("window"),
        }
    }

    fn text(self) -> SharedString {
        match self {
            Self::Muted => tr!("notice-muted").into(),
            Self::Unmuted(volume) => {
                let percent = format!("{:.0}", volume * 100.0);
                tr!("notice-volume", percent = percent).into()
            }
            Self::Speed(speed) => speed_name(speed),
            Self::UiHidden => tr!("notice-ui-hidden").into(),
            Self::UiShown => tr!("notice-ui-shown").into(),
        }
    }
}

/// Shows the last change, which takes the place of the one before.
pub struct Notice {
    /// With the key that made it. Still drawn while it fades away.
    change: Option<(Change, Shortcut)>,
    /// Hides it. `None` once it is over.
    timer: Option<Task<()>>,
    presence: Presence,
}

impl Default for Notice {
    fn default() -> Self {
        Self {
            change: None,
            timer: None,
            presence: Presence::new(false),
        }
    }
}

impl Notice {
    /// Shows what `key` did for a moment, then has the view hide it.
    pub fn show(&mut self, change: Change, key: Shortcut, cx: &mut Context<PlayerView>) {
        self.change = Some((change, key));
        self.timer = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(STAYS).await;
            let _ = view.update(cx, PlayerView::hide_notice);
        }));
        cx.notify();
    }

    pub fn hide(&mut self) {
        self.timer = None;
    }

    /// To be called for each picture of the window. `top` is the space above it.
    pub fn overlay(&mut self, top: Pixels, window: &Window, cx: &App) -> Option<Div> {
        let shown = self.presence.follow(self.timer.is_some(), window, cx);
        if shown <= 0.0 && self.timer.is_none() {
            self.change = None;
        }
        let (change, key) = self.change?;
        let key = key.label(cx.platform_info().is_mac());
        Some(
            div()
                .absolute()
                .top(top)
                .right_4()
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(8.0))
                .bg(rgba(theme::PANEL))
                .text_color(rgb(theme::NOTICE))
                .opacity(shown)
                .child(glyph(change.icon(), theme::NOTICE))
                .child(change.text())
                .child(key_cap(key)),
        )
    }
}
