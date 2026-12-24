//! The popup to sign in to OpenSubtitles, or out.

use gpui::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, div, prelude::FluentBuilder as _, px, rgb,
};
use opensubtitles::Rights;

use super::account::{self, SignedIn};
use crate::controls::button;
use crate::icons::icon;
use crate::options;
use crate::state::State;
use crate::store::{self, Store};
use crate::text_field::{FieldEvent, TextField};

/// Where the user finds their username, which the API asks for rather than
/// the email that the site also takes.
const PROFILE: &str = "https://www.opensubtitles.com/users/profile";
/// Where a new account is made.
const SIGN_UP: &str = "https://www.opensubtitles.com/users/sign_up";

pub enum SignInEvent {
    /// The user is done with it.
    Close,
}

/// What the popup tells, besides who is signed in.
#[derive(Debug, Clone, Default)]
enum News {
    #[default]
    Nothing,
    SigningIn,
    Failed(SharedString),
    SignedIn(SignedIn),
}

/// Kept while the application runs, so that closing the popup does not stop
/// a sign in.
pub struct SignIn {
    state: Entity<Store<State>>,
    username: Entity<TextField>,
    password: Entity<TextField>,
    news: News,
    /// How many files the account may still download today, once asked.
    remaining: Option<u32>,
    signing_in: Option<Task<()>>,
    asking: Option<Task<()>>,
    _events: [Subscription; 3],
}

impl EventEmitter<SignInEvent> for SignIn {}

impl SignIn {
    pub fn new(state: Entity<Store<State>>, cx: &mut Context<Self>) -> Self {
        let username = cx.new(|cx| TextField::new("Username, not the email", cx));
        let password = cx.new(|cx| TextField::new("Password", cx).hidden());
        let events = [
            cx.subscribe(&username, Self::typed),
            cx.subscribe(&password, Self::typed),
            cx.observe(&state, |_, _, cx| cx.notify()),
        ];
        Self {
            state,
            username,
            password,
            news: News::Nothing,
            remaining: None,
            signing_in: None,
            asking: None,
            _events: events,
        }
    }

