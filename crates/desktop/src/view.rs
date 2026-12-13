use super::*;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::{
    input::{IndentInline, OutdentInline},
    menu::{DropdownMenu, PopupMenuItem},
};

mod author;
mod grid;
mod languages;
mod library;

// Two neutral layers: the content canvas, and the chrome (title bar, sidebar, status bar)
// a step lighter. The open entry is the one raised surface. Rules are kept for real
// boundaries only, so they can afford to be quiet.
const CANVAS: u32 = 0x181b1a;
const PANEL: u32 = 0x1f2321;
const RAISED: u32 = 0x252b27;
const LINE: u32 = 0x2e3531;
// Marks an empty cell without competing with text.
const FAINT: u32 = 0x6b746d;
const INK: u32 = 0xeeefe9;
const MUTED: u32 = 0xb1b9b1;
const SUBTLE: u32 = 0x959f97;
const ACCENT: u32 = 0x9bd0ad;
const SELECTED: u32 = 0x303f35;
// Review is the one state that asks for a decision, so it gets the only amber.
const REVIEW: u32 = 0xd9b26f;
// Errors get a red that appears nowhere else, on a surface tinted toward it.
const DANGER: u32 = 0xef8a80;
const DANGER_SURFACE: u32 = 0x2e2321;
// Text being translated is set like a book, in one reading face for every language;
// everything around it stays in the desktop's sans. Noto Serif covers Latin, Cyrillic
// and Greek, and fontconfig falls back to Noto Serif CJK for Chinese and Japanese.
const READING: &str = "Noto Serif";
const DISPLAY: &str = READING;

/// Byte ranges of brace-wrapped names such as `{count}` or `{{count}}`, braces included.
/// This only decides what to highlight; Lexmit alone decides what is valid.
fn placeholder_spans(text: &str) -> Vec<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut spans = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'{' {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i] == b'{' {
            i += 1;
        }
        let name = i;
        while i < bytes.len() && word(bytes[i]) {
            i += 1;
        }
        let close = i;
        while i < bytes.len() && bytes[i] == b'}' {
            i += 1;
        }
        if close > name && i > close {
            spans.push(start..i);
        }
    }
    spans
}

/// The placeholder `name` as `text` writes it, e.g. `{{version}}` where Lexmit reports
/// only `version`, so translators copy the delimiters the project actually uses.
fn written_placeholder(text: &str, name: &str) -> String {
    placeholder_spans(text)
        .into_iter()
        .map(|span| &text[span])
        .find(|token| token.trim_matches(['{', '}']) == name)
        .map_or_else(|| format!("{{{name}}}"), str::to_owned)
}

/// Lexmit's exact tokens when it sends them, otherwise the names as `text` writes them.
fn written_tokens(tokens: &[String], text: &str, names: &[String]) -> String {
    if tokens.is_empty() {
        placeholders(text, names)
    } else {
        tokens.join(" ")
    }
}

fn placeholders(text: &str, names: &[String]) -> String {
    names
        .iter()
        .map(|name| written_placeholder(text, name))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Source text with its placeholders set apart, so they read as code, not words.
fn marked_source(text: String) -> StyledText {
    let highlights = placeholder_spans(&text)
        .into_iter()
        .map(|span| {
            (
                span,
                HighlightStyle {
                    color: Some(rgb(ACCENT).into()),
                    background_color: Some(rgba((ACCENT << 8) | 0x1c).into()),
                    ..Default::default()
                },
            )
        })
        .collect::<Vec<_>>();
    StyledText::new(text).with_highlights(highlights)
}

/// Window corners as seen inside the 1px client frame. Children that reach a corner
/// must use these, or a sliver of the desktop shows between them and the frame.
fn inner_radii(radii: Corners<Pixels>) -> Corners<Pixels> {
    let inset = |r: Pixels| (r - px(1.)).max(px(0.));
    Corners {
        top_left: inset(radii.top_left),
        top_right: inset(radii.top_right),
        bottom_left: inset(radii.bottom_left),
        bottom_right: inset(radii.bottom_right),
    }
}

fn label(text: String) -> Div {
    div().text_size(px(13.)).text_color(rgb(MUTED)).child(text)
}

fn message(text: String) -> Div {
    div().text_size(px(15.)).text_color(rgb(INK)).child(text)
}

/// gpui-component keeps the arrow over every button but links, so nothing in the app
/// looked clickable. Here an enabled control shows the hand; a disabled one keeps the arrow.
trait Usable: Sized {
    fn usable(self, enabled: bool) -> Self;
}

impl Usable for Button {
    fn usable(self, enabled: bool) -> Self {
        self.disabled(!enabled)
            .when(enabled, |button| button.cursor_pointer())
    }
}

fn one_line() -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
}

