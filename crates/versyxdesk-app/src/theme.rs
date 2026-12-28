use versyxdesk_core::desktop::keysyms::resolve_keysym;
use versyxdesk_core::i18n::{Locale, ResolvedLanguage};
use versyxdesk_core::types::RgbaFrame;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui::{
    App, Bounds, Corners, Entity, Focusable as _, Font, FontFallbacks, FontFeatures, FontStyle,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, Keystroke, MouseButton,
    ParentElement as _, PathBuilder, RenderImage, Styled as _, Window, canvas, div, fill, point,
    px, rgba, size,
};
use gpui_component::input::{Input, InputState, Textarea, TextareaState};
use gpui_component::{Theme, ThemeMode};
use image::{Frame, ImageBuffer, Rgba};
use smallvec::SmallVec;
use std::borrow::Cow;
use std::sync::Arc;

pub const UI_FONT: &str = "Geist";
pub const MONO_FONT: &str = "Geist Mono";

/// Builds DirectWrite `FontFallbacks` ordered for `locale` behind bundled `Geist` / `Geist Mono`.
///
/// Bundled `Geist` natively covers Western Latin diacritics, Polish, Russian Cyrillic, and
/// Ukrainian Cyrillic; ordering `Yu Gothic UI` (ja), `Microsoft YaHei UI` (zh-CN), or
/// `Malgun Gothic` (ko) first prevents Han-unification drift when shaping CJK glyphs.
pub fn font_fallbacks_for_locale(locale: Locale) -> FontFallbacks {
    let families: Vec<String> = locale
        .directwrite_fallback_families()
        .iter()
        .map(|&family| family.to_string())
        .collect();
    FontFallbacks::from_fonts(families)
}

/// Returns the root UI `Font` combining bundled `Geist` with locale-ordered DirectWrite fallbacks.
///
/// Applying `.font(theme::ui_font_for_locale(locale))` on root views ensures `font_fallbacks`
/// inherits down the entire GPUI element tree (including `.font_family(theme::MONO_FONT)` spans).
pub fn ui_font_for_locale(locale: Locale) -> Font {
    Font {
        family: UI_FONT.into(),
        features: FontFeatures::default(),
        fallbacks: Some(font_fallbacks_for_locale(locale)),
        weight: FontWeight::default(),
        style: FontStyle::Normal,
    }
}

/// Synchronizes `gpui-component`'s built-in widget translations with VersyxDesk's active locale.
pub fn sync_gpui_locale(resolved: ResolvedLanguage) {
    gpui_component::set_locale(resolved.locale.gpui_component_tag());
}