    /// Called as it is shown: lets the user type, with the soft keyboard where
    /// there is one, or asks how many files are left today.
    pub fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.user(cx) {
            None => {
                self.username
                    .update(cx, |field, cx| field.focus(window, cx));
                window.request_virtual_keyboard();
            }
            Some(_) => self.ask_remaining(cx),
        }
    }

    fn user(&self, cx: &gpui::App) -> Option<String> {
        self.state.read(cx).data().opensubtitles_user.clone()
    }

    fn typed(&mut self, _: Entity<TextField>, event: &FieldEvent, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Changed => {}
            FieldEvent::Confirmed => self.sign_in(cx),
            FieldEvent::Cancelled => cx.emit(SignInEvent::Close),
        }
    }

    fn sign_in(&mut self, cx: &mut Context<Self>) {
        let username = self.username.read(cx).text().trim().to_owned();
        let password = self.password.read(cx).text().to_owned();
        if username.is_empty() || password.is_empty() {
            self.news = News::Failed("Type your username and your password".into());
            cx.notify();
            return;
        }
        if username.contains('@') {
            self.news = News::Failed(
                "Type your username: OpenSubtitles does not take the email here".into(),
            );
            cx.notify();
            return;
        }
        self.news = News::SigningIn;
        let signed = cx.background_spawn(async move {
            let signed = account::sign_in(&username, &password);
            let remaining = signed.is_ok().then(account::remaining);
            (username, signed, remaining)
        });
        self.signing_in = Some(cx.spawn(async move |view, cx| {
            let (username, signed, remaining) = signed.await;
            let _ = view.update(cx, |view, cx| {
                view.news = match signed {
                    Ok(signed) => {
                        store::update(&view.state, cx, |state| {
                            state.opensubtitles_user = Some(username);
                        });
                        view.password.update(cx, TextField::clear);
                        view.remaining = remaining.and_then(Result::ok).flatten();
                        News::SignedIn(signed)
                    }
                    Err(e) => News::Failed(e),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Forgets the account, and its password in the keychain.
    fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.signing_in = None;
        self.asking = None;
        self.news = News::Nothing;
        self.remaining = None;
        store::update(&self.state, cx, |state| state.opensubtitles_user = None);
        cx.background_spawn(async { account::sign_out() }).detach();
        cx.notify();
    }

    fn ask_remaining(&mut self, cx: &mut Context<Self>) {
        let remaining = cx.background_spawn(async { account::remaining() });
        self.asking = Some(cx.spawn(async move |view, cx| {
            let remaining = remaining.await;
            let _ = view.update(cx, |view, cx| {
                match remaining {
                    Ok(remaining) => view.remaining = remaining.or(view.remaining),
                    Err(e) => view.news = News::Failed(e),
                }
                cx.notify();
            });
        }));
    }

    /// The fields and the button.
    fn signed_out(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let note = match &self.news {
            News::Failed(e) => Some(div().text_color(rgb(theme::DANGER)).child(e.clone())),
            _ => None,
        };
        let sign_in = match self.news {
            News::SigningIn => wide_button("Signing In…", false),
            _ => wide_button("Sign In", true)
                .on_click(cx.listener(|view, _, _, cx| view.sign_in(cx))),
        };
        let profile = div()
            .id("opensubtitles-profile")
            .text_color(rgb(theme::MUTED))
            .cursor_pointer()
            .hover(|style| style.text_color(rgb(theme::INK)))
            .on_click(|_, _, cx| cx.open_url(PROFILE))
            .child("Find Your Username on OpenSubtitles.com");
        let sign_up = div()
            .id("opensubtitles-sign-up")
            .text_color(rgb(theme::MUTED))
            .cursor_pointer()
            .hover(|style| style.text_color(rgb(theme::INK)))
            .on_click(|_, _, cx| cx.open_url(SIGN_UP))
            .child("Create an Account on OpenSubtitles.com");
        vec![
            muted(account::LIMITS).into_any_element(),
            options::field("opensubtitles-username")
                .w_full()
                .child(self.username.clone())
                .into_any_element(),
            options::field("opensubtitles-password")
                .w_full()
                .child(self.password.clone())
                .into_any_element(),
        ]
        .into_iter()
        .chain(note.map(IntoElement::into_any_element))
        .chain([
            sign_in.into_any_element(),
            profile.into_any_element(),
            sign_up.into_any_element(),
        ])
        .collect()
    }

    /// Who, how many files are left, and the button to sign out.
    fn signed_in(&self, user: String, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let rights = match &self.news {
            News::SignedIn(SignedIn { rights, .. }) => Some(*rights),
            _ => None,
        };
        let warning = match &self.news {
            News::SignedIn(SignedIn { kept: false, .. }) => {
                Some("The keychain of the system cannot keep the password: sign in again next time")
            }
            _ => None,
        };
        let failure = match &self.news {
            News::Failed(e) => Some(e.clone()),
            _ => None,
        };
        let sign_out =
            wide_button("Sign Out", true).on_click(cx.listener(|view, _, _, cx| view.sign_out(cx)));
        vec![
            div()
                .child("Signed in as ")
                .child(div().text_color(rgb(theme::BRAND_STRONG)).child(user))
                .flex()
                .into_any_element(),
            muted(quota(self.remaining, rights)).into_any_element(),
        ]
        .into_iter()
        .chain(warning.map(|warning| muted(warning).into_any_element()))
        .chain(failure.map(|e| {
            div()
                .text_color(rgb(theme::DANGER))
                .child(e)
                .into_any_element()
        }))
        .chain([sign_out.into_any_element()])
        .collect()
    }
}

impl Render for SignIn {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.user(cx) {
            Some(user) => self.signed_in(user, cx),
            None => self.signed_out(cx),
        };
        let close = button("sign-in-close", icon!("close"), cx, |_, _, cx| {
            cx.emit(SignInEvent::Close);
        });
        div()
            .w(px(360.0))
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .rounded(px(12.0))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::SURFACE_200))
            .text_color(rgb(theme::INK))
            .text_sm()
            .occlude()
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_lg().child("OpenSubtitles Account"))
                    .child(close),
            )
            .children(content)
    }
}

/// How many files are left today, and how many a day.
fn quota(remaining: Option<u32>, rights: Option<Rights>) -> String {
    let per_day = rights.and_then(|rights| rights.downloads);
    let vip = rights.is_some_and(|rights| rights.vip);
    let mut text = match (remaining, per_day) {
        (Some(left), Some(all)) => format!("{left} of {all} downloads left today"),
        (Some(left), None) => format!("{left} downloads left today"),
        (None, Some(all)) => format!("{all} downloads a day"),
        (None, None) => "Downloads count on this account".to_owned(),
    };
    if vip {
        text.push_str(", VIP account");
    }
    text
}

fn muted(text: impl Into<SharedString>) -> gpui::Div {
    div().text_color(rgb(theme::MUTED)).child(text.into())
}

fn wide_button(name: &'static str, enabled: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(name)
        .h(px(32.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .bg(rgb(theme::BRAND))
        .text_color(rgb(theme::ON_BRAND))
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::BRAND_STRONG)))
        })
        .when(!enabled, |button| button.opacity(0.6))
        .child(name)
}
