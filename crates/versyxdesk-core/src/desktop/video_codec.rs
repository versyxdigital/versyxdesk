//! Pure Windows Media Foundation video codec probing, BT.709 color conversion, fallback
//! negotiation, and client H.264 / optional HEVC decoder (`0x44 VideoFrame`).
//!
//! Design invariants:
//! - **Zero third-party DLLs or FFmpeg linking:** uses built-in Windows Media Foundation MFTs.
//! - **Zero idle overhead:** MFT probing runs lazily on first video-capable session via `OnceLock`.
//! - **Hardware-only HEVC encode:** host HEVC probing strictly requires `MFT_ENUM_FLAG_HARDWARE`
//!   so hosts never fall back to sluggish software HEVC encoding.
//! - **Studio-range BT.709 (`16..=235` Y, `16..=240` UV):** matched integer fixed-point conversion
//!   for both `BGRA → NV12` and `NV12 → RGBA` with zero per-frame heap allocations.
//! - **Exact display aperture cropping:** decoder reads `MF_MT_FRAME_SIZE` (coded stride/height,
//!   e.g. `1920×1088` macroblock alignment for `1080p`) for UV plane addressing while writing exact
//!   `(display_w × display_h)` RGBA into the session framebuffer.

use crate::desktop::native_proto::{
    ActiveVideoCodec, MAX_NATIVE_FB_HEIGHT, MAX_NATIVE_FB_WIDTH, VideoCodecMode,
};
use std::sync::OnceLock;
use std::time::Duration;

/// Cross-platform high-resolution timer for sub-millisecond capture pacing and async MFT polling.
///
/// On Windows 10/11, `std::thread::sleep(1 ms)` snaps to the default ~15.6 ms system clock tick
/// unless a process requests a global `timeBeginPeriod(1)` (which burns battery across the whole
/// OS). `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` gives ~0.5 ms precision strictly while sleeping
/// with zero global power-management side effects when idle.
pub struct HighResTimer {
    #[cfg(target_os = "windows")]
    handle: Option<windows::Win32::Foundation::HANDLE>,
}

#[cfg(target_os = "windows")]
// SAFETY: Win32 waitable timer handles may be moved across threads; `&self` is only used by the
// owning thread (`HighResTimer` is intentionally `!Sync` via raw pointer inside `HANDLE`).
unsafe impl Send for HighResTimer {}

impl Default for HighResTimer {
    fn default() -> Self {
        Self::new()
    }
}

impl HighResTimer {
    pub fn new() -> Self {
        #[cfg(target_os = "windows")]
        {
            use windows::Win32::System::Threading::{
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, TIMER_ALL_ACCESS,
            };
            use windows::core::PCWSTR;
            let handle = unsafe {
                CreateWaitableTimerExW(
                    None,
                    PCWSTR::null(),
                    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    TIMER_ALL_ACCESS.0,
                )
            }
            .ok()
            .filter(|h| !h.is_invalid());
            Self { handle }
        }
        #[cfg(not(target_os = "windows"))]
        {
            Self {}
        }
    }

    pub fn sleep(&self, dur: Duration) {
        if dur.is_zero() {
            return;
        }
        #[cfg(target_os = "windows")]
        if let Some(handle) = self.handle {
            use windows::Win32::System::Threading::{INFINITE, SetWaitableTimer, WaitForSingleObject};
            // Negative relative interval in 100 ns units (minimum 100 ns).
            let ticks_100ns = (dur.as_nanos() / 100).clamp(1, i64::MAX as u128) as i64;
            let due_time = -ticks_100ns;
            if unsafe { SetWaitableTimer(handle, &due_time, 0, None, None, false) }.is_ok() {
                unsafe {
                    let _ = WaitForSingleObject(handle, INFINITE);
                }
                return;
            }
        }
        std::thread::sleep(dur);
    }
}

#[cfg(target_os = "windows")]
impl Drop for HighResTimer {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(handle);
            }
        }
    }
}

/// Rounds `dim` up to the nearest even integer >= 2 (clamped to `[2..=max_dim]`) for NV12 4:2:0.
#[inline]
pub fn align_even_dim(dim: u32, max_dim: u32) -> u32 {
    let clamped = dim.clamp(2, max_dim);
    let even = (clamped + 1) & !1;
    even.min(max_dim & !1).max(2)
}

/// Required byte size of a tightly-packed NV12 frame (`enc_w * enc_h * 3 / 2`).
#[inline]
pub fn nv12_buffer_len(enc_w: u32, enc_h: u32) -> Option<usize> {
    let y_bytes = (enc_w as usize).checked_mul(enc_h as usize)?;
    let uv_bytes = y_bytes / 2;
    y_bytes.checked_add(uv_bytes)
}

/// Converts an arbitrary-stride BGRA8888 surface directly into a caller-supplied BT.709
/// limited-range NV12 slice (`enc_w = align_even_dim(width)`, `enc_h = align_even_dim(height)`),
/// clamping odd edges and using exact zero-sum Q10 BT.709 chroma coefficients so neutral grays and
/// white (`R=G=B`) always map to exact `U=128, V=128` without tint drift against lossless polish.
pub fn bgra_to_nv12_bt709_into_slice(
    bgra: &[u8],
    row_pitch: usize,
    width: u32,
    height: u32,
    nv12_out: &mut [u8],
) -> Result<(u32, u32), String> {
    if width == 0 || height == 0 || width > MAX_NATIVE_FB_WIDTH || height > MAX_NATIVE_FB_HEIGHT {
        return Err(format!("Invalid BGRA frame dimensions: {width}×{height}"));
    }
    let min_pitch = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| "BGRA stride overflow".to_string())?;
    if row_pitch < min_pitch {
        return Err(format!(
            "BGRA row_pitch ({row_pitch}) < width*4 ({min_pitch})"
        ));
    }
    let required_bgra = (height as usize - 1)
        .checked_mul(row_pitch)
        .and_then(|v| v.checked_add(min_pitch))
        .ok_or_else(|| "BGRA buffer size overflow".to_string())?;
    if bgra.len() < required_bgra {
        return Err(format!(
            "BGRA buffer too small ({} < {required_bgra})",
            bgra.len()
        ));
    }

    let enc_w = align_even_dim(width, MAX_NATIVE_FB_WIDTH) as usize;
    let enc_h = align_even_dim(height, MAX_NATIVE_FB_HEIGHT) as usize;
    let total_nv12 = nv12_buffer_len(enc_w as u32, enc_h as u32)
        .ok_or_else(|| "NV12 size overflow".to_string())?;
    if nv12_out.len() < total_nv12 {
        return Err(format!(
            "NV12 output slice too small ({} < {total_nv12})",
            nv12_out.len()
        ));
    }

    let y_plane_len = enc_w * enc_h;
    let (y_plane, uv_plane) = nv12_out[..total_nv12].split_at_mut(y_plane_len);
    let src_w = width as usize;
    let src_h = height as usize;
    let even_w = src_w & !1;
    let even_bytes = even_w * 4;

    // Process 2 rows × 2 columns at a time so Y and 2×2-averaged UV read each BGRA pixel once.
    // Exact zero-sum Q10 BT.709 chroma: -103 - 347 + 450 = 0 and +450 - 409 - 41 = 0.
    for by in (0..enc_h).step_by(2) {
        let sy0 = by.min(src_h - 1);
        let sy1 = (by + 1).min(src_h - 1);
        let row0 = &bgra[sy0 * row_pitch..sy0 * row_pitch + min_pitch];
        let row1 = &bgra[sy1 * row_pitch..sy1 * row_pitch + min_pitch];
        let (y_row0, y_row1) = y_plane[by * enc_w..(by + 2) * enc_w].split_at_mut(enc_w);
        let uv_row = &mut uv_plane[(by / 2) * enc_w..(by / 2 + 1) * enc_w];

        let r0_pairs = row0[..even_bytes].as_chunks::<8>().0;
        let r1_pairs = row1[..even_bytes].as_chunks::<8>().0;
        let y0_pairs = y_row0[..even_w].as_chunks_mut::<2>().0;
        let y1_pairs = y_row1[..even_w].as_chunks_mut::<2>().0;
        let uv_pairs = uv_row[..even_w].as_chunks_mut::<2>().0;

        for ((((p0, p1), y0), y1), uv) in r0_pairs
            .iter()
            .zip(r1_pairs.iter())
            .zip(y0_pairs.iter_mut())
            .zip(y1_pairs.iter_mut())
            .zip(uv_pairs.iter_mut())
        {
            let (b00, g00, r00) = (p0[0] as i32, p0[1] as i32, p0[2] as i32);
            let (b01, g01, r01) = (p0[4] as i32, p0[5] as i32, p0[6] as i32);
            let (b10, g10, r10) = (p1[0] as i32, p1[1] as i32, p1[2] as i32);
            let (b11, g11, r11) = (p1[4] as i32, p1[5] as i32, p1[6] as i32);

            y0[0] = (((47 * r00 + 157 * g00 + 16 * b00 + 128) >> 8) + 16).clamp(16, 235) as u8;
            y0[1] = (((47 * r01 + 157 * g01 + 16 * b01 + 128) >> 8) + 16).clamp(16, 235) as u8;
            y1[0] = (((47 * r10 + 157 * g10 + 16 * b10 + 128) >> 8) + 16).clamp(16, 235) as u8;
            y1[1] = (((47 * r11 + 157 * g11 + 16 * b11 + 128) >> 8) + 16).clamp(16, 235) as u8;

            let r_avg = (r00 + r01 + r10 + r11 + 2) >> 2;
            let g_avg = (g00 + g01 + g10 + g11 + 2) >> 2;
            let b_avg = (b00 + b01 + b10 + b11 + 2) >> 2;

            uv[0] = (((-103 * r_avg - 347 * g_avg + 450 * b_avg + 512) >> 10) + 128)
                .clamp(16, 240) as u8;
            uv[1] = (((450 * r_avg - 409 * g_avg - 41 * b_avg + 512) >> 10) + 128)
                .clamp(16, 240) as u8;
        }

        // Odd-width rightmost column: clamp duplicated column to last source pixel.
        if even_w < enc_w {
            let sx = (src_w - 1) * 4;
            let (b0, g0, r0) = (row0[sx] as i32, row0[sx + 1] as i32, row0[sx + 2] as i32);
            let (b1, g1, r1) = (row1[sx] as i32, row1[sx + 1] as i32, row1[sx + 2] as i32);
            let y0v = (((47 * r0 + 157 * g0 + 16 * b0 + 128) >> 8) + 16).clamp(16, 235) as u8;
            let y1v = (((47 * r1 + 157 * g1 + 16 * b1 + 128) >> 8) + 16).clamp(16, 235) as u8;
            y_row0[even_w] = y0v;
            y_row0[even_w + 1] = y0v;
            y_row1[even_w] = y1v;
            y_row1[even_w + 1] = y1v;
            let r_avg = (r0 + r1 + 1) >> 1;
            let g_avg = (g0 + g1 + 1) >> 1;
            let b_avg = (b0 + b1 + 1) >> 1;
            uv_row[even_w] = (((-103 * r_avg - 347 * g_avg + 450 * b_avg + 512) >> 10) + 128)
                .clamp(16, 240) as u8;
            uv_row[even_w + 1] = (((450 * r_avg - 409 * g_avg - 41 * b_avg + 512) >> 10) + 128)
                .clamp(16, 240) as u8;
        }
    }

    Ok((enc_w as u32, enc_h as u32))
}