/// Disciplined VersyxDesk typography scale (crisp & consistent across 1080p, 2K 1440p, and 4K).
pub const TEXT_2XS: f32 = 11.0; // Micro uppercase mono badges (DIRECT, VISION, MCP, LIVE)
pub const TEXT_XS: f32 = 12.0; // Captions, mono metadata, section eyebrows, TopBar pills, timestamps
pub const TEXT_SM: f32 = 13.0; // Standard UI body, tabs, form labels, buttons, inputs, descriptions
pub const TEXT_BASE: f32 = 14.0; // Card titles, prominent labels, primary descriptions
pub const TEXT_LG: f32 = 16.0; // Modal titles, Sandbox title, TopBar brand lockup
pub const TEXT_DISPLAY: f32 = 32.0; // Mission Control hero heading

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleMode {
    Fit,
    Fill,
    Native,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarTab {
    Agent,
    Dvr,
    Controls,
    Providers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentSubView {
    #[default]
    Chat,
    Activity,
    Board,
    Playbooks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActivityFilterKind {
    #[default]
    All,
    Tools,
    Steps,
    Errors,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvidersSubTab {
    Anthropic,
    OpenAISub,
    Gemini,
    OpenAICompat,
    LocalHarness,
    Ollama,
}

// ==================== Official Versyx Digital Monochrome Palette ====================
// Reference: https://versyx.digital/branding.html — "Light is the accent."
// Canvas #060606 · Surface #0e0e0e · Raised #171717 · Line #2f2f2f / #1b1b1b
// Text #ececec · Secondary #bdbdbd · Supporting #9a9a9a · Signal #f2f2f2

pub fn bg_app() -> Hsla {
    rgba(0x060606ff).into()
}

pub fn bg_stage() -> Hsla {
    rgba(0x060606ff).into()
}

pub fn bg_topbar() -> Hsla {
    rgba(0x0e0e0eff).into()
}

pub fn bg_tabbar() -> Hsla {
    rgba(0x0a0a0aff).into()
}

pub fn bg_composer() -> Hsla {
    rgba(0x0c0c0cff).into()
}

pub fn bg_composer_box() -> Hsla {
    rgba(0x121212ff).into()
}

pub fn bg_user_bubble() -> Hsla {
    rgba(0x1b1b1bff).into()
}

pub fn border_user_bubble() -> Hsla {
    rgba(0x2a2a2aff).into()
}

pub fn bg_send_cta() -> Hsla {
    rgba(0x2f5f47ff).into()
}

pub fn bg_send_cta_hover() -> Hsla {
    rgba(0x3a7759ff).into()
}

pub fn bg_card() -> Hsla {
    rgba(0x111111ff).into()
}

pub fn bg_card_hover() -> Hsla {
    rgba(0x171717ff).into()
}

pub fn bg_elevated() -> Hsla {
    rgba(0x141414ff).into()
}

pub fn bg_pill() -> Hsla {
    rgba(0x171717ff).into()
}

pub fn bg_pill_hover() -> Hsla {
    rgba(0x212121ff).into()
}

pub fn bg_tab_active() -> Hsla {
    rgba(0x1e1e1eff).into()
}

pub fn bg_input() -> Hsla {
    rgba(0x0a0a0aff).into()
}

pub fn bg_sandbox_card() -> Hsla {
    rgba(0x121212ff).into()
}

pub fn bg_guardrail_card() -> Hsla {
    rgba(0x14120eff).into()
}

pub fn bg_modal() -> Hsla {
    rgba(0x0e0e0eff).into()
}

pub const RADIUS_XS: f32 = 3.0; // Micro badges, inline tags, swatches
pub const RADIUS_SM: f32 = 4.0; // Buttons, toolbar actions, tabs, selected switches, inputs, menu rows
pub const RADIUS_MD: f32 = 6.0; // Cards, segmented groups, panels, dialogs
pub const RADIUS_LG: f32 = 8.0; // Floating popover menus (v1.0 chrome spec)

// ==================== v1.0 Title Bar & Session Row Chrome Tokens ====================
// Design Specification v1.0 §09:
// Title #0E0F10 · Row #151617 · Selection #353739 · Divider #303234
// Text #F3F4F5 · Secondary #A5A9B0 · Positive #72E2AC · Warning #FFD28B · Stop #FF928A
// Automatically adapts to Windows High Contrast system colors when enabled.

#[derive(Debug, Clone, Copy)]
struct AccessibilityVisualState {
    high_contrast: bool,
    reduced_motion: bool,
    sys_window: Hsla,
    sys_window_text: Hsla,
    sys_highlight: Hsla,
    sys_highlight_text: Hsla,
    sys_gray_text: Hsla,
    sys_btn_face: Hsla,
}

static A11Y_VISUAL_STATE: std::sync::RwLock<Option<AccessibilityVisualState>> =
    std::sync::RwLock::new(None);

#[cfg(windows)]
fn colorref_to_hsla(colorref: u32) -> Hsla {
    let r = (colorref & 0xff) as u8;
    let g = ((colorref >> 8) & 0xff) as u8;
    let b = ((colorref >> 16) & 0xff) as u8;
    let packed = ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | 0xff;
    rgba(packed).into()
}

#[cfg(windows)]
fn query_windows_accessibility_visual_state() -> AccessibilityVisualState {
    use windows::Win32::Graphics::Gdi::{
        COLOR_BTNFACE, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW,
        COLOR_WINDOWTEXT, GetSysColor,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        SystemParametersInfoW,
    };

    #[repr(C)]
    struct HighContrastW {
        cb_size: u32,
        dw_flags: u32,
        lpsz_default_scheme: *mut u16,
    }
    const HCF_HIGHCONTRASTON: u32 = 0x0000_0001;

    let mut hc = HighContrastW {
        cb_size: std::mem::size_of::<HighContrastW>() as u32,
        dw_flags: 0,
        lpsz_default_scheme: std::ptr::null_mut(),
    };
    let high_contrast = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cb_size,
            Some(&mut hc as *mut HighContrastW as *mut std::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && (hc.dw_flags & HCF_HIGHCONTRASTON) != 0
    };

    let mut anim_enabled: i32 = 1;
    let reduced_motion = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut anim_enabled as *mut i32 as *mut std::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && anim_enabled == 0
    };

    let sys_window = colorref_to_hsla(unsafe { GetSysColor(COLOR_WINDOW) });
    let sys_window_text = colorref_to_hsla(unsafe { GetSysColor(COLOR_WINDOWTEXT) });
    let sys_highlight = colorref_to_hsla(unsafe { GetSysColor(COLOR_HIGHLIGHT) });
    let sys_highlight_text = colorref_to_hsla(unsafe { GetSysColor(COLOR_HIGHLIGHTTEXT) });
    let sys_gray_text = colorref_to_hsla(unsafe { GetSysColor(COLOR_GRAYTEXT) });
    let sys_btn_face = colorref_to_hsla(unsafe { GetSysColor(COLOR_BTNFACE) });

    AccessibilityVisualState {
        high_contrast,
        reduced_motion,
        sys_window,
        sys_window_text,
        sys_highlight,
        sys_highlight_text,
        sys_gray_text,
        sys_btn_face,
    }
}

#[cfg(not(windows))]
fn query_windows_accessibility_visual_state() -> AccessibilityVisualState {
    AccessibilityVisualState {
        high_contrast: false,
        reduced_motion: false,
        sys_window: rgba(0x0e0f10ff).into(),
        sys_window_text: rgba(0xf3f4f5ff).into(),
        sys_highlight: rgba(0x353739ff).into(),
        sys_highlight_text: rgba(0xf3f4f5ff).into(),
        sys_gray_text: rgba(0xa5a9b0ff).into(),
        sys_btn_face: rgba(0x151617ff).into(),
    }
}

/// Refreshes cached Windows High Contrast & Reduced Motion flags (call on startup & window activation).
pub fn refresh_system_accessibility_visuals() {
    let next = query_windows_accessibility_visual_state();
    if let Ok(mut guard) = A11Y_VISUAL_STATE.write() {
        *guard = Some(next);
    }
}

fn a11y_state() -> Option<AccessibilityVisualState> {
    if let Ok(guard) = A11Y_VISUAL_STATE.read()
        && let Some(st) = *guard
    {
        return Some(st);
    }
    let next = query_windows_accessibility_visual_state();
    if let Ok(mut guard) = A11Y_VISUAL_STATE.write() {
        *guard = Some(next);
    }
    Some(next)
}

pub fn is_high_contrast_enabled() -> bool {
    a11y_state().is_some_and(|s| s.high_contrast)
}

#[allow(dead_code)]
pub fn is_reduced_motion_enabled() -> bool {
    a11y_state().is_some_and(|s| s.reduced_motion)
}

pub fn chrome_title_bg() -> Hsla {
    if let Some(s) = a11y_state()
        && s.high_contrast
    {
        return s.sys_window;
    }
    rgba(0x0e0f10ff).into()
}

pub fn chrome_row_bg() -> Hsla {
    if let Some(s) = a11y_state()
        && s.high_contrast
    {
        return s.sys_btn_face;
    }
    rgba(0x151617ff).into()
}

pub fn chrome_selection_bg() -> Hsla {
    if let Some(s) = a11y_state()
        && s.high_contrast
    {
        return s.sys_highlight;
    }
    rgba(0x353739ff).into()
}

pub fn chrome_hover_bg() -> Hsla {
    if let Some(s) = a11y_state()
        && s.high_contrast
    {
        return s.sys_highlight;
    }
    rgba(0xffffff12).into()
}

pub fn chrome_pressed_bg() -> Hsla {
    if let Some(s) = a11y_state()
        && s.high_contrast
    {
        return s.sys_highlight;
    }
    rgba(0x08090aff).into()
}

pub fn chrome_divider() -> Hsla {
    if let Some(s) = a11y_state()
        && s.high_contrast
    {
        return s.sys_window_text;
    }
    rgba(0x303234ff).into()
}

pub fn chrome_text_primary() -> Hsla {
    if let Some(s) = a11y_state()
        && s.high_contrast
    {
        return s.sys_window_text;
    }
    rgba(0xf3f4f5ff).into()
}

pub fn chrome_text_selected() -> Hsla {
    if let Some(s) = a11y_state()
        && s.high_contrast
    {
        return s.sys_highlight_text;
    }
    rgba(0xf3f4f5ff).into()
}

pub fn chrome_text_secondary() -> Hsla {
    if let Some(s) = a11y_state()
        && s.high_contrast
    {
        return s.sys_window_text;
    }
    rgba(0xa5a9b0ff).into()
}

pub fn chrome_text_disabled() -> Hsla {
    if let Some(s) = a11y_state()
        && s.high_contrast
    {
        return s.sys_gray_text;
    }
    rgba(0x6d7178ff).into()
}

pub fn chrome_status_positive() -> Hsla {
    rgba(0x72e2acff).into()
}

pub fn chrome_status_positive_bg() -> Hsla {
    rgba(0x72e2ac1f).into()
}

pub fn chrome_status_positive_border() -> Hsla {
    rgba(0x72e2ac55).into()
}

pub fn chrome_status_warning() -> Hsla {
    rgba(0xffd28bff).into()
}

pub fn chrome_status_warning_bg() -> Hsla {
    rgba(0xffd28b22).into()
}

pub fn chrome_status_warning_border() -> Hsla {
    rgba(0xffd28b60).into()
}

pub fn chrome_status_stop() -> Hsla {
    rgba(0xff928aff).into()
}

pub fn chrome_status_stop_bg() -> Hsla {
    rgba(0xff928a24).into()
}

pub fn chrome_status_stop_border() -> Hsla {
    rgba(0xff928a66).into()
}

pub fn chrome_focus_ring() -> Hsla {
    if let Some(s) = a11y_state()
        && s.high_contrast
    {
        return s.sys_highlight;
    }
    rgba(0xf3f4f5d9).into()
}

pub fn bg_white_03() -> Hsla {
    rgba(0xffffff09).into()
}

pub fn bg_white_06() -> Hsla {
    rgba(0xffffff14).into()
}

/// Subtle transparent hover wash for borderless flat toolbar/ghost buttons.
pub fn bg_hover() -> Hsla {
    rgba(0xffffff10).into()
}

/// Selected-state fill for active toolbar/segmented items (no border required).
pub fn bg_selected() -> Hsla {
    rgba(0x282828ff).into()
}

/// Crisp hairline vertical separator between command bar groups.
pub fn toolbar_divider() -> Hsla {
    rgba(0xffffff1c).into()
}

pub fn border_hairline() -> Hsla {
    rgba(0x2f2f2fff).into()
}

pub fn border_subtle() -> Hsla {
    rgba(0x1f1f1fff).into()
}

pub fn border_strong() -> Hsla {
    rgba(0x454545ff).into()
}

// Primary Versyx Light Accent ("Light is the accent.") — reserved sparingly for primary CTAs
pub fn accent_solid() -> Hsla {
    rgba(0xe8e8e8ff).into()
}
pub fn accent_solid_hover() -> Hsla {
    rgba(0xfafafaff).into()
}
pub fn accent_fg() -> Hsla {
    rgba(0x060606ff).into()
}
pub fn accent_border() -> Hsla {
    rgba(0xffffff44).into()
}

// Primary Action Button — cohesive dark-chrome surface (no glaring white blobs)
pub fn btn_primary_bg() -> Hsla {
    rgba(0x282828ff).into()
}
pub fn btn_primary_hover() -> Hsla {
    rgba(0x333333ff).into()
}
pub fn btn_primary_border() -> Hsla {
    rgba(0x3d3d3dff).into()
}
pub fn btn_primary_border_hover() -> Hsla {
    rgba(0x525252ff).into()
}

// Elevated Dark-Chrome Button (inline secondary/elevated actions)
pub fn btn_elevated_bg() -> Hsla {
    rgba(0x232323ff).into()
}
pub fn btn_elevated_hover() -> Hsla {
    rgba(0x2d2d2dff).into()
}

// Native Windows 11 close button hover crimson
pub fn window_close_hover() -> Hsla {
    rgba(0xc42b1cff).into()
}

// Functional Live Green (explicitly for online dots & active badges)
pub fn signal_live() -> Hsla {
    rgba(0x4ade80ff).into()
}
pub fn signal_live_bg() -> Hsla {
    rgba(0x22c55e1c).into()
}
pub fn signal_live_border() -> Hsla {
    rgba(0x4ade8048).into()
}
pub fn signal_live_text() -> Hsla {
    rgba(0x86efacff).into()
}

// Amber (Co-Pilot Approval / Warnings / Guardrails)
pub fn amber_400() -> Hsla {
    rgba(0xfbbf24ff).into()
}
pub fn amber_300() -> Hsla {
    rgba(0xfcd34dff).into()
}
pub fn amber_200() -> Hsla {
    rgba(0xfde68aff).into()
}
pub fn amber_hover_bg() -> Hsla {
    rgba(0xd9a85c1a).into()
}
pub fn amber_bg() -> Hsla {
    rgba(0xf59e0b22).into()
}
pub fn amber_bg_dark() -> Hsla {
    rgba(0x16130cf2).into()
}
pub fn amber_border() -> Hsla {
    rgba(0xf59e0b5c).into()
}
pub fn amber_border_strong() -> Hsla {
    rgba(0xfbbf24ee).into()
}

// Sky Blue (Saved Region Overlays & Interactive Viewport Drawing)
pub fn sky_400() -> Hsla {
    rgba(0x38bdf8ff).into()
}
pub fn sky_300() -> Hsla {
    rgba(0x7dd3fcff).into()
}
pub fn sky_200() -> Hsla {
    rgba(0xbae6fdff).into()
}
pub fn sky_bg() -> Hsla {
    rgba(0x38bdf824).into()
}
pub fn sky_bg_hover() -> Hsla {
    rgba(0x38bdf838).into()
}
pub fn sky_bg_dark() -> Hsla {
    rgba(0x09161ef2).into()
}
pub fn sky_border() -> Hsla {
    rgba(0x38bdf878).into()
}
pub fn sky_border_strong() -> Hsla {
    rgba(0x38bdf8ee).into()
}

// Rose (Danger / Stop / Error)
pub fn rose_500() -> Hsla {
    rgba(0xe11d48ff).into()
}
pub fn rose_400() -> Hsla {
    rgba(0xf87171ff).into()
}
pub fn rose_300() -> Hsla {
    rgba(0xfca5a5ff).into()
}
pub fn rose_200() -> Hsla {
    rgba(0xfecacaff).into()
}
pub fn rose_bg() -> Hsla {
    rgba(0xef44441f).into()
}
pub fn rose_border() -> Hsla {
    rgba(0xef444455).into()
}

/// Converts a `#RRGGBB` agent palette color into a GPUI `Hsla` with the requested 8-bit `alpha`,
/// falling back cleanly to Emerald (`#22c55e`) when absent or malformed.
pub fn agent_color_hsla(hex: Option<&str>, alpha: u8) -> Hsla {
    let (r, g, b) = hex
        .and_then(crate::color_picker::parse_hex_color)
        .unwrap_or((0x22, 0xc5, 0x5e));
    crate::color_picker::rgb_to_hsla(r, g, b, alpha)
}

// Official Versyx Digital Typography Tokens
pub fn text_white() -> Hsla {
    rgba(0xf2f2f2ff).into()
}
pub fn text_primary() -> Hsla {
    rgba(0xecececff).into()
}
pub fn text_secondary() -> Hsla {
    rgba(0xbdbdbdff).into()
}
pub fn text_muted() -> Hsla {
    rgba(0x9a9a9aff).into()
}
pub fn text_dim() -> Hsla {
    rgba(0x737373ff).into()
}

/// Embeds official Geist & Geist Mono TTF font families directly into GPUI's DirectWrite text system.
pub fn register_versyx_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Geist-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/GeistMono-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/GeistMono-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/GeistMono-SemiBold.ttf")),
    ];
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        tracing::warn!("Could not register bundled Geist fonts (falling back to system): {err}");
    }
}

