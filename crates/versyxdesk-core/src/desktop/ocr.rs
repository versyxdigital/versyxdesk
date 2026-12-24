use crate::desktop::ui_tree::{OcrLine, UiRect};
use crate::types::{RgbaFrame, ScreenRegion};

#[derive(Debug, Clone)]
pub struct LocalOcrOutput {
    pub language: String,
    pub lines: Vec<OcrLine>,
}

/// Clamps an optional region to `(0..width, 0..height)` or returns the full frame bounds.
pub fn resolve_ocr_crop(
    frame_w: u32,
    frame_h: u32,
    region: Option<ScreenRegion>,
) -> Result<ScreenRegion, String> {
    if frame_w == 0 || frame_h == 0 {
        return Err("Desktop framebuffer is empty".into());
    }
    match region {
        Some(r) => {
            if r.x >= frame_w || r.y >= frame_h || r.width == 0 || r.height == 0 {
                return Err("OCR region is outside framebuffer bounds".into());
            }
            let w = r.width.min(frame_w - r.x);
            let h = r.height.min(frame_h - r.y);
            if w == 0 || h == 0 {
                return Err("OCR region is empty".into());
            }
            Ok(ScreenRegion {
                x: r.x,
                y: r.y,
                width: w,
                height: h,
            })
        }
        None => Ok(ScreenRegion {
            x: 0,
            y: 0,
            width: frame_w,
            height: frame_h,
        }),
    }
}

