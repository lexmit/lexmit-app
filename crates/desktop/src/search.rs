use super::*;
use gpui_kit::component::input::InputState;

/// The editor keeps one live search input. Its text belongs to the active session.
pub(super) struct SearchField {
    checkout: Option<PathBuf>,
    locale: String,
    language: &'static str,
    state: Entity<InputState>,
    _events: Subscription,
}

impl Editor {
    pub(super) fn search_field(&self) -> Option<&Entity<InputState>> {
        self.search.as_ref().map(|field| &field.state)
    }

    pub(super) fn search_is_focused(&self, window: &Window, cx: &App) -> bool {
        self.search_field()
            .is_some_and(|state| state.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(super) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if let Some(state) = self.search_field() {
            state.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        }
    }

    pub(super) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if let Some(session) = self.sessions.get_mut(&self.locale) {
            session.set_query(String::new());
        }
        self.bind_fields(window, cx, true);
        if self.fields.is_empty() {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn sync_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session() else {
            self.search = None;
            return;
        };
        let query = session.query().to_owned();
        let language = self.language;
        if let Some(field) = &mut self.search
            && field.locale == self.locale
            && field.checkout == self.checkout
        {
            let state = &field.state;
            if state.read(cx).value().as_ref() != query {
                // set_value suppresses Change events and clears undo for the replaced query.
                state.update(cx, |input, cx| input.set_value(query, window, cx));
            }
            if field.language != language {
                state.update(cx, |input, cx| {
                    input.set_placeholder(text(language, "field.search"), window, cx)
                });
                field.language = language;
            }
            return;
        }

        let state = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(text(language, "field.search"))
                .default_value(query)
        });
        let events = cx.subscribe_in(&state, window, |view, state, event, window, cx| {
            if view.busy.is_some()
                || view
                    .search_field()
                    .is_none_or(|current| current.entity_id() != state.entity_id())
            {
                return;
            }
            if matches!(
                event,
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false
                }
            ) {
                if let Some(field) = view.fields.first() {
                    field.state.read(cx).focus_handle(cx).focus(window, cx);
                } else {
                    // Nothing is open, so Enter opens the first match.
                    view.open_first_row(window, cx);
                }
                return;
            }
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let value = state.read(cx).value().to_string();
            if let Some(session) = view.sessions.get_mut(&view.locale) {
                let previous = session.current_index();
                let changed = session.set_query(value);
                if changed && previous != session.current_index() {
                    // Keep typing in the search field while updating the selected translation.
                    view.bind_fields(window, cx, false);
                } else if changed {
                    view.reveal_selection();
                    cx.notify();
                }
            }
        });
        self.search = Some(SearchField {
            checkout: self.checkout.clone(),
            locale: self.locale.clone(),
            language,
            state,
            _events: events,
        });
    }
}