/// Applies the official Versyx Digital dark greyscale theme to `gpui-component`'s global `Theme`.
pub fn apply_versyx_theme(window: &mut Window, cx: &mut App) {
    Theme::change(ThemeMode::Dark, Some(window), cx);
    Theme::update(cx, |theme| {
        theme.font_family = UI_FONT.into();
        theme.font_size = px(TEXT_SM);
        theme.mono_font_family = MONO_FONT.into();
        theme.mono_font_size = px(TEXT_XS);
        theme.radius = px(RADIUS_SM);
        theme.radius_lg = px(RADIUS_MD);

        let c = &mut theme.colors;
        c.background = bg_input();
        c.foreground = text_primary();
        c.border = border_hairline();
        c.input = border_hairline();
        c.ring = accent_border();
        c.caret = text_white();
        c.selection = rgba(0x38bdf844).into();
        c.link = rgba(0x93c5fdff).into();
        c.link_hover = rgba(0xbfdbfeff).into();
        c.table_head = rgba(0xffffff08).into();
        c.table_head_foreground = text_secondary();
        c.table_hover = rgba(0xffffff05).into();

        c.primary = accent_solid();
        c.primary_hover = accent_solid_hover();
        c.primary_active = text_secondary();
        c.primary_foreground = accent_fg();

        c.secondary = bg_pill();
        c.secondary_hover = bg_pill_hover();
        c.secondary_active = bg_tab_active();
        c.secondary_foreground = text_primary();

        c.muted = bg_card();
        c.muted_foreground = text_muted();

        c.accent = bg_white_06();
        c.accent_foreground = text_primary();

        c.popover = bg_elevated();
        c.popover_foreground = text_primary();

        c.danger = rose_500();
        c.danger_hover = rose_400();
        c.danger_active = rose_500();
        c.danger_foreground = text_white();

        c.info = accent_solid();
        c.info_hover = accent_solid_hover();
        c.info_active = text_secondary();
        c.info_foreground = accent_fg();

        c.scrollbar = rgba(0x00000000).into();
        c.scrollbar_thumb = rgba(0xffffff26).into();
        c.scrollbar_thumb_hover = rgba(0xffffff48).into();
    });

    window.refresh();
}

