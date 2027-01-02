//! The macOS menu bar and its shortcuts. Elsewhere the window's own buttons do this.

use crate::{Editor, text};
use gpui_kit::*;
use objc2::{
    ffi::class_addMethod,
    runtime::{AnyClass, AnyObject, Imp, Sel},
    sel,
};
use std::cell::RefCell;

actions!(lexmit, [Hide, Quit, Minimize, CloseWindow]);

type MayQuit = Box<dyn Fn() -> bool>;
thread_local! {
    static MAY_QUIT: RefCell<Option<MayQuit>> = const { RefCell::new(None) };
}

/// macOS asks this before it ends the app for Quit in the Dock, logging out or shutting down.
/// The values are AppKit's NSTerminateCancel and NSTerminateNow.
extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    MAY_QUIT.with_borrow(|may_quit| may_quit.as_ref().is_none_or(|may_quit| may_quit()).into())
}

/// GPUI's application delegate leaves the question out, so drafts would be lost without a word.
/// Call this before the app starts.
pub(super) fn ask_before_quitting() {
    let delegate = AnyClass::get(c"GPUIApplicationDelegate").expect("GPUI registers its delegate");
    // SAFETY: The function has the signature the type string describes: an NSUInteger result
    // (Q) for an object (@), a selector (:) and the sender (@). Should GPUI add this method
    // itself one day, class_addMethod keeps GPUI's.
    unsafe {
        let method = std::mem::transmute::<
            extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize,
            Imp,
        >(should_terminate);
        class_addMethod(
            std::ptr::from_ref(delegate).cast_mut(),
            sel!(applicationShouldTerminate:),
            method,
            c"Q@:@".as_ptr(),
        );
    }
}

pub(super) fn init(editor: &Entity<Editor>, window: &Window, cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
    ]);
    let handle = window.window_handle();
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(move |_: &Minimize, cx| {
        // The window is busy while it handles its own shortcut, so wait for it.
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, _| window.minimize_window())
                .ok();
        });
    });
    // The app quits with its only window, so all of these ask about unsaved drafts the same way.
    let weak = editor.downgrade();
    let (app, view) = (cx.to_async(), weak.clone());
    MAY_QUIT.set(Some(Box::new(move || {
        // Once the window is gone there is nothing left to ask about.
        handle
            .update(&mut app.clone(), |_, window, cx| {
                view.update(cx, |view, cx| view.may_close(window, cx))
                    .unwrap_or(true)
            })
            .unwrap_or(true)
    })));
    let close = move |cx: &mut App| {
        let editor = weak.clone();
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, cx| {
                    let close = editor
                        .update(cx, |view, cx| view.may_close(window, cx))
                        .unwrap_or(true);
                    if close {
                        window.remove_window();
                    }
                })
                .ok();
        });
    };
    let quit = close.clone();
    cx.on_action(move |_: &Quit, cx| quit(cx));
    cx.on_action(move |_: &CloseWindow, cx| close(cx));
    set_menus(editor.read(cx).language, cx);
}

pub(super) fn set_menus(language: &str, cx: &App) {
    let t = |key| text(language, key);
    cx.set_menus([
        Menu::new(text(language, "app.title")).items([
            MenuItem::action(t("menu.hide"), Hide),
            MenuItem::separator(),
            MenuItem::action(t("menu.quit"), Quit),
        ]),
        Menu::new(t("menu.window")).items([
            MenuItem::action(t("menu.minimize"), Minimize),
            MenuItem::action(t("menu.close"), CloseWindow),
        ]),
    ]);
}
