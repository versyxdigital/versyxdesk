use agentguac_core::guac::keysyms::resolve_keysym;
use agentguac_core::types::RgbaFrame;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gpui::{App, Entity, Hsla, Keystroke, RenderImage, Styled as _, Window, px, rgba};
use gpui_component::input::{Input, InputState};
use gpui_component::{Theme, ThemeMode};
use image::{Frame, ImageBuffer, Rgba};
use smallvec::SmallVec;
use std::sync::Arc;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvidersSubTab {
    Anthropic,
    OpenAISub,
    LocalHarness,
    Ollama,
}

// ==================== Exact AgentGuac Studio Dark Palette ====================

pub fn bg_app() -> Hsla {
    rgba(0x090b0fff).into()
}

pub fn bg_stage() -> Hsla {
    rgba(0x07090dff).into()
}

pub fn bg_topbar() -> Hsla {
    rgba(0x0d1118ff).into()
}

pub fn bg_tabbar() -> Hsla {
    rgba(0x0b0e15ff).into()
}

pub fn bg_composer() -> Hsla {
    rgba(0x0c1018ff).into()
}

pub fn bg_card() -> Hsla {
    rgba(0x10151fff).into()
}

pub fn bg_card_hover() -> Hsla {
    rgba(0x131a26ff).into()
}

pub fn bg_elevated() -> Hsla {
    rgba(0x121722ff).into()
}

pub fn bg_pill() -> Hsla {
    rgba(0x141a24ff).into()
}

pub fn bg_pill_hover() -> Hsla {
    rgba(0x19202dff).into()
}

pub fn bg_tab_active() -> Hsla {
    rgba(0x171f2eff).into()
}

pub fn bg_input() -> Hsla {
    rgba(0x0a0d14ff).into()
}

pub fn bg_sandbox_card() -> Hsla {
    rgba(0x101c22ff).into()
}

pub fn bg_guardrail_card() -> Hsla {
    rgba(0x141310ff).into()
}

pub fn bg_modal() -> Hsla {
    rgba(0x111620ff).into()
}

pub fn bg_white_03() -> Hsla {
    rgba(0xffffff08).into()
}

pub fn bg_white_06() -> Hsla {
    rgba(0xffffff10).into()
}

pub fn border_hairline() -> Hsla {
    rgba(0xffffff14).into()
}

pub fn border_subtle() -> Hsla {
    rgba(0xffffff0f).into()
}

pub fn border_strong() -> Hsla {
    rgba(0xffffff22).into()
}

// Emerald (Primary AgentGuac Accent)
pub fn emerald_500() -> Hsla {
    rgba(0x10b981ff).into()
}
pub fn emerald_400() -> Hsla {
    rgba(0x34d399ff).into()
}
pub fn emerald_300() -> Hsla {
    rgba(0x6ee7b7ff).into()
}
pub fn emerald_200() -> Hsla {
    rgba(0xa7f3d0ff).into()
}
pub fn emerald_bg() -> Hsla {
    rgba(0x10b98124).into()
}
pub fn emerald_bg_soft() -> Hsla {
    rgba(0x10b98114).into()
}
pub fn emerald_border() -> Hsla {
    rgba(0x10b98155).into()
}
pub fn teal_600() -> Hsla {
    rgba(0x0d9488ff).into()
}

// Sky (Human / Sessions / Ollama / Grid / Regions)
pub fn sky_500() -> Hsla {
    rgba(0x0ea5e9ff).into()
}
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
    rgba(0x0ea5e926).into()
}
pub fn sky_bg_soft() -> Hsla {
    rgba(0x0ea5e912).into()
}
pub fn sky_border() -> Hsla {
    rgba(0x38bdf85a).into()
}
pub fn blue_600() -> Hsla {
    rgba(0x2563ebff).into()
}