/// Renders the exact official Versyx Digital isometric cube mark (`versyx-mark.svg`, 28×28 viewBox)
/// with crisp vector strokes, `#0e0e0e` top facet, vertical edge, and central junction node.
pub fn render_versyx_mark(size_px: f32) -> impl IntoElement {
    canvas(
        |bounds, _window, _cx| bounds,
        move |bounds, _, window, _cx| {
            let ox: f32 = bounds.origin.x.into();
            let oy: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            let dim = w.min(h).max(1.0);
            let s = dim / 28.0;
            let dx = ox + (w - dim) * 0.5;
            let dy = oy + (h - dim) * 0.5;
            let pt = |vx: f32, vy: f32| point(px(dx + vx * s), px(dy + vy * s));

            // 1. Outer hexagon: M14 3.5 23 8.6v10.3L14 24 5 18.9V8.6z (#ececec @ 45%)
            let mut hex = PathBuilder::stroke(px((1.0 * s).max(1.0)));
            hex.move_to(pt(14.0, 3.5));
            hex.line_to(pt(23.0, 8.6));
            hex.line_to(pt(23.0, 18.9));
            hex.line_to(pt(14.0, 24.0));
            hex.line_to(pt(5.0, 18.9));
            hex.line_to(pt(5.0, 8.6));
            hex.close();
            if let Ok(path) = hex.build() {
                window.paint_path(path, rgba(0xececec73));
            }

            // 2. Top diamond fill (#0e0e0e) + stroke (#ececec, 1.1)
            let mut top_fill = PathBuilder::fill();
            top_fill.move_to(pt(14.0, 3.5));
            top_fill.line_to(pt(23.0, 8.6));
            top_fill.line_to(pt(14.0, 13.7));
            top_fill.line_to(pt(5.0, 8.6));
            top_fill.close();
            if let Ok(path) = top_fill.build() {
                window.paint_path(path, rgba(0x0e0e0eff));
            }

            let mut top_stroke = PathBuilder::stroke(px((1.1 * s).max(1.1)));
            top_stroke.move_to(pt(14.0, 3.5));
            top_stroke.line_to(pt(23.0, 8.6));
            top_stroke.line_to(pt(14.0, 13.7));
            top_stroke.line_to(pt(5.0, 8.6));
            top_stroke.close();
            if let Ok(path) = top_stroke.build() {
                window.paint_path(path, rgba(0xecececff));
            }

            // 3. Center vertical seam: M14 13.7V24 (#ececec)
            let mut seam = PathBuilder::stroke(px((1.0 * s).max(1.0)));
            seam.move_to(pt(14.0, 13.7));
            seam.line_to(pt(14.0, 24.0));
            if let Ok(path) = seam.build() {
                window.paint_path(path, rgba(0xecececff));
            }

            // 4. Central junction node: cx=14 cy=13.7 r=1.4 (#ececec)
            let r = (1.45 * s).max(1.3);
            let cx_p = dx + 14.0 * s;
            let cy_p = dy + 13.7 * s;
            window.paint_quad(
                fill(
                    Bounds::new(point(px(cx_p - r), px(cy_p - r)), size(px(r * 2.0), px(r * 2.0))),
                    rgba(0xecececff),
                )
                .corner_radii(Corners::all(px(r))),
            );
        },
    )
    .size(px(size_px))
    .flex_none()
}

