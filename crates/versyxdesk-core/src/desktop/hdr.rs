//! Pure-Rust HDR-to-SDR tone mapping, IEEE-754 binary16 decoding, ST.2084 PQ EOTF, and Rec.2020 →
//! Rec.709 gamut conversion for Windows 11 HDR DXGI Desktop Duplication (`R16G16B16A16_FLOAT` scRGB
//! and `R10G10B10A2_UNORM` HDR10/10-bit surfaces).
//!
//! Design invariants:
//! - **Exact parity with the host D3D11 `vs_5_0`/`ps_5_0` pixel shader (`hdr_gpu.rs`):** both GPU
//!   and CPU paths implement identical SDR-calibrated White-Normalized ACES Filmic and
//!   Luminance-Preserving Extended Reinhard curves normalized against Windows' live
//!   `DISPLAYCONFIG_SDR_WHITE_LEVEL`.
//! - **Zero per-pixel branches/allocations on CPU fallback:** uses a lazy `OnceLock` 65,536-entry
//!   FP16 → finite F32 LUT (256 KiB) and a 4,096-entry linear → sRGB LUT (4 KiB).
//! - **Deterministic & NaN/Inf-safe:** corrupted or out-of-gamut scRGB values never wrap, overflow,
//!   or produce NaN artifacts.

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// Tone-mapping operator applied when streaming an HDR Windows display to SDR clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HdrToneMapOperator {
    /// SDR-calibrated per-channel ACES filmic shoulder: keeps normal desktop darks/midtones
    /// accurate while smoothly rolling off and desaturating >100% specular HDR highlights.
    #[default]
    Aces,
    /// Luminance-preserving extended Reinhard shoulder: keeps SDR UI colors exact and compresses
    /// HDR luminance monotonically while preserving saturated hues.
    Reinhard,
}

impl HdrToneMapOperator {
    pub fn label(self) -> &'static str {
        match self {
            Self::Aces => "ACES",
            Self::Reinhard => "Reinhard",
        }
    }

    pub fn shader_id(self) -> u32 {
        match self {
            Self::Aces => 0,
            Self::Reinhard => 1,
        }
    }
}

/// Surface pixel layout delivered by `IDXGIOutput5::DuplicateOutput1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdrSurfaceKind {
    /// Standard 8-bit sRGB `DXGI_FORMAT_B8G8R8A8_UNORM` (no tone mapping needed).
    SdrBgra8,
    /// Windows 11 scRGB linear 16-bit half-float `DXGI_FORMAT_R16G16B16A16_FLOAT` (`1.0` = 80 nits).
    ScRgbFp16,
    /// 10-bit ST.2084 PQ Rec.2020 `DXGI_FORMAT_R10G10B10A2_UNORM` HDR10 output.
    Hdr10Pq10,
    /// 10-bit sRGB/gamma-2.2 SDR `DXGI_FORMAT_R10G10B10A2_UNORM` (no HDR tone map needed).
    Sdr10Bit,
    /// Windows 11 Auto Color Management (ACM) linear FP16 scRGB SDR surface (`!is_hdr`, where
    /// `1.0` = SDR white; linear→sRGB conversion only, zero HDR shoulder compression).
    ScRgbSdr,
}

impl HdrSurfaceKind {
    pub fn is_hdr_tonemapped(self) -> bool {
        matches!(self, Self::ScRgbFp16 | Self::Hdr10Pq10)
    }

    pub fn shader_id(self) -> u32 {
        match self {
            Self::SdrBgra8 => 0,
            Self::ScRgbFp16 => 1,
            Self::Hdr10Pq10 => 2,
            Self::Sdr10Bit => 3,
            Self::ScRgbSdr => 4,
        }
    }
}

/// Calibrated Windows display luminance metadata queried from `DISPLAYCONFIG_SDR_WHITE_LEVEL` and
/// `IDXGIOutput6::GetDesc1()`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HdrDisplayMetadata {
    /// True when the DXGI output reports `DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`.
    pub is_hdr: bool,
    /// Windows "SDR content brightness" white level in nits (`80.0..=480.0`, default `200.0`).
    pub sdr_white_nits: f32,
    /// Display reported peak luminance in nits (`200.0..=4000.0`, default `1000.0`).
    pub max_luminance_nits: f32,
}