fn mono() -> Div {
    one_line()
        .font_family("monospace")
        .text_size(px(12.))
        .text_color(rgb(SUBTLE))
}

/// A dialog's main action, shared by its button and the Enter key. It returns whether the
/// dialog should close.
type Submit = std::rc::Rc<dyn Fn(&mut Window, &mut App) -> bool>;

/// Text fields bind Tab to indentation. The editor turns that back into focus movement, but
/// a dialog is drawn outside the editor, so its fields need the same. The toolkit's own Tab
/// action keeps focus inside the open dialog; it is not exported, so it is named here.
fn tab_moves_focus(fields: Div) -> Div {
    let advance = |name: &'static str| {
        move |window: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            if let Ok(action) = cx.build_action(name, None) {
                window.dispatch_action(action, cx);
            }
        }
    };
    let (next, previous) = (advance("root::Tab"), advance("root::TabPrev"));
    fields
        .capture_action(move |_: &IndentInline, window, cx| next(window, cx))
        .capture_action(move |_: &OutdentInline, window, cx| previous(window, cx))
}

fn heading() -> Div {
    div().font_family(DISPLAY).text_color(rgb(INK))
}

impl Editor {
    fn toolbar(&self, radii: Corners<Pixels>, dialog_open: bool, cx: &Context<Self>) -> TitleBar {
        let project = self.active_card().map(|card| card.name.clone());
        let current = self.language;
        let view = cx.weak_entity();
        let interface = self.t("field.interface");
        // The interface language is a set-once preference, so it lives in a menu rather
        // than beside the target languages, where the same names mean something else.
        let settings = Button::new("interface-language")
            .cursor_pointer()
            .ghost()
            .small()
            .icon(Glyph::Languages)
            .tooltip(interface.clone())
            .accessibility_label(interface)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                for locale in CATALOGS.keys().map(String::as_str) {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(language_name(locale))
                            .checked(locale == current)
                            .on_click(move |_, window, cx| {
                                view.update(cx, |view, cx| view.set_language(locale, window, cx))
                                    .ok();
                            }),
                    );
                }
                menu
            });
        let editor = cx.weak_entity();
        // The header is the window's title bar: empty space drags the window, and the
        // controls close through the same unsaved-drafts check as the compositor.
        TitleBar::new()
            // GNOME's header bars are about 47px; a taller bar read as a web page header.
            .h(px(48.))
            .pl_2()
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .border_color(rgb(LINE))
            .bg(rgb(PANEL))
            .on_close_window(move |_, window, cx| {
                let close = editor
                    .update(cx, |view, cx| view.may_close(window, cx))
                    .unwrap_or(true);
                if close {
                    window.remove_window();
                }
            })
            // The bar acts like the system's title bar: pressing its free space moves the
            // window and is not a click in the app, so an open menu or dialog stays open.
            // Menus close on any press they see in their capture phase; this layer is
            // painted before them, so it takes the press first. The buttons on the bar
            // block it, so they still close a menu and work as usual.
            .child(
                div()
                    .id("title-bar-drag")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .capture_any_mouse_down(|event, window, cx| {
                        if event.button != MouseButton::Left {
                            return;
                        }
                        cx.stop_propagation();
                        if event.click_count == 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    }),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_3()
                    // No app name or logo: the window list and the dock already say which
                    // app this is, so the bar only carries where you are.
                    .when_some(project, |row, name| {
                        row.child(
                            div().occlude().child(
                                Button::new("projects")
                                    .ghost()
                                    .small()
                                    .icon(Glyph::ArrowLeft)
                                    .label(self.t("workspace.projects"))
                                    // Behind a dialog, leaving the project would hide what
                                    // the dialog is about.
                                    .usable(!self.writing_work() && !dialog_open)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.show_home(window, cx)
                                    })),
                            ),
                        )
                        .child(
                            Icon::new(Glyph::ChevronRight)
                                .size(px(12.))
                                .text_color(rgb(SUBTLE)),
                        )
                        .child(one_line().font_weight(FontWeight::SEMIBOLD).child(name))
                    }),
            )
            .child(
                div().occlude().flex().gap_1().pr_2().child(settings).child(
                    Button::new("translator-credit")
                        .ghost()
                        .small()
                        .icon(Glyph::Pencil)
                        .usable(self.busy.is_none())
                        .accessibility_label(self.t("author.title"))
                        .tooltip(self.t("author.title"))
                        .on_click(
                            cx.listener(|view, _, window, cx| view.ask_author(None, window, cx)),
                        ),
                ),
            )
    }

    fn set_language(&mut self, locale: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.language = locale;
        gpui_kit::component::set_locale(locale);
        self.sync_search(window, cx);
        // Row text changes language, and so can row heights.
        self.grid_rows = None;
        cx.notify();
    }

    /// A dismissible line under the toolbar. Errors stop an action; notices explain a reload.
    fn banner(&self, error: bool, text: String, cx: &Context<Self>) -> Div {
        let (surface, glyph, tint) = if error {
            (DANGER_SURFACE, Glyph::CircleAlert, DANGER)
        } else {
            (PANEL, Glyph::Info, ACCENT)
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .pl_5()
            .pr_3()
            .py_2()
            .bg(rgb(surface))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                Icon::new(glyph)
                    .small()
                    .flex_shrink_0()
                    .text_color(rgb(tint)),
            )
            .child(message(text).flex_1().min_w_0())
            .child(
                Button::new(if error {
                    "dismiss-error"
                } else {
                    "dismiss-notice"
                })
                .cursor_pointer()
                .ghost()
                .small()
                .icon(Glyph::X)
                .accessibility_label(self.t("action.dismiss"))
                .tooltip(self.t("action.dismiss"))
                .on_click(cx.listener(move |view, _, _, cx| {
                    if error {
                        view.error = None;
                    } else {
                        view.notice = None;
                    }
                    cx.notify();
                })),
            )
    }

    fn move_in_queue(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Some(session) = self.sessions.get_mut(&self.locale) else {
            return;
        };
        let row = match (session.current_visible_index(), forward) {
            (Some(i), true) => i.saturating_add(1),
            (Some(i), false) => i.saturating_sub(1),
            (None, true) => 0,
            (None, false) => session.visible_indices().len().saturating_sub(1),
        };
        if let Some(&index) = session.visible_indices().get(row) {
            session.select(index);
            self.error = None;
            self.notice = None;
            self.bind_fields(window, cx, true);
        }
    }

    /// Open the first visible row when none is open, or move into the open one.
    pub(crate) fn open_first_row(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busy.is_some() {
            return false;
        }
        let Some(session) = self.sessions.get_mut(&self.locale) else {
            return false;
        };
        if session.current_index().is_none() {
            let Some(&index) = session.visible_indices().first() else {
                return false;
            };
            session.select(index);
            self.error = None;
            self.notice = None;
        }
        self.bind_fields(window, cx, true);
        true
    }

    /// Close the open row. Its drafts stay, and the list keeps its scroll position.
    pub(crate) fn deselect_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Some(session) = self.sessions.get_mut(&self.locale) else {
            return;
        };
        if session.deselect() {
            self.error = None;
            self.notice = None;
            // Keep keyboard navigation active after the field loses focus.
            self.bind_fields(window, cx, false);
            self.focus.focus(window, cx);
        }
    }

    /// Whether Escape belongs to the open row: focus is in one of its fields or on the window
    /// itself, not in a menu, a dialog or the search.
    fn escape_closes_row(&self, window: &mut Window, cx: &mut App) -> bool {
        self.session().is_some_and(|s| s.current_index().is_some())
            && (self.focus.is_focused(window)
                || self.fields.iter().any(|field| {
                    field
                        .state
                        .read(cx)
                        .focus_handle(cx)
                        .contains_focused(window, cx)
                }))
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.checkout.is_some() {
            self.sync_grid();
        }
        // gpui-kit's root already draws the client frame (shadow and resize edges) around
        // this view, so the view only rounds its own background to the window's corners.
        let radii = inner_radii(window_corner_radii(window, cx));
        let narrow = window.viewport_size().width < px(1000.);
        let dialog_open = window.has_active_dialog(cx);
        self.content(radii, narrow, dialog_open, cx)
    }
}