/// Crisp Versyx single-line input (uses `gpui::Styled::h` so height isn't shadowed by multi-line `Input::h`,
/// preserves gpui-component focus ring, and clips horizontal overflow cleanly).
pub fn styled_input(state: &Entity<InputState>) -> Input {
    <Input as gpui::Styled>::h(Input::new(state), px(32.))
        .min_w_0()
        .px(px(9.))
        .py(px(4.))
        .rounded(px(RADIUS_SM))
        .bg(bg_input())
        .overflow_hidden()
        .text_size(px(TEXT_SM))
}

/// Masked secret input (passwords & API keys) with inline show/hide toggle.
pub fn styled_secret_input(state: &Entity<InputState>) -> Input {
    styled_input(state).mask_toggle()
}

/// Compact numeric/coordinate input (x, y, w, h).
pub fn styled_compact_input(state: &Entity<InputState>) -> Input {
    <Input as gpui::Styled>::h(Input::new(state), px(30.))
        .min_w_0()
        .px(px(7.))
        .py(px(3.))
        .rounded(px(RADIUS_SM))
        .bg(bg_input())
        .overflow_hidden()
        .text_size(px(TEXT_XS))
}

/// Strictly clipped, scrollable multiline textarea input.
///
/// Wraps a borderless `Textarea` inside a padded container with `overflow_hidden()` on BOTH layers
/// so wrapped lines and scrolled content can never bleed into outer padding or over sibling buttons.
pub fn styled_textarea(
    state: &Entity<TextareaState>,
    height: f32,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    let focus_state = state.clone();
    div()
        .w_full()
        .h(px(height))
        .py(px(7.))
        .rounded(px(RADIUS_SM))
        .bg(bg_input())
        .border_1()
        .border_color(if focused {
            accent_border()
        } else {
            border_hairline()
        })
        .overflow_hidden()
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if !focus_state.read(cx).focus_handle(cx).is_focused(window) {
                focus_state.update(cx, |s, cx| s.focus(window, cx));
            }
        })
        .child(
            Textarea::new(state)
                .appearance(false)
                .h_full()
                .px(px(10.))
                .py(px(0.))
                .overflow_hidden()
                .text_size(px(TEXT_SM)),
        )
}

