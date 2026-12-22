use std::time::{Duration, Instant};
use versyxdesk_core::desktop::native_proto::{
    MoveRect, NativeCursorShapeUpdate, NativeFrameUpdate, StandardCursorKind, TileEncodeScratch,
    build_standard_cursor_update, clamp_cursor_rgba_dimensions, decode_dxgi_pointer_shape_to_rgba,
    encode_cursor_shape_rgba, encode_dirty_tile_from_bgra_with_scratch,
};
use versyxdesk_core::types::MonitorInfo;

#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{HMODULE, POINT, RECT};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_MORE_DATA, DXGI_ERROR_NOT_FOUND,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_MOVE_RECT,
    DXGI_OUTDUPL_POINTER_SHAPE_INFO, IDXGIAdapter, IDXGIFactory1, IDXGIOutput1,
    IDXGIOutputDuplication, IDXGIResource,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, HDC, HGDIOBJ, RGBQUAD, ReleaseDC, SRCCOPY, SelectObject,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, GetCursorInfo, GetIconInfo, GetSystemMetrics, HCURSOR, ICONINFO,
    IDC_APPSTARTING, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_HELP, IDC_IBEAM, IDC_NO, IDC_SIZEALL,
    IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_UPARROW, IDC_WAIT, IMAGE_CURSOR,
    LR_DEFAULTSIZE, LR_SHARED, LoadImageW, SM_CXSCREEN, SM_CYSCREEN,
};
#[cfg(target_os = "windows")]
use windows::core::{Interface, PCWSTR};

#[derive(Debug, Default)]
pub struct CaptureOutput {
    pub frame: Option<(NativeFrameUpdate, bool)>,
    pub cursor: Option<NativeCursorShapeUpdate>,
}

#[derive(Debug, Clone)]
pub struct EnumeratedMonitor {
    pub info: MonitorInfo,
    pub device_name: String,
    pub adapter_index: u32,
    pub output_index: u32,
}

#[derive(Debug)]
pub enum CaptureError {
    ReinitRequired(String),
    FallbackToGdi(String),
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::ReinitRequired(s) => write!(f, "Capture reinit required: {s}"),
            CaptureError::FallbackToGdi(s) => write!(f, "Switching to GDI capture: {s}"),
        }
    }
}

/// Enumerates all desktop-attached Windows monitors via DXGI (with system-metrics fallback).
pub fn enumerate_monitors() -> Vec<EnumeratedMonitor> {
    #[cfg(target_os = "windows")]
    {
        let mut monitors = Vec::new();
        if let Ok(factory) = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() } {
            let mut adapter_idx = 0u32;
            loop {
                let adapter = match unsafe { factory.EnumAdapters1(adapter_idx) } {
                    Ok(a) => a,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(_) => break,
                };
                let mut output_idx = 0u32;
                loop {
                    let output = match unsafe { adapter.EnumOutputs(output_idx) } {
                        Ok(o) => o,
                        Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                        Err(_) => break,
                    };
                    if let Ok(desc) = unsafe { output.GetDesc() }
                        && desc.AttachedToDesktop.as_bool()
                    {
                        let r = desc.DesktopCoordinates;
                        let w = (r.right - r.left).max(1) as u32;
                        let h = (r.bottom - r.top).max(1) as u32;
                        let primary = r.left == 0 && r.top == 0;
                        let display_num = monitors.len() + 1;
                        let name = if primary {
                            format!("Display {display_num} (Primary)")
                        } else {
                            format!("Display {display_num}")
                        };
                        let device_name_len = desc
                            .DeviceName
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(desc.DeviceName.len());
                        let device_name = String::from_utf16_lossy(&desc.DeviceName[..device_name_len]);
                        monitors.push(EnumeratedMonitor {
                            info: MonitorInfo {
                                index: monitors.len() as u32,
                                name,
                                width: w,
                                height: h,
                                x: r.left,
                                y: r.top,
                                primary,
                            },
                            device_name,
                            adapter_index: adapter_idx,
                            output_index: output_idx,
                        });
                    }
                    output_idx += 1;
                }
                adapter_idx += 1;
            }
        }

        // Sort primary monitor first and re-index cleanly 0..N
        monitors.sort_by_key(|m| (!m.info.primary, m.info.x, m.info.y));
        for (i, m) in monitors.iter_mut().enumerate() {
            m.info.index = i as u32;
            m.info.name = if m.info.primary {
                format!("Display {} (Primary)", i + 1)
            } else {
                format!("Display {}", i + 1)
            };
        }

        if !monitors.is_empty() {
            return monitors;
        }

        let w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1) as u32;
        let h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1) as u32;
        vec![EnumeratedMonitor {
            info: MonitorInfo {
                index: 0,
                name: "Display 1 (Primary)".into(),
                width: w,
                height: h,
                x: 0,
                y: 0,
                primary: true,
            },
            device_name: r"\\.\DISPLAY1".into(),
            adapter_index: 0,
            output_index: 0,
        }]
    }

    #[cfg(not(target_os = "windows"))]
    {
        vec![EnumeratedMonitor {
            info: MonitorInfo {
                index: 0,
                name: "Display 1 (Primary)".into(),
                width: 1280,
                height: 720,
                x: 0,
                y: 0,
                primary: true,
            },
            device_name: r"\\.\DISPLAY1".into(),
            adapter_index: 0,
            output_index: 0,
        }]
    }
}

pub enum DesktopCapturer {
    #[cfg(target_os = "windows")]
    Dxgi(DxgiCapturer),
    Gdi(GdiCapturer),
}

impl DesktopCapturer {
    pub fn open(target: &EnumeratedMonitor) -> Self {
        Self::open_inner(target, true)
    }

    pub fn open_gdi(target: &EnumeratedMonitor) -> Self {
        DesktopCapturer::Gdi(GdiCapturer::new(target.info.clone()))
    }

    pub fn open_quiet(target: &EnumeratedMonitor) -> Self {
        Self::open_inner(target, false)
    }

    fn open_inner(target: &EnumeratedMonitor, log_events: bool) -> Self {
        #[cfg(target_os = "windows")]
        {
            match DxgiCapturer::new(target) {
                Ok(dxgi) => {
                    if log_events {
                        tracing::info!(
                            "DXGI Desktop Duplication active on {} ({}×{})",
                            target.info.name,
                            target.info.width,
                            target.info.height
                        );
                    }
                    return DesktopCapturer::Dxgi(dxgi);
                }
                Err(err) => {
                    if log_events {
                        tracing::warn!(
                            "DXGI Desktop Duplication unavailable on {} ({err}); using GDI BitBlt fallback",
                            target.info.name
                        );
                    }
                }
            }
        }
        DesktopCapturer::Gdi(GdiCapturer::new(target.info.clone()))
    }

    pub fn backend_name(&self) -> &'static str {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(_) => "DXGI",
            DesktopCapturer::Gdi(_) => "GDI",
        }
    }

    pub fn invalidate_cursor_cache(&mut self) {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(d) => d.cursor_tracker.invalidate(),
            DesktopCapturer::Gdi(g) => g.cursor_tracker.invalidate(),
        }
    }

    pub fn capture_frame(
        &mut self,
        seq: u64,
        timeout_ms: u32,
        quality: u8,
        force_keyframe: bool,
        want_cursor: bool,
    ) -> Result<CaptureOutput, CaptureError> {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(d) => {
                d.capture_frame(seq, timeout_ms, quality, force_keyframe, want_cursor)
            }
            DesktopCapturer::Gdi(g) => {
                g.capture_frame(seq, timeout_ms, quality, force_keyframe, want_cursor)
            }
        }
    }

    /// Captures the next changed desktop frame as raw BGRA8888 for Media Foundation H.264/HEVC
    /// encoding without intermediate full-frame heap copies. Skips `on_bgra` when no desktop
    /// pixels changed (preserving zero-overhead idle ticks and triggering 180ms lossless polish).
    ///
    /// When `lossless_dirty_seq` is `Some(seq)`, small dirty updates (e.g. a blinking VS Code
    /// caret, typed line, hover highlight, or small autocomplete popup `<= 6%` of screen area and
    /// `<= 512 KiB` encoded LZ4, with zero move rects) are encoded directly as lossless LZ4 RGB444
    /// tiles and returned as the second tuple element *without* invoking `on_bgra`, so 4:2:0 video
    /// never washes out already-polished syntax-highlighted text.
    pub fn capture_for_video<F>(
        &mut self,
        timeout_ms: u32,
        force_keyframe: bool,
        want_cursor: bool,
        lossless_dirty_seq: Option<u64>,
        on_bgra: F,
    ) -> Result<(Option<NativeCursorShapeUpdate>, Option<NativeFrameUpdate>), CaptureError>
    where
        F: FnMut(&[u8], usize, u32, u32, bool),
    {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(d) => d.capture_for_video(
                timeout_ms,
                force_keyframe,
                want_cursor,
                lossless_dirty_seq,
                on_bgra,
            ),
            DesktopCapturer::Gdi(g) => g.capture_for_video(
                timeout_ms,
                force_keyframe,
                want_cursor,
                lossless_dirty_seq,
                on_bgra,
            ),
        }
    }

    /// Encodes the most recently captured full BGRA frame as a 100% lossless LZ4 RGB444
    /// `NativeFrameUpdate` (`jpeg_quality = 100`) for post-motion lossless text refinement.
    pub fn encode_last_frame_lossless_lz4(&mut self, seq: u64) -> Option<NativeFrameUpdate> {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(d) => d.encode_last_frame_lossless_lz4(seq),
            DesktopCapturer::Gdi(g) => g.encode_last_frame_lossless_lz4(seq),
        }
    }
}

#[cfg(target_os = "windows")]
struct IconInfoGuard(ICONINFO);

#[cfg(target_os = "windows")]
impl Drop for IconInfoGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.0.hbmMask.is_invalid() {
                let _ = DeleteObject(self.0.hbmMask.into());
            }
            if !self.0.hbmColor.is_invalid() {
                let _ = DeleteObject(self.0.hbmColor.into());
            }
        }
    }
}

#[cfg(target_os = "windows")]
struct ScreenDcGuard(HDC);

#[cfg(target_os = "windows")]
impl Drop for ScreenDcGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = ReleaseDC(None, self.0);
            }
        }
    }
}

#[cfg(target_os = "windows")]
struct MemDcGuard(HDC);

#[cfg(target_os = "windows")]
impl Drop for MemDcGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

/// Properly aligned `BITMAPINFO` + 2-color monochrome palette for 1-bpp `GetDIBits` reads.
#[cfg(target_os = "windows")]
#[repr(C)]
struct MonoBitmapInfo {
    header: BITMAPINFOHEADER,
    colors: [RGBQUAD; 2],
}