impl Editor {
    fn content(
        &mut self,
        radii: Corners<Pixels>,
        narrow: bool,
        dialog_open: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let opened = self.checkout.is_some();
        div()
            .size_full()
            // All four corners: a square top behind the title bar showed outside the frame.
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .flex()
            .flex_col()
            .bg(rgb(CANVAS))
            .text_color(rgb(INK))
            .track_focus(&self.focus)
            // Text fields bind Tab to indentation. Translations never need a typed tab,
            // so Tab moves focus as everywhere else and keyboard users can reach the buttons.
            .capture_action(|_: &IndentInline, window, cx| {
                window.focus_next(cx);
                cx.stop_propagation();
            })
            .capture_action(|_: &OutdentInline, window, cx| {
                window.focus_prev(cx);
                cx.stop_propagation();
            })
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let stroke = &event.keystroke;
                if event.is_held || window.has_active_dialog(cx) {
                    return;
                }
                let key = stroke.key.as_str();
                if stroke.modifiers.control && !stroke.modifiers.alt && !stroke.modifiers.shift {
                    match key {
                        "o" => view.pick_project(window, cx),
                        "f" if view.checkout.is_some() => view.focus_search(window, cx),
                        "enter" if view.checkout.is_some() => view.save(window, cx),
                        _ => return,
                    }
                } else if stroke.modifiers.alt
                    && !stroke.modifiers.control
                    && view.checkout.is_some()
                {
                    // With no row open, Alt+Down opens the first row and Alt+Up the last.
                    match key {
                        "down" => view.move_in_queue(true, window, cx),
                        "up" => view.move_in_queue(false, window, cx),
                        "left" => view.show_home(window, cx),
                        _ => return,
                    }
                } else if stroke.modifiers.modified() || view.checkout.is_none() {
                    return;
                } else if key == "escape" && view.search_is_focused(window, cx) {
                    view.close_search(window, cx);
                } else if key == "escape" && view.escape_closes_row(window, cx) {
                    view.deselect_row(window, cx);
                } else if key == "enter" && view.focus.is_focused(window) {
                    // Only the window itself: a focused button or link keeps its own Enter.
                    if !view.open_first_row(window, cx) {
                        return;
                    }
                } else {
                    return;
                }
                cx.stop_propagation();
                window.prevent_default();
            }))
            .child({
                let bar = self.toolbar(radii, dialog_open, cx);
                // A dialog covers the whole window. Drawn above it, the bar keeps working
                // like the system's: it moves the window and its window buttons work, and
                // the dialog still closes on a click anywhere else.
                if dialog_open {
                    deferred(div().w_full().flex_shrink_0().occlude().child(bar))
                        .with_priority(1000)
                        .into_any_element()
                } else {
                    bar.into_any_element()
                }
            })
            .children(self.error.clone().map(|text| self.banner(true, text, cx)))
            .children(
                self.notice
                    .map(|notice| self.banner(false, self.t(notice.label()), cx)),
            )
            .when_else(
                opened,
                |root| {
                    root.child(
                        div()
                            .flex()
                            .min_h_0()
                            .flex_1()
                            .child(self.languages(radii.bottom_left, narrow, cx))
                            .child(self.workspace(cx)),
                    )
                },
                |root| root.child(self.library(cx)),
            )
    }
}

