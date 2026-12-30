//! Focus-isolated docked ConPTY Remote Shell drawer (`versyxdesk-app`).
//!
//! Renders live VT100/ANSI terminal tabs (`PowerShell`, `Windows PowerShell`, `CMD`) from
//! `versyxdesk_core::desktop::terminal_emu::TerminalEmulator` inside an `.occlude()` bottom
//! drawer without disturbing `DesktopFrameView`'s 60 FPS video isolation.

use crate::state::VersyxDeskWorkbench;
use crate::theme;
use crate::{ShellShiftTab, ShellTab, ViewportShiftTab, ViewportTab};
use gpui::{
    AnyElement, Context, Font, FontFeatures, FontStyle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _,
    ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, TextRun, UnderlineStyle, Window, canvas, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};
use std::time::Instant;
use versyxdesk_core::desktop::native_proto::{
    MAX_CONCURRENT_SHELLS_PER_CLIENT, RemoteShellKind, SHELL_MAX_COLS, SHELL_MAX_ROWS,
    SHELL_MIN_COLS, SHELL_MIN_ROWS, TokenRole,
};
use versyxdesk_core::desktop::terminal_emu::{
    CellStyle, TermRenderedRow, TerminalEmulator,
};
use versyxdesk_core::i18n::{MsgKey, ResolvedLanguage, format_integer, t, t_fmt, t_plural};
use versyxdesk_core::types::{HostProtocol, SessionInfo};

pub const SHELL_DRAWER_COMPACT_HEIGHT: f32 = 264.0;
pub const SHELL_DRAWER_EXPANDED_HEIGHT: f32 = 440.0;
pub const SHELL_SURFACE_PAD_X: f32 = 10.0;
pub const SHELL_SURFACE_PAD_Y: f32 = 8.0;
pub const SHELL_CELL_W: f32 = 7.25;
pub const SHELL_CELL_H: f32 = 16.5;
pub const MAX_SHELL_PASTE_BYTES: usize = 1024 * 1024;
pub const SHELL_SCROLL_WHEEL_LINES: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellTabStatus {
    Opening,
    Running,
    Exited {
        exit_code: Option<i32>,
        reason: Option<String>,
    },
    Disconnected(String),
    Error(String),
}

impl ShellTabStatus {
    pub fn is_live(&self) -> bool {
        matches!(self, Self::Opening | Self::Running)
    }

    pub fn localized_summary(&self, lang: ResolvedLanguage) -> String {
        match self {
            Self::Opening => t(lang, MsgKey::ShellStatusOpening).into_owned(),
            Self::Running => t(lang, MsgKey::CommonLive).into_owned(),
            Self::Exited { exit_code, reason } => {
                if let Some(r) = reason.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    r.to_string()
                } else if let Some(code) = exit_code {
                    let code_str = code.to_string();
                    t_fmt(lang, MsgKey::ShellStatusExitedCode, &[("code", code_str.as_str())])
                } else {
                    t(lang, MsgKey::ShellStatusExited).into_owned()
                }
            }
            Self::Disconnected(reason) => {
                t_fmt(lang, MsgKey::ShellStatusDisconnected, &[("reason", reason.as_str())])
            }
            Self::Error(msg) => msg.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RemoteShellTab {
    pub shell_id: u32,
    pub kind: RemoteShellKind,
    pub label: String,
    pub cwd: Option<String>,
    pub initial_cwd: Option<String>,
    pub emu: TerminalEmulator,
    pub status: ShellTabStatus,
    pub scroll_offset: usize,
    pub last_sent_cols: u16,
    pub last_sent_rows: u16,
    pub last_resize_sent_at: Option<Instant>,
    pub lagged_events: u64,
}

#[derive(Debug, Clone, Default)]
pub struct RemoteShellSessionState {
    pub tabs: Vec<RemoteShellTab>,
    pub active_tab_id: Option<u32>,
    pub banner_error: Option<String>,
}

impl RemoteShellSessionState {
    pub fn active_tab(&self) -> Option<&RemoteShellTab> {
        let id = self.active_tab_id?;
        self.tabs.iter().find(|t| t.shell_id == id)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut RemoteShellTab> {
        let id = self.active_tab_id?;
        self.tabs.iter_mut().find(|t| t.shell_id == id)
    }

    pub fn live_tab_count(&self) -> usize {
        self.tabs.iter().filter(|t| t.status.is_live()).count()
    }
}

/// Computes bounded `(cols, rows)` terminal dimensions from measured GPUI logical surface bounds.
pub fn compute_terminal_grid_size(avail_w: f32, avail_h: f32) -> (u16, u16) {
    if !avail_w.is_finite() || !avail_h.is_finite() || avail_w <= 0.0 || avail_h <= 0.0 {
        return (100, 14);
    }
    let usable_w = (avail_w - SHELL_SURFACE_PAD_X * 2.0).max(SHELL_CELL_W * SHELL_MIN_COLS as f32);
    let usable_h = (avail_h - SHELL_SURFACE_PAD_Y * 2.0).max(SHELL_CELL_H * SHELL_MIN_ROWS as f32);
    let cols = (usable_w / SHELL_CELL_W).floor() as u32;
    let rows = (usable_h / SHELL_CELL_H).floor() as u32;
    (
        cols.clamp(u32::from(SHELL_MIN_COLS), u32::from(SHELL_MAX_COLS)) as u16,
        rows.clamp(u32::from(SHELL_MIN_ROWS), u32::from(SHELL_MAX_ROWS)) as u16,
    )
}

/// Normalizes clipboard text for Windows ConPTY stdin:
/// - strips NUL bytes
/// - normalizes `\r\n` and bare `\n` into `\r`
/// - caps cleanly on a UTF-8 character boundary at `MAX_SHELL_PASTE_BYTES` (1 MiB)
pub fn normalize_shell_paste(raw: &str) -> Vec<u8> {
    let mut out = String::with_capacity(raw.len().min(MAX_SHELL_PASTE_BYTES));
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\0' {
            continue;
        }
        let emit = if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            '\r'
        } else if ch == '\n' {
            '\r'
        } else {
            ch
        };
        if out.len() + emit.len_utf8() > MAX_SHELL_PASTE_BYTES {
            break;
        }
        out.push(emit);
    }
    out.into_bytes()
}