#[cfg(target_os = "windows")]
fn read_1bpp_bitmap_top_down(
    mem_dc: HDC,
    hbm: HBITMAP,
    expected_w: Option<u32>,
    min_h: u32,
    max_h: u32,
) -> Option<(u32, u32, u32, Vec<u8>)> {
    if hbm.is_invalid() {
        return None;
    }
    unsafe {
        let mut bmp = BITMAP::default();
        let got = GetObjectW(
            hbm.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bmp as *mut BITMAP).cast()),
        );
        if got <= 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
            return None;
        }
        let w = bmp.bmWidth as u32;
        let h = bmp.bmHeight as u32;
        if w > 512 || h < min_h || h > max_h {
            return None;
        }
        if let Some(exp_w) = expected_w
            && w != exp_w
        {
            return None;
        }
        let stride = w.div_ceil(32).checked_mul(4)?;
        let out_h = if expected_w.is_some() { min_h } else { h };
        // Always read all `h` scanlines from the source DDB first: Win32 `GetDIBits` measures
        // `start = 0` from the bottom of the bitmap regardless of negative `biHeight`, so reading
        // fewer than `h` lines on a double-height color `hbmMask` would return the bottom half
        // instead of the top AND mask. Truncating after a top-down full read always keeps rows 0..out_h.
        let full_len = (stride as usize).checked_mul(h as usize)?;
        let mut bits = vec![0u8; full_len];
        let mut mbmi = MonoBitmapInfo {
            header: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 1,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            colors: [
                RGBQUAD {
                    rgbBlue: 0,
                    rgbGreen: 0,
                    rgbRed: 0,
                    rgbReserved: 0,
                },
                RGBQUAD {
                    rgbBlue: 255,
                    rgbGreen: 255,
                    rgbRed: 255,
                    rgbReserved: 0,
                },
            ],
        };
        let lines = GetDIBits(
            mem_dc,
            hbm,
            0,
            h,
            Some(bits.as_mut_ptr().cast()),
            (&mut mbmi as *mut MonoBitmapInfo).cast::<BITMAPINFO>(),
            DIB_RGB_COLORS,
        );
        if lines as u32 != h {
            return None;
        }
        let out_len = (stride as usize).checked_mul(out_h as usize)?;
        bits.truncate(out_len);
        Some((w, out_h, stride, bits))
    }
}

#[cfg(target_os = "windows")]
fn point_on_monitor(pt: POINT, mon: &MonitorInfo) -> bool {
    let right = mon.x.saturating_add(mon.width as i32);
    let bottom = mon.y.saturating_add(mon.height as i32);
    pt.x >= mon.x && pt.x < right && pt.y >= mon.y && pt.y < bottom
}

#[cfg(target_os = "windows")]
fn load_shared_system_cursors() -> Vec<(isize, StandardCursorKind)> {
    let defs: [(PCWSTR, StandardCursorKind); 14] = [
        (IDC_ARROW, StandardCursorKind::Arrow),
        (IDC_IBEAM, StandardCursorKind::IBeam),
        (IDC_HAND, StandardCursorKind::PointingHand),
        (IDC_CROSS, StandardCursorKind::Crosshair),
        (IDC_SIZEWE, StandardCursorKind::ResizeWe),
        (IDC_SIZENS, StandardCursorKind::ResizeNs),
        (IDC_NO, StandardCursorKind::NotAllowed),
        (IDC_SIZENWSE, StandardCursorKind::ResizeNwse),
        (IDC_SIZENESW, StandardCursorKind::ResizeNesw),
        (IDC_SIZEALL, StandardCursorKind::ResizeAll),
        (IDC_WAIT, StandardCursorKind::Wait),
        (IDC_APPSTARTING, StandardCursorKind::AppStarting),
        (IDC_HELP, StandardCursorKind::Help),
        (IDC_UPARROW, StandardCursorKind::UpArrow),
    ];
    let mut table = Vec::with_capacity(defs.len());
    for (id, kind) in defs {
        if let Ok(handle) =
            unsafe { LoadImageW(None, id, IMAGE_CURSOR, 0, 0, LR_DEFAULTSIZE | LR_SHARED) }
            && !handle.is_invalid()
        {
            table.push((handle.0 as isize, kind));
        }
    }
    table
}

#[cfg(target_os = "windows")]
fn extract_hcursor_rgba(hcursor: HCURSOR) -> Option<(u16, u16, u16, u16, Vec<u8>)> {
    if hcursor.is_invalid() {
        return None;
    }
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(hcursor.into(), &mut info).ok()?;
        let guard = IconInfoGuard(info);
        let hx = guard.0.xHotspot;
        let hy = guard.0.yHotspot;

        let screen_dc = ScreenDcGuard(GetDC(None));
        if screen_dc.0.is_invalid() {
            return None;
        }
        let mem_dc = MemDcGuard(CreateCompatibleDC(Some(screen_dc.0)));
        if mem_dc.0.is_invalid() {
            return None;
        }

        if !guard.0.hbmColor.is_invalid() {
            let mut bmp = BITMAP::default();
            let got = GetObjectW(
                guard.0.hbmColor.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut bmp as *mut BITMAP).cast()),
            );
            if got <= 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
                return None;
            }
            let w = bmp.bmWidth as u32;
            let h = bmp.bmHeight as u32;
            if w > 512 || h > 512 {
                return None;
            }
            let byte_len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
            let mut bgra = vec![0u8; byte_len];
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let lines = GetDIBits(
                mem_dc.0,
                guard.0.hbmColor,
                0,
                h,
                Some(bgra.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if lines as u32 != h {
                return None;
            }
            let has_alpha = bgra.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
            let mut rgba = vec![0u8; byte_len];
            if has_alpha {
                for (dst, src) in rgba
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(bgra.as_chunks::<4>().0.iter())
                {
                    dst[0] = src[2];
                    dst[1] = src[1];
                    dst[2] = src[0];
                    dst[3] = src[3];
                }
            } else {
                // Legacy 24-bit color + AND mask cursor: require validated matching hbmMask
                // so a 100%-transparent 32-bit cursor with no valid mask never turns into a black box!
                let (_, _, mask_stride_u32, mask_bits) =
                    read_1bpp_bitmap_top_down(mem_dc.0, guard.0.hbmMask, Some(w), h, 1024)?;
                let mask_stride = mask_stride_u32 as usize;
                let mut xor_mask = vec![false; (w as usize).checked_mul(h as usize)?];
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let px_i = y * (w as usize) + x;
                        let idx = px_i * 4;
                        let b = bgra[idx];
                        let g = bgra[idx + 1];
                        let r = bgra[idx + 2];
                        let and_bit = (mask_bits[y * mask_stride + (x / 8)] >> (7 - (x & 7))) & 1;
                        if and_bit == 0 {
                            rgba[idx..idx + 4].copy_from_slice(&[r, g, b, 255]);
                        } else if r != 0 || g != 0 || b != 0 {
                            rgba[idx..idx + 4].copy_from_slice(&[r, g, b, 235]);
                            xor_mask[px_i] = true;
                        }
                    }
                }
                versyxdesk_core::desktop::native_proto::apply_xor_contrast_halo(
                    &mut rgba,
                    &xor_mask,
                    w as usize,
                    h as usize,
                );
            }
            clamp_cursor_rgba_dimensions(w, h, hx, hy, rgba)
        } else if !guard.0.hbmMask.is_invalid() {
            // Monochrome cursor: hbmMask contains AND mask (top half) + XOR mask (bottom half).
            let (w, h, stride, mask_bits) =
                read_1bpp_bitmap_top_down(mem_dc.0, guard.0.hbmMask, None, 2, 1024)?;
            if !h.is_multiple_of(2) {
                return None;
            }
            decode_dxgi_pointer_shape_to_rgba(
                versyxdesk_core::desktop::native_proto::DXGI_POINTER_SHAPE_MONOCHROME,
                w,
                h,
                stride,
                &mask_bits,
                hx,
                hy,
            )
        } else {
            None
        }
    }
}

struct CursorShapeTracker {
    #[cfg(target_os = "windows")]
    system_cursors: Vec<(isize, StandardCursorKind)>,
    #[cfg(target_os = "windows")]
    dxgi_buf: Vec<u8>,
    last_sent_shape_id: Option<u64>,
    last_hcursor: Option<(isize, bool)>,
    /// Preserves the last DXGI `PointerPosition.Visible` state across `DXGI_ERROR_WAIT_TIMEOUT`
    /// ticks so DXGI-hidden cursors (e.g. fullscreen media players/games) never flicker!
    last_dxgi_pointer_visible: Option<bool>,
}

impl CursorShapeTracker {
    fn new() -> Self {
        Self {
            #[cfg(target_os = "windows")]
            system_cursors: load_shared_system_cursors(),
            #[cfg(target_os = "windows")]
            dxgi_buf: Vec::new(),
            last_sent_shape_id: None,
            last_hcursor: None,
            last_dxgi_pointer_visible: None,
        }
    }

    fn invalidate(&mut self) {
        self.last_sent_shape_id = None;
        self.last_hcursor = None;
        self.last_dxgi_pointer_visible = None;
    }

    fn has_sent_once(&self) -> bool {
        self.last_sent_shape_id.is_some()
    }

    fn update_dxgi_visibility(
        &mut self,
        dxgi_mouse_updated: bool,
        dxgi_visible: Option<bool>,
    ) -> Option<bool> {
        if dxgi_mouse_updated
            && let Some(v) = dxgi_visible
        {
            self.last_dxgi_pointer_visible = Some(v);
        }
        self.last_dxgi_pointer_visible
    }

    #[cfg(target_os = "windows")]
    fn classify_hcursor(&self, hcursor: HCURSOR) -> StandardCursorKind {
        let raw = hcursor.0 as isize;
        for &(known, kind) in &self.system_cursors {
            if known == raw {
                return kind;
            }
        }
        StandardCursorKind::Custom
    }

    fn emit_if_changed(&mut self, upd: NativeCursorShapeUpdate) -> Option<NativeCursorShapeUpdate> {
        if self.last_sent_shape_id == Some(upd.shape_id) {
            return None;
        }
        self.last_sent_shape_id = Some(upd.shape_id);
        Some(upd)
    }