// Amber (Co-Pilot / Warnings / Guardrails)
pub fn amber_400() -> Hsla {
    rgba(0xfbbf24ff).into()
}
pub fn amber_300() -> Hsla {
    rgba(0xfcd34dff).into()
}
pub fn amber_200() -> Hsla {
    rgba(0xfde68aff).into()
}
pub fn amber_bg() -> Hsla {
    rgba(0xf59e0b26).into()
}
pub fn amber_bg_dark() -> Hsla {
    rgba(0x1b160cf2).into()
}
pub fn amber_border() -> Hsla {
    rgba(0xf59e0b66).into()
}

// Rose (Danger / Stop / Error)
pub fn rose_500() -> Hsla {
    rgba(0xf43f5eff).into()
}
pub fn rose_400() -> Hsla {
    rgba(0xfb7185ff).into()
}
pub fn rose_300() -> Hsla {
    rgba(0xfda4afff).into()
}
pub fn rose_200() -> Hsla {
    rgba(0xfecdd3ff).into()
}
pub fn rose_bg() -> Hsla {
    rgba(0xf43f5e24).into()
}
pub fn rose_border() -> Hsla {
    rgba(0xf43f5e55).into()
}

// Violet (MCP Stream / Local Harness)
pub fn violet_300() -> Hsla {
    rgba(0xc4b5fdff).into()
}
pub fn violet_bg() -> Hsla {
    rgba(0x8b5cf616).into()
}
pub fn violet_border() -> Hsla {
    rgba(0x8b5cf644).into()
}

// Slate Typography
pub fn text_white() -> Hsla {
    rgba(0xffffffff).into()
}
pub fn text_primary() -> Hsla {
    rgba(0xf1f5f9ff).into()
}
pub fn text_secondary() -> Hsla {
    rgba(0xcbd5e1ff).into()
}
pub fn text_muted() -> Hsla {
    rgba(0x94a3b8ff).into()
}
pub fn text_dim() -> Hsla {
    rgba(0x64748bff).into()
}
pub fn text_dark() -> Hsla {
    rgba(0x020617ff).into()
}

/// Applies true Dark Mode + AgentGuac Studio Dark tokens to `gpui-component`'s global `Theme`.
pub fn apply_agentguac_theme(window: &mut Window, cx: &mut App) {
    Theme::change(ThemeMode::Dark, Some(window), cx);
    let theme = Theme::global_mut(cx);
    theme.font_family = "Segoe UI".into();
    theme.font_size = px(13.);
    theme.mono_font_family = "Consolas".into();
    theme.mono_font_size = px(12.);
    theme.radius = px(8.);
    theme.radius_lg = px(12.);

    let c = &mut theme.colors;
    c.background = bg_input();
    c.foreground = text_primary();
    c.border = border_hairline();
    c.input = rgba(0xffffff24).into();
    c.ring = emerald_border();
    c.caret = emerald_400();

    c.primary = emerald_500();
    c.primary_hover = emerald_400();
    c.primary_active = teal_600();
    c.primary_foreground = text_dark();

    c.secondary = bg_pill();
    c.secondary_hover = bg_pill_hover();
    c.secondary_active = bg_tab_active();
    c.secondary_foreground = text_primary();

    c.muted = bg_card();
    c.muted_foreground = rgba(0x7c8ea8ff).into();

    c.accent = bg_white_06();
    c.accent_foreground = text_primary();

    c.popover = bg_elevated();
    c.popover_foreground = text_primary();

    c.danger = rose_500();
    c.danger_hover = rose_400();
    c.danger_active = rose_500();
    c.danger_foreground = text_white();

    c.info = sky_500();
    c.info_hover = sky_400();
    c.info_active = sky_500();
    c.info_foreground = text_dark();

    c.scrollbar = rgba(0x00000000).into();
    c.scrollbar_thumb = rgba(0x94a3b838).into();
    c.scrollbar_thumb_hover = rgba(0x94a3b868).into();

    window.refresh();
}