/// Borderless, strictly clipped multiline textarea designed to sit inside the unified
/// Agent Chat composer box (preserves double `overflow_hidden()` + `.appearance(false)`).
pub fn styled_composer_textarea(
    state: &Entity<TextareaState>,
    height: f32,
) -> impl IntoElement {
    let focus_state = state.clone();
    div()
        .w_full()
        .h(px(height))
        .pt(px(8.))
        .pb(px(2.))
        .overflow_hidden()
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if !focus_state.read(cx).focus_handle(cx).is_focused(window) {
                focus_state.update(cx, |s, cx| s.focus(window, cx));
            }
        })
        .child(
            Textarea::new(state)
                .appearance(false)
                .h_full()
                .px(px(11.))
                .py(px(0.))
                .overflow_hidden()
                .text_size(px(TEXT_SM)),
        )
}

/// Single-pass RGBA8888 -> BGRA8888 conversion into a GPUI `RenderImage`
/// (designed to run off the UI thread so `render()` never stalls on 1080p/4K frames).
pub fn rgba_bytes_to_render_image(width: u32, height: u32, rgba: &[u8]) -> Option<Arc<RenderImage>> {
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if width == 0 || height == 0 || rgba.len() < expected {
        return None;
    }
    let src = &rgba[..expected];
    let mut bgra = Vec::with_capacity(expected);
    // Single-pass copy + R/B channel swap without pre-zeroing 8–33 MB.
    for px4 in src.as_chunks::<4>().0 {
        bgra.extend_from_slice(&[px4[2], px4[1], px4[0], px4[3]]);
    }
    let buf: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_raw(width, height, bgra)?;
    let mut frames: SmallVec<[Frame; 1]> = SmallVec::new();
    frames.push(Frame::new(buf));
    Some(Arc::new(RenderImage::new(frames)))
}