    #[cfg(target_os = "windows")]
    fn poll_cursor_win32(
        &mut self,
        monitor: &MonitorInfo,
        dxgi_duplication: Option<(&IDXGIOutputDuplication, &DXGI_OUTDUPL_FRAME_INFO)>,
        force: bool,
    ) -> Option<NativeCursorShapeUpdate> {
        let mut ci = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        let ci_ok = unsafe { GetCursorInfo(&mut ci) }.is_ok();
        let dxgi_shape_bytes = dxgi_duplication
            .map(|(_, info)| info.PointerShapeBufferSize)
            .unwrap_or(0);
        let dxgi_mouse_updated = dxgi_duplication
            .map(|(_, info)| info.LastMouseUpdateTime != 0)
            .unwrap_or(false);
        let remembered_dxgi_visible = self.update_dxgi_visibility(
            dxgi_mouse_updated,
            dxgi_duplication.map(|(_, info)| info.PointerPosition.Visible.as_bool()),
        );

        let global_visible = if ci_ok {
            (ci.flags.0 & CURSOR_SHOWING.0) != 0
        } else {
            remembered_dxgi_visible.unwrap_or(true)
        };

        // Determine if cursor is hidden on THIS monitor (preserving remembered DXGI hidden state
        // across `DXGI_ERROR_WAIT_TIMEOUT` ticks without hiding the client's cursor when the remote
        // physical pointer merely resides on a sibling monitor!).
        let hidden_on_this_monitor = !global_visible
            || (remembered_dxgi_visible == Some(false)
                && (!ci_ok || point_on_monitor(ci.ptScreenPos, monitor)));

        if hidden_on_this_monitor {
            self.last_hcursor = Some((0, false));
            return self.emit_if_changed(build_standard_cursor_update(
                false,
                StandardCursorKind::Hidden,
            ));
        }

        let hcursor = if ci_ok { ci.hCursor } else { HCURSOR::default() };
        let hcur_key = hcursor.0 as isize;
        let standard = if ci_ok && !hcursor.is_invalid() {
            self.classify_hcursor(hcursor)
        } else {
            StandardCursorKind::Custom
        };

        // Fast zero-bitmap path for the 7 standard system cursors mapped natively by GPUI on Windows
        // (zero lag, native client DPI, ~19-byte wire packet).
        if standard.has_native_os_mapping() {
            self.last_hcursor = Some((hcur_key, true));
            return self.emit_if_changed(build_standard_cursor_update(true, standard));
        }

        // Skip re-extracting bitmap on steady-state frames when neither HCURSOR nor DXGI shape changed.
        if !force
            && dxgi_shape_bytes == 0
            && !dxgi_mouse_updated
            && self.last_hcursor == Some((hcur_key, true))
            && self.last_sent_shape_id.is_some()
        {
            return None;
        }

        // 1. Prefer DXGI GetFramePointerShape when Windows delivered an updated pointer shape buffer.
        if let Some((dup, _)) = dxgi_duplication
            && dxgi_shape_bytes > 0
            && dxgi_shape_bytes <= 4 * 1024 * 1024
        {
            let mut needed = dxgi_shape_bytes;
            if self.dxgi_buf.len() < needed as usize {
                self.dxgi_buf.resize(needed as usize, 0);
            }
            let mut shape_info = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
            let mut res = unsafe {
                dup.GetFramePointerShape(
                    self.dxgi_buf.len() as u32,
                    self.dxgi_buf.as_mut_ptr().cast(),
                    &mut needed,
                    &mut shape_info,
                )
            };
            if let Err(ref e) = res
                && e.code() == DXGI_ERROR_MORE_DATA
                && needed > 0
                && needed <= 4 * 1024 * 1024
            {
                self.dxgi_buf.resize(needed as usize, 0);
                res = unsafe {
                    dup.GetFramePointerShape(
                        self.dxgi_buf.len() as u32,
                        self.dxgi_buf.as_mut_ptr().cast(),
                        &mut needed,
                        &mut shape_info,
                    )
                };
            }
            if res.is_ok() {
                let valid_len = (needed as usize).min(self.dxgi_buf.len());
                if let Some((w, h, hx, hy, rgba)) = decode_dxgi_pointer_shape_to_rgba(
                    shape_info.Type,
                    shape_info.Width,
                    shape_info.Height,
                    shape_info.Pitch,
                    &self.dxgi_buf[..valid_len],
                    shape_info.HotSpot.x.max(0) as u32,
                    shape_info.HotSpot.y.max(0) as u32,
                ) && let Ok(upd) = encode_cursor_shape_rgba(standard, w, h, hx, hy, &rgba)
                {
                    self.last_hcursor = Some((hcur_key, true));
                    return self.emit_if_changed(upd);
                }
            }
        }

        // 2. Fallback / initial-frame / GDI path: extract exact RGBA directly from the live HCURSOR.
        if !force
            && self.last_hcursor == Some((hcur_key, true))
            && self.last_sent_shape_id.is_some()
        {
            return None;
        }
        self.last_hcursor = Some((hcur_key, true));
        if let Some((w, h, hx, hy, rgba)) = extract_hcursor_rgba(hcursor)
            && let Ok(upd) = encode_cursor_shape_rgba(standard, w, h, hx, hy, &rgba)
        {
            return self.emit_if_changed(upd);
        }

        // Final fallback if cursor handle cannot be rasterized (e.g. restricted desktop): send Arrow.
        let fallback_kind = if standard == StandardCursorKind::Custom {
            StandardCursorKind::Arrow
        } else {
            standard
        };
        self.emit_if_changed(build_standard_cursor_update(true, fallback_kind))
    }

    #[cfg(not(target_os = "windows"))]
    fn poll_cursor_non_windows(&mut self) -> Option<NativeCursorShapeUpdate> {
        self.emit_if_changed(build_standard_cursor_update(
            true,
            StandardCursorKind::Arrow,
        ))
    }
}

#[cfg(target_os = "windows")]
struct FrameReleaseGuard<'a>(&'a IDXGIOutputDuplication);

#[cfg(target_os = "windows")]
impl Drop for FrameReleaseGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.ReleaseFrame();
        }
    }
}

#[cfg(target_os = "windows")]
struct StagingUnmapGuard<'a> {
    ctx: &'a ID3D11DeviceContext,
    tex: &'a ID3D11Texture2D,
}

#[cfg(target_os = "windows")]
impl Drop for StagingUnmapGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            self.ctx.Unmap(self.tex, 0);
        }
    }
}