/// Spacious, crisp Studio Dark single-line input matching AgentGuac's Tailwind `px-3 py-2 rounded-lg` inputs.
pub fn styled_input(state: &Entity<InputState>) -> Input {
    Input::new(state)
        .h(px(34.))
        .px(px(11.))
        .py(px(6.))
        .rounded(px(8.))
        .bg(bg_input())
        .border_color(rgba(0xffffff24))
        .text_size(px(13.))
}

/// Spacious masked input (passwords & API keys) with inline show/hide toggle eye icon.
pub fn styled_secret_input(state: &Entity<InputState>) -> Input {
    styled_input(state).mask_toggle()
}

/// Compact numeric/coordinate input (x, y, w, h) with generous vertical breathing room.
pub fn styled_compact_input(state: &Entity<InputState>) -> Input {
    Input::new(state)
        .h(px(32.))
        .px(px(9.))
        .py(px(5.))
        .rounded(px(7.))
        .bg(bg_input())
        .border_color(rgba(0xffffff24))
        .text_size(px(12.))
}

/// Spacious multiline textarea input with clean padding & height.
pub fn styled_textarea(state: &Entity<InputState>, height: f32) -> Input {
    Input::new(state)
        .h(px(height))
        .px(px(11.))
        .py(px(8.))
        .rounded(px(9.))
        .bg(bg_input())
        .border_color(rgba(0xffffff24))
        .text_size(px(13.))
}

/// Single-pass RGBA8888 -> BGRA8888 conversion into a GPUI `RenderImage`
/// (eliminates redundant full-frame clone + second write pass on 1080p/4K sessions).
pub fn rgba_to_render_image(frame: &RgbaFrame) -> Option<Arc<RenderImage>> {
    let expected = (frame.width as usize)
        .checked_mul(frame.height as usize)?
        .checked_mul(4)?;
    if frame.width == 0 || frame.height == 0 || frame.data.len() < expected {
        return None;
    }
    let src = &frame.data[..expected];
    let mut bgra = vec![0u8; expected];
    for (s, d) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(bgra.as_chunks_mut::<4>().0.iter_mut())
    {
        *d = [s[2], s[1], s[0], s[3]];
    }
    let buf: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_raw(frame.width, frame.height, bgra)?;
    let mut frames: SmallVec<[Frame; 1]> = SmallVec::new();
    frames.push(Frame::new(buf));
    Some(Arc::new(RenderImage::new(frames)))
}

/// Decodes an encoded PNG/JPEG data-URL into a GPUI `RenderImage`.
pub fn data_url_to_render_image(data_url: &str) -> Option<Arc<RenderImage>> {
    let b64 = data_url.split_once(',')?.1;
    let bytes = STANDARD.decode(b64).ok()?;
    let dyn_img = image::load_from_memory(&bytes).ok()?;
    let rgba_img = dyn_img.to_rgba8();
    let (w, h) = rgba_img.dimensions();
    let frame = RgbaFrame {
        width: w,
        height: h,
        data: Arc::new(rgba_img.into_raw()),
        seq: 0,
    };
    rgba_to_render_image(&frame)
}

/// Maps a GPUI `Keystroke` into an Apache Guacamole / X11 keysym,
/// honoring Shift-produced uppercase/symbols via `key_char` while keeping Ctrl/Alt/Win combos accurate.
pub fn keystroke_to_x11_keysym(ks: &Keystroke) -> Option<u32> {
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
        return resolve_keysym(&lower);
    }

    // 2. When typing normal text (no Ctrl/Alt/Win held), prefer `key_char` so Shift+a -> 'A' and Shift+1 -> '!'
    let has_cmd_mod = ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform;
    if !has_cmd_mod
        && let Some(ref ch_str) = ks.key_char
        && let Some(ch) = ch_str.chars().next()
        && !ch.is_control()
    {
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
