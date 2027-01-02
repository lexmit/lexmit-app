use super::*;
use gpui_kit::component::tooltip::Tooltip;

/// Leave room for the longest word in each translated heading.
const COUNT: f32 = 64.;
const COMPACT_COUNT: f32 = 40.;

fn figures(columns: [Div; 2]) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_end()
        .gap_1()
        .children(columns)
}

/// One language's line in the ledger, shared by the sidebar and the compact picker.
#[derive(Clone)]
struct LocaleLine {
    id: String,
    name: String,
    missing: String,
    has_missing: bool,
    review: String,
    has_review: bool,
    complete: bool,
    /// The name and both counts in words, for screen readers and tooltips.
    described: String,
}

fn ledger_head([languages, missing, review]: &[String; 3], count: f32) -> Div {
    let column = |text: &String, is_review: bool| {
        if count == COMPACT_COUNT {
            let name = text.clone();
            return div().w(px(count)).flex().justify_end().pb_1().child(
                div()
                    .id(if is_review {
                        "review-head"
                    } else {
                        "missing-head"
                    })
                    .w(px(16.))
                    .h(px(14.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                    .child(status_dot(is_review)),
            );
        }
        kicker(text.clone())
            .w(px(count))
            .flex_shrink_0()
            .text_right()
            .whitespace_normal()
            .line_height(px(15.))
    };
    div()
        .flex()
        .items_end()
        .gap_2()
        .child(kicker(languages.clone()).flex_1().min_w_0())
        .child(figures([column(missing, false), column(review, true)]))
}

fn counts(line: &LocaleLine, emphasis: bool, count: f32) -> Div {
    figures([
        mono()
            .w(px(count))
            .flex_shrink_0()
            .flex()
            .justify_end()
            .text_size(px(13.))
            .when(line.has_missing || emphasis, |t| t.text_color(rgb(MUTED)))
            .when_else(
                line.complete,
                |t| t.child(Icon::new(Glyph::Check).size(px(14.)).text_color(rgb(MUTED))),
                |t| t.child(line.missing.clone()),
            ),
        mono()
            .w(px(count))
            .flex_shrink_0()
            .text_right()
            .text_size(px(13.))
            .when(line.has_review, |t| t.text_color(rgb(REVIEW)))
            .child(line.review.clone()),
    ])
}

impl Editor {
    pub(super) fn count_text(count: Option<&Result<usize, String>>) -> (String, bool) {
        match count {
            Some(Ok(0)) => (String::new(), false),
            Some(Ok(n)) => (n.to_string(), true),
            Some(Err(_)) => ("!".into(), true),
            None => ("…".into(), false),
        }
    }

    fn locale_lines(&self) -> Vec<LocaleLine> {
        self.locale_ids
            .iter()
            .map(|id| {
                let name = language_name(id);
                let missing = self.counts.get(id);
                let review = self.review_counts.get(id);
                let describe = |field: &str, count: Option<&Result<usize, String>>| match count {
                    Some(Ok(n)) => format!("{} {n}", self.t(field)),
                    Some(Err(e)) => format!("{} · {e}", self.t(field)),
                    None => format!("{} · {}", self.t(field), self.t("status.loading")),
                };
                let described = format!(
                    "{name} · {} · {}",
                    describe("filter.missing", missing),
                    describe("filter.review", review)
                );
                let complete = matches!((missing, review), (Some(Ok(0)), Some(Ok(0))));
                let (missing, has_missing) = Self::count_text(missing);
                let (review, has_review) = Self::count_text(review);
                LocaleLine {
                    id: id.clone(),
                    name,
                    missing,
                    has_missing,
                    review,
                    has_review,
                    complete,
                    described,
                }
            })
            .collect()
    }

    fn ledger_heads(&self) -> [String; 3] {
        ["field.languages", "filter.missing", "filter.review"].map(|key| self.t(key))
    }

    /// What is saved and waiting to be recorded, or the review changes that must go first.
    fn record_status(&self) -> String {
        self.t(if self.review_record_pending() {
            "error.reviewPending"
        } else {
            "status.waitingToRecord"
        })
        .replace("{count}", &self.waiting_to_record().to_string())
    }

    /// Records saved translations. `compact` puts the waiting count inside the button, for
    /// the status bar of a window without the sidebar.
    pub(super) fn record_button(&self, compact: bool, cx: &Context<Self>) -> Button {
        let waiting = self.waiting_to_record();
        let action = self.t(if self.review_record_pending() {
            "action.recordReview"
        } else {
            "action.record"
        });
        Button::new(if compact {
            "record-translations-bar"
        } else {
            "record-translations"
        })
        // Both locations paint during the handoff, but only one is a tab stop.
        .tab_stop(compact == (self.layout.record_reveal >= 0.5))
        .outline()
        .when(!compact, |b| b.label(action.clone()))
        .when(compact, |b| {
            b.small()
                .tooltip(self.record_status())
                .accessibility_label(format!("{action} · {}", self.record_status()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(action.clone())
                        .when(waiting > 0, |row| {
                            row.child(mono().text_color(rgb(INK)).child(waiting.to_string()))
                        }),
                )
        })
        .usable(waiting > 0 && self.busy.is_none())
        .on_click(cx.listener(|view, _, window, cx| view.record_language(window, cx)))
    }

    /// `corner` rounds the panel where it meets the window's bottom-left corner.
    pub(super) fn languages(
        &self,
        corner: Pixels,
        width: f32,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let count = if width < 264. { COMPACT_COUNT } else { COUNT };
        let mut rows = div()
            .id("languages")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .px_2()
            .pb_3();
        for line in self.locale_lines() {
            let selected = self.locale == line.id;
            let locale = line.id.clone();
            rows = rows.child(
                Button::new(SharedString::from(format!("locale-{locale}")))
                    .ghost()
                    .small()
                    .h(px(34.))
                    .w_full()
                    .selected(selected)
                    .when(selected, |b| b.bg(rgb(SELECTED)).text_color(rgb(INK)))
                    .when(!selected, |b| b.text_color(rgb(MUTED)))
                    .usable(self.busy.is_none())
                    .child(
                        one_line()
                            .flex_1()
                            .when(selected, |name| name.font_weight(FontWeight::SEMIBOLD))
                            .child(line.name.clone()),
                    )
                    .child(counts(&line, selected, count))
                    .accessibility_label(line.described.clone())
                    .tooltip(line.described)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.select_locale(locale.clone(), window, cx)
                    })),
            );
        }
        div()
            .w(px(width))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .rounded_bl(corner)
            .border_r_1()
            .border_color(rgb(LINE))
            // Align the headings with the name and count columns inside each button.
            .child(
                ledger_head(&self.ledger_heads(), count)
                    .mx_2()
                    .mb_1()
                    .pl(px(8.))
                    .pr(px(12.))
                    .pt_4()
                    .pb_2()
                    .border_b_1()
                    .border_color(rgb(LINE)),
            )
            .child(rows)
            .when(!self.locale.is_empty(), |panel| {
                panel.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .opacity(1. - self.layout.record_reveal)
                        .child(label(self.record_status()))
                        .child(self.record_button(false, cx)),
                )
            })
    }

    /// In narrow windows the title bar shows the target language. Counts stay with
    /// their labels in the menu and tooltip.
    pub(super) fn language_picker(
        &self,
        dialog_open: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let lines = self.locale_lines();
        let current = lines.iter().find(|line| line.id == self.locale);
        let languages = self.t("field.languages");
        let described = current.map_or_else(|| languages.clone(), |line| line.described.clone());
        let face = div()
            .flex()
            .items_center()
            .gap_2()
            .children(current.map(|line| {
                one_line()
                    .max_w(px(180.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(INK))
                    .child(line.name.clone())
            }))
            .child(
                Icon::new(Glyph::ChevronDown)
                    .size(px(14.))
                    .text_color(rgb(SUBTLE)),
            );
        let heads = self.ledger_heads();
        let view = cx.weak_entity();
        let selected = self.locale.clone();
        let busy = self.busy.is_some();
        Button::new("language-picker")
            .ghost()
            .small()
            .usable(!busy && !dialog_open)
            .accessibility_label(format!("{languages} · {described}"))
            .tooltip(described)
            .child(face)
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
                // The heads label the figures once, above every line.
                let heads = heads.clone();
                menu = menu.item(
                    PopupMenuItem::element(move |_, _| ledger_head(&heads, COUNT).w_full())
                        .disabled(true),
                );
                for line in &lines {
                    let view = view.clone();
                    let locale = line.id.clone();
                    let figures = line.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| {
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(one_line().flex_1().child(figures.name.clone()))
                                .child(counts(&figures, false, COUNT))
                        })
                        .checked(line.id == selected)
                        .accessibility_label(line.described.clone())
                        .disabled(busy)
                        .on_click(move |_, window, cx| {
                            view.update(cx, |view, cx| {
                                view.select_locale(locale.clone(), window, cx)
                            })
                            .ok();
                        }),
                    );
                }
                menu.min_w(px(320.)).max_h(px(420.)).scrollable(true)
            })
    }
}
