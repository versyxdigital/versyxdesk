use std::sync::{Arc, Mutex};
use versyxdesk_core::desktop::terminal_emu::{TerminalEmulator, encode_keystroke_to_vt};

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileTerminalStyleRun {
    pub start_byte: u32,
    pub end_byte: u32,
    pub fg_rgb: u32,
    pub bg_rgb: Option<u32>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileTerminalRow {
    pub text: String,
    pub runs: Vec<MobileTerminalStyleRun>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileTerminalSnapshot {
    pub cols: u16,
    pub rows: u16,
    pub title: Option<String>,
    pub cursor_visible: bool,
    pub cursor_row: Option<u32>,
    pub cursor_col: Option<u32>,
    pub alt_screen_active: bool,
    pub scrollback_len: u32,
    pub total_lines: u32,
    pub visible_rows: Vec<MobileTerminalRow>,
}

/// Pure-Rust VT100/ANSI/UTF-8 terminal screen emulator for VersyxDesk's opt-in ConPTY Integrated
/// Remote Shell on mobile clients (bounded 2,000-line scrollback, 16/256/24-bit SGR, wide glyphs).
#[derive(uniffi::Object)]
pub struct MobileTerminalEmulator {
    inner: Mutex<TerminalEmulator>,
}

#[uniffi::export]
impl MobileTerminalEmulator {
    #[uniffi::constructor]
    pub fn new(cols: u16, rows: u16) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(TerminalEmulator::new(cols, rows)),
        })
    }

    pub fn feed_bytes(&self, bytes: Vec<u8>) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.feed_bytes(&bytes);
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.resize(cols, rows);
    }

    pub fn clear_all(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.clear_all();
    }

    pub fn cols(&self) -> u16 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).cols()
    }

    pub fn rows(&self) -> u16 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).rows()
    }

    pub fn title(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .title()
            .map(ToString::to_string)
    }

    pub fn cursor_visible(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cursor_visible()
    }

    pub fn alt_screen_active(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .alt_screen_active()
    }

    pub fn scrollback_len(&self) -> u32 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .scrollback_len() as u32
    }

    pub fn total_lines(&self) -> u32 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .total_lines() as u32
    }

    /// Captures a complete styled viewport snapshot at `scroll_offset_from_bottom` lines above
    /// live bottom for native SwiftUI/Compose attributed-text rendering.
    pub fn snapshot(&self, scroll_offset_from_bottom: u32) -> MobileTerminalSnapshot {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let offset = scroll_offset_from_bottom as usize;
        let rendered = guard.visible_rows(offset);
        let visible_rows = rendered
            .into_iter()
            .map(|row| MobileTerminalRow {
                text: row.text,
                runs: row
                    .runs
                    .into_iter()
                    .map(|run| {
                        let (fg_rgb, bg_rgb) = run.style.effective_rgb();
                        MobileTerminalStyleRun {
                            start_byte: run.start_byte as u32,
                            end_byte: run.end_byte as u32,
                            fg_rgb,
                            bg_rgb,
                            bold: run.style.bold,
                            dim: run.style.dim,
                            italic: run.style.italic,
                            underline: run.style.underline,
                        }
                    })
                    .collect(),
            })
            .collect();
        let cursor = guard.cursor_in_viewport(offset);
        MobileTerminalSnapshot {
            cols: guard.cols(),
            rows: guard.rows(),
            title: guard.title().map(ToString::to_string),
            cursor_visible: guard.cursor_visible(),
            cursor_row: cursor.map(|(r, _)| r as u32),
            cursor_col: cursor.map(|(_, c)| c as u32),
            alt_screen_active: guard.alt_screen_active(),
            scrollback_len: guard.scrollback_len() as u32,
            total_lines: guard.total_lines() as u32,
            visible_rows,
        }
    }

    pub fn extract_plain_text(&self, max_lines: u32) -> String {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.extract_plain_text(max_lines as usize)
    }
}

/// Encodes a mobile/hardware keyboard press into VT/ANSI bytes suitable for `shell_send_input`.
#[uniffi::export]
pub fn encode_terminal_keystroke(
    key: String,
    key_char: Option<String>,
    ctrl: bool,
    alt: bool,
    shift: bool,
) -> Option<Vec<u8>> {
    encode_keystroke_to_vt(&key, key_char.as_deref(), ctrl, alt, shift)
}