#[cfg(test)]
mod tests {
    // A glob import would bring in gpui's `test` macro in place of the built-in one.
    use super::{inner_radii, placeholder_spans, placeholders, written_placeholder};
    use gpui_kit::{Corners, px};

    #[test]
    fn placeholders_are_shown_with_the_braces_the_source_uses() {
        let source = "Matches Minecraft {{version}} for {name}.";
        let tokens: Vec<_> = placeholder_spans(source)
            .into_iter()
            .map(|span| &source[span])
            .collect();
        assert_eq!(tokens, ["{{version}}", "{name}"]);
        assert_eq!(written_placeholder(source, "version"), "{{version}}");
        assert_eq!(written_placeholder(source, "name"), "{name}");
        // A name the text does not contain falls back to Lexmit's bare form.
        assert_eq!(written_placeholder(source, "count"), "{count}");
        assert_eq!(
            placeholders(source, &["version".into(), "name".into()]),
            "{{version}} {name}"
        );
    }

    #[test]
    fn stray_braces_are_not_placeholders() {
        assert!(placeholder_spans("a { b } {} {{ c").is_empty());
        let spans = placeholder_spans("Ціна: {{n}}");
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0], 10..15);
    }

    #[test]
    fn inner_corners_sit_inside_the_one_pixel_frame() {
        let radii = Corners {
            top_left: px(10.),
            top_right: px(10.),
            bottom_left: px(0.),
            bottom_right: px(10.),
        };
        let inner = inner_radii(radii);
        assert_eq!(inner.top_left, px(9.));
        assert_eq!(inner.bottom_left, px(0.));
    }
}
