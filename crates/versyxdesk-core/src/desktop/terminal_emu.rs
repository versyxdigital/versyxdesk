//! Pure-Rust VT100 / ANSI / CSI / OSC terminal screen emulator for VersyxDesk's
//! opt-in ConPTY Integrated Remote Shell.
//!
//! Designed specifically for Windows ConPTY (`powershell.exe`, `pwsh.exe`, `cmd.exe`)
//! output streams:
//! - Bounded O(1)-capped scrollback ring (`MAX_TERMINAL_SCROLLBACK_LINES = 2_000`)
//! - Primary & alternate screen buffers (`CSI ? 1049 h` / `l`, `CSI ? 47 h` / `l`)
//! - Cross-packet UTF-8 incremental decoding (multi-byte codepoints split across `0x49` frames)
//! - Zero-dependency East Asian Wide / emoji (2-column) and combining-mark (0-column) alignment
//! - Full SGR attributes (16-color, 256-color, 24-bit RGB, colon subparameters `4:3` / `38:2::r:g:b`)
//! - Styled row run coalescing for fast GPUI `StyledText` rendering
//! - Keystroke -> VT escape sequence encoder (`encode_keystroke_to_vt`, including Windows `AltGr`)

use crate::desktop::native_proto::{
    SHELL_MAX_COLS, SHELL_MAX_ROWS, SHELL_MIN_COLS, SHELL_MIN_ROWS,
};
use std::collections::VecDeque;

/// Hard cap on retained scrollback lines per remote shell tab (O(1) memory bound).
pub const MAX_TERMINAL_SCROLLBACK_LINES: usize = 2_000;

/// Maximum OSC string bytes buffered while parsing a window title sequence.
const MAX_OSC_BUFFER_BYTES: usize = 512;

/// Maximum CSI parameter groups accepted in a single escape sequence.
const MAX_CSI_PARAMS: usize = 16;

/// Maximum colon-separated subparameters per CSI parameter group.
const MAX_CSI_SUBPARAMS: usize = 8;

/// Terminal color representation supporting default theme fg/bg, 16 ANSI colors,
/// 256-color xterm palette, and 24-bit truecolor RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermColor {
    DefaultFg,
    DefaultBg,
    Ansi(u8),
    Palette256(u8),
    Rgb(u8, u8, u8),
}

impl TermColor {
    /// Resolves this terminal color into an `0xRRGGBB` value tuned for VersyxDesk's
    /// dark monochrome workbench surface (`#09090B` background, `#E4E4E7` foreground).
    pub fn to_rgb_u32(self) -> u32 {
        match self {
            Self::DefaultFg => 0xE4E4E7,
            Self::DefaultBg => 0x09090B,
            Self::Ansi(idx) => ansi_16_rgb(idx),
            Self::Palette256(idx) => xterm_256_rgb(idx),
            Self::Rgb(r, g, b) => ((r as u32) << 16) | ((g as u32) << 8) | (b as u32),
        }
    }
}

fn ansi_16_rgb(idx: u8) -> u32 {
    match idx & 0x0F {
        0 => 0x18181B,  // Black
        1 => 0xF87171,  // Red
        2 => 0x4ADE80,  // Green
        3 => 0xFBBF24,  // Yellow
        4 => 0x60A5FA,  // Blue
        5 => 0xC084FC,  // Magenta
        6 => 0x22D3EE,  // Cyan
        7 => 0xD4D4D8,  // White
        8 => 0x71717A,  // Bright Black (Gray)
        9 => 0xFCA5A5,  // Bright Red
        10 => 0x86EFAC, // Bright Green
        11 => 0xFDE047, // Bright Yellow
        12 => 0x93C5FD, // Bright Blue
        13 => 0xD8B4FE, // Bright Magenta
        14 => 0x67E8F9, // Bright Cyan
        _ => 0xFAFAFA,  // Bright White
    }
}