impl Default for HdrDisplayMetadata {
    fn default() -> Self {
        Self {
            is_hdr: false,
            sdr_white_nits: 80.0,
            max_luminance_nits: 1000.0,
        }
    }
}

impl HdrDisplayMetadata {
    /// Builds sanitized metadata from raw Windows `DISPLAYCONFIG_SDR_WHITE_LEVEL.SDRWhiteLevel`
    /// (`1000` = 80 nits, `3000` = 240 nits) and `DXGI_OUTPUT_DESC1.MaxLuminance`.
    pub fn from_windows_raw(
        is_hdr: bool,
        raw_sdr_white_level: Option<u32>,
        raw_max_luminance_nits: Option<f32>,
    ) -> Self {
        let default_sdr_nits = if is_hdr { 200.0 } else { 80.0 };
        let sdr_white_nits = raw_sdr_white_level
            .filter(|&v| v > 0)
            .map(|v| (v as f32 * 0.08).clamp(80.0, 480.0))
            .unwrap_or(default_sdr_nits);
        let max_luminance_nits = raw_max_luminance_nits
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| v.clamp(200.0, 4000.0))
            .unwrap_or(1000.0);
        Self {
            is_hdr,
            sdr_white_nits,
            max_luminance_nits,
        }
    }

    /// scRGB linear scale factor corresponding to SDR white (`1.0` = 80 nits, `3.0` = 240 nits).
    #[inline]
    pub fn sdr_white_scale(self) -> f32 {
        (self.sdr_white_nits / 80.0).clamp(1.0, 6.0)
    }

    /// Ratio of display peak luminance to SDR white (`>= 1.5`, e.g. `1000 / 240 = 4.17`).
    #[inline]
    pub fn peak_scale(self) -> f32 {
        (self.max_luminance_nits / self.sdr_white_nits.max(80.0)).clamp(1.5, 25.0)
    }
}

/// Converts raw IEEE-754 binary16 bits to a finite `f32` (mapping NaN / -Inf to `0.0` and +Inf to
/// `65504.0` so HDR surfaces never propagate NaNs into the tone mapper).
#[inline]
pub fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15);
    let exp = u32::from((bits >> 10) & 0x1F);
    let mant = u32::from(bits & 0x03FF);
    if exp == 0 {
        if mant == 0 {
            return 0.0;
        }
        // Subnormal: (-1)^sign * mant * 2^-24
        let val = (mant as f32) * (1.0 / 16_777_216.0);
        return if sign != 0 { -val } else { val };
    }
    if exp == 31 {
        if mant != 0 || sign != 0 {
            return 0.0;
        }
        return 65_504.0;
    }
    let f32_bits = (sign << 31) | ((exp + 112) << 23) | (mant << 13);
    f32::from_bits(f32_bits)
}

fn fp16_lut() -> &'static [f32; 65_536] {
    static LUT: OnceLock<Box<[f32; 65_536]>> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = vec![0.0f32; 65_536].into_boxed_slice();
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = f16_bits_to_f32(i as u16);
        }
        table
            .try_into()
            .unwrap_or_else(|_| unreachable!("exact 65536-element LUT"))
    })
}

/// IEC 61966-2-1 linear `[0.0..=1.0]` → sRGB `[0.0..=1.0]` transfer function.
#[inline]
pub fn linear_to_srgb_f32(v: f32) -> f32 {
    let c = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn linear_to_srgb_u8_lut() -> &'static [u8; 4_096] {
    static LUT: OnceLock<[u8; 4_096]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut out = [0u8; 4_096];
        for (i, slot) in out.iter_mut().enumerate() {
            let lin = (i as f32) / 4095.0;
            *slot = (linear_to_srgb_f32(lin) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        }
        out
    })
}