/// Runs local offline Windows OCR (`Windows.Media.Ocr.OcrEngine`) directly against the latest
/// in-memory `RgbaFrame` (optionally cropped to `region`) and maps every recognized line/word
/// bounding box back into full desktop coordinates.
///
/// Always execute on a blocking thread (`tokio::task::spawn_blocking`) — never on a Tokio worker
/// or GPUI UI thread.
#[cfg(target_os = "windows")]
pub fn run_local_windows_ocr(
    frame: &RgbaFrame,
    region: Option<ScreenRegion>,
    include_words: bool,
) -> Result<LocalOcrOutput, String> {
    use crate::desktop::ui_tree::{MAX_OCR_LINES, MAX_OCR_WORDS_PER_LINE, OcrWord, sanitize_ui_text};
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    let crop = resolve_ocr_crop(frame.width, frame.height, region)?;
    let expected_frame_bytes = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Framebuffer byte size overflow".to_string())?;
    if frame.data.len() < expected_frame_bytes {
        return Err("Framebuffer buffer is truncated".into());
    }

    // Pin the process-wide WinRT MTA via `CoIncrementMTAUsage` (never `CoInitializeEx` +
    // `CoUninitialize`, which can drop the MTA count to 0 and dangle `windows-core` FactoryCache).
    crate::ensure_winrt_mta()?;

    let max_dim = OcrEngine::MaxImageDimension().unwrap_or(10_000).max(1);

    // Prefer user-profile languages; fall back to the first installed recognizer language so
    // headless/service environments still work out of the box.
    let engine = match OcrEngine::TryCreateFromUserProfileLanguages() {
        Ok(e) => e,
        Err(_) => {
            let langs = OcrEngine::AvailableRecognizerLanguages()
                .map_err(|e| format!("Windows OCR unavailable: {e}"))?;
            let count = langs.Size().unwrap_or(0);
            if count == 0 {
                return Err(
                    "No Windows OCR language packs are installed on this machine.".into(),
                );
            }
            let first = langs
                .GetAt(0)
                .map_err(|e| format!("Failed reading Windows OCR language: {e}"))?;
            OcrEngine::TryCreateFromLanguage(&first)
                .map_err(|e| format!("Failed creating Windows OcrEngine: {e}"))?
        }
    };
    let language = engine
        .RecognizerLanguage()
        .and_then(|l| l.LanguageTag())
        .map(|s| s.to_string())
        .unwrap_or_else(|_| "unknown".to_string());

    // Downscale cleanly if the cropped frame exceeds `OcrEngine::MaxImageDimension`
    // (e.g. older Windows 10 builds capped at 2600px on a 4K display) and rescale rects back.
    let (dst_w, dst_h, scale_x, scale_y) = if crop.width > max_dim || crop.height > max_dim {
        let ratio = (max_dim as f64 / crop.width as f64).min(max_dim as f64 / crop.height as f64);
        let tw = ((crop.width as f64 * ratio).floor() as u32).clamp(1, max_dim);
        let th = ((crop.height as f64 * ratio).floor() as u32).clamp(1, max_dim);
        (tw, th, crop.width as f64 / tw as f64, crop.height as f64 / th as f64)
    } else {
        (crop.width, crop.height, 1.0_f64, 1.0_f64)
    };

    // Convert cropped RGBA8 -> tightly packed BGRA8 for `SoftwareBitmap` + `OcrEngine`.
    let crop_w = crop.width as usize;
    let dst_w_us = dst_w as usize;
    let dst_h_us = dst_h as usize;
    let stride = (frame.width as usize) * 4;
    let mut bgra = vec![0u8; dst_w_us * dst_h_us * 4];
    if dst_w == crop.width && dst_h == crop.height {
        for row in 0..dst_h_us {
            let src_start = ((crop.y as usize) + row) * stride + (crop.x as usize) * 4;
            let src_row = &frame.data[src_start..src_start + crop_w * 4];
            let dst_row = &mut bgra[row * dst_w_us * 4..(row + 1) * dst_w_us * 4];
            for (src_px, dst_px) in src_row
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
            {
                dst_px[0] = src_px[2]; // B
                dst_px[1] = src_px[1]; // G
                dst_px[2] = src_px[0]; // R
                dst_px[3] = 255; // Opaque A
            }
        }
    } else {
        for dy in 0..dst_h_us {
            let sy = ((dy as f64 * scale_y).floor() as usize).min((crop.height - 1) as usize);
            let src_row_off = ((crop.y as usize) + sy) * stride + (crop.x as usize) * 4;
            let dst_row = &mut bgra[dy * dst_w_us * 4..(dy + 1) * dst_w_us * 4];
            for (dx, dst_px) in dst_row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let sx = ((dx as f64 * scale_x).floor() as usize).min(crop_w - 1);
                let sp = src_row_off + sx * 4;
                dst_px[0] = frame.data[sp + 2]; // B
                dst_px[1] = frame.data[sp + 1]; // G
                dst_px[2] = frame.data[sp]; // R
                dst_px[3] = 255; // Opaque A
            }
        }
    }

    let writer = DataWriter::new().map_err(|e| format!("DataWriter::new failed: {e}"))?;
    writer
        .WriteBytes(&bgra)
        .map_err(|e| format!("DataWriter::WriteBytes failed: {e}"))?;
    let ibuf = writer
        .DetachBuffer()
        .map_err(|e| format!("DataWriter::DetachBuffer failed: {e}"))?;
    let dst_w_i32 =
        i32::try_from(dst_w).map_err(|_| format!("OCR width out of range: {dst_w}"))?;
    let dst_h_i32 =
        i32::try_from(dst_h).map_err(|_| format!("OCR height out of range: {dst_h}"))?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &ibuf,
        BitmapPixelFormat::Bgra8,
        dst_w_i32,
        dst_h_i32,
    )
    .map_err(|e| format!("SoftwareBitmap creation failed: {e}"))?;
    struct BitmapGuard(SoftwareBitmap);
    impl Drop for BitmapGuard {
        fn drop(&mut self) {
            let _ = self.0.Close();
        }
    }
    let bitmap_guard = BitmapGuard(bitmap);

    let ocr_res = engine
        .RecognizeAsync(&bitmap_guard.0)
        .map_err(|e| format!("OcrEngine::RecognizeAsync failed: {e}"))?
        .get()
        .map_err(|e| format!("OcrEngine recognition failed: {e}"))?;
    drop(bitmap_guard);

    let mut out_lines = Vec::new();
    let lines = ocr_res
        .Lines()
        .map_err(|e| format!("OcrResult::Lines failed: {e}"))?;
    let line_count = (lines.Size().unwrap_or(0) as usize).min(MAX_OCR_LINES);

    for i in 0..line_count {
        let Ok(line) = lines.GetAt(i as u32) else {
            continue;
        };
        let raw_text = line.Text().map(|s| s.to_string()).unwrap_or_default();
        let text = sanitize_ui_text(&raw_text, 512);
        if text.is_empty() {
            continue;
        }

        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_r = i32::MIN;
        let mut max_b = i32::MIN;
        let mut words_out = include_words.then(Vec::new);

        if let Ok(words) = line.Words() {
            let wc = (words.Size().unwrap_or(0) as usize).min(MAX_OCR_WORDS_PER_LINE);
            for wi in 0..wc {
                let Ok(word) = words.GetAt(wi as u32) else {
                    continue;
                };
                let Ok(r) = word.BoundingRect() else {
                    continue;
                };
                let rel_x = (r.X.max(0.0) as f64 * scale_x).floor() as i32;
                let rel_y = (r.Y.max(0.0) as f64 * scale_y).floor() as i32;
                let wx = (crop.x as i32).saturating_add(rel_x);
                let wy = (crop.y as i32).saturating_add(rel_y);
                let ww = (r.Width.max(0.0) as f64 * scale_x).ceil() as u32;
                let wh = (r.Height.max(0.0) as f64 * scale_y).ceil() as u32;
                let wr = wx.saturating_add(ww.min(i32::MAX as u32) as i32);
                let wb = wy.saturating_add(wh.min(i32::MAX as u32) as i32);
                min_x = min_x.min(wx);
                min_y = min_y.min(wy);
                max_r = max_r.max(wr);
                max_b = max_b.max(wb);

                if let Some(ref mut wvec) = words_out {
                    let wtext = word
                        .Text()
                        .map(|s| sanitize_ui_text(&s.to_string(), 128))
                        .unwrap_or_default();
                    if !wtext.is_empty() {
                        wvec.push(OcrWord {
                            text: wtext,
                            rect: UiRect::from_xywh(wx, wy, ww, wh),
                        });
                    }
                }
            }
        }

        let line_rect = if min_x <= max_r && min_y <= max_b {
            UiRect::from_ltrb(min_x, min_y, max_r, max_b)
        } else {
            UiRect::from_xywh(crop.x as i32, crop.y as i32, crop.width, crop.height)
        };

        out_lines.push(OcrLine {
            text,
            rect: line_rect,
            words: words_out,
        });
    }

    Ok(LocalOcrOutput {
        language,
        lines: out_lines,
    })
}