fn xterm_256_rgb(idx: u8) -> u32 {
    if idx < 16 {
        return ansi_16_rgb(idx);
    }
    if idx >= 232 {
        let gray = 8u32 + (idx as u32 - 232) * 10;
        return (gray << 16) | (gray << 8) | gray;
    }
    let cube = idx - 16;
    let r_idx = cube / 36;
    let g_idx = (cube % 36) / 6;
    let b_idx = cube % 6;
    let scale = |n: u8| -> u32 {
        if n == 0 {
            0
        } else {
            55 + (n as u32) * 40
        }
    };
    (scale(r_idx) << 16) | (scale(g_idx) << 8) | scale(b_idx)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellStyle {
    pub fg: TermColor,
    pub bg: TermColor,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

impl Default for CellStyle {
    fn default() -> Self {
        Self {
            fg: TermColor::DefaultFg,
            bg: TermColor::DefaultBg,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            inverse: false,
        }
    }
}

impl CellStyle {
    /// Returns effective `(fg_rgb, bg_rgb)` accounting for `inverse` and `dim`.
    pub fn effective_rgb(self) -> (u32, Option<u32>) {
        let (fg_c, bg_c) = if self.inverse {
            (self.bg, self.fg)
        } else {
            (self.fg, self.bg)
        };
        let mut fg_rgb = fg_c.to_rgb_u32();
        if self.dim {
            let r = (((fg_rgb >> 16) & 0xFF) * 2) / 3;
            let g = (((fg_rgb >> 8) & 0xFF) * 2) / 3;
            let b = ((fg_rgb & 0xFF) * 2) / 3;
            fg_rgb = (r << 16) | (g << 8) | b;
        }
        let bg_opt = if !self.inverse && bg_c == TermColor::DefaultBg {
            None
        } else {
            Some(bg_c.to_rgb_u32())
        };
        (fg_rgb, bg_opt)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermCell {
    pub ch: char,
    pub style: CellStyle,
    /// `true` for the trailing continuation half of a 2-column East Asian Wide / emoji glyph.
    pub wide_cont: bool,
}

impl Default for TermCell {
    fn default() -> Self {
        Self {
            ch: ' ',
            style: CellStyle::default(),
            wide_cont: false,
        }
    }
}

/// Coalesced UTF-8 byte range sharing a uniform visual style within a rendered terminal line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermStyleRun {
    pub start_byte: usize,
    pub end_byte: usize,
    pub style: CellStyle,
}

/// Single rendered terminal row ready for GPUI `StyledText` presentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermRenderedRow {
    pub text: String,
    pub runs: Vec<TermStyleRun>,
}

#[derive(Debug, Clone)]
struct ScreenState {
    grid: Vec<Vec<TermCell>>,
    cursor_row: usize,
    cursor_col: usize,
    wrap_pending: bool,
    scroll_top: usize,
    scroll_bottom: usize,
    saved_cursor: Option<(usize, usize, CellStyle)>,
}

impl ScreenState {
    fn new(cols: usize, rows: usize) -> Self {
        let grid = vec![vec![TermCell::default(); cols]; rows];
        Self {
            grid,
            cursor_row: 0,
            cursor_col: 0,
            wrap_pending: false,
            scroll_top: 0,
            scroll_bottom: rows.saturating_sub(1),
            saved_cursor: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CsiParam {
    value: u16,
    subparams: Vec<Option<u16>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParseState {
    Ground,
    Escape,
    EscapeIntermediate,
    CsiEntry,
    OscString,
    OscEsc,
    DcsIgnore,
    DcsEsc,
}

/// Stateful pure-Rust VT100/ANSI screen buffer for ConPTY remote shell tabs.
#[derive(Debug, Clone)]
pub struct TerminalEmulator {
    cols: usize,
    rows: usize,
    screen: ScreenState,
    saved_primary: Option<ScreenState>,
    alt_active: bool,
    scrollback: VecDeque<Vec<TermCell>>,
    style: CellStyle,
    cursor_visible: bool,
    title: Option<String>,
    parse_state: ParseState,
    csi_private: Option<u8>,
    csi_intermediate: Option<u8>,
    csi_ignore: bool,
    csi_params: Vec<CsiParam>,
    csi_current: Option<u16>,
    csi_subparams: Vec<Option<u16>>,
    csi_in_subparam: bool,
    osc_buf: Vec<u8>,
    utf8_buf: [u8; 4],
    utf8_len: usize,
    utf8_expected: usize,
}

impl TerminalEmulator {
    pub fn new(cols: u16, rows: u16) -> Self {
        let cols = clamp_cols(cols) as usize;
        let rows = clamp_rows(rows) as usize;
        Self {
            cols,
            rows,
            screen: ScreenState::new(cols, rows),
            saved_primary: None,
            alt_active: false,
            scrollback: VecDeque::new(),
            style: CellStyle::default(),
            cursor_visible: true,
            title: None,
            parse_state: ParseState::Ground,
            csi_private: None,
            csi_intermediate: None,
            csi_ignore: false,
            csi_params: Vec::new(),
            csi_current: None,
            csi_subparams: Vec::new(),
            csi_in_subparam: false,
            osc_buf: Vec::new(),
            utf8_buf: [0; 4],
            utf8_len: 0,
            utf8_expected: 0,
        }
    }

    pub fn cols(&self) -> u16 {
        self.cols as u16
    }

    pub fn rows(&self) -> u16 {
        self.rows as u16
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn cursor_visible(&self) -> bool {
        self.cursor_visible
    }

    pub fn alt_screen_active(&self) -> bool {
        self.alt_active
    }

    pub fn scrollback_len(&self) -> usize {
        if self.alt_active {
            0
        } else {
            self.scrollback.len()
        }
    }

    pub fn total_lines(&self) -> usize {
        self.scrollback_len() + self.rows
    }

    pub fn cursor_position(&self) -> (usize, usize) {
        (self.screen.cursor_row, self.screen.cursor_col)
    }

    /// Resizes the terminal viewport, preserving visible content and clamping cursor/margins.
    pub fn resize(&mut self, new_cols: u16, new_rows: u16) {
        let cols = clamp_cols(new_cols) as usize;
        let rows = clamp_rows(new_rows) as usize;
        if cols == self.cols && rows == self.rows {
            return;
        }
        Self::resize_screen(
            &mut self.screen,
            cols,
            rows,
            !self.alt_active,
            &mut self.scrollback,
        );
        if let Some(ref mut primary) = self.saved_primary {
            Self::resize_screen(primary, cols, rows, true, &mut self.scrollback);
        }
        self.cols = cols;
        self.rows = rows;
    }

    fn resize_screen(
        screen: &mut ScreenState,
        cols: usize,
        rows: usize,
        push_overflow_to_scrollback: bool,
        scrollback: &mut VecDeque<Vec<TermCell>>,
    ) {
        // Push scrolled-off top lines into scrollback BEFORE truncating line widths so
        // simultaneous width+height shrinks preserve original scrolled-off line text.
        if rows < screen.grid.len() {
            let excess = screen.grid.len() - rows;
            let push_from_top = excess.min(screen.cursor_row.saturating_sub(rows.saturating_sub(1)));
            for _ in 0..push_from_top {
                let removed = screen.grid.remove(0);
                if push_overflow_to_scrollback {
                    push_scrollback_line(scrollback, removed);
                }
                screen.cursor_row = screen.cursor_row.saturating_sub(1);
            }
            screen.grid.truncate(rows);
        } else if rows > screen.grid.len() {
            let missing = rows - screen.grid.len();
            for _ in 0..missing {
                screen.grid.push(vec![TermCell::default(); cols]);
            }
        }
        for line in &mut screen.grid {
            line.resize(cols, TermCell::default());
            if let Some(last) = line.last_mut()
                && !last.wide_cont
                && char_display_width(last.ch) == 2
            {
                // Avoid leaving half of a wide glyph at the right border after shrinking width.
                *last = TermCell::default();
            }
        }
        screen.cursor_row = screen.cursor_row.min(rows.saturating_sub(1));
        screen.cursor_col = screen.cursor_col.min(cols.saturating_sub(1));
        screen.wrap_pending = false;
        screen.scroll_top = 0;
        screen.scroll_bottom = rows.saturating_sub(1);
    }

    /// Clears both the active screen and scrollback buffer and resets cursor to home.
    pub fn clear_all(&mut self) {
        self.scrollback.clear();
        for row in &mut self.screen.grid {
            row.fill(TermCell::default());
        }
        self.screen.cursor_row = 0;
        self.screen.cursor_col = 0;
        self.screen.wrap_pending = false;
        self.screen.scroll_top = 0;
        self.screen.scroll_bottom = self.rows.saturating_sub(1);
    }

    /// Feeds raw UTF-8 / VT100 byte chunks received from ConPTY (`0x49 ShellOutput`).
    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.feed_byte(b);
        }
    }

    fn reset_csi_state(&mut self) {
        self.csi_private = None;
        self.csi_intermediate = None;
        self.csi_ignore = false;
        self.csi_params.clear();
        self.csi_current = None;
        self.csi_subparams.clear();
        self.csi_in_subparam = false;
    }

    fn feed_byte(&mut self, b: u8) {
        // Complete or abort any pending multi-byte UTF-8 sequence before handling control bytes.
        if self.utf8_expected > 0 {
            if (b & 0xC0) == 0x80 && self.utf8_len < 4 {
                self.utf8_buf[self.utf8_len] = b;
                self.utf8_len += 1;
                if self.utf8_len == self.utf8_expected {
                    let s = std::str::from_utf8(&self.utf8_buf[..self.utf8_len]).ok();
                    let ch = s.and_then(|st| st.chars().next()).unwrap_or('\u{FFFD}');
                    self.utf8_len = 0;
                    self.utf8_expected = 0;
                    self.put_char(ch);
                }
                return;
            } else {
                // Invalid continuation byte: flush replacement glyph and process current byte normally.
                self.utf8_len = 0;
                self.utf8_expected = 0;
                if self.parse_state == ParseState::Ground {
                    self.put_char('\u{FFFD}');
                }
            }
        }

        // CAN (0x18) and SUB (0x1A) abort any active escape/CSI/OSC/DCS sequence per ECMA-48.
        if matches!(b, 0x18 | 0x1A) && self.parse_state != ParseState::Ground {
            self.reset_csi_state();
            self.osc_buf.clear();
            self.parse_state = ParseState::Ground;
            return;
        }

        match self.parse_state {
            ParseState::Ground => self.handle_ground_byte(b),
            ParseState::Escape => self.handle_escape_byte(b),
            ParseState::EscapeIntermediate => {
                if (0x30..=0x7E).contains(&b) {
                    self.parse_state = ParseState::Ground;
                } else if b == 0x1B {
                    self.parse_state = ParseState::Escape;
                } else if b < 0x20 {
                    self.execute_c0(b);
                }
            }
            ParseState::CsiEntry => self.handle_csi_byte(b),
            ParseState::OscString => self.handle_osc_byte(b),
            ParseState::OscEsc => {
                if b == b'\\' {
                    self.finish_osc();
                } else if b == 0x1B {
                    // Stay in OscEsc for consecutive ESC before `\`
                } else {
                    self.osc_buf.clear();
                    self.parse_state = ParseState::Escape;
                    self.handle_escape_byte(b);
                }
            }
            ParseState::DcsIgnore => {
                if b == 0x1B {
                    self.parse_state = ParseState::DcsEsc;
                } else if b == 0x07 {
                    self.parse_state = ParseState::Ground;
                }
            }
            ParseState::DcsEsc => {
                if b == b'\\' {
                    self.parse_state = ParseState::Ground;
                } else if b == 0x1B {
                    // Consecutive ESC: remain in DcsEsc so `ESC ESC \` terminates DCS cleanly.
                } else {
                    self.parse_state = ParseState::DcsIgnore;
                }
            }
        }
    }

    fn handle_ground_byte(&mut self, b: u8) {
        match b {
            0x1B => {
                self.parse_state = ParseState::Escape;
            }
            0x00..=0x1A | 0x1C..=0x1F => self.execute_c0(b),
            0x20..=0x7E => self.put_char(b as char),
            0x7F => {} // DEL ignored on output
            0xC2..=0xDF => {
                self.utf8_buf[0] = b;
                self.utf8_len = 1;
                self.utf8_expected = 2;
            }
            0xE0..=0xEF => {
                self.utf8_buf[0] = b;
                self.utf8_len = 1;
                self.utf8_expected = 3;
            }
            0xF0..=0xF4 => {
                self.utf8_buf[0] = b;
                self.utf8_len = 1;
                self.utf8_expected = 4;
            }
            _ => {
                // Lone continuation or invalid UTF-8 lead byte
                self.put_char('\u{FFFD}');
            }
        }
    }

    fn execute_c0(&mut self, b: u8) {
        match b {
            0x07 => {} // BEL
            0x08 => {
                // Backspace
                self.screen.wrap_pending = false;
                self.screen.cursor_col = self.screen.cursor_col.saturating_sub(1);
            }
            0x09 => {
                // Horizontal Tab (8-column stops)
                self.screen.wrap_pending = false;
                let next_tab = ((self.screen.cursor_col / 8) + 1) * 8;
                self.screen.cursor_col = next_tab.min(self.cols.saturating_sub(1));
            }
            0x0A..=0x0C => {
                // LF / VT / FF
                self.line_feed();
            }
            0x0D => {
                // CR
                self.screen.wrap_pending = false;
                self.screen.cursor_col = 0;
            }
            _ => {}
        }
    }

    fn handle_escape_byte(&mut self, b: u8) {
        match b {
            0x1B => {
                // Consecutive ESC starts a new escape sequence cleanly.
                self.parse_state = ParseState::Escape;
            }
            b'[' => {
                self.parse_state = ParseState::CsiEntry;
                self.reset_csi_state();
            }
            b']' => {
                self.parse_state = ParseState::OscString;
                self.osc_buf.clear();
            }
            b'P' | b'_' | b'^' => {
                // DCS / APC / PM — safely ignore until ST (`ESC \`)
                self.parse_state = ParseState::DcsIgnore;
            }
            b'7' => {
                self.save_cursor();
                self.parse_state = ParseState::Ground;
            }
            b'8' => {
                self.restore_cursor();
                self.parse_state = ParseState::Ground;
            }
            b'M' => {
                // Reverse Index (RI)
                self.reverse_index();
                self.parse_state = ParseState::Ground;
            }
            b'D' => {
                // Index (IND)
                self.line_feed();
                self.parse_state = ParseState::Ground;
            }
            b'E' => {
                // Next Line (NEL)
                self.screen.cursor_col = 0;
                self.line_feed();
                self.parse_state = ParseState::Ground;
            }
            b'c' => {
                // Full Reset (RIS)
                self.exit_alt_screen(false);
                self.style = CellStyle::default();
                self.cursor_visible = true;
                self.title = None;
                self.screen.saved_cursor = None;
                self.osc_buf.clear();
                self.reset_csi_state();
                self.clear_all();
                self.parse_state = ParseState::Ground;
            }
            0x20..=0x2F => {
                // Charset / intermediate designator (e.g. `ESC ( B`)
                self.parse_state = ParseState::EscapeIntermediate;
            }
            0x00..=0x1F => {
                self.execute_c0(b);
            }
            _ => {
                self.parse_state = ParseState::Ground;
            }
        }
    }

    fn handle_osc_byte(&mut self, b: u8) {
        match b {
            0x07 => self.finish_osc(),
            0x1B => self.parse_state = ParseState::OscEsc,
            _ => {
                if self.osc_buf.len() < MAX_OSC_BUFFER_BYTES {
                    self.osc_buf.push(b);
                }
            }
        }
    }

    fn finish_osc(&mut self) {
        self.parse_state = ParseState::Ground;
        let lossy = String::from_utf8_lossy(&self.osc_buf);
        if let Some((code, body)) = lossy.split_once(';')
            && matches!(code, "0" | "2")
        {
            let clean: String = body
                .chars()
                .filter(|c| {
                    !c.is_control()
                        && !matches!(
                            c,
                            '\u{061C}'
                                | '\u{200E}'
                                | '\u{200F}'
                                | '\u{202A}'..='\u{202E}'
                                | '\u{2066}'..='\u{2069}'
                        )
                })
                .take(120)
                .collect();
            let trimmed = clean.trim();
            self.title = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        self.osc_buf.clear();
    }

    fn finalize_current_csi_param(&mut self) {
        if self.csi_in_subparam {
            if self.csi_subparams.len() < MAX_CSI_SUBPARAMS {
                self.csi_subparams.push(self.csi_current);
            }
            let subs = std::mem::take(&mut self.csi_subparams);
            let value = subs.first().copied().flatten().unwrap_or(0);
            let tail = if subs.len() > 1 {
                subs[1..].to_vec()
            } else {
                Vec::new()
            };
            if self.csi_params.len() < MAX_CSI_PARAMS {
                self.csi_params.push(CsiParam {
                    value,
                    subparams: tail,
                });
            }
        } else if self.csi_params.len() < MAX_CSI_PARAMS {
            self.csi_params.push(CsiParam {
                value: self.csi_current.unwrap_or(0),
                subparams: Vec::new(),
            });
        }
        self.csi_current = None;
        self.csi_in_subparam = false;
        self.csi_subparams.clear();
    }

    fn handle_csi_byte(&mut self, b: u8) {
        match b {
            b'0'..=b'9' => {
                if self.csi_intermediate.is_some() {
                    self.csi_ignore = true;
                } else {
                    let digit = (b - b'0') as u16;
                    let cur = self.csi_current.unwrap_or(0);
                    self.csi_current = Some(cur.saturating_mul(10).saturating_add(digit));
                }
            }
            b':' => {
                if self.csi_intermediate.is_some() {
                    self.csi_ignore = true;
                } else {
                    self.csi_in_subparam = true;
                    if self.csi_subparams.len() < MAX_CSI_SUBPARAMS {
                        self.csi_subparams.push(self.csi_current);
                    }
                    self.csi_current = None;
                }
            }
            b';' => {
                if self.csi_intermediate.is_some() {
                    self.csi_ignore = true;
                } else {
                    self.finalize_current_csi_param();
                }
            }
            b'?' | b'>' | b'=' | b'<' => {
                if self.csi_private.is_none()
                    && self.csi_intermediate.is_none()
                    && self.csi_params.is_empty()
                    && self.csi_current.is_none()
                    && !self.csi_in_subparam
                {
                    self.csi_private = Some(b);
                } else {
                    self.csi_ignore = true;
                }
            }
            0x20..=0x2F => {
                if self.csi_intermediate.is_none() {
                    self.csi_intermediate = Some(b);
                } else {
                    self.csi_ignore = true;
                }
            }
            0x40..=0x7E => {
                if self.csi_current.is_some()
                    || self.csi_in_subparam
                    || !self.csi_params.is_empty()
                {
                    self.finalize_current_csi_param();
                }
                let private = self.csi_private;
                let intermediate = self.csi_intermediate;
                let ignore = self.csi_ignore;
                let params = std::mem::take(&mut self.csi_params);
                self.reset_csi_state();
                self.parse_state = ParseState::Ground;
                if !ignore && intermediate.is_none() {
                    self.dispatch_csi(private, &params, b);
                }
            }
            0x1B => {
                self.reset_csi_state();
                self.parse_state = ParseState::Escape;
            }
            0x00..=0x1F => {
                self.execute_c0(b);
            }
            _ => {
                self.reset_csi_state();
                self.parse_state = ParseState::Ground;
            }
        }
    }

    fn dispatch_csi(&mut self, private: Option<u8>, params: &[CsiParam], final_byte: u8) {
        let param_or = |idx: usize, default: usize| -> usize {
            let v = params.get(idx).map(|p| p.value as usize).unwrap_or(0);
            if v == 0 { default } else { v }
        };

        if private == Some(b'?') {
            match final_byte {
                b'h' => {
                    for p in params {
                        match p.value {
                            25 => self.cursor_visible = true,
                            47 | 1047 => self.enter_alt_screen(false),
                            1049 => self.enter_alt_screen(true),
                            _ => {}
                        }
                    }
                }
                b'l' => {
                    for p in params {
                        match p.value {
                            25 => self.cursor_visible = false,
                            47 | 1047 => self.exit_alt_screen(false),
                            1049 => self.exit_alt_screen(true),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if private.is_some() {
            return;
        }

        match final_byte {
            b'A' => {
                // CUU: Cursor Up
                let n = param_or(0, 1);
                self.screen.wrap_pending = false;
                let min_row = if self.screen.cursor_row >= self.screen.scroll_top {
                    self.screen.scroll_top
                } else {
                    0
                };
                self.screen.cursor_row = self.screen.cursor_row.saturating_sub(n).max(min_row);
            }
            b'B' => {
                // CUD: Cursor Down
                let n = param_or(0, 1);
                self.screen.wrap_pending = false;
                let max_row = if self.screen.cursor_row <= self.screen.scroll_bottom {
                    self.screen.scroll_bottom
                } else {
                    self.rows.saturating_sub(1)
                };
                self.screen.cursor_row = self.screen.cursor_row.saturating_add(n).min(max_row);
            }
            b'C' => {
                // CUF: Cursor Forward
                let n = param_or(0, 1);
                self.screen.wrap_pending = false;
                self.screen.cursor_col = self
                    .screen
                    .cursor_col
                    .saturating_add(n)
                    .min(self.cols.saturating_sub(1));
            }
            b'D' => {
                // CUB: Cursor Back
                let n = param_or(0, 1);
                self.screen.wrap_pending = false;
                self.screen.cursor_col = self.screen.cursor_col.saturating_sub(n);
            }
            b'E' => {
                // CNL: Cursor Next Line
                let n = param_or(0, 1);
                self.screen.wrap_pending = false;
                self.screen.cursor_col = 0;
                self.screen.cursor_row = self
                    .screen
                    .cursor_row
                    .saturating_add(n)
                    .min(self.rows.saturating_sub(1));
            }
            b'F' => {
                // CPL: Cursor Previous Line
                let n = param_or(0, 1);
                self.screen.wrap_pending = false;
                self.screen.cursor_col = 0;
                self.screen.cursor_row = self.screen.cursor_row.saturating_sub(n);
            }
            b'G' | b'`' => {
                // CHA: Cursor Horizontal Absolute (1-based)
                let col = param_or(0, 1).saturating_sub(1);
                self.screen.wrap_pending = false;
                self.screen.cursor_col = col.min(self.cols.saturating_sub(1));
            }
            b'd' => {
                // VPA: Vertical Position Absolute (1-based)
                let row = param_or(0, 1).saturating_sub(1);
                self.screen.wrap_pending = false;
                self.screen.cursor_row = row.min(self.rows.saturating_sub(1));
            }
            b'H' | b'f' => {
                // CUP / HVP: Cursor Position (1-based row;col)
                let row = param_or(0, 1).saturating_sub(1);
                let col = param_or(1, 1).saturating_sub(1);
                self.screen.wrap_pending = false;
                self.screen.cursor_row = row.min(self.rows.saturating_sub(1));
                self.screen.cursor_col = col.min(self.cols.saturating_sub(1));
            }
            b'J' => {
                // ED: Erase in Display (`3` clears scrollback only per xterm/ConPTY)
                self.screen.wrap_pending = false;
                let mode = params.first().map(|p| p.value).unwrap_or(0);
                let blank = self.blank_cell();
                match mode {
                    0 => {
                        let r = self.screen.cursor_row;
                        let c = self.screen.cursor_col;
                        self.clear_overlapping_wide_glyph(r, c);
                        if let Some(row) = self.screen.grid.get_mut(r) {
                            for cell in row.iter_mut().skip(c) {
                                *cell = blank;
                            }
                        }
                        for row in self.screen.grid.iter_mut().skip(r + 1) {
                            row.fill(blank);
                        }
                    }
                    1 => {
                        let r = self.screen.cursor_row;
                        let c = self.screen.cursor_col;
                        self.clear_overlapping_wide_glyph(r, c);
                        for row in self.screen.grid.iter_mut().take(r) {
                            row.fill(blank);
                        }
                        if let Some(row) = self.screen.grid.get_mut(r) {
                            for cell in row.iter_mut().take(c + 1) {
                                *cell = blank;
                            }
                        }
                    }
                    2 => {
                        for row in &mut self.screen.grid {
                            row.fill(blank);
                        }
                    }
                    3 => {
                        self.scrollback.clear();
                    }
                    _ => {}
                }
            }
            b'K' => {
                // EL: Erase in Line
                self.screen.wrap_pending = false;
                let mode = params.first().map(|p| p.value).unwrap_or(0);
                let blank = self.blank_cell();
                let r = self.screen.cursor_row;
                let c = self.screen.cursor_col;
                if matches!(mode, 0 | 1) {
                    self.clear_overlapping_wide_glyph(r, c);
                }
                if let Some(row) = self.screen.grid.get_mut(r) {
                    match mode {
                        0 => {
                            for cell in row.iter_mut().skip(c) {
                                *cell = blank;
                            }
                        }
                        1 => {
                            for cell in row.iter_mut().take(c + 1) {
                                *cell = blank;
                            }
                        }
                        2 => row.fill(blank),
                        _ => {}
                    }
                }
            }
            b'X' => {
                // ECH: Erase Characters (`[c, end_col)`)
                self.screen.wrap_pending = false;
                let n = param_or(0, 1);
                let blank = self.blank_cell();
                let r = self.screen.cursor_row;
                let c = self.screen.cursor_col;
                let end_col = c.saturating_add(n).min(self.cols);
                self.clear_overlapping_wide_glyph(r, c);
                if end_col > c + 1 {
                    self.clear_overlapping_wide_glyph(r, end_col - 1);
                }
                if let Some(row) = self.screen.grid.get_mut(r) {
                    for cell in row.iter_mut().skip(c).take(n) {
                        *cell = blank;
                    }
                }
            }
            b'@' => {
                // ICH: Insert Blank Characters
                self.screen.wrap_pending = false;
                let n = param_or(0, 1).min(self.cols);
                let blank = self.blank_cell();
                let r = self.screen.cursor_row;
                let c = self.screen.cursor_col;
                if let Some(row) = self.screen.grid.get_mut(r)
                    && c < row.len()
                {
                    // If inserting in the middle of a wide glyph (`wide_cont`), clear both halves
                    // so we never shift an orphaned continuation cell right.
                    if row[c].wide_cont {
                        if c > 0 {
                            row[c - 1] = blank;
                        }
                        row[c] = blank;
                    }
                    let len = row.len();
                    let shift = n.min(len - c);
                    row.copy_within(c..len - shift, c + shift);
                    for cell in &mut row[c..c + shift] {
                        *cell = blank;
                    }
                    if let Some(last) = row.last_mut()
                        && !last.wide_cont
                        && char_display_width(last.ch) == 2
                    {
                        *last = blank;
                    }
                }
            }
            b'P' => {
                // DCH: Delete Characters (`[c, del_end)`)
                self.screen.wrap_pending = false;
                let n = param_or(0, 1).min(self.cols);
                let blank = self.blank_cell();
                let r = self.screen.cursor_row;
                let c = self.screen.cursor_col;
                let del_end = c.saturating_add(n).min(self.cols);
                self.clear_overlapping_wide_glyph(r, c);
                if del_end > c + 1 {
                    self.clear_overlapping_wide_glyph(r, del_end - 1);
                }
                if let Some(row) = self.screen.grid.get_mut(r)
                    && c < row.len()
                {
                    let len = row.len();
                    let del = n.min(len - c);
                    row.copy_within(c + del.., c);
                    let tail = len - del;
                    for cell in &mut row[tail..] {
                        *cell = blank;
                    }
                }
            }
            b'L' => {
                // IL: Insert Lines within scroll region (resets cursor_col to 0 per VT102/xterm)
                self.screen.wrap_pending = false;
                let n = param_or(0, 1);
                let r = self.screen.cursor_row;
                if r >= self.screen.scroll_top && r <= self.screen.scroll_bottom {
                    self.screen.cursor_col = 0;
                    let blank = self.blank_cell();
                    let count = n.min(self.screen.scroll_bottom - r + 1);
                    for _ in 0..count {
                        self.screen.grid.remove(self.screen.scroll_bottom);
                        self.screen.grid.insert(r, vec![blank; self.cols]);
                    }
                }
            }
            b'M' => {
                // DL: Delete Lines within scroll region (resets cursor_col to 0 per VT102/xterm)
                self.screen.wrap_pending = false;
                let n = param_or(0, 1);
                let r = self.screen.cursor_row;
                if r >= self.screen.scroll_top && r <= self.screen.scroll_bottom {
                    self.screen.cursor_col = 0;
                    let blank = self.blank_cell();
                    let count = n.min(self.screen.scroll_bottom - r + 1);
                    for _ in 0..count {
                        self.screen.grid.remove(r);
                        self.screen
                            .grid
                            .insert(self.screen.scroll_bottom, vec![blank; self.cols]);
                    }
                }
            }
            b'S' => {
                // SU: Scroll Up
                self.screen.wrap_pending = false;
                let n = param_or(0, 1).min(self.rows);
                for _ in 0..n {
                    self.scroll_region_up();
                }
            }
            b'T' => {
                // SD: Scroll Down
                self.screen.wrap_pending = false;
                let n = param_or(0, 1).min(self.rows);
                for _ in 0..n {
                    self.scroll_region_down();
                }
            }
            b'r' => {
                // DECSTBM: Set Top and Bottom Margins
                let top = param_or(0, 1).saturating_sub(1).min(self.rows.saturating_sub(1));
                let bottom = param_or(1, self.rows)
                    .saturating_sub(1)
                    .min(self.rows.saturating_sub(1));
                if top < bottom {
                    self.screen.scroll_top = top;
                    self.screen.scroll_bottom = bottom;
                } else {
                    self.screen.scroll_top = 0;
                    self.screen.scroll_bottom = self.rows.saturating_sub(1);
                }
                self.screen.cursor_row = 0;
                self.screen.cursor_col = 0;
                self.screen.wrap_pending = false;
            }
            b's' => self.save_cursor(),
            b'u' => self.restore_cursor(),
            b'm' => self.apply_sgr(params),
            _ => {}
        }
    }

    fn apply_sgr(&mut self, params: &[CsiParam]) {
        if params.is_empty() {
            self.style = CellStyle::default();
            return;
        }
        let mut i = 0usize;
        while i < params.len() {
            let p = &params[i];
            match p.value {
                0 => self.style = CellStyle::default(),
                1 => self.style.bold = true,
                2 => self.style.dim = true,
                3 => self.style.italic = true,
                4 => {
                    // Handle colon underline styles (`4:0` off, `4:1..5` on) without triggering SGR 3.
                    let sub = p.subparams.first().copied().flatten();
                    self.style.underline = sub != Some(0);
                }
                7 => self.style.inverse = true,
                22 => {
                    self.style.bold = false;
                    self.style.dim = false;
                }
                23 => self.style.italic = false,
                24 => self.style.underline = false,
                27 => self.style.inverse = false,
                30..=37 => self.style.fg = TermColor::Ansi((p.value - 30) as u8),
                39 => self.style.fg = TermColor::DefaultFg,
                40..=47 => self.style.bg = TermColor::Ansi((p.value - 40) as u8),
                49 => self.style.bg = TermColor::DefaultBg,
                90..=97 => self.style.fg = TermColor::Ansi((p.value - 90 + 8) as u8),
                100..=107 => self.style.bg = TermColor::Ansi((p.value - 100 + 8) as u8),
                38 | 48 => {
                    let is_fg = p.value == 38;
                    if !p.subparams.is_empty() {
                        // ITU T.416 colon form: `38:5:idx`, `38:2:r:g:b`, or `38:2:cs:r:g:b`
                        match p.subparams.first().copied().flatten() {
                            Some(5) => {
                                if let Some(idx) = p.subparams.get(1).copied().flatten() {
                                    let col = TermColor::Palette256(idx.min(255) as u8);
                                    if is_fg {
                                        self.style.fg = col;
                                    } else {
                                        self.style.bg = col;
                                    }
                                }
                            }
                            Some(2) => {
                                let rgb = if p.subparams.len() >= 5 {
                                    // `38:2:colorspace:r:g:b`
                                    Some((
                                        p.subparams[2].unwrap_or(0).min(255) as u8,
                                        p.subparams[3].unwrap_or(0).min(255) as u8,
                                        p.subparams[4].unwrap_or(0).min(255) as u8,
                                    ))
                                } else if p.subparams.len() == 4 {
                                    // `38:2:r:g:b`
                                    Some((
                                        p.subparams[1].unwrap_or(0).min(255) as u8,
                                        p.subparams[2].unwrap_or(0).min(255) as u8,
                                        p.subparams[3].unwrap_or(0).min(255) as u8,
                                    ))
                                } else {
                                    None
                                };
                                if let Some((r, g, b)) = rgb {
                                    let col = TermColor::Rgb(r, g, b);
                                    if is_fg {
                                        self.style.fg = col;
                                    } else {
                                        self.style.bg = col;
                                    }
                                }
                            }
                            _ => {}
                        }
                    } else if let Some(mode_p) = params.get(i + 1) {
                        // Legacy semicolon form: `38;5;idx` or `38;2;r;g;b`
                        if mode_p.value == 5 {
                            if let Some(idx_p) = params.get(i + 2) {
                                let col = TermColor::Palette256(idx_p.value.min(255) as u8);
                                if is_fg {
                                    self.style.fg = col;
                                } else {
                                    self.style.bg = col;
                                }
                                i += 2;
                            } else {
                                break;
                            }
                        } else if mode_p.value == 2 {
                            if let (Some(r), Some(g), Some(b)) =
                                (params.get(i + 2), params.get(i + 3), params.get(i + 4))
                            {
                                let col = TermColor::Rgb(
                                    r.value.min(255) as u8,
                                    g.value.min(255) as u8,
                                    b.value.min(255) as u8,
                                );
                                if is_fg {
                                    self.style.fg = col;
                                } else {
                                    self.style.bg = col;
                                }
                                i += 4;
                            } else {
                                break;
                            }
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn blank_cell(&self) -> TermCell {
        TermCell {
            ch: ' ',
            style: CellStyle {
                fg: TermColor::DefaultFg,
                bg: self.style.bg,
                ..CellStyle::default()
            },
            wide_cont: false,
        }
    }

    fn clear_overlapping_wide_glyph(&mut self, row_idx: usize, col_idx: usize) {
        let blank = self.blank_cell();
        if let Some(row) = self.screen.grid.get_mut(row_idx)
            && let Some(cell) = row.get(col_idx)
        {
            if cell.wide_cont && col_idx > 0 {
                row[col_idx - 1] = blank;
            } else if !cell.wide_cont
                && char_display_width(cell.ch) == 2
                && col_idx + 1 < row.len()
                && row[col_idx + 1].wide_cont
            {
                row[col_idx + 1] = blank;
            }
        }
    }

    fn put_char(&mut self, ch: char) {
        // Drop C0/C1 control chars (including UTF-8 encoded U+0080..=U+009F) and BiDi overrides.
        if ch.is_control()
            || matches!(
                ch,
                '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            )
        {
            return;
        }
        let width = char_display_width(ch);
        if width == 0 {
            // Combining marks / variation selectors do not advance the cursor.
            return;
        }
        if self.screen.wrap_pending {
            self.screen.wrap_pending = false;
            self.screen.cursor_col = 0;
            self.line_feed();
        }
        // If a 2-column glyph starts on the last column, wrap to the next line first.
        if width == 2 && self.screen.cursor_col + 1 >= self.cols {
            let r = self.screen.cursor_row;
            let c = self.screen.cursor_col;
            self.clear_overlapping_wide_glyph(r, c);
            let blank = self.blank_cell();
            if let Some(row) = self.screen.grid.get_mut(r)
                && let Some(cell) = row.get_mut(c)
            {
                *cell = blank;
            }
            self.screen.cursor_col = 0;
            self.line_feed();
        }

        let r = self.screen.cursor_row;
        let c = self.screen.cursor_col;
        self.clear_overlapping_wide_glyph(r, c);
        if width == 2 {
            self.clear_overlapping_wide_glyph(r, c + 1);
        }

        if let Some(row) = self.screen.grid.get_mut(r)
            && let Some(cell) = row.get_mut(c)
        {
            *cell = TermCell {
                ch,
                style: self.style,
                wide_cont: false,
            };
            if width == 2
                && let Some(cont) = row.get_mut(c + 1)
            {
                *cont = TermCell {
                    ch: ' ',
                    style: self.style,
                    wide_cont: true,
                };
            }
        }
        if c + width >= self.cols {
            self.screen.cursor_col = self.cols.saturating_sub(1);
            self.screen.wrap_pending = true;
        } else {
            self.screen.cursor_col = c + width;
        }
    }

    fn line_feed(&mut self) {
        self.screen.wrap_pending = false;
        if self.screen.cursor_row == self.screen.scroll_bottom {
            self.scroll_region_up();
        } else if self.screen.cursor_row + 1 < self.rows {
            self.screen.cursor_row += 1;
        }
    }

    fn reverse_index(&mut self) {
        self.screen.wrap_pending = false;
        if self.screen.cursor_row == self.screen.scroll_top {
            self.scroll_region_down();
        } else {
            self.screen.cursor_row = self.screen.cursor_row.saturating_sub(1);
        }
    }

    fn scroll_region_up(&mut self) {
        let top = self.screen.scroll_top.min(self.rows.saturating_sub(1));
        let bottom = self.screen.scroll_bottom.min(self.rows.saturating_sub(1));
        if top > bottom || self.screen.grid.is_empty() {
            return;
        }
        let removed = self.screen.grid.remove(top);
        if !self.alt_active && top == 0 && bottom == self.rows.saturating_sub(1) {
            push_scrollback_line(&mut self.scrollback, removed);
        }
        self.screen
            .grid
            .insert(bottom, vec![self.blank_cell(); self.cols]);
    }

    fn scroll_region_down(&mut self) {
        let top = self.screen.scroll_top.min(self.rows.saturating_sub(1));
        let bottom = self.screen.scroll_bottom.min(self.rows.saturating_sub(1));
        if top > bottom || self.screen.grid.is_empty() {
            return;
        }
        self.screen.grid.remove(bottom);
        self.screen
            .grid
            .insert(top, vec![self.blank_cell(); self.cols]);
    }

    fn save_cursor(&mut self) {
        self.screen.saved_cursor =
            Some((self.screen.cursor_row, self.screen.cursor_col, self.style));
    }

    fn restore_cursor(&mut self) {
        if let Some((r, c, st)) = self.screen.saved_cursor {
            self.screen.cursor_row = r.min(self.rows.saturating_sub(1));
            self.screen.cursor_col = c.min(self.cols.saturating_sub(1));
            self.screen.wrap_pending = false;
            self.style = st;
        }
    }

    fn enter_alt_screen(&mut self, save_cursor: bool) {
        if self.alt_active {
            return;
        }
        if save_cursor {
            self.save_cursor();
        }
        let prev = std::mem::replace(&mut self.screen, ScreenState::new(self.cols, self.rows));
        self.saved_primary = Some(prev);
        self.alt_active = true;
    }

    fn exit_alt_screen(&mut self, restore_cursor: bool) {
        if !self.alt_active {
            return;
        }
        if let Some(primary) = self.saved_primary.take() {
            self.screen = primary;
            if restore_cursor {
                self.restore_cursor();
            }
        }
        self.alt_active = false;
    }

    /// Returns the `self.rows` visible rendered rows at `scroll_offset_from_bottom` lines above
    /// the live bottom (clamped cleanly to `[0, scrollback_len()]`).
    pub fn visible_rows(&self, scroll_offset_from_bottom: usize) -> Vec<TermRenderedRow> {
        let sb_len = self.scrollback_len();
        let offset = scroll_offset_from_bottom.min(sb_len);
        let start_global = sb_len.saturating_sub(offset);
        let mut out = Vec::with_capacity(self.rows);
        for i in 0..self.rows {
            let global_idx = start_global + i;
            let cells: &[TermCell] = if global_idx < sb_len {
                self.scrollback
                    .get(global_idx)
                    .map(|v| v.as_slice())
                    .unwrap_or(&[])
            } else {
                self.screen
                    .grid
                    .get(global_idx - sb_len)
                    .map(|v| v.as_slice())
                    .unwrap_or(&[])
            };
            out.push(render_cells_row(cells, self.cols));
        }
        out
    }

    /// Returns the cursor `(viewport_row, col)` if the cursor is currently visible in the viewport.
    pub fn cursor_in_viewport(&self, scroll_offset_from_bottom: usize) -> Option<(usize, usize)> {
        if !self.cursor_visible {
            return None;
        }
        let sb_len = self.scrollback_len();
        let offset = scroll_offset_from_bottom.min(sb_len);
        let cursor_viewport_row = self.screen.cursor_row.checked_add(offset)?;
        if cursor_viewport_row < self.rows {
            Some((
                cursor_viewport_row,
                self.screen.cursor_col.min(self.cols.saturating_sub(1)),
            ))
        } else {
            None
        }
    }

    /// Extracts trailing non-empty plain-text terminal history (up to `max_lines`) for Clipboard Copy.
    pub fn extract_plain_text(&self, max_lines: usize) -> String {
        let sb_len = self.scrollback_len();
        let total = sb_len + self.rows;
        let start = total.saturating_sub(max_lines.max(1));
        let mut lines: Vec<String> = Vec::new();
        for global_idx in start..total {
            let cells: &[TermCell] = if global_idx < sb_len {
                self.scrollback
                    .get(global_idx)
                    .map(|v| v.as_slice())
                    .unwrap_or(&[])
            } else {
                self.screen
                    .grid
                    .get(global_idx - sb_len)
                    .map(|v| v.as_slice())
                    .unwrap_or(&[])
            };
            let s: String = cells
                .iter()
                .filter(|c| !c.wide_cont)
                .map(|c| c.ch)
                .collect();
            lines.push(s.trim_end().to_string());
        }
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }
}

/// Compact zero-dependency character cell width (`0` for combining/zero-width/variation selectors,
/// `2` for East Asian Wide & emoji blocks, `1` otherwise) matching Windows ConPTY column stepping.
fn char_display_width(c: char) -> usize {
    let cp = c as u32;
    if cp < 0x20 || (0x7F..0xA0).contains(&cp) {
        return 0;
    }
    if cp < 0x0300 {
        return 1;
    }
    // Combining marks, zero-width joiners/spaces, variation selectors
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
    // East Asian Wide, Fullwidth, Hangul, CJK, and common Emoji blocks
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

fn push_scrollback_line(scrollback: &mut VecDeque<Vec<TermCell>>, line: Vec<TermCell>) {
    if scrollback.len() >= MAX_TERMINAL_SCROLLBACK_LINES {
        scrollback.pop_front();
    }
    scrollback.push_back(line);
}

fn clamp_cols(cols: u16) -> u16 {
    cols.clamp(SHELL_MIN_COLS, SHELL_MAX_COLS)
}

fn clamp_rows(rows: u16) -> u16 {
    rows.clamp(SHELL_MIN_ROWS, SHELL_MAX_ROWS)
}

fn render_cells_row(cells: &[TermCell], cols: usize) -> TermRenderedRow {
    // Trim trailing default-background spaces to avoid unnecessary layout width while keeping
    // explicitly colored background cells (selection bars, status lines, full-width prompts).
    let mut visible_len = cells.len().min(cols);
    // If a wider historical scrollback line was clipped mid-wide-glyph at `cols - 1`, drop the split lead cell.
    if cells.len() > cols
        && visible_len == cols
        && visible_len > 0
        && !cells[visible_len - 1].wide_cont
        && char_display_width(cells[visible_len - 1].ch) == 2
    {
        visible_len -= 1;
    }
    while visible_len > 0 {
        let c = cells[visible_len - 1];
        if !c.wide_cont
            && c.ch == ' '
            && c.style.bg == TermColor::DefaultBg
            && !c.style.inverse
            && !c.style.underline
        {
            visible_len -= 1;
        } else {
            break;
        }
    }

    if visible_len == 0 {
        return TermRenderedRow {
            text: " ".to_string(),
            runs: Vec::new(),
        };
    }

    let mut text = String::with_capacity(visible_len);
    let mut runs: Vec<TermStyleRun> = Vec::new();
    for cell in &cells[..visible_len] {
        if cell.wide_cont {
            continue;
        }
        let start_byte = text.len();
        text.push(cell.ch);
        let end_byte = text.len();
        if let Some(last) = runs.last_mut()
            && last.style == cell.style
        {
            last.end_byte = end_byte;
        } else {
            runs.push(TermStyleRun {
                start_byte,
                end_byte,
                style: cell.style,
            });
        }
    }
    if text.is_empty() {
        text.push(' ');
    }
    TermRenderedRow { text, runs }
}

/// Encodes a GPUI / desktop keystroke into VT100 / xterm escape bytes for Windows ConPTY stdin.
///
/// Handles Windows `AltGr` (`ctrl && alt` with synthesized printable `key_char` on international
/// keyboards such as `\`, `|`, `{`, `}`, `[`, `]`, `@`, `~`, `€`) as well as standard `Ctrl+A..Z`,
/// `Ctrl+Alt+<letter>`, `Alt+<char>`, arrows, function keys, and editing keys.
/// Returns `None` for non-input modifier-only keys or unmapped special keys.
pub fn encode_keystroke_to_vt(
    key: &str,
    key_char: Option<&str>,
    ctrl: bool,
    alt: bool,
    shift: bool,
) -> Option<Vec<u8>> {
    let lower = key.to_ascii_lowercase();
    let xterm_mod = xterm_modifier_code(ctrl, alt, shift);

    // Special named keys first (so Ctrl+Alt+Arrow / Alt+Backspace / Shift+Tab work cleanly)
    let special: Option<Vec<u8>> = match lower.as_str() {
        "enter" | "return" => Some(vec![b'\r']),
        "backspace" => {
            if alt {
                Some(vec![0x1B, 0x7F])
            } else if ctrl {
                Some(vec![0x08])
            } else {
                Some(vec![0x7F])
            }
        }
        "tab" => {
            if shift {
                Some(b"\x1b[Z".to_vec())
            } else {
                Some(vec![b'\t'])
            }
        }
        "escape" => Some(vec![0x1B]),
        "up" => Some(csi_cursor_key(b'A', xterm_mod)),
        "down" => Some(csi_cursor_key(b'B', xterm_mod)),
        "right" => Some(csi_cursor_key(b'C', xterm_mod)),
        "left" => Some(csi_cursor_key(b'D', xterm_mod)),
        "home" => Some(csi_cursor_key(b'H', xterm_mod)),
        "end" => Some(csi_cursor_key(b'F', xterm_mod)),
        "insert" => Some(csi_tilde_key(2, xterm_mod)),
        "delete" => Some(csi_tilde_key(3, xterm_mod)),
        "pageup" => Some(csi_tilde_key(5, xterm_mod)),
        "pagedown" => Some(csi_tilde_key(6, xterm_mod)),
        "f1" => Some(fn_key_ss3(b'P', xterm_mod)),
        "f2" => Some(fn_key_ss3(b'Q', xterm_mod)),
        "f3" => Some(fn_key_ss3(b'R', xterm_mod)),
        "f4" => Some(fn_key_ss3(b'S', xterm_mod)),
        "f5" => Some(csi_tilde_key(15, xterm_mod)),
        "f6" => Some(csi_tilde_key(17, xterm_mod)),
        "f7" => Some(csi_tilde_key(18, xterm_mod)),
        "f8" => Some(csi_tilde_key(19, xterm_mod)),
        "f9" => Some(csi_tilde_key(20, xterm_mod)),
        "f10" => Some(csi_tilde_key(21, xterm_mod)),
        "f11" => Some(csi_tilde_key(23, xterm_mod)),
        "f12" => Some(csi_tilde_key(24, xterm_mod)),
        "space" | " " => {
            if ctrl && !alt {
                Some(vec![0x00])
            } else if alt && !ctrl {
                Some(b"\x1b ".to_vec())
            } else {
                Some(vec![b' '])
            }
        }
        _ => None,
    };
    if special.is_some() {
        return special;
    }

    // Windows AltGr (`ctrl && alt`): emit synthesized printable `key_char` first so European /
    // international keyboards can type `\`, `|`, `{`, `}`, `[`, `]`, `@`, `~`, `€`, etc.
    // Otherwise fall back to ESC + Ctrl byte for US Emacs / PSReadLine `Ctrl+Alt+<letter>`.
    if ctrl && alt {
        if let Some(ch) = key_char
            && !ch.is_empty()
            && !ch.chars().any(|c| c.is_control())
        {
            return Some(ch.as_bytes().to_vec());
        }
        if lower.len() == 1 {
            let b = lower.as_bytes()[0];
            if b.is_ascii_lowercase() {
                return Some(vec![0x1B, b - b'a' + 1]);
            }
        }
        return None;
    }

    // Control chords (`Ctrl+A`..`Ctrl+Z`, `Ctrl+[`, `Ctrl+\`, `Ctrl+]`, `Ctrl+^`, `Ctrl+_`)
    if ctrl && !alt && lower.len() == 1 {
        let b = lower.as_bytes()[0];
        if b.is_ascii_lowercase() {
            return Some(vec![b - b'a' + 1]);
        }
        let ctrl_byte = match b {
            b'[' => Some(0x1B),
            b'\\' => Some(0x1C),
            b']' => Some(0x1D),
            b'^' | b'6' => Some(0x1E),
            b'_' | b'-' => Some(0x1F),
            b'@' | b'2' => Some(0x00),
            _ => None,
        };
        if let Some(cb) = ctrl_byte {
            return Some(vec![cb]);
        }
    }

    // Printable character / text
    let text = key_char
        .filter(|s| !s.is_empty())
        .or_else(|| (key.chars().count() == 1).then_some(key))?;
    if text.chars().any(|c| c.is_control()) {
        return None;
    }
    if alt && !ctrl {
        let mut out = Vec::with_capacity(1 + text.len());
        out.push(0x1B);
        out.extend_from_slice(text.as_bytes());
        return Some(out);
    }
    if !ctrl {
        return Some(text.as_bytes().to_vec());
    }
    None
}

fn xterm_modifier_code(ctrl: bool, alt: bool, shift: bool) -> u8 {
    let mut mask = 0u8;
    if shift {
        mask |= 1;
    }
    if alt {
        mask |= 2;
    }
    if ctrl {
        mask |= 4;
    }
    if mask == 0 { 0 } else { mask + 1 }
}

fn csi_cursor_key(letter: u8, modifier: u8) -> Vec<u8> {
    if modifier == 0 {
        vec![0x1B, b'[', letter]
    } else {
        format!("\x1b[1;{modifier}{}", letter as char).into_bytes()
    }
}

fn csi_tilde_key(code: u8, modifier: u8) -> Vec<u8> {
    if modifier == 0 {
        format!("\x1b[{code}~").into_bytes()
    } else {
        format!("\x1b[{code};{modifier}~").into_bytes()
    }
}

fn fn_key_ss3(letter: u8, modifier: u8) -> Vec<u8> {
    if modifier == 0 {
        vec![0x1B, b'O', letter]
    } else {
        format!("\x1b[1;{modifier}{}", letter as char).into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_text_crlf_and_scrollback_cap() {
        let mut emu = TerminalEmulator::new(40, 5);
        for i in 0..(MAX_TERMINAL_SCROLLBACK_LINES + 50) {
            emu.feed_bytes(format!("line-{i}\r\n").as_bytes());
        }
        assert_eq!(emu.scrollback_len(), MAX_TERMINAL_SCROLLBACK_LINES);
        let rows = emu.visible_rows(0);
        assert_eq!(rows.len(), 5);
        assert!(rows[3].text.contains("line-2049"));
        let plain = emu.extract_plain_text(3);
        assert!(plain.contains("line-2049"));
        assert_eq!(emu.cursor_in_viewport(0), Some((4, 0)));
        // Scrolling up past row 4 hides the live cursor below the viewport.
        assert_eq!(emu.cursor_in_viewport(1), None);
    }

    #[test]
    fn split_utf8_and_wide_emoji_alignment_decode_cleanly() {
        let mut emu = TerminalEmulator::new(40, 5);
        let rocket = "Hi 🚀 OK";
        let bytes = rocket.as_bytes();
        // Split right inside the 4-byte UTF-8 sequence for 🚀
        emu.feed_bytes(&bytes[..5]);
        emu.feed_bytes(&bytes[5..]);
        let rows = emu.visible_rows(0);
        assert_eq!(rows[0].text, "Hi 🚀 OK");
        // "Hi " (3) + 🚀 (2) + " OK" (3) = column 8
        assert_eq!(emu.cursor_position(), (0, 8));

        // Invalid continuation before ESC recovers cleanly and parses ESC sequence
        emu.feed_bytes(b"\xE2\x1b[32mG");
        assert!(emu.visible_rows(0)[0].text.ends_with("\u{FFFD}G"));

        // C1 control U+0085 (0xC2 0x85) and BiDi override U+202E are filtered from grid
        let mut clean_emu = TerminalEmulator::new(30, 5);
        clean_emu.feed_bytes("A\u{0085}\u{202E}B".as_bytes());
        assert_eq!(clean_emu.visible_rows(0)[0].text, "AB");
    }

    #[test]
    fn sgr_colors_colon_subparams_and_osc_st_title_parse() {
        let mut emu = TerminalEmulator::new(60, 5);
        // OSC 2 terminated with ST (`ESC \`), curly underline `4:3` (must NOT set italic!),
        // colon truecolor `38:2::10:20:30`, and 256-color `48;5;200`
        emu.feed_bytes(
            "\x1b]2;PS\u{202E}7\x1b\\\x1b[4:3;38:2::10:20:30mCU\x1b[0m \x1b[48;5;200;7;2mHI\x1b[0m"
                .as_bytes(),
        );
        assert_eq!(emu.title(), Some("PS7"));
        let rows = emu.visible_rows(0);
        assert_eq!(rows[0].text, "CU HI");
        assert!(rows[0].runs[0].style.underline);
        assert!(!rows[0].runs[0].style.italic, "CSI 4:3 m must not set italic");
        assert_eq!(rows[0].runs[0].style.fg, TermColor::Rgb(10, 20, 30));
        assert_eq!(rows[0].runs[2].style.bg, TermColor::Palette256(200));
        assert!(rows[0].runs[2].style.inverse);
        assert!(rows[0].runs[2].style.dim);
        let (fg_rgb, bg_rgb) = rows[0].runs[2].style.effective_rgb();
        assert!(bg_rgb.is_some());
        assert_ne!(fg_rgb, TermColor::DefaultFg.to_rgb_u32());

        // Truncated 38;2 must NOT misinterpret trailing params as bold/red
        let mut trunc_emu = TerminalEmulator::new(40, 5);
        trunc_emu.feed_bytes(b"\x1b[38;2;1;31mX");
        let st = trunc_emu.visible_rows(0)[0].runs[0].style;
        assert!(!st.bold);
        assert_eq!(st.fg, TermColor::DefaultFg);

        // CSI with intermediate bytes (`CSI 1 $ r`, `CSI 2 SP q`) must NOT mis-dispatch as DECSTBM
        let mut int_emu = TerminalEmulator::new(40, 5);
        int_emu.feed_bytes(b"\x1b[3;5H\x1b[1$r\x1b[2 q");
        assert_eq!(int_emu.cursor_position(), (2, 4));
    }

    #[test]
    fn alt_screen_ed3_scroll_regions_editing_dcs_and_resize() {
        let mut emu = TerminalEmulator::new(40, 5);
        for i in 0..8 {
            emu.feed_bytes(format!("row-{i}\r\n").as_bytes());
        }
        assert!(emu.scrollback_len() > 0);
        // `CSI 3 J` clears scrollback ONLY, preserving active screen
        emu.feed_bytes(b"\x1b[3J");
        assert_eq!(emu.scrollback_len(), 0);
        assert!(emu.visible_rows(0)[0].text.starts_with("row-"));

        // `CSI ? 1049 h/l` saves & restores cursor; `CSI ? 47 h/l` does NOT clobber cursor with stale saved cursor
        emu.feed_bytes(b"\x1b[2;4H\x1b7\x1b[4;8H\x1b[?47hALT\x1b[?47l");
        assert!(!emu.alt_screen_active());
        assert_eq!(emu.cursor_position(), (3, 7));
        emu.feed_bytes(b"\x1b[?1049h\x1b[2J\x1b[HALT2\x1b[?1049l");
        assert_eq!(emu.cursor_position(), (3, 7));

        // Double ESC inside DCS terminates cleanly without swallowing subsequent text
        emu.feed_bytes(b"\x1b[1;1H\x1b[2J\x1bPignored\x1b\x1b\\AFTER");
        assert_eq!(emu.visible_rows(0)[0].text, "AFTER");

        // Editing CSI ops: ICH (`@`), DCH (`P`), ECH (`X`), EL (`K`), IL (`L`), DL (`M`), DECSTBM (`r`)
        emu.feed_bytes(b"\x1b[1;1H\x1b[2JABCDEF\x1b[1;3H\x1b[2@\x1b[1;3H\x1b[2P\x1b[1;5H\x1b[1X");
        assert_eq!(emu.visible_rows(0)[0].text, "ABCD F");

        // Simultaneous width+height resize preserves original scrolled-off width
        let mut r_emu = TerminalEmulator::new(40, 6);
        r_emu.feed_bytes(b"012345678901234567890123456789\r\n\r\n\r\n\r\n\r\nbottom");
        r_emu.resize(20, 5);
        assert_eq!(r_emu.scrollback_len(), 1);
        assert_eq!(r_emu.visible_rows(1)[0].text.len(), 20);
        assert!(r_emu.extract_plain_text(10).contains("012345678901234567890123456789"));

        // `ESC c` full reset clears title, screen, and scrollback
        r_emu.feed_bytes(b"\x1b]0;Temp\x07\x1bc");
        assert_eq!(r_emu.title(), None);
        assert_eq!(r_emu.scrollback_len(), 0);
        assert_eq!(r_emu.cursor_position(), (0, 0));
    }

    #[test]
    fn wide_glyph_boundaries_across_ech_ich_dch_el_scrollback_and_alt_resize() {
        // 1. ECH (`CSI X`) before wide glyph keeps wide glyph intact; stopping on lead clears continuation
        let mut e1 = TerminalEmulator::new(20, 5);
        e1.feed_bytes("AB🚀C".as_bytes());
        e1.feed_bytes(b"\x1b[1;2H\x1b[1X"); // erase 'B' only
        assert_eq!(e1.visible_rows(0)[0].text, "A 🚀C");
        e1.feed_bytes(b"\x1b[1;2H\x1b[2X"); // erase ' ' and lead of 🚀 -> clears cont too
        assert_eq!(e1.visible_rows(0)[0].text, "A   C");

        // 2. DCH (`CSI P`) before wide glyph shifts 🚀 intact; deleting through lead clears continuation
        let mut e2 = TerminalEmulator::new(20, 5);
        e2.feed_bytes("AB🚀C".as_bytes());
        e2.feed_bytes(b"\x1b[1;2H\x1b[1P"); // delete 'B'
        assert_eq!(e2.visible_rows(0)[0].text, "A🚀C");
        let mut e2b = TerminalEmulator::new(20, 5);
        e2b.feed_bytes("AB🚀C".as_bytes());
        e2b.feed_bytes(b"\x1b[1;2H\x1b[2P"); // delete 'B' and lead of 🚀
        assert_eq!(e2b.visible_rows(0)[0].text, "A C");

        // 3. ICH (`CSI @`) at lead of wide glyph shifts 🚀 intact; inside wide_cont clears both halves
        let mut e3 = TerminalEmulator::new(20, 5);
        e3.feed_bytes("AB🚀C".as_bytes());
        e3.feed_bytes(b"\x1b[1;3H\x1b[1@"); // col 2 is lead of 🚀
        assert_eq!(e3.visible_rows(0)[0].text, "AB 🚀C");
        let mut e3b = TerminalEmulator::new(20, 5);
        e3b.feed_bytes("AB🚀C".as_bytes());
        e3b.feed_bytes(b"\x1b[1;4H\x1b[1@"); // col 3 is wide_cont of 🚀 -> clears cols 2..4, inserts 1 blank -> C at col 5
        assert_eq!(e3b.visible_rows(0)[0].text, "AB   C");

        // 4. EL (`CSI 0 K`) starting on wide_cont clears lead cell too
        let mut e4 = TerminalEmulator::new(20, 5);
        e4.feed_bytes("AB🚀C".as_bytes());
        e4.feed_bytes(b"\x1b[1;4H\x1b[0K");
        assert_eq!(e4.visible_rows(0)[0].text, "AB");

        // 5. Clipped wide glyph at right border of historical wider scrollback line drops split lead
        let mut e5 = TerminalEmulator::new(30, 5);
        e5.feed_bytes("0123456789012345678🚀Z\r\n\r\n\r\n\r\n\r\nnow".as_bytes());
        e5.resize(20, 5); // col 19 was lead of 🚀 in scrollback
        assert_eq!(e5.visible_rows(1)[0].text, "0123456789012345678");

        // 6. Resizing height while inside alt screen preserves primary scrollback without leaking alt lines
        let mut e6 = TerminalEmulator::new(30, 6);
        e6.feed_bytes(b"p0\r\np1\r\np2\r\np3\r\np4\r\np5");
        e6.feed_bytes(b"\x1b[?1049hALT-LINE");
        e6.resize(30, 5);
        assert_eq!(e6.scrollback_len(), 0);
        e6.feed_bytes(b"\x1b[?1049l");
        assert_eq!(e6.scrollback_len(), 1);
        assert_eq!(e6.visible_rows(1)[0].text, "p0");
        assert!(!e6.extract_plain_text(20).contains("ALT-LINE"));
    }

    #[test]
    fn keystroke_encoder_handles_altgr_ctrl_alt_arrows_fn_keys_and_text() {
        // Windows AltGr (ctrl=true, alt=true) on international keyboards types `\`, `|`, `{`, `€`
        assert_eq!(
            encode_keystroke_to_vt("ß", Some("\\"), true, true, false),
            Some(b"\\".to_vec())
        );
        assert_eq!(
            encode_keystroke_to_vt("e", Some("€"), true, true, false),
            Some("€".as_bytes().to_vec())
        );
        // US layout Ctrl+Alt+f (no printable key_char) emits ESC + Ctrl-F
        assert_eq!(
            encode_keystroke_to_vt("f", None, true, true, false),
            Some(vec![0x1B, 0x06])
        );
        assert_eq!(
            encode_keystroke_to_vt("c", Some("c"), true, false, false),
            Some(vec![0x03])
        );
        assert_eq!(
            encode_keystroke_to_vt(" ", Some(" "), true, false, false),
            Some(vec![0x00])
        );
        assert_eq!(
            encode_keystroke_to_vt("b", Some("b"), false, true, false),
            Some(b"\x1bb".to_vec())
        );
        assert_eq!(
            encode_keystroke_to_vt("right", None, true, false, false),
            Some(b"\x1b[1;5C".to_vec())
        );
        assert_eq!(
            encode_keystroke_to_vt("f1", None, false, false, false),
            Some(b"\x1bOP".to_vec())
        );
        assert_eq!(
            encode_keystroke_to_vt("pageup", None, false, false, false),
            Some(b"\x1b[5~".to_vec())
        );
        assert_eq!(
            encode_keystroke_to_vt("tab", None, false, false, true),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(
            encode_keystroke_to_vt("enter", None, false, false, false),
            Some(vec![b'\r'])
        );
        assert_eq!(
            encode_keystroke_to_vt("a", Some("A"), false, false, true),
            Some(b"A".to_vec())
        );
        // Modifier-only or control-smuggled strings return None
        assert_eq!(encode_keystroke_to_vt("shift", None, false, false, true), None);
        assert_eq!(
            encode_keystroke_to_vt("x", Some("a\x03b"), false, false, false),
            None
        );
    }
}