/// Converts an arbitrary-stride BGRA8888 surface into a tightly-packed BT.709 limited-range NV12
/// `Vec<u8>` (resizing `nv12_out` to the aligned even dimensions).
pub fn bgra_to_nv12_bt709(
    bgra: &[u8],
    row_pitch: usize,
    width: u32,
    height: u32,
    nv12_out: &mut Vec<u8>,
) -> Result<(u32, u32), String> {
    if width == 0 || height == 0 || width > MAX_NATIVE_FB_WIDTH || height > MAX_NATIVE_FB_HEIGHT {
        return Err(format!("Invalid BGRA frame dimensions: {width}×{height}"));
    }
    let enc_w = align_even_dim(width, MAX_NATIVE_FB_WIDTH);
    let enc_h = align_even_dim(height, MAX_NATIVE_FB_HEIGHT);
    let total_nv12 =
        nv12_buffer_len(enc_w, enc_h).ok_or_else(|| "NV12 size overflow".to_string())?;
    nv12_out.resize(total_nv12, 0);
    bgra_to_nv12_bt709_into_slice(bgra, row_pitch, width, height, nv12_out)
}

/// YUV transfer matrix advertised by a Media Foundation decoder's output media type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum YuvMatrix {
    #[default]
    Bt709,
    Bt601,
}

/// Color matrix + nominal range negotiated by a Media Foundation NV12 decoder output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Nv12ColorFormat {
    pub matrix: YuvMatrix,
    pub full_range: bool,
}

/// Pure mapping from Media Foundation `MF_MT_YUV_MATRIX` / `MF_MT_VIDEO_NOMINAL_RANGE` values
/// (`MFVideoTransferMatrix_BT601 = 2`, `MFNominalRange_0_255 = 1`) into `Nv12ColorFormat`.
pub fn nv12_color_format_from_mf_values(
    yuv_matrix: Option<u32>,
    nominal_range: Option<u32>,
) -> Nv12ColorFormat {
    let matrix = match yuv_matrix {
        Some(2) => YuvMatrix::Bt601,
        _ => YuvMatrix::Bt709,
    };
    let full_range = nominal_range == Some(1);
    Nv12ColorFormat { matrix, full_range }
}

/// Best-effort helper applying studio-range BT.709 color metadata (`matrix`, `nominal range`,
/// `primaries`, `transfer`, and center-sited `MPEG1` chroma matching our 2×2 box average) to a
/// Media Foundation `IMFMediaType`.
#[cfg(target_os = "windows")]
pub fn apply_bt709_studio_color_attrs(
    media_type: &windows::Win32::Media::MediaFoundation::IMFMediaType,
) {
    use windows::Win32::Media::MediaFoundation::{
        MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_CHROMA_SITING, MF_MT_VIDEO_NOMINAL_RANGE,
        MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX, MFNominalRange_16_235,
        MFVideoChromaSubsampling_MPEG1, MFVideoPrimaries_BT709, MFVideoTransFunc_709,
        MFVideoTransferMatrix_BT709,
    };
    unsafe {
        let _ = media_type.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
        let _ =
            media_type.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
        let _ = media_type.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
        let _ = media_type.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
        let _ = media_type.SetUINT32(
            &MF_MT_VIDEO_CHROMA_SITING,
            MFVideoChromaSubsampling_MPEG1.0 as u32,
        );
    }
}

/// Converts an NV12 frame using the exact negotiated `Nv12ColorFormat` (BT.709 / BT.601 ×
/// studio-range `16..=235` or full-range `0..=255`) into tightly-packed RGBA8888 cropped to
/// `(display_w × display_h)`.
#[allow(clippy::too_many_arguments)]
pub fn nv12_to_rgba_with_color(
    nv12: &[u8],
    y_stride: usize,
    uv_offset: usize,
    uv_stride: usize,
    display_w: u32,
    display_h: u32,
    color: Nv12ColorFormat,
    rgba_out: &mut Vec<u8>,
) -> Result<(), String> {
    if display_w == 0
        || display_h == 0
        || display_w > MAX_NATIVE_FB_WIDTH
        || display_h > MAX_NATIVE_FB_HEIGHT
    {
        return Err(format!(
            "Invalid display dimensions for NV12 decode: {display_w}×{display_h}"
        ));
    }
    let dw = display_w as usize;
    let dh = display_h as usize;
    let uv_rows = dh.div_ceil(2);
    let uv_row_bytes = (dw + 1) & !1;
    if y_stride < dw || uv_stride < uv_row_bytes {
        return Err(format!(
            "NV12 stride too small (y_stride={y_stride}, uv_stride={uv_stride}, display={dw}×{dh})"
        ));
    }
    let y_need = (dh - 1)
        .checked_mul(y_stride)
        .and_then(|v| v.checked_add(dw))
        .ok_or_else(|| "NV12 Y plane size overflow".to_string())?;
    let uv_need = uv_offset
        .checked_add((uv_rows - 1).saturating_mul(uv_stride))
        .and_then(|v| v.checked_add(uv_row_bytes))
        .ok_or_else(|| "NV12 UV plane size overflow".to_string())?;
    if nv12.len() < y_need || nv12.len() < uv_need {
        return Err(format!(
            "NV12 buffer too small (len={}, y_need={y_need}, uv_need={uv_need})",
            nv12.len()
        ));
    }

    let out_bytes = dw
        .checked_mul(dh)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| "RGBA output size overflow".to_string())?;
    rgba_out.resize(out_bytes, 255);

    // Specialized 2×2 const-generic kernel: computes chroma terms ONCE per 2×2 pixel block
    // (75% fewer chroma multiply-adds) with zero inner-loop bounds checks for auto-vectorization.
    #[allow(clippy::too_many_arguments)]
    fn convert_nv12_2x2<
        const Y_BIAS: i32,
        const Y_SCALE: i32,
        const CR_R: i32,
        const CB_G: i32,
        const CR_G: i32,
        const CB_B: i32,
    >(
        nv12: &[u8],
        y_stride: usize,
        uv_offset: usize,
        uv_stride: usize,
        dw: usize,
        dh: usize,
        uv_row_bytes: usize,
        rgba_out: &mut [u8],
    ) {
        let even_w = dw & !1;
        let even_h = dh & !1;
        let row_rgba_bytes = dw * 4;
        let even_rgba_bytes = even_w * 4;

        for y in (0..even_h).step_by(2) {
            let y_row0 = &nv12[y * y_stride..y * y_stride + dw];
            let y_row1 = &nv12[(y + 1) * y_stride..(y + 1) * y_stride + dw];
            let uv_base = uv_offset + (y / 2) * uv_stride;
            let uv_row = &nv12[uv_base..uv_base + uv_row_bytes];
            let (dst0, dst1) =
                rgba_out[y * row_rgba_bytes..(y + 2) * row_rgba_bytes].split_at_mut(row_rgba_bytes);

            let y0_pairs = y_row0[..even_w].as_chunks::<2>().0;
            let y1_pairs = y_row1[..even_w].as_chunks::<2>().0;
            let uv_pairs = uv_row[..even_w].as_chunks::<2>().0;
            let d0_pairs = dst0[..even_rgba_bytes].as_chunks_mut::<8>().0;
            let d1_pairs = dst1[..even_rgba_bytes].as_chunks_mut::<8>().0;

            for ((((yp0, yp1), uvp), dp0), dp1) in y0_pairs
                .iter()
                .zip(y1_pairs.iter())
                .zip(uv_pairs.iter())
                .zip(d0_pairs.iter_mut())
                .zip(d1_pairs.iter_mut())
            {
                let d = uvp[0] as i32 - 128;
                let e = uvp[1] as i32 - 128;
                let r_c = CR_R * e + 128;
                let g_c = -CB_G * d - CR_G * e + 128;
                let b_c = CB_B * d + 128;

                let y00 = Y_SCALE * (yp0[0] as i32 - Y_BIAS).max(0);
                dp0[0] = ((y00 + r_c) >> 8).clamp(0, 255) as u8;
                dp0[1] = ((y00 + g_c) >> 8).clamp(0, 255) as u8;
                dp0[2] = ((y00 + b_c) >> 8).clamp(0, 255) as u8;
                dp0[3] = 255;

                let y01 = Y_SCALE * (yp0[1] as i32 - Y_BIAS).max(0);
                dp0[4] = ((y01 + r_c) >> 8).clamp(0, 255) as u8;
                dp0[5] = ((y01 + g_c) >> 8).clamp(0, 255) as u8;
                dp0[6] = ((y01 + b_c) >> 8).clamp(0, 255) as u8;
                dp0[7] = 255;

                let y10 = Y_SCALE * (yp1[0] as i32 - Y_BIAS).max(0);
                dp1[0] = ((y10 + r_c) >> 8).clamp(0, 255) as u8;
                dp1[1] = ((y10 + g_c) >> 8).clamp(0, 255) as u8;
                dp1[2] = ((y10 + b_c) >> 8).clamp(0, 255) as u8;
                dp1[3] = 255;

                let y11 = Y_SCALE * (yp1[1] as i32 - Y_BIAS).max(0);
                dp1[4] = ((y11 + r_c) >> 8).clamp(0, 255) as u8;
                dp1[5] = ((y11 + g_c) >> 8).clamp(0, 255) as u8;
                dp1[6] = ((y11 + b_c) >> 8).clamp(0, 255) as u8;
                dp1[7] = 255;
            }

            if even_w < dw {
                let d = uv_row[even_w] as i32 - 128;
                let e = uv_row[even_w + 1] as i32 - 128;
                let r_c = CR_R * e + 128;
                let g_c = -CB_G * d - CR_G * e + 128;
                let b_c = CB_B * d + 128;
                let o = even_w * 4;

                let y00 = Y_SCALE * (y_row0[even_w] as i32 - Y_BIAS).max(0);
                dst0[o] = ((y00 + r_c) >> 8).clamp(0, 255) as u8;
                dst0[o + 1] = ((y00 + g_c) >> 8).clamp(0, 255) as u8;
                dst0[o + 2] = ((y00 + b_c) >> 8).clamp(0, 255) as u8;
                dst0[o + 3] = 255;

                let y10 = Y_SCALE * (y_row1[even_w] as i32 - Y_BIAS).max(0);
                dst1[o] = ((y10 + r_c) >> 8).clamp(0, 255) as u8;
                dst1[o + 1] = ((y10 + g_c) >> 8).clamp(0, 255) as u8;
                dst1[o + 2] = ((y10 + b_c) >> 8).clamp(0, 255) as u8;
                dst1[o + 3] = 255;
            }
        }

        // Optional odd last row
        if even_h < dh {
            let y = even_h;
            let y_row = &nv12[y * y_stride..y * y_stride + dw];
            let uv_base = uv_offset + (y / 2) * uv_stride;
            let uv_row = &nv12[uv_base..uv_base + uv_row_bytes];
            let dst_row = &mut rgba_out[y * row_rgba_bytes..(y + 1) * row_rgba_bytes];
            for (x, &y_val) in y_row.iter().enumerate() {
                let c = (y_val as i32 - Y_BIAS).max(0);
                let uv_idx = x & !1;
                let d = uv_row[uv_idx] as i32 - 128;
                let e = uv_row[uv_idx + 1] as i32 - 128;
                let y_scaled = Y_SCALE * c;
                let o = x * 4;
                dst_row[o] = ((y_scaled + CR_R * e + 128) >> 8).clamp(0, 255) as u8;
                dst_row[o + 1] = ((y_scaled - CB_G * d - CR_G * e + 128) >> 8).clamp(0, 255) as u8;
                dst_row[o + 2] = ((y_scaled + CB_B * d + 128) >> 8).clamp(0, 255) as u8;
                dst_row[o + 3] = 255;
            }
        }
    }

    match (color.matrix, color.full_range) {
        (YuvMatrix::Bt709, false) => convert_nv12_2x2::<16, 298, 459, 55, 136, 541>(
            nv12,
            y_stride,
            uv_offset,
            uv_stride,
            dw,
            dh,
            uv_row_bytes,
            rgba_out,
        ),
        (YuvMatrix::Bt709, true) => convert_nv12_2x2::<0, 256, 403, 48, 120, 475>(
            nv12,
            y_stride,
            uv_offset,
            uv_stride,
            dw,
            dh,
            uv_row_bytes,
            rgba_out,
        ),
        (YuvMatrix::Bt601, false) => convert_nv12_2x2::<16, 298, 409, 100, 208, 516>(
            nv12,
            y_stride,
            uv_offset,
            uv_stride,
            dw,
            dh,
            uv_row_bytes,
            rgba_out,
        ),
        (YuvMatrix::Bt601, true) => convert_nv12_2x2::<0, 256, 359, 88, 183, 454>(
            nv12,
            y_stride,
            uv_offset,
            uv_stride,
            dw,
            dh,
            uv_row_bytes,
            rgba_out,
        ),
    }

    Ok(())
}

