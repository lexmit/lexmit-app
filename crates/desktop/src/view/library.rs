use super::*;
use gpui_kit::component::input::{Input, InputState};
use std::{cell::Cell, rc::Rc};

type Counts = BTreeMap<String, Result<usize, String>>;

type Count<'a> = Option<&'a Result<usize, String>>;

/// One language's line in a library row.
struct LanguageStatus<'a> {
    name: String,
    missing: Count<'a>,
    review: Count<'a>,
}

impl LanguageStatus<'_> {
    fn complete(&self) -> bool {
        matches!((self.missing, self.review), (Some(Ok(0)), Some(Ok(0))))
    }

    fn known_work(&self) -> usize {
        [self.missing, self.review]
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_ref().ok())
            .sum()
    }
}

impl Layout {
    /// The library's project column: a third of the window, within reason.
    fn library_column(&self) -> f32 {
        (self.width * 0.3).clamp(220., 340.)
    }

    /// The library's side margin; the index itself is centred at 1100px.
    fn library_margin(&self) -> f32 {
        if self.width < 900. { 24. } else { 40. }
    }
}

/// Allow translated column labels to wrap between words.
const FIGURE: f32 = 64.;
/// A language table this long splits into two columns where the row has room.
const SPLIT_AT: usize = 4;
/// One table column: a name and both figures need about this much.
const LEDGER_MIN: f32 = 260.;
/// A table column grows to this and no wider, so a figure stays near its name.
const LEDGER_MAX: f32 = 360.;

fn ledger_column(heads: &[String; 2], languages: &[LanguageStatus<'_>]) -> Div {
    let head = |text: &String| {
        kicker(text.clone())
            .w(px(FIGURE))
            .flex_shrink_0()
            .text_right()
            .whitespace_normal()
            .line_height(px(15.))
    };
    let figure = |count: Count<'_>| {
        mono()
            .w(px(FIGURE))
            .flex_shrink_0()
            .text_right()
            .text_size(px(13.))
            .child(Editor::count_text(count).0)
    };
    let mut column = div()
        .flex_1()
        .min_w_0()
        .max_w(px(LEDGER_MAX))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_end()
                .gap_2()
                .pb_1()
                .mb_1()
                .border_b_1()
                .border_color(rgb(LINE))
                .child(div().flex_1())
                .child(head(&heads[0]))
                .child(head(&heads[1])),
        );
    for language in languages {
        column = column.child(
            div()
                .flex()
                .items_baseline()
                .gap_2()
                .py(px(2.))
                .child(
                    one_line()
                        .flex_1()
                        .text_size(px(14.))
                        .text_color(rgb(MUTED))
                        .child(language.name.clone()),
                )
                .child(
                    figure(language.missing)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK)),
                )
                .child(figure(language.review).text_color(rgb(REVIEW))),
        );
    }
    column
}