pub fn rgba_to_render_image(frame: &RgbaFrame) -> Option<Arc<RenderImage>> {
    rgba_bytes_to_render_image(frame.width, frame.height, &frame.data)
}

/// Fast off-thread downscale of an RGBA framebuffer into a crisp BGRA GPUI `RenderImage`
/// thumbnail fitting inside `(max_w, max_h)` (used for Mission Control session previews).
/// Uses 2x2 area averaging for crisp downscaled text while staying under ~0.5 ms per 1080p frame.
pub fn rgba_frame_to_thumbnail_render_image(
    frame: &RgbaFrame,
    max_w: u32,
    max_h: u32,
) -> Option<Arc<RenderImage>> {
    let sw = frame.width;
    let sh = frame.height;
    let expected = (sw as usize).checked_mul(sh as usize)?.checked_mul(4)?;
    if sw == 0 || sh == 0 || max_w == 0 || max_h == 0 || frame.data.len() < expected {
        return None;
    }
    let scale = (max_w as f32 / sw as f32)
        .min(max_h as f32 / sh as f32)
        .min(1.0);
    let tw = ((sw as f32 * scale).round() as u32).clamp(1, max_w.min(sw));
    let th = ((sh as f32 * scale).round() as u32).clamp(1, max_h.min(sh));
    let src = &frame.data[..expected];
    let sw_u = sw as usize;
    let sh_u = sh as usize;
    let tw_u = tw as usize;
    let th_u = th as usize;
    let mut bgra = Vec::with_capacity(tw_u.checked_mul(th_u)?.checked_mul(4)?);

    for dy in 0..th_u {
        let sy0 = (dy * sh_u) / th_u;
        let sy1 = (((dy + 1) * sh_u) / th_u).clamp(sy0 + 1, sh_u) - 1;
        let sym = (sy0 + sy1) / 2;
        for dx in 0..tw_u {
            let sx0 = (dx * sw_u) / tw_u;
            let sx1 = (((dx + 1) * sw_u) / tw_u).clamp(sx0 + 1, sw_u) - 1;
            let sxm = (sx0 + sx1) / 2;
            let samples = [
                (sx0, sy0),
                (sx1, sy0),
                (sx0, sy1),
                (sxm, sym),
            ];
            let mut r = 0u32;
            let mut g = 0u32;
            let mut b = 0u32;
            let mut a = 0u32;
            for (sx, sy) in samples {
                let off = (sy * sw_u + sx) * 4;
                r += u32::from(src[off]);
                g += u32::from(src[off + 1]);
                b += u32::from(src[off + 2]);
                a += u32::from(src[off + 3]);
            }
            // Write directly in BGRA order for GPUI RenderImage
            bgra.push((b / 4) as u8);
            bgra.push((g / 4) as u8);
            bgra.push((r / 4) as u8);
            bgra.push((a / 4) as u8);
        }
    }

    let buf: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_raw(tw, th, bgra)?;
    let mut frames: SmallVec<[Frame; 1]> = SmallVec::new();
    frames.push(Frame::new(buf));
    Some(Arc::new(RenderImage::new(frames)))
}

/// Decodes raw encoded image bytes (JPEG/PNG/WebP) into a BGRA GPUI [`RenderImage`] off-thread,
/// bounded by decoder limits to guard against malformed or oversized images.
pub fn image_bytes_to_render_image(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(7680);
    limits.max_image_height = Some(4320);
    limits.max_alloc = Some(64 * 1024 * 1024);

    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let dyn_img = reader.decode().ok()?;
    let mut rgba_img = dyn_img.to_rgba8();
    let (w, h) = rgba_img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    for px4 in rgba_img.pixels_mut() {
        px4.0.swap(0, 2);
    }
    let mut frames: SmallVec<[Frame; 1]> = SmallVec::new();
    frames.push(Frame::new(rgba_img));
    Some(Arc::new(RenderImage::new(frames)))
}

/// Decodes an encoded PNG/JPEG data-URL into a GPUI `RenderImage` with in-place RGBA->BGRA swizzle.
pub fn data_url_to_render_image(data_url: &str) -> Option<Arc<RenderImage>> {
    let b64 = data_url.split_once(',')?.1;
    let bytes = STANDARD.decode(b64).ok()?;
    image_bytes_to_render_image(&bytes)
}