#[cfg(not(target_os = "windows"))]
pub fn run_local_windows_ocr(
    _frame: &RgbaFrame,
    _region: Option<ScreenRegion>,
    _include_words: bool,
) -> Result<LocalOcrOutput, String> {
    Err("Local Windows OCR fallback is only available on Windows hosts/clients.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_ocr_crop_clamps_and_rejects_out_of_bounds() {
        let full = resolve_ocr_crop(1920, 1080, None).unwrap();
        assert_eq!(full.width, 1920);
        assert_eq!(full.height, 1080);

        let clamped = resolve_ocr_crop(
            1280,
            720,
            Some(ScreenRegion {
                x: 1200,
                y: 700,
                width: 200,
                height: 200,
            }),
        )
        .unwrap();
        assert_eq!(clamped.x, 1200);
        assert_eq!(clamped.y, 700);
        assert_eq!(clamped.width, 80);
        assert_eq!(clamped.height, 20);

        assert!(resolve_ocr_crop(0, 100, None).is_err());
        assert!(
            resolve_ocr_crop(
                100,
                100,
                Some(ScreenRegion {
                    x: 100,
                    y: 0,
                    width: 10,
                    height: 10
                })
            )
            .is_err()
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn repeated_cross_thread_ocr_survives_com_mta_cycling() {
        use std::sync::Arc;
        use windows::Win32::Foundation::{S_FALSE, S_OK};
        use windows::Win32::System::Com::{
            COINIT_MULTITHREADED, CoFreeUnusedLibrariesEx, CoInitializeEx, CoUninitialize,
        };

        let frame = RgbaFrame {
            width: 160,
            height: 64,
            data: Arc::new(vec![255u8; 160 * 64 * 4]),
            seq: 1,
        };

        let check_res = |res: Result<LocalOcrOutput, String>| {
            if let Err(err) = res {
                assert!(
                    err.contains("language pack") || err.contains("unavailable"),
                    "Unexpected Windows OCR error: {err}"
                );
            }
        };

        // Call 1 on a fresh thread primes `windows-core` WinRT `FactoryCache` statics.
        let f1 = frame.clone();
        check_res(
            std::thread::spawn(move || run_local_windows_ocr(&f1, None, false))
                .join()
                .expect("OCR thread 1 panicked"),
        );

        // Simulate unrelated COM MTA callers (e.g. Media Foundation `MfRuntimeGuard`) balancing
        // `CoInitializeEx`/`CoUninitialize` and sweeping unused COM libraries. Because
        // `ensure_winrt_mta` pinned the process MTA via `CoIncrementMTAUsage`, the MTA count never
        // drops to 0 and cached WinRT factories must remain valid.
        std::thread::spawn(|| {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            unsafe { CoFreeUnusedLibrariesEx(0, None) };
            if hr == S_OK || hr == S_FALSE {
                unsafe { CoUninitialize() };
            }
        })
        .join()
        .expect("COM cycling thread panicked");

        // Call 2 across multiple concurrent fresh threads must never AV (`0xc0000005`).
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let fc = frame.clone();
                std::thread::spawn(move || run_local_windows_ocr(&fc, None, true))
            })
            .collect();
        for h in handles {
            check_res(h.join().expect("concurrent OCR thread panicked"));
        }
    }
}