impl Editor {
    /// Ctrl+O and the menu's folder choice: pick a project folder on this computer.
    pub(crate) fn pick_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || window.has_active_dialog(cx) {
            return;
        }
        self.choose_checkout(None, window, cx);
    }

    /// Asks for a public project's link to download.
    pub(crate) fn ask_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || window.has_active_dialog(cx) {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx));
        let invalid = Rc::new(Cell::new(false));
        let editor = cx.weak_entity();
        let title = self.t("workspace.addTitle");
        let field = self.t("workspace.projectLink");
        let add = title.clone();
        let cancel = self.t("workspace.cancel");
        let link_error = self.t("error.projectLink");
        // Enter in the field and the Add button do the same thing. A link the app cannot use
        // keeps the dialog open with a message. The download starts once the dialog is gone,
        // so a question it raises is not closed with it.
        let submit: Submit = {
            let (input, invalid, editor) = (input.clone(), invalid.clone(), editor.clone());
            Rc::new(move |window, cx| {
                let Some(link) = downloads::Link::parse(&input.read(cx).value()) else {
                    invalid.set(true);
                    input.read(cx).focus_handle(cx).focus(window, cx);
                    window.refresh();
                    return false;
                };
                let editor = editor.clone();
                window.defer(cx, move |window, cx| {
                    editor
                        .update(cx, |view, cx| view.add_link(link, window, cx))
                        .ok();
                });
                true
            })
        };
        window.open_dialog(cx, move |dialog, _, _| {
            let fields = tab_moves_focus(div())
                .flex()
                .flex_col()
                .gap_2()
                .child(label(field.clone()))
                .child(Input::new(&input).aria_label(field.clone()))
                .when(invalid.get(), |body| {
                    body.child(label(link_error.clone()).text_color(rgb(DANGER)))
                });
            let (on_enter, on_button) = (submit.clone(), submit.clone());
            dialog
                .w(px(480.))
                .title(title.clone())
                .child(fields)
                .on_ok(move |_, window, cx| on_enter(window, cx))
                .footer(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("add-project-cancel")
                                .ghost()
                                .label(cancel.clone())
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("add-project-link")
                                .primary()
                                .label(add.clone())
                                .on_click(move |_, window, cx| {
                                    if on_button(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
        });
    }

    /// The languages and counts the editor knows for a library project, open or not.
    fn project_status(&self, index: usize) -> Option<(&[String], &Counts, &Counts)> {
        let card = self.projects.cards.get(index).filter(|card| card.found)?;
        let root = card.workdir();
        if self.library_errors.contains_key(root) {
            return None;
        }
        if self.checkout.as_deref() == Some(root) {
            return Some((&self.locale_ids, &self.counts, &self.review_counts));
        }
        let state = self.projects.parked.get(root)?;
        (!state.locale_ids.is_empty()).then_some((
            &state.locale_ids,
            &state.counts,
            &state.review_counts,
        ))
    }

    /// The status cell: languages with work first, by how much, then a count of the rest.
    /// `two_columns` says the cell is wide enough to set a long table side by side.
    fn status_cell(&self, index: usize, two_columns: bool) -> Div {
        let mut cell = div().flex_1().min_w_0().flex().flex_col().gap_1();
        let card = self.projects.cards.get(index);
        let Some((ids, counts, reviews)) = self.project_status(index) else {
            let text = match card {
                Some(card) if !card.found => self.t("workspace.notLocated"),
                Some(card) if self.library_errors.contains_key(card.workdir()) => {
                    self.t("workspace.statusUnavailable")
                }
                _ => self.t("status.loading"),
            };
            return cell.child(label(text));
        };
        let mut working = Vec::new();
        let mut complete = 0;
        for id in ids {
            let language = LanguageStatus {
                name: language_name(id),
                missing: counts.get(id),
                review: reviews.get(id),
            };
            if language.complete() {
                complete += 1;
            } else {
                working.push(language);
            }
        }
        working.sort_by_key(|language| std::cmp::Reverse(language.known_work()));
        // Read down each column, then across.
        if !working.is_empty() {
            let heads = [self.t("filter.missing"), self.t("filter.review")];
            let split = two_columns && working.len() >= SPLIT_AT;
            let (left, right) = working.split_at(if split {
                working.len().div_ceil(2)
            } else {
                working.len()
            });
            cell = cell.child(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap_8()
                    .child(ledger_column(&heads, left))
                    .when(!right.is_empty(), |table| {
                        table.child(ledger_column(&heads, right))
                    }),
            );
        }
        if complete > 0 {
            cell = cell.child(
                div()
                    .pt_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(13.))
                    .text_color(rgb(SUBTLE))
                    .child(
                        Icon::new(Glyph::Check)
                            .size(px(13.))
                            .text_color(rgb(SUBTLE)),
                    )
                    .child(
                        self.t("workspace.complete")
                            .replace("{count}", &complete.to_string()),
                    ),
            );
        }
        cell
    }

    /// Asks how the app may use a project's folder: through its own worktree, or directly.
    pub(crate) fn ask_folder_use(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writing_work() || window.has_active_dialog(cx) {
            return;
        }
        let view = cx.weak_entity();
        let title = self.t("workspace.folderQuestion");
        let choices = [
            (
                FolderChoice::Worktree,
                self.t("workspace.keepFolder"),
                self.t("workspace.keepFolderDetail"),
            ),
            (
                FolderChoice::Direct,
                self.t("workspace.useFolder"),
                self.t("workspace.useFolderDetail"),
            ),
        ];
        let cancel = self.t("workspace.cancel");
        window.open_dialog(cx, move |dialog, _, _| {
            let mut options = div().flex().flex_col().gap_2();
            for (choice, name, detail) in &choices {
                let (view, root, choice) = (view.clone(), root.clone(), *choice);
                options = options.child(
                    Button::new(("folder-choice", choice as usize))
                        .outline()
                        .w_full()
                        .h_auto()
                        .py_3()
                        .px_4()
                        .accessibility_label(format!("{name}. {detail}"))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .items_start()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK))
                                        .child(name.clone()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(px(13.))
                                        .text_color(rgb(MUTED))
                                        .whitespace_normal()
                                        .text_left()
                                        .child(detail.clone()),
                                ),
                        )
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            view.update(cx, |view, cx| {
                                view.choose_folder_use(root.clone(), choice, window, cx)
                            })
                            .ok();
                        }),
                );
            }
            dialog
                .w(px(520.))
                .title(title.clone())
                .child(options)
                .footer(
                    div().flex().justify_end().child(
                        Button::new("folder-choice-cancel")
                            .ghost()
                            .label(cancel.clone())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
                )
        });
    }

    pub(super) fn library(&self, cx: &Context<Self>) -> impl IntoElement {
        let layout = self.layout;
        let column = layout.library_column();
        let short = layout.short();
        // The status cell's width: the centred measure, less the margins, the row's inset
        // and gaps, the menu button and the project column.
        let status_width = layout.width.min(1100.) - 2. * layout.library_margin() - 80. - column;
        let two_columns = status_width >= 2. * LEDGER_MIN + 32.;
        let mut rows = div().flex().flex_col();
        for (index, card) in self.projects.cards.iter().enumerate() {
            let found = card.found;
            // The user's folder names the project. Say so when the app works elsewhere.
            let path = match &card.folder {
                Some(FolderUse::Worktree(_)) => format!(
                    "{} · {}",
                    self.t("workspace.separateCopy"),
                    card.root.display()
                ),
                _ => card.root.display().to_string(),
            };
            let action = self.t(if found || card.downloaded() {
                "workspace.open"
            } else {
                "workspace.locate"
            });
            let project = div()
                .w(px(column))
                .flex_shrink_0()
                .min_w_0()
                .flex()
                .items_center()
                .gap_4()
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            one_line()
                                .font_family(DISPLAY)
                                .text_size(px(if short { 19. } else { 22. }))
                                .line_height(px(if short { 25. } else { 28. }))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(INK))
                                .child(card.name.clone()),
                        )
                        .child(
                            one_line().text_size(px(13.)).text_color(rgb(MUTED)).child(
                                card.remote()
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| self.t("workspace.localRepository")),
                            ),
                        )
                        .child(mono().text_size(px(11.)).child(path)),
                );
            let status =
                self.status_cell(index, two_columns)
                    .when(self.project_has_drafts(index), |cell| {
                        cell.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_size(px(13.))
                                .text_color(rgb(ACCENT))
                                .child(Icon::new(Glyph::Pencil).size(px(13.)))
                                .child(self.t("workspace.drafts")),
                        )
                    });
            // The whole row opens the project; Enter does the same from the keyboard.
            let open = Button::new(("open-project", index))
                .ghost()
                .flex_1()
                .min_w_0()
                .h_auto()
                .py(px(if short { 10. } else { 16. }))
                .px_3()
                .rounded(px(4.))
                .usable(self.busy.is_none())
                .accessibility_label(format!("{action} · {}", card.name))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_start()
                        .gap_6()
                        .child(project)
                        .child(status.pt(px(3.))),
                )
                .on_click(
                    cx.listener(move |view, _, window, cx| view.open_card(index, window, cx)),
                );
            let more = Button::new(("project-more", index))
                .ghost()
                .small()
                .icon(Glyph::EllipsisVertical)
                .tooltip(self.t("workspace.more"))
                .accessibility_label(format!("{} · {}", self.t("workspace.more"), card.name))
                .usable(self.busy.is_none())
                .dropdown_menu_with_anchor(Anchor::TopRight, {
                    let view = cx.weak_entity();
                    let relocate = self.t("workspace.relocate");
                    let remove = self.t("workspace.remove");
                    let folder_use = self.t("workspace.changeFolderUse");
                    // Drafts belong to the folder they were typed in.
                    let downloaded = card.downloaded();
                    let can_change = found && !downloaded && !self.project_has_drafts(index);
                    move |menu, _, _| {
                        let locate = view.clone();
                        let forget = view.clone();
                        let change = view.clone();
                        menu.item(
                            PopupMenuItem::new(relocate.clone())
                                .icon(Icon::new(Glyph::FolderOpen))
                                .disabled(downloaded)
                                .on_click(move |_, window, cx| {
                                    locate
                                        .update(cx, |view, cx| view.locate_card(index, window, cx))
                                        .ok();
                                }),
                        )
                        .item(
                            PopupMenuItem::new(folder_use.clone())
                                .icon(Icon::new(Glyph::Folder))
                                .disabled(!can_change)
                                .on_click(move |_, window, cx| {
                                    change
                                        .update(cx, |view, cx| {
                                            view.change_folder_use(index, window, cx)
                                        })
                                        .ok();
                                }),
                        )
                        .item(
                            PopupMenuItem::new(remove.clone())
                                .icon(Icon::new(Glyph::X))
                                .on_click(move |_, window, cx| {
                                    forget
                                        .update(cx, |view, cx| view.remove_card(index, window, cx))
                                        .ok();
                                }),
                        )
                    }
                });
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(open)
                    .child(more),
            );
        }

        div()
            .id("project-library")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .max_w(px(1100.))
                    .mx_auto()
                    .px(px(layout.library_margin()))
                    .pt(px(if short { 20. } else { 40. }))
                    .pb_8()
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .justify_between()
                            .gap_4()
                            .pb_3()
                            .border_b_2()
                            .border_color(rgb(INK))
                            .child(
                                heading()
                                    .min_w_0()
                                    .text_size(px(if short { 28. } else { 36. }))
                                    .line_height(px(if short { 34. } else { 44. }))
                                    .font_weight(FontWeight::BOLD)
                                    .child(self.t("workspace.library")),
                            )
                            .child(
                                Button::new("add-project")
                                    .outline()
                                    .icon(Glyph::Plus)
                                    .label(self.t("workspace.add"))
                                    .usable(self.busy.is_none())
                                    .dropdown_menu_with_anchor(Anchor::TopRight, {
                                        let view = cx.weak_entity();
                                        let from_link = self.t("workspace.addFromLink");
                                        let from_folder = self.t("workspace.addFromFolder");
                                        move |menu, _, _| {
                                            let (link, folder) = (view.clone(), view.clone());
                                            menu.item(
                                                PopupMenuItem::new(from_link.clone())
                                                    .icon(Icon::new(Glyph::Link))
                                                    .on_click(move |_, window, cx| {
                                                        link.update(cx, |view, cx| {
                                                            view.ask_link(window, cx)
                                                        })
                                                        .ok();
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new(from_folder.clone())
                                                    .icon(Icon::new(Glyph::FolderOpen))
                                                    .on_click(move |_, window, cx| {
                                                        folder
                                                            .update(cx, |view, cx| {
                                                                view.pick_project(window, cx)
                                                            })
                                                            .ok();
                                                    }),
                                            )
                                        }
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_6()
                            .items_center()
                            .px_3()
                            .pt_3()
                            .pb_2()
                            .border_b_1()
                            .border_color(rgb(LINE))
                            .child(
                                div().pr(px(36.)).flex().gap_6().flex_1().children([
                                    kicker(self.t("workspace.projects"))
                                        .w(px(column))
                                        .flex_shrink_0(),
                                    kicker(self.t("field.languages")).flex_1(),
                                ]),
                            ),
                    )
                    .child(rows)
                    .when_some(self.busy.and_then(Busy::editor_label), |body, key| {
                        body.child(label(self.t(key)).py_4())
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::LanguageStatus;

    #[test]
    fn library_needs_two_confirmed_zero_counts_to_report_completion() {
        let zero = Ok(0);
        let failed = Err("no history".to_string());
        let mut language = LanguageStatus {
            name: "Italiano".into(),
            missing: Some(&zero),
            review: None,
        };
        assert!(!language.complete());
        language.review = Some(&failed);
        assert!(!language.complete());
        language.review = Some(&zero);
        assert!(language.complete());
        language.missing = Some(&failed);
        assert!(!language.complete());
        language.review = Some(&Ok(3));
        assert_eq!(language.known_work(), 3);
    }
}