/// Converts a 24-bit `0xRRGGBB` terminal color into a GPUI `Hsla` with full opacity.
fn rgb_u32_to_hsla(rgb: u32) -> Hsla {
    rgba(((rgb & 0x00FF_FFFF) << 8) | 0xFF).into()
}

/// Compact East Asian Wide / emoji column width matching `terminal_emu.rs` so block cursor
/// placement aligns cleanly on rows containing CJK / emoji glyphs.
fn display_width(c: char) -> usize {
    let cp = c as u32;
    if cp < 0x20 || (0x7F..0xA0).contains(&cp) {
        return 0;
    }
    if cp < 0x0300 {
        return 1;
    }
    if matches!(
        cp,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200B..=0x200D
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xFEFF
            | 0xE0100..=0xE01EF
    ) {
        return 0;
    }
    if matches!(
        cp,
        0x1100..=0x115F
            | 0x2329..=0x232A
            | 0x2E80..=0x303E
            | 0x3040..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0xA4CF
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    ) {
        return 2;
    }
    1
}

fn cell_style_to_text_run(len: usize, style: CellStyle, cursor_override: Option<bool>) -> TextRun {
    let (fg_rgb, bg_opt) = style.effective_rgb();
    let (color, background_color) = match cursor_override {
        Some(true) => (
            rgba(0x09090bff).into(),
            Some(rgba(0xf2f2f2ff).into()),
        ),
        Some(false) => (
            rgb_u32_to_hsla(fg_rgb),
            Some(rgba(0xffffff38).into()),
        ),
        None => (rgb_u32_to_hsla(fg_rgb), bg_opt.map(rgb_u32_to_hsla)),
    };
    let weight = if style.bold {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::NORMAL
    };
    let font_style = if style.italic {
        FontStyle::Italic
    } else {
        FontStyle::Normal
    };
    let underline = if style.underline {
        Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(color),
            wavy: false,
        })
    } else {
        None
    };

    TextRun {
        len,
        font: Font {
            family: theme::MONO_FONT.into(),
            features: FontFeatures::default(),
            fallbacks: None,
            weight,
            style: font_style,
        },
        color,
        background_color,
        underline,
        strikethrough: None,
    }
}

/// Builds `(text, Vec<TextRun>)` for a rendered terminal row, optionally highlighting a block cursor
/// at display column `cursor_col`. Guarantees that `runs.iter().map(|r| r.len).sum::<usize>() == text.len()`
/// and every run lies on valid UTF-8 boundaries.
pub fn build_terminal_row_runs(
    row: &TermRenderedRow,
    cursor_col: Option<usize>,
    focused: bool,
) -> (String, Vec<TextRun>) {
    // Fast path: no cursor on this row.
    if cursor_col.is_none() {
        let text = if row.text.is_empty() {
            " ".to_string()
        } else {
            row.text.clone()
        };
        if row.runs.is_empty() {
            return (
                text.clone(),
                vec![cell_style_to_text_run(text.len(), CellStyle::default(), None)],
            );
        }
        let mut runs = Vec::with_capacity(row.runs.len());
        let mut pos = 0usize;
        for r in &row.runs {
            let mut start = r.start_byte.clamp(pos, text.len());
            let mut end = r.end_byte.clamp(start, text.len());
            while start < text.len() && !text.is_char_boundary(start) {
                start += 1;
            }
            if end < start {
                end = start;
            }
            while end > start && !text.is_char_boundary(end) {
                end -= 1;
            }
            if start > pos {
                runs.push(cell_style_to_text_run(start - pos, CellStyle::default(), None));
                pos = start;
            }
            if end > start {
                runs.push(cell_style_to_text_run(end - start, r.style, None));
                pos = end;
            }
        }
        if pos < text.len() {
            runs.push(cell_style_to_text_run(text.len() - pos, CellStyle::default(), None));
        }
        if runs.is_empty() {
            runs.push(cell_style_to_text_run(text.len(), CellStyle::default(), None));
        }
        return (text, runs);
    }

    // Cursor path: expand characters with their resolved CellStyle and inject/highlight `cursor_col`.
    let target_col = cursor_col.unwrap_or(0);
    let mut styled_chars: Vec<(char, CellStyle)> = Vec::new();
    let style_at_byte = |b_idx: usize| -> CellStyle {
        row.runs
            .iter()
            .find(|r| b_idx >= r.start_byte && b_idx < r.end_byte)
            .map(|r| r.style)
            .unwrap_or_default()
    };
    let mut cur_col = 0usize;
    for (b_idx, ch) in row.text.char_indices() {
        styled_chars.push((ch, style_at_byte(b_idx)));
        cur_col = cur_col.saturating_add(display_width(ch).max(1));
    }
    // Pad with trailing default spaces up to and including `target_col` so cursor is always visible.
    while cur_col <= target_col {
        styled_chars.push((' ', CellStyle::default()));
        cur_col += 1;
    }

    let mut text = String::with_capacity(styled_chars.len() + 4);
    let mut runs: Vec<TextRun> = Vec::new();
    let mut col = 0usize;
    let mut prev_key: Option<(CellStyle, Option<bool>)> = None;

    for (ch, style) in styled_chars {
        let w = display_width(ch).max(1);
        let is_cursor = target_col >= col && target_col < col + w;
        let cursor_flag = is_cursor.then_some(focused);
        let before = text.len();
        text.push(ch);
        let added = text.len() - before;

        let key = (style, cursor_flag);
        if prev_key == Some(key)
            && let Some(last) = runs.last_mut()
        {
            last.len += added;
        } else {
            runs.push(cell_style_to_text_run(added, style, cursor_flag));
            prev_key = Some(key);
        }
        col += w;
    }

    if text.is_empty() {
        text.push(' ');
        runs.push(cell_style_to_text_run(1, CellStyle::default(), Some(focused)));
    }
    (text, runs)
}

