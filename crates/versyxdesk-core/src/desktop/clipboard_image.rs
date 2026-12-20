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
}