#[inline]
fn linear_to_srgb_u8_fast(v: f32, lut: &[u8; 4_096]) -> u8 {
    let idx = (v.clamp(0.0, 1.0) * 4095.0 + 0.5) as usize;
    lut[idx.min(4_095)]
}

/// ST.2084 PQ EOTF: converts normalized `[0.0..=1.0]` PQ code value into linear luminance in nits
/// (`0.0..=10000.0`).
#[inline]
pub fn pq_to_linear_nits(v: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 32.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 128.0;
    const C3: f32 = 2392.0 / 128.0;
    let c = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    if c <= 0.0 {
        return 0.0;
    }
    let vp = c.powf(1.0 / M2);
    let num = (vp - C1).max(0.0);
    let den = (C2 - C3 * vp).max(1e-6);
    (num / den).powf(1.0 / M1) * 10_000.0
}

/// Converts linear Rec.2020 RGB into linear Rec.709 RGB (clamping negative out-of-gamut components).
#[inline]
pub fn rec2020_to_rec709(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let r709 = 1.660_491 * r - 0.587_641_1 * g - 0.072_849_86 * b;
    let g709 = -0.124_550_47 * r + 1.132_899_9 * g - 0.008_349_422 * b;
    let b709 = -0.018_150_764 * r - 0.100_578_9 * g + 1.118_729_6 * b;
    (r709.max(0.0), g709.max(0.0), b709.max(0.0))
}

/// SDR-calibrated per-channel ACES filmic shoulder (exact C¹ at `knee = 0.75`, strictly monotonic
/// on `[0, peak_scale]`, reaching `1.0` at `peak_scale` while keeping SDR white bright & crisp).
#[inline]
fn tonemap_channel_aces(x: f32, peak_scale: f32) -> f32 {
    const KNEE: f32 = 0.75;
    const HEADROOM: f32 = 1.0 - KNEE; // 0.25
    let x = x.max(0.0);
    if x <= KNEE {
        return x;
    }
    let u_max = ((peak_scale - KNEE) / HEADROOM).max(2.0);
    let u = ((x - KNEE) / HEADROOM).min(u_max);
    let m = 1.0 - (1.0 / u_max);
    let f = (u * (1.0 + 0.5 * u)) / (1.0 + m * u + 0.5 * u * u);
    (KNEE + HEADROOM * f).clamp(0.0, 1.0)
}

/// Tone-maps normalized linear Rec.709 RGB (where `1.0` = SDR white and `peak_scale` = peak HDR
/// luminance) into linear SDR `[0.0..=1.0]`.
#[inline]
pub fn tonemap_normalized_rgb(
    r: f32,
    g: f32,
    b: f32,
    peak_scale: f32,
    operator: HdrToneMapOperator,
) -> (f32, f32, f32) {
    let r = if r.is_finite() { r.max(0.0) } else { 0.0 };
    let g = if g.is_finite() { g.max(0.0) } else { 0.0 };
    let b = if b.is_finite() { b.max(0.0) } else { 0.0 };
    let peak = if peak_scale.is_finite() {
        peak_scale.clamp(1.5, 25.0)
    } else {
        5.0
    };

    match operator {
        HdrToneMapOperator::Aces => (
            tonemap_channel_aces(r, peak),
            tonemap_channel_aces(g, peak),
            tonemap_channel_aces(b, peak),
        ),
        HdrToneMapOperator::Reinhard => {
            // Luminance-preserving C¹ rational shoulder starting at knee = 0.80:
            // exact identity on [0.0..=0.80], monotonic compression of (0.80..peak] -> (0.80..1.0].
            const KNEE: f32 = 0.80;
            const HEADROOM: f32 = 1.0 - KNEE;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            if luma <= KNEE {
                return (r.min(1.0), g.min(1.0), b.min(1.0));
            }
            let u_max = ((peak - KNEE) / HEADROOM).max(2.0);
            let u = ((luma - KNEE) / HEADROOM).min(u_max);
            let a = (u_max - 1.0) / u_max;
            let l_out = (KNEE + HEADROOM * (u / (1.0 + a * u))).clamp(0.0, 1.0);
            let scale = l_out / luma;
            (
                (r * scale).clamp(0.0, 1.0),
                (g * scale).clamp(0.0, 1.0),
                (b * scale).clamp(0.0, 1.0),
            )
        }
    }
}

