use super::*;
use gpui_kit::component::input::{Input, InputState};
use std::{cell::RefCell, rc::Rc};

impl Editor {
    pub(crate) fn ask_author(
        &mut self,
        record: Option<Recording>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() || window.has_active_dialog(cx) {
            return;
        }

        let name_label = self.t("author.name");
        let email_label = self.t("author.email");
        let current = self.contributions.author();
        let name = cx.new(|cx| {
            InputState::new(window, cx).default_value(current.map_or("", Author::name).to_owned())
        });
        let email = cx.new(|cx| {
            InputState::new(window, cx).default_value(current.map_or("", Author::email).to_owned())
        });
        let title = self.t("author.title");
        let detail = self.t("author.detail");
        let invalid = self.t("author.invalid");
        let cancel = self.t("workspace.cancel");
        let submit = self.t(match record {
            Some(Recording::PrepareReview) => "author.saveAndPrepareReview",
            Some(Recording::Translations) => "author.saveAndRecord",
            None => "author.save",
        });
        let github = match &self.github {
            Account::SignedIn(user, _) => user.credit(),
            _ => None,
        };
        let from_github = self.t("github.useCredit");
        let from_git = self.t("author.fromGit");
        let no_git_identity = self.t("author.noGitIdentity");
        let editor = cx.weak_entity();
        let error = Rc::new(RefCell::new(None::<String>));
        // The Save button and Enter both save; invalid details keep the dialog open.
        let save: Submit = {
            let (name, email, error, invalid, editor) = (
                name.clone(),
                email.clone(),
                error.clone(),
                invalid.clone(),
                editor.clone(),
            );
            Rc::new(move |window, cx| {
                let Some(author) = Author::new(&name.read(cx).value(), &email.read(cx).value())
                else {
                    *error.borrow_mut() = Some(invalid.clone());
                    window.refresh();
                    return false;
                };
                let saved = editor
                    .update(cx, |view, _| {
                        view.contributions
                            .set_author(author.clone())
                            .map_err(|err| format!("{} {err}", view.t("error.recordStorage")))
                    })
                    .unwrap_or(Ok(()));
                if let Err(message) = saved {
                    *error.borrow_mut() = Some(message);
                    window.refresh();
                    return false;
                }
                if let Some(action) = record {
                    let editor = editor.clone();
                    // Recording starts once the dialog is gone.
                    window.defer(cx, move |window, cx| {
                        editor
                            .update(cx, |view, cx| {
                                view.record_with_author(action, author, window, cx)
                            })
                            .ok();
                    });
                }
                true
            })
        };
        window.open_dialog(cx, move |dialog, _, _| {
            let (name, email, error) = (name.clone(), email.clone(), error.clone());
            let fill = {
                let (name, email, error, missing) = (
                    name.clone(),
                    email.clone(),
                    error.clone(),
                    no_git_identity.clone(),
                );
                // Only on request, and only into the fields: the translator checks the
                // values and saves them, so nothing is taken from Git behind their back.
                Button::new("author-from-git")
                    .outline()
                    .small()
                    .label(from_git.clone())
                    .on_click(move |_, window, cx| {
                        let (found_name, found_email) = read_git_identity();
                        if found_name.is_none() && found_email.is_none() {
                            *error.borrow_mut() = Some(missing.clone());
                        } else {
                            *error.borrow_mut() = None;
                        }
                        if let Some(value) = found_name {
                            name.update(cx, |state, cx| state.set_value(value, window, cx));
                        }
                        if let Some(value) = found_email {
                            email.update(cx, |state, cx| state.set_value(value, window, cx));
                        }
                        window.refresh();
                    })
            };
            let use_github = github.clone().map(|credit| {
                let (name, email, error) = (name.clone(), email.clone(), error.clone());
                Button::new("author-from-github")
                    .outline()
                    .small()
                    .label(from_github.clone())
                    .on_click(move |_, window, cx| {
                        *error.borrow_mut() = None;
                        name.update(cx, |state, cx| {
                            state.set_value(credit.name().to_owned(), window, cx)
                        });
                        email.update(cx, |state, cx| {
                            state.set_value(credit.email().to_owned(), window, cx)
                        });
                        window.refresh();
                    })
            });
            let fields = tab_moves_focus(div())
                .flex()
                .flex_col()
                .gap_2()
                .child(label(detail.clone()).pb_2())
                .child(label(name_label.clone()))
                .child(Input::new(&name).aria_label(name_label.clone()))
                .child(label(email_label.clone()))
                .child(Input::new(&email).aria_label(email_label.clone()))
                // After the fields, so the dialog opens with the cursor in Name and Tab goes
                // Name, Email, identity choices, then the dialog's own buttons.
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .pt_1()
                        .children(use_github)
                        .child(fill),
                )
                .children(
                    error
                        .borrow()
                        .clone()
                        .map(|error| label(error).text_color(rgb(DANGER))),
                );
            let (on_enter, on_button) = (save.clone(), save.clone());
            dialog
                .w(px(480.))
                .on_ok(move |_, window, cx| on_enter(window, cx))
                .title(title.clone())
                .child(fields)
                .footer(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("author-cancel")
                                .ghost()
                                .label(cancel.clone())
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("author-save")
                                .primary()
                                .label(submit.clone())
                                .on_click(move |_, window, cx| {
                                    if on_button(window, cx) {
                                        window.close_dialog(cx);
                                    }
                                }),
                        ),
                )
        });
    }
}

fn read_git_identity() -> (Option<String>, Option<String>) {
    let Some(home) = projects::home() else {
        return (None, None);
    };
    let xdg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    match Git::new(&tools().git) {
        Ok(git) => contributions::git_identity(&git, &home, xdg.as_deref()),
        Err(_) => (None, None),
    }
}
