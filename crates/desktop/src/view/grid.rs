use super::*;
use gpui_kit::component::{input::Input, scroll::ScrollableElement};

const ROW: f32 = 52.;
/// The line a closed row's English and translation sit on, shared with the state mark.
const READING_LINE: f32 = 22.;
/// Align the two baselines with the medium textarea’s internal text padding.
/// The focus rule sits below the text, outside its padding.
const FIELD_INSET_X: f32 = 10.;
const FIELD_INSET_Y: f32 = 8.;

/// One line of text being translated, in the reading face.
fn reading_line() -> Div {
    one_line()
        .font_family(READING)
        .text_size(px(15.))
        .line_height(px(READING_LINE))
        .text_color(rgb(INK))
}

/// A passage of text being translated, at the size it is read and written in.
fn reading_block() -> Div {
    div()
        .font_family(READING)
        .text_size(px(18.))
        .line_height(px(28.))
        .text_color(rgb(INK))
}

/// Identify the open entry and show keys in search results, where they can be
/// the only match. A narrow mixed list has its state on the same line.
fn meta_line(key: &str, number: &str, state: Option<Div>) -> Div {
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap_3()
        .children(state)
        .child(
            mono()
                .flex_1()
                .text_size(px(12.))
                .child(format!("{key}  ·  {number}")),
        )
}

/// The current English, with words removed since acceptance struck through and words
/// added since then in the review color.
fn changed_english(old: &str, new: &str) -> StyledText {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for (change, words) in word_diff(old, new) {
        if !text.is_empty() {
            text.push(' ');
        }
        let start = text.len();
        text.push_str(&words.join(" "));
        let style = match change {
            Change::Same => continue,
            Change::Removed => HighlightStyle {
                color: Some(rgb(SUBTLE).into()),
                strikethrough: Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(rgb(SUBTLE).into()),
                }),
                ..Default::default()
            },
            Change::Added => HighlightStyle {
                color: Some(rgb(REVIEW).into()),
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(rgb(REVIEW).into()),
                    wavy: false,
                }),
                ..Default::default()
            },
        };
        highlights.push((start..text.len(), style));
    }
    StyledText::new(text).with_highlights(highlights)
}

/// A button label with its shortcut beside it, quieter than the action itself.
const SAVE_KEYS: &str = if cfg!(target_os = "macos") {
    "⌘↩"
} else {
    "Ctrl+Enter"
};
const SKIP_KEYS: &str = if cfg!(target_os = "macos") {
    "⌥↓"
} else {
    "Alt+↓"
};

fn shortcut_label(action: String, keys: &'static str, primary: bool) -> Div {
    div().flex().items_center().gap_2().child(action).child(
        div()
            .text_size(px(12.))
            .font_weight(FontWeight::NORMAL)
            .opacity(if primary { 0.7 } else { 0.75 })
            .child(keys),
    )
}

/// In a mixed list only entries needing attention get a mark. An empty slot
/// keeps the columns and the text labels aligned for accepted translations.
fn state_mark(item: Item<'_>) -> Div {
    div()
        .w(px(12.))
        .flex_shrink_0()
        .flex()
        .justify_center()
        .when(!matches!(item, Item::Accepted(_)), |slot| {
            slot.child(status_dot(matches!(item, Item::Review(_))))
        })
}

fn state_chip(item: Item<'_>, text: String, column: bool) -> Div {
    let color = if matches!(item, Item::Review(_)) {
        REVIEW
    } else {
        SUBTLE
    };
    div()
        .when(column, |chip| chip.w(px(STATE)).h(px(READING_LINE)))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_2()
        .text_size(px(12.))
        .text_color(rgb(color))
        .child(state_mark(item))
        .child(one_line().child(text))
}

impl Editor {
    /// Keep the virtual list's row layout in step with the session.
    pub(super) fn sync_grid(&mut self, window: &Window) {
        let Some(session) = self.sessions.get(&self.locale) else {
            if self.grid.item_count() != 0 {
                self.grid.reset(0);
            }
            self.grid_rows = None;
            self.grid_open = None;
            return;
        };
        let count = session.visible_indices().len();
        let open = session.current_visible_index();
        let rows = (
            self.checkout.clone(),
            self.locale.clone(),
            session.rows_revision(),
        );
        if self.grid_rows.as_ref() != Some(&rows) || self.grid.item_count() != count {
            self.grid.reset_with_uniform_height(count, px(ROW));
            // Anchor by index before the first layout. Distant rows have only height
            // estimates, so a pixel offset can land many screens from the selection.
            if let Some(row) = open {
                self.grid.scroll_to(ListOffset {
                    item_ix: row,
                    offset_in_item: px(0.),
                });
            }
            self.grid_rows = Some(rows);
            self.grid_open = None;
            self.grid_reveal = Some(REVEAL_FRAMES);
        } else {
            // Settle against the last layout before the open row is marked for measuring.
            if let (Some(frames), Some(row)) = (self.grid_reveal, open) {
                self.grid_reveal = self.reveal_step(row, frames);
            }
            // The open row changes height with its validation text, so measure it every frame.
            for row in [self.grid_open, open].into_iter().flatten() {
                if row < count {
                    self.grid.remeasure_items(row..row + 1);
                }
            }
        }
        if open.is_none() {
            self.grid_reveal = None;
        }
        self.grid_open = open;
        if self.grid_reveal.is_some() {
            window.request_animation_frame();
        }
    }