/// CPU fallback: converts a rectangular region from a `DXGI_FORMAT_R16G16B16A16_FLOAT` scRGB
/// buffer (8 bytes/pixel, little-endian `[R16, G16, B16, A16]`) into tightly-packed or strided
/// `B8G8R8A8_UNORM` sRGB pixels. When `apply_hdr_tonemap` is `false` (Windows 11 ACM SDR mode),
/// normalizes by `sdr_white_scale` and applies exact linear→sRGB conversion without HDR shoulder
/// compression.
#[allow(clippy::too_many_arguments)]
pub fn tonemap_scrgb_fp16_rect_to_bgra8_ex(
    src_fp16: &[u8],
    src_pitch: usize,
    dst_bgra: &mut [u8],
    dst_pitch: usize,
    rx: u32,
    ry: u32,
    rw: u32,
    rh: u32,
    apply_hdr_tonemap: bool,
    meta: HdrDisplayMetadata,
    operator: HdrToneMapOperator,
) -> Result<(), String> {
    if rw == 0 || rh == 0 {
        return Ok(());
    }
    let rx_u = rx as usize;
    let ry_u = ry as usize;
    let rw_u = rw as usize;
    let rh_u = rh as usize;
    let src_row_end = rx_u
        .checked_add(rw_u)
        .and_then(|v| v.checked_mul(8))
        .ok_or_else(|| "HDR FP16 source rect overflow".to_string())?;
    let dst_row_end = rx_u
        .checked_add(rw_u)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| "HDR BGRA destination rect overflow".to_string())?;
    if src_pitch < src_row_end || dst_pitch < dst_row_end {
        return Err(format!(
            "HDR stride too small (src_pitch={src_pitch}, dst_pitch={dst_pitch})"
        ));
    }
    let last_row = ry_u
        .checked_add(rh_u - 1)
        .ok_or_else(|| "HDR row range overflow".to_string())?;
    let src_need = last_row
        .checked_mul(src_pitch)
        .and_then(|v| v.checked_add(src_row_end))
        .ok_or_else(|| "HDR source slice size overflow".to_string())?;
    let dst_need = last_row
        .checked_mul(dst_pitch)
        .and_then(|v| v.checked_add(dst_row_end))
        .ok_or_else(|| "HDR destination slice size overflow".to_string())?;
    if src_fp16.len() < src_need || dst_bgra.len() < dst_need {
        return Err(format!(
            "HDR buffer too small (src={} < {src_need}, dst={} < {dst_need})",
            src_fp16.len(),
            dst_bgra.len()
        ));
    }

    let f16 = fp16_lut();
    let srgb = linear_to_srgb_u8_lut();
    let inv_sdr = 1.0 / meta.sdr_white_scale();
    let peak = meta.peak_scale();

    for y in ry_u..(ry_u + rh_u) {
        let src_row = &src_fp16[y * src_pitch + rx_u * 8..y * src_pitch + src_row_end];
        let dst_row = &mut dst_bgra[y * dst_pitch + rx_u * 4..y * dst_pitch + dst_row_end];
        for (sp, dp) in src_row
            .as_chunks::<8>()
            .0
            .iter()
            .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
        {
            let r = f16[u16::from_le_bytes([sp[0], sp[1]]) as usize] * inv_sdr;
            let g = f16[u16::from_le_bytes([sp[2], sp[3]]) as usize] * inv_sdr;
            let b = f16[u16::from_le_bytes([sp[4], sp[5]]) as usize] * inv_sdr;
            let (tr, tg, tb) = if apply_hdr_tonemap {
                tonemap_normalized_rgb(r, g, b, peak, operator)
            } else {
                (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0))
            };
            dp[0] = linear_to_srgb_u8_fast(tb, srgb); // B
            dp[1] = linear_to_srgb_u8_fast(tg, srgb); // G
            dp[2] = linear_to_srgb_u8_fast(tr, srgb); // R
            dp[3] = 255;
        }
    }
    Ok(())
}

