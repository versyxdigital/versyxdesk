//! Shared pure-Rust QR code matrix encoder & layout helpers for `versyxdesk://pair`
//! (Host Card) and `versyxdesk://companion` (Mobile AI Co-Pilot Companion Bridge).
//!
//! Uses `qrcodegen` (MIT, 0 transitive dependencies, pure Rust) so both Windows GPUI apps
//! (`versyxdesk-host`, `versyxdesk-app`), headless `versyxdesk-server`, and cross-platform
//! mobile builds can encode crisp monochrome QR codes without native/C dependencies.

use crate::desktop::discovery::MAX_PAIRING_URI_BYTES;
use qrcodegen::{QrCode, QrCodeEcc};

/// Standard ISO/IEC 18004 quiet-zone margin (modules on each side) required for reliable scanning.
pub const QR_QUIET_ZONE_MODULES: usize = 4;

/// Compact monochrome QR code boolean module matrix (`true` = dark module, `false` = light).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    pub size: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    /// Width and height of the QR symbol in modules (excluding quiet zone).
    #[inline]
    pub fn size(&self) -> usize {
        self.size
    }

    /// Returns `true` when the module at `(x, y)` is dark, or `false` if light or out of bounds.
    #[inline]
    pub fn module_at(&self, x: usize, y: usize) -> bool {
        if x >= self.size || y >= self.size {
            return false;
        }
        self.modules
            .get(y.saturating_mul(self.size).saturating_add(x))
            .copied()
            .unwrap_or(false)
    }

    /// Merges contiguous horizontal dark modules on each row into `(y, x_start, run_len)` spans
    /// so GPUI canvas renderers issue ~3× fewer `paint_quad` draw calls with crisp pixel edges.
    pub fn dark_row_spans(&self) -> Vec<(usize, usize, usize)> {
        let mut spans = Vec::with_capacity(self.size.saturating_mul(self.size) / 4);
        for y in 0..self.size {
            let row_start = y.saturating_mul(self.size);
            let mut x = 0usize;
            while x < self.size {
                if self.modules.get(row_start + x).copied().unwrap_or(false) {
                    let start = x;
                    while x < self.size
                        && self.modules.get(row_start + x).copied().unwrap_or(false)
                    {
                        x += 1;
                    }
                    spans.push((y, start, x - start));
                } else {
                    x += 1;
                }
            }
        }
        spans
    }

    /// Renders the QR symbol as compact UTF-8 Unicode half-blocks (`█`, `▀`, `▄`, ` `) suitable
    /// for dark terminals (e.g. headless `versyxdesk-server --companion-pair`), including a
    /// standard 4-module light quiet zone on all four sides.
    pub fn render_terminal_utf8(&self) -> String {
        self.render_terminal_utf8_with_quiet_zone(QR_QUIET_ZONE_MODULES)
    }

    /// Renders the QR symbol as compact UTF-8 Unicode half-blocks with an explicit light
    /// quiet-zone border (in modules on each side).
    pub fn render_terminal_utf8_with_quiet_zone(&self, quiet_zone: usize) -> String {
        let total = self.size.saturating_add(quiet_zone.saturating_mul(2));
        if total == 0 {
            return String::new();
        }
        let is_light = |x: usize, y: usize| -> bool {
            if x < quiet_zone
                || y < quiet_zone
                || x >= quiet_zone.saturating_add(self.size)
                || y >= quiet_zone.saturating_add(self.size)
            {
                true
            } else {
                !self.module_at(x - quiet_zone, y - quiet_zone)
            }
        };

        let row_pairs = total.div_ceil(2);
        let mut out = String::with_capacity(row_pairs.saturating_mul(total.saturating_mul(3) + 1));
        for pair in 0..row_pairs {
            if pair > 0 {
                out.push('\n');
            }
            let y_top = pair * 2;
            let y_bot = y_top + 1;
            for x in 0..total {
                let top_light = is_light(x, y_top);
                let bot_light = if y_bot < total {
                    is_light(x, y_bot)
                } else {
                    // Pad trailing odd row with light quiet-zone pixels for clean terminal contrast.
                    true
                };
                let ch = match (top_light, bot_light) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                };
                out.push(ch);
            }
        }
        out
    }
}