/// Coalesces overlapping and near-adjacent dirty rectangles, and greedily merges minimum-overhead
/// pairs if more than `max_rects` remain (avoids collapsing opposite corners into a 4K full frame).
fn coalesce_dirty_rects(
    mut rects: Vec<(u32, u32, u32, u32)>,
    max_rects: usize,
    screen_w: u32,
    screen_h: u32,
) -> Vec<(u32, u32, u32, u32)> {
    rects.retain(|&(x, y, rw, rh)| rw > 0 && rh > 0 && x < screen_w && y < screen_h);
    if rects.len() <= 1 {
        return rects;
    }

    // Pass 1: merge overlapping or near-adjacent rects (within 16 px) if bbox waste is small
    const MARGIN: u32 = 16;
    let mut merged = true;
    while merged && rects.len() > 1 {
        merged = false;
        'outer: for i in 0..rects.len() {
            let (ax, ay, aw, ah) = rects[i];
            let ax2 = ax.saturating_add(aw);
            let ay2 = ay.saturating_add(ah);
            let area_a = (aw as u64) * (ah as u64);
            for (j, &(bx, by, bw, bh)) in rects.iter().enumerate().skip(i + 1) {
                let bx2 = bx.saturating_add(bw);
                let by2 = by.saturating_add(bh);
                let near_x = ax <= bx2.saturating_add(MARGIN) && bx <= ax2.saturating_add(MARGIN);
                let near_y = ay <= by2.saturating_add(MARGIN) && by <= ay2.saturating_add(MARGIN);
                if !near_x || !near_y {
                    continue;
                }
                let ux = ax.min(bx);
                let uy = ay.min(by);
                let ux2 = ax2.max(bx2).min(screen_w);
                let uy2 = ay2.max(by2).min(screen_h);
                let uw = ux2.saturating_sub(ux);
                let uh = uy2.saturating_sub(uy);
                let union_area = (uw as u64) * (uh as u64);
                let sum_area = area_a + (bw as u64) * (bh as u64);
                if union_area <= sum_area + (sum_area / 4) + 1024 {
                    rects[i] = (ux, uy, uw, uh);
                    rects.swap_remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }

    // Pass 2: if still > max_rects, greedily merge the pair adding the least extra area
    while rects.len() > max_rects {
        let mut best_pair = (0usize, 1usize);
        let mut best_waste = u64::MAX;
        let mut best_union = (0u32, 0u32, 0u32, 0u32);
        for (i, &(ax, ay, aw, ah)) in rects.iter().enumerate() {
            let ax2 = ax.saturating_add(aw);
            let ay2 = ay.saturating_add(ah);
            let area_a = (aw as u64) * (ah as u64);
            for (j, &(bx, by, bw, bh)) in rects.iter().enumerate().skip(i + 1) {
                let bx2 = bx.saturating_add(bw);
                let by2 = by.saturating_add(bh);
                let ux = ax.min(bx);
                let uy = ay.min(by);
                let ux2 = ax2.max(bx2).min(screen_w);
                let uy2 = ay2.max(by2).min(screen_h);
                let uw = ux2.saturating_sub(ux);
                let uh = uy2.saturating_sub(uy);
                let union_area = (uw as u64) * (uh as u64);
                let waste = union_area.saturating_sub(area_a + (bw as u64) * (bh as u64));
                if waste < best_waste {
                    best_waste = waste;
                    best_pair = (i, j);
                    best_union = (ux, uy, uw, uh);
                }
            }
        }
        rects[best_pair.0] = best_union;
        rects.swap_remove(best_pair.1);
    }

    rects
}

#[cfg(target_os = "windows")]
fn collect_dxgi_dirty_rects<F>(
    duplication: &IDXGIOutputDuplication,
    metadata_buf_bytes: u32,
    w: u32,
    h: u32,
    dirty_buf: &mut Vec<RECT>,
    max_rects: Option<usize>,
    mut on_rect: F,
) -> bool
where
    F: FnMut(u32, u32, u32, u32),
{
    let mut dirty_bytes = 0u32;
    let dirty_item_sz = std::mem::size_of::<RECT>();
    let dirty_cap = (metadata_buf_bytes as usize / dirty_item_sz).max(1);
    if dirty_buf.len() < dirty_cap {
        dirty_buf.resize(dirty_cap, RECT::default());
    }
    let mut dirty_res = unsafe {
        duplication.GetFrameDirtyRects(
            (dirty_buf.len() * dirty_item_sz) as u32,
            dirty_buf.as_mut_ptr(),
            &mut dirty_bytes,
        )
    };
    if let Err(ref e) = dirty_res
        && e.code() == DXGI_ERROR_MORE_DATA
        && dirty_bytes > 0
    {
        let needed = (dirty_bytes as usize).div_ceil(dirty_item_sz);
        dirty_buf.resize(needed, RECT::default());
        dirty_res = unsafe {
            duplication.GetFrameDirtyRects(
                (dirty_buf.len() * dirty_item_sz) as u32,
                dirty_buf.as_mut_ptr(),
                &mut dirty_bytes,
            )
        };
    }
    if dirty_res.is_err() {
        return false;
    }
    let count = (dirty_bytes as usize) / dirty_item_sz;
    if let Some(limit) = max_rects
        && count > limit
    {
        return false;
    }
    for r in &dirty_buf[..count.min(dirty_buf.len())] {
        let x = r.left.clamp(0, w as i32) as u32;
        let y = r.top.clamp(0, h as i32) as u32;
        let right = r.right.clamp(0, w as i32) as u32;
        let bottom = r.bottom.clamp(0, h as i32) as u32;
        let rw = right.saturating_sub(x);
        let rh = bottom.saturating_sub(y);
        if rw > 0 && rh > 0 {
            on_rect(x, y, rw, rh);
        }
    }
    true
}

#[cfg(target_os = "windows")]
pub struct DxgiCapturer {
    pub monitor: MonitorInfo,
    _device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    staging: ID3D11Texture2D,
    move_buf: Vec<DXGI_OUTDUPL_MOVE_RECT>,
    dirty_buf: Vec<RECT>,
    encode_scratch: TileEncodeScratch,
    cursor_tracker: CursorShapeTracker,
    last_cursor_fallback_poll: Instant,
    has_captured_once: bool,
    has_full_staging: bool,
    last_gdi_bootstrap_bgra: Option<Vec<u8>>,
    need_keyframe: bool,
    empty_present_skips: u32,
}

#[cfg(target_os = "windows")]
impl DxgiCapturer {
    pub fn new(target: &EnumeratedMonitor) -> Result<Self, String> {
        unsafe {
            let factory = CreateDXGIFactory1::<IDXGIFactory1>()
                .map_err(|e| format!("CreateDXGIFactory1 failed: {e}"))?;
            let adapter = factory
                .EnumAdapters1(target.adapter_index)
                .map_err(|e| format!("EnumAdapters1({}) failed: {e}", target.adapter_index))?;
            let output = adapter
                .EnumOutputs(target.output_index)
                .map_err(|e| format!("EnumOutputs({}) failed: {e}", target.output_index))?;
            let output1: IDXGIOutput1 = output
                .cast()
                .map_err(|e| format!("QI IDXGIOutput1 failed: {e}"))?;
            let adapter_base: IDXGIAdapter = adapter
                .cast()
                .map_err(|e| format!("QI IDXGIAdapter failed: {e}"))?;

            let mut device_opt: Option<ID3D11Device> = None;
            let mut context_opt: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                Some(&adapter_base),
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device_opt),
                None,
                Some(&mut context_opt),
            )
            .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;

            let device = device_opt.ok_or("D3D11CreateDevice returned null device")?;
            let context = context_opt.ok_or("D3D11CreateDevice returned null context")?;

            let duplication = output1
                .DuplicateOutput(&device)
                .map_err(|e| format!("DuplicateOutput failed: {e}"))?;

            let desc = D3D11_TEXTURE2D_DESC {
                Width: target.info.width,
                Height: target.info.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging_opt: Option<ID3D11Texture2D> = None;
            device
                .CreateTexture2D(&desc, None, Some(&mut staging_opt))
                .map_err(|e| format!("CreateTexture2D staging failed: {e}"))?;
            let staging = staging_opt.ok_or("CreateTexture2D returned null staging texture")?;

            Ok(Self {
                monitor: target.info.clone(),
                _device: device,
                context,
                duplication,
                staging,
                move_buf: Vec::with_capacity(16),
                dirty_buf: Vec::with_capacity(64),
                encode_scratch: TileEncodeScratch::default(),
                cursor_tracker: CursorShapeTracker::new(),
                last_cursor_fallback_poll: Instant::now(),
                has_captured_once: false,
                has_full_staging: false,
                last_gdi_bootstrap_bgra: None,
                need_keyframe: true,
                empty_present_skips: 0,
            })
        }
    }

    pub fn capture_frame(
        &mut self,
        seq: u64,
        timeout_ms: u32,
        quality: u8,
        force_keyframe: bool,
        want_cursor: bool,
    ) -> Result<CaptureOutput, CaptureError> {
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut desktop_resource: Option<IDXGIResource> = None;

        let acq = unsafe {
            self.duplication
                .AcquireNextFrame(timeout_ms, &mut frame_info, &mut desktop_resource)
        };

        if let Err(err) = acq {
            if err.code() == DXGI_ERROR_WAIT_TIMEOUT {
                let cursor = if want_cursor {
                    self.cursor_tracker.poll_cursor_win32(
                        &self.monitor,
                        None,
                        !self.cursor_tracker.has_sent_once() || force_keyframe,
                    )
                } else {
                    None
                };
                // If we need an initial or requested keyframe on a completely static desktop, grab
                // a one-shot GDI snapshot so the client never waits on a black screen.
                if (force_keyframe || !self.has_captured_once)
                    && let Ok(bgra) = capture_gdi_bgra(&self.monitor)
                {
                    let w = self.monitor.width;
                    let h = self.monitor.height;
                    let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                        &bgra,
                        (w as usize) * 4,
                        w,
                        h,
                        0,
                        0,
                        w,
                        h,
                        quality,
                        &mut self.encode_scratch,
                    ) else {
                        return Ok(CaptureOutput { frame: None, cursor });
                    };
                    self.has_captured_once = true;
                    self.need_keyframe = false;
                    return Ok(CaptureOutput {
                        frame: Some((
                            NativeFrameUpdate {
                                seq,
                                width: w,
                                height: h,
                                monitor_index: self.monitor.index,
                                moves: Vec::new(),
                                tiles: vec![tile],
                            },
                            true,
                        )),
                        cursor,
                    });
                }
                return Ok(CaptureOutput { frame: None, cursor });
            }
            if err.code() == DXGI_ERROR_ACCESS_LOST {
                return Err(CaptureError::ReinitRequired("DXGI_ERROR_ACCESS_LOST".into()));
            }
            return Err(CaptureError::ReinitRequired(format!(
                "AcquireNextFrame failed: {err}"
            )));
        }

        let _release_guard = FrameReleaseGuard(&self.duplication);
        let fallback_poll_due =
            self.last_cursor_fallback_poll.elapsed() >= Duration::from_millis(80);
        let cursor = if want_cursor
            && (frame_info.PointerShapeBufferSize > 0
                || frame_info.LastMouseUpdateTime != 0
                || !self.cursor_tracker.has_sent_once()
                || force_keyframe
                || fallback_poll_due)
        {
            self.last_cursor_fallback_poll = Instant::now();
            self.cursor_tracker.poll_cursor_win32(
                &self.monitor,
                Some((&self.duplication, &frame_info)),
                !self.cursor_tracker.has_sent_once() || force_keyframe,
            )
        } else {
            None
        };
        let Some(resource) = desktop_resource else {
            return Ok(CaptureOutput { frame: None, cursor });
        };

        let mut send_keyframe = force_keyframe || self.need_keyframe || !self.has_captured_once;

        // Collect DXGI GPU move & dirty metadata (handling DXGI_ERROR_MORE_DATA with retry)
        let mut move_rects: Vec<MoveRect> = Vec::new();
        let mut dirty_rects: Vec<(u32, u32, u32, u32)> = Vec::new();
        let w = self.monitor.width;
        let h = self.monitor.height;

        if !send_keyframe && frame_info.TotalMetadataBufferSize > 0 {
            let mut move_bytes = 0u32;
            let move_item_sz = std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>();
            let move_cap = (frame_info.TotalMetadataBufferSize as usize / move_item_sz).max(1);
            if self.move_buf.len() < move_cap {
                self.move_buf
                    .resize(move_cap, DXGI_OUTDUPL_MOVE_RECT::default());
            }
            let mut move_res = unsafe {
                self.duplication.GetFrameMoveRects(
                    (self.move_buf.len() * move_item_sz) as u32,
                    self.move_buf.as_mut_ptr(),
                    &mut move_bytes,
                )
            };
            if let Err(ref e) = move_res
                && e.code() == DXGI_ERROR_MORE_DATA
                && move_bytes > 0
            {
                let needed = (move_bytes as usize).div_ceil(move_item_sz);
                self.move_buf
                    .resize(needed, DXGI_OUTDUPL_MOVE_RECT::default());
                move_res = unsafe {
                    self.duplication.GetFrameMoveRects(
                        (self.move_buf.len() * move_item_sz) as u32,
                        self.move_buf.as_mut_ptr(),
                        &mut move_bytes,
                    )
                };
            }
            if move_res.is_ok() {
                let count = (move_bytes as usize) / move_item_sz;
                for mr in &self.move_buf[..count.min(self.move_buf.len())] {
                    let dst_x = mr.DestinationRect.left.max(0);
                    let dst_y = mr.DestinationRect.top.max(0);
                    let dst_r = mr.DestinationRect.right.clamp(0, w as i32);
                    let dst_b = mr.DestinationRect.bottom.clamp(0, h as i32);
                    let rw = dst_r.saturating_sub(dst_x).max(0) as u32;
                    let rh = dst_b.saturating_sub(dst_y).max(0) as u32;
                    let src_x = mr.SourcePoint.x.max(0);
                    let src_y = mr.SourcePoint.y.max(0);
                    if rw > 0
                        && rh > 0
                        && (src_x as u32).saturating_add(rw) <= w
                        && (src_y as u32).saturating_add(rh) <= h
                    {
                        move_rects.push(MoveRect {
                            src_x,
                            src_y,
                            dst_x,
                            dst_y,
                            w: rw,
                            h: rh,
                        });
                    }
                }
            } else {
                // Incomplete move metadata invalidates incremental diff — safely promote to keyframe
                send_keyframe = true;
            }

            if !send_keyframe
                && !collect_dxgi_dirty_rects(
                    &self.duplication,
                    frame_info.TotalMetadataBufferSize,
                    w,
                    h,
                    &mut self.dirty_buf,
                    None,
                    |x, y, rw, rh| dirty_rects.push((x, y, rw, rh)),
                )
            {
                send_keyframe = true;
            }

            if send_keyframe {
                move_rects.clear();
                dirty_rects.clear();
            }
        }

        // Skip video encoding on pure cursor-shape/position updates or empty-rect presents when no
        // desktop pixels changed, while still emitting any captured cursor shape update!
        if !send_keyframe
            && dirty_rects.is_empty()
            && move_rects.is_empty()
            && (frame_info.LastPresentTime == 0
                || frame_info.AccumulatedFrames == 0
                || frame_info.TotalMetadataBufferSize > 0)
        {
            return Ok(CaptureOutput { frame: None, cursor });
        }

        if frame_info.LastPresentTime == 0
            && dirty_rects.is_empty()
            && move_rects.is_empty()
            && !self.has_captured_once
        {
            drop(_release_guard);
            self.empty_present_skips = self.empty_present_skips.saturating_add(1);
            if self.empty_present_skips >= 3
                && let Ok(bgra) = capture_gdi_bgra(&self.monitor)
                && let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                    &bgra,
                    (w as usize) * 4,
                    w,
                    h,
                    0,
                    0,
                    w,
                    h,
                    quality,
                    &mut self.encode_scratch,
                )
            {
                self.has_captured_once = true;
                // Keep need_keyframe=true so the first real DXGI Present refreshes cleanly
                return Ok(CaptureOutput {
                    frame: Some((
                        NativeFrameUpdate {
                            seq,
                            width: w,
                            height: h,
                            monitor_index: self.monitor.index,
                            moves: Vec::new(),
                            tiles: vec![tile],
                        },
                        true,
                    )),
                    cursor,
                });
            }
            return Ok(CaptureOutput { frame: None, cursor });
        }

        // Fast-path: pure GPU move-rect frame (e.g. smooth scrolling) requires ZERO GPU->CPU readback!
        if !send_keyframe && dirty_rects.is_empty() && !move_rects.is_empty() {
            self.has_captured_once = true;
            self.need_keyframe = false;
            return Ok(CaptureOutput {
                frame: Some((
                    NativeFrameUpdate {
                        seq,
                        width: w,
                        height: h,
                        monitor_index: self.monitor.index,
                        moves: move_rects,
                        tiles: Vec::new(),
                    },
                    false,
                )),
                cursor,
            });
        }

        let desktop_tex: ID3D11Texture2D = resource
            .cast()
            .map_err(|e| CaptureError::ReinitRequired(format!("Cast ID3D11Texture2D failed: {e}")))?;

        let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            desktop_tex.GetDesc(&mut tex_desc);
        }
        if tex_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(CaptureError::FallbackToGdi(format!(
                "DXGI output surface format {:?} is non-BGRA8 (e.g. HDR); using tone-mapped GDI capture",
                tex_desc.Format
            )));
        }
        if tex_desc.Width != w || tex_desc.Height != h {
            return Err(CaptureError::ReinitRequired(format!(
                "DXGI desktop size changed ({}×{} -> {}×{})",
                w, h, tex_desc.Width, tex_desc.Height
            )));
        }

        // Coalesce dirty rectangles BEFORE GPU readback so we can use partial CopySubresourceRegion!
        let screen_area = (w as u64).saturating_mul(h as u64).max(1);
        let rects_to_encode: Vec<(u32, u32, u32, u32)> = if send_keyframe || dirty_rects.is_empty() {
            vec![(0, 0, w, h)]
        } else {
            let coalesced = coalesce_dirty_rects(dirty_rects, 24, w, h);
            let total_dirty_area: u64 = coalesced
                .iter()
                .map(|&(_, _, rw, rh)| (rw as u64) * (rh as u64))
                .sum();
            if total_dirty_area * 100 / screen_area >= 70 {
                vec![(0, 0, w, h)]
            } else {
                coalesced
            }
        };

        let copy_area: u64 = rects_to_encode
            .iter()
            .map(|&(_, _, rw, rh)| (rw as u64) * (rh as u64))
            .sum();
        let use_partial_copy = !send_keyframe
            && rects_to_encode.len() <= 24
            && copy_area * 100 / screen_area < 30;

        unsafe {
            if use_partial_copy {
                for &(rx, ry, rw, rh) in &rects_to_encode {
                    let src_box = D3D11_BOX {
                        left: rx,
                        top: ry,
                        front: 0,
                        right: rx + rw,
                        bottom: ry + rh,
                        back: 1,
                    };
                    self.context.CopySubresourceRegion(
                        &self.staging,
                        0,
                        rx,
                        ry,
                        0,
                        &desktop_tex,
                        0,
                        Some(&src_box),
                    );
                }
            } else {
                self.context.CopyResource(&self.staging, &desktop_tex);
                self.has_full_staging = true;
            }
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| CaptureError::ReinitRequired(format!("Staging Map failed: {e}")))?;
        }
        let _unmap_guard = StagingUnmapGuard {
            ctx: &self.context,
            tex: &self.staging,
        };

        let row_pitch = mapped.RowPitch as usize;
        let compact_stride = (w as usize) * 4;
        if mapped.pData.is_null() || row_pitch < compact_stride {
            return Err(CaptureError::ReinitRequired(format!(
                "Invalid DXGI staging map (null={}, pitch={}, stride={})",
                mapped.pData.is_null(),
                row_pitch,
                compact_stride
            )));
        }
        let Some(total_mapped) = row_pitch.checked_mul(h as usize) else {
            return Err(CaptureError::ReinitRequired(
                "DXGI mapped buffer size overflow".into(),
            ));
        };
        let bgra_slice =
            unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_mapped) };

        self.has_captured_once = true;
        self.need_keyframe = false;

        if send_keyframe {
            let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                bgra_slice,
                row_pitch,
                w,
                h,
                0,
                0,
                w,
                h,
                quality,
                &mut self.encode_scratch,
            ) else {
                return Ok(CaptureOutput { frame: None, cursor });
            };
            return Ok(CaptureOutput {
                frame: Some((
                    NativeFrameUpdate {
                        seq,
                        width: w,
                        height: h,
                        monitor_index: self.monitor.index,
                        moves: Vec::new(),
                        tiles: vec![tile],
                    },
                    true,
                )),
                cursor,
            });
        }

        let mut dirty_tiles = Vec::with_capacity(rects_to_encode.len());
        for (rx, ry, rw, rh) in rects_to_encode {
            if rw == 0 || rh == 0 {
                continue;
            }
            if let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                bgra_slice,
                row_pitch,
                w,
                h,
                rx,
                ry,
                rw,
                rh,
                quality,
                &mut self.encode_scratch,
            ) {
                dirty_tiles.push(tile);
            }
        }

        if move_rects.is_empty() && dirty_tiles.is_empty() {
            return Ok(CaptureOutput { frame: None, cursor });
        }

        Ok(CaptureOutput {
            frame: Some((
                NativeFrameUpdate {
                    seq,
                    width: w,
                    height: h,
                    monitor_index: self.monitor.index,
                    moves: move_rects,
                    tiles: dirty_tiles,
                },
                false,
            )),
            cursor,
        })
    }

    pub fn capture_for_video<F>(
        &mut self,
        timeout_ms: u32,
        force_keyframe: bool,
        want_cursor: bool,
        lossless_dirty_seq: Option<u64>,
        mut on_bgra: F,
    ) -> Result<(Option<NativeCursorShapeUpdate>, Option<NativeFrameUpdate>), CaptureError>
    where
        F: FnMut(&[u8], usize, u32, u32, bool),
    {
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut desktop_resource: Option<IDXGIResource> = None;

        let acq = unsafe {
            self.duplication
                .AcquireNextFrame(timeout_ms, &mut frame_info, &mut desktop_resource)
        };
        if let Err(e) = acq {
            if e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                let cursor = if want_cursor {
                    self.cursor_tracker.poll_cursor_win32(
                        &self.monitor,
                        None,
                        !self.cursor_tracker.has_sent_once() || force_keyframe,
                    )
                } else {
                    None
                };
                if !self.has_captured_once || force_keyframe {
                    let w = self.monitor.width;
                    let h = self.monitor.height;
                    if let Ok(bgra) = capture_gdi_bgra(&self.monitor) {
                        self.has_captured_once = true;
                        on_bgra(&bgra, (w as usize) * 4, w, h, true);
                        if !self.has_full_staging {
                            self.last_gdi_bootstrap_bgra = Some(bgra);
                        }
                    }
                }
                return Ok((cursor, None));
            }
            if e.code() == DXGI_ERROR_ACCESS_LOST {
                return Err(CaptureError::ReinitRequired("DXGI_ERROR_ACCESS_LOST".into()));
            }
            return Err(CaptureError::ReinitRequired(format!("AcquireNextFrame: {e}")));
        }

        let _release_guard = FrameReleaseGuard(&self.duplication);
        let fallback_poll_due =
            self.last_cursor_fallback_poll.elapsed() >= Duration::from_millis(80);
        let cursor = if want_cursor
            && (frame_info.PointerShapeBufferSize > 0
                || frame_info.LastMouseUpdateTime != 0
                || !self.cursor_tracker.has_sent_once()
                || force_keyframe
                || fallback_poll_due)
        {
            self.last_cursor_fallback_poll = Instant::now();
            self.cursor_tracker.poll_cursor_win32(
                &self.monitor,
                Some((&self.duplication, &frame_info)),
                !self.cursor_tracker.has_sent_once() || force_keyframe,
            )
        } else {
            None
        };

        let Some(resource) = desktop_resource else {
            return Ok((cursor, None));
        };

        let w = self.monitor.width;
        let h = self.monitor.height;
        let send_keyframe = force_keyframe || self.need_keyframe || !self.has_captured_once;

        if !send_keyframe
            && (frame_info.LastPresentTime == 0 || frame_info.AccumulatedFrames == 0)
        {
            return Ok((cursor, None));
        }

        if frame_info.LastPresentTime == 0 && !self.has_captured_once {
            drop(_release_guard);
            self.empty_present_skips = self.empty_present_skips.saturating_add(1);
            if self.empty_present_skips >= 3
                && let Ok(bgra) = capture_gdi_bgra(&self.monitor)
            {
                self.has_captured_once = true;
                on_bgra(&bgra, (w as usize) * 4, w, h, true);
                if !self.has_full_staging {
                    self.last_gdi_bootstrap_bgra = Some(bgra);
                }
            }
            return Ok((cursor, None));
        }

        // Collect DXGI dirty rects when hybrid small-region lossless LZ4 updates are enabled so
        // tiny edits (VS Code blinking caret, typed line, hover) never overwrite crisp RGB444 text
        // with a full-screen 4:2:0 video frame.
        let mut small_dirty_rects = [(0u32, 0u32, 0u32, 0u32); HYBRID_SMALL_DIRTY_MAX_RECTS];
        let mut small_dirty_len = 0usize;
        let can_try_small_lossless = lossless_dirty_seq.is_some()
            && !send_keyframe
            && self.has_full_staging
            && self.has_captured_once
            && frame_info.TotalMetadataBufferSize > 0;
        if can_try_small_lossless {
            let mut move_bytes = 0u32;
            let move_item_sz = std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>();
            let move_cap = (frame_info.TotalMetadataBufferSize as usize / move_item_sz).max(1);
            if self.move_buf.len() < move_cap {
                self.move_buf
                    .resize(move_cap, DXGI_OUTDUPL_MOVE_RECT::default());
            }
            let move_res = unsafe {
                self.duplication.GetFrameMoveRects(
                    (self.move_buf.len() * move_item_sz) as u32,
                    self.move_buf.as_mut_ptr(),
                    &mut move_bytes,
                )
            };
            if move_res.is_ok() && move_bytes == 0 {
                let ok = collect_dxgi_dirty_rects(
                    &self.duplication,
                    frame_info.TotalMetadataBufferSize,
                    w,
                    h,
                    &mut self.dirty_buf,
                    Some(HYBRID_SMALL_DIRTY_MAX_RECTS),
                    |x, y, rw, rh| {
                        if small_dirty_len < HYBRID_SMALL_DIRTY_MAX_RECTS {
                            small_dirty_rects[small_dirty_len] = (x, y, rw, rh);
                            small_dirty_len += 1;
                        }
                    },
                );
                if !ok {
                    small_dirty_len = 0;
                }
            }
        }

        let desktop_tex: ID3D11Texture2D = resource
            .cast()
            .map_err(|e| CaptureError::ReinitRequired(format!("Cast ID3D11Texture2D failed: {e}")))?;

        let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            desktop_tex.GetDesc(&mut tex_desc);
        }
        if tex_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(CaptureError::FallbackToGdi(format!(
                "DXGI output surface format {:?} is non-BGRA8 (e.g. HDR); using tone-mapped GDI capture",
                tex_desc.Format
            )));
        }
        if tex_desc.Width != w || tex_desc.Height != h {
            return Err(CaptureError::ReinitRequired(format!(
                "DXGI desktop size changed ({}×{} -> {}×{})",
                w, h, tex_desc.Width, tex_desc.Height
            )));
        }

        unsafe {
            self.context.CopyResource(&self.staging, &desktop_tex);
        }
        self.has_full_staging = true;
        self.last_gdi_bootstrap_bgra = None;

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| CaptureError::ReinitRequired(format!("Staging Map failed: {e}")))?;
        }
        let _unmap_guard = StagingUnmapGuard {
            ctx: &self.context,
            tex: &self.staging,
        };

        let row_pitch = mapped.RowPitch as usize;
        let compact_stride = (w as usize) * 4;
        if mapped.pData.is_null() || row_pitch < compact_stride {
            return Err(CaptureError::ReinitRequired(format!(
                "Invalid DXGI staging map (null={}, pitch={}, stride={})",
                mapped.pData.is_null(),
                row_pitch,
                compact_stride
            )));
        }
        let Some(total_mapped) = row_pitch.checked_mul(h as usize) else {
            return Err(CaptureError::ReinitRequired(
                "DXGI mapped buffer size overflow".into(),
            ));
        };
        let bgra_slice =
            unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_mapped) };

        self.has_captured_once = true;
        self.need_keyframe = false;

        if let Some(seq) = lossless_dirty_seq
            && small_dirty_len > 0
            && let Some(update) = try_encode_small_dirty_lossless_lz4(
                seq,
                self.monitor.index,
                bgra_slice,
                row_pitch,
                w,
                h,
                &small_dirty_rects[..small_dirty_len],
                &mut self.encode_scratch,
            )
        {
            return Ok((cursor, Some(update)));
        }

        on_bgra(bgra_slice, row_pitch, w, h, send_keyframe);
        Ok((cursor, None))
    }

    pub fn encode_last_frame_lossless_lz4(&mut self, seq: u64) -> Option<NativeFrameUpdate> {
        let w = self.monitor.width;
        let h = self.monitor.height;
        if !self.has_full_staging {
            let bgra = self.last_gdi_bootstrap_bgra.as_ref()?;
            let stride = (w as usize) * 4;
            if bgra.len() < stride.saturating_mul(h as usize) {
                return None;
            }
            return encode_lossless_lz4_strips(
                seq,
                self.monitor.index,
                bgra,
                stride,
                w,
                h,
                &mut self.encode_scratch,
            );
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .ok()?;
        }
        let _unmap_guard = StagingUnmapGuard {
            ctx: &self.context,
            tex: &self.staging,
        };
        let row_pitch = mapped.RowPitch as usize;
        let compact_stride = (w as usize) * 4;
        if mapped.pData.is_null() || row_pitch < compact_stride {
            return None;
        }
        let total_mapped = row_pitch.checked_mul(h as usize)?;
        let bgra_slice =
            unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_mapped) };
        encode_lossless_lz4_strips(
            seq,
            self.monitor.index,
            bgra_slice,
            row_pitch,
            w,
            h,
            &mut self.encode_scratch,
        )
    }
}