/// Converts a studio-range BT.709 NV12 frame (with explicit `y_stride`, `uv_offset`, and
/// `uv_stride` so 1080p macroblock-aligned `1920×1088` surfaces decode with exact chroma alignment!)
/// into tightly-packed RGBA8888 cropped to `(display_w × display_h)`.
#[allow(clippy::too_many_arguments)]
pub fn nv12_to_rgba_bt709(
    nv12: &[u8],
    y_stride: usize,
    uv_offset: usize,
    uv_stride: usize,
    display_w: u32,
    display_h: u32,
    rgba_out: &mut Vec<u8>,
) -> Result<(), String> {
    nv12_to_rgba_with_color(
        nv12,
        y_stride,
        uv_offset,
        uv_stride,
        display_w,
        display_h,
        Nv12ColorFormat::default(),
        rgba_out,
    )
}

/// Client-side Windows Media Foundation decoder capabilities (lazily probed once per process).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClientVideoCapabilities {
    pub h264_decoder: bool,
    pub hevc_decoder: bool,
    pub h264_decoder_name: Option<String>,
    pub hevc_decoder_name: Option<String>,
}

/// Host-side Windows Media Foundation encoder capabilities (lazily probed once per process).
/// HEVC is strictly hardware-only (`hevc_hw`); H.264 supports hardware + built-in OS SW fallback.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostVideoCapabilities {
    pub h264_hw: bool,
    pub h264_sw: bool,
    pub hevc_hw: bool,
    pub h264_hw_name: Option<String>,
    pub h264_sw_name: Option<String>,
    pub hevc_hw_name: Option<String>,
}

impl HostVideoCapabilities {
    pub fn h264_supported(&self) -> bool {
        self.h264_hw || self.h264_sw
    }

    pub fn hevc_supported(&self) -> bool {
        self.hevc_hw
    }

    /// Preferred human-readable encoder name advertised post-auth in `AuthResultPayload`.
    pub fn preferred_encoder_name(&self) -> Option<String> {
        self.hevc_hw_name
            .clone()
            .or_else(|| self.h264_hw_name.clone())
            .or_else(|| self.h264_sw_name.clone())
    }
}

/// Single ordered codec candidate in the host fallback chain (`HEVC HW → H.264 HW → H.264 SW → Tiles`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoEncoderCandidate {
    HevcHw,
    H264Hw,
    H264Sw,
    Tiles,
}

impl VideoEncoderCandidate {
    pub fn active_codec(self) -> ActiveVideoCodec {
        match self {
            Self::HevcHw => ActiveVideoCodec::Hevc,
            Self::H264Hw | Self::H264Sw => ActiveVideoCodec::H264,
            Self::Tiles => ActiveVideoCodec::Tiles,
        }
    }

    pub fn is_hardware(self) -> bool {
        matches!(self, Self::HevcHw | Self::H264Hw)
    }
}

/// Computes the deterministic ordered encoder fallback chain for a given client request, host
/// encoder capabilities, and client decoder capabilities. Always ends with `Tiles`.
pub fn negotiate_video_codec_plan(
    requested: VideoCodecMode,
    host: &HostVideoCapabilities,
    client_h264_capable: bool,
    client_hevc_capable: bool,
) -> Vec<VideoEncoderCandidate> {
    let mut plan = Vec::with_capacity(4);
    let can_hevc_hw = host.hevc_hw && client_hevc_capable;
    let can_h264_hw = host.h264_hw && client_h264_capable;
    let can_h264_sw = host.h264_sw && client_h264_capable;

    match requested {
        VideoCodecMode::Tiles => {}
        VideoCodecMode::Auto => {
            if can_hevc_hw {
                plan.push(VideoEncoderCandidate::HevcHw);
            }
            if can_h264_hw {
                plan.push(VideoEncoderCandidate::H264Hw);
            }
            if can_h264_sw {
                plan.push(VideoEncoderCandidate::H264Sw);
            }
        }
        VideoCodecMode::H264 => {
            if can_h264_hw {
                plan.push(VideoEncoderCandidate::H264Hw);
            }
            if can_h264_sw {
                plan.push(VideoEncoderCandidate::H264Sw);
            }
        }
        VideoCodecMode::Hevc => {
            if can_hevc_hw {
                plan.push(VideoEncoderCandidate::HevcHw);
            }
            if can_h264_hw {
                plan.push(VideoEncoderCandidate::H264Hw);
            }
            if can_h264_sw {
                plan.push(VideoEncoderCandidate::H264Sw);
            }
        }
    }
    plan.push(VideoEncoderCandidate::Tiles);
    plan
}

/// Packs two `u32` values into a Media Foundation `u64` attribute (frame size or ratio).
#[inline]
pub fn pack_u64_u32_pair(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

/// Unpacks a Media Foundation `u64` attribute into `(hi, lo)`.
#[inline]
pub fn unpack_u64_u32_pair(packed: u64) -> (u32, u32) {
    ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32)
}

static CLIENT_VIDEO_CAPS: OnceLock<ClientVideoCapabilities> = OnceLock::new();
static HOST_VIDEO_CAPS: OnceLock<HostVideoCapabilities> = OnceLock::new();