pub fn build_terminal_row_styled_text(
    row: &TermRenderedRow,
    cursor_col: Option<usize>,
    focused: bool,
) -> StyledText {
    let (text, runs) = build_terminal_row_runs(row, cursor_col, focused);
    StyledText::new(text).with_runs(runs)
}

/// Computes the rendered drawer height in logical pixels for the current viewport stage.
pub fn shell_drawer_height(expanded: bool, stage_h: f32) -> f32 {
    let desired = if expanded {
        SHELL_DRAWER_EXPANDED_HEIGHT
    } else {
        SHELL_DRAWER_COMPACT_HEIGHT
    };
    desired.min((stage_h - 48.0).max(168.0))
}

/// Shared layout geometry for the bottom-right Support Chat drawer (used by both `viewport.rs`
/// and `state.rs::viewport_pen_exclusion_rects` so stylus exclusion matches visual bounds 1:1
/// even when stacked above an expanded Remote Shell drawer on short viewports).
/// Returns `(drawer_w, drawer_h, bottom_offset)`.
pub fn support_chat_drawer_layout(
    stage_w: f32,
    stage_h: f32,
    shell_open: bool,
    shell_expanded: bool,
) -> (f32, f32, f32) {
    let drawer_w = (stage_w - 28.0).clamp(240.0, 320.0);
    if !shell_open {
        let drawer_h = (stage_h - 92.0)
            .clamp(150.0, 360.0)
            .min((stage_h - 28.0).max(120.0));
        return (drawer_w, drawer_h, 14.0);
    }
    let raw_bottom = shell_drawer_height(shell_expanded, stage_h) + 22.0;
    let max_h = (stage_h - raw_bottom - 16.0).max(120.0);
    let drawer_h = max_h.min(360.0);
    let bottom_offset = raw_bottom.min((stage_h - drawer_h - 12.0).max(14.0));
    (drawer_w, drawer_h, bottom_offset)
}

