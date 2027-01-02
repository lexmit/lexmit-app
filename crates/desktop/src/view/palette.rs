use super::*;

pub(super) const CANVAS: u32 = 0x1b1a18;
pub(super) const PANEL: u32 = 0x151413;
pub(super) const WELL: u32 = 0x2b2926;
pub(super) const LINE: u32 = 0x37342f;
// Marks an empty cell without competing with text.
pub(super) const FAINT: u32 = 0x847c70;
pub(super) const INK: u32 = 0xeae2d2;
pub(super) const MUTED: u32 = 0xbab1a1;
pub(super) const SUBTLE: u32 = 0xa0978a;
pub(super) const ACCENT: u32 = 0xf4eddd;
pub(super) const SELECTED: u32 = 0x2c2a26;
pub(super) const REVIEW: u32 = 0xd2925e;
pub(super) const DANGER: u32 = 0xf06a5a;
pub(super) const DANGER_SURFACE: u32 = 0x3a1f1b;

pub(crate) fn apply_theme(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    // Keep the system font GPUI resolves. Left alone, gpui-kit replaces one without a
    // separate bold face, such as Adwaita Sans, with Noto Sans.
    let fonts = cx.text_system();
    let system_font = fonts.get_font_for_id(fonts.resolve_font(&font(".SystemUIFont")));
    Theme::update(cx, |theme| {
        if let Some(system_font) = system_font {
            theme.font_family = system_font.family;
        }
        let c = |hex: u32| -> Hsla { rgb(hex).into() };
        let a = |hex: u32| -> Hsla { rgba(hex).into() };
        let leaf = 0x23211f;
        let (ivory, ivory_hover, ivory_active, on_ivory) = (0xece4d3, 0xf8f2e6, 0xd9d0be, 0x171614);
        let (hover, pressed) = (0x2a2825, 0x322f2b);
        theme.window_radius = px(10.);
        theme.radius = px(6.);
        theme.radius_lg = px(10.);
        theme.shadow = false;
        let colors = &mut theme.colors;
        colors.window_border = c(0x45413b);
        colors.background = c(CANVAS);
        colors.foreground = c(INK);
        colors.border = c(LINE);
        colors.muted = c(PANEL);
        colors.muted_foreground = c(SUBTLE);
        colors.popover = c(leaf);
        colors.popover_foreground = c(INK);
        colors.overlay = a(0x0000008c);
        colors.title_bar = c(PANEL);
        colors.title_bar_border = c(LINE);
        colors.status_bar = c(PANEL);
        colors.status_bar_border = c(LINE);
        colors.sidebar = c(PANEL);
        colors.sidebar_foreground = c(INK);
        colors.sidebar_border = c(LINE);
        colors.sidebar_accent = c(hover);
        colors.sidebar_accent_foreground = c(INK);
        colors.sidebar_primary = c(ivory);
        colors.sidebar_primary_foreground = c(on_ivory);
        colors.primary = c(ivory);
        colors.primary_hover = c(ivory_hover);
        colors.primary_active = c(ivory_active);
        colors.primary_foreground = c(on_ivory);
        colors.ring = c(ivory);
        colors.button_primary = c(ivory);
        colors.button_primary_hover = c(ivory_hover);
        colors.button_primary_active = c(ivory_active);
        colors.button_primary_foreground = c(on_ivory);
        colors.button = c(leaf);
        colors.button_hover = c(hover);
        colors.button_active = c(pressed);
        colors.button_foreground = c(INK);
        colors.secondary = c(PANEL);
        colors.secondary_hover = c(hover);
        colors.secondary_active = c(pressed);
        colors.secondary_foreground = c(INK);
        colors.button_secondary = c(PANEL);
        colors.button_secondary_hover = c(hover);
        colors.button_secondary_active = c(pressed);
        colors.button_secondary_foreground = c(INK);
        colors.danger = c(DANGER);
        colors.danger_hover = c(0xf4806f);
        colors.danger_active = c(0xdc5a4b);
        colors.danger_foreground = c(on_ivory);
        colors.button_danger = c(DANGER);
        colors.button_danger_hover = c(0xf4806f);
        colors.button_danger_active = c(0xdc5a4b);
        colors.button_danger_foreground = c(on_ivory);
        colors.warning = c(REVIEW);
        colors.warning_foreground = c(on_ivory);
        colors.link = c(ivory);
        colors.link_hover = c(ivory_hover);
        colors.link_active = c(ivory_active);
        colors.list = c(CANVAS);
        colors.list_even = c(CANVAS);
        colors.list_head = c(PANEL);
        colors.list_hover = c(hover);
        colors.list_active = c(SELECTED);
        colors.list_active_border = c(ivory);
        colors.tab = c(PANEL);
        colors.tab_bar = c(PANEL);
        colors.tab_active = c(CANVAS);
        colors.tab_active_foreground = c(INK);
        colors.tab_foreground = c(SUBTLE);
        colors.skeleton = c(hover);
        colors.caret = c(ivory);
        colors.selection = a(0xece4d33d);
        colors.scrollbar = a(0x00000000);
        colors.scrollbar_thumb = a(0xeae2d233);
        colors.scrollbar_thumb_hover = a(0xeae2d266);
        // Ghost buttons use the hover colour at half opacity.
        colors.accent = c(0x3a3733);
        colors.accent_foreground = c(INK);
        // Field borders are component boundaries: at least 3:1 on every surface.
        colors.input = c(0x7a7468);
    });
}
