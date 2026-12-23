use crate::desktop::ssh_tunnel::connect_host_transport;
use crate::types::{HostConfig, RgbaFrame};
use des::Des;
use des::cipher::{BlockEncrypt, KeyInit, generic_array::GenericArray};
use flate2::{Decompress, FlushDecompress, Status};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

const MAX_RECT_BYTES: usize = 64 * 1024 * 1024;
const MAX_ZLIB_UNCOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_CURSOR_BYTES: usize = 16 * 1024 * 1024;
const MAX_RRE_SUBRECTS: u32 = 65_536;
const MAX_VNC_CLIPBOARD_BYTES: usize = 1024 * 1024;
const VNC_EVENT_CHANNEL_CAPACITY: usize = 4;

const ENC_RAW: i32 = 0;
const ENC_COPY_RECT: i32 = 1;
const ENC_RRE: i32 = 2;
const ENC_HEXTILE: i32 = 5;
const ENC_ZLIB: i32 = 6;
const ENC_TIGHT: i32 = 7;
const ENC_ZRLE: i32 = 16;
const ENC_TIGHT_JPEG_Q7: i32 = -25; // -32 + 7
const ENC_TIGHT_COMP_6: i32 = -250; // -256 + 6
const ENC_DESKTOP_SIZE: i32 = -223;
const ENC_LAST_RECT: i32 = -224;
const ENC_RICH_CURSOR: i32 = -239;
const ENC_EXTENDED_DESKTOP_SIZE: i32 = -308;

#[derive(Debug, Clone)]
pub enum DirectVncEvent {
    Ready {
        width: u32,
        height: u32,
        name: String,
    },
    Frame(Arc<RgbaFrame>),
    Resize {
        width: u32,
        height: u32,
    },
    Clipboard(String),
    Error(String),
    Closed,
}

#[derive(Debug)]
enum VncOutbound {
    Mouse { x: u16, y: u16, mask: u8 },
    Key { pressed: bool, keysym: u32 },
    Clipboard(String),
    Resize { width: u16, height: u16 },
    FramebufferUpdateRequest { incremental: bool, x: u16, y: u16, w: u16, h: u16 },
    Close,
}

#[derive(Clone)]
pub struct DirectVncHandle {
    tx: mpsc::UnboundedSender<VncOutbound>,
    shutdown_tx: watch::Sender<bool>,
}

impl DirectVncHandle {
    pub fn send_mouse(&self, x: i32, y: i32, mask: u32) {
        let _ = self.tx.send(VncOutbound::Mouse {
            x: x.clamp(0, u16::MAX as i32) as u16,
            y: y.clamp(0, u16::MAX as i32) as u16,
            mask: (mask & 0xFF) as u8,
        });
    }

    pub fn send_key(&self, keysym: u32, pressed: bool) {
        let _ = self.tx.send(VncOutbound::Key { pressed, keysym });
    }

    pub fn send_clipboard(&self, text: &str) {
        let _ = self.tx.send(VncOutbound::Clipboard(text.to_string()));
    }

    pub fn send_resize(&self, width: u32, height: u32) {
        let _ = self.tx.send(VncOutbound::Resize {
            width: width.clamp(320, 4096) as u16,
            height: height.clamp(240, 4096) as u16,
        });
    }

    pub fn close(&self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.tx.send(VncOutbound::Close);
    }
}

