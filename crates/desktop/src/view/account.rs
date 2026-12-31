use super::*;
use crate::github::{self, Job, Update};

pub(crate) enum Account {
    SignedOut,
    Starting,
    Waiting(String),
    Working,
    SignedIn(github::User, Option<Arc<Image>>),
    Problem(github::Error, bool),
}

fn avatar(bytes: Vec<u8>) -> Option<Arc<Image>> {
    let format = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        ImageFormat::Png
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        ImageFormat::Jpeg
    } else {
        return None;
    };
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

impl Editor {
    pub(crate) fn github_job(&mut self, mut job: Job, window: &mut Window, cx: &mut Context<Self>) {
        self.github = if matches!(job, Job::Begin) {
            Account::Starting
        } else {
            Account::Working
        };
        let executor = cx.background_executor().clone();
        self.github_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                let result = executor.spawn(async move { job.run() }).await;
                let next = this.update_in(cx, |view, window, cx| {
                    let mut next = None;
                    view.github = match result {
                        Ok(Update::SignedOut) => Account::SignedOut,
                        Ok(Update::Waiting(pending)) => {
                            let code = pending.code().to_owned();
                            if matches!(view.github, Account::Starting) {
                                cx.open_url(github::VERIFY);
                            }
                            next = Some((pending.delay(), Job::Poll(pending)));
                            Account::Waiting(code)
                        }
                        Ok(Update::Approved(session)) => {
                            // Only a still-open sign-in dialog can advance to storing credentials.
                            next = Some((Duration::ZERO, Job::Finish(session)));
                            Account::Working
                        }
                        Ok(Update::SignedIn(user, bytes, delay)) => {
                            next = Some((delay, Job::Restore));
                            Account::SignedIn(user, bytes.and_then(avatar))
                        }
                        Err(error) => Account::Problem(error, github::remembered()),
                    };
                    cx.notify();
                    window.refresh();
                    next
                });
                let Ok(Some((delay, follow_up))) = next else {
                    break;
                };
                executor.timer(delay).await;
                job = follow_up;
            }
        }));
        cx.notify();
        window.refresh();
    }

    fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if matches!(self.github, Account::Starting | Account::Waiting(_)) {
            self.github_task = None;
            self.github = Account::SignedOut;
            cx.notify();
        }
    }

    pub(super) fn github_button(&self, dialog_open: bool, cx: &Context<Self>) -> Button {
        let button = Button::new("github-account")
            .small()
            .ghost()
            .usable(!dialog_open)
            .on_click(cx.listener(|view, _, window, cx| view.account_dialog(window, cx)));
        let title = match &self.github {
            Account::SignedIn(user, _) => format!("@{}", user.login),
            Account::Problem(error, _) => self.t(error.message()),
            _ => self.t("github.signIn"),
        };
        let button = button.tooltip(title.clone()).accessibility_label(title);
        if let Account::SignedIn(_, Some(image)) = &self.github {
            button
                .text()
                .group("github-avatar")
                .size(px(28.))
                .rounded(px(14.))
                .child(
                    div()
                        .relative()
                        .size(px(22.))
                        .child(img(image.clone()).size_full().rounded_full())
                        .child(div().absolute().inset_0().rounded_full().when(
                            !dialog_open,
                            |overlay| {
                                overlay.group_hover("github-avatar", |style| {
                                    style.bg(rgba(0xffffff33))
                                })
                            },
                        )),
                )
        } else {
            button.icon(Glyph::Github)
        }
    }

    fn account_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = cx.entity();
        let body_focus = cx.focus_handle();
        let initial_focus = body_focus.clone();
        let was_keyboard = std::cell::Cell::new(window.last_input_was_keyboard());
        window.open_dialog(cx, move |dialog, window, cx| {
            // Return focus to the body when leaving keyboard navigation. This
            // also clears the ring on the dialog's built-in close button.
            let keyboard = window.last_input_was_keyboard();
            if was_keyboard.replace(keyboard) && !keyboard {
                let body = body_focus.clone();
                let current = window.focused(cx);
                window.defer(cx, move |window, cx| {
                    if !window.last_input_was_keyboard() && window.focused(cx) == current {
                        body.focus(window, cx);
                    }
                });
            }
            let view = editor.read(cx);
            let action = |id: &'static str, key, job: fn() -> Job| {
                let editor = editor.clone();
                Button::new(id)
                    .label(view.t(key))
                    .on_click(move |_, window, cx| {
                        editor.update(cx, |view, cx| view.github_job(job(), window, cx));
                    })
            };
            let sign_in = || action("github-sign-in", "github.signIn", || Job::Begin).primary();
            let forget = || action("github-sign-out", "github.signOut", || Job::Forget).outline();
            let mut body = div().track_focus(&body_focus).flex().flex_col().gap_3();
            let mut footer = div().flex().justify_end().gap_2();
            match &view.github {
                Account::SignedOut => {
                    body = body
                        .child(message(view.t("github.intro")))
                        .child(label(view.t("github.privacy")));
                    footer = footer.child(sign_in());
                }
                Account::Starting | Account::Working => {
                    body = body.child(label(view.t("github.working")));
                }
                Account::Waiting(code) => {
                    let copy = code.clone();
                    body = body
                        .child(message(view.t("github.enterCode")))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    mono()
                                        .text_size(px(24.))
                                        .text_color(rgb(INK))
                                        .child(code.clone()),
                                )
                                .child(
                                    Button::new("copy-code")
                                        .small()
                                        .outline()
                                        .label(view.t("github.copy"))
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy.clone(),
                                            ))
                                        }),
                                ),
                        )
                        .child(label(view.t("github.waiting")));
                    let cancel = editor.clone();
                    footer = footer
                        .child(
                            Button::new("github-cancel")
                                .ghost()
                                .label(view.t("workspace.cancel"))
                                .on_click(move |_, window, cx| {
                                    cancel.update(cx, |view, cx| view.cancel_sign_in(cx));
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("github-open")
                                .primary()
                                .label(view.t("github.open"))
                                .on_click(|_, _, cx| cx.open_url(github::VERIFY)),
                        );
                }
                Account::SignedIn(user, image) => {
                    let url = user.profile_url();
                    let keyboard_url = url.clone();
                    let title = view.t("github.profile").replace("{login}", &user.login);
                    let profile = Button::new("github-profile")
                        .link()
                        .tooltip(title.clone())
                        .accessibility_label(title)
                        .children(image.as_ref().map(|image| {
                            img(image.clone())
                                .size(px(40.))
                                .flex_shrink_0()
                                .rounded_full()
                        }))
                        .child(
                            div()
                                .font_family(DISPLAY)
                                .text_size(px(20.))
                                .min_w_0()
                                .truncate()
                                .child(format!("@{}", user.login)),
                        )
                        .child(Icon::new(Glyph::ExternalLink).size(px(16.)).flex_shrink_0())
                        .on_click(move |_, _, cx| cx.open_url(&url));
                    body = body
                        .child(
                            div()
                                .flex()
                                // Handle Enter before the dialog treats it as confirmation.
                                .on_action(
                                    move |_: &gpui_kit::component::dialog::Confirm, _, cx| {
                                        cx.stop_propagation();
                                        cx.open_url(&keyboard_url);
                                    },
                                )
                                .child(profile),
                        )
                        .child(label(view.t("github.credit")));
                    let credit = editor.clone();
                    footer = footer
                        .child(
                            Button::new("github-credit")
                                .primary()
                                .label(view.t("author.title"))
                                .usable(view.busy.is_none())
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    let credit = credit.clone();
                                    window.defer(cx, move |window, cx| {
                                        credit.update(cx, |view, cx| {
                                            view.ask_author(None, window, cx)
                                        })
                                    });
                                }),
                        )
                        .child(forget());
                }
                Account::Problem(error, saved) => {
                    body = body.child(message(view.t(error.message())).text_color(rgb(DANGER)));
                    if *saved {
                        footer = footer.child(forget());
                    }
                    footer = if *saved
                        && !matches!(error, github::Error::Expired | github::Error::Permissions)
                    {
                        footer.child(
                            action("retry-github", "github.retry", || Job::Restore).primary(),
                        )
                    } else {
                        footer.child(sign_in())
                    };
                }
            }
            let editor = editor.clone();
            dialog
                .w(px(460.))
                .title("GitHub")
                .child(body)
                .footer(footer)
                .on_close(move |_, _, cx| editor.update(cx, |view, cx| view.cancel_sign_in(cx)))
        });
        // Keep the first Tab stop available when the dialog opens by mouse.
        if !window.last_input_was_keyboard() {
            initial_focus.focus(window, cx);
        }
    }
}
