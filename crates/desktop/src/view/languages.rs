use super::*;

const COUNT: f32 = 62.;

impl Editor {
    /// Zero stays blank: a column of dots read as a rendering fault.
    fn count_text(count: Option<&Result<usize, String>>) -> (String, bool) {
        match count {
            Some(Ok(0)) => (String::new(), false),
            Some(Ok(n)) => (n.to_string(), true),
            Some(Err(_)) => ("!".into(), true),
            None => ("…".into(), false),
        }
    }

    /// `corner` rounds the panel where it meets the window's bottom-left corner.
    pub(super) fn languages(
        &self,
        corner: Pixels,
        narrow: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        // Column headers such as "Перевірка" need the full count width in any window.
        let count_width = px(COUNT);
        let mut rows = div()
            .id("languages")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .px_2()
            .pb_3();
        for id in &self.locale_ids {
            let locale = id.clone();
            let name = language_name(&locale);
            let missing = self.counts.get(&locale);
            let review = self.review_counts.get(&locale);
            let describe = |field: &str, count: Option<&Result<usize, String>>| match count {
                Some(Ok(n)) => format!("{} {n}", self.t(field)),
                Some(Err(e)) => format!("{} · {e}", self.t(field)),
                None => format!("{} · {}", self.t(field), self.t("status.loading")),
            };
            let accessible = format!(
                "{name} · {} · {}",
                describe("filter.missing", missing),
                describe("filter.review", review)
            );
            let complete = matches!((missing, review), (Some(Ok(0)), Some(Ok(0))));
            let (missing, has_missing) = Self::count_text(missing);
            let (review, has_review) = Self::count_text(review);
            let selected = self.locale == locale;
            rows = rows.child(
                Button::new(SharedString::from(format!("locale-{locale}")))
                    .ghost()
                    .small()
                    .h(px(32.))
                    .w_full()
                    .selected(selected)
                    .when(selected, |b| b.bg(rgb(SELECTED)).text_color(rgb(ACCENT)))
                    .usable(self.busy.is_none())
                    .child(one_line().flex_1().child(name))
                    .child(
                        mono()
                            .w(count_width)
                            .flex()
                            .justify_end()
                            .when(has_missing || selected, |t| t.text_color(rgb(MUTED)))
                            .when_else(
                                complete,
                                |t| {
                                    t.child(
                                        Icon::new(Glyph::Check)
                                            .size(px(14.))
                                            .text_color(rgb(ACCENT)),
                                    )
                                },
                                |t| t.child(missing),
                            ),
                    )
                    .child(
                        mono()
                            .w(count_width)
                            .text_right()
                            .when(has_review, |t| t.text_color(rgb(REVIEW)))
                            .child(review),
                    )
                    .accessibility_label(accessible.clone())
                    .tooltip(accessible)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.select_locale(locale.clone(), window, cx)
                    })),
            );
        }
        let column = |key: &str| {
            div()
                .w(count_width)
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_right()
                .text_size(px(12.))
                .text_color(rgb(SUBTLE))
                .child(self.t(key))
        };
        div()
            .w(px(if narrow { 260. } else { 290. }))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .rounded_bl(corner)
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl_4()
                    .pr(px(20.))
                    .pt_4()
                    .pb_2()
                    .child(label(self.t("field.languages")).flex_1())
                    .child(column("filter.missing"))
                    .child(column("filter.review")),
            )
            .child(rows)
            .when(!self.locale.is_empty(), |panel| {
                let waiting = self.waiting_to_record();
                let review = self.review_record_pending();
                panel.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_3()
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .child(label(
                            self.t(if review {
                                "error.reviewPending"
                            } else {
                                "status.waitingToRecord"
                            })
                            .replace("{count}", &waiting.to_string()),
                        ))
                        .child(
                            Button::new("record-translations")
                                .outline()
                                .label(self.t(if review {
                                    "action.recordReview"
                                } else {
                                    "action.record"
                                }))
                                .usable(waiting > 0 && self.busy.is_none())
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.record_language(window, cx)
                                })),
                        ),
                )
            })
    }
}
