//! The popup to change what is asked of OpenSubtitles: the title, the season,
//! the episode, the languages and the hash.

use common::language::Language;
use common::settings::Settings;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement as _, Pixels,
    Point, Render, Styled as _, Subscription, WeakEntity, Window, px,
};
use i18n::tr;

use super::{Request, RequestField, language_items, languages_name};
use crate::menu::Item;
use crate::options::{self, Form, row};
use crate::store::Store;
use crate::text_field::{FieldEvent, TextField};
use crate::track_sources::TrackSources;

/// That of the values.
const WIDTH: Pixels = px(200.0);

pub enum RequestFormEvent {
    /// The user is done with it: the shell closes it, then calls
    /// [`RequestForm::closed`].
    Close,
    /// The user left a field with Escape: the desktop closes the popup, Android
    /// only hides the keyboard.
    Typed,
    /// Opens a menu with its corner there, above the popup.
    Choose { items: Vec<Item>, at: Point<Pixels> },
}

/// Kept by the shell, and given the sources of the player each time it is
/// shown. What is typed is taken at once.
pub struct RequestForm {
    settings: Entity<Store<Settings>>,
    /// Those whose request is shown, or was the last time.
    sources: Option<WeakEntity<TrackSources>>,
    title: Entity<TextField>,
    season: Entity<TextField>,
    episode: Entity<TextField>,
    /// What was asked when it was shown: the search is made again on closing
    /// if it changed.
    shown_with: Option<(Request, Vec<Language>)>,
    _events: [Subscription; 4],
}

impl EventEmitter<RequestFormEvent> for RequestForm {}

impl RequestForm {
    pub fn new(settings: Entity<Store<Settings>>, cx: &mut Context<Self>) -> Self {
        // Enter and Tab go from one to the next.
        let episode = cx.new(|cx| TextField::new(|| tr!("request-episode"), cx));
        let season =
            cx.new(|cx| TextField::new(|| tr!("request-season"), cx).followed_by(episode.clone()));
        let title =
            cx.new(|cx| TextField::new(|| tr!("request-name"), cx).followed_by(season.clone()));
        let typed = |field: RequestField| {
            move |view: &mut Self,
                  entity: Entity<TextField>,
                  event: &FieldEvent,
                  cx: &mut Context<Self>| {
                view.typed(field, &entity, event, cx);
            }
        };
        let events = [
            cx.subscribe(&title, typed(RequestField::Title)),
            cx.subscribe(&season, typed(RequestField::Season)),
            cx.subscribe(&episode, typed(RequestField::Episode)),
            cx.observe(&settings, |_, _, cx| cx.notify()),
        ];
        Self {
            settings,
            sources: None,
            title,
            season,
            episode,
            shown_with: None,
            _events: events,
        }
    }

    /// Shows the request of `sources`, and lets the user type its title, with
    /// the soft keyboard where there is one.
    pub fn shown(
        &mut self,
        sources: &Entity<TrackSources>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = sources
            .read(cx)
            .online()
            .map(|online| online.request.clone())
        else {
            return;
        };
        for (field, typed) in self.fields() {
            let text = request.text(typed);
            field.update(cx, |field, cx| field.set_text(text.into(), cx));
        }
        self.title.update(cx, |field, cx| field.focus(window, cx));
        window.request_virtual_keyboard();
        self.shown_with = Some((request, self.languages(cx).to_vec()));
        self.sources = Some(sources.downgrade());
        cx.notify();
    }

    /// Searches again if the request changed while it was shown. The sources are kept:
    /// it still shows their request while it fades away.
    pub fn closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(shown_with), Some(sources)) = (self.shown_with.take(), self.sources()) else {
            return;
        };
        let request = (sources.read(cx).online()).map(|online| online.request.clone());
        let now = request.map(|request| (request, self.languages(cx).to_vec()));
        if now.is_some_and(|now| now != shown_with) {
            sources.update(cx, |sources, cx| sources.search(window, cx));
        }
    }

    /// Forgets the sources without searching: they are for another media now.
    pub fn forget(&mut self) {
        self.sources = None;
        self.shown_with = None;
    }

    /// A field has the keys: for the soft keyboard, and letters are not shortcuts.
    pub fn is_typing(&self, window: &Window, cx: &App) -> bool {
        (self.fields()).any(|(field, _)| field.read(cx).is_focused(window))
    }

    fn fields(&self) -> impl Iterator<Item = (&Entity<TextField>, RequestField)> {
        [
            (&self.title, RequestField::Title),
            (&self.season, RequestField::Season),
            (&self.episode, RequestField::Episode),
        ]
        .into_iter()
    }

    fn languages<'a>(&self, cx: &'a App) -> &'a [Language] {
        &self.settings.read(cx).data().subtitles.search_languages
    }

    fn sources(&self) -> Option<Entity<TrackSources>> {
        self.sources.as_ref()?.upgrade()
    }

    fn typed(
        &mut self,
        typed: RequestField,
        field: &Entity<TextField>,
        event: &FieldEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Changed => {
                let Some(sources) = self.sources() else {
                    return;
                };
                let text = field.read(cx).text().to_owned();
                sources.update(cx, |sources, cx| sources.set_request(typed, &text, cx));
                cx.notify();
            }
            // Only the last one confirms: the others go on to the next.
            FieldEvent::Confirmed => cx.emit(RequestFormEvent::Close),
            FieldEvent::Left => cx.emit(RequestFormEvent::Typed),
        }
    }

    fn toggle_search_by_hash(&mut self, cx: &mut Context<Self>) {
        if let Some(sources) = self.sources() {
            sources.update(cx, TrackSources::toggle_search_by_hash);
            cx.notify();
        }
    }
}

/// The values are typed in their own fields; the menu opens above the popup.
impl Form for RequestForm {
    type Typed = RequestField;

    fn type_value(&mut self, typed: RequestField, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((field, _)) = self.fields().find(|(_, field)| *field == typed) {
            field
                .clone()
                .update(cx, |field, cx| field.focus(window, cx));
        }
    }

    fn choose(&mut self, items: Vec<Item>, at: Point<Pixels>, cx: &mut Context<Self>) {
        cx.emit(RequestFormEvent::Choose { items, at });
    }
}

impl Render for RequestForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let by_hash = (self.sources())
            .and_then(|sources| Some(sources.read(cx).online()?.request.by_hash))
            .unwrap_or_default();
        let field = |name: String, id: &'static str, field: &Entity<TextField>| {
            row(name).child(options::field(id).w(WIDTH).child(field.clone()))
        };
        let chosen = self.languages(cx).to_vec();
        let name = languages_name(&chosen);
        let items = move |_: &App| language_items(&chosen);
        let languages = options::dropdown("request-languages", name, items, cx).w(WIDTH);
        let by_hash =
            options::switch_row(tr!("request-by-hash"), by_hash, true, cx, |view, _, cx| {
                view.toggle_search_by_hash(cx);
            });
        crate::popup::card(tr!("request-title"), cx, |_, _, cx| {
            cx.emit(RequestFormEvent::Close);
        })
        .child(field(tr!("request-name"), "request-title", &self.title))
        .child(field(tr!("request-season"), "request-season", &self.season))
        .child(field(
            tr!("request-episode"),
            "request-episode",
            &self.episode,
        ))
        .child(row(tr!("request-languages")).child(languages))
        .child(by_hash)
    }
}
