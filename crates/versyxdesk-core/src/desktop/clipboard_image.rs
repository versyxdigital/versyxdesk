use crate::desktop::native_proto::NativeClipboardImage;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ColorType, ImageEncoder, ImageFormat, ImageReader, Limits};
use sha2::{Digest, Sha256};
use std::io::{self, Cursor, Write};

/// Maximum compressed PNG bytes permitted in a single clipboard image transfer (16 MiB).
pub const MAX_NATIVE_CLIPBOARD_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum permitted clipboard image dimensions (8K UHD).
pub const MAX_CLIPBOARD_IMAGE_WIDTH: u32 = 7680;
pub const MAX_CLIPBOARD_IMAGE_HEIGHT: u32 = 4320;
/// Maximum decoded RGBA8 buffer size permitted for clipboard images (64 MiB — blocks PNG bombs).
pub const MAX_CLIPBOARD_IMAGE_RGBA_BYTES: usize = 64 * 1024 * 1024;

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Validates clipboard image dimensions and returns the exact tightly-packed RGBA8 byte length.
pub fn validate_clipboard_image_dims(width: u32, height: u32) -> Result<usize, String> {
    if width == 0
        || height == 0
        || width > MAX_CLIPBOARD_IMAGE_WIDTH
        || height > MAX_CLIPBOARD_IMAGE_HEIGHT
    {
        return Err(format!(
            "Clipboard image dimensions {width}x{height} outside 1..={MAX_CLIPBOARD_IMAGE_WIDTH} x 1..={MAX_CLIPBOARD_IMAGE_HEIGHT}"
        ));
    }
    let rgba_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Clipboard image byte size overflow".to_string())?;
    if rgba_bytes > MAX_CLIPBOARD_IMAGE_RGBA_BYTES {
        return Err(format!(
            "Clipboard image decoded size ({rgba_bytes} bytes) exceeds {} MiB limit",
            MAX_CLIPBOARD_IMAGE_RGBA_BYTES / (1024 * 1024)
        ));
    }
    Ok(rgba_bytes)
}

/// Validates PNG header signature, IHDR dimension match, and compressed/decoded caps without
/// running a full PNG decode (safe to call on the wire decode path).
pub fn validate_clipboard_png_payload(
    width: u32,
    height: u32,
    png_bytes: &[u8],
) -> Result<(), String> {
    validate_clipboard_image_dims(width, height)?;
    // Minimum valid PNG with 8-byte signature + 4-byte len + 4-byte "IHDR" + 13-byte IHDR data + 4-byte CRC = 33 bytes
    if png_bytes.len() < 33 {
        return Err("Clipboard image PNG payload is truncated".into());
    }
    if png_bytes.len() > MAX_NATIVE_CLIPBOARD_IMAGE_BYTES {
        return Err(format!(
            "Clipboard image PNG exceeds {} MiB limit ({} bytes)",
            MAX_NATIVE_CLIPBOARD_IMAGE_BYTES / (1024 * 1024),
            png_bytes.len()
        ));
    }
    if png_bytes[..8] != PNG_SIGNATURE {
        return Err("Clipboard image payload is not a valid PNG".into());
    }
    let ihdr_len = u32::from_be_bytes([png_bytes[8], png_bytes[9], png_bytes[10], png_bytes[11]]);
    if ihdr_len != 13 || &png_bytes[12..16] != b"IHDR" {
        return Err("Clipboard image PNG missing valid IHDR chunk".into());
    }
    let ihdr_w = u32::from_be_bytes([png_bytes[16], png_bytes[17], png_bytes[18], png_bytes[19]]);
    let ihdr_h = u32::from_be_bytes([png_bytes[20], png_bytes[21], png_bytes[22], png_bytes[23]]);
    if ihdr_w != width || ihdr_h != height {
        return Err(format!(
            "Clipboard image IHDR dimensions ({ihdr_w}x{ihdr_h}) do not match packet header ({width}x{height})"
        ));
    }
    Ok(())
}

struct BoundedVecWriter {
    buf: Vec<u8>,
    max_bytes: usize,
}

impl BoundedVecWriter {
    fn new(initial_cap: usize, max_bytes: usize) -> Self {
        Self {
            buf: Vec::with_capacity(initial_cap.min(max_bytes)),
            max_bytes,
        }
    }
}

impl Write for BoundedVecWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.buf.len().saturating_add(data.len()) > self.max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Clipboard PNG output exceeded size limit",
            ));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Encodes tightly-packed RGBA8 pixels into a bounded, wire-ready PNG clipboard payload.