#[cfg(target_os = "windows")]
struct PersistentGdiSurface {
    width: u32,
    height: u32,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits_ptr: *mut u8,
    byte_len: usize,
}

#[cfg(target_os = "windows")]
impl PersistentGdiSurface {
    fn new(width: u32, height: u32) -> Result<Self, String> {
        let w = width.clamp(1, 7680);
        let h = height.clamp(1, 4320);
        let byte_len = (w as usize)
            .checked_mul(h as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "GDI surface dimensions overflow".to_string())?;
        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return Err("GetDC(NULL) failed".into());
            }
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.is_invalid() {
                let _ = ReleaseDC(None, screen_dc);
                return Err("CreateCompatibleDC failed".into());
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // top-down 32bpp BGRA DIBSection
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits_void: *mut std::ffi::c_void = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(
                Some(screen_dc),
                &bmi,
                DIB_RGB_COLORS,
                &mut bits_void,
                None,
                0,
            ) {
                Ok(bmp) if !bmp.is_invalid() && !bits_void.is_null() => bmp,
                Ok(bmp) => {
                    if !bmp.is_invalid() {
                        let _ = DeleteObject(bmp.into());
                    }
                    let _ = DeleteDC(mem_dc);
                    let _ = ReleaseDC(None, screen_dc);
                    return Err("CreateDIBSection returned null surface".into());
                }
                Err(e) => {
                    let _ = DeleteDC(mem_dc);
                    let _ = ReleaseDC(None, screen_dc);
                    return Err(format!("CreateDIBSection failed: {e}"));
                }
            };
            let old_obj = SelectObject(mem_dc, bitmap.into());
            let _ = ReleaseDC(None, screen_dc);
            Ok(Self {
                width: w,
                height: h,
                mem_dc,
                bitmap,
                old_obj,
                bits_ptr: bits_void as *mut u8,
                byte_len,
            })
        }
    }

    fn capture(&mut self, mon_x: i32, mon_y: i32) -> Result<&[u8], String> {
        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return Err("GetDC(NULL) failed".into());
            }
            let w = self.width as i32;
            let h = self.height as i32;
            let blt_res = BitBlt(
                self.mem_dc,
                0,
                0,
                w,
                h,
                Some(screen_dc),
                mon_x,
                mon_y,
                SRCCOPY | CAPTUREBLT,
            )
            .or_else(|_| {
                BitBlt(
                    self.mem_dc,
                    0,
                    0,
                    w,
                    h,
                    Some(screen_dc),
                    mon_x,
                    mon_y,
                    SRCCOPY,
                )
            });
            let _ = ReleaseDC(None, screen_dc);
            if blt_res.is_err() {
                return Err("GDI BitBlt capture failed".into());
            }
            Ok(std::slice::from_raw_parts(self.bits_ptr, self.byte_len))
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for PersistentGdiSurface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.mem_dc, self.old_obj);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