/// Lazily probes Windows Media Foundation H.264 & HEVC decoder MFT availability (cached per process).
pub fn probe_client_video_capabilities() -> &'static ClientVideoCapabilities {
    CLIENT_VIDEO_CAPS.get_or_init(|| {
        #[cfg(target_os = "windows")]
        {
            win_mf::probe_client_decoders()
        }
        #[cfg(not(target_os = "windows"))]
        {
            ClientVideoCapabilities::default()
        }
    })
}

/// Lazily probes Windows Media Foundation H.264 (HW + SW) and hardware-only HEVC encoder MFTs
/// (cached per process; never runs at host idle).
pub fn probe_host_video_capabilities() -> &'static HostVideoCapabilities {
    HOST_VIDEO_CAPS.get_or_init(|| {
        #[cfg(target_os = "windows")]
        {
            win_mf::probe_host_encoders()
        }
        #[cfg(not(target_os = "windows"))]
        {
            HostVideoCapabilities::default()
        }
    })
}

/// RAII Media Foundation + COM initializer for worker threads (`MFStartup` + `MFShutdown`).
#[cfg(target_os = "windows")]
pub struct MfRuntimeGuard {
    com_inited: bool,
    mf_started: bool,
}

#[cfg(target_os = "windows")]
impl MfRuntimeGuard {
    pub fn init() -> Result<Self, String> {
        use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
        use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_NOSOCKET, MFStartup};
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

        let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let com_inited = if com_hr.is_ok() {
            true
        } else if com_hr == RPC_E_CHANGED_MODE {
            false
        } else {
            return Err(format!("CoInitializeEx(MTA) failed: {com_hr}"));
        };

        if let Err(err) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) } {
            if com_inited {
                unsafe { CoUninitialize() };
            }
            return Err(format!("MFStartup failed: {err}"));
        }

        Ok(Self {
            com_inited,
            mf_started: true,
        })
    }
}

#[cfg(target_os = "windows")]
impl Drop for MfRuntimeGuard {
    fn drop(&mut self) {
        if self.mf_started {
            unsafe {
                let _ = windows::Win32::Media::MediaFoundation::MFShutdown();
            }
        }
        if self.com_inited {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

/// Computes a fast, allocation-free mean perceptual luma (`0.0..=255.0`) across a 16×16 grid
/// of pixels in an RGBA8888 framebuffer (256 samples, used solely for client Video vs Lossless
/// brightness-shift diagnostics).
pub fn sample_mean_luma_rgba(rgba: &[u8], width: u32, height: u32) -> Option<f32> {
    if width == 0 || height == 0 {
        return None;
    }
    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if rgba.len() < expected {
        return None;
    }
    let w = width as usize;
    let h = height as usize;
    let mut sum = 0.0f32;
    let mut count = 0u32;
    for gy in 0..16usize {
        let y = (gy * 2 + 1) * h / 32;
        let row_off = y.min(h - 1) * w * 4;
        for gx in 0..16usize {
            let x = (gx * 2 + 1) * w / 32;
            let o = row_off + x.min(w - 1) * 4;
            let r = rgba[o] as f32;
            let g = rgba[o + 1] as f32;
            let b = rgba[o + 2] as f32;
            sum += 0.2126 * r + 0.7152 * g + 0.0722 * b;
            count += 1;
        }
    }
    (count > 0).then_some(sum / count as f32)
}

/// Decoded RGBA output produced by [`MfVideoDecoder::decode_access_unit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodedVideoFrameMeta {
    pub width: u32,
    pub height: u32,
}

/// Pure Windows Media Foundation H.264 / HEVC client decoder outputting straight into an RGBA8888
/// framebuffer (`&mut Vec<u8>`). Handles both Sync MFTs (Windows built-in H.264) and Async MFTs
/// (`MF_TRANSFORM_ASYNC_UNLOCK` + `IMFMediaEventGenerator`) as well as resolution changes.
pub struct MfVideoDecoder {
    #[cfg(target_os = "windows")]
    inner: win_mf::WinMfVideoDecoder,
    #[cfg(not(target_os = "windows"))]
    codec: ActiveVideoCodec,
}

impl MfVideoDecoder {
    pub fn new(codec: ActiveVideoCodec, width: u32, height: u32) -> Result<Self, String> {
        if !matches!(codec, ActiveVideoCodec::H264 | ActiveVideoCodec::Hevc) {
            return Err("MfVideoDecoder requires H.264 or HEVC codec".into());
        }
        #[cfg(target_os = "windows")]
        {
            let inner = win_mf::WinMfVideoDecoder::new(codec, width, height)?;
            Ok(Self { inner })
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (width, height);
            Err(format!(
                "Media Foundation {:?} decoder is only supported on Windows",
                codec
            ))
        }
    }

    pub fn codec(&self) -> ActiveVideoCodec {
        #[cfg(target_os = "windows")]
        {
            self.inner.codec
        }
        #[cfg(not(target_os = "windows"))]
        {
            self.codec
        }
    }

    /// Returns updated human-readable decoder diagnostics only when the MFT initializes or its
    /// output stream format changes (`MF_E_TRANSFORM_STREAM_CHANGE`), avoiding per-frame
    /// allocations at 60 FPS.
    pub fn take_diag_if_changed(&mut self) -> Option<String> {
        #[cfg(target_os = "windows")]
        {
            self.inner.take_diag_if_changed()
        }
        #[cfg(not(target_os = "windows"))]
        {
            None
        }
    }

    /// Feeds one Annex-B H.264/HEVC access unit and writes the decoded RGBA frame (if immediately
    /// produced) into `rgba_out`. Returns `Ok(Some(meta))` when a frame was decoded or `Ok(None)`
    /// when the MFT requires additional input (e.g. SPS/PPS priming).
    pub fn decode_access_unit(
        &mut self,
        annex_b: &[u8],
        display_w: u32,
        display_h: u32,
        rgba_out: &mut Vec<u8>,
    ) -> Result<Option<DecodedVideoFrameMeta>, String> {
        #[cfg(target_os = "windows")]
        {
            self.inner
                .decode_access_unit(annex_b, display_w, display_h, rgba_out)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (annex_b, display_w, display_h, rgba_out);
            Err("Media Foundation decoder unavailable on non-Windows".into())
        }
    }
}

#[cfg(target_os = "windows")]
mod win_mf {
    use super::{
        ClientVideoCapabilities, DecodedVideoFrameMeta, HostVideoCapabilities, MfRuntimeGuard,
        Nv12ColorFormat, align_even_dim, apply_bt709_studio_color_attrs,
        nv12_color_format_from_mf_values, nv12_to_rgba_with_color, pack_u64_u32_pair,
        unpack_u64_u32_pair,
    };
    use crate::desktop::native_proto::{
        ActiveVideoCodec, MAX_NATIVE_FB_HEIGHT, MAX_NATIVE_FB_WIDTH,
    };
    use windows::Win32::Foundation::E_NOTIMPL;
    use windows::Win32::Media::MediaFoundation::{
        IMF2DBuffer, IMFActivate, IMFMediaBuffer, IMFMediaEventGenerator, IMFMediaType, IMFSample,
        IMFTransform, METransformHaveOutput, METransformNeedInput, MF_E_NO_EVENTS_AVAILABLE,
        MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_EVENT_FLAG_NO_WAIT,
        MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
        MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_YUV_MATRIX,
        MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MFCreateMediaType, MFCreateMemoryBuffer,
        MFCreateSample, MFMediaType_Video, MFTEnumEx, MFT_CATEGORY_VIDEO_DECODER,
        MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
        MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_FRIENDLY_NAME_Attribute,
        MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
        MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
        MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO,
        MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12, MFVideoInterlace_Progressive,
    };
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::core::{GUID, Interface, PWSTR};

    /// Cleanly reads `MFT_FRIENDLY_NAME_Attribute` from an `IMFActivate` and sanitizes control chars.
    pub fn read_activate_friendly_name(act: &IMFActivate) -> Option<String> {
        let mut ptr = PWSTR::null();
        let mut len = 0u32;
        if unsafe {
            act.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut ptr, &mut len)
        }
        .is_ok()
            && !ptr.is_null()
        {
            let slice = unsafe { std::slice::from_raw_parts(ptr.0, len as usize) };
            let raw = String::from_utf16_lossy(slice);
            unsafe { CoTaskMemFree(Some(ptr.0.cast())) };
            let clean: String = raw
                .chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .chars()
                .take(80)
                .collect();
            if !clean.is_empty() {
                return Some(clean);
            }
        }
        None
    }

    fn enum_first_mft_name(
        category: GUID,
        flags: MFT_ENUM_FLAG,
        input_subtype: Option<GUID>,
        output_subtype: Option<GUID>,
    ) -> Option<String> {
        let in_info = input_subtype.map(|sub| MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: sub,
        });
        let out_info = output_subtype.map(|sub| MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: sub,
        });

        let mut raw_ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count: u32 = 0;
        let hr = unsafe {
            MFTEnumEx(
                category,
                flags,
                in_info.as_ref().map(|r| r as *const _),
                out_info.as_ref().map(|r| r as *const _),
                &mut raw_ptr,
                &mut count,
            )
        };
        if hr.is_err() || raw_ptr.is_null() || count == 0 {
            if !raw_ptr.is_null() {
                unsafe { CoTaskMemFree(Some(raw_ptr.cast())) };
            }
            return None;
        }

