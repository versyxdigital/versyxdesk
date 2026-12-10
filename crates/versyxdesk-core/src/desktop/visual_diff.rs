use crate::types::{RgbaFrame, ScreenRegion};
use image::imageops::FilterType;

#[derive(Debug, Clone)]
pub struct FrameSample {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct FrameDiffOptions {
    pub pixel_delta_threshold: u8,
    pub min_changed_pixels: u64,
    pub min_change_percent: f64,
    pub ignore_caret: bool,
}

impl Default for FrameDiffOptions {
    fn default() -> Self {
        Self {
            pixel_delta_threshold: 18,
            min_changed_pixels: 80,
            min_change_percent: 0.05,
            ignore_caret: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FrameDiffMetrics {
    pub changed_pixels: u64,
    pub total_pixels: u64,
    pub changed_percent: f64,
    pub changed_bounds: Option<ScreenRegion>,
    pub ignored_as_caret: bool,
    pub significant: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PartialRegion {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub fn normalize_region(
    raw: PartialRegion,
    desktop_width: u32,
    desktop_height: u32,
) -> Result<ScreenRegion, String> {
    if ![raw.x, raw.y, raw.width, raw.height]
        .iter()
        .all(|n| n.is_finite())
    {
        return Err(
            "Invalid region: x, y, width, and height must be finite numbers.".to_string(),
        );
    }
    if raw.width <= 0.0 || raw.height <= 0.0 {
        return Err("Invalid region: width and height must be greater than 0.".to_string());
    }

    let dw = desktop_width.max(1) as i64;
    let dh = desktop_height.max(1) as i64;

    let x1 = raw.x.floor() as i64;
    let y1 = raw.y.floor() as i64;
    let x1 = x1.clamp(0, dw - 1);
    let y1 = y1.clamp(0, dh - 1);

    let x2 = (raw.x + raw.width).ceil() as i64;
    let y2 = (raw.y + raw.height).ceil() as i64;
    let x2 = x2.clamp(x1 + 1, dw);
    let y2 = y2.clamp(y1 + 1, dh);

    Ok(ScreenRegion {
        x: x1 as u32,
        y: y1 as u32,
        width: (x2 - x1) as u32,
        height: (y2 - y1) as u32,
    })
}

pub fn extract_region_sample_from_rgba(
    frame: &RgbaFrame,
    desktop_width: u32,
    desktop_height: u32,
    region: ScreenRegion,
) -> FrameSample {
    let dw = desktop_width.max(1) as f64;
    let dh = desktop_height.max(1) as f64;
    let img_w = frame.width.max(1);
    let img_h = frame.height.max(1);

    let Some(sample_bytes) = (region.width as usize)
        .checked_mul(region.height as usize)
        .and_then(|px| px.checked_mul(4))
    else {
        return FrameSample {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        };
    };

    if img_w == desktop_width && img_h == desktop_height {
        let mut rgba = vec![0u8; sample_bytes];
        let row_bytes = (region.width as usize) * 4;
        for row in 0..region.height {
            let src_y = region.y.saturating_add(row).min(img_h - 1);
            let src_start = ((src_y as usize) * (img_w as usize) + (region.x as usize)) * 4;
            let dst_start = (row as usize) * row_bytes;
            if src_start.saturating_add(row_bytes) <= frame.data.len()
                && dst_start.saturating_add(row_bytes) <= rgba.len()
            {
                rgba[dst_start..dst_start + row_bytes]
                    .copy_from_slice(&frame.data[src_start..src_start + row_bytes]);
            }
        }
        return FrameSample {
            width: region.width,
            height: region.height,
            rgba,
        };
    }

    let src_scale_x = img_w as f64 / dw;
    let src_scale_y = img_h as f64 / dh;
    let sx = ((region.x as f64 * src_scale_x).round() as u32).min(img_w - 1);
    let sy = ((region.y as f64 * src_scale_y).round() as u32).min(img_h - 1);
    let sw = ((region.width as f64 * src_scale_x).round() as u32)
        .max(1)
        .min(img_w - sx);
    let sh = ((region.height as f64 * src_scale_y).round() as u32)
        .max(1)
        .min(img_h - sy);

    let Some(full_img) = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
        img_w,
        img_h,
        frame.data.as_slice(),
    ) else {
        return FrameSample {
            width: region.width,
            height: region.height,
            rgba: vec![0u8; (region.width as usize) * (region.height as usize) * 4],
        };
    };
    let rgba = if sw == region.width && sh == region.height {
        let mut out = vec![0u8; (sw as usize) * (sh as usize) * 4];
        let src_stride = (img_w as usize) * 4;
        let row_bytes = (sw as usize) * 4;
        for row in 0..(sh as usize) {
            let src_off = ((sy as usize) + row) * src_stride + (sx as usize) * 4;
            let dst_off = row * row_bytes;
            if src_off + row_bytes <= frame.data.len() {
                out[dst_off..dst_off + row_bytes]
                    .copy_from_slice(&frame.data[src_off..src_off + row_bytes]);
            }
        }
        out
    } else {
        let cropped = image::imageops::crop_imm(&full_img, sx, sy, sw, sh);
        image::imageops::resize(&*cropped, region.width, region.height, FilterType::Triangle)
            .into_raw()
    };

    FrameSample {
        width: region.width,
        height: region.height,
        rgba,
    }
}

pub fn extract_region_sample_from_png(
    raw_png: &[u8],
    desktop_width: u32,
    desktop_height: u32,
    region: ScreenRegion,
) -> Result<FrameSample, String> {
    let img = image::load_from_memory(raw_png)
        .map_err(|e| format!("Failed to decode PNG frame: {e}"))?
        .to_rgba8();
    let (img_w, img_h) = img.dimensions();
    let frame = RgbaFrame {
        width: img_w,
        height: img_h,
        data: std::sync::Arc::new(img.into_raw()),
        seq: 0,
    };
    Ok(extract_region_sample_from_rgba(
        &frame,
        desktop_width,
        desktop_height,
        region,
    ))
}

pub fn compare_frame_samples(
    a: &FrameSample,
    b: &FrameSample,
    opts: &FrameDiffOptions,
) -> FrameDiffMetrics {
    let pixel_delta_threshold = opts.pixel_delta_threshold.max(1);
    let min_changed_pixels = opts.min_changed_pixels.max(1);
    let min_change_percent = opts.min_change_percent.clamp(0.0, 100.0);
    let ignore_caret = opts.ignore_caret;

    let width = a.width.min(b.width);
    let height = a.height.min(b.height);
    let total_pixels = (width as u64 * height as u64).max(1);

    let mut changed_pixels: u64 = 0;
    let mut min_x = width;
    let mut min_y = height;
    let mut max_x: i64 = -1;
    let mut max_y: i64 = -1;

    let row_bytes = (width as usize) * 4;
    let stride_a = (a.width as usize) * 4;
    let stride_b = (b.width as usize) * 4;

    for y in 0..height {
        let row_start_a = (y as usize) * stride_a;
        let row_start_b = (y as usize) * stride_b;
        let Some(row_a) = a.rgba.get(row_start_a..row_start_a + row_bytes) else {
            break;
        };
        let Some(row_b) = b.rgba.get(row_start_b..row_start_b + row_bytes) else {
            break;
        };
        // Fast path: identical scanlines skip per-pixel diff completely (LLVM memcmp)
        if row_a == row_b {
            continue;
        }
        for (x_idx, (pa, pb)) in row_a
            .as_chunks::<4>()
            .0
            .iter()
            .zip(row_b.as_chunks::<4>().0.iter())
            .enumerate()
        {
            let dr = pa[0].abs_diff(pb[0]);
            let dg = pa[1].abs_diff(pb[1]);
            let db = pa[2].abs_diff(pb[2]);
            let max_delta = dr.max(dg).max(db);

            if max_delta >= pixel_delta_threshold {
                let x = x_idx as u32;
                changed_pixels += 1;
                if x < min_x {
                    min_x = x;
                }
                if (x as i64) > max_x {
                    max_x = x as i64;
                }
                if y < min_y {
                    min_y = y;
                }
                if (y as i64) > max_y {
                    max_y = y as i64;
                }
            }
        }
    }

    let raw_percent = (changed_pixels as f64 / total_pixels as f64) * 100.0;
    let changed_percent = (raw_percent * 10_000.0).round() / 10_000.0;
    let changed_bounds = if changed_pixels > 0 {
        Some(ScreenRegion {
            x: min_x,
            y: min_y,
            width: (max_x - min_x as i64 + 1) as u32,
            height: (max_y - min_y as i64 + 1) as u32,
        })
    } else {
        None
    };

    let is_caret_like = ignore_caret
        && changed_bounds
            .map(|bounds| bounds.width <= 6 && bounds.height <= 40 && changed_pixels <= 180)
            .unwrap_or(false);

    let min_pixels_for_region = min_changed_pixels.max(
        ((total_pixels as f64 * min_change_percent) / 100.0).round() as u64,
    );
    let significant = !is_caret_like && changed_pixels >= min_pixels_for_region;

    FrameDiffMetrics {
        changed_pixels,
        total_pixels,
        changed_percent,
        changed_bounds,
        ignored_as_caret: is_caret_like,
        significant,
    }
}

pub fn offset_bounds_to_desktop(
    bounds: Option<ScreenRegion>,
    origin_region: ScreenRegion,
) -> Option<ScreenRegion> {
    bounds.map(|b| ScreenRegion {
        x: origin_region.x + b.x,
        y: origin_region.y + b.y,
        width: b.width,
        height: b.height,
    })
}