/// Renders the docked, focus-isolated ConPTY Remote Shell drawer at the bottom of the viewport stage.
pub fn render_shell_drawer(
    wb: &VersyxDeskWorkbench,
    info: &SessionInfo,
    stage_h: f32,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    if !wb.shell_drawer_open || info.protocol != HostProtocol::Native {
        return None;
    }

    let lang = wb.resolved_language;
    let drawer_h = shell_drawer_height(wb.shell_drawer_expanded, stage_h);
    let shell_state = wb.remote_shells.get(&info.id);
    let tabs: Vec<&RemoteShellTab> = shell_state.map(|s| s.tabs.iter().collect()).unwrap_or_default();
    let active_tab = shell_state.and_then(|s| s.active_tab());
    let live_count = shell_state.map(|s| s.live_tab_count()).unwrap_or(0);
    let banner_err = shell_state.and_then(|s| s.banner_error.clone());
    let is_owner = !matches!(info.token_role, Some(role) if role != TokenRole::Owner);
    let can_open_more = info.connected
        && info.remote_shell_supported
        && is_owner
        && info.remote_shell_allowed
        && live_count < MAX_CONCURRENT_SHELLS_PER_CLIENT;
    let shell_focused = wb.shell_focus.is_focused(window);
    let surface_bounds = wb.shell_surface_bounds.clone();

    let header_title = active_tab
        .and_then(|t| t.emu.title().or(t.cwd.as_deref()))
        .map(str::to_string);

    Some(
        div()
            .id("vp-remote-shell-drawer")
            .occlude()
            .cursor_default()
            .absolute()
            .left(px(12.))
            .right(px(12.))
            .bottom(px(12.))
            .h(px(drawer_h))
            .rounded(px(theme::RADIUS_MD))
            .bg(rgba(0x09090bfa))
            .border_1()
            .border_color(if shell_focused {
                theme::border_strong()
            } else {
                theme::border_hairline()
            })
            .shadow_lg()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if *hovered {
                    this.update_remote_cursor_local_pos(None, cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_action(|_: &ViewportTab, _, cx| cx.stop_propagation())
            .on_action(|_: &ViewportShiftTab, _, cx| cx.stop_propagation())
            // ---------------- HEADER / TAB BAR ----------------
            .child(
                div()
                    .flex_none()
                    .h(px(34.))
                    .w_full()
                    .px(px(8.))
                    .bg(theme::bg_topbar())
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    // Left: Shell icon + Tabs + Launch buttons
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .pr(px(4.))
                                    .child(
                                        Icon::new(IconName::SquareTerminal)
                                            .size(px(13.))
                                            .text_color(if shell_focused {
                                                theme::text_white()
                                            } else {
                                                theme::text_muted()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .whitespace_nowrap()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_primary())
                                            .child(t(lang, MsgKey::ShellTitle).into_owned()),
                                    ),
                            )
                            .children(tabs.iter().map(|tab| {
                                let tid = tab.shell_id;
                                let is_active =
                                    active_tab.is_some_and(|a| a.shell_id == tid);
                                let dot_col = match tab.status {
                                    ShellTabStatus::Running => theme::signal_live(),
                                    ShellTabStatus::Opening | ShellTabStatus::Disconnected(_) => {
                                        theme::amber_400()
                                    }
                                    ShellTabStatus::Error(_) => theme::rose_400(),
                                    ShellTabStatus::Exited { .. } => theme::text_dim(),
                                };
                                let label = tab.label.clone();
                                div()
                                    .id(("shell-tab", tid as usize))
                                    .flex_none()
                                    .h(px(24.))
                                    .px(px(7.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if is_active {
                                        theme::bg_selected()
                                    } else {
                                        theme::bg_card()
                                    })
                                    .border_1()
                                    .border_color(if is_active {
                                        theme::border_strong()
                                    } else {
                                        theme::border_subtle()
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .cursor_pointer()
                                    .hover(|s| {
                                        if is_active {
                                            s
                                        } else {
                                            s.bg(theme::bg_hover())
                                        }
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.select_remote_shell_tab(tid, window, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(px(6.))
                                            .rounded_full()
                                            .bg(dot_col),
                                    )
                                    .child(
                                        div()
                                            .whitespace_nowrap()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .font_weight(if is_active {
                                                FontWeight::MEDIUM
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if is_active {
                                                theme::text_white()
                                            } else {
                                                theme::text_secondary()
                                            })
                                            .child(format!("{label} #{tid}")),
                                    )
                                    .child(
                                        div()
                                            .id(("shell-tab-close", tid as usize))
                                            .flex_none()
                                            .size(px(16.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(theme::text_dim())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::rose_bg())
                                                    .text_color(theme::rose_200())
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.close_remote_shell_tab(tid, window, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child(Icon::new(IconName::Close).size(px(9.5))),
                                    )
                            }))
                            // + PowerShell / + CMD launch buttons
                            .when(can_open_more, |row| {
                                let ps_tip = t(lang, MsgKey::ShellNewPsTip).into_owned();
                                let cmd_tip = t(lang, MsgKey::ShellNewCmdTip).into_owned();
                                row.child(
                                    div()
                                        .id("shell-new-ps")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .h(px(22.))
                                        .px(px(6.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_card())
                                        .border_1()
                                        .border_color(theme::border_subtle())
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_secondary())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_hover())
                                                .text_color(theme::text_white())
                                        })
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(ps_tip.clone()).build(window, cx)
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_remote_shell_tab(
                                                RemoteShellKind::PowerShell,
                                                None,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("+ PS"),
                                )
                                .child(
                                    div()
                                        .id("shell-new-cmd")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .h(px(22.))
                                        .px(px(6.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_card())
                                        .border_1()
                                        .border_color(theme::border_subtle())
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_secondary())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_hover())
                                                .text_color(theme::text_white())
                                        })
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(cmd_tip.clone()).build(window, cx)
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_remote_shell_tab(
                                                RemoteShellKind::Cmd,
                                                None,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("+ CMD"),
                                )
                            })
                            .when_some(header_title, |row, title| {
                                row.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .pl(px(6.))
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_dim())
                                        .child(title),
                                )
                            }),
                    )
                    // Right: Copy / Paste / Clear / Expand / Close controls
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(3.))
                            .when(active_tab.is_some(), |row| {
                                let is_running =
                                    active_tab.is_some_and(|t| t.status == ShellTabStatus::Running);
                                row.child(shell_hdr_btn(
                                    "shell-copy",
                                    t(lang, MsgKey::CommonCopy).into_owned(),
                                    t(lang, MsgKey::ShellCopyTip).into_owned(),
                                    cx.listener(|this, _, _, cx| {
                                        this.copy_active_shell_output(cx);
                                    }),
                                ))
                                .when(is_running, |r| {
                                    r.child(shell_hdr_btn(
                                        "shell-paste",
                                        t(lang, MsgKey::CommonPaste).into_owned(),
                                        t(lang, MsgKey::ShellPasteTip).into_owned(),
                                        cx.listener(|this, _, _, cx| {
                                            this.paste_into_active_shell(cx);
                                        }),
                                    ))
                                })
                                .child(shell_hdr_btn(
                                    "shell-clear",
                                    t(lang, MsgKey::CommonClear).into_owned(),
                                    t(lang, MsgKey::ShellClearTip).into_owned(),
                                    cx.listener(|this, _, window, cx| {
                                        this.clear_active_shell_screen(window, cx);
                                    }),
                                ))
                            })
                            .child(
                                div()
                                    .id("shell-expand-toggle")
                                    .flex_none()
                                    .size(px(22.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(theme::text_muted())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_hover())
                                            .text_color(theme::text_white())
                                    })
                                    .tooltip({
                                        let exp_tip = t(
                                            lang,
                                            if wb.shell_drawer_expanded {
                                                MsgKey::ShellCompactHeightTip
                                            } else {
                                                MsgKey::ShellExpandHeightTip
                                            },
                                        )
                                        .into_owned();
                                        move |window, cx| {
                                            Tooltip::new(exp_tip.clone()).build(window, cx)
                                        }
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.shell_drawer_expanded = !this.shell_drawer_expanded;
                                        cx.notify();
                                    }))
                                    .child(
                                        Icon::new(if wb.shell_drawer_expanded {
                                            IconName::ChevronDown
                                        } else {
                                            IconName::ChevronUp
                                        })
                                        .size(px(12.)),
                                    ),
                            )
                            .child(
                                div()
                                    .id("shell-drawer-close")
                                    .flex_none()
                                    .size(px(22.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(theme::text_muted())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_hover())
                                            .text_color(theme::text_white())
                                    })
                                    .tooltip({
                                        let hide_tip =
                                            t(lang, MsgKey::ShellHideDrawerTip).into_owned();
                                        move |window, cx| {
                                            Tooltip::new(hide_tip.clone()).build(window, cx)
                                        }
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_remote_shell_drawer(window, cx);
                                    }))
                                    .child(Icon::new(IconName::Close).size(px(12.))),
                            ),
                    ),
            )
            // ---------------- BODY ----------------
            .child(
                if !info.connected && active_tab.is_none() {
                    render_shell_notice(
                        lang,
                        t(lang, MsgKey::CommonSessionDisconnected).into_owned(),
                        t(lang, MsgKey::ShellDisconnectedBody).into_owned(),
                        false,
                        None,
                        cx,
                    )
                } else if info.connected && !info.remote_shell_supported && active_tab.is_none() {
                    render_shell_notice(
                        lang,
                        t(lang, MsgKey::CommonHostUpgradeRequired).into_owned(),
                        t(lang, MsgKey::ShellUpgradeBody).into_owned(),
                        false,
                        None,
                        cx,
                    )
                } else if info.connected && !is_owner {
                    render_shell_notice(
                        lang,
                        t(lang, MsgKey::CommonOwnerTokenRequired).into_owned(),
                        t(lang, MsgKey::ShellOwnerOnlyBody).into_owned(),
                        false,
                        None,
                        cx,
                    )
                } else if !info.remote_shell_allowed && active_tab.is_none() {
                    render_shell_notice(
                        lang,
                        t(lang, MsgKey::ShellDisabledTitle).into_owned(),
                        t(lang, MsgKey::ShellDisabledBody).into_owned(),
                        false,
                        None,
                        cx,
                    )
                } else if let Some(tab) = active_tab {
                    let visible_rows = tab.emu.visible_rows(tab.scroll_offset);
                    let cursor_pos = if tab.status == ShellTabStatus::Running {
                        tab.emu.cursor_in_viewport(tab.scroll_offset)
                    } else {
                        None
                    };
                    let tab_scroll_offset = tab.scroll_offset;
                    let tab_status = tab.status.clone();
                    let tab_id = tab.shell_id;
                    let tab_lagged = tab.lagged_events;
                    let show_status_bar = !tab_status.is_live() || tab_lagged > 0 || banner_err.is_some();
                    let can_restart = info.connected
                        && info.remote_shell_supported
                        && is_owner
                        && info.remote_shell_allowed;

                    div()
                        .id("vp-shell-surface")
                        .relative()
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .track_focus(&wb.shell_focus)
                        .key_context("RemoteShell")
                        .cursor_text()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.focus_remote_shell(window, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _, window, cx| {
                                this.focus_remote_shell(window, cx);
                                this.paste_into_active_shell(cx);
                                cx.stop_propagation();
                            }),
                        )
                        .on_action(cx.listener(|this, _: &ShellTab, window, cx| {
                            this.send_active_shell_tab(false, window, cx);
                            cx.stop_propagation();
                        }))
                        .on_action(cx.listener(|this, _: &ShellShiftTab, window, cx| {
                            this.send_active_shell_tab(true, window, cx);
                            cx.stop_propagation();
                        }))
                        .on_key_down(cx.listener(|this, evt: &KeyDownEvent, window, cx| {
                            this.handle_shell_key_down(evt, window, cx);
                        }))
                        .on_key_up(|_, _, cx| cx.stop_propagation())
                        .on_modifiers_changed(|_, _, cx| cx.stop_propagation())
                        .on_scroll(cx.listener(|this, evt: &ScrollEvent, _, cx| {
                            let dy: f32 = match evt.delta {
                                ScrollDelta::Lines(pt) => pt.y,
                                ScrollDelta::Pixels(pt) => {
                                    let py: f32 = pt.y.into();
                                    py / 24.0
                                }
                            };
                            if dy.abs() > 0.01 {
                                let lines = (dy.abs().ceil() as isize)
                                    .max(1)
                                    .saturating_mul(SHELL_SCROLL_WHEEL_LINES as isize);
                                // Positive dy scrolls up into scrollback; negative dy scrolls toward live bottom.
                                let signed = if dy > 0.0 { lines } else { -lines };
                                this.scroll_active_shell_lines(signed, cx);
                            }
                            cx.stop_propagation();
                        }))
                        // Terminal rows viewport (measure canvas lives INSIDE rows viewport so
                        // bottom status bar never inflates computed PTY row count)
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_h(px(0.))
                                .w_full()
                                .px(px(SHELL_SURFACE_PAD_X))
                                .py(px(SHELL_SURFACE_PAD_Y))
                                .flex()
                                .flex_col()
                                .overflow_hidden()
                                .child(
                                    canvas(
                                        move |bounds, window, _| {
                                            let prev = surface_bounds.get().map(|b| b.size);
                                            surface_bounds.set(Some(bounds));
                                            if prev != Some(bounds.size) {
                                                window.refresh();
                                            }
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .children(visible_rows.iter().enumerate().map(|(row_ix, row)| {
                                    let c_col = cursor_pos
                                        .and_then(|(cr, cc)| (cr == row_ix).then_some(cc));
                                    div()
                                        .flex_none()
                                        .w_full()
                                        .h(px(SHELL_CELL_H))
                                        .line_height(px(SHELL_CELL_H))
                                        .text_size(px(12.))
                                        .font_family(theme::MONO_FONT)
                                        .whitespace_nowrap()
                                        .overflow_hidden()
                                        .child(build_terminal_row_styled_text(
                                            row,
                                            c_col,
                                            shell_focused,
                                        ))
                                })),
                        )
                        // Floating "Jump to bottom" pill when viewing scrollback
                        .when(tab_scroll_offset > 0, |surf| {
                            let lines_str = format_integer(lang.locale, tab_scroll_offset as u64);
                            surf.child(
                                div()
                                    .id("shell-jump-bottom")
                                    .whitespace_nowrap()
                                    .absolute()
                                    .right(px(12.))
                                    .bottom(px(if show_status_bar { 36. } else { 10. }))
                                    .px(px(9.))
                                    .py(px(4.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .shadow_md()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_white())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_selected()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.jump_active_shell_to_bottom(window, cx);
                                    }))
                                    .child(t_fmt(
                                        lang,
                                        MsgKey::ShellJumpBottom,
                                        &[("lines", lines_str.as_str())],
                                    )),
                            )
                        })
                        // Bottom status strip for exited/disconnected/error tabs or lag notice
                        .when(show_status_bar, |surf| {
                            let is_err = matches!(
                                tab_status,
                                ShellTabStatus::Error(_) | ShellTabStatus::Disconnected(_)
                            ) || banner_err.is_some();
                            let msg = if let Some(err) = banner_err {
                                err
                            } else if !tab_status.is_live() {
                                tab_status.localized_summary(lang)
                            } else {
                                t_plural(lang, MsgKey::ShellLagTruncated, tab_lagged, &[])
                            };
                            surf.child(
                                div()
                                    .flex_none()
                                    .w_full()
                                    .px(px(10.))
                                    .py(px(5.))
                                    .bg(if is_err {
                                        theme::amber_bg_dark()
                                    } else {
                                        theme::bg_topbar()
                                    })
                                    .border_t_1()
                                    .border_color(if is_err {
                                        theme::amber_border()
                                    } else {
                                        theme::border_subtle()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(if is_err {
                                                theme::amber_200()
                                            } else {
                                                theme::text_secondary()
                                            })
                                            .child(msg),
                                    )
                                    .when(!tab_status.is_live() && can_restart, |bar| {
                                        bar.child(
                                            div()
                                                .id(("shell-restart", tab_id as usize))
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .px(px(8.))
                                                .py(px(2.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::btn_primary_bg())
                                                .border_1()
                                                .border_color(theme::btn_primary_border())
                                                .text_size(px(theme::TEXT_2XS))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::text_white())
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::btn_primary_hover()))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.restart_remote_shell_tab(
                                                        tab_id, window, cx,
                                                    );
                                                }))
                                                .child(t(lang, MsgKey::CommonRestart).into_owned()),
                                        )
                                    }),
                            )
                        })
                        .into_any_element()
                } else {
                    render_shell_notice(
                        lang,
                        t(lang, MsgKey::ShellReadyTitle).into_owned(),
                        t(lang, MsgKey::ShellReadyBody).into_owned(),
                        true,
                        banner_err,
                        cx,
                    )
                },
            )
            .into_any_element(),
    )
}