pub struct GdiCapturer {
    pub monitor: MonitorInfo,
    #[cfg(target_os = "windows")]
    surface: Option<PersistentGdiSurface>,
    prev_bgra: Vec<u8>,
    encode_scratch: TileEncodeScratch,
    cursor_tracker: CursorShapeTracker,
    last_capture: Option<Instant>,
}

impl GdiCapturer {
    pub fn new(monitor: MonitorInfo) -> Self {
        Self {
            monitor,
            #[cfg(target_os = "windows")]
            surface: None,
            prev_bgra: Vec::new(),
            encode_scratch: TileEncodeScratch::default(),
            cursor_tracker: CursorShapeTracker::new(),
            last_capture: None,
        }
    }

    pub fn capture_frame(
        &mut self,
        seq: u64,
        timeout_ms: u32,
        quality: u8,
        force_keyframe: bool,
        want_cursor: bool,
    ) -> Result<CaptureOutput, CaptureError> {
        let min_interval = std::time::Duration::from_millis(timeout_ms.clamp(16, 100) as u64);
        if let Some(prev) = self.last_capture {
            let elapsed = prev.elapsed();
            if elapsed < min_interval && !force_keyframe {
                std::thread::sleep(min_interval - elapsed);
            }
        }
        self.last_capture = Some(Instant::now());

        let cursor = if want_cursor {
            #[cfg(target_os = "windows")]
            {
                self.cursor_tracker.poll_cursor_win32(
                    &self.monitor,
                    None,
                    !self.cursor_tracker.has_sent_once() || force_keyframe,
                )
            }
            #[cfg(not(target_os = "windows"))]
            {
                self.cursor_tracker.poll_cursor_non_windows()
            }
        } else {
            None
        };

        let w = self.monitor.width.clamp(1, 7680);
        let h = self.monitor.height.clamp(1, 4320);
        let stride = (w as usize) * 4;

        #[cfg(target_os = "windows")]
        let bgra_guard_slice: &[u8] = {
            let need_init = self
                .surface
                .as_ref()
                .map(|s| s.width != w || s.height != h)
                .unwrap_or(true);
            if need_init {
                self.surface = Some(
                    PersistentGdiSurface::new(w, h).map_err(CaptureError::ReinitRequired)?,
                );
            }
            self.surface
                .as_mut()
                .unwrap()
                .capture(self.monitor.x, self.monitor.y)
                .map_err(CaptureError::ReinitRequired)?
        };
        #[cfg(not(target_os = "windows"))]
        let owned_fallback = capture_gdi_bgra(&self.monitor).map_err(CaptureError::ReinitRequired)?;
        #[cfg(not(target_os = "windows"))]
        let bgra_guard_slice: &[u8] = &owned_fallback;

        if force_keyframe || self.prev_bgra.len() != bgra_guard_slice.len() {
            let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                bgra_guard_slice,
                stride,
                w,
                h,
                0,
                0,
                w,
                h,
                quality,
                &mut self.encode_scratch,
            ) else {
                return Ok(CaptureOutput { frame: None, cursor });
            };
            self.prev_bgra.resize(bgra_guard_slice.len(), 0);
            self.prev_bgra.copy_from_slice(bgra_guard_slice);
            return Ok(CaptureOutput {
                frame: Some((
                    NativeFrameUpdate {
                        seq,
                        width: w,
                        height: h,
                        monitor_index: self.monitor.index,
                        moves: Vec::new(),
                        tiles: vec![tile],
                    },
                    true,
                )),
                cursor,
            });
        }

        // Diff in 64x64 blocks, selectively updating `prev_bgra` only for changed blocks,
        // and coalescing horizontal runs + matching vertical strips!
        const BLOCK: u32 = 64;
        let mut dirty_rects: Vec<(u32, u32, u32, u32)> = Vec::new();
        let mut by = 0u32;
        while by < h {
            let bh = BLOCK.min(h - by);
            let mut run_start: Option<u32> = None;
            let mut bx = 0u32;
            while bx < w {
                let bw = BLOCK.min(w - bx);
                let mut block_changed = false;
                for row in by..(by + bh) {
                    let off = (row as usize) * stride + (bx as usize) * 4;
                    let len = (bw as usize) * 4;
                    if bgra_guard_slice[off..off + len] != self.prev_bgra[off..off + len] {
                        block_changed = true;
                        break;
                    }
                }
                if block_changed {
                    for row in by..(by + bh) {
                        let off = (row as usize) * stride + (bx as usize) * 4;
                        let len = (bw as usize) * 4;
                        self.prev_bgra[off..off + len]
                            .copy_from_slice(&bgra_guard_slice[off..off + len]);
                    }
                    if run_start.is_none() {
                        run_start = Some(bx);
                    }
                } else if let Some(sx) = run_start.take() {
                    push_or_extend_vertical(&mut dirty_rects, sx, by, bx - sx, bh);
                }
                bx += bw;
            }
            if let Some(sx) = run_start {
                push_or_extend_vertical(&mut dirty_rects, sx, by, w - sx, bh);
            }
            by += bh;
        }