/// Encodes a pairing URI or UTF-8 text payload into a crisp monochrome [`QrMatrix`] using
/// Medium (`M`, 15%) error correction. Rejects empty payloads and payloads exceeding
/// [`MAX_PAIRING_URI_BYTES`] (`2048 B`).
pub fn encode_qr_matrix(payload: &str) -> Result<QrMatrix, String> {
    if payload.is_empty() {
        return Err("QR code payload cannot be empty.".into());
    }
    if payload.len() > MAX_PAIRING_URI_BYTES {
        return Err(format!(
            "QR code payload exceeds maximum length of {MAX_PAIRING_URI_BYTES} bytes."
        ));
    }
    let qr = QrCode::encode_text(payload, QrCodeEcc::Medium)
        .map_err(|_| "QR code payload is too long to encode at Medium error correction.".to_string())?;
    let raw_size = qr.size();
    let size = usize::try_from(raw_size)
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| "QR code encoder returned invalid symbol dimensions.".to_string())?;
    let mut modules = Vec::with_capacity(size.saturating_mul(size));
    for y in 0..raw_size {
        for x in 0..raw_size {
            modules.push(qr.get_module(x, y));
        }
    }
    Ok(QrMatrix { size, modules })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_owner_scoped_and_companion_uris_with_exact_span_parity() {
        let fp = "0123456789abcdef".repeat(4);
        let payloads = [
            format!(
                "versyxdesk://pair?host=192.0.2.42&port=4685&name=Studio%20PC&token=VXD-DEMO-1234-ABCD&fp={fp}"
            ),
            format!(
                "versyxdesk://pair?host=198.51.100.7&port=4685&name=Guest%20Link&token=VXD-DEMO-5678-EFGH&fp={fp}&role=support_guest&exp=1900000000"
            ),
            format!(
                "versyxdesk://companion?host=192.0.2.10&port=4686&fp={fp}&token=VXDC-DEMO-9999-AAAA&name=Studio%20Desktop&device=Phone&v=1&tunnel=ssh"
            ),
        ];

        for payload in &payloads {
            let qr = encode_qr_matrix(payload).expect("encode valid pairing URI");
            assert!(qr.size() >= 21, "QR version 1+ must be >= 21 modules");
            assert_eq!(qr.modules.len(), qr.size() * qr.size());
            // Out-of-bounds lookups always return false safely
            assert!(!qr.module_at(qr.size(), 0));
            assert!(!qr.module_at(0, qr.size()));
            assert!(!qr.module_at(usize::MAX, usize::MAX));

            // Reconstruct the full matrix strictly from `dark_row_spans()` and verify 1:1 parity
            let mut reconstructed = vec![false; qr.size() * qr.size()];
            for (y, x_start, run_len) in qr.dark_row_spans() {
                assert!(run_len > 0);
                assert!(y < qr.size());
                assert!(x_start + run_len <= qr.size());
                for x in x_start..(x_start + run_len) {
                    assert!(
                        !reconstructed[y * qr.size() + x],
                        "overlapping dark span at ({x},{y})"
                    );
                    reconstructed[y * qr.size() + x] = true;
                }
            }
            assert_eq!(reconstructed, qr.modules);
            for y in 0..qr.size() {
                for x in 0..qr.size() {
                    assert_eq!(qr.module_at(x, y), reconstructed[y * qr.size() + x]);
                }
            }
            // Every valid QR code has a 7×7 dark finder border at (0,0)
            assert!(qr.module_at(0, 0));
            assert!(qr.module_at(6, 0));
            assert!(qr.module_at(0, 6));
            assert!(qr.module_at(6, 6));
        }
    }

    #[test]
    fn render_terminal_utf8_has_uniform_dimensions_and_clean_quiet_zone() {
        let qr = encode_qr_matrix("versyxdesk://pair?host=192.0.2.1&port=4685&token=VXD-DEMO")
            .expect("encode short URI");
        let rendered = qr.render_terminal_utf8();
        let total = qr.size() + QR_QUIET_ZONE_MODULES * 2;
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(lines.len(), total.div_ceil(2));
        for line in &lines {
            assert_eq!(line.chars().count(), total);
            assert!(line.chars().all(|c| matches!(c, '█' | '▀' | '▄' | ' ')));
        }
        // First two terminal lines cover rows 0..4 (top 4-module quiet zone): all light '█'
        assert!(lines[0].chars().all(|c| c == '█'));
        assert!(lines[1].chars().all(|c| c == '█'));
        // Last line lies strictly in bottom 4-module quiet zone: all light '█'
        assert!(lines.last().unwrap().chars().all(|c| c == '█'));
    }

    #[test]
    fn rejects_empty_and_oversized_payloads() {
        assert!(encode_qr_matrix("").is_err());
        let max_ok = "a".repeat(MAX_PAIRING_URI_BYTES);
        assert!(encode_qr_matrix(&max_ok).is_ok());
        let too_long = "a".repeat(MAX_PAIRING_URI_BYTES + 1);
        assert!(encode_qr_matrix(&too_long).is_err());
    }
}