/// Encrypts a 16-byte RFB VNCAuth challenge per RFC 6143 Section 7.2.2 (security type 2).
///
/// Legacy VNC servers mandate 56-bit DES-ECB with bit-reversed password bytes truncated or
/// zero-padded to 8 bytes. VersyxDesk's primary Versyx Native v2 protocol uses strict TLS 1.3
/// with mutual channel-bound HMAC-SHA256 instead; this helper exists solely for Direct VNC
/// backwards compatibility.
pub fn vnc_auth_encrypt_challenge(password: &str, challenge: &[u8; 16]) -> [u8; 16] {
    let pw_bytes = password.as_bytes();
    let mut key: [u8; 8] = std::array::from_fn(|i| {
        pw_bytes.get(i).copied().unwrap_or_default().reverse_bits()
    });
    let cipher = Des::new_from_slice(&key).expect("8-byte DES key is always valid");
    // Scrub temporary key bytes from stack frame immediately after key schedule expansion.
    for slot in &mut key {
        // SAFETY: `slot` is a valid, aligned, exclusively borrowed mutable reference to a `u8`.
        unsafe { std::ptr::write_volatile(slot, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);

    let mut out = [0u8; 16];
    let mut b1 = GenericArray::clone_from_slice(&challenge[0..8]);
    let mut b2 = GenericArray::clone_from_slice(&challenge[8..16]);
    cipher.encrypt_block(&mut b1);
    cipher.encrypt_block(&mut b2);
    out[0..8].copy_from_slice(&b1);
    out[8..16].copy_from_slice(&b2);
    out
}

/// Fast TCP probe to check if a Direct VNC / Direct RDP port is reachable.
pub async fn probe_direct_tcp(host: &str, port: u16, timeout_ms: u64) -> (bool, Option<u64>, Option<String>) {
    let started = std::time::Instant::now();
    match tokio::time::timeout(Duration::from_millis(timeout_ms), TcpStream::connect((host, port))).await {
        Ok(Ok(stream)) => {
            drop(stream);
            (true, Some(started.elapsed().as_millis() as u64), None)
        }
        Ok(Err(e)) => (false, None, Some(e.to_string())),
        Err(_) => (false, None, Some(format!("Timed out connecting to {host}:{port}"))),
    }
}

pub fn connect_direct_vnc(host: HostConfig) -> (DirectVncHandle, mpsc::Receiver<DirectVncEvent>) {
    let (out_tx, out_rx) = mpsc::unbounded_channel::<VncOutbound>();
    let (ev_tx, ev_rx) = mpsc::channel::<DirectVncEvent>(VNC_EVENT_CHANNEL_CAPACITY);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let handle = DirectVncHandle {
        tx: out_tx.clone(),
        shutdown_tx: shutdown_tx.clone(),
    };

    tokio::spawn(async move {
        if let Err(err) = run_vnc_session(host, out_tx, out_rx, ev_tx.clone(), shutdown_tx, shutdown_rx).await {
            let _ = ev_tx.send(DirectVncEvent::Error(err)).await;
        }
        let _ = ev_tx.send(DirectVncEvent::Closed).await;
    });

    (handle, ev_rx)
}

async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

struct VncCanvas {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    frame_seq: u64,
}

impl VncCanvas {
    fn new(width: u32, height: u32) -> Self {
        let w = width.clamp(1, 4096);
        let h = height.clamp(1, 4096);
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Self {
            width: w,
            height: h,
            rgba,
            frame_seq: 0,
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        let w = width.clamp(1, 4096);
        let h = height.clamp(1, 4096);
        if self.width == w && self.height == h {
            return;
        }
        let mut next = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in next.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        let copy_w = self.width.min(w) as usize;
        let copy_h = self.height.min(h) as usize;
        for row in 0..copy_h {
            let src_off = row * (self.width as usize) * 4;
            let dst_off = row * (w as usize) * 4;
            next[dst_off..dst_off + copy_w * 4]
                .copy_from_slice(&self.rgba[src_off..src_off + copy_w * 4]);
        }
        self.width = w;
        self.height = h;
        self.rgba = next;
    }

    #[inline]
    fn put_rgb(&mut self, x: u32, y: u32, r: u8, g: u8, b: u8) {
        if x < self.width && y < self.height {
            let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
            self.rgba[idx] = r;
            self.rgba[idx + 1] = g;
            self.rgba[idx + 2] = b;
            self.rgba[idx + 3] = 255;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_rect_rgb(&mut self, x: u32, y: u32, w: u32, h: u32, r: u8, g: u8, b: u8) {
        let x0 = x.min(self.width);
        let y0 = y.min(self.height);
        let x1 = x.saturating_add(w).min(self.width);
        let y1 = y.saturating_add(h).min(self.height);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let px = [r, g, b, 255];
        for row in y0..y1 {
            let start = ((row as usize) * (self.width as usize) + (x0 as usize)) * 4;
            let end = ((row as usize) * (self.width as usize) + (x1 as usize)) * 4;
            for dst in self.rgba[start..end].as_chunks_mut::<4>().0 {
                *dst = px;
            }
        }
    }

    /// Blit 32-bit BGRX (little-endian: [B, G, R, X]) pixels into (x, y, w, h).
    fn blit_bgrx(&mut self, x: u32, y: u32, w: u32, h: u32, src: &[u8]) {
        if w == 0 || h == 0 {
            return;
        }
        let copy_w = w.min(self.width.saturating_sub(x)) as usize;
        let copy_h = h.min(self.height.saturating_sub(y)) as usize;
        let src_stride = (w as usize) * 4;
        for row in 0..copy_h {
            let src_row_off = row * src_stride;
            let dst_row_off = (((y as usize) + row) * (self.width as usize) + (x as usize)) * 4;
            if src_row_off + copy_w * 4 > src.len() {
                break;
            }
            let src_slice = &src[src_row_off..src_row_off + copy_w * 4];
            let dst_slice = &mut self.rgba[dst_row_off..dst_row_off + copy_w * 4];
            for (s, d) in src_slice
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst_slice.as_chunks_mut::<4>().0.iter_mut())
            {
                d[0] = s[2]; // R
                d[1] = s[1]; // G
                d[2] = s[0]; // B
                d[3] = 255;
            }
        }
    }

    /// Blit 24-bit RGB ([R, G, B]) pixels (used by Tight TPIXEL and JPEG) into (x, y, w, h)
    /// with an explicit source row width `src_width` (handles JPEG buffers wider than `w`).
    fn blit_rgb24(&mut self, x: u32, y: u32, w: u32, h: u32, src_width: u32, src: &[u8]) {
        if w == 0 || h == 0 || src_width == 0 {
            return;
        }
        let copy_w = w.min(src_width).min(self.width.saturating_sub(x)) as usize;
        let copy_h = h.min(self.height.saturating_sub(y)) as usize;
        let src_stride = (src_width as usize) * 3;
        for row in 0..copy_h {
            let src_row_off = row * src_stride;
            let dst_row_off = (((y as usize) + row) * (self.width as usize) + (x as usize)) * 4;
            if src_row_off + copy_w * 3 > src.len() {
                break;
            }
            let src_slice = &src[src_row_off..src_row_off + copy_w * 3];
            let dst_slice = &mut self.rgba[dst_row_off..dst_row_off + copy_w * 4];
            for (s, d) in src_slice
                .as_chunks::<3>()
                .0
                .iter()
                .zip(dst_slice.as_chunks_mut::<4>().0.iter_mut())
            {
                d[0] = s[0];
                d[1] = s[1];
                d[2] = s[2];
                d[3] = 255;
            }
        }
    }

    /// Blit 32-bit RGBA ([R, G, B, A]) pixels into (x, y, w, h) with an explicit `src_width`.
    fn blit_rgba(&mut self, x: u32, y: u32, w: u32, h: u32, src_width: u32, src: &[u8]) {
        if w == 0 || h == 0 || src_width == 0 {
            return;
        }
        let copy_w = w.min(src_width).min(self.width.saturating_sub(x)) as usize;
        let copy_h = h.min(self.height.saturating_sub(y)) as usize;
        let src_stride = (src_width as usize) * 4;
        let copy_bytes = copy_w * 4;
        for row in 0..copy_h {
            let src_row_off = row * src_stride;
            let dst_row_off = (((y as usize) + row) * (self.width as usize) + (x as usize)) * 4;
            if src_row_off + copy_bytes > src.len() || dst_row_off + copy_bytes > self.rgba.len() {
                break;
            }
            self.rgba[dst_row_off..dst_row_off + copy_bytes]
                .copy_from_slice(&src[src_row_off..src_row_off + copy_bytes]);
        }
    }

    /// Zero-allocation overlapping CopyRect blit within the framebuffer.
    fn copy_rect(&mut self, src_x: u32, src_y: u32, dst_x: u32, dst_y: u32, w: u32, h: u32) {
        if w == 0 || h == 0 || (src_x == dst_x && src_y == dst_y) {
            return;
        }
        let cw = w
            .min(self.width.saturating_sub(src_x))
            .min(self.width.saturating_sub(dst_x)) as usize;
        let ch = h
            .min(self.height.saturating_sub(src_y))
            .min(self.height.saturating_sub(dst_y)) as usize;
        if cw == 0 || ch == 0 {
            return;
        }
        let stride = (self.width as usize) * 4;
        let row_bytes = cw * 4;
        if dst_y > src_y {
            for row in (0..ch).rev() {
                let src_off = ((src_y as usize) + row) * stride + (src_x as usize) * 4;
                let dst_off = ((dst_y as usize) + row) * stride + (dst_x as usize) * 4;
                self.rgba.copy_within(src_off..src_off + row_bytes, dst_off);
            }
        } else {
            // Covers both dst_y < src_y (top-to-bottom) and dst_y == src_y (memmove via copy_within).
            for row in 0..ch {
                let src_off = ((src_y as usize) + row) * stride + (src_x as usize) * 4;
                let dst_off = ((dst_y as usize) + row) * stride + (dst_x as usize) * 4;
                self.rgba.copy_within(src_off..src_off + row_bytes, dst_off);
            }
        }
    }

    fn snapshot(&mut self) -> Arc<RgbaFrame> {
        self.frame_seq += 1;
        Arc::new(RgbaFrame {
            width: self.width,
            height: self.height,
            data: Arc::new(self.rgba.clone()),
            seq: self.frame_seq,
        })
    }
}

struct VncDecoderState {
    zlib: Decompress,
    zrle: Decompress,
    tight: [Decompress; 4],
    scratch_in: Vec<u8>,
    scratch_out: Vec<u8>,
}

impl VncDecoderState {
    fn new() -> Self {
        Self {
            zlib: Decompress::new(true),
            zrle: Decompress::new(true),
            tight: [
                Decompress::new(true),
                Decompress::new(true),
                Decompress::new(true),
                Decompress::new(true),
            ],
            scratch_in: Vec::with_capacity(65536),
            scratch_out: Vec::with_capacity(262144),
        }
    }
}

fn checked_rect_bytes(w: u32, h: u32, bpp: usize, max_bytes: usize, label: &str) -> Result<usize, String> {
    let total = (w as usize)
        .checked_mul(h as usize)
        .and_then(|px| px.checked_mul(bpp))
        .ok_or_else(|| format!("{label} rect dimensions overflow ({w}x{h})"))?;
    if total > max_bytes {
        return Err(format!("{label} rect exceeds max size ({total} > {max_bytes} bytes)"));
    }
    Ok(total)
}

pub fn zlib_inflate_exact(
    decomp: &mut Decompress,
    input: &[u8],
    expected_out: usize,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    if expected_out > MAX_RECT_BYTES {
        return Err(format!(
            "VNC zlib expected output too large ({expected_out} > {MAX_RECT_BYTES} bytes)"
        ));
    }
    out.clear();
    out.resize(expected_out, 0);
    let mut in_pos = 0usize;
    let mut out_pos = 0usize;

    while out_pos < expected_out {
        let before_in = decomp.total_in();
        let before_out = decomp.total_out();
        let status = decomp
            .decompress(&input[in_pos..], &mut out[out_pos..], FlushDecompress::Sync)
            .map_err(|e| format!("VNC zlib decompress error: {e}"))?;
        let d_in = (decomp.total_in() - before_in) as usize;
        let d_out = (decomp.total_out() - before_out) as usize;
        in_pos += d_in;
        out_pos += d_out;

        if out_pos >= expected_out {
            break;
        }
        if d_in == 0 && d_out == 0 {
            if matches!(status, Status::StreamEnd) {
                break;
            }
            return Err(format!(
                "VNC zlib stream truncated: got {out_pos}/{expected_out} bytes"
            ));
        }
    }
    if out_pos < expected_out {
        return Err(format!(
            "VNC zlib short output: got {out_pos}/{expected_out} bytes"
        ));
    }

    // Drain any remaining sync-flush trailer bytes (e.g. 0x00 0x00 0xFF 0xFF) so stateful VNC
    // Zlib/Tight streams never desynchronize across rectangles — while strictly rejecting any
    // unexpected extra decompressed output (zlib trailer bomb).
    let mut drain_scratch = [0u8; 64];
    let mut drain_iters = 0usize;
    while in_pos < input.len() {
        drain_iters += 1;
        if drain_iters > 8 {
            return Err("VNC zlib trailer drain exceeded maximum iterations".into());
        }
        let before_in = decomp.total_in();
        let before_out = decomp.total_out();
        let status = decomp
            .decompress(&input[in_pos..], &mut drain_scratch, FlushDecompress::Sync)
            .map_err(|e| format!("VNC zlib trailer drain error: {e}"))?;
        let d_in = (decomp.total_in() - before_in) as usize;
        let d_out = (decomp.total_out() - before_out) as usize;
        if d_out > 0 {
            return Err(format!(
                "VNC zlib stream produced unexpected trailing output ({d_out} extra bytes)"
            ));
        }
        in_pos += d_in;
        if matches!(status, Status::StreamEnd) || d_in == 0 {
            break;
        }
    }
    if in_pos < input.len() {
        return Err(format!(
            "VNC zlib stream left {} unconsumed trailing bytes",
            input.len() - in_pos
        ));
    }
    Ok(())
}

fn zlib_inflate_all(decomp: &mut Decompress, input: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
    out.clear();
    let mut in_pos = 0usize;
    let mut chunk = [0u8; 32768];

    loop {
        let before_in = decomp.total_in();
        let before_out = decomp.total_out();
        let status = decomp
            .decompress(&input[in_pos..], &mut chunk, FlushDecompress::Sync)
            .map_err(|e| format!("VNC ZRLE zlib decompress error: {e}"))?;
        let d_in = (decomp.total_in() - before_in) as usize;
        let d_out = (decomp.total_out() - before_out) as usize;
        in_pos += d_in;
        if d_out > 0 {
            if out.len().saturating_add(d_out) > MAX_ZLIB_UNCOMPRESSED_BYTES {
                return Err(format!(
                    "VNC ZRLE decompressed payload exceeds limit ({MAX_ZLIB_UNCOMPRESSED_BYTES} bytes)"
                ));
            }
            out.extend_from_slice(&chunk[..d_out]);
        }
        if matches!(status, Status::StreamEnd) || (in_pos >= input.len() && d_out == 0) {
            break;
        }
        if d_in == 0 && d_out == 0 {
            break;
        }
    }
    Ok(())
}

async fn read_string<R: AsyncRead + Unpin>(reader: &mut R) -> Result<String, String> {
    let len = reader
        .read_u32()
        .await
        .map_err(|e| format!("Failed to read RFB string length: {e}"))? as usize;
    if len > 4 * 1024 * 1024 {
        return Err(format!("RFB string too large ({len} bytes)"));
    }
    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .await
        .map_err(|e| format!("Failed to read RFB string body: {e}"))?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

async fn read_compact_len<R: AsyncRead + Unpin>(reader: &mut R) -> Result<usize, String> {
    let b0 = reader
        .read_u8()
        .await
        .map_err(|e| format!("Tight compact length byte 0: {e}"))? as usize;
    let mut len = b0 & 0x7F;
    if (b0 & 0x80) != 0 {
        let b1 = reader
            .read_u8()
            .await
            .map_err(|e| format!("Tight compact length byte 1: {e}"))? as usize;
        len |= (b1 & 0x7F) << 7;
        if (b1 & 0x80) != 0 {
            let b2 = reader
                .read_u8()
                .await
                .map_err(|e| format!("Tight compact length byte 2: {e}"))? as usize;
            len |= b2 << 14;
        }
    }
    Ok(len)
}

async fn check_security_result<R: AsyncRead + Unpin>(
    reader: &mut R,
    rfb_minor: u8,
) -> Result<(), String> {
    let result = reader
        .read_u32()
        .await
        .map_err(|e| format!("Failed to read VNC SecurityResult: {e}"))?;
    if result == 0 {
        return Ok(());
    }
    if rfb_minor >= 8
        && let Ok(reason) = read_string(reader).await
        && !reason.trim().is_empty()
    {
        return Err(format!("VNC authentication failed: {reason}"));
    }
    Err(format!("VNC authentication failed (code {result})"))
}

async fn run_vnc_session(
    host: HostConfig,
    out_tx: mpsc::UnboundedSender<VncOutbound>,
    mut out_rx: mpsc::UnboundedReceiver<VncOutbound>,
    ev_tx: mpsc::Sender<DirectVncEvent>,
    shutdown_tx: watch::Sender<bool>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> Result<(), String> {
    let addr = format!("{}:{}", host.hostname, host.port);
    tracing::info!("Direct VNC connecting to {addr}...");

    let handshake_fut = async {
        let transport_timeout = if host.ssh_tunnel.as_ref().is_some_and(|s| s.enabled) {
            Duration::from_secs(15)
        } else {
            Duration::from_secs(10)
        };
        let transport = connect_host_transport(&host, transport_timeout)
            .await
            .map_err(|e| format!("Failed to connect to VNC host {addr}: {e}"))?;

        let (read_half, mut write_half) = tokio::io::split(transport);
        let mut reader = BufReader::with_capacity(256 * 1024, read_half);

        // 1. RFB ProtocolVersion handshake
        let mut ver_buf = [0u8; 12];
        reader
            .read_exact(&mut ver_buf)
            .await
            .map_err(|e| format!("Failed to read VNC protocol banner: {e}"))?;
        let ver_str = String::from_utf8_lossy(&ver_buf);
        if !ver_str.starts_with("RFB ") {
            return Err(format!("Invalid VNC server banner: {ver_str:?}"));
        }
        let major: u32 = ver_str.get(4..7).and_then(|s| s.parse().ok()).unwrap_or(3);
        let minor: u32 = ver_str.get(8..11).and_then(|s| s.parse().ok()).unwrap_or(8);
        let (client_ver, negotiated_minor): (&[u8; 12], u8) =
            if major > 3 || (major == 3 && minor >= 8) {
                (b"RFB 003.008\n", 8)
            } else if major == 3 && minor >= 7 {
                (b"RFB 003.007\n", 7)
            } else {
                (b"RFB 003.003\n", 3)
            };
        write_half
            .write_all(client_ver)
            .await
            .map_err(|e| format!("Failed to write RFB version: {e}"))?;
        write_half.flush().await.map_err(|e| e.to_string())?;

        let password = host.password.clone().unwrap_or_default();
        let mut tight_security = false;

        // 2. RFB Security handshake
        if negotiated_minor == 3 {
            let sec_type = reader
                .read_u32()
                .await
                .map_err(|e| format!("Failed to read RFB 3.3 security type: {e}"))?;
            match sec_type {
                0 => {
                    let reason = read_string(&mut reader)
                        .await
                        .unwrap_or_else(|_| "Connection rejected".into());
                    return Err(format!("VNC server rejected connection: {reason}"));
                }
                1 => {
                    // None — RFB 3.3 skips SecurityResult; never allow silent downgrade when a password is configured.
                    if !password.is_empty() {
                        return Err(
                            "VNC server offered SecurityType::None (unauthenticated); refusing silent downgrade because a host password is configured."
                                .into(),
                        );
                    }
                }
                2 => {
                    let mut challenge = [0u8; 16];
                    reader
                        .read_exact(&mut challenge)
                        .await
                        .map_err(|e| format!("Failed to read VNCAuth challenge: {e}"))?;
                    let resp = vnc_auth_encrypt_challenge(&password, &challenge);
                    write_half.write_all(&resp).await.map_err(|e| e.to_string())?;
                    write_half.flush().await.map_err(|e| e.to_string())?;
                    check_security_result(&mut reader, 3).await?;
                }
                other => return Err(format!("Unsupported RFB 3.3 security type: {other}")),
            }
        } else {
            let count = reader
                .read_u8()
                .await
                .map_err(|e| format!("Failed to read VNC security types count: {e}"))?;
            if count == 0 {
                let reason = read_string(&mut reader)
                    .await
                    .unwrap_or_else(|_| "Connection rejected".into());
                return Err(format!("VNC server rejected connection: {reason}"));
            }
            let mut types = vec![0u8; count as usize];
            reader
                .read_exact(&mut types)
                .await
                .map_err(|e| format!("Failed to read VNC security types: {e}"))?;

            let chosen = if !password.is_empty() {
                if types.contains(&2) {
                    2
                } else if types.contains(&16) {
                    16
                } else if types.contains(&1) {
                    return Err(
                        "VNC server only offered unauthenticated access (SecurityType::None); refusing silent downgrade because a host password is configured."
                            .into(),
                    );
                } else {
                    return Err(format!(
                        "VNC server offered unsupported security types: {types:?}"
                    ));
                }
            } else if types.contains(&1) {
                1
            } else if types.contains(&16) {
                16
            } else if types.contains(&2) {
                2
            } else {
                return Err(format!(
                    "VNC server offered unsupported security types: {types:?}"
                ));
            };

            tight_security = chosen == 16;

            write_half
                .write_all(&[chosen])
                .await
                .map_err(|e| format!("Failed to send security type: {e}"))?;
            write_half.flush().await.map_err(|e| e.to_string())?;

            match chosen {
                1 => {
                    if negotiated_minor >= 8 {
                        check_security_result(&mut reader, negotiated_minor).await?;
                    }
                }
                2 => {
                    let mut challenge = [0u8; 16];
                    reader
                        .read_exact(&mut challenge)
                        .await
                        .map_err(|e| format!("Failed to read VNCAuth challenge: {e}"))?;
                    let resp = vnc_auth_encrypt_challenge(&password, &challenge);
                    write_half.write_all(&resp).await.map_err(|e| e.to_string())?;
                    write_half.flush().await.map_err(|e| e.to_string())?;
                    check_security_result(&mut reader, negotiated_minor).await?;
                }
                16 => {
                    // Tight security handshake
                    let num_tunnels = reader
                        .read_u32()
                        .await
                        .map_err(|e| format!("Failed to read Tight tunnel count: {e}"))?;
                    if num_tunnels > 256 {
                        return Err(format!(
                            "Tight security reported excessive tunnel count: {num_tunnels}"
                        ));
                    }
                    if num_tunnels > 0 {
                        let mut skip = vec![0u8; (num_tunnels as usize) * 16];
                        reader
                            .read_exact(&mut skip)
                            .await
                            .map_err(|e| format!("Failed to read Tight tunnel caps: {e}"))?;
                        write_half
                            .write_all(&0u32.to_be_bytes())
                            .await
                            .map_err(|e| e.to_string())?;
                        write_half.flush().await.map_err(|e| e.to_string())?;
                    }
                    let num_auth = reader
                        .read_u32()
                        .await
                        .map_err(|e| format!("Failed to read Tight auth count: {e}"))?;
                    if num_auth > 64 {
                        return Err(format!(
                            "Tight security reported excessive auth count: {num_auth}"
                        ));
                    }
                    if num_auth == 0 {
                        if !password.is_empty() {
                            return Err(
                                "VNC Tight server offered no authentication; refusing silent downgrade because a host password is configured."
                                    .into(),
                            );
                        }
                        if negotiated_minor >= 8 {
                            check_security_result(&mut reader, negotiated_minor).await?;
                        }
                    } else {
                        let mut auth_codes = Vec::with_capacity(num_auth as usize);
                        for _ in 0..num_auth {
                            let code = reader.read_u32().await.map_err(|e| e.to_string())?;
                            let mut cap = [0u8; 12];
                            reader.read_exact(&mut cap).await.map_err(|e| e.to_string())?;
                            auth_codes.push(code);
                        }
                        let tight_auth = if !password.is_empty() {
                            if auth_codes.contains(&2) {
                                2u32
                            } else {
                                return Err(format!(
                                    "VNC Tight server did not offer VNCAuth (types: {auth_codes:?}); refusing unauthenticated fallback."
                                ));
                            }
                        } else if auth_codes.contains(&1) {
                            1u32
                        } else if auth_codes.contains(&2) {
                            2u32
                        } else {
                            return Err(format!("Unsupported Tight auth types: {auth_codes:?}"));
                        };
                        write_half
                            .write_all(&tight_auth.to_be_bytes())
                            .await
                            .map_err(|e| e.to_string())?;
                        write_half.flush().await.map_err(|e| e.to_string())?;
                        if tight_auth == 2 {
                            let mut challenge = [0u8; 16];
                            reader
                                .read_exact(&mut challenge)
                                .await
                                .map_err(|e| format!("Failed to read Tight VNCAuth challenge: {e}"))?;
                            let resp = vnc_auth_encrypt_challenge(&password, &challenge);
                            write_half.write_all(&resp).await.map_err(|e| e.to_string())?;
                            write_half.flush().await.map_err(|e| e.to_string())?;
                            check_security_result(&mut reader, negotiated_minor).await?;
                        } else if negotiated_minor >= 8 {
                            check_security_result(&mut reader, negotiated_minor).await?;
                        }
                    }
                }
                _ => unreachable!(),
            }
        }

        // 3. ClientInit (shared = 1)
        write_half
            .write_all(&[1u8])
            .await
            .map_err(|e| format!("Failed to send ClientInit: {e}"))?;
        write_half.flush().await.map_err(|e| e.to_string())?;

        // 4. ServerInit
        let init_w = reader
            .read_u16()
            .await
            .map_err(|e| format!("Failed to read ServerInit width: {e}"))? as u32;
        let init_h = reader
            .read_u16()
            .await
            .map_err(|e| format!("Failed to read ServerInit height: {e}"))? as u32;
        let mut server_pf = [0u8; 16];
        reader
            .read_exact(&mut server_pf)
            .await
            .map_err(|e| format!("Failed to read ServerInit pixel format: {e}"))?;
        let desktop_name = read_string(&mut reader)
            .await
            .unwrap_or_else(|_| host.name.clone());

        // Tight security type (16) appends ServerInit interaction capabilities header + entries
        if tight_security {
            let num_server_msgs = reader
                .read_u16()
                .await
                .map_err(|e| format!("Failed to read Tight ServerInit server_msgs: {e}"))?
                as usize;
            let num_client_msgs = reader
                .read_u16()
                .await
                .map_err(|e| format!("Failed to read Tight ServerInit client_msgs: {e}"))?
                as usize;
            let num_encodings = reader
                .read_u16()
                .await
                .map_err(|e| format!("Failed to read Tight ServerInit encodings: {e}"))?
                as usize;
            let _pad = reader
                .read_u16()
                .await
                .map_err(|e| format!("Failed to read Tight ServerInit pad: {e}"))?;
            let total_caps = num_server_msgs
                .saturating_add(num_client_msgs)
                .saturating_add(num_encodings);
            if total_caps > 4096 {
                return Err(format!(
                    "Tight ServerInit reported excessive capabilities ({total_caps})"
                ));
            }
            if total_caps > 0 {
                let mut caps = vec![0u8; total_caps * 16];
                reader
                    .read_exact(&mut caps)
                    .await
                    .map_err(|e| format!("Failed to read Tight ServerInit capabilities: {e}"))?;
            }
        }

        tracing::info!(
            "Direct VNC authenticated to {addr}: {}x{} ({desktop_name})",
            init_w,
            init_h
        );

        // 5. Send SetPixelFormat: 32bpp, depth 24, little-endian, true-color, R=16 G=8 B=0 (BGRX)
        let mut spf = [0u8; 20];
        spf[0] = 0; // SetPixelFormat
        spf[4] = 32; // bits-per-pixel
        spf[5] = 24; // depth
        spf[6] = 0; // big-endian = false
        spf[7] = 1; // true-color = true
        spf[8..10].copy_from_slice(&255u16.to_be_bytes()); // red-max
        spf[10..12].copy_from_slice(&255u16.to_be_bytes()); // green-max
        spf[12..14].copy_from_slice(&255u16.to_be_bytes()); // blue-max
        spf[14] = 16; // red-shift
        spf[15] = 8; // green-shift
        spf[16] = 0; // blue-shift
        write_half
            .write_all(&spf)
            .await
            .map_err(|e| format!("Failed to send SetPixelFormat: {e}"))?;

        // 6. Send SetEncodings (Tight + CopyRect + ZRLE + Zlib + Hextile + RRE + Raw + Resize + LastRect)
        let encodings: &[i32] = &[
            ENC_TIGHT,
            ENC_COPY_RECT,
            ENC_ZRLE,
            ENC_ZLIB,
            ENC_HEXTILE,
            ENC_RRE,
            ENC_RAW,
            ENC_TIGHT_JPEG_Q7,
            ENC_TIGHT_COMP_6,
            ENC_DESKTOP_SIZE,
            ENC_EXTENDED_DESKTOP_SIZE,
            ENC_LAST_RECT,
        ];
        let mut enc_msg = Vec::with_capacity(4 + encodings.len() * 4);
        enc_msg.push(2u8); // SetEncodings
        enc_msg.push(0u8); // padding
        enc_msg.extend_from_slice(&(encodings.len() as u16).to_be_bytes());
        for &enc in encodings {
            enc_msg.extend_from_slice(&enc.to_be_bytes());
        }
        write_half
            .write_all(&enc_msg)
            .await
            .map_err(|e| format!("Failed to send SetEncodings: {e}"))?;
        write_half.flush().await.map_err(|e| e.to_string())?;

        Ok::<_, String>((reader, write_half, init_w, init_h, desktop_name))
    };

    let (mut reader, mut write_half, init_w, init_h, desktop_name) = tokio::select! {
        res = tokio::time::timeout(Duration::from_secs(25), handshake_fut) => {
            match res {
                Ok(inner) => inner?,
                Err(_) => return Err(format!("Timed out during VNC handshake with {addr}")),
            }
        }
        _ = wait_shutdown(&mut shutdown_rx) => return Ok(()),
    };

    let mut canvas = VncCanvas::new(init_w.max(1), init_h.max(1));
    let mut decoder = VncDecoderState::new();
    let supports_ext_resize = Arc::new(AtomicBool::new(false));
    let supports_ext_resize_writer = supports_ext_resize.clone();
    let ext_screen_id = Arc::new(AtomicU32::new(1));
    let ext_screen_id_writer = ext_screen_id.clone();
    let ext_screen_flags = Arc::new(AtomicU32::new(0));
    let ext_screen_flags_writer = ext_screen_flags.clone();

    if ev_tx
        .send(DirectVncEvent::Ready {
            width: canvas.width,
            height: canvas.height,
            name: desktop_name,
        })
        .await
        .is_err()
    {
        return Ok(());
    }

    // Request initial full framebuffer!
    let _ = out_tx.send(VncOutbound::FramebufferUpdateRequest {
        incremental: false,
        x: 0,
        y: 0,
        w: canvas.width.min(u16::MAX as u32) as u16,
        h: canvas.height.min(u16::MAX as u32) as u16,
    });

    // Dedicated writer task so user/agent input is NEVER delayed by large incoming framebuffer reads
    let writer_shutdown_tx = shutdown_tx.clone();
    let mut writer_shutdown_rx = shutdown_rx.clone();
    let writer_task = tokio::spawn(async move {
        let mut buf = Vec::with_capacity(256);
        loop {
            let msg = tokio::select! {
                opt = out_rx.recv() => match opt {
                    Some(m) => m,
                    None => break,
                },
                _ = wait_shutdown(&mut writer_shutdown_rx) => break,
            };
            buf.clear();
            match msg {
                VncOutbound::Mouse { x, y, mask } => {
                    buf.push(5u8); // PointerEvent
                    buf.push(mask);
                    buf.extend_from_slice(&x.to_be_bytes());
                    buf.extend_from_slice(&y.to_be_bytes());
                }
                VncOutbound::Key { pressed, keysym } => {
                    buf.push(4u8); // KeyEvent
                    buf.push(if pressed { 1 } else { 0 });
                    buf.extend_from_slice(&[0u8; 2]);
                    buf.extend_from_slice(&keysym.to_be_bytes());
                }
                VncOutbound::Clipboard(text) => {
                    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
                    let latin1: Vec<u8> = normalized
                        .chars()
                        .map(|c| {
                            let cp = c as u32;
                            if cp <= 0xFF { cp as u8 } else { b'?' }
                        })
                        .collect();
                    buf.push(6u8); // ClientCutText
                    buf.extend_from_slice(&[0u8; 3]);
                    buf.extend_from_slice(&(latin1.len() as u32).to_be_bytes());
                    buf.extend_from_slice(&latin1);
                }
                VncOutbound::Resize { width, height } => {
                    if supports_ext_resize_writer.load(Ordering::Relaxed) {
                        // RFB SetDesktopSize (message type 251)
                        let sid = ext_screen_id_writer.load(Ordering::Relaxed);
                        let sflags = ext_screen_flags_writer.load(Ordering::Relaxed);
                        buf.push(251u8);
                        buf.push(0u8); // padding
                        buf.extend_from_slice(&width.to_be_bytes());
                        buf.extend_from_slice(&height.to_be_bytes());
                        buf.push(1u8); // number-of-screens = 1
                        buf.push(0u8); // padding
                        buf.extend_from_slice(&sid.to_be_bytes()); // preserved screen id
                        buf.extend_from_slice(&0u16.to_be_bytes()); // x
                        buf.extend_from_slice(&0u16.to_be_bytes()); // y
                        buf.extend_from_slice(&width.to_be_bytes());
                        buf.extend_from_slice(&height.to_be_bytes());
                        buf.extend_from_slice(&sflags.to_be_bytes()); // preserved flags
                    } else {
                        continue;
                    }
                }
                VncOutbound::FramebufferUpdateRequest {
                    incremental,
                    x,
                    y,
                    w,
                    h,
                } => {
                    buf.push(3u8);
                    buf.push(if incremental { 1 } else { 0 });
                    buf.extend_from_slice(&x.to_be_bytes());
                    buf.extend_from_slice(&y.to_be_bytes());
                    buf.extend_from_slice(&w.to_be_bytes());
                    buf.extend_from_slice(&h.to_be_bytes());
                }
                VncOutbound::Close => {
                    break;
                }
            }
            if write_half.write_all(&buf).await.is_err() {
                break;
            }
            // Coalesce flush when bursty input arrives
            if out_rx.is_empty() && write_half.flush().await.is_err() {
                break;
            }
        }
        let _ = write_half.shutdown().await;
        let _ = writer_shutdown_tx.send(true);
    });

    // Main RFB server-to-client read loop (immediately cancelled on shutdown signal!)
    let read_loop = async {
        loop {
            let msg_type = match reader.read_u8().await {
                Ok(t) => t,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(format!("VNC read error: {e}")),
            };

            match msg_type {
                0 => {
                    // FramebufferUpdate
                    let _pad = reader.read_u8().await.map_err(|e| e.to_string())?;
                    let num_rects = reader.read_u16().await.map_err(|e| e.to_string())?;
                    let mut dirty = false;
                    let mut resized = false;

                    for _ in 0..num_rects {
                        let rx = reader.read_u16().await.map_err(|e| e.to_string())? as u32;
                        let ry = reader.read_u16().await.map_err(|e| e.to_string())? as u32;
                        let rw = reader.read_u16().await.map_err(|e| e.to_string())? as u32;
                        let rh = reader.read_u16().await.map_err(|e| e.to_string())? as u32;
                        let enc = reader.read_i32().await.map_err(|e| e.to_string())?;

                        match enc {
                            ENC_LAST_RECT => break,
                            ENC_DESKTOP_SIZE => {
                                if rw > 0 && rh > 0 {
                                    canvas.resize(rw, rh);
                                    resized = true;
                                    dirty = true;
                                    if ev_tx
                                        .send(DirectVncEvent::Resize {
                                            width: canvas.width,
                                            height: canvas.height,
                                        })
                                        .await
                                        .is_err()
                                    {
                                        return Ok(());
                                    }
                                }
                            }
                            ENC_EXTENDED_DESKTOP_SIZE => {
                                supports_ext_resize.store(true, Ordering::Relaxed);
                                let num_screens =
                                    reader.read_u8().await.map_err(|e| e.to_string())? as usize;
                                let mut pad3 = [0u8; 3];
                                reader.read_exact(&mut pad3).await.map_err(|e| e.to_string())?;
                                let mut screen_buf = vec![0u8; num_screens * 16];
                                reader
                                    .read_exact(&mut screen_buf)
                                    .await
                                    .map_err(|e| e.to_string())?;
                                if num_screens >= 1 && screen_buf.len() >= 16 {
                                    let sid = u32::from_be_bytes([
                                        screen_buf[0],
                                        screen_buf[1],
                                        screen_buf[2],
                                        screen_buf[3],
                                    ]);
                                    let sflags = u32::from_be_bytes([
                                        screen_buf[12],
                                        screen_buf[13],
                                        screen_buf[14],
                                        screen_buf[15],
                                    ]);
                                    ext_screen_id.store(sid, Ordering::Relaxed);
                                    ext_screen_flags.store(sflags, Ordering::Relaxed);
                                }
                                // ry == 0 means resize succeeded (non-zero is an RFB error status code)
                                if ry == 0
                                    && rw > 0
                                    && rh > 0
                                    && (rw != canvas.width || rh != canvas.height)
                                {
                                    canvas.resize(rw, rh);
                                    resized = true;
                                    dirty = true;
                                    if ev_tx
                                        .send(DirectVncEvent::Resize {
                                            width: canvas.width,
                                            height: canvas.height,
                                        })
                                        .await
                                        .is_err()
                                    {
                                        return Ok(());
                                    }
                                }
                            }
                            ENC_RICH_CURSOR => {
                                // Consume width * height * 4 pixels + ((width + 7) / 8) * height mask
                                let px_bytes = checked_rect_bytes(
                                    rw,
                                    rh,
                                    4,
                                    MAX_CURSOR_BYTES,
                                    "VNC RichCursor",
                                )?;
                                let mask_bytes = (rw as usize)
                                    .div_ceil(8)
                                    .checked_mul(rh as usize)
                                    .ok_or_else(|| "VNC RichCursor mask overflow".to_string())?;
                                let total = px_bytes
                                    .checked_add(mask_bytes)
                                    .ok_or_else(|| "VNC RichCursor total overflow".to_string())?;
                                if total > MAX_CURSOR_BYTES {
                                    return Err(format!(
                                        "VNC RichCursor too large ({total} bytes)"
                                    ));
                                }
                                if total > 0 {
                                    let mut skip = vec![0u8; total];
                                    reader.read_exact(&mut skip).await.map_err(|e| e.to_string())?;
                                }
                            }
                            ENC_RAW => {
                                decode_raw(&mut reader, &mut canvas, &mut decoder, rx, ry, rw, rh)
                                    .await?;
                                dirty = true;
                            }
                            ENC_COPY_RECT => {
                                let sx = reader.read_u16().await.map_err(|e| e.to_string())? as u32;
                                let sy = reader.read_u16().await.map_err(|e| e.to_string())? as u32;
                                canvas.copy_rect(sx, sy, rx, ry, rw, rh);
                                dirty = true;
                            }
                            ENC_RRE => {
                                decode_rre(&mut reader, &mut canvas, rx, ry, rw, rh).await?;
                                dirty = true;
                            }
                            ENC_HEXTILE => {
                                decode_hextile(&mut reader, &mut canvas, rx, ry, rw, rh).await?;
                                dirty = true;
                            }
                            ENC_ZLIB => {
                                decode_zlib(&mut reader, &mut canvas, &mut decoder, rx, ry, rw, rh)
                                    .await?;
                                dirty = true;
                            }
                            ENC_TIGHT => {
                                decode_tight(
                                    &mut reader,
                                    &mut canvas,
                                    &mut decoder,
                                    rx,
                                    ry,
                                    rw,
                                    rh,
                                )
                                .await?;
                                dirty = true;
                            }
                            ENC_ZRLE => {
                                decode_zrle(&mut reader, &mut canvas, &mut decoder, rx, ry, rw, rh)
                                    .await?;
                                dirty = true;
                            }
                            other => {
                                return Err(format!(
                                    "Unsupported VNC rectangle encoding: {other} ({rw}x{rh} at {rx},{ry})"
                                ));
                            }
                        }
                    }

                    if dirty {
                        let frame = canvas.snapshot();
                        if ev_tx.send(DirectVncEvent::Frame(frame)).await.is_err() {
                            return Ok(());
                        }
                    }

                    // Request next update immediately (non-incremental after resize, incremental otherwise)
                    let _ = out_tx.send(VncOutbound::FramebufferUpdateRequest {
                        incremental: !resized,
                        x: 0,
                        y: 0,
                        w: canvas.width.min(u16::MAX as u32) as u16,
                        h: canvas.height.min(u16::MAX as u32) as u16,
                    });
                }
                1 => {
                    // SetColourMapEntries (ignore in true-color mode)
                    let _pad = reader.read_u8().await.map_err(|e| e.to_string())?;
                    let _first = reader.read_u16().await.map_err(|e| e.to_string())?;
                    let count = reader.read_u16().await.map_err(|e| e.to_string())? as usize;
                    let mut skip = vec![0u8; count * 6];
                    reader.read_exact(&mut skip).await.map_err(|e| e.to_string())?;
                }
                2 => {
                    // Bell (no payload)
                }
                3 => {
                    // ServerCutText
                    let mut pad3 = [0u8; 3];
                    reader.read_exact(&mut pad3).await.map_err(|e| e.to_string())?;
                    let len = reader.read_u32().await.map_err(|e| e.to_string())? as usize;
                    if len <= MAX_VNC_CLIPBOARD_BYTES {
                        let mut data = vec![0u8; len];
                        reader.read_exact(&mut data).await.map_err(|e| e.to_string())?;
                        // Latin-1 to UTF-8
                        let text: String = data.into_iter().map(|b| b as char).collect();
                        if ev_tx.send(DirectVncEvent::Clipboard(text)).await.is_err() {
                            return Ok(());
                        }
                    } else {
                        return Err(format!(
                            "ServerCutText too large ({len} > {MAX_VNC_CLIPBOARD_BYTES} bytes)"
                        ));
                    }
                }
                other => {
                    return Err(format!("Unknown VNC server message type: {other}"));
                }
            }
        }
        Ok(())
    };

    let read_res = tokio::select! {
        res = read_loop => res,
        _ = wait_shutdown(&mut shutdown_rx) => Ok(()),
    };

    let _ = shutdown_tx.send(true);
    let _ = out_tx.send(VncOutbound::Close);
    let mut writer_task = writer_task;
    if tokio::time::timeout(Duration::from_secs(2), &mut writer_task)
        .await
        .is_err()
    {
        writer_task.abort();
    }
    read_res
}

async fn decode_raw<R: AsyncRead + Unpin>(
    reader: &mut R,
    canvas: &mut VncCanvas,
    decoder: &mut VncDecoderState,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> Result<(), String> {
    let byte_len = checked_rect_bytes(w, h, 4, MAX_RECT_BYTES, "VNC Raw")?;
    decoder.scratch_in.resize(byte_len, 0);
    reader
        .read_exact(&mut decoder.scratch_in)
        .await
        .map_err(|e| format!("VNC Raw rect read error: {e}"))?;
    canvas.blit_bgrx(x, y, w, h, &decoder.scratch_in);
    Ok(())
}

async fn decode_rre<R: AsyncRead + Unpin>(
    reader: &mut R,
    canvas: &mut VncCanvas,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> Result<(), String> {
    let num_subrects = reader.read_u32().await.map_err(|e| e.to_string())?;
    if num_subrects > MAX_RRE_SUBRECTS {
        return Err(format!(
            "VNC RRE subrect count exceeds limit ({num_subrects} > {MAX_RRE_SUBRECTS})"
        ));
    }
    let mut bg = [0u8; 4];
    reader.read_exact(&mut bg).await.map_err(|e| e.to_string())?;
    canvas.fill_rect_rgb(x, y, w, h, bg[2], bg[1], bg[0]);
    for _ in 0..num_subrects {
        let mut fg = [0u8; 4];
        reader.read_exact(&mut fg).await.map_err(|e| e.to_string())?;
        let sx = reader.read_u16().await.map_err(|e| e.to_string())? as u32;
        let sy = reader.read_u16().await.map_err(|e| e.to_string())? as u32;
        let sw = reader.read_u16().await.map_err(|e| e.to_string())? as u32;
        let sh = reader.read_u16().await.map_err(|e| e.to_string())? as u32;
        canvas.fill_rect_rgb(
            x.saturating_add(sx),
            y.saturating_add(sy),
            sw,
            sh,
            fg[2],
            fg[1],
            fg[0],
        );
    }
    Ok(())
}

async fn decode_hextile<R: AsyncRead + Unpin>(
    reader: &mut R,
    canvas: &mut VncCanvas,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> Result<(), String> {
    let mut bg = [0u8; 3];
    let mut fg = [0u8; 3];
    let mut tile_buf = Vec::with_capacity(16 * 16 * 4);

    let mut ty = 0u32;
    while ty < h {
        let th = (h - ty).min(16);
        let mut tx = 0u32;
        while tx < w {
            let tw = (w - tx).min(16);
            let sub = reader.read_u8().await.map_err(|e| e.to_string())?;
            if (sub & 1) != 0 {
                // Raw tile
                let bytes = (tw as usize) * (th as usize) * 4;
                tile_buf.resize(bytes, 0);
                reader.read_exact(&mut tile_buf).await.map_err(|e| e.to_string())?;
                canvas.blit_bgrx(x + tx, y + ty, tw, th, &tile_buf);
            } else {
                if (sub & 2) != 0 {
                    let mut px = [0u8; 4];
                    reader.read_exact(&mut px).await.map_err(|e| e.to_string())?;
                    bg = [px[2], px[1], px[0]];
                }
                canvas.fill_rect_rgb(x + tx, y + ty, tw, th, bg[0], bg[1], bg[2]);
                if (sub & 4) != 0 {
                    let mut px = [0u8; 4];
                    reader.read_exact(&mut px).await.map_err(|e| e.to_string())?;
                    fg = [px[2], px[1], px[0]];
                }
                if (sub & 8) != 0 {
                    let num_sub = reader.read_u8().await.map_err(|e| e.to_string())?;
                    let colored = (sub & 16) != 0;
                    for _ in 0..num_sub {
                        let col = if colored {
                            let mut px = [0u8; 4];
                            reader.read_exact(&mut px).await.map_err(|e| e.to_string())?;
                            [px[2], px[1], px[0]]
                        } else {
                            fg
                        };
                        let xy = reader.read_u8().await.map_err(|e| e.to_string())?;
                        let wh = reader.read_u8().await.map_err(|e| e.to_string())?;
                        let sx = (xy >> 4) as u32;
                        let sy = (xy & 0x0F) as u32;
                        let sw = ((wh >> 4) as u32) + 1;
                        let sh = ((wh & 0x0F) as u32) + 1;
                        canvas.fill_rect_rgb(x + tx + sx, y + ty + sy, sw, sh, col[0], col[1], col[2]);
                    }
                }
            }
            tx += 16;
        }
        ty += 16;
    }
    Ok(())
}

async fn decode_zlib<R: AsyncRead + Unpin>(
    reader: &mut R,
    canvas: &mut VncCanvas,
    decoder: &mut VncDecoderState,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> Result<(), String> {
    let comp_len = reader.read_u32().await.map_err(|e| e.to_string())? as usize;
    if comp_len > 64 * 1024 * 1024 {
        return Err(format!("VNC Zlib rect too large ({comp_len} bytes)"));
    }
    decoder.scratch_in.resize(comp_len, 0);
    reader
        .read_exact(&mut decoder.scratch_in)
        .await
        .map_err(|e| format!("VNC Zlib rect read error: {e}"))?;
    let expected = checked_rect_bytes(w, h, 4, MAX_RECT_BYTES, "VNC Zlib")?;
    zlib_inflate_exact(
        &mut decoder.zlib,
        &decoder.scratch_in,
        expected,
        &mut decoder.scratch_out,
    )?;
    canvas.blit_bgrx(x, y, w, h, &decoder.scratch_out);
    Ok(())
}

async fn decode_tight<R: AsyncRead + Unpin>(
    reader: &mut R,
    canvas: &mut VncCanvas,
    decoder: &mut VncDecoderState,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> Result<(), String> {
    let comp_ctl = reader
        .read_u8()
        .await
        .map_err(|e| format!("VNC Tight comp_ctl read error: {e}"))?;

    // Lower 4 bits reset zlib streams 0..3
    for (i, stream) in decoder.tight.iter_mut().enumerate() {
        if (comp_ctl & (1 << i)) != 0 {
            *stream = Decompress::new(true);
        }
    }

    let mode = comp_ctl >> 4;
    if mode == 8 {
        // FillCompression: 1 TPIXEL (3 bytes [R, G, B])
        let mut rgb = [0u8; 3];
        reader
            .read_exact(&mut rgb)
            .await
            .map_err(|e| format!("VNC Tight Fill read error: {e}"))?;
        canvas.fill_rect_rgb(x, y, w, h, rgb[0], rgb[1], rgb[2]);
        return Ok(());
    }

    if mode == 9 {
        // JpegCompression — SIMD decode via zune-jpeg directly to RGBA with strict dimension caps
        let jpeg_len = read_compact_len(reader).await?;
        if jpeg_len > 32 * 1024 * 1024 {
            return Err(format!("VNC Tight JPEG too large ({jpeg_len} bytes)"));
        }
        decoder.scratch_in.resize(jpeg_len, 0);
        reader
            .read_exact(&mut decoder.scratch_in)
            .await
            .map_err(|e| format!("VNC Tight JPEG read error: {e}"))?;
        let max_w = w.clamp(1, 4096) as usize;
        let max_h = h.clamp(1, 4096) as usize;
        let opts = DecoderOptions::default()
            .jpeg_set_out_colorspace(ColorSpace::RGBA)
            .set_max_width(max_w)
            .set_max_height(max_h);
        let mut dec = JpegDecoder::new_with_options(ZCursor::new(&decoder.scratch_in), opts);
        dec.decode_headers()
            .map_err(|e| format!("VNC Tight JPEG header decode error: {e:?}"))?;
        let (iw, ih) = dec
            .dimensions()
            .ok_or_else(|| "VNC Tight JPEG missing dimensions".to_string())?;
        let iw_u32 = iw as u32;
        let ih_u32 = ih as u32;
        let out_bytes = checked_rect_bytes(iw_u32, ih_u32, 4, MAX_RECT_BYTES, "VNC Tight JPEG")?;
        if decoder.scratch_out.len() < out_bytes {
            decoder.scratch_out.resize(out_bytes, 0);
        }
        dec.decode_into(&mut decoder.scratch_out[..out_bytes])
            .map_err(|e| format!("VNC Tight JPEG decode error: {e:?}"))?;
        canvas.blit_rgba(
            x,
            y,
            iw_u32.min(w),
            ih_u32.min(h),
            iw_u32,
            &decoder.scratch_out[..out_bytes],
        );
        return Ok(());
    }

    if (comp_ctl & 0x80) != 0 {
        return Err(format!("Unsupported VNC Tight compression control: 0x{comp_ctl:02X}"));
    }

    // BasicCompression
    let stream_id = ((comp_ctl >> 4) & 0x03) as usize;
    let filter_id = if (comp_ctl & 0x40) != 0 {
        reader
            .read_u8()
            .await
            .map_err(|e| format!("VNC Tight filter_id read error: {e}"))?
    } else {
        0 // CopyFilter
    };

    match filter_id {
        0 => {
            // CopyFilter (3 bytes per TPIXEL [R, G, B])
            let expected = checked_rect_bytes(w, h, 3, MAX_RECT_BYTES, "VNC Tight Copy")?;
            read_tight_data(reader, &mut decoder.tight[stream_id], expected, &mut decoder.scratch_in, &mut decoder.scratch_out).await?;
            canvas.blit_rgb24(x, y, w, h, w, &decoder.scratch_out);
        }
        1 => {
            // PaletteFilter
            let num_colors = (reader
                .read_u8()
                .await
                .map_err(|e| format!("VNC Tight palette size error: {e}"))? as usize)
                + 1;
            let mut palette = vec![0u8; num_colors * 3];
            reader
                .read_exact(&mut palette)
                .await
                .map_err(|e| format!("VNC Tight palette read error: {e}"))?;

            if num_colors <= 2 {
                let row_bytes = (w as usize).div_ceil(8);
                let expected = row_bytes
                    .checked_mul(h as usize)
                    .filter(|&n| n <= MAX_RECT_BYTES)
                    .ok_or_else(|| format!("VNC Tight 1-bit palette rect too large ({w}x{h})"))?;
                read_tight_data(
                    reader,
                    &mut decoder.tight[stream_id],
                    expected,
                    &mut decoder.scratch_in,
                    &mut decoder.scratch_out,
                )
                .await?;
                for row in 0..(h as usize) {
                    let row_start = row * row_bytes;
                    for col in 0..(w as usize) {
                        let byte = decoder.scratch_out[row_start + (col >> 3)];
                        let bit = ((byte >> (7 - (col & 7))) & 1) as usize;
                        let idx = bit.min(num_colors - 1) * 3;
                        canvas.put_rgb(
                            x + col as u32,
                            y + row as u32,
                            palette[idx],
                            palette[idx + 1],
                            palette[idx + 2],
                        );
                    }
                }
            } else {
                let expected = checked_rect_bytes(w, h, 1, MAX_RECT_BYTES, "VNC Tight Palette")?;
                read_tight_data(
                    reader,
                    &mut decoder.tight[stream_id],
                    expected,
                    &mut decoder.scratch_in,
                    &mut decoder.scratch_out,
                )
                .await?;
                for row in 0..(h as usize) {
                    let row_start = row * (w as usize);
                    for col in 0..(w as usize) {
                        let p_idx = (decoder.scratch_out[row_start + col] as usize).min(num_colors - 1) * 3;
                        canvas.put_rgb(
                            x + col as u32,
                            y + row as u32,
                            palette[p_idx],
                            palette[p_idx + 1],
                            palette[p_idx + 2],
                        );
                    }
                }
            }
        }
        2 => {
            // GradientFilter (3 bytes per TPIXEL)
            let expected = checked_rect_bytes(w, h, 3, MAX_RECT_BYTES, "VNC Tight Gradient")?;
            read_tight_data(
                reader,
                &mut decoder.tight[stream_id],
                expected,
                &mut decoder.scratch_in,
                &mut decoder.scratch_out,
            )
            .await?;

            let rw = w as usize;
            let rh = h as usize;
            let mut prev_row = vec![0u8; rw * 3];
            let mut curr_row = vec![0u8; rw * 3];

            for row in 0..rh {
                let in_row = &decoder.scratch_out[row * rw * 3..(row + 1) * rw * 3];
                for col in 0..rw {
                    for c in 0..3 {
                        let idx = col * 3 + c;
                        let left = if col > 0 { curr_row[idx - 3] as i32 } else { 0 };
                        let above = if row > 0 { prev_row[idx] as i32 } else { 0 };
                        let above_left = if row > 0 && col > 0 {
                            prev_row[idx - 3] as i32
                        } else {
                            0
                        };
                        let est = (left + above - above_left).clamp(0, 255) as u8;
                        curr_row[idx] = est.wrapping_add(in_row[idx]);
                    }
                    canvas.put_rgb(
                        x + col as u32,
                        y + row as u32,
                        curr_row[col * 3],
                        curr_row[col * 3 + 1],
                        curr_row[col * 3 + 2],
                    );
                }
                std::mem::swap(&mut prev_row, &mut curr_row);
            }
        }
        other => return Err(format!("Unsupported VNC Tight filter id: {other}")),
    }

    Ok(())
}

async fn read_tight_data<R: AsyncRead + Unpin>(
    reader: &mut R,
    decomp: &mut Decompress,
    expected_out: usize,
    scratch_in: &mut Vec<u8>,
    scratch_out: &mut Vec<u8>,
) -> Result<(), String> {
    if expected_out < 12 {
        scratch_out.resize(expected_out, 0);
        reader
            .read_exact(scratch_out)
            .await
            .map_err(|e| format!("VNC Tight raw short read error: {e}"))?;
        return Ok(());
    }
    let comp_len = read_compact_len(reader).await?;
    if comp_len > 32 * 1024 * 1024 {
        return Err(format!("VNC Tight compressed chunk too large ({comp_len} bytes)"));
    }
    scratch_in.resize(comp_len, 0);
    reader
        .read_exact(scratch_in)
        .await
        .map_err(|e| format!("VNC Tight compressed read error: {e}"))?;
    zlib_inflate_exact(decomp, scratch_in, expected_out, scratch_out)
}

async fn decode_zrle<R: AsyncRead + Unpin>(
    reader: &mut R,
    canvas: &mut VncCanvas,
    decoder: &mut VncDecoderState,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> Result<(), String> {
    let comp_len = reader.read_u32().await.map_err(|e| e.to_string())? as usize;
    if comp_len > 64 * 1024 * 1024 {
        return Err(format!("VNC ZRLE rect too large ({comp_len} bytes)"));
    }
    decoder.scratch_in.resize(comp_len, 0);
    reader
        .read_exact(&mut decoder.scratch_in)
        .await
        .map_err(|e| format!("VNC ZRLE read error: {e}"))?;
    zlib_inflate_all(&mut decoder.zrle, &decoder.scratch_in, &mut decoder.scratch_out)?;

    let data = &decoder.scratch_out;
    let mut pos = 0usize;

    let read_u8 = |p: &mut usize| -> Result<u8, String> {
        let b = *data.get(*p).ok_or_else(|| "ZRLE unexpected EOF".to_string())?;
        *p += 1;
        Ok(b)
    };
    // CPIXEL for 32bpp/depth24 little-endian BGRX is 3 bytes [B, G, R] -> return [R, G, B]
    let read_cpixel = |p: &mut usize| -> Result<[u8; 3], String> {
        if *p + 3 > data.len() {
            return Err("ZRLE unexpected EOF in CPIXEL".to_string());
        }
        let b = data[*p];
        let g = data[*p + 1];
        let r = data[*p + 2];
        *p += 3;
        Ok([r, g, b])
    };

    let mut ty = 0u32;
    while ty < h {
        let th = (h - ty).min(64);
        let mut tx = 0u32;
        while tx < w {
            let tw = (w - tx).min(64);
            let sub = read_u8(&mut pos)?;
            match sub {
                0 => {
                    // Raw tile
                    for row in 0..th {
                        for col in 0..tw {
                            let rgb = read_cpixel(&mut pos)?;
                            canvas.put_rgb(x + tx + col, y + ty + row, rgb[0], rgb[1], rgb[2]);
                        }
                    }
                }
                1 => {
                    // Solid tile
                    let rgb = read_cpixel(&mut pos)?;
                    canvas.fill_rect_rgb(x + tx, y + ty, tw, th, rgb[0], rgb[1], rgb[2]);
                }
                2..=16 => {
                    // Packed palette
                    let pal_size = sub as usize;
                    let mut pal = [[0u8; 3]; 16];
                    for slot in pal.iter_mut().take(pal_size) {
                        *slot = read_cpixel(&mut pos)?;
                    }
                    let bpp = if pal_size == 2 {
                        1
                    } else if pal_size <= 4 {
                        2
                    } else {
                        4
                    };
                    let mask = (1u8 << bpp) - 1;
                    let ppb = 8 / bpp;
                    for row in 0..th {
                        let mut cur_byte = 0u8;
                        for col in 0..tw {
                            let slot = (col as usize) % ppb;
                            if slot == 0 {
                                cur_byte = read_u8(&mut pos)?;
                            }
                            let shift = 8 - bpp * (slot + 1);
                            let idx = ((cur_byte >> shift) & mask) as usize;
                            let rgb = pal[idx.min(pal_size - 1)];
                            canvas.put_rgb(x + tx + col, y + ty + row, rgb[0], rgb[1], rgb[2]);
                        }
                    }
                }
                128 => {
                    // Plain RLE
                    let total = (tw * th) as usize;
                    let mut written = 0usize;
                    while written < total {
                        let rgb = read_cpixel(&mut pos)?;
                        let mut run = 1usize;
                        loop {
                            let b = read_u8(&mut pos)?;
                            run = run.saturating_add(b as usize);
                            if b != 255 {
                                break;
                            }
                        }
                        for _ in 0..run.min(total - written) {
                            let col = (written as u32) % tw;
                            let row = (written as u32) / tw;
                            canvas.put_rgb(x + tx + col, y + ty + row, rgb[0], rgb[1], rgb[2]);
                            written += 1;
                        }
                    }
                }
                130..=255 => {
                    // Palette RLE
                    let pal_size = (sub - 128) as usize;
                    let mut pal = [[0u8; 3]; 128];
                    for slot in pal.iter_mut().take(pal_size) {
                        *slot = read_cpixel(&mut pos)?;
                    }
                    let total = (tw * th) as usize;
                    let mut written = 0usize;
                    while written < total {
                        let b = read_u8(&mut pos)?;
                        let idx = (b & 0x7F) as usize;
                        let rgb = pal[idx.min(pal_size - 1)];
                        let run = if (b & 0x80) == 0 {
                            1usize
                        } else {
                            let mut rlen = 1usize;
                            loop {
                                let lb = read_u8(&mut pos)?;
                                rlen = rlen.saturating_add(lb as usize);
                                if lb != 255 {
                                    break;
                                }
                            }
                            rlen
                        };
                        for _ in 0..run.min(total - written) {
                            let col = (written as u32) % tw;
                            let row = (written as u32) / tw;
                            canvas.put_rgb(x + tx + col, y + ty + row, rgb[0], rgb[1], rgb[2]);
                            written += 1;
                        }
                    }
                }
                other => return Err(format!("Unsupported ZRLE subencoding: {other}")),
            }
            tx += 64;
        }
        ty += 64;
    }
    Ok(())
}