        if dirty_rects.is_empty() {
            return Ok(CaptureOutput { frame: None, cursor });
        }

        let coalesced = coalesce_dirty_rects(dirty_rects, 24, w, h);
        let total_area: u64 = coalesced
            .iter()
            .map(|&(_, _, rw, rh)| (rw as u64) * (rh as u64))
            .sum();
        let screen_area = (w as u64).saturating_mul(h as u64).max(1);
        let rects_to_encode = if total_area * 100 / screen_area >= 65 {
            vec![(0, 0, w, h)]
        } else {
            coalesced
        };

        let mut dirty_tiles = Vec::with_capacity(rects_to_encode.len());
        for (rx, ry, rw, rh) in rects_to_encode {
            if let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                bgra_guard_slice,
                stride,
                w,
                h,
                rx,
                ry,
                rw,
                rh,
                quality,
                &mut self.encode_scratch,
            ) {
                dirty_tiles.push(tile);
            }
        }

        if dirty_tiles.is_empty() {
            return Ok(CaptureOutput { frame: None, cursor });
        }

        Ok(CaptureOutput {
            frame: Some((
                NativeFrameUpdate {
                    seq,
                    width: w,
                    height: h,
                    monitor_index: self.monitor.index,
                    moves: Vec::new(),
                    tiles: dirty_tiles,
                },
                false,
            )),
            cursor,
        })
    }

    pub fn capture_for_video<F>(
        &mut self,
        timeout_ms: u32,
        force_keyframe: bool,
        want_cursor: bool,
        lossless_dirty_seq: Option<u64>,
        mut on_bgra: F,
    ) -> Result<(Option<NativeCursorShapeUpdate>, Option<NativeFrameUpdate>), CaptureError>
    where
        F: FnMut(&[u8], usize, u32, u32, bool),
    {
        let min_interval = std::time::Duration::from_millis(timeout_ms.clamp(16, 100) as u64);
        if let Some(prev) = self.last_capture {
            let elapsed = prev.elapsed();
            if elapsed < min_interval && !force_keyframe {
                std::thread::sleep(min_interval - elapsed);
            }
        }
        self.last_capture = Some(Instant::now());

        let cursor = if want_cursor {
            self.cursor_tracker.poll_cursor_win32(
                &self.monitor,
                None,
                !self.cursor_tracker.has_sent_once() || force_keyframe,
            )
        } else {
            None
        };

        let w = self.monitor.width;
        let h = self.monitor.height;
        let stride = (w as usize) * 4;

        #[cfg(target_os = "windows")]
        let bgra_guard_slice: &[u8] = {
            let need_init = self
                .surface
                .as_ref()
                .map(|s| s.width != w || s.height != h)
                .unwrap_or(true);
            if need_init {
                self.surface = Some(
                    PersistentGdiSurface::new(w, h).map_err(CaptureError::ReinitRequired)?,
                );
            }
            self.surface
                .as_mut()
                .unwrap()
                .capture(self.monitor.x, self.monitor.y)
                .map_err(CaptureError::ReinitRequired)?
        };
        #[cfg(not(target_os = "windows"))]
        let owned_fallback = capture_gdi_bgra(&self.monitor).map_err(CaptureError::ReinitRequired)?;
        #[cfg(not(target_os = "windows"))]
        let bgra_guard_slice: &[u8] = &owned_fallback;

        let had_prev = self.prev_bgra.len() == bgra_guard_slice.len() && !self.prev_bgra.is_empty();
        if !force_keyframe && had_prev {
            if let Some(seq) = lossless_dirty_seq {
                let Some(bbox) = compute_diff_bbox_bgra(&self.prev_bgra, bgra_guard_slice, w, h)
                else {
                    return Ok((cursor, None));
                };
                self.prev_bgra.copy_from_slice(bgra_guard_slice);
                if let Some(rect) = bbox
                    && let Some(update) = try_encode_small_dirty_lossless_lz4(
                        seq,
                        self.monitor.index,
                        &self.prev_bgra,
                        stride,
                        w,
                        h,
                        &[rect],
                        &mut self.encode_scratch,
                    )
                {
                    return Ok((cursor, Some(update)));
                }
                on_bgra(&self.prev_bgra, stride, w, h, false);
                return Ok((cursor, None));
            }
            if self.prev_bgra.as_slice() == bgra_guard_slice {
                return Ok((cursor, None));
            }
        }
        self.prev_bgra.resize(bgra_guard_slice.len(), 0);
        self.prev_bgra.copy_from_slice(bgra_guard_slice);
        on_bgra(bgra_guard_slice, stride, w, h, force_keyframe);
        Ok((cursor, None))
    }

    pub fn encode_last_frame_lossless_lz4(&mut self, seq: u64) -> Option<NativeFrameUpdate> {
        let w = self.monitor.width;
        let h = self.monitor.height;
        let stride = (w as usize) * 4;
        if self.prev_bgra.len() < stride.saturating_mul(h as usize) || self.prev_bgra.is_empty() {
            return None;
        }
        encode_lossless_lz4_strips(
            seq,
            self.monitor.index,
            &self.prev_bgra,
            stride,
            w,
            h,
            &mut self.encode_scratch,
        )
    }
}

/// Maximum fraction of screen area (6% ≈ 124k px on 1080p) eligible for hybrid lossless LZ4
/// dirty-rect updates while Media Foundation video mode is active with lossless text refinement.
const HYBRID_SMALL_DIRTY_MAX_AREA_PCT: u64 = 6;
/// Maximum number of discrete DXGI dirty rects handled on the hybrid small-LZ4 fast path.
const HYBRID_SMALL_DIRTY_MAX_RECTS: usize = 16;
/// Maximum encoded LZ4 wire size (192 KiB) for a hybrid small-dirty update; noisier patches
/// (e.g. an embedded photo/video clip inside <=6% area) fall straight through to H.264/HEVC.
const HYBRID_SMALL_DIRTY_MAX_WIRE_BYTES: usize = 192 * 1024;

/// Attempts to encode small dirty UI updates (caret blink, typed line, hover, small popup) as
/// strictly lossless LZ4 RGBA (`jpeg_quality = 100`) so YUV 4:2:0 video never washes out vivid
/// ClearType syntax-highlighted text elsewhere on screen. Returns `None` if area > 6%,
/// `rects` is empty / > 16, or encoded wire bytes exceed `192 KiB`.
#[allow(clippy::too_many_arguments)]
fn try_encode_small_dirty_lossless_lz4(
    seq: u64,
    monitor_index: u32,
    bgra: &[u8],
    row_pitch: usize,
    w: u32,
    h: u32,
    rects: &[(u32, u32, u32, u32)],
    scratch: &mut TileEncodeScratch,
) -> Option<NativeFrameUpdate> {
    if w == 0 || h == 0 || rects.is_empty() || rects.len() > HYBRID_SMALL_DIRTY_MAX_RECTS {
        return None;
    }
    let total_area = (w as u64).checked_mul(h as u64)?;
    let max_area = (total_area.saturating_mul(HYBRID_SMALL_DIRTY_MAX_AREA_PCT)) / 100;
    if max_area == 0 {
        return None;
    }

    let mut dirty_area = 0u64;
    for &(rx, ry, rw, rh) in rects {
        if rx >= w || ry >= h || rw == 0 || rh == 0 {
            continue;
        }
        let cw = rw.min(w - rx) as u64;
        let ch = rh.min(h - ry) as u64;
        dirty_area = dirty_area.saturating_add(cw.saturating_mul(ch));
        if dirty_area > max_area {
            return None;
        }
    }
    if dirty_area == 0 {
        return None;
    }

    let mut tiles = Vec::with_capacity(rects.len());
    let mut wire_bytes = 0usize;
    for &(rx, ry, rw, rh) in rects {
        if rx >= w || ry >= h || rw == 0 || rh == 0 {
            continue;
        }
        let cw = rw.min(w - rx);
        let ch = rh.min(h - ry);
        let tile = encode_dirty_tile_from_bgra_with_scratch(
            bgra,
            row_pitch,
            w,
            h,
            rx,
            ry,
            cw,
            ch,
            100, // 100 = strictly lossless LZ4 RGBA (never JPEG!)
            scratch,
        )?;
        wire_bytes = wire_bytes.saturating_add(tile.payload.len() + 32);
        if wire_bytes > HYBRID_SMALL_DIRTY_MAX_WIRE_BYTES {
            return None;
        }
        tiles.push(tile);
    }
    if tiles.is_empty() {
        return None;
    }
    Some(NativeFrameUpdate {
        seq,
        width: w,
        height: h,
        monitor_index,
        moves: Vec::new(),
        tiles,
    })
}

/// Computes the tight bounding box of changed pixels between two tightly-packed BGRA frames:
/// - `None`: frames are byte-identical (no update needed).
/// - `Some(None)`: frames differ across `> HYBRID_SMALL_DIRTY_MAX_AREA_PCT` (use video codec).
/// - `Some(Some((x, y, w, h)))`: tight small changed rect suitable for lossless LZ4 fast path.
fn compute_diff_bbox_bgra(
    prev: &[u8],
    curr: &[u8],
    w: u32,
    h: u32,
) -> Option<Option<(u32, u32, u32, u32)>> {
    let stride = (w as usize).checked_mul(4)?;
    let expected = stride.checked_mul(h as usize)?;
    if prev.len() < expected || curr.len() < expected || w == 0 || h == 0 {
        return Some(None);
    }
    let max_area = ((w as u64) * (h as u64) * HYBRID_SMALL_DIRTY_MAX_AREA_PCT) / 100;

    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut any = false;

    for y in 0..h {
        let row_off = (y as usize) * stride;
        let pr = &prev[row_off..row_off + stride];
        let cr = &curr[row_off..row_off + stride];
        if pr == cr {
            continue;
        }
        let mut row_left = w;
        let mut row_right = 0u32;
        for x in 0..w {
            let xo = (x as usize) * 4;
            if pr[xo..xo + 3] != cr[xo..xo + 3] {
                row_left = x;
                break;
            }
        }
        if row_left == w {
            continue;
        }
        for x in (row_left..w).rev() {
            let xo = (x as usize) * 4;
            if pr[xo..xo + 3] != cr[xo..xo + 3] {
                row_right = x;
                break;
            }
        }
        if !any {
            any = true;
            min_y = y;
        }
        max_y = y;
        min_x = min_x.min(row_left);
        max_x = max_x.max(row_right);
        let bw = (max_x - min_x + 1) as u64;
        let bh = (max_y - min_y + 1) as u64;
        if bw.saturating_mul(bh) > max_area {
            return Some(None);
        }
    }
    if !any {
        None
    } else {
        Some(Some((min_x, min_y, max_x - min_x + 1, max_y - min_y + 1)))
    }
}