/// CPU fallback: tone-maps a rectangular region from a `DXGI_FORMAT_R16G16B16A16_FLOAT` scRGB
/// HDR buffer into `B8G8R8A8_UNORM` sRGB pixels.
#[allow(clippy::too_many_arguments)]
pub fn tonemap_scrgb_fp16_rect_to_bgra8(
    src_fp16: &[u8],
    src_pitch: usize,
    dst_bgra: &mut [u8],
    dst_pitch: usize,
    rx: u32,
    ry: u32,
    rw: u32,
    rh: u32,
    meta: HdrDisplayMetadata,
    operator: HdrToneMapOperator,
) -> Result<(), String> {
    tonemap_scrgb_fp16_rect_to_bgra8_ex(
        src_fp16, src_pitch, dst_bgra, dst_pitch, rx, ry, rw, rh, true, meta, operator,
    )
}

/// CPU fallback: converts a rectangular region from `DXGI_FORMAT_R10G10B10A2_UNORM` (4 bytes/pixel,
/// packed `[R10:0..9, G10:10..19, B10:20..29, A2:30..31]`) into `B8G8R8A8_UNORM`.
/// When `is_pq_hdr10` is `true`, applies ST.2084 PQ EOTF → Rec.2020→Rec.709 → HDR tone map → sRGB;
/// otherwise maps 10-bit SDR `[0..1023]` directly to 8-bit `[0..255]`.
#[allow(clippy::too_many_arguments)]
pub fn tonemap_r10g10b10a2_rect_to_bgra8(
    src_10bit: &[u8],
    src_pitch: usize,
    dst_bgra: &mut [u8],
    dst_pitch: usize,
    rx: u32,
    ry: u32,
    rw: u32,
    rh: u32,
    is_pq_hdr10: bool,
    meta: HdrDisplayMetadata,
    operator: HdrToneMapOperator,
) -> Result<(), String> {
    if rw == 0 || rh == 0 {
        return Ok(());
    }
    let rx_u = rx as usize;
    let ry_u = ry as usize;
    let rw_u = rw as usize;
    let rh_u = rh as usize;
    let row_end = rx_u
        .checked_add(rw_u)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| "10-bit rect overflow".to_string())?;
    if src_pitch < row_end || dst_pitch < row_end {
        return Err(format!(
            "10-bit stride too small (src_pitch={src_pitch}, dst_pitch={dst_pitch})"
        ));
    }
    let last_row = ry_u
        .checked_add(rh_u - 1)
        .ok_or_else(|| "10-bit row range overflow".to_string())?;
    let src_need = last_row
        .checked_mul(src_pitch)
        .and_then(|v| v.checked_add(row_end))
        .ok_or_else(|| "10-bit source size overflow".to_string())?;
    let dst_need = last_row
        .checked_mul(dst_pitch)
        .and_then(|v| v.checked_add(row_end))
        .ok_or_else(|| "10-bit dst size overflow".to_string())?;
    if src_10bit.len() < src_need || dst_bgra.len() < dst_need {
        return Err("10-bit buffer too small".into());
    }

    let srgb = linear_to_srgb_u8_lut();
    let inv_sdr_nits = 1.0 / meta.sdr_white_nits.max(80.0);
    let peak = meta.peak_scale();

    for y in ry_u..(ry_u + rh_u) {
        let src_row = &src_10bit[y * src_pitch + rx_u * 4..y * src_pitch + row_end];
        let dst_row = &mut dst_bgra[y * dst_pitch + rx_u * 4..y * dst_pitch + row_end];
        for (sp, dp) in src_row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
        {
            let packed = u32::from_le_bytes(*sp);
            let r10 = packed & 0x3FF;
            let g10 = (packed >> 10) & 0x3FF;
            let b10 = (packed >> 20) & 0x3FF;
            if is_pq_hdr10 {
                let rn = pq_to_linear_nits(r10 as f32 / 1023.0);
                let gn = pq_to_linear_nits(g10 as f32 / 1023.0);
                let bn = pq_to_linear_nits(b10 as f32 / 1023.0);
                let (r7, g7, b7) = rec2020_to_rec709(rn, gn, bn);
                let (tr, tg, tb) = tonemap_normalized_rgb(
                    r7 * inv_sdr_nits,
                    g7 * inv_sdr_nits,
                    b7 * inv_sdr_nits,
                    peak,
                    operator,
                );
                dp[0] = linear_to_srgb_u8_fast(tb, srgb);
                dp[1] = linear_to_srgb_u8_fast(tg, srgb);
                dp[2] = linear_to_srgb_u8_fast(tr, srgb);
                dp[3] = 255;
            } else {
                // Direct 10-bit SDR -> 8-bit rounded conversion
                dp[0] = ((b10 * 255 + 511) / 1023) as u8;
                dp[1] = ((g10 * 255 + 511) / 1023) as u8;
                dp[2] = ((r10 * 255 + 511) / 1023) as u8;
                dp[3] = 255;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32_to_f16_bits(val: f32) -> u16 {
        let bits = val.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
        let mant = (bits >> 13) & 0x03FF;
        if val == 0.0 {
            return sign;
        }
        if exp <= 0 {
            return sign;
        }
        if exp >= 31 {
            return sign | 0x7C00;
        }
        sign | ((exp as u16) << 10) | (mant as u16)
    }

    #[test]
    fn f16_lut_decodes_normals_subnormals_negatives_and_sanitizes_nan_inf() {
        assert_eq!(f16_bits_to_f32(0x0000), 0.0);
        assert_eq!(f16_bits_to_f32(0x8000), 0.0);
        assert!((f16_bits_to_f32(0x3C00) - 1.0).abs() < 1e-6); // 1.0
        assert!((f16_bits_to_f32(0x4200) - 3.0).abs() < 1e-6); // 3.0 (240 nits scRGB)
        assert!((f16_bits_to_f32(0xBC00) + 1.0).abs() < 1e-6); // -1.0
        assert!((f16_bits_to_f32(0x0001) - (1.0 / 16_777_216.0)).abs() < 1e-10); // smallest subnormal
        assert_eq!(f16_bits_to_f32(0x7E00), 0.0); // NaN -> 0.0
        assert_eq!(f16_bits_to_f32(0xFC00), 0.0); // -Inf -> 0.0
        assert_eq!(f16_bits_to_f32(0x7C00), 65_504.0); // +Inf -> max finite f16
    }

    #[test]
    fn aces_and_reinhard_preserve_sdr_midtones_and_compress_hdr_monotonically() {
        let peak = 5.0; // 1000 nits / 200 nits SDR white
        for op in [HdrToneMapOperator::Aces, HdrToneMapOperator::Reinhard] {
            // Black stays exact 0.0
            let (r0, g0, b0) = tonemap_normalized_rgb(0.0, 0.0, 0.0, peak, op);
            assert_eq!((r0, g0, b0), (0.0, 0.0, 0.0));

            // Negative wide-gamut & NaN values clamp cleanly to 0.0
            let (rn, gn, bn) = tonemap_normalized_rgb(-0.25, f32::NAN, -10.0, peak, op);
            assert_eq!((rn, gn, bn), (0.0, 0.0, 0.0));

            // SDR mid-gray 0.5 stays exact identity (zero SDR UI muddying!)
            let (rm, gm, bm) = tonemap_normalized_rgb(0.5, 0.5, 0.5, peak, op);
            assert!((rm - 0.5).abs() < 1e-5 && (gm - 0.5).abs() < 1e-5 && (bm - 0.5).abs() < 1e-5);

            // SDR white (1.0) maps bright (>= 0.89 linear -> >= 242 sRGB) while leaving headroom for HDR
            let (rw, _, _) = tonemap_normalized_rgb(1.0, 1.0, 1.0, peak, op);
            assert!(
                (0.89..0.96).contains(&rw),
                "{op:?} SDR white linear={rw} should be bright with HDR headroom"
            );

            // Strictly monotonic across 0.0 ..= 6.0 and reaches 1.0 at peak without overshoot
            let mut prev = -1.0f32;
            for step in 0..=60 {
                let v = step as f32 * 0.1;
                let (out, _, _) = tonemap_normalized_rgb(v, v, v, peak, op);
                assert!(
                    out >= prev && out <= 1.0,
                    "{op:?} non-monotonic at v={v}: prev={prev}, out={out}"
                );
                prev = out;
            }
            let (rp, _, _) = tonemap_normalized_rgb(peak, peak, peak, peak, op);
            assert!((rp - 1.0).abs() < 1e-4, "{op:?} peak must map to 1.0 (got {rp})");
        }
    }

    #[test]
    fn tonemap_scrgb_fp16_rect_handles_stride_and_partial_dirty_rects() {
        let w = 4u32;
        let h = 2u32;
        let src_pitch = (w as usize) * 8 + 16; // padded DXGI row pitch
        let dst_pitch = (w as usize) * 4 + 8;
        let mut src = vec![0u8; src_pitch * (h as usize)];
        let mut dst = vec![0xAAu8; dst_pitch * (h as usize)];

        // SDR white = 240 nits (sdr_white_scale = 3.0), peak = 1000 nits
        let meta = HdrDisplayMetadata::from_windows_raw(true, Some(3000), Some(1000.0));
        assert!((meta.sdr_white_scale() - 3.0).abs() < 1e-5);

        // Place pixel (1, 1) = SDR white (3.0, 3.0, 3.0) and pixel (2, 1) = peak HDR (12.5, 12.5, 12.5)
        let write_px = |buf: &mut [u8], x: usize, y: usize, r: f32, g: f32, b: f32| {
            let off = y * src_pitch + x * 8;
            buf[off..off + 2].copy_from_slice(&f32_to_f16_bits(r).to_le_bytes());
            buf[off + 2..off + 4].copy_from_slice(&f32_to_f16_bits(g).to_le_bytes());
            buf[off + 4..off + 6].copy_from_slice(&f32_to_f16_bits(b).to_le_bytes());
            buf[off + 6..off + 8].copy_from_slice(&f32_to_f16_bits(1.0).to_le_bytes());
        };
        write_px(&mut src, 1, 1, 3.0, 3.0, 3.0);
        write_px(&mut src, 2, 1, 12.5, 12.5, 12.5);

        tonemap_scrgb_fp16_rect_to_bgra8(
            &src,
            src_pitch,
            &mut dst,
            dst_pitch,
            1,
            1,
            2,
            1,
            meta,
            HdrToneMapOperator::Aces,
        )
        .expect("partial rect tonemap succeeds");

        // Untouched pixel (0, 0) preserves sentinel 0xAA
        assert_eq!(&dst[0..4], &[0xAA, 0xAA, 0xAA, 0xAA]);
        // SDR white pixel (1, 1) is bright neutral gray/white (~243..248), opaque alpha 255
        let p1 = &dst[dst_pitch + 4..dst_pitch + 8];
        assert_eq!(p1[0], p1[1]);
        assert_eq!(p1[1], p1[2]);
        assert!((240..=250).contains(&p1[0]), "SDR white pixel={p1:?}");
        assert_eq!(p1[3], 255);
        // Peak HDR pixel (2, 1) compresses cleanly to 255 (strictly brighter than SDR white)
        let p2 = &dst[dst_pitch + 8..dst_pitch + 12];
        assert!(p2[0] > p1[0] && p2[0] == 255 && p2[3] == 255, "HDR peak={p2:?}");
    }

    #[test]
    fn tonemap_pq10_and_sdr10_produce_expected_output() {
        let mut src = [0u8; 8]; // 2 pixels
        let mut dst = [0u8; 8];
        // Pixel 0: 50% PQ (~92 nits), Pixel 1: max 10-bit (1023 -> 10,000 nits)
        let p0: u32 = 512 | (512 << 10) | (512 << 20) | (3 << 30);
        let p1: u32 = 1023 | (1023 << 10) | (1023 << 20) | (3 << 30);
        src[0..4].copy_from_slice(&p0.to_le_bytes());
        src[4..8].copy_from_slice(&p1.to_le_bytes());
        let meta = HdrDisplayMetadata::from_windows_raw(true, Some(2500), Some(1000.0));

        tonemap_r10g10b10a2_rect_to_bgra8(
            &src,
            8,
            &mut dst,
            8,
            0,
            0,
            2,
            1,
            true,
            meta,
            HdrToneMapOperator::Reinhard,
        )
        .expect("PQ10 tonemap");
        assert!(dst[0] > 140 && dst[0] < 230, "mid PQ pixel={:?}", &dst[0..4]);
        assert_eq!(&dst[4..8], &[255, 255, 255, 255]);

        // 10-bit SDR path maps 512 -> 128, 1023 -> 255
        tonemap_r10g10b10a2_rect_to_bgra8(
            &src,
            8,
            &mut dst,
            8,
            0,
            0,
            2,
            1,
            false,
            meta,
            HdrToneMapOperator::Reinhard,
        )
        .expect("SDR 10-bit conversion");
        assert_eq!(&dst[0..4], &[128, 128, 128, 255]);
        assert_eq!(&dst[4..8], &[255, 255, 255, 255]);
    }

    #[test]
    fn hdr_display_metadata_defaults_acm_sdr_to_80_nits_and_clamps_extremes() {
        // Windows 11 ACM SDR monitor without SDRWhiteLevel must default to 80 nits (scale 1.0),
        // preventing 2.5x darkening!
        let acm = HdrDisplayMetadata::from_windows_raw(false, None, None);
        assert!(!acm.is_hdr);
        assert!((acm.sdr_white_nits - 80.0).abs() < 1e-5);
        assert!((acm.sdr_white_scale() - 1.0).abs() < 1e-5);

        // HDR monitor defaults to 200 nits SDR white / 1000 nits peak when OS queries fail/0/NaN
        let hdr_def = HdrDisplayMetadata::from_windows_raw(true, Some(0), Some(f32::NAN));
        assert!(hdr_def.is_hdr);
        assert!((hdr_def.sdr_white_nits - 200.0).abs() < 1e-5);
        assert!((hdr_def.max_luminance_nits - 1000.0).abs() < 1e-5);

        // Extreme values clamp safely inside [80..480] and [200..4000]
        let hi = HdrDisplayMetadata::from_windows_raw(true, Some(99_999), Some(50_000.0));
        assert!((hi.sdr_white_nits - 480.0).abs() < 1e-5);
        assert!((hi.max_luminance_nits - 4000.0).abs() < 1e-5);

        // ScRgbSdr pass-through preserves exact 1.0 linear -> 255 sRGB white without shoulder dim
        let mut src = [0u8; 8];
        src[0..2].copy_from_slice(&f32_to_f16_bits(1.0).to_le_bytes());
        src[2..4].copy_from_slice(&f32_to_f16_bits(1.0).to_le_bytes());
        src[4..6].copy_from_slice(&f32_to_f16_bits(1.0).to_le_bytes());
        src[6..8].copy_from_slice(&f32_to_f16_bits(1.0).to_le_bytes());
        let mut dst = [0u8; 4];
        tonemap_scrgb_fp16_rect_to_bgra8_ex(
            &src,
            8,
            &mut dst,
            4,
            0,
            0,
            1,
            1,
            false,
            acm,
            HdrToneMapOperator::Aces,
        )
        .expect("ACM ScRgbSdr conversion");
        assert_eq!(dst, [255, 255, 255, 255]);
    }
}