/// Uses `CompressionType::Fast` first and falls back to `CompressionType::Default` if a dense
/// image slightly exceeds `MAX_NATIVE_CLIPBOARD_IMAGE_BYTES`, capping writer growth throughout.
pub fn encode_rgba_to_clipboard_png(
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<NativeClipboardImage, String> {
    let expected = validate_clipboard_image_dims(width, height)?;
    if rgba.len() != expected {
        return Err(format!(
            "Clipboard RGBA buffer length mismatch: got {} bytes, expected {expected}",
            rgba.len()
        ));
    }
    let init_cap = (expected / 8).clamp(4096, 512 * 1024);
    for (compression, filter) in [
        (CompressionType::Fast, FilterType::Sub),
        (CompressionType::Default, FilterType::Adaptive),
    ] {
        let mut writer = BoundedVecWriter::new(init_cap, MAX_NATIVE_CLIPBOARD_IMAGE_BYTES);
        let encoder = PngEncoder::new_with_quality(&mut writer, compression, filter);
        match encoder.write_image(rgba, width, height, ColorType::Rgba8.into()) {
            Ok(()) => {
                validate_clipboard_png_payload(width, height, &writer.buf)?;
                return Ok(NativeClipboardImage {
                    width,
                    height,
                    png_bytes: writer.buf,
                });
            }
            Err(_) if compression == CompressionType::Fast => continue,
            Err(e) => return Err(format!("Failed encoding clipboard PNG: {e}")),
        }
    }
    Err(format!(
        "Failed encoding clipboard PNG within {} MiB limit",
        MAX_NATIVE_CLIPBOARD_IMAGE_BYTES / (1024 * 1024)
    ))
}

/// Safely decodes a `NativeClipboardImage` PNG into tightly-packed RGBA8 pixels with strict
/// allocation and dimension caps to prevent decompression bombs or panics on hostile inputs.
pub fn decode_clipboard_png_to_rgba(
    img: &NativeClipboardImage,
) -> Result<(u32, u32, Vec<u8>), String> {
    validate_clipboard_png_payload(img.width, img.height, &img.png_bytes)?;
    let mut reader = ImageReader::with_format(Cursor::new(&img.png_bytes), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_CLIPBOARD_IMAGE_WIDTH);
    limits.max_image_height = Some(MAX_CLIPBOARD_IMAGE_HEIGHT);
    // Allow modest decoder scratch overhead above the 64 MiB final RGBA buffer cap.
    limits.max_alloc = Some((MAX_CLIPBOARD_IMAGE_RGBA_BYTES as u64) + 16 * 1024 * 1024);
    reader.limits(limits);

    let decoded = reader
        .decode()
        .map_err(|e| format!("Failed decoding clipboard PNG: {e}"))?;
    let rgba = decoded.into_rgba8();
    let (w, h) = rgba.dimensions();
    if w != img.width || h != img.height {
        return Err(format!(
            "Decoded clipboard PNG dimensions ({w}x{h}) do not match header ({}x{})",
            img.width, img.height
        ));
    }
    let expected = validate_clipboard_image_dims(w, h)?;
    let raw = rgba.into_raw();
    if raw.len() != expected {
        return Err("Decoded clipboard RGBA buffer length mismatch".into());
    }
    Ok((w, h, raw))
}

/// Canonical SHA-256 digest of `(width, height, rgba)` used for bidirectional echo suppression
/// across Windows DIB/PNG re-encodings.
pub fn clipboard_image_sha256(width: u32, height: u32, rgba: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"VDXP-CLIP-IMG-V1");
    hasher.update(width.to_be_bytes());
    hasher.update(height.to_be_bytes());
    hasher.update(rgba);
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Hex-encoded SHA-256 digest of raw PNG bytes (lightweight identifier for session metadata).
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Validates and decodes raw PNG bytes (e.g. from RDP `CLIPRDR` `"PNG"` format) into a
/// bounds-checked `NativeClipboardImage`, rejecting PNG bombs and corrupted streams.
pub fn decode_raw_png_to_clipboard_image(png_bytes: &[u8]) -> Result<NativeClipboardImage, String> {
    if png_bytes.len() < 33 {
        return Err("Clipboard PNG payload is truncated".into());
    }
    if png_bytes.len() > MAX_NATIVE_CLIPBOARD_IMAGE_BYTES {
        return Err(format!(
            "Clipboard PNG exceeds {} MiB limit ({} bytes)",
            MAX_NATIVE_CLIPBOARD_IMAGE_BYTES / (1024 * 1024),
            png_bytes.len()
        ));
    }
    if png_bytes[..8] != PNG_SIGNATURE {
        return Err("Clipboard image payload is not a valid PNG".into());
    }
    let ihdr_len = u32::from_be_bytes([png_bytes[8], png_bytes[9], png_bytes[10], png_bytes[11]]);
    if ihdr_len != 13 || &png_bytes[12..16] != b"IHDR" {
        return Err("Clipboard PNG missing valid IHDR chunk".into());
    }
    let width = u32::from_be_bytes([png_bytes[16], png_bytes[17], png_bytes[18], png_bytes[19]]);
    let height = u32::from_be_bytes([png_bytes[20], png_bytes[21], png_bytes[22], png_bytes[23]]);
    validate_clipboard_png_payload(width, height, png_bytes)?;
    let candidate = NativeClipboardImage {
        width,
        height,
        png_bytes: png_bytes.to_vec(),
    };
    // Perform bounded decode so PNG bombs or malformed IDAT payloads are rejected immediately.
    let _ = decode_clipboard_png_to_rgba(&candidate)?;
    Ok(candidate)
}

const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
const BITMAPINFOHEADER_SIZE: usize = 40;
const BITMAPV4HEADER_SIZE: usize = 108;
const BITMAPV5HEADER_SIZE: usize = 124;
const LCS_SRGB: u32 = 0x7352_4742; // 'sRGB'
const LCS_GM_IMAGES: u32 = 4;

fn extract_bitfield_channel(pixel: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max_val = mask >> shift;
    let raw = (pixel & mask) >> shift;
    if max_val == 255 {
        raw as u8
    } else if max_val == 0 {
        0
    } else {
        let scaled = (u64::from(raw) * 255 + u64::from(max_val) / 2) / u64::from(max_val);
        scaled.min(255) as u8
    }
}

fn read_u16_le(bytes: &[u8], off: usize) -> Result<u16, String> {
    let slice = bytes
        .get(off..off + 2)
        .ok_or_else(|| "Truncated DIB header".to_string())?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Result<u32, String> {
    let slice = bytes
        .get(off..off + 4)
        .ok_or_else(|| "Truncated DIB header".to_string())?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_i32_le(bytes: &[u8], off: usize) -> Result<i32, String> {
    Ok(read_u32_le(bytes, off)? as i32)
}

/// Decodes a Windows clipboard `CF_DIB` (`BITMAPINFOHEADER`) or `CF_DIBV5` (`BITMAPV4HEADER` /
/// `BITMAPV5HEADER`) payload into a bounds-validated PNG `NativeClipboardImage`.
///
/// Supports uncompressed `BI_RGB` (24-bit BGR and 32-bit BGRA/BGRX) and `BI_BITFIELDS` (32-bit),
/// both bottom-up (`height > 0`) and top-down (`height < 0`).
pub fn decode_dib_to_clipboard_png(dib_bytes: &[u8]) -> Result<NativeClipboardImage, String> {
    if dib_bytes.len() < BITMAPINFOHEADER_SIZE {
        return Err("Clipboard DIB payload is truncated (< 40 bytes)".into());
    }
    let header_size = read_u32_le(dib_bytes, 0)? as usize;
    if !(BITMAPINFOHEADER_SIZE..=256).contains(&header_size) || header_size > dib_bytes.len() {
        return Err(format!("Unsupported clipboard DIB header size ({header_size} bytes)"));
    }

    let raw_w = read_i32_le(dib_bytes, 4)?;
    let raw_h = read_i32_le(dib_bytes, 8)?;
    if raw_w <= 0 || raw_h == 0 {
        return Err(format!(
            "Invalid clipboard DIB dimensions ({raw_w}x{raw_h})"
        ));
    }
    let width = raw_w as u32;
    let height = raw_h.unsigned_abs();
    let top_down = raw_h < 0;
    let rgba_len = validate_clipboard_image_dims(width, height)?;

    let planes = read_u16_le(dib_bytes, 12)?;
    let bit_count = read_u16_le(dib_bytes, 14)?;
    let compression = read_u32_le(dib_bytes, 16)?;
    let clr_used = read_u32_le(dib_bytes, 32)?;

    if planes != 1 {
        return Err(format!("Unsupported clipboard DIB plane count ({planes})"));
    }
    if bit_count != 24 && bit_count != 32 {
        return Err(format!(
            "Unsupported clipboard DIB bit depth ({bit_count}-bit; expected 24 or 32)"
        ));
    }
    if clr_used > 256 {
        return Err(format!(
            "Excessive clipboard DIB color table entries ({clr_used})"
        ));
    }

    let (pixel_offset, bitfields_masks) = match compression {
        BI_RGB => {
            let palette_bytes = (clr_used as usize)
                .checked_mul(4)
                .ok_or_else(|| "DIB palette size overflow".to_string())?;
            let off = header_size
                .checked_add(palette_bytes)
                .ok_or_else(|| "DIB pixel offset overflow".to_string())?;
            (off, None)
        }
        BI_BITFIELDS => {
            if bit_count != 32 {
                return Err(format!(
                    "Unsupported BI_BITFIELDS bit depth ({bit_count}-bit; expected 32)"
                ));
            }
            let (masks_off, extra_after_header) = if header_size == BITMAPINFOHEADER_SIZE {
                (BITMAPINFOHEADER_SIZE, 12usize)
            } else if header_size >= 52 {
                (BITMAPINFOHEADER_SIZE, 0usize)
            } else {
                return Err(format!(
                    "Invalid BI_BITFIELDS header size ({header_size} bytes)"
                ));
            };
            let r_mask = read_u32_le(dib_bytes, masks_off)?;
            let g_mask = read_u32_le(dib_bytes, masks_off + 4)?;
            let b_mask = read_u32_le(dib_bytes, masks_off + 8)?;
            let a_mask = if header_size >= 56 {
                read_u32_le(dib_bytes, masks_off + 12)?
            } else {
                0
            };
            if r_mask == 0 || g_mask == 0 || b_mask == 0 {
                return Err("Clipboard DIB BI_BITFIELDS has zero RGB channel mask".into());
            }
            let palette_bytes = (clr_used as usize)
                .checked_mul(4)
                .ok_or_else(|| "DIB palette size overflow".to_string())?;
            let off = header_size
                .checked_add(extra_after_header)
                .and_then(|v| v.checked_add(palette_bytes))
                .ok_or_else(|| "DIB pixel offset overflow".to_string())?;
            (off, Some((r_mask, g_mask, b_mask, a_mask)))
        }
        other => {
            return Err(format!(
                "Unsupported clipboard DIB compression mode ({other})"
            ));
        }
    };

    let bytes_per_pixel = usize::from(bit_count / 8);
    let raw_row_bytes = (width as usize)
        .checked_mul(bytes_per_pixel)
        .ok_or_else(|| "DIB row stride overflow".to_string())?;
    let row_stride = raw_row_bytes
        .checked_add(3)
        .ok_or_else(|| "DIB row stride overflow".to_string())?
        & !3;
    let total_pixel_bytes = row_stride
        .checked_mul(height as usize)
        .ok_or_else(|| "DIB pixel buffer size overflow".to_string())?;
    // Windows USER32/GDI (`rdpclip.exe`) frequently synthesizes `CF_DIBV5` (`BI_BITFIELDS`,
    // `header_size >= 52`) with 3 duplicate RGB mask DWORDs (12 bytes) appended immediately after
    // the header before the pixel array. Detect that exact layout so scanlines are never shifted.
    let mut pixel_offset = pixel_offset;
    if let Some((r_mask, g_mask, b_mask, _)) = bitfields_masks
        && header_size >= 52
        && clr_used == 0
        && pixel_offset
            .checked_add(12)
            .and_then(|v| v.checked_add(total_pixel_bytes))
            == Some(dib_bytes.len())
        && read_u32_le(dib_bytes, pixel_offset).ok() == Some(r_mask)
        && read_u32_le(dib_bytes, pixel_offset + 4).ok() == Some(g_mask)
        && read_u32_le(dib_bytes, pixel_offset + 8).ok() == Some(b_mask)
    {
        pixel_offset += 12;
    }
    let required_end = pixel_offset
        .checked_add(total_pixel_bytes)
        .ok_or_else(|| "DIB end offset overflow".to_string())?;
    if required_end > dib_bytes.len() {
        return Err(format!(
            "Truncated clipboard DIB pixel data: need {required_end} bytes, got {}",
            dib_bytes.len()
        ));
    }

    let pixels = &dib_bytes[pixel_offset..required_end];
    let mut rgba = vec![0u8; rgba_len];
    let mut any_nonzero_alpha = false;
    let w_usize = width as usize;
    let h_usize = height as usize;

    for dst_y in 0..h_usize {
        let src_y = if top_down { dst_y } else { h_usize - 1 - dst_y };
        let src_row = &pixels[src_y * row_stride..src_y * row_stride + raw_row_bytes];
        let dst_row = &mut rgba[dst_y * w_usize * 4..(dst_y + 1) * w_usize * 4];
        match (bit_count, bitfields_masks) {
            (24, None) => {
                any_nonzero_alpha = true;
                for x in 0..w_usize {
                    let s = x * 3;
                    let d = x * 4;
                    dst_row[d] = src_row[s + 2];
                    dst_row[d + 1] = src_row[s + 1];
                    dst_row[d + 2] = src_row[s];
                    dst_row[d + 3] = 255;
                }
            }
            (32, None) => {
                for x in 0..w_usize {
                    let s = x * 4;
                    let d = x * 4;
                    let a = src_row[s + 3];
                    if a != 0 {
                        any_nonzero_alpha = true;
                    }
                    dst_row[d] = src_row[s + 2];
                    dst_row[d + 1] = src_row[s + 1];
                    dst_row[d + 2] = src_row[s];
                    dst_row[d + 3] = a;
                }
            }
            (32, Some((r_mask, g_mask, b_mask, a_mask))) => {
                for x in 0..w_usize {
                    let s = x * 4;
                    let d = x * 4;
                    let px = u32::from_le_bytes([
                        src_row[s],
                        src_row[s + 1],
                        src_row[s + 2],
                        src_row[s + 3],
                    ]);
                    dst_row[d] = extract_bitfield_channel(px, r_mask);
                    dst_row[d + 1] = extract_bitfield_channel(px, g_mask);
                    dst_row[d + 2] = extract_bitfield_channel(px, b_mask);
                    let a = if a_mask == 0 {
                        255
                    } else {
                        extract_bitfield_channel(px, a_mask)
                    };
                    if a != 0 {
                        any_nonzero_alpha = true;
                    }
                    dst_row[d + 3] = a;
                }
            }
            _ => unreachable!("bit_count validated above"),
        }
    }

    // Windows GDI / Paint / Snipping Tool commonly leave the 4th byte of 32-bit BI_RGB or
    // legacy BI_BITFIELDS bitmaps as 0x00 for fully opaque images; normalize all-zero alpha to 255.
    if !any_nonzero_alpha && (bitfields_masks.is_none() || header_size < BITMAPV4HEADER_SIZE) {
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
    }

    encode_rgba_to_clipboard_png(width, height, &rgba)
}

/// Encodes a validated PNG `NativeClipboardImage` into a Windows clipboard `CF_DIB` (`v5 == false`)
/// or `CF_DIBV5` (`v5 == true`) byte payload (32-bit bottom-up BGRA).
pub fn encode_clipboard_png_to_dib(
    img: &NativeClipboardImage,
    v5: bool,
) -> Result<Vec<u8>, String> {
    let (width, height, rgba) = decode_clipboard_png_to_rgba(img)?;
    let header_size = if v5 {
        BITMAPV5HEADER_SIZE
    } else {
        BITMAPINFOHEADER_SIZE
    };
    let pixel_bytes = rgba.len();
    let total_size = header_size
        .checked_add(pixel_bytes)
        .ok_or_else(|| "Clipboard DIB output size overflow".to_string())?;
    let mut out = vec![0u8; total_size];

    // BITMAPINFOHEADER common prefix (40 bytes)
    out[0..4].copy_from_slice(&(header_size as u32).to_le_bytes());
    out[4..8].copy_from_slice(&(width as i32).to_le_bytes());
    out[8..12].copy_from_slice(&(height as i32).to_le_bytes()); // positive => bottom-up
    out[12..14].copy_from_slice(&1u16.to_le_bytes()); // biPlanes
    out[14..16].copy_from_slice(&32u16.to_le_bytes()); // biBitCount
    let compression = if v5 { BI_BITFIELDS } else { BI_RGB };
    out[16..20].copy_from_slice(&compression.to_le_bytes());
    out[20..24].copy_from_slice(&(pixel_bytes as u32).to_le_bytes()); // biSizeImage
    // 96 DPI ≈ 3780 pixels/meter
    out[24..28].copy_from_slice(&3780i32.to_le_bytes());
    out[28..32].copy_from_slice(&3780i32.to_le_bytes());

    if v5 {
        // Explicit BGRA bitfield masks (bV5RedMask..bV5AlphaMask)
        out[40..44].copy_from_slice(&0x00FF_0000u32.to_le_bytes()); // Red
        out[44..48].copy_from_slice(&0x0000_FF00u32.to_le_bytes()); // Green
        out[48..52].copy_from_slice(&0x0000_00FFu32.to_le_bytes()); // Blue
        out[52..56].copy_from_slice(&0xFF00_0000u32.to_le_bytes()); // Alpha
        out[56..60].copy_from_slice(&LCS_SRGB.to_le_bytes()); // bV5CSType
        // bV5Endpoints (60..96) & gamma (96..108) zeroed for LCS_sRGB
        out[108..112].copy_from_slice(&LCS_GM_IMAGES.to_le_bytes()); // bV5Intent
    }

    let w_usize = width as usize;
    let h_usize = height as usize;
    let row_bytes = w_usize * 4;
    let dst_pixels = &mut out[header_size..];
    for src_y in 0..h_usize {
        let dst_y = h_usize - 1 - src_y;
        let src_row = &rgba[src_y * row_bytes..(src_y + 1) * row_bytes];
        let dst_row = &mut dst_pixels[dst_y * row_bytes..(dst_y + 1) * row_bytes];
        for x in 0..w_usize {
            let i = x * 4;
            dst_row[i] = src_row[i + 2]; // B
            dst_row[i + 1] = src_row[i + 1]; // G
            dst_row[i + 2] = src_row[i]; // R
            dst_row[i + 3] = src_row[i + 3]; // A
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_png_roundtrip_and_canonical_hash() {
        let w = 8u32;
        let h = 6u32;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&[(x * 30) as u8, (y * 40) as u8, 200, 255]);
            }
        }
        let encoded = encode_rgba_to_clipboard_png(w, h, &rgba).expect("encode ok");
        assert_eq!(encoded.width, w);
        assert_eq!(encoded.height, h);
        assert!(encoded.png_bytes.starts_with(&PNG_SIGNATURE));

        let (dw, dh, decoded) = decode_clipboard_png_to_rgba(&encoded).expect("decode ok");
        assert_eq!((dw, dh), (w, h));
        assert_eq!(decoded, rgba);
        assert_eq!(
            clipboard_image_sha256(w, h, &rgba),
            clipboard_image_sha256(dw, dh, &decoded)
        );
        assert_ne!(
            clipboard_image_sha256(w, h, &rgba),
            clipboard_image_sha256(h, w, &rgba)
        );
    }

    #[test]
    fn rejects_invalid_dims_magic_ihdr_mismatch_and_corrupt_png() {
        // Zero and oversized decoded RGBA (> 64 MiB: 5000x4000x4 = 80 MiB)
        assert!(validate_clipboard_image_dims(0, 10).is_err());
        assert!(validate_clipboard_image_dims(7681, 10).is_err());
        assert!(validate_clipboard_image_dims(5000, 4000).is_err());

        // Non-PNG bytes rejected
        let bogus = NativeClipboardImage {
            width: 4,
            height: 4,
            png_bytes: vec![0u8; 64],
        };
        assert!(decode_clipboard_png_to_rgba(&bogus).is_err());

        // Real 4x4 PNG with spoofed header dimensions rejected before decode
        let real = encode_rgba_to_clipboard_png(4, 4, &[128u8; 4 * 4 * 4]).unwrap();
        let spoofed = NativeClipboardImage {
            width: 8,
            height: 4,
            png_bytes: real.png_bytes.clone(),
        };
        assert!(decode_clipboard_png_to_rgba(&spoofed).is_err());

        // Truncated/corrupt IDAT returns Err without panicking
        let mut corrupt = real;
        corrupt.png_bytes.truncate(36);
        assert!(decode_clipboard_png_to_rgba(&corrupt).is_err());
    }

    #[test]
    fn rejects_png_decompression_bomb_via_decoder_limits() {
        // 4096x4096 RGBA8 is exactly 64 MiB (passes header check), but encoded as 16-bit RGBA16
        // it requires 128 MiB to decode (> 80 MiB image::Limits::max_alloc), while compressing to
        // a tiny solid-color PNG (~140 KiB). Decoder MUST reject it cleanly without OOM/panic.
        use flate2::Compression;
        use flate2::write::ZlibEncoder;

        fn crc32_ieee(data: &[u8]) -> u32 {
            let mut crc: u32 = 0xFFFF_FFFF;
            for &b in data {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    if crc & 1 != 0 {
                        crc = (crc >> 1) ^ 0xEDB8_8320;
                    } else {
                        crc >>= 1;
                    }
                }
            }
            !crc
        }

        fn write_png_chunk(out: &mut Vec<u8>, kind: [u8; 4], payload: &[u8]) {
            out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            out.extend_from_slice(&kind);
            out.extend_from_slice(payload);
            let mut crc_buf = Vec::with_capacity(4 + payload.len());
            crc_buf.extend_from_slice(&kind);
            crc_buf.extend_from_slice(payload);
            out.extend_from_slice(&crc32_ieee(&crc_buf).to_be_bytes());
        }

        let w = 4096u32;
        let h = 4096u32;
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.push(16); // 16-bit depth -> 8 bytes/pixel -> 128 MiB decoded
        ihdr.push(6); // RGBA color type
        ihdr.push(0); // deflate compression
        ihdr.push(0); // adaptive filtering
        ihdr.push(0); // no interlace

        // Each filtered PNG scanline is 1 filter byte (0) + w * 8 bytes of RGBA16 zeroes (~32 KiB).
        let zero_scanline = vec![0u8; 1 + (w as usize) * 8];
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::fast());
        for _ in 0..h {
            zlib.write_all(&zero_scanline).expect("write scanline");
        }
        let idat = zlib.finish().expect("finish zlib");

        let mut png_bytes = Vec::with_capacity(PNG_SIGNATURE.len() + 64 + idat.len());
        png_bytes.extend_from_slice(&PNG_SIGNATURE);
        write_png_chunk(&mut png_bytes, *b"IHDR", &ihdr);
        write_png_chunk(&mut png_bytes, *b"IDAT", &idat);
        write_png_chunk(&mut png_bytes, *b"IEND", &[]);

        assert!(png_bytes.len() < MAX_NATIVE_CLIPBOARD_IMAGE_BYTES);
        assert!(validate_clipboard_png_payload(w, h, &png_bytes).is_ok());

        let bomb = NativeClipboardImage {
            width: w,
            height: h,
            png_bytes,
        };
        let err = decode_clipboard_png_to_rgba(&bomb)
            .expect_err("16-bit 4096x4096 PNG bomb must be rejected by decoder Limits::max_alloc");
        assert!(err.contains("Failed decoding clipboard PNG"));
    }

    #[test]
    fn dib_v3_and_v5_roundtrip_top_down_bottom_up_24bit_and_alpha_normalization() {
        // 1. Round-trip 32-bit RGBA PNG -> CF_DIB (v3, 40B) and CF_DIBV5 (v5, 124B) -> PNG
        let w = 5u32;
        let h = 4u32;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&[
                    (x * 50) as u8,
                    (y * 60) as u8,
                    210,
                    if (x + y) % 2 == 0 { 255 } else { 128 },
                ]);
            }
        }
        let png = encode_rgba_to_clipboard_png(w, h, &rgba).unwrap();
        let raw_ok = decode_raw_png_to_clipboard_image(&png.png_bytes).unwrap();
        assert_eq!((raw_ok.width, raw_ok.height), (w, h));

        for v5 in [false, true] {
            let dib = encode_clipboard_png_to_dib(&png, v5).unwrap();
            assert_eq!(
                u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]) as usize,
                if v5 {
                    BITMAPV5HEADER_SIZE
                } else {
                    BITMAPINFOHEADER_SIZE
                }
            );
            let round = decode_dib_to_clipboard_png(&dib).unwrap();
            let (rw, rh, round_rgba) = decode_clipboard_png_to_rgba(&round).unwrap();
            assert_eq!((rw, rh), (w, h));
            assert_eq!(round_rgba, rgba);
        }

        // 2. 24-bit bottom-up DIB with odd width (width=3 => 9 bytes -> 12-byte 4-byte padded stride)
        let mut dib24 = vec![0u8; 40 + 12 * 2];
        dib24[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib24[4..8].copy_from_slice(&3i32.to_le_bytes());
        dib24[8..12].copy_from_slice(&2i32.to_le_bytes()); // bottom-up
        dib24[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib24[14..16].copy_from_slice(&24u16.to_le_bytes());
        dib24[16..20].copy_from_slice(&BI_RGB.to_le_bytes());
        // Bottom row (dst y=1): pixel 0 = BGR(10,20,30)
        dib24[40..43].copy_from_slice(&[10, 20, 30]);
        // Top row (dst y=0): pixel 0 = BGR(1,2,3)
        dib24[52..55].copy_from_slice(&[1, 2, 3]);
        let dec24 = decode_dib_to_clipboard_png(&dib24).unwrap();
        let (_, _, rgba24) = decode_clipboard_png_to_rgba(&dec24).unwrap();
        assert_eq!(&rgba24[0..4], &[3, 2, 1, 255]); // top row, x=0
        assert_eq!(&rgba24[12..16], &[30, 20, 10, 255]); // bottom row, x=0

        // 3. Top-down 32-bit BI_RGB with all-zero alpha bytes (GDI/Paint quirk) normalizes alpha=255
        let mut dib32_zero_a = vec![0u8; 40 + 2 * 2 * 4];
        dib32_zero_a[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib32_zero_a[4..8].copy_from_slice(&2i32.to_le_bytes());
        dib32_zero_a[8..12].copy_from_slice(&(-2i32).to_le_bytes()); // top-down
        dib32_zero_a[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib32_zero_a[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib32_zero_a[40..44].copy_from_slice(&[11, 22, 33, 0]);
        let dec32 = decode_dib_to_clipboard_png(&dib32_zero_a).unwrap();
        let (_, _, rgba32) = decode_clipboard_png_to_rgba(&dec32).unwrap();
        assert_eq!(&rgba32[0..4], &[33, 22, 11, 255]);

        // 4. 40-byte BI_BITFIELDS (masks immediately after header, no alpha mask -> opaque 255)
        let mut dib_bf = vec![0u8; 40 + 12 + 4];
        dib_bf[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib_bf[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib_bf[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib_bf[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib_bf[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib_bf[16..20].copy_from_slice(&BI_BITFIELDS.to_le_bytes());
        dib_bf[40..44].copy_from_slice(&0x0000_00FFu32.to_le_bytes()); // R in lowest byte
        dib_bf[44..48].copy_from_slice(&0x0000_FF00u32.to_le_bytes()); // G
        dib_bf[48..52].copy_from_slice(&0x00FF_0000u32.to_le_bytes()); // B
        dib_bf[52..56].copy_from_slice(&0x0033_2211u32.to_le_bytes()); // R=0x11, G=0x22, B=0x33
        let dec_bf = decode_dib_to_clipboard_png(&dib_bf).unwrap();
        let (_, _, rgba_bf) = decode_clipboard_png_to_rgba(&dec_bf).unwrap();
        assert_eq!(&rgba_bf[0..4], &[0x11, 0x22, 0x33, 255]);

        // 5. Windows USER32 synthesized CF_DIBV5 (124B BI_BITFIELDS) with 12-byte duplicate RGB masks
        let mut dib_v5_dup = vec![0u8; BITMAPV5HEADER_SIZE + 12 + 2 * 4];
        dib_v5_dup[0..4].copy_from_slice(&(BITMAPV5HEADER_SIZE as u32).to_le_bytes());
        dib_v5_dup[4..8].copy_from_slice(&2i32.to_le_bytes());
        dib_v5_dup[8..12].copy_from_slice(&(-1i32).to_le_bytes()); // top-down 2x1
        dib_v5_dup[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib_v5_dup[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib_v5_dup[16..20].copy_from_slice(&BI_BITFIELDS.to_le_bytes());
        // Header masks at offsets 40..56 (BGRA)
        dib_v5_dup[40..44].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
        dib_v5_dup[44..48].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
        dib_v5_dup[48..52].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
        dib_v5_dup[52..56].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
        // Duplicate 12-byte RGB masks appended right after 124B header
        dib_v5_dup[124..128].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
        dib_v5_dup[128..132].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
        dib_v5_dup[132..136].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
        // Actual pixel data starting at offset 136: pixel0 = red, pixel1 = green
        dib_v5_dup[136..140].copy_from_slice(&0xFFFF_0000u32.to_le_bytes());
        dib_v5_dup[140..144].copy_from_slice(&0xFF00_FF00u32.to_le_bytes());
        let dec_dup = decode_dib_to_clipboard_png(&dib_v5_dup).unwrap();
        let (dw, dh, rgba_dup) = decode_clipboard_png_to_rgba(&dec_dup).unwrap();
        assert_eq!((dw, dh), (2, 1));
        assert_eq!(&rgba_dup[0..8], &[255, 0, 0, 255, 0, 255, 0, 255]);
    }

    #[test]
    fn dib_decoder_rejects_malformed_truncated_overflow_and_unsupported_inputs() {
        assert!(decode_dib_to_clipboard_png(&[]).is_err());
        assert!(decode_dib_to_clipboard_png(&[0u8; 39]).is_err());
        assert!(decode_raw_png_to_clipboard_image(&[0u8; 64]).is_err());

        // i32::MIN height must not panic on abs()
        let mut min_h = vec![0u8; 64];
        min_h[0..4].copy_from_slice(&40u32.to_le_bytes());
        min_h[4..8].copy_from_slice(&4i32.to_le_bytes());
        min_h[8..12].copy_from_slice(&i32::MIN.to_le_bytes());
        min_h[12..14].copy_from_slice(&1u16.to_le_bytes());
        min_h[14..16].copy_from_slice(&32u16.to_le_bytes());
        assert!(decode_dib_to_clipboard_png(&min_h).is_err());

        // Oversized dimensions (> 64 MiB RGBA cap) rejected BEFORE allocation
        let mut huge = vec![0u8; 64];
        huge[0..4].copy_from_slice(&40u32.to_le_bytes());
        huge[4..8].copy_from_slice(&5000i32.to_le_bytes());
        huge[8..12].copy_from_slice(&4000i32.to_le_bytes());
        huge[12..14].copy_from_slice(&1u16.to_le_bytes());
        huge[14..16].copy_from_slice(&32u16.to_le_bytes());
        assert!(decode_dib_to_clipboard_png(&huge).is_err());

        // Truncated pixel buffer rejected cleanly
        let mut trunc = vec![0u8; 40 + 4];
        trunc[0..4].copy_from_slice(&40u32.to_le_bytes());
        trunc[4..8].copy_from_slice(&4i32.to_le_bytes());
        trunc[8..12].copy_from_slice(&4i32.to_le_bytes());
        trunc[12..14].copy_from_slice(&1u16.to_le_bytes());
        trunc[14..16].copy_from_slice(&32u16.to_le_bytes());
        assert!(decode_dib_to_clipboard_png(&trunc).is_err());

        // Unsupported 16-bit depth & unsupported RLE compression rejected
        let mut bpp16 = vec![0u8; 40 + 64];
        bpp16[0..4].copy_from_slice(&40u32.to_le_bytes());
        bpp16[4..8].copy_from_slice(&2i32.to_le_bytes());
        bpp16[8..12].copy_from_slice(&2i32.to_le_bytes());
        bpp16[12..14].copy_from_slice(&1u16.to_le_bytes());
        bpp16[14..16].copy_from_slice(&16u16.to_le_bytes());
        assert!(decode_dib_to_clipboard_png(&bpp16).is_err());

        let mut rle = bpp16;
        rle[14..16].copy_from_slice(&32u16.to_le_bytes());
        rle[16..20].copy_from_slice(&1u32.to_le_bytes()); // BI_RLE8
        assert!(decode_dib_to_clipboard_png(&rle).is_err());
    }
}