/// Computes an aspect-preserving `Contain` destination rectangle inside `container`.
pub fn contain_rect(container: Bounds<gpui::Pixels>, img_w: f32, img_h: f32) -> Bounds<gpui::Pixels> {
    let ox: f32 = container.origin.x.into();
    let oy: f32 = container.origin.y.into();
    let cw: f32 = container.size.width.into();
    let ch: f32 = container.size.height.into();
    if cw <= 0.5 || ch <= 0.5 || img_w <= 0.5 || img_h <= 0.5 {
        return container;
    }
    let scale = (cw / img_w).min(ch / img_h);
    let dw = img_w * scale;
    let dh = img_h * scale;
    Bounds::new(
        point(px(ox + (cw - dw) * 0.5), px(oy + (ch - dh) * 0.5)),
        size(px(dw), px(dh)),
    )
}

/// Extracts the printable text character produced by a GPUI `Keystroke`, honoring Windows
/// CapsLock inversion on `key_char` (which Windows GPUI delivers without CapsLock applied)
/// and mapping `"space"` without command modifiers to `' '` even when `key_char` is `None`.
pub fn keystroke_to_typed_char(ks: &Keystroke, capslock_on: bool) -> Option<char> {
    if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
        return None;
    }
    let lower = ks.key.to_ascii_lowercase();
    if lower == "space" {
        return Some(' ');
    }
    let is_non_printable_named = matches!(
        lower.as_str(),
        "enter"
            | "return"
            | "tab"
            | "backspace"
            | "escape"
            | "delete"
            | "insert"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "up"
            | "down"
            | "left"
            | "right"
            | "capslock"
            | "numlock"
            | "printscreen"
            | "pause"
            | "menu"
            | "f1"
            | "f2"
            | "f3"
            | "f4"
            | "f5"
            | "f6"
            | "f7"
            | "f8"
            | "f9"
            | "f10"
            | "f11"
            | "f12"
    );
    if is_non_printable_named {
        return None;
    }
    if let Some(ref ch_str) = ks.key_char {
        let mut chars = ch_str.chars();
        if let Some(mut ch) = chars.next()
            && chars.next().is_none()
            && !ch.is_control()
        {
            if capslock_on && ch.is_ascii_alphabetic() {
                ch = if ch.is_ascii_lowercase() {
                    ch.to_ascii_uppercase()
                } else {
                    ch.to_ascii_lowercase()
                };
            }
            return Some(ch);
        }
    }
    let mut chars = ks.key.chars();
    let ch = chars.next()?;
    if chars.next().is_some() || ch.is_control() {
        return None;
    }
    if ch.is_ascii_alphabetic() {
        Some(if ks.modifiers.shift ^ capslock_on {
            ch.to_ascii_uppercase()
        } else {
            ch.to_ascii_lowercase()
        })
    } else {
        Some(ch)
    }
}

/// Maps a GPUI `Keystroke` into an X11 keysym, honoring Shift/CapsLock-produced characters
/// while keeping Ctrl/Alt/Win combos mapped to their base keysyms.
pub fn keystroke_to_x11_keysym(ks: &Keystroke, capslock_on: bool) -> Option<u32> {
    let lower = ks.key.to_lowercase();

    // 1. Named non-printable / control / navigation / function keys always resolve by key name
    let is_named = matches!(
        lower.as_str(),
        "enter"
            | "return"
            | "tab"
            | "backspace"
            | "escape"
            | "delete"
            | "insert"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "up"
            | "down"
            | "left"
            | "right"
            | "space"
            | "capslock"
            | "numlock"
            | "printscreen"
            | "pause"
            | "menu"
            | "f1"
            | "f2"
            | "f3"
            | "f4"
            | "f5"
            | "f6"
            | "f7"
            | "f8"
            | "f9"
            | "f10"
            | "f11"
            | "f12"
    );
    if is_named {
        if lower == "menu" {
            return Some(0xFF67); // XK_Menu (Context Menu / VK_APPS)
        }
        return resolve_keysym(&lower);
    }

    // 2. Normal text typing (no Ctrl/Alt/Win held): prefer `key_char` and apply CapsLock for ASCII letters
    let has_cmd_mod = ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform;
    if !has_cmd_mod
        && let Some(ref ch_str) = ks.key_char
        && let Some(mut ch) = ch_str.chars().next()
        && !ch.is_control()
    {
        if capslock_on && ch.is_ascii_alphabetic() {
            ch = if ch.is_ascii_lowercase() {
                ch.to_ascii_uppercase()
            } else {
                ch.to_ascii_lowercase()
            };
        }
        let cp = ch as u32;
        if (0x20..=0x7e).contains(&cp) {
            return Some(cp);
        }
        if cp >= 0x80 {
            return Some(0x0100_0000 | cp);
        }
    }

    // 3. Fallback to key name (for Ctrl+C, Win+R, Alt+F4, etc.)
    if let Some(sym) = resolve_keysym(&lower) {
        return Some(sym);
    }
    if let Some(ch) = ks.key.chars().next() {
        let cp = ch as u32;
        if (0x20..=0x7e).contains(&cp) {
            return Some(cp);
        }
    }
    None
}