fn shell_hdr_btn(
    id: &'static str,
    label: String,
    tip: String,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .h(px(22.))
        .px(px(6.))
        .rounded(px(theme::RADIUS_XS))
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .text_size(px(theme::TEXT_2XS))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text_secondary())
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
        .tooltip(move |window, cx| Tooltip::new(SharedString::from(tip.clone())).build(window, cx))
        .on_click(on_click)
        .child(label)
        .into_any_element()
}

fn render_shell_notice(
    lang: ResolvedLanguage,
    title: String,
    body: String,
    show_launch_buttons: bool,
    error_banner: Option<String>,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    div()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .p(px(20.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .child(
            div()
                .text_size(px(theme::TEXT_SM))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_white())
                .child(title),
        )
        .child(
            div()
                .max_w(px(520.))
                .text_center()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_muted())
                .child(body),
        )
        .when_some(error_banner, |col, err| {
            col.child(
                div()
                    .max_w(px(520.))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::amber_bg_dark())
                    .border_1()
                    .border_color(theme::amber_border())
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(theme::amber_200())
                    .child(err),
            )
        })
        .when(show_launch_buttons, |col| {
            col.child(
                div()
                    .pt(px(4.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("shell-empty-launch-ps")
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::btn_primary_bg())
                            .border_1()
                            .border_color(theme::btn_primary_border())
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_white())
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(theme::btn_primary_hover())
                                    .border_color(theme::btn_primary_border_hover())
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_remote_shell_tab(
                                    RemoteShellKind::PowerShell,
                                    None,
                                    window,
                                    cx,
                                );
                            }))
                            .child(t(lang, MsgKey::ShellLaunchPs).into_owned()),
                    )
                    .child(
                        div()
                            .id("shell-empty-launch-cmd")
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_card())
                            .border_1()
                            .border_color(theme::border_hairline())
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(theme::bg_hover())
                                    .text_color(theme::text_white())
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_remote_shell_tab(
                                    RemoteShellKind::Cmd,
                                    None,
                                    window,
                                    cx,
                                );
                            }))
                            .child(t(lang, MsgKey::ShellLaunchCmd).into_owned()),
                    ),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use versyxdesk_core::desktop::terminal_emu::{TermColor, TermStyleRun};

    #[test]
    fn compute_terminal_grid_size_clamps_bounds_and_handles_invalid_inputs() {
        assert_eq!(compute_terminal_grid_size(0.0, 0.0), (100, 14));
        assert_eq!(compute_terminal_grid_size(f32::NAN, 200.0), (100, 14));
        assert_eq!(
            compute_terminal_grid_size(50.0, 40.0),
            (SHELL_MIN_COLS, SHELL_MIN_ROWS)
        );
        assert_eq!(
            compute_terminal_grid_size(20_000.0, 10_000.0),
            (SHELL_MAX_COLS, SHELL_MAX_ROWS)
        );
        let (cols, rows) = compute_terminal_grid_size(900.0, 230.0);
        assert!((110..=130).contains(&cols), "unexpected cols={cols}");
        assert!((11..=14).contains(&rows), "unexpected rows={rows}");
    }

    #[test]
    fn normalize_shell_paste_converts_crlf_strips_nuls_and_caps_utf8_safely() {
        let got = normalize_shell_paste("echo hi\r\nls\nfoo\0bar");
        assert_eq!(got, b"echo hi\rls\rfoobar");

        // Multi-byte UTF-8 sequence straddling MAX_SHELL_PASTE_BYTES stays valid UTF-8.
        let payload = "é".repeat(MAX_SHELL_PASTE_BYTES / 2 + 10);
        let capped = normalize_shell_paste(&payload);
        assert!(capped.len() <= MAX_SHELL_PASTE_BYTES);
        assert!(std::str::from_utf8(&capped).is_ok());
    }

    #[test]
    fn build_terminal_row_runs_covers_exact_utf8_byte_length_with_and_without_cursor() {
        let green = CellStyle {
            fg: TermColor::Ansi(2),
            ..CellStyle::default()
        };
        let text = "PS C:\\> 漢é".to_string();
        let row = TermRenderedRow {
            text: text.clone(),
            runs: vec![
                TermStyleRun {
                    start_byte: 0,
                    end_byte: 7,
                    style: green,
                },
                TermStyleRun {
                    start_byte: 7,
                    end_byte: text.len(),
                    style: CellStyle::default(),
                },
            ],
        };

        let (t0, r0) = build_terminal_row_runs(&row, None, true);
        assert_eq!(t0, text);
        assert_eq!(r0.iter().map(|r| r.len).sum::<usize>(), t0.len());

        // Cursor on multi-byte wide glyph (`漢` sits at column 8..9)
        let (t1, r1) = build_terminal_row_runs(&row, Some(8), true);
        assert_eq!(r1.iter().map(|r| r.len).sum::<usize>(), t1.len());
        assert!(r1.iter().any(|r| r.background_color.is_some()));

        // Cursor past end of trimmed row pads cleanly with spaces
        let (t2, r2) = build_terminal_row_runs(&row, Some(15), false);
        assert_eq!(r2.iter().map(|r| r.len).sum::<usize>(), t2.len());
        assert!(t2.len() > text.len());
        assert!(r2.iter().any(|r| r.background_color.is_some()));

        // Empty row with cursor at col 0
        let empty = TermRenderedRow {
            text: " ".into(),
            runs: Vec::new(),
        };
        let (t3, r3) = build_terminal_row_runs(&empty, Some(0), true);
        assert_eq!(t3, " ");
        assert_eq!(r3.iter().map(|r| r.len).sum::<usize>(), 1);

        // Non-monotonic / out-of-bounds / mid-UTF-8 runs clamp safely without panic
        let malformed = TermRenderedRow {
            text: "é漢".to_string(),
            runs: vec![
                TermStyleRun {
                    start_byte: 1,
                    end_byte: 99,
                    style: green,
                },
                TermStyleRun {
                    start_byte: 0,
                    end_byte: 2,
                    style: CellStyle::default(),
                },
            ],
        };
        let (tm, rm) = build_terminal_row_runs(&malformed, None, true);
        assert_eq!(rm.iter().map(|r| r.len).sum::<usize>(), tm.len());

        // Sub-character run after gap (`1..2` inside `"é漢"` snaps `start=2, end=2`) must advance `pos`
        let sub_char_gap = TermRenderedRow {
            text: "é漢".to_string(),
            runs: vec![TermStyleRun {
                start_byte: 1,
                end_byte: 2,
                style: green,
            }],
        };
        let (ts, rs) = build_terminal_row_runs(&sub_char_gap, None, true);
        assert_eq!(rs.iter().map(|r| r.len).sum::<usize>(), ts.len());

        // Zero-width run after gap (`3..3` inside `"abcdef"`) must also advance `pos` cleanly
        let zero_width_gap = TermRenderedRow {
            text: "abcdef".to_string(),
            runs: vec![TermStyleRun {
                start_byte: 3,
                end_byte: 3,
                style: green,
            }],
        };
        let (tz, rz) = build_terminal_row_runs(&zero_width_gap, None, true);
        assert_eq!(rz.iter().map(|r| r.len).sum::<usize>(), tz.len());
    }

    #[test]
    fn shell_drawer_height_and_stacked_support_chat_stay_within_short_viewports() {
        assert_eq!(shell_drawer_height(false, 900.0), SHELL_DRAWER_COMPACT_HEIGHT);
        assert_eq!(shell_drawer_height(true, 900.0), SHELL_DRAWER_EXPANDED_HEIGHT);
        assert_eq!(shell_drawer_height(true, 300.0), 252.0);
        assert_eq!(shell_drawer_height(true, 150.0), 168.0);

        // On a short 560px stage with expanded shell, Support Chat title bar never clips above y=0.
        let (cw, ch, bottom) = support_chat_drawer_layout(1000.0, 560.0, true, true);
        assert_eq!(cw, 320.0);
        assert!(ch >= 120.0);
        assert!(bottom + ch <= 560.0 - 11.0, "chat top must stay inside stage");

        // On a tall 900px stage with compact shell, Support Chat sits cleanly above the shell drawer.
        let (_, ch2, bottom2) = support_chat_drawer_layout(1000.0, 900.0, true, false);
        assert_eq!(ch2, 360.0);
        assert!(bottom2 >= SHELL_DRAWER_COMPACT_HEIGHT + 20.0);
    }

    #[test]
    fn shell_tab_status_localized_summary_covers_all_states_and_pseudo_locale() {
        let en = ResolvedLanguage::ENGLISH;
        let pseudo = ResolvedLanguage::pseudo();

        assert_eq!(ShellTabStatus::Opening.localized_summary(en), "Starting remote shell…");
        assert!(ShellTabStatus::Opening.localized_summary(pseudo).starts_with('['));
        assert_eq!(ShellTabStatus::Running.localized_summary(en), "Live");
        assert_eq!(
            ShellTabStatus::Exited {
                exit_code: Some(1),
                reason: None,
            }
            .localized_summary(en),
            "Shell exited (code 1)"
        );
        assert!(
            ShellTabStatus::Exited {
                exit_code: Some(42),
                reason: None,
            }
            .localized_summary(pseudo)
            .contains("42")
        );
        assert_eq!(
            ShellTabStatus::Exited {
                exit_code: None,
                reason: None,
            }
            .localized_summary(en),
            "Shell exited"
        );
        assert_eq!(
            ShellTabStatus::Exited {
                exit_code: Some(0),
                reason: Some("closed by host".into()),
            }
            .localized_summary(pseudo),
            "closed by host"
        );
        assert_eq!(
            ShellTabStatus::Disconnected("reset".into()).localized_summary(en),
            "Disconnected: reset"
        );
        assert!(
            ShellTabStatus::Disconnected("reset".into())
                .localized_summary(pseudo)
                .contains("reset")
        );
        assert_eq!(ShellTabStatus::Error("denied".into()).localized_summary(en), "denied");
    }
}