/// Encodes a full BGRA surface as 100% lossless LZ4 RGBA strips (`quality = 100`) capped safely
/// below `MAX_NATIVE_PACKET_BYTES` so post-motion text polish never triggers wire-limit errors.
fn encode_lossless_lz4_strips(
    seq: u64,
    monitor_index: u32,
    bgra: &[u8],
    row_pitch: usize,
    w: u32,
    h: u32,
    scratch: &mut TileEncodeScratch,
) -> Option<NativeFrameUpdate> {
    const STRIP_H: u32 = 256;
    const MAX_POLISH_WIRE_BYTES: usize = 18 * 1024 * 1024;
    let mut tiles = Vec::with_capacity((h.div_ceil(STRIP_H)) as usize);
    let mut total_bytes = 0usize;
    let mut y = 0u32;
    while y < h {
        let sh = STRIP_H.min(h - y);
        let tile = encode_dirty_tile_from_bgra_with_scratch(
            bgra,
            row_pitch,
            w,
            h,
            0,
            y,
            w,
            sh,
            100, // 100 = strictly lossless LZ4 RGBA (never JPEG!)
            scratch,
        )?;
        total_bytes = total_bytes.saturating_add(tile.payload.len() + 32);
        if total_bytes > MAX_POLISH_WIRE_BYTES {
            return None;
        }
        tiles.push(tile);
        y += sh;
    }
    if tiles.is_empty() {
        return None;
    }
    Some(NativeFrameUpdate {
        seq,
        width: w,
        height: h,
        monitor_index,
        moves: Vec::new(),
        tiles,
    })
}

fn push_or_extend_vertical(
    rects: &mut Vec<(u32, u32, u32, u32)>,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) {
    for r in rects.iter_mut().rev() {
        if r.0 == x && r.2 == w && r.1 + r.3 == y {
            r.3 += h;
            return;
        }
    }
    rects.push((x, y, w, h));
}

fn capture_gdi_bgra(monitor: &MonitorInfo) -> Result<Vec<u8>, String> {
    #[cfg(target_os = "windows")]
    unsafe {
        let w = monitor.width.max(1) as i32;
        let h = monitor.height.max(1) as i32;
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err("GetDC(NULL) failed".into());
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            let _ = ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleDC failed".into());
        }
        let bitmap = CreateCompatibleBitmap(screen_dc, w, h);
        if bitmap.is_invalid() {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleBitmap failed".into());
        }
        let old = SelectObject(mem_dc, bitmap.into());
        let blt_res = BitBlt(
            mem_dc,
            0,
            0,
            w,
            h,
            Some(screen_dc),
            monitor.x,
            monitor.y,
            SRCCOPY | CAPTUREBLT,
        )
        .or_else(|_| {
            BitBlt(
                mem_dc,
                0,
                0,
                w,
                h,
                Some(screen_dc),
                monitor.x,
                monitor.y,
                SRCCOPY,
            )
        });

        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let dib_lines = if blt_res.is_ok() {
            GetDIBits(
                mem_dc,
                bitmap,
                0,
                h as u32,
                Some(buf.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);

        if blt_res.is_err() || dib_lines == 0 {
            return Err("GDI BitBlt/GetDIBits capture failed".into());
        }
        Ok(buf)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let w = monitor.width.max(1) as usize;
        let h = monitor.height.max(1) as usize;
        Ok(vec![0u8; w * h * 4])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_tracker_dedupes_invalidates_and_preserves_dxgi_hidden_state() {
        let mut tracker = CursorShapeTracker::new();
        assert!(!tracker.has_sent_once());

        let arrow = build_standard_cursor_update(true, StandardCursorKind::Arrow);
        assert!(tracker.emit_if_changed(arrow.clone()).is_some());
        assert!(tracker.has_sent_once());
        // Identical shape is suppressed
        assert!(tracker.emit_if_changed(arrow.clone()).is_none());

        // DXGI hidden visibility persists across WAIT_TIMEOUT (dxgi_mouse_updated=false)
        assert_eq!(tracker.update_dxgi_visibility(true, Some(false)), Some(false));
        assert_eq!(tracker.update_dxgi_visibility(false, None), Some(false));
        assert_eq!(tracker.update_dxgi_visibility(true, Some(true)), Some(true));

        // invalidate() clears both dedupe cache and remembered DXGI visibility
        tracker.invalidate();
        assert!(!tracker.has_sent_once());
        assert_eq!(tracker.update_dxgi_visibility(false, None), None);
        assert!(tracker.emit_if_changed(arrow).is_some());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn point_on_monitor_handles_negative_multimonitor_origin() {
        let left_mon = MonitorInfo {
            index: 1,
            name: "Display 2".into(),
            width: 1920,
            height: 1080,
            x: -1920,
            y: -120,
            primary: false,
        };
        assert!(point_on_monitor(POINT { x: -1920, y: -120 }, &left_mon));
        assert!(point_on_monitor(POINT { x: -1, y: 959 }, &left_mon));
        assert!(!point_on_monitor(POINT { x: 0, y: 0 }, &left_mon));
        assert!(!point_on_monitor(POINT { x: -1921, y: 0 }, &left_mon));
    }

    #[test]
    fn hybrid_small_dirty_lossless_lz4_handles_caret_rejects_large_and_noisy_rects() {
        use versyxdesk_core::desktop::native_proto::TileEncoding;

        let w = 320u32;
        let h = 200u32;
        let stride = (w as usize) * 4;
        let mut bgra = vec![0x1Eu8; stride * (h as usize)];
        // Paint a vivid VS Code keyword teal pixel block in a 4×18 caret rect
        for y in 40..58usize {
            for x in 60..64usize {
                let o = y * stride + x * 4;
                bgra[o] = 0xB0; // B
                bgra[o + 1] = 0xC9; // G
                bgra[o + 2] = 0x4E; // R
                bgra[o + 3] = 0xFF;
            }
        }
        let mut scratch = TileEncodeScratch::default();

        // Small caret rect encodes strictly lossless LZ4 RGBA with exact R/G/B preserved
        let upd = try_encode_small_dirty_lossless_lz4(
            7,
            0,
            &bgra,
            stride,
            w,
            h,
            &[(60, 40, 4, 18)],
            &mut scratch,
        )
        .expect("caret rect should take hybrid lossless LZ4 fast path");
        assert_eq!(upd.seq, 7);
        assert_eq!(upd.tiles.len(), 1);
        assert!(matches!(
            upd.tiles[0].encoding,
            TileEncoding::Lz4Rgba | TileEncoding::RawRgba
        ));

        // > 6% area (100×50 = 5,000 > 3,840) must fall through to H.264/HEVC (None)
        assert!(
            try_encode_small_dirty_lossless_lz4(
                8,
                0,
                &bgra,
                stride,
                w,
                h,
                &[(0, 0, 100, 50)],
                &mut scratch,
            )
            .is_none()
        );

        // > 16 rects must fall through
        let many_rects: Vec<(u32, u32, u32, u32)> = (0..17).map(|i| (i * 2, 0, 1, 1)).collect();
        assert!(
            try_encode_small_dirty_lossless_lz4(9, 0, &bgra, stride, w, h, &many_rects, &mut scratch)
                .is_none()
        );

        // Empty rects must return None
        assert!(
            try_encode_small_dirty_lossless_lz4(10, 0, &bgra, stride, w, h, &[], &mut scratch)
                .is_none()
        );

        // Tight GDI diff bbox: identical -> None, small change -> tight rect, large -> Some(None)
        let prev = bgra.clone();
        assert_eq!(compute_diff_bbox_bgra(&prev, &bgra, w, h), None);
        let mut small_curr = prev.clone();
        let o = (45 * stride) + (62 * 4);
        small_curr[o] = 0xFF;
        assert_eq!(
            compute_diff_bbox_bgra(&prev, &small_curr, w, h),
            Some(Some((62, 45, 1, 1)))
        );
        // Alpha-only differences must be ignored so GDI never treats invisible alpha noise as dirty
        let mut alpha_only = prev.clone();
        alpha_only[o + 3] = 0x00;
        assert_eq!(compute_diff_bbox_bgra(&prev, &alpha_only, w, h), None);

        let mut large_curr = prev.clone();
        for y in 0..80usize {
            let off = y * stride + 100 * 4;
            large_curr[off] = 0xFF;
        }
        large_curr[0] = 0xFF;
        assert_eq!(compute_diff_bbox_bgra(&prev, &large_curr, w, h), Some(None));

        // Incompressible 320×240 patch on 1920×1080 (3.7% area <= 6%, ~300 KiB > 192 KiB wire cap)
        // must reject the lossless LZ4 fast path and fall through to H.264/HEVC.
        let hd_w = 1920u32;
        let hd_h = 1080u32;
        let hd_stride = (hd_w as usize) * 4;
        let mut hd_bgra = vec![0x1Eu8; hd_stride * (hd_h as usize)];
        let mut rng: u32 = 0xA341_316C;
        for y in 100..340usize {
            for x in 100..420usize {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                let off = y * hd_stride + x * 4;
                hd_bgra[off] = rng as u8;
                hd_bgra[off + 1] = (rng >> 8) as u8;
                hd_bgra[off + 2] = (rng >> 16) as u8;
                hd_bgra[off + 3] = 0xFF;
            }
        }
        assert!(
            try_encode_small_dirty_lossless_lz4(
                11,
                0,
                &hd_bgra,
                hd_stride,
                hd_w,
                hd_h,
                &[(100, 100, 320, 240)],
                &mut scratch,
            )
            .is_none(),
            "incompressible 320x240 patch (~300 KiB) should exceed 192 KiB wire cap"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn extract_hcursor_rgba_extracts_system_color_and_monochrome_cursors() {
        for id in [IDC_SIZENWSE, IDC_IBEAM, IDC_ARROW] {
            let h = unsafe { LoadImageW(None, id, IMAGE_CURSOR, 0, 0, LR_DEFAULTSIZE | LR_SHARED) }
                .expect("load system cursor");
            let extracted =
                extract_hcursor_rgba(HCURSOR(h.0)).expect("extract system cursor RGBA");
            let (w, h_px, hx, hy, rgba) = extracted;
            assert!(w > 0 && w <= 128 && h_px > 0 && h_px <= 128);
            assert!(hx < w && hy < h_px);
            assert_eq!(rgba.len(), (w as usize) * (h_px as usize) * 4);
            assert!(
                rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
                "extracted cursor should contain visible pixels"
            );
        }
    }
}