        let mut first_name: Option<String> = None;
        let slice = unsafe { std::slice::from_raw_parts_mut(raw_ptr, count as usize) };
        for slot in slice.iter_mut() {
            if let Some(act) = slot.take() {
                if first_name.is_none() {
                    first_name = read_activate_friendly_name(&act)
                        .or_else(|| Some("Media Foundation MFT".into()));
                }
                drop(act);
            }
        }
        unsafe { CoTaskMemFree(Some(raw_ptr.cast())) };
        first_name
    }

    pub fn probe_client_decoders() -> ClientVideoCapabilities {
        let Ok(_mf) = MfRuntimeGuard::init() else {
            return ClientVideoCapabilities::default();
        };
        let dec_flags = MFT_ENUM_FLAG_HARDWARE
            | MFT_ENUM_FLAG_SYNCMFT
            | MFT_ENUM_FLAG_ASYNCMFT
            | MFT_ENUM_FLAG_SORTANDFILTER;

        let h264_name = enum_first_mft_name(
            MFT_CATEGORY_VIDEO_DECODER,
            dec_flags,
            Some(MFVideoFormat_H264),
            None,
        );
        let hevc_name = enum_first_mft_name(
            MFT_CATEGORY_VIDEO_DECODER,
            dec_flags,
            Some(MFVideoFormat_HEVC),
            None,
        );

        ClientVideoCapabilities {
            h264_decoder: h264_name.is_some(),
            hevc_decoder: hevc_name.is_some(),
            h264_decoder_name: h264_name,
            hevc_decoder_name: hevc_name,
        }
    }

    pub fn probe_host_encoders() -> HostVideoCapabilities {
        let Ok(_mf) = MfRuntimeGuard::init() else {
            return HostVideoCapabilities::default();
        };
        let hw_flags = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER;
        let sw_flags = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER;

        let h264_hw_name = enum_first_mft_name(
            MFT_CATEGORY_VIDEO_ENCODER,
            hw_flags,
            None,
            Some(MFVideoFormat_H264),
        );
        let h264_sw_name = enum_first_mft_name(
            MFT_CATEGORY_VIDEO_ENCODER,
            sw_flags,
            None,
            Some(MFVideoFormat_H264),
        );
        // Strictly hardware-only HEVC encoder probe (never software HEVC encode).
        let hevc_hw_name = enum_first_mft_name(
            MFT_CATEGORY_VIDEO_ENCODER,
            hw_flags,
            None,
            Some(MFVideoFormat_HEVC),
        );

        HostVideoCapabilities {
            h264_hw: h264_hw_name.is_some(),
            h264_sw: h264_sw_name.is_some(),
            hevc_hw: hevc_hw_name.is_some(),
            h264_hw_name,
            h264_sw_name,
            hevc_hw_name,
        }
    }

    #[derive(Clone, Copy)]
    struct DecodedSampleMeta {
        coded_w: u32,
        coded_h: u32,
        default_stride: usize,
        color_format: Nv12ColorFormat,
    }

    pub struct WinMfVideoDecoder {
        pub codec: ActiveVideoCodec,
        decoder_name: String,
        transform: IMFTransform,
        event_gen: Option<IMFMediaEventGenerator>,
        pending_need_input: u32,
        coded_w: u32,
        coded_h: u32,
        default_stride: usize,
        color_format: Nv12ColorFormat,
        raw_yuv_matrix: Option<u32>,
        raw_nominal_range: Option<u32>,
        diag_dirty: bool,
        provides_samples: bool,
        output_buf_size: u32,
        // Two-slot ping-pong cache so probing for a second queued output frame NEVER zeroes
        // `CurrentLength` on the `IMFSample` currently held in `latest_sample`!
        cached_out_samples: [Option<(IMFSample, IMFMediaBuffer, u32)>; 2],
        next_out_slot: usize,
        frame_index: i64,
        poll_timer: super::HighResTimer,
        faulted_or_timed_out: bool,
        // CRITICAL: MUST remain the LAST field so COM/MF interfaces (`transform`, `event_gen`,
        // `cached_out_samples`) call `IUnknown::Release()` BEFORE `MFShutdown()` / `CoUninitialize()`!
        _mf: MfRuntimeGuard,
    }

    impl WinMfVideoDecoder {
        pub fn new(codec: ActiveVideoCodec, width: u32, height: u32) -> Result<Self, String> {
            let mf = MfRuntimeGuard::init()?;
            let in_subtype = match codec {
                ActiveVideoCodec::H264 => MFVideoFormat_H264,
                ActiveVideoCodec::Hevc => MFVideoFormat_HEVC,
                ActiveVideoCodec::Tiles => return Err("Tiles is not a video codec".into()),
            };

            let in_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: in_subtype,
            };
            // Prefer Sync/SW or HW decoders that accept system-memory NV12 buffers cleanly without
            // requiring a dedicated D3D11 DXGI device manager on the client reader thread.
            let flag_attempts = [
                MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            ];

            let mut last_err = format!("No Media Foundation decoder MFT found for {codec:?}");
            for flags in flag_attempts {
                let mut raw_ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
                let mut count: u32 = 0;
                if unsafe {
                    MFTEnumEx(
                        MFT_CATEGORY_VIDEO_DECODER,
                        flags,
                        Some(&in_info),
                        None,
                        &mut raw_ptr,
                        &mut count,
                    )
                }
                .is_err()
                    || raw_ptr.is_null()
                    || count == 0
                {
                    if !raw_ptr.is_null() {
                        unsafe { CoTaskMemFree(Some(raw_ptr.cast())) };
                    }
                    continue;
                }

                let mut activates = Vec::with_capacity(count as usize);
                let slice = unsafe { std::slice::from_raw_parts_mut(raw_ptr, count as usize) };
                for slot in slice.iter_mut() {
                    if let Some(a) = slot.take() {
                        activates.push(a);
                    }
                }
                unsafe { CoTaskMemFree(Some(raw_ptr.cast())) };

                for act in activates {
                    let dec_name =
                        read_activate_friendly_name(&act).unwrap_or_else(|| "MF Decoder".into());
                    match Self::activate_and_configure(act, codec, in_subtype, width, height) {
                        Ok((
                            transform,
                            event_gen,
                            coded_w,
                            coded_h,
                            default_stride,
                            color_format,
                            raw_yuv_matrix,
                            raw_nominal_range,
                            provides_samples,
                            output_buf_size,
                        )) => {
                            tracing::info!(
                                "Initialized Media Foundation {:?} decoder '{}' ({}×{}, coded={}×{}, stride={}, matrix={:?}, full_range={}, raw_m={:?}, raw_r={:?})",
                                codec,
                                dec_name,
                                width,
                                height,
                                coded_w,
                                coded_h,
                                default_stride,
                                color_format.matrix,
                                color_format.full_range,
                                raw_yuv_matrix,
                                raw_nominal_range,
                            );
                            return Ok(Self {
                                codec,
                                decoder_name: dec_name,
                                transform,
                                event_gen,
                                pending_need_input: 0,
                                coded_w,
                                coded_h,
                                default_stride,
                                color_format,
                                raw_yuv_matrix,
                                raw_nominal_range,
                                diag_dirty: true,
                                provides_samples,
                                output_buf_size,
                                cached_out_samples: [None, None],
                                next_out_slot: 0,
                                frame_index: 0,
                                poll_timer: super::HighResTimer::new(),
                                faulted_or_timed_out: false,
                                _mf: mf,
                            });
                        }
                        Err(err) => last_err = err,
                    }
                }
            }

            Err(last_err)
        }

        #[allow(clippy::type_complexity)]
        fn activate_and_configure(
            act: IMFActivate,
            codec: ActiveVideoCodec,
            in_subtype: GUID,
            width: u32,
            height: u32,
        ) -> Result<
            (
                IMFTransform,
                Option<IMFMediaEventGenerator>,
                u32,
                u32,
                usize,
                Nv12ColorFormat,
                Option<u32>,
                Option<u32>,
                bool,
                u32,
            ),
            String,
        > {
            let transform: IMFTransform = unsafe { act.ActivateObject() }
                .map_err(|e| format!("ActivateObject({codec:?} decoder) failed: {e}"))?;

            let mut is_async = false;
            if let Ok(attrs) = unsafe { transform.GetAttributes() } {
                if unsafe { attrs.GetUINT32(&MF_TRANSFORM_ASYNC) }.unwrap_or(0) != 0 {
                    is_async = true;
                    unsafe { attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1) }
                        .map_err(|e| format!("Failed unlocking async decoder MFT: {e}"))?;
                }
                // Request low-latency decode where supported (e.g. Microsoft H.264 decoder).
                // CODECAPI_AVLowLatencyMode = {9c27891a-ed7a-40e1-88e8-b22727a024ee}
                let low_latency_guid = GUID::from_u128(0x9c27891a_ed7a_40e1_88e8_b22727a024ee);
                let _ = unsafe { attrs.SetUINT32(&low_latency_guid, 1) };
            }

            let event_gen = if is_async {
                Some(
                    transform
                        .cast::<IMFMediaEventGenerator>()
                        .map_err(|e| format!("Async decoder missing IMFMediaEventGenerator: {e}"))?,
                )
            } else {
                None
            };

            let make_base_in_type = || -> Result<IMFMediaType, String> {
                let t: IMFMediaType = unsafe { MFCreateMediaType() }
                    .map_err(|e| format!("MFCreateMediaType(in) failed: {e}"))?;
                unsafe {
                    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                        .map_err(|e| format!("SetGUID(major) failed: {e}"))?;
                    t.SetGUID(&MF_MT_SUBTYPE, &in_subtype)
                        .map_err(|e| format!("SetGUID(subtype) failed: {e}"))?;
                    t.SetUINT64(
                        &MF_MT_FRAME_SIZE,
                        pack_u64_u32_pair(
                            align_even_dim(width, MAX_NATIVE_FB_WIDTH),
                            align_even_dim(height, MAX_NATIVE_FB_HEIGHT),
                        ),
                    )
                    .map_err(|e| format!("SetUINT64(frame_size) failed: {e}"))?;
                    t.SetUINT64(&MF_MT_FRAME_RATE, pack_u64_u32_pair(60, 1))
                        .map_err(|e| format!("SetUINT64(frame_rate) failed: {e}"))?;
                    t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                        .map_err(|e| format!("SetUINT32(interlace) failed: {e}"))?;
                }
                Ok(t)
            };

            let in_type = make_base_in_type()?;
            // Hint matched BT.709 limited-range color space so decoders lacking VUI bits
            // (e.g. Microsoft H.264 SW encoder output) match our encoder cleanly; if a strict
            // decoder MFT rejects the extra attributes, retry once with a minimal input type.
            apply_bt709_studio_color_attrs(&in_type);
            if let Err(first_err) = unsafe { transform.SetInputType(0, &in_type, 0) } {
                tracing::debug!(
                    "Decoder SetInputType({codec:?}) rejected color hints ({first_err}); retrying minimal input type"
                );
                let minimal_in = make_base_in_type()?;
                unsafe { transform.SetInputType(0, &minimal_in, 0) }
                    .map_err(|e| format!("Decoder SetInputType({codec:?}) failed: {e}"))?;
            }

            let (
                coded_w,
                coded_h,
                default_stride,
                color_format,
                raw_yuv_matrix,
                raw_nominal_range,
                provides_samples,
                output_buf_size,
            ) = Self::select_nv12_output_type(&transform, width, height)?;

            unsafe {
                let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
                let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
            }

            Ok((
                transform,
                event_gen,
                coded_w,
                coded_h,
                default_stride,
                color_format,
                raw_yuv_matrix,
                raw_nominal_range,
                provides_samples,
                output_buf_size,
            ))
        }

        pub fn take_diag_if_changed(&mut self) -> Option<String> {
            if !self.diag_dirty {
                return None;
            }
            self.diag_dirty = false;
            Some(self.diag_summary())
        }

        pub fn diag_summary(&self) -> String {
            let mat = match self.color_format.matrix {
                super::YuvMatrix::Bt709 => "709",
                super::YuvMatrix::Bt601 => "601",
            };
            let rng = if self.color_format.full_range {
                "full"
            } else {
                "studio"
            };
            let rm = self
                .raw_yuv_matrix
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".into());
            let rr = self
                .raw_nominal_range
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".into());
            format!(
                "{} · {mat}/{rng} (m={rm},r={rr}) · {}×{} s={}",
                self.decoder_name, self.coded_w, self.coded_h, self.default_stride
            )
        }

        fn read_nv12_color_format(cur_out: &IMFMediaType) -> (Nv12ColorFormat, Option<u32>, Option<u32>) {
            let yuv_matrix = unsafe { cur_out.GetUINT32(&MF_MT_YUV_MATRIX) }.ok();
            let nominal_range = unsafe { cur_out.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) }.ok();
            (
                nv12_color_format_from_mf_values(yuv_matrix, nominal_range),
                yuv_matrix,
                nominal_range,
            )
        }

        #[allow(clippy::type_complexity)]
        fn select_nv12_output_type(
            transform: &IMFTransform,
            fallback_w: u32,
            fallback_h: u32,
        ) -> Result<(u32, u32, usize, Nv12ColorFormat, Option<u32>, Option<u32>, bool, u32), String> {
            let mut chosen: Option<IMFMediaType> = None;
            for idx in 0..32u32 {
                let Ok(candidate) = (unsafe { transform.GetOutputAvailableType(0, idx) }) else {
                    break;
                };
                if unsafe { candidate.GetGUID(&MF_MT_SUBTYPE) }.ok() == Some(MFVideoFormat_NV12) {
                    chosen = Some(candidate);
                    break;
                }
            }
            let out_type = match chosen {
                Some(t) => t,
                None => {
                    let t: IMFMediaType = unsafe { MFCreateMediaType() }
                        .map_err(|e| format!("MFCreateMediaType(out) failed: {e}"))?;
                    unsafe {
                        let _ = t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
                        let _ = t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12);
                    }
                    t
                }
            };

            unsafe {
                transform
                    .SetOutputType(0, &out_type, 0)
                    .map_err(|e| format!("Decoder SetOutputType(NV12) failed: {e}"))?;
            }

            let cur_out = unsafe { transform.GetOutputCurrentType(0) }.unwrap_or(out_type);
            let (coded_w, coded_h) = unsafe { cur_out.GetUINT64(&MF_MT_FRAME_SIZE) }
                .map(unpack_u64_u32_pair)
                .unwrap_or((fallback_w.max(2), fallback_h.max(2)));
            let coded_w = coded_w.clamp(2, MAX_NATIVE_FB_WIDTH + 64);
            let coded_h = coded_h.clamp(2, MAX_NATIVE_FB_HEIGHT + 64);

            let max_sane_stride = (MAX_NATIVE_FB_WIDTH as usize + 1024) * 4;
            let raw_stride = unsafe { cur_out.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
                .map(|v| (v as i32).unsigned_abs() as usize)
                .unwrap_or(coded_w as usize);
            let default_stride = raw_stride.clamp(coded_w as usize, max_sane_stride);

            let (color_format, raw_yuv_matrix, raw_nominal_range) =
                Self::read_nv12_color_format(&cur_out);
            let info = unsafe { transform.GetOutputStreamInfo(0) }
                .map_err(|e| format!("Decoder GetOutputStreamInfo failed: {e}"))?;
            let provides_samples = (info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32)) != 0;
            let total_rows = (coded_h as usize)
                .checked_add((coded_h as usize).div_ceil(2))
                .ok_or_else(|| "Decoder NV12 row count overflow".to_string())?;
            let fallback_buf = default_stride
                .checked_mul(total_rows)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| "Decoder output buffer size overflow".to_string())?;
            let output_buf_size = info.cbSize.max(fallback_buf).max(4096);

            Ok((
                coded_w,
                coded_h,
                default_stride,
                color_format,
                raw_yuv_matrix,
                raw_nominal_range,
                provides_samples,
                output_buf_size,
            ))
        }

        pub fn decode_access_unit(
            &mut self,
            annex_b: &[u8],
            display_w: u32,
            display_h: u32,
            rgba_out: &mut Vec<u8>,
        ) -> Result<Option<DecodedVideoFrameMeta>, String> {
            if annex_b.is_empty() {
                return Ok(None);
            }

            let sample = self.build_input_sample(annex_b)?;
            let mut latest_sample: Option<(IMFSample, DecodedSampleMeta)> = None;

            // Async MFT contract: wait for a matched METransformNeedInput token (draining any
            // pending METransformHaveOutput immediately so the output queue never stalls), and
            // NEVER discard METransformNeedInput events during output draining.
            if self.event_gen.is_some() {
                let deadline = std::time::Instant::now() + std::time::Duration::from_millis(80);
                while self.pending_need_input == 0 {
                    let mut progressed = false;
                    for _ in 0..32 {
                        let ev = {
                            let Some(ref eg) = self.event_gen else {
                                break;
                            };
                            match unsafe { eg.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                                Ok(ev) => ev,
                                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                                Err(e) => {
                                    self.faulted_or_timed_out = true;
                                    return Err(format!("Async decoder GetEvent failed: {e}"));
                                }
                            }
                        };
                        let ev_type = unsafe { ev.GetType() }.unwrap_or(0);
                        if ev_type == METransformNeedInput.0 as u32 {
                            self.pending_need_input = self.pending_need_input.saturating_add(1);
                            progressed = true;
                            break;
                        } else if ev_type == METransformHaveOutput.0 as u32 {
                            if let Some(s) = self.pull_one_sample(display_w, display_h).inspect_err(|_| {
                                self.faulted_or_timed_out = true;
                            })? {
                                latest_sample = Some(s);
                            }
                            progressed = true;
                        }
                    }
                    if self.pending_need_input > 0 {
                        break;
                    }
                    if std::time::Instant::now() >= deadline {
                        self.faulted_or_timed_out = true;
                        return Err("Async decoder MFT timed out waiting for input event".into());
                    }
                    if !progressed {
                        self.poll_timer.sleep(std::time::Duration::from_micros(500));
                    }
                }
                self.pending_need_input = self.pending_need_input.saturating_sub(1);
            }

            self.frame_index = self.frame_index.saturating_add(1);
            unsafe {
                self.transform.ProcessInput(0, &sample, 0).map_err(|e| {
                    self.faulted_or_timed_out = true;
                    format!("Decoder ProcessInput({:?}) failed: {e}", self.codec)
                })?;
            }

            if self.event_gen.is_some() {
                // Only break early once a frame finishes AFTER this `ProcessInput`; breaking on a
                // stale pre-input drained sample would lock async MFTs into permanent +1-frame lag.
                let mut decoded_after_input = false;
                let output_deadline =
                    std::time::Instant::now() + std::time::Duration::from_millis(12);
                loop {
                    let mut drained_any = false;
                    for _ in 0..32 {
                        let ev = {
                            let Some(ref eg) = self.event_gen else {
                                break;
                            };
                            match unsafe { eg.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                                Ok(ev) => ev,
                                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                                Err(e) => {
                                    self.faulted_or_timed_out = true;
                                    return Err(format!(
                                        "Async decoder output GetEvent failed: {e}"
                                    ));
                                }
                            }
                        };
                        drained_any = true;
                        let ev_type = unsafe { ev.GetType() }.unwrap_or(0);
                        if ev_type == METransformNeedInput.0 as u32 {
                            self.pending_need_input = self.pending_need_input.saturating_add(1);
                        } else if ev_type == METransformHaveOutput.0 as u32
                            && let Some(s) =
                                self.pull_one_sample(display_w, display_h).inspect_err(|_| {
                                    self.faulted_or_timed_out = true;
                                })?
                        {
                            latest_sample = Some(s);
                            decoded_after_input = true;
                        }
                    }
                    if decoded_after_input || std::time::Instant::now() >= output_deadline {
                        break;
                    }
                    if !drained_any {
                        self.poll_timer.sleep(std::time::Duration::from_micros(500));
                    }
                }
            } else {
                // Sync MFT drain loop (handles MF_E_TRANSFORM_STREAM_CHANGE automatically).
                for _ in 0..8 {
                    match self.pull_one_sample(display_w, display_h)? {
                        Some(s) => {
                            latest_sample = Some(s);
                        }
                        None => break,
                    }
                }
            }

            if let Some((sample, sample_meta)) = latest_sample {
                let (actual_w, actual_h) = self.extract_nv12_sample_to_rgba(
                    &sample,
                    sample_meta,
                    display_w,
                    display_h,
                    rgba_out,
                )?;
                Ok(Some(DecodedVideoFrameMeta {
                    width: actual_w,
                    height: actual_h,
                }))
            } else {
                Ok(None)
            }
        }

        fn build_input_sample(&self, data: &[u8]) -> Result<IMFSample, String> {
            let sample: IMFSample = unsafe { MFCreateSample() }
                .map_err(|e| format!("MFCreateSample failed: {e}"))?;
            let buf: IMFMediaBuffer = unsafe { MFCreateMemoryBuffer(data.len() as u32) }
                .map_err(|e| format!("MFCreateMemoryBuffer failed: {e}"))?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            unsafe {
                buf.Lock(&mut ptr, None, None)
                    .map_err(|e| format!("Input buffer Lock failed: {e}"))?;
                std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
                let _ = buf.Unlock();
                buf.SetCurrentLength(data.len() as u32)
                    .map_err(|e| format!("Input SetCurrentLength failed: {e}"))?;
                sample
                    .AddBuffer(&buf)
                    .map_err(|e| format!("Input AddBuffer failed: {e}"))?;
                // 60 fps synthetic timestamp (166,667 × 100ns units)
                let _ = sample.SetSampleTime(self.frame_index * 166_667);
                let _ = sample.SetSampleDuration(166_667);
            }
            Ok(sample)
        }

        fn pull_one_sample(
            &mut self,
            display_w: u32,
            display_h: u32,
        ) -> Result<Option<(IMFSample, DecodedSampleMeta)>, String> {
            // Bounded stream-change retry loop (never unbounded recursion on malformed bitstreams).
            for _ in 0..3 {
                let slot_idx = self.next_out_slot & 1;
                let out_sample_opt: Option<IMFSample> = if self.provides_samples {
                    None
                } else {
                    let need_alloc = match self.cached_out_samples[slot_idx].as_ref() {
                        Some((_, _, cap)) => *cap < self.output_buf_size,
                        None => true,
                    };
                    let (s, b, _) = if need_alloc {
                        let s: IMFSample = unsafe { MFCreateSample() }
                            .map_err(|e| format!("MFCreateSample(out) failed: {e}"))?;
                        let b: IMFMediaBuffer =
                            unsafe { MFCreateMemoryBuffer(self.output_buf_size) }
                                .map_err(|e| format!("MFCreateMemoryBuffer(out) failed: {e}"))?;
                        unsafe {
                            s.AddBuffer(&b)
                                .map_err(|e| format!("Output AddBuffer failed: {e}"))?;
                        }
                        &*self.cached_out_samples[slot_idx].insert((s, b, self.output_buf_size))
                    } else if let Some(entry) = self.cached_out_samples[slot_idx].as_ref() {
                        entry
                    } else {
                        return Err("Cached decoder output sample missing".into());
                    };
                    unsafe {
                        let _ = s.DeleteAllItems();
                        let _ = b.SetCurrentLength(0);
                    }
                    Some(s.clone())
                };

                let mut out_buf = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: std::mem::ManuallyDrop::new(out_sample_opt),
                    dwStatus: 0,
                    pEvents: std::mem::ManuallyDrop::new(None),
                }];
                let mut status = 0u32;
                let res = unsafe { self.transform.ProcessOutput(0, &mut out_buf, &mut status) };

                let out_sample = unsafe { std::mem::ManuallyDrop::take(&mut out_buf[0].pSample) };
                let _out_events = unsafe { std::mem::ManuallyDrop::take(&mut out_buf[0].pEvents) };

                match res {
                    Ok(()) => {
                        if !self.provides_samples && out_sample.is_some() {
                            // Flip slot ONLY when ProcessOutput returned a filled sample so a
                            // subsequent probe or empty `Ok(())` never clears `latest_sample`!
                            self.next_out_slot ^= 1;
                        }
                        let meta = DecodedSampleMeta {
                            coded_w: self.coded_w,
                            coded_h: self.coded_h,
                            default_stride: self.default_stride,
                            color_format: self.color_format,
                        };
                        return Ok(out_sample.map(|s| (s, meta)));
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        self.cached_out_samples = [None, None];
                        self.next_out_slot = 0;
                        let (
                            cw,
                            ch,
                            stride,
                            color_format,
                            raw_yuv_matrix,
                            raw_nominal_range,
                            provides,
                            buf_sz,
                        ) = Self::select_nv12_output_type(&self.transform, display_w, display_h)?;
                        self.coded_w = cw;
                        self.coded_h = ch;
                        self.default_stride = stride;
                        self.color_format = color_format;
                        self.raw_yuv_matrix = raw_yuv_matrix;
                        self.raw_nominal_range = raw_nominal_range;
                        self.diag_dirty = true;
                        self.provides_samples = provides;
                        self.output_buf_size = buf_sz;
                        tracing::info!(
                            "Media Foundation {:?} decoder stream changed (coded={}×{}, stride={}, matrix={:?}, full_range={}, raw_m={:?}, raw_r={:?})",
                            self.codec,
                            cw,
                            ch,
                            stride,
                            color_format.matrix,
                            color_format.full_range,
                            raw_yuv_matrix,
                            raw_nominal_range,
                        );
                        continue;
                    }
                    Err(e) => {
                        return Err(format!(
                            "Decoder ProcessOutput({:?}) failed: {e}",
                            self.codec
                        ));
                    }
                }
            }
            Err(format!(
                "Decoder ProcessOutput({:?}) exceeded MF_E_TRANSFORM_STREAM_CHANGE retry limit",
                self.codec
            ))
        }

        fn extract_nv12_sample_to_rgba(
            &self,
            sample: &IMFSample,
            meta: DecodedSampleMeta,
            display_w: u32,
            display_h: u32,
            rgba_out: &mut Vec<u8>,
        ) -> Result<(u32, u32), String> {
            let buf: IMFMediaBuffer = unsafe { sample.ConvertToContiguousBuffer() }
                .map_err(|e| format!("ConvertToContiguousBuffer failed: {e}"))?;
            let dw = display_w.min(meta.coded_w);
            let dh = display_h.min(meta.coded_h);
            let max_sane_stride = (MAX_NATIVE_FB_WIDTH as usize + 1024) * 4;

            // Prefer `IMF2DBuffer::Lock2D` when supported so exact GPU/MFT row pitch is honored.
            if let Ok(buf2d) = buf.cast::<IMF2DBuffer>() {
                let mut scan0: *mut u8 = std::ptr::null_mut();
                let mut pitch: i32 = 0;
                match unsafe { buf2d.Lock2D(&mut scan0, &mut pitch) } {
                    Ok(()) => {
                        let maybe_slice_bounds = if !scan0.is_null() && pitch > 0 {
                            let stride = pitch as usize;
                            let uv_rows = (meta.coded_h as usize).div_ceil(2);
                            if stride >= meta.coded_w as usize && stride <= max_sane_stride {
                                stride
                                    .checked_mul(meta.coded_h as usize)
                                    .and_then(|uv_off| {
                                        stride
                                            .checked_mul(uv_rows)
                                            .and_then(|uv_bytes| uv_off.checked_add(uv_bytes))
                                            .map(|total| (stride, uv_off, total))
                                    })
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        if let Some((stride, uv_offset, total)) = maybe_slice_bounds {
                            let slice = unsafe { std::slice::from_raw_parts(scan0, total) };
                            let conv_res = nv12_to_rgba_with_color(
                                slice,
                                stride,
                                uv_offset,
                                stride,
                                dw,
                                dh,
                                meta.color_format,
                                rgba_out,
                            );
                            unsafe {
                                let _ = buf2d.Unlock2D();
                            }
                            return conv_res.map(|()| (dw, dh));
                        }
                        unsafe {
                            let _ = buf2d.Unlock2D();
                        }
                    }
                    Err(e) if e.code() == E_NOTIMPL => {}
                    Err(_) => {}
                }
            }

            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut cur_len: u32 = 0;
            unsafe {
                buf.Lock(&mut ptr, None, Some(&mut cur_len))
                    .map_err(|e| format!("Output buffer Lock failed: {e}"))?;
            }
            if ptr.is_null() || cur_len == 0 {
                unsafe {
                    let _ = buf.Unlock();
                }
                return Err("Decoder returned empty NV12 buffer".into());
            }
            let slice = unsafe { std::slice::from_raw_parts(ptr, cur_len as usize) };
            let stride = meta.default_stride.max(meta.coded_w as usize);
            let uv_offset = stride
                .checked_mul(meta.coded_h as usize)
                .ok_or_else(|| {
                    unsafe {
                        let _ = buf.Unlock();
                    }
                    "NV12 UV plane offset overflow".to_string()
                })?;
            let conv_res = nv12_to_rgba_with_color(
                slice,
                stride,
                uv_offset,
                stride,
                dw,
                dh,
                meta.color_format,
                rgba_out,
            );
            unsafe {
                let _ = buf.Unlock();
            }
            conv_res.map(|()| (dw, dh))
        }
    }

    impl Drop for WinMfVideoDecoder {
        fn drop(&mut self) {
            unsafe {
                // Skip END_OF_STREAM drain on a timed-out/faulted async MFT so teardown never
                // stalls waiting for a wedged GPU/driver pipeline to drain.
                if !self.faulted_or_timed_out {
                    let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                }
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bt709_bgra_nv12_rgba_roundtrip_preserves_colors_and_odd_dimensions() {
        // Test odd dimensions (17×15) to verify edge-replication padding & exact crop!
        let w = 17u32;
        let h = 15u32;
        let stride = (w as usize) * 4 + 8; // non-zero extra row pitch!
        let mut bgra = vec![0u8; stride * (h as usize)];

        // Fill solid color quadrants: Red, Green, Blue, White
        for y in 0..h as usize {
            for x in 0..w as usize {
                let off = y * stride + x * 4;
                let (r, g, b) = match (x < 8, y < 8) {
                    (true, true) => (255u8, 0u8, 0u8),
                    (false, true) => (0u8, 255u8, 0u8),
                    (true, false) => (0u8, 0u8, 255u8),
                    (false, false) => (240u8, 240u8, 240u8),
                };
                bgra[off] = b;
                bgra[off + 1] = g;
                bgra[off + 2] = r;
                bgra[off + 3] = 255;
            }
        }

        let mut nv12 = Vec::new();
        let (enc_w, enc_h) = bgra_to_nv12_bt709(&bgra, stride, w, h, &mut nv12).expect("encode nv12");
        assert_eq!((enc_w, enc_h), (18, 16));
        assert_eq!(nv12.len(), nv12_buffer_len(18, 16).unwrap());

        let mut rgba = Vec::new();
        nv12_to_rgba_bt709(
            &nv12,
            enc_w as usize,
            (enc_w as usize) * (enc_h as usize),
            enc_w as usize,
            w,
            h,
            &mut rgba,
        )
        .expect("decode rgba");
        assert_eq!(rgba.len(), (w * h * 4) as usize);

        // Verify interior pixel of each quadrant stays within ±3 of original RGB (studio BT.709)
        let check_px = |x: usize, y: usize, er: u8, eg: u8, eb: u8| {
            let o = (y * (w as usize) + x) * 4;
            assert!(
                rgba[o].abs_diff(er) <= 3
                    && rgba[o + 1].abs_diff(eg) <= 3
                    && rgba[o + 2].abs_diff(eb) <= 3
                    && rgba[o + 3] == 255,
                "pixel ({x},{y}) got ({},{},{},{}) expected ({er},{eg},{eb},255)",
                rgba[o],
                rgba[o + 1],
                rgba[o + 2],
                rgba[o + 3]
            );
        };
        check_px(2, 2, 255, 0, 0);
        check_px(12, 2, 0, 255, 0);
        check_px(2, 12, 0, 0, 255);
        check_px(12, 12, 240, 240, 240);
        // Bottom-right odd edge pixel (16, 14) must also decode cleanly without black border!
        check_px(16, 14, 240, 240, 240);
    }

    #[test]
    fn nv12_to_rgba_with_color_matches_full_range_and_bt601_outputs() {
        let mut rgba = Vec::new();
        // Full-range BT.709 pure black (Y=0,U=128,V=128) & white (Y=255,U=128,V=128)
        let nv12_black = [0u8, 0, 0, 0, 128, 128];
        nv12_to_rgba_with_color(
            &nv12_black,
            2,
            4,
            2,
            2,
            2,
            Nv12ColorFormat {
                matrix: YuvMatrix::Bt709,
                full_range: true,
            },
            &mut rgba,
        )
        .unwrap();
        assert_eq!(&rgba[0..4], &[0, 0, 0, 255]);

        let nv12_dark = [20u8, 20, 20, 20, 128, 128];
        nv12_to_rgba_with_color(
            &nv12_dark,
            2,
            4,
            2,
            2,
            2,
            Nv12ColorFormat {
                matrix: YuvMatrix::Bt709,
                full_range: true,
            },
            &mut rgba,
        )
        .unwrap();
        assert_eq!(&rgba[0..4], &[20, 20, 20, 255]);

        let nv12_white = [255u8, 255, 255, 255, 128, 128];
        nv12_to_rgba_with_color(
            &nv12_white,
            2,
            4,
            2,
            2,
            2,
            Nv12ColorFormat {
                matrix: YuvMatrix::Bt709,
                full_range: true,
            },
            &mut rgba,
        )
        .unwrap();
        assert_eq!(&rgba[0..4], &[255, 255, 255, 255]);

        // Studio-range BT.601 teal reference: RGB (32,176,208) -> Y=133, U=163, V=63
        let nv12_601 = [133u8, 133, 133, 133, 163, 63];
        nv12_to_rgba_with_color(
            &nv12_601,
            2,
            4,
            2,
            2,
            2,
            Nv12ColorFormat {
                matrix: YuvMatrix::Bt601,
                full_range: false,
            },
            &mut rgba,
        )
        .unwrap();
        assert!(
            rgba[0].abs_diff(32) <= 3
                && rgba[1].abs_diff(176) <= 3
                && rgba[2].abs_diff(208) <= 3
                && rgba[3] == 255
        );

        // Full-range BT.601 teal reference: RGB (32,176,208) -> Y=136, U=168, V=53
        let nv12_601_full = [136u8, 136, 136, 136, 168, 53];
        nv12_to_rgba_with_color(
            &nv12_601_full,
            2,
            4,
            2,
            2,
            2,
            Nv12ColorFormat {
                matrix: YuvMatrix::Bt601,
                full_range: true,
            },
            &mut rgba,
        )
        .unwrap();
        assert!(
            rgba[0].abs_diff(32) <= 3
                && rgba[1].abs_diff(176) <= 3
                && rgba[2].abs_diff(208) <= 3
                && rgba[3] == 255
        );

        // Verify MF attribute mapping helper defaults safely to studio BT.709
        assert_eq!(
            nv12_color_format_from_mf_values(None, None),
            Nv12ColorFormat {
                matrix: YuvMatrix::Bt709,
                full_range: false,
            }
        );
        assert_eq!(
            nv12_color_format_from_mf_values(Some(2), Some(1)),
            Nv12ColorFormat {
                matrix: YuvMatrix::Bt601,
                full_range: true,
            }
        );
    }

    #[test]
    fn negotiate_video_codec_plan_obeys_fallback_order_and_never_uses_sw_hevc() {
        let full_host = HostVideoCapabilities {
            h264_hw: true,
            h264_sw: true,
            hevc_hw: true,
            h264_hw_name: Some("NVIDIA H.264".into()),
            h264_sw_name: Some("MS H.264".into()),
            hevc_hw_name: Some("NVIDIA HEVC".into()),
        };

        // Auto with full client -> HEVC HW -> H264 HW -> H264 SW -> Tiles
        assert_eq!(
            negotiate_video_codec_plan(VideoCodecMode::Auto, &full_host, true, true),
            vec![
                VideoEncoderCandidate::HevcHw,
                VideoEncoderCandidate::H264Hw,
                VideoEncoderCandidate::H264Sw,
                VideoEncoderCandidate::Tiles,
            ]
        );
        // Auto when client lacks HEVC -> skips HEVC directly to H264 HW
        assert_eq!(
            negotiate_video_codec_plan(VideoCodecMode::Auto, &full_host, true, false),
            vec![
                VideoEncoderCandidate::H264Hw,
                VideoEncoderCandidate::H264Sw,
                VideoEncoderCandidate::Tiles,
            ]
        );
        // Explicit H264 skips HEVC even if both support HEVC
        assert_eq!(
            negotiate_video_codec_plan(VideoCodecMode::H264, &full_host, true, true),
            vec![
                VideoEncoderCandidate::H264Hw,
                VideoEncoderCandidate::H264Sw,
                VideoEncoderCandidate::Tiles,
            ]
        );
        // Explicit Tiles skips all video codecs
        assert_eq!(
            negotiate_video_codec_plan(VideoCodecMode::Tiles, &full_host, true, true),
            vec![VideoEncoderCandidate::Tiles]
        );
        // Legacy client (neither h264 nor hevc) -> strictly Tiles
        assert_eq!(
            negotiate_video_codec_plan(VideoCodecMode::Auto, &full_host, false, false),
            vec![VideoEncoderCandidate::Tiles]
        );
    }

    #[test]
    fn sample_mean_luma_rgba_measures_uniform_and_rejects_short_buffers() {
        let w = 64u32;
        let h = 64u32;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[0] = 30;
            px[1] = 30;
            px[2] = 30;
            px[3] = 255;
        }
        let luma = sample_mean_luma_rgba(&rgba, w, h).expect("valid uniform buffer");
        assert!((luma - 30.0).abs() < 0.01, "expected ~30.0, got {luma}");
        assert!(sample_mean_luma_rgba(&rgba[..16], w, h).is_none());
        assert!(sample_mean_luma_rgba(&rgba, 0, h).is_none());
    }

    #[test]
    fn bt709_zero_sum_chroma_keeps_neutral_white_and_gray_exact_128() {
        let w = 19u32;
        let h = 17u32;
        let stride = (w as usize) * 4 + 12;
        let enc_w = align_even_dim(w, MAX_NATIVE_FB_WIDTH);
        let enc_h = align_even_dim(h, MAX_NATIVE_FB_HEIGHT);
        let nv12_len = nv12_buffer_len(enc_w, enc_h).unwrap();
        let mut nv12 = vec![0u8; nv12_len];

        for level in [0u8, 128u8, 255u8] {
            let mut bgra = vec![0u8; stride * (h as usize)];
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let off = y * stride + x * 4;
                    bgra[off] = level;
                    bgra[off + 1] = level;
                    bgra[off + 2] = level;
                    bgra[off + 3] = 255;
                }
            }
            let (ew, eh) =
                bgra_to_nv12_bt709_into_slice(&bgra, stride, w, h, &mut nv12).expect("into_slice");
            assert_eq!((ew, eh), (20, 18));
            let y_len = (ew as usize) * (eh as usize);
            let uv_plane = &nv12[y_len..nv12_len];
            // Exact zero-sum Q10 BT.709 chroma guarantees neutral R=G=B maps to exact U=128, V=128
            // (eliminating the -2 yellow tint drift against lossless RGB444 text polish frames).
            assert!(
                uv_plane.iter().all(|&v| v == 128),
                "neutral level {level} drifted from exact U=128/V=128: {:?}",
                &uv_plane[..8]
            );
        }
    }
}