    /// Wait for the open row to be measured, then stop adjusting so the user can scroll.
    fn reveal_step(&self, row: usize, frames: u8) -> Option<u8> {
        let viewport = self.grid.viewport_bounds();
        let laid_out_open = self.grid_open == Some(row) && viewport.size.height > px(0.);
        match self.grid.bounds_for_item(row).filter(|_| laid_out_open) {
            Some(item) => {
                let above = viewport.top() - item.top();
                let below = item.bottom() - viewport.bottom();
                if above > px(0.) {
                    self.grid.scroll_by(-above);
                } else if below > px(0.) {
                    // A row taller than the list shows its top: the key and the English.
                    self.grid.scroll_by(below.min(item.top() - viewport.top()));
                }
                None
            }
            // Not laid out open yet, or scrolled out of the rendered range: aim by the
            // estimate and judge again next frame.
            None => {
                if viewport.size.height > px(0.) {
                    self.grid.scroll_to_reveal_item(row);
                }
                frames.checked_sub(1).filter(|left| *left > 0)
            }
        }
    }

    fn set_filter(&mut self, filter: Filter, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if let Some(session) = self.sessions.get_mut(&self.locale)
            && session.set_filter(filter)
        {
            self.error = None;
            self.notice = None;
            // A filter is chosen with the mouse; typing should go on in the translation.
            self.bind_fields(window, cx, true);
        }
    }

    /// Why the review list already says Keep cannot work, before any validation runs.
    fn keep_blocker(&self, entry: &ReviewEntry) -> Option<String> {
        if entry.keep.available {
            return None;
        }
        if !entry.placeholders.compatible {
            return Some(self.t("error.placeholderMismatch"));
        }
        Some(match entry.keep.remediation {
            Some(remediation) => self.review_blocker(remediation),
            None => entry.keep.reason.clone().unwrap_or_default(),
        })
    }

    fn review_blocker(&self, remediation: Remediation) -> String {
        self.t(match (remediation, self.scoped_sync) {
            (_, true) if self.review_record_pending() => "error.reviewPending",
            (Remediation::SyncAndCommit, true) if self.waiting_to_record() > 0 => {
                "error.reviewUnrecorded"
            }
            (Remediation::SyncAndCommit, true) => "error.reviewNeedsPreparation",
            (Remediation::SyncAndCommit, false) => "error.sync",
            (Remediation::CommitExplicitMarker, true) => "error.reviewNeedsRecord",
            (Remediation::CommitExplicitMarker, false) => "error.markerCommit",
        })
    }

    /// The blocker for an unedited review row, which Keep would act on.
    fn current_keep_blocker(&self) -> Option<String> {
        let s = self.session()?;
        let entry = s.current_review()?;
        if s.is_edited(&entry.key) {
            return None;
        }
        self.keep_blocker(entry)
    }

    fn validation_text(&self) -> Option<String> {
        let s = self.session()?;
        let item = s.current_item()?;
        let words = |key: &str, detail: &str| format!("{} · {detail}", self.t(key));
        let keeping = matches!(item, Item::Review(entry) if !s.is_edited(&entry.key));
        // Lexmit also answers Skip for text that is canonically the same as the stored one.
        let accepted_unchanged = matches!(
            item,
            Item::Accepted(entry) if !s.field_text(&entry.key).trim().is_empty()
        );
        Some(match s.validation() {
            // An accepted translation is finished; there is nothing to do until it is edited.
            Some(PlanResult::Skip) if accepted_unchanged => self.t("status.acceptedUnchanged"),
            None => self
                .current_keep_blocker()
                .unwrap_or_else(|| self.t("status.validating")),
            Some(PlanResult::Write) if keeping => self.t("status.keepReady"),
            Some(PlanResult::Write) => self.t("status.ready"),
            Some(PlanResult::Skip) => self.t("status.blank"),
            Some(PlanResult::Rejected { errors }) => errors.join("\n"),
            Some(PlanResult::PairIncomplete { missing }) => words("error.incomplete", missing),
            Some(PlanResult::Invalid { problems }) => problems
                .iter()
                .map(|problem| {
                    let detail = match &problem.problem {
                        // Lexmit 0.4.0 sends the exact tokens; older engines only names.
                        DraftProblem::MissingPlaceholder { names, tokens } => words(
                            "error.missingPlaceholder",
                            &written_tokens(
                                tokens,
                                item.source(&problem.key).unwrap_or_default(),
                                names,
                            ),
                        ),
                        DraftProblem::UnexpectedPlaceholder { names, tokens } => words(
                            "error.unexpectedPlaceholder",
                            &written_tokens(tokens, s.field_text(&problem.key), names),
                        ),
                        DraftProblem::ReviewRequired => self.t("error.reviewRequired"),
                        DraftProblem::ReservedPrefix => self.t("error.prefix"),
                        DraftProblem::InvalidMarker { detail } => words("error.marker", detail),
                        DraftProblem::UnsafeUnicode { finding } => {
                            words("error.unicode", &finding.description)
                        }
                        DraftProblem::EmptyTarget => self.t("status.blank"),
                        DraftProblem::PlaceholderMismatch => self.t("error.placeholderMismatch"),
                        DraftProblem::NoAcceptanceDiff { remediation } => {
                            self.review_blocker(*remediation)
                        }
                    };
                    if matches!(item, Item::Missing(entry) if entry.keys.len() > 1) {
                        format!("{} · {detail}", problem.key)
                    } else {
                        detail
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
        })
    }

    pub(super) fn workspace(&self, cx: &Context<Self>) -> impl IntoElement {
        let session = self.session();
        // Review and Accepted rows have their own lists, so a Missing failure does not hide
        // them under their own filters or in All; All names the failure above its rows.
        let list_error = self.counts.get(&self.locale).and_then(|r| r.as_ref().err());
        let shown_anyway = |s: &Session| match s.filter() {
            // All names failures in its own bounded warning.
            Filter::All | Filter::Accepted => true,
            Filter::Review => s.reviews_listed(),
            Filter::ToDo | Filter::Missing => false,
        };
        let current_error = list_error.filter(|_| session.is_none_or(|s| !shown_anyway(s)));
        // Reuse the loaded counts. Counting unique keys again on each frame
        // would rebuild a set of the full queue while the sidebar animates.
        let up_to_date = session.is_some_and(|s| {
            matches!(self.counts.get(&self.locale), Some(Ok(0)))
                && s.reviews_listed()
                && s.reviews().is_empty()
                && s.accepted_error().is_none()
                && !s.has_drafts()
                && s.query().trim().is_empty()
        });
        // All names every list Lexmit could not give, in one bounded line; the full
        // diagnostics open on request.
        let note = session.filter(|s| s.filter() == Filter::All).and_then(|s| {
            let failures: Vec<&str> = [
                list_error.map(String::as_str),
                s.review_error(),
                s.accepted_error(),
            ]
            .into_iter()
            .flatten()
            .collect();
            if let Some(first) = failures.first() {
                let summary = first.lines().next().unwrap_or_default().to_owned();
                return Some((true, summary, Some(failures.join("\n\n"))));
            }
            (up_to_date && !s.visible_indices().is_empty())
                .then(|| (false, self.t("status.allDone"), None))
        });
        let mut body = div().flex_1().min_h_0().flex().flex_col();

        let filters = session.map(|s| {
            // While searching, each tab counts what it would show.
            let QueryCounts {
                all,
                missing,
                review,
                accepted,
            } = s.query_counts();
            // Five tabs and search must fit the narrowest window, so both wrap.
            let mut tabs = div().flex().flex_wrap().items_center().gap_1().min_w_0();
            // Accepted appears once the engine has listed it (Lexmit 0.4.0 and later).
            let accepted_tab =
                s.wants_accepted()
                    .then_some((Filter::Accepted, "filter.accepted", accepted));
            for (filter, key, count) in [
                (Filter::All, "filter.every", all),
                (Filter::ToDo, "filter.all", missing + review),
                (Filter::Missing, "filter.missing", missing),
                (Filter::Review, "filter.review", review),
            ]
            .into_iter()
            .chain(accepted_tab)
            {
                let selected = s.filter() == filter;
                let name = self.t(key);
                tabs = tabs.child(
                    div()
                        .border_b_2()
                        .border_color(if selected { rgb(INK) } else { rgba(0x00000000) })
                        .child(
                            Button::new(SharedString::from(format!("filter-{key}")))
                                .ghost()
                                .small()
                                .rounded_b(px(0.))
                                .selected(selected)
                                .when(selected, |b| {
                                    b.bg(rgba(0x00000000))
                                        .text_color(rgb(INK))
                                        .font_weight(FontWeight::SEMIBOLD)
                                })
                                .when(!selected, |b| b.text_color(rgb(MUTED)))
                                .usable(self.busy.is_none())
                                .accessibility_label(format!("{name} {count}"))
                                .child(
                                    div().flex().items_center().gap_2().child(name).child(
                                        mono()
                                            .font_weight(FontWeight::NORMAL)
                                            .when(filter == Filter::Review && count > 0, |t| {
                                                t.text_color(rgb(REVIEW))
                                            })
                                            .child(count.to_string()),
                                    ),
                                )
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.set_filter(filter, window, cx)
                                })),
                        ),
                );
            }
            tabs
        });
        let short = self.layout.short();
        let inset = self.margin() + GUTTER;
        body = body.child(
            div()
                .flex()
                .flex_wrap()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .gap_x_4()
                .gap_y_1()
                .px(px(inset))
                .pt(px(if short { 6. } else { 12. }))
                .pb(px(if short { 2. } else { 6. }))
                .children(filters)
                .when_some(self.search_field(), |bar, field| {
                    bar.child(
                        // Search gives way before the filters wrap to a second line.
                        div().flex_1().min_w(px(128.)).max_w(px(260.)).child(
                            Input::new(field)
                                .small()
                                .bg(rgb(WELL))
                                .disabled(self.busy.is_some())
                                .prefix(Icon::new(Glyph::Search).small().text_color(rgb(SUBTLE)))
                                .aria_label(self.t("field.search")),
                        ),
                    )
                }),
        );

        let rows = session.map_or(0, |s| s.visible_indices().len());
        let all_failed = note.as_ref().is_some_and(|(failed, _, _)| *failed);
        let empty = if let Some(err) = current_error {
            Some(err.clone())
        } else if self.busy == Some(Busy::Loading) && rows == 0 {
            Some(self.t("status.loading"))
        } else if self.locale_ids.is_empty() && self.busy.is_none() {
            Some(self.t("status.noLocales"))
        } else {
            session.filter(|_| rows == 0).and_then(|s| {
                Some(if !s.query().trim().is_empty() {
                    self.t("status.noMatches")
                } else if s.filter() == Filter::All && all_failed {
                    // The warning above says why; "nothing to translate" would be wrong.
                    return None;
                } else {
                    match (s.filter(), s.review_error()) {
                        (Filter::Review, Some(err)) => err.to_owned(),
                        (Filter::Review, None) => self.t("status.noReview"),
                        (Filter::Missing, _) => self.t("status.empty"),
                        (Filter::ToDo, Some(err)) => err.to_owned(),
                        (Filter::All | Filter::ToDo, _) => self.t("status.nothing"),
                        (Filter::Accepted, _) => s
                            .accepted_error()
                            .map_or_else(|| self.t("status.noAccepted"), str::to_owned),
                    }
                })
            })
        };

        let complete = up_to_date
            && rows == 0
            && self.busy.is_none()
            && session.is_some_and(|s| s.filter() != Filter::Accepted);

        // The All warning shows above rows and empty states alike.
        body = body.children(note.map(|(failed, summary, detail)| {
            let open = self.diagnostic_open && detail.is_some();
            div()
                .flex_shrink_0()
                .px(px(inset))
                .pt_2()
                .flex()
                .flex_col()
                .gap_1()
                .text_size(px(13.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            one_line()
                                .flex_1()
                                .text_color(rgb(if failed { REVIEW } else { MUTED }))
                                .child(summary),
                        )
                        .when(detail.is_some(), |row| {
                            row.child(
                                Button::new("note-details")
                                    .ghost()
                                    .xsmall()
                                    .label(self.t(if open {
                                        "action.hideDetails"
                                    } else {
                                        "action.showDetails"
                                    }))
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.diagnostic_open = !view.diagnostic_open;
                                        cx.notify();
                                    })),
                            )
                        }),
                )
                .when_some(detail.filter(|_| open), |col, detail| {
                    col.child(
                        div()
                            .id("note-detail")
                            .max_h(px(160.))
                            .overflow_y_scroll()
                            .font_family("monospace")
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(detail),
                    )
                })
        }));

        if complete {
            body = body.child(self.complete_state(cx));
        } else if let Some(text) = empty {
            let searching = session.is_some_and(|s| !s.query().trim().is_empty());
            body =
                body.child(
                    div()
                        .flex_1()
                        .px(px(inset))
                        .py_6()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_3()
                        .child(message(text))
                        .when(searching, |b| {
                            b.child(
                                Button::new("clear-search")
                                    .cursor_pointer()
                                    .small()
                                    .ghost()
                                    .label(self.t("action.clearSearch"))
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.close_search(window, cx)
                                    })),
                            )
                        }),
                );
        } else {
            let language = language_name(&self.locale);
            let state = self.state_column();
            let page_head = |text: String| {
                div().flex_1().min_w_0().child(
                    one_line()
                        .font_family(DISPLAY)
                        .text_size(px(if short { 16. } else { 18. }))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(INK))
                        .child(text),
                )
            };
            body = body
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_end()
                        .gap(px(GAP))
                        .mx(px(self.margin()))
                        .px(px(GUTTER))
                        .pt(px(if short { 4. } else { 12. }))
                        .pb(px(8.))
                        .border_b_1()
                        .border_color(rgb(SUBTLE))
                        .child(page_head(self.t("field.source")))
                        .child(page_head(language))
                        .when(state, |row| {
                            row.child(kicker(self.t("field.state")).w(px(STATE)))
                        }),
                )
                .child(self.grid_list(cx));
        }

        if let Some(s) = session {
            let orphaned = s.unavailable_drafts();
            if !orphaned.is_empty() {
                let mut strip = div()
                    .flex_shrink_0()
                    .max_h(px(180.))
                    .px(px(inset))
                    .py_3()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(label(self.t("status.unavailable")));
                for (n, draft) in orphaned.into_iter().enumerate() {
                    let text = draft.text;
                    strip = strip.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(mono().w(px(220.)).child(draft.key))
                            .child(one_line().flex_1().child(text.clone()))
                            .child(
                                Button::new(("copy", n))
                                    .cursor_pointer()
                                    .label(self.t("action.copy"))
                                    .small()
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            text.clone(),
                                        ))
                                    }),
                            ),
                    );
                }
                body = body.child(strip);
            }
        }
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(body)
            .children(self.review_preparation_bar())
            .children(self.saved_bar(cx))
    }

    /// The inset either side of the editor's measure, for the current list.
    fn margin(&self) -> f32 {
        self.layout.margin(self.state_column())
    }

    /// A mixed list with room for its State column; otherwise the state leads each key line.
    fn state_column(&self) -> bool {
        self.show_state() && self.layout.state_column()
    }

    /// The state mark for a row's key line, when the list is mixed but has no State column.
    fn folded_state(&self, item: Item<'_>) -> Option<Div> {
        (self.show_state() && !self.layout.state_column())
            .then(|| state_chip(item, self.state_text(item), false))
    }

    fn review_preparation_bar(&self) -> Option<Div> {
        let (status, summary) = match &self.review_preparation {
            Some(ReviewPreparation::Recorded(summary)) => {
                ("status.reviewRecorded", summary.as_ref())
            }
            Some(ReviewPreparation::Unchanged) => ("status.reviewUnchanged", None),
            None if self.busy == Some(Busy::PreparingReview) => ("status.reviewPreparing", None),
            None => return None,
        };
        let changes = summary
            .into_iter()
            .flat_map(|summary| {
                [
                    ("status.reviewRequests", summary.review_requests),
                    ("status.reviewScaffoldsAdded", summary.scaffolds_added),
                    (
                        "status.reviewScaffoldsRefreshed",
                        summary.scaffolds_refreshed,
                    ),
                    ("status.reviewScaffoldsRemoved", summary.scaffolds_removed),
                    (
                        "status.reviewMarkersCleared",
                        summary.review_markers_cleared,
                    ),
                ]
            })
            .filter(|(_, count)| *count > 0)
            .map(|(key, count)| self.t(key).replace("{count}", &count.to_string()));
        Some(
            div()
                .flex_shrink_0()
                .px(px(self.margin() + GUTTER))
                .py_2()
                .border_t_1()
                .border_color(rgb(LINE))
                .bg(rgb(PANEL))
                .text_size(px(13.))
                .child(self.t(status))
                .children(changes.map(|change| div().text_color(rgb(MUTED)).child(change))),
        )
    }

    /// What the last save wrote, and everything saved here since the project opened.
    /// Without the sidebar, the bar also carries Record translations and its count.
    fn saved_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let here: Vec<&Saved> = self
            .saved
            .iter()
            .filter(|saved| {
                Some(&saved.checkout) == self.checkout.as_ref() && saved.locale == self.locale
            })
            .collect();
        let reveal = self.layout.record_reveal;
        let height = if self.layout.short() { 34. } else { 38. };
        // Keep existing save feedback stationary. When Record is the entire bar,
        // reveal it from the bottom at the same pace as the sidebar slides away.
        let has_status = !here.is_empty() || self.recorded || self.busy == Some(Busy::Recording);
        let record = (reveal > 0. && !self.locale.is_empty()).then(|| {
            div()
                .flex_shrink_0()
                .opacity(reveal)
                .when(has_status && reveal < 1., |slot| {
                    slot.overflow_hidden().max_w(px(300. * reveal))
                })
                .child(self.record_button(true, cx))
        });
        let bar = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .h(px(height))
            .px(px(self.margin() + GUTTER))
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(PANEL))
            .text_size(px(13.));
        let recordable = record.is_some();
        let finish = |bar: Div| {
            let bar = bar.children(record);
            if has_status || reveal == 1. {
                bar
            } else {
                div()
                    .flex_shrink_0()
                    .overflow_hidden()
                    .h(px(height * reveal))
                    .child(bar)
            }
        };
        if self.busy == Some(Busy::Recording) {
            return Some(finish(
                bar.child(self.t("status.recording")).child(div().flex_1()),
            ));
        }
        let status = self.t(if self.recorded {
            "status.recorded"
        } else {
            "status.saved"
        });
        let Some(last) = here.last() else {
            return match (self.recorded, recordable) {
                (false, false) => None,
                (recorded, _) => Some(finish(
                    bar.when(recorded, |bar| bar.child(status))
                        .child(div().flex_1()),
                )),
            };
        };
        let kept = self.t("status.kept");
        let describe = |saved: &Saved| {
            saved
                .text
                .as_deref()
                .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
                .unwrap_or_else(|| kept.clone())
        };
        let total = here.len();
        let history: Vec<(String, String)> = here
            .iter()
            .rev()
            .map(|saved| (saved.key.clone(), describe(saved)))
            .collect();
        let count = self
            .t("status.savedCount")
            .replace("{count}", &total.to_string());
        Some(finish(
            bar.child(
                Icon::new(Glyph::Check)
                    .size(px(14.))
                    .flex_shrink_0()
                    .text_color(rgb(ACCENT)),
            )
            .child(div().flex_shrink_0().text_color(rgb(MUTED)).child(status))
            .child(one_line().text_color(rgb(INK)).child(describe(last)))
            // The key gives way to Record when the sidebar is folded; the history has it.
            .when(reveal < 1., |bar| {
                bar.child(
                    mono()
                        .flex_shrink_0()
                        .max_w(px(260. * (1. - reveal)))
                        .opacity(1. - reveal)
                        .child(last.key.clone()),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("saved-history")
                    .cursor_pointer()
                    .ghost()
                    .xsmall()
                    .label(count)
                    .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
                        for (key, text) in &history {
                            menu = menu.item(PopupMenuItem::label(format!("{text}  ·  {key}")));
                        }
                        menu.max_h(px(320.)).scrollable(true).max_w(px(520.))
                    }),
            ),
        ))
    }

    /// The State column only tells rows apart when the view mixes kinds.
    fn show_state(&self) -> bool {
        self.session().is_some_and(|s| {
            let counts = s.query_counts();
            let kinds = match s.filter() {
                Filter::All => [counts.missing, counts.review, counts.accepted],
                Filter::ToDo => [counts.missing, counts.review, 0],
                _ => [0; 3],
            };
            kinds.iter().filter(|&&n| n > 0).count() > 1
        })
    }

    /// The next language, in sidebar order, that still has known work.
    fn next_language_with_work(&self) -> Option<(String, usize)> {
        let start = self.locale_ids.iter().position(|id| *id == self.locale)?;
        let count = |id: &String| {
            let missing = self.counts.get(id)?.as_ref().ok()?;
            let review = self.review_counts.get(id)?.as_ref().ok()?;
            Some(missing + review).filter(|n| *n > 0)
        };
        self.locale_ids[start + 1..]
            .iter()
            .chain(&self.locale_ids[..start])
            .find_map(|id| count(id).map(|n| (id.clone(), n)))
    }

    fn complete_state(&self, cx: &Context<Self>) -> impl IntoElement {
        let language = language_name(&self.locale);
        let next = self.next_language_with_work();
        // Completed translations may still need recording.
        div()
            .flex_1()
            .min_h_0()
            .id("complete-language")
            .overflow_y_scroll()
            .px(px(self.margin() + GUTTER))
            .py(px(if self.layout.short() { 16. } else { 48. }))
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .gap_2()
            .child(
                div()
                    .w(px(48.))
                    .h(px(1.))
                    .flex_shrink_0()
                    .bg(rgb(SUBTLE))
                    .mb_2(),
            )
            .child(
                heading()
                    .text_size(px(24.))
                    .line_height(px(32.))
                    .child(self.t("status.upToDate").replace("{language}", &language)),
            )
            .child(label(self.t("status.upToDateDetail")))
            .when_some(next, |col, (id, count)| {
                let name = language_name(&id);
                col.child(
                    Button::new("next-language")
                        .cursor_pointer()
                        .outline()
                        .mt_3()
                        .icon(Glyph::ArrowRight)
                        .label(format!("{name} · {count}"))
                        .accessibility_label(format!(
                            "{} · {name} · {count}",
                            self.t("action.nextLanguage")
                        ))
                        .tooltip(self.t("action.nextLanguage"))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.select_locale(id.clone(), window, cx)
                        })),
                )
            })
    }

    fn grid_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let editor = cx.entity();
        let rows = list(self.grid.clone(), move |row, window, cx| {
            let view = editor.read(cx);
            let Some(index) = view
                .session()
                .and_then(|s| s.visible_indices().get(row).copied())
            else {
                return div().into_any_element();
            };
            if view.session().and_then(Session::current_index) == Some(index) {
                view.open_row(index, &editor, window, cx).into_any_element()
            } else {
                view.closed_row(index, &editor).into_any_element()
            }
        })
        .size_full();
        div()
            .relative()
            .flex_1()
            .w_full()
            .min_h_0()
            .child(rows)
            .vertical_scrollbar(&self.grid)
    }

    fn row_number(item: Item<'_>) -> String {
        match item {
            Item::Missing(entry) => {
                // A pair can sit in either order in the file; a range reads low to high.
                let mut lines: Vec<usize> = entry
                    .keys
                    .iter()
                    .filter_map(|k| entry.positions.get(k).copied())
                    .collect();
                lines.sort_unstable();
                lines.dedup();
                lines
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join("–")
            }
            Item::Review(entry) => entry.position.to_string(),
            Item::Accepted(entry) => entry.position.to_string(),
        }
    }

    fn state_text(&self, item: Item<'_>) -> String {
        self.t(match item {
            Item::Missing(_) => "filter.missing",
            Item::Review(_) => "filter.review",
            Item::Accepted(_) => "filter.accepted",
        })
    }

    fn closed_row(&self, index: usize, editor: &Entity<Self>) -> impl IntoElement {
        let s = self.session().expect("grid rows have a session");
        let item = s.item(index).expect("visible row");
        let keys = item.keys();
        let source = keys
            .iter()
            .filter_map(|key| item.source(key))
            .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
            .join(" / ");
        let translations: Vec<&str> = keys
            .iter()
            .map(|key| match item.target() {
                Some(target) if !s.is_edited(key) => target,
                _ => s.draft_text(key),
            })
            .collect();
        let edited = keys.iter().any(|key| s.is_edited(key));
        let translation = if translations.iter().all(|t| t.trim().is_empty()) {
            None
        } else {
            Some(
                translations
                    .iter()
                    .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
                    .collect::<Vec<_>>()
                    .join(" / "),
            )
        };
        let state = self.state_text(item);
        let show_state = self.state_column();
        let compact_mark = self.show_state() && !show_state;
        let searching = !s.query().trim().is_empty();
        let number = Self::row_number(item);
        let key_text = keys.join(" / ");
        let editor = editor.clone();
        // Keep the passages together on one baseline. In a narrow mixed list the
        // state lives in the central gutter, leaving both columns free for text.
        let entry = div().size_full().py(px(2.));
        div().h(px(ROW)).w_full().px(px(self.margin())).child(
            entry.child(
                Button::new(("row", index))
                    .ghost()
                    .w_full()
                    .h_full()
                    .px(px(GUTTER))
                    .rounded(px(0.))
                    .usable(self.busy.is_none())
                    .tooltip(format!("{state} · {key_text} · {number}"))
                    .accessibility_label(format!(
                        "{number} · {source} · {} · {state} · {key_text}",
                        translation.clone().unwrap_or_default()
                    ))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_start()
                            .when(!compact_mark, |row| row.gap(px(GAP)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(reading_line().child(source))
                                    .when(searching, |col| {
                                        col.child(meta_line(&key_text, &number, None))
                                    }),
                            )
                            .when(compact_mark, |row| {
                                row.child(
                                    div()
                                        .flex_shrink_0()
                                        .w(px(GAP))
                                        .h(px(READING_LINE))
                                        .flex()
                                        .justify_center()
                                        .items_center()
                                        .child(state_mark(item)),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(READING_LINE))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(match translation {
                                        Some(text) => reading_line().child(text),
                                        None if compact_mark => reading_line(),
                                        None => reading_line().text_color(rgb(FAINT)).child("—"),
                                    })
                                    .when(edited, |cell| {
                                        cell.child(
                                            Icon::new(Glyph::Pencil)
                                                .size(px(13.))
                                                .flex_shrink_0()
                                                .text_color(rgb(ACCENT)),
                                        )
                                    }),
                            )
                            .when(show_state, |row| row.child(state_chip(item, state, true))),
                    )
                    .on_click(move |_, window, cx| {
                        editor.update(cx, |view, cx| {
                            if view.busy.is_none()
                                && let Some(s) = view.sessions.get_mut(&view.locale)
                            {
                                s.select(index);
                                view.error = None;
                                view.notice = None;
                                view.bind_fields(window, cx, true);
                            }
                        })
                    }),
            ),
        )
    }

    fn open_row(
        &self,
        index: usize,
        editor: &Entity<Self>,
        window: &mut Window,
        cx: &App,
    ) -> impl IntoElement {
        let s = self.session().expect("grid rows have a session");
        let item = s.item(index).expect("visible row");
        let state = self.state_text(item);
        let show_state = self.state_column();
        let keys = item.keys();
        let pair = keys.len() > 1;
        let language = language_name(&self.locale);
        let layout = self.layout;
        // Too narrow for facing columns, the English stands over its translation.
        let stacked = layout.stacked();
        let short = layout.short();
        let collapse = editor.clone();
        let close_label = self.t("action.closeEntry");
        let mut fields = div()
            .flex()
            .flex_col()
            .gap(px(if short { 12. } else { 16. }));

        for field in &self.fields {
            let key = field.key.as_str();
            let focused = field.state.read(cx).focus_handle(cx).is_focused(window);
            let source = item.source(key).unwrap_or_default().to_owned();
            let names = match item {
                Item::Missing(entry) => entry.placeholders.get(key).cloned().unwrap_or_default(),
                Item::Review(_) | Item::Accepted(_) => Vec::new(),
            };
            // A review row compares against the English it was accepted for, when Lexmit knows it.
            let previous = match item {
                Item::Review(entry) => entry
                    .last_accepted_source
                    .as_deref()
                    .filter(|old| *old != entry.source),
                Item::Missing(_) | Item::Accepted(_) => None,
            };
            // The mismatch describes the stored translation, so an edit makes it stale.
            let mismatch = match item {
                Item::Review(entry) if !s.is_edited(&entry.key) => [
                    (
                        "error.missingPlaceholder",
                        entry.source.as_str(),
                        &entry.placeholders.missing,
                        &entry.placeholders.missing_tokens,
                    ),
                    (
                        "error.unexpectedPlaceholder",
                        entry.target.as_str(),
                        &entry.placeholders.unexpected,
                        &entry.placeholders.unexpected_tokens,
                    ),
                ]
                .into_iter()
                .filter(|(_, _, names, tokens)| !names.is_empty() || !tokens.is_empty())
                .map(|(key, text, names, tokens)| {
                    (self.t(key), written_tokens(tokens, text, names))
                })
                .collect(),
                _ => Vec::new(),
            };
            // Lexmit 0.4.0 lists the exact tokens, so `{name}` and `{{name}}` in one string
            // get their own buttons. Older engines send names, written as the English does.
            let exact = match item {
                Item::Missing(entry) => entry.placeholder_tokens.get(key).cloned(),
                Item::Review(entry) => Some(entry.placeholder_tokens.clone()),
                Item::Accepted(entry) => Some(entry.placeholder_tokens.clone()),
            };
            let tokens: Vec<String> = exact.filter(|t| !t.is_empty()).unwrap_or_else(|| {
                names
                    .iter()
                    .map(|name| written_placeholder(&source, name))
                    .collect()
            });
            let form = if pair {
                let position = keys.iter().position(|k| *k == key).unwrap_or(0);
                Some(self.t(if position == 0 {
                    "field.singular"
                } else {
                    "field.plural"
                }))
            } else {
                None
            };
            let caption = |base: String| match &form {
                Some(form) => format!("{base} · {form}"),
                None => base,
            };
            fields = fields.child(
                div()
                    .flex()
                    .when(stacked, |row| row.flex_col().gap_3())
                    .items_start()
                    // Same gutter as the rows and header, so the columns line up.
                    .when(!stacked, |row| row.gap(px(GAP)))
                    .child(
                        div()
                            .flex_1()
                            .when(stacked, |col| col.w_full())
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            // The column header already says "English"; a caption here
                            // only appears when it adds something: a plural form, or that
                            // the English changed.
                            .when(previous.is_some() || form.is_some(), |col| {
                                col.child(label(caption(self.t(if previous.is_some() {
                                    "field.changes"
                                } else {
                                    "field.source"
                                }))))
                            })
                            // A long passage scrolls in place, so the field and the actions
                            // below it stay on screen.
                            .child(
                                div()
                                    .id(SharedString::from(format!("passage-{key}")))
                                    .max_h(px(layout.passage_max()))
                                    .overflow_y_scroll()
                                    .child(reading_block().pt(px(FIELD_INSET_Y)).map(|text| {
                                        match previous {
                                            Some(old) => text.child(changed_english(old, &source)),
                                            None => text.child(marked_source(source.clone())),
                                        }
                                    })),
                            )
                            .children(mismatch.into_iter().map(|(caption, names)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(label(caption))
                                    .child(
                                        div()
                                            .font_family("monospace")
                                            .text_size(px(13.))
                                            .text_color(rgb(REVIEW))
                                            .child(names),
                                    )
                            }))
                            .when(!tokens.is_empty(), |col| {
                                let insert = self.t("action.insertPlaceholder");
                                col.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_2()
                                        .child(label(self.t("field.placeholders")))
                                        .children(tokens.into_iter().enumerate().map(
                                            |(n, token)| {
                                                let editor = editor.clone();
                                                let field = key.to_owned();
                                                let text = token.clone();
                                                // Clicking puts the exact token at the caret,
                                                // so nobody retypes braces by hand.
                                                Button::new(SharedString::from(format!(
                                                    "placeholder-{field}-{n}"
                                                )))
                                                .outline()
                                                .xsmall()
                                                .usable(self.busy.is_none())
                                                .tooltip(insert.clone())
                                                .accessibility_label(format!("{insert} {token}"))
                                                .child(
                                                    div()
                                                        .font_family("monospace")
                                                        .text_size(px(12.))
                                                        .text_color(rgb(ACCENT))
                                                        .child(token),
                                                )
                                                .on_click(move |_, window, cx| {
                                                    editor.update(cx, |view, cx| {
                                                        view.insert_placeholder(
                                                            &field,
                                                            text.clone(),
                                                            window,
                                                            cx,
                                                        )
                                                    })
                                                })
                                            },
                                        )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .when(stacked, |col| col.w_full())
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            // Stacked, nothing above the field names its language.
                            .when(stacked || previous.is_some() || form.is_some(), |col| {
                                col.child(label(caption(language.clone())))
                            })
                            .child(
                                // Offset the textarea padding to align it with the closed row.
                                div()
                                    .when(!stacked, |hang| hang.ml(px(-FIELD_INSET_X)))
                                    .child(
                                        Textarea::new(&field.state)
                                            .appearance(false)
                                            .border_b_1()
                                            .when(focused, |field| field.border_b_2())
                                            .border_color(rgb(if focused {
                                                ACCENT
                                            } else {
                                                SUBTLE
                                            }))
                                            .text_color(rgb(INK))
                                            .font_family(READING)
                                            .text_size(px(18.))
                                            .line_height(px(28.))
                                            .disabled(self.busy.is_some())
                                            .aria_label(format!(
                                                "{} · {language} · {key}",
                                                self.t("field.translation")
                                            )),
                                    ),
                            ),
                    )
                    // The closed rows' State column, kept empty, so opening a row in a
                    // mixed queue does not move the translation column sideways.
                    .when(show_state && !stacked, |row| {
                        row.child(div().w(px(STATE)).flex_shrink_0())
                    }),
            );
        }

        if let Item::Missing(entry) = item
            && let Some(other) = &entry.counterpart
        {
            fields = fields.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(label(format!(
                        "{} · {}",
                        self.t("field.counterpart"),
                        other.key
                    )))
                    .child(
                        reading_block()
                            .text_color(rgb(MUTED))
                            .child(other.text.clone()),
                    ),
            );
        }

        // Review and Accepted rows know the other form of their English pair. It is its
        // own row, maybe under another filter, so offer to open it.
        let partners: Vec<String> = item.partners().into_iter().map(str::to_owned).collect();
        if !partners.is_empty() {
            let show = self.t("action.showForm");
            fields = fields.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(label(self.t("field.counterpart")))
                    .children(partners.into_iter().enumerate().map(|(n, partner)| {
                        let editor = editor.clone();
                        let shown = s.row_of(&partner).and_then(|row| s.item(row));
                        let text = shown
                            .and_then(|other| other.source(&partner))
                            .unwrap_or_default()
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ");
                        // Long keys and English are cut to the row; the tooltip has them whole.
                        Button::new(SharedString::from(format!("partner-{n}")))
                            .ghost()
                            .xsmall()
                            .min_w_0()
                            .max_w_full()
                            .usable(self.busy.is_none() && s.can_reveal(&partner))
                            .tooltip(format!("{show}: {partner} · {text}"))
                            .accessibility_label(format!("{show} {partner} {text}"))
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w_full()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        mono()
                                            .flex_shrink_0()
                                            .max_w(px(240.))
                                            .text_size(px(12.))
                                            .text_color(rgb(ACCENT))
                                            .child(partner.clone()),
                                    )
                                    .child(
                                        one_line()
                                            .flex_1()
                                            .text_size(px(13.))
                                            .text_color(rgb(MUTED))
                                            .child(text),
                                    ),
                            )
                            .on_click(move |_, window, cx| {
                                editor.update(cx, |view, cx| {
                                    if view.busy.is_none()
                                        && let Some(s) = view.sessions.get_mut(&view.locale)
                                        && s.reveal(&partner)
                                    {
                                        view.error = None;
                                        view.notice = None;
                                        view.bind_fields(window, cx, true);
                                    }
                                })
                            })
                    })),
            );
        }

        let keeping = matches!(item, Item::Review(entry) if !s.is_edited(&entry.key));
        let can_save = s.validation() == Some(&PlanResult::Write)
            && self.busy.is_none()
            && !self.review_record_pending();
        let description = match self.busy {
            Some(busy) => busy.editor_label().map(|key| self.t(key)),
            None if self.error.is_none() => self.validation_text(),
            None => None,
        };
        // Preparing the language is an ordinary Review step. Reserve red for
        // actual failures, including any additional validation problems.
        let prepare = self.needs_review_preparation() && !self.review_record_pending();
        let invalid = match s.validation() {
            Some(PlanResult::Invalid { problems }) if prepare => problems.iter().any(|p| {
                !matches!(
                    p.problem,
                    DraftProblem::NoAcceptanceDiff {
                        remediation: Remediation::SyncAndCommit
                    }
                )
            }),
            Some(PlanResult::Invalid { .. } | PlanResult::Rejected { .. }) => true,
            None => !prepare && self.current_keep_blocker().is_some(),
            _ => false,
        };
        // Revert restores the stored text of a Review or Accepted row.
        let edited_review =
            item.target().is_some() && item.keys().iter().any(|key| s.is_edited(key));

        let skip = editor.clone();
        let save = editor.clone();
        let revert = editor.clone();
        let primary = if prepare {
            Button::new("prepare-review")
                .primary()
                .label(self.t("action.prepareReview"))
                .usable(self.busy.is_none() && self.waiting_to_record() == 0)
                .on_click(move |_, window, cx| {
                    save.update(cx, |view, cx| view.prepare_review(window, cx))
                })
        } else {
            Button::new("save")
                .primary()
                .child(shortcut_label(
                    self.t(if keeping {
                        "action.keep"
                    } else {
                        "action.save"
                    }),
                    SAVE_KEYS,
                    true,
                ))
                .tooltip(SAVE_KEYS)
                .usable(can_save)
                .on_click(move |_, window, cx| save.update(cx, |view, cx| view.save(window, cx)))
        };
        // The hint keeps a readable width; when the window is too narrow for it and the
        // buttons side by side, the buttons wrap onto their own line at the right.
        let actions = div()
            .ml_auto()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .when(edited_review, |row| {
                row.child(
                    Button::new("revert")
                        .ghost()
                        .icon(Glyph::Undo2)
                        .label(self.t("action.revert"))
                        .usable(self.busy.is_none())
                        .on_click(move |_, window, cx| {
                            revert.update(cx, |view, cx| {
                                if view.busy.is_none()
                                    && let Some(s) = view.sessions.get_mut(&view.locale)
                                    && s.revert()
                                {
                                    view.bind_fields(window, cx, true);
                                }
                            })
                        }),
                )
            })
            .child(
                Button::new("skip")
                    .child(shortcut_label(self.t("action.skip"), SKIP_KEYS, false))
                    .tooltip(SKIP_KEYS)
                    .usable(self.busy.is_none())
                    .on_click(move |_, window, cx| {
                        skip.update(cx, |view, cx| {
                            if view.busy.is_some() {
                                return;
                            }
                            if let Some(session) = view.sessions.get_mut(&view.locale) {
                                session.skip();
                            }
                            view.error = None;
                            view.notice = None;
                            view.bind_fields(window, cx, true);
                        })
                    }),
            )
            .child(primary);
        let footer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .pt_1()
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.))
                    .text_size(px(13.))
                    .text_color(rgb(if invalid { DANGER } else { MUTED }))
                    .children(description),
            )
            .child(actions);

        div()
            .w_full()
            .px(px(self.margin() + GUTTER))
            .pt(px(if short { 12. } else { 16. }))
            .pb(px(if short { 12. } else { 20. }))
            .flex()
            .flex_col()
            .gap(px(if short { 8. } else { 12. }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        meta_line(
                            &keys.join(" / "),
                            &Self::row_number(item),
                            self.folded_state(item),
                        )
                        .flex_1(),
                    )
                    .when(show_state, |row| row.child(state_chip(item, state, true)))
                    .child(
                        Button::new("close-entry")
                            .ghost()
                            .small()
                            .icon(Glyph::X)
                            .accessibility_label(close_label.clone())
                            .tooltip(format!("{close_label} · Esc"))
                            .usable(self.busy.is_none())
                            .on_click(move |_, window, cx| {
                                collapse.update(cx, |view, cx| view.deselect_row(window, cx))
                            }),
                    ),
            )
            .child(fields)
            .child(footer)
    }
}
