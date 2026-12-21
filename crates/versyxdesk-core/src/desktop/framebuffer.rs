use crate::desktop::canvas::{RgbaCanvas, TextAlign};
use crate::desktop::protocol::{DesktopInstruction, encode_image_stream, encode_instruction_owned};
use crate::desktop::visual_diff::{PartialRegion, normalize_region};
use crate::types::{CapturedScreenshot, RgbaFrame, ScreenRegion};
use base64::{Engine as _, engine::general_purpose::{STANDARD, STANDARD_NO_PAD}};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
use image::imageops::FilterType;
use image::{ColorType, ImageBuffer, ImageEncoder, Rgba};
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;
use tokio::sync::watch;

#[derive(Debug, Clone, Copy)]
struct PendingRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[derive(Debug)]
struct LayerSurface {
    canvas: RgbaCanvas,
    pending_rects: Vec<PendingRect>,
}

const MAX_LAYERS: usize = 64;
const MAX_PENDING_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_PENDING_RECTS: usize = 4096;
const MAX_LAYER_DIM: u32 = 4096;

#[derive(Debug)]
struct PendingImageStream {
    layer: i32,
    mask: i32,
    x: i32,
    y: i32,
    chunks: Vec<Vec<u8>>,
    total_bytes: usize,
}

pub struct DesktopFramebuffer {
    pub width: u32,
    pub height: u32,
    pub has_frame: bool,
    pub frame_count: u64,
    pub last_sync_at: i64,

    layers: HashMap<i32, LayerSurface>,
    image_streams: HashMap<i32, PendingImageStream>,
    snapshot_stream_seq: i32,
    frame_seq: u64,
    dirty: bool,
    latest_frame: Arc<RgbaFrame>,
    frame_tx: watch::Sender<Arc<RgbaFrame>>,
    disposed: bool,
}

impl DesktopFramebuffer {
    pub fn new(initial_width: u32, initial_height: u32) -> Self {
        let w = initial_width.max(1);
        let h = initial_height.max(1);
        let mut layers = HashMap::new();
        let canvas = RgbaCanvas::new_filled(w, h, [0, 0, 0, 255]);
        let initial_frame = Arc::new(RgbaFrame {
            width: w,
            height: h,
            data: Arc::new(canvas.data.clone()),
            seq: 0,
        });
        layers.insert(
            0,
            LayerSurface {
                canvas,
                pending_rects: Vec::new(),
            },
        );
        let (frame_tx, _) = watch::channel(initial_frame.clone());
        Self {
            width: w,
            height: h,
            has_frame: false,
            frame_count: 0,
            last_sync_at: 0,
            layers,
            image_streams: HashMap::new(),
            snapshot_stream_seq: 7000,
            frame_seq: 0,
            dirty: true,
            latest_frame: initial_frame,
            frame_tx,
            disposed: false,
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<Arc<RgbaFrame>> {
        self.frame_tx.subscribe()
    }

    pub fn latest_rgba_frame(&self) -> Arc<RgbaFrame> {
        self.latest_frame.clone()
    }

    fn publish_layer0(&mut self) {
        if let Some(layer0) = self.layers.get(&0) {
            self.frame_seq += 1;
            let frame = Arc::new(RgbaFrame {
                width: layer0.canvas.width,
                height: layer0.canvas.height,
                data: Arc::new(layer0.canvas.data.clone()),
                seq: self.frame_seq,
            });
            self.latest_frame = frame.clone();
            self.frame_tx.send_replace(frame);
        }
    }

    fn ensure_layer(&mut self, layer_id: i32, width: Option<u32>, height: Option<u32>) {
        if self.layers.contains_key(&layer_id) {
            return;
        }
        if layer_id != 0 && self.layers.len() >= MAX_LAYERS {
            return;
        }
        let w = width.unwrap_or(self.width).clamp(1, MAX_LAYER_DIM);
        let h = height.unwrap_or(self.height).clamp(1, MAX_LAYER_DIM);
        let canvas = if layer_id == 0 {
            RgbaCanvas::new_filled(w, h, [0, 0, 0, 255])
        } else {
            RgbaCanvas::new(w, h)
        };
        self.layers.insert(
            layer_id,
            LayerSurface {
                canvas,
                pending_rects: Vec::new(),
            },
        );
    }

    fn resize_layer(&mut self, layer_id: i32, next_w: u32, next_h: u32) {
        if layer_id != 0 && !self.layers.contains_key(&layer_id) && self.layers.len() >= MAX_LAYERS {
            return;
        }
        let w = next_w.clamp(1, MAX_LAYER_DIM);
        let h = next_h.clamp(1, MAX_LAYER_DIM);
        if let Some(existing) = self.layers.get(&layer_id)
            && existing.canvas.width == w && existing.canvas.height == h {
                return;
            }
        let mut next_canvas = if layer_id == 0 {
            RgbaCanvas::new_filled(w, h, [0, 0, 0, 255])
        } else {
            RgbaCanvas::new(w, h)
        };
        if let Some(existing) = self.layers.get(&layer_id) {
            let cw = existing.canvas.width.min(w) as i32;
            let ch = existing.canvas.height.min(h) as i32;
            next_canvas.blit_from(&existing.canvas, 0, 0, cw, ch, 0, 0, true);
        }
        self.layers.insert(
            layer_id,
            LayerSurface {
                canvas: next_canvas,
                pending_rects: Vec::new(),
            },
        );
        if layer_id == 0 {
            self.width = w;
            self.height = h;
            self.dirty = true;
            self.publish_layer0();
            self.dirty = false;
        }
    }

    pub fn apply_instruction(&mut self, instr: &DesktopInstruction) {
        if self.disposed {
            return;
        }
        match instr.opcode.as_str() {
            "size" => {
                let layer = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let w = instr.args.get(1).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                let h = instr.args.get(2).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                // Allow negative offscreen buffers (e.g. -1, -2) as well as positive layers!
                if w > 0 && h > 0 {
                    self.resize_layer(layer, w, h);
                }
            }
            "img" => {
                let stream_idx = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(-1);
                let mask = instr.args.get(1).and_then(|s| s.parse::<i32>().ok()).unwrap_or(14);
                let layer = instr.args.get(2).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let x = instr.args.get(4).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let y = instr.args.get(5).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                if stream_idx >= 0 {
                    // Prevent unbounded leaked streams if server drops a stream without `end`
                    if self.image_streams.len() >= 256 {
                        self.image_streams.clear();
                    }
                    self.image_streams.insert(
                        stream_idx,
                        PendingImageStream {
                            layer,
                            mask,
                            x,
                            y,
                            chunks: Vec::new(),
                            total_bytes: 0,
                        },
                    );
                }
            }
            "blob" => {
                let stream_idx = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(-1);
                if let (Some(pending), Some(b64)) = (self.image_streams.get_mut(&stream_idx), instr.args.get(1))
                    && let Ok(decoded) = STANDARD.decode(b64).or_else(|_| STANDARD_NO_PAD.decode(b64.trim()))
                {
                    if pending.total_bytes.saturating_add(decoded.len()) <= MAX_PENDING_IMAGE_BYTES {
                        pending.total_bytes += decoded.len();
                        pending.chunks.push(decoded);
                    } else {
                        self.image_streams.remove(&stream_idx);
                    }
                }
            }
            "end" => {
                let stream_idx = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(-1);
                if let Some(pending) = self.image_streams.remove(&stream_idx)
                    && !pending.chunks.is_empty()
                {
                    let total_len: usize = pending.chunks.iter().map(|c| c.len()).sum();
                    let mut buf = Vec::with_capacity(total_len);
                    for c in pending.chunks {
                        buf.extend_from_slice(&c);
                    }
                    match image::load_from_memory(&buf) {
                        Ok(dyn_img) => {
                            let rgba = dyn_img.to_rgba8();
                            let (iw, ih) = rgba.dimensions();
                            let req_w = (pending.x.max(0) as u32).saturating_add(iw).max(1);
                            let req_h = (pending.y.max(0) as u32).saturating_add(ih).max(1);
                            if pending.layer < 0 {
                                // Offscreen negative buffers can be reused with larger images without a prior `size`
                                let need_grow = self
                                    .layers
                                    .get(&pending.layer)
                                    .map(|s| s.canvas.width < req_w || s.canvas.height < req_h)
                                    .unwrap_or(true);
                                if need_grow {
                                    self.resize_layer(pending.layer, req_w, req_h);
                                }
                            } else {
                                self.ensure_layer(pending.layer, Some(iw.max(1)), Some(ih.max(1)));
                            }
                            if let Some(surface) = self.layers.get_mut(&pending.layer) {
                                // Only clear target rect when mask == 12 (COMP_SRC)
                                surface.canvas.draw_image_over(
                                    rgba.as_raw(),
                                    iw,
                                    ih,
                                    pending.x,
                                    pending.y,
                                    pending.mask == 0x0c,
                                );
                            }
                            if pending.layer == 0 {
                                self.has_frame = true;
                                self.dirty = true;
                            }
                        }
                        Err(err) => {
                            tracing::warn!(
                                "DesktopFramebuffer failed to decode image stream {} ({} bytes, layer {}): {}",
                                stream_idx,
                                buf.len(),
                                pending.layer,
                                err
                            );
                        }
                    }
                }
            }
            "rect" => {
                let layer = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let x = instr.args.get(1).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let y = instr.args.get(2).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let w = instr.args.get(3).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let h = instr.args.get(4).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                if w > 0 && h > 0 {
                    self.ensure_layer(layer, None, None);
                    if let Some(surface) = self.layers.get_mut(&layer)
                        && surface.pending_rects.len() < MAX_PENDING_RECTS
                    {
                        surface.pending_rects.push(PendingRect { x, y, w, h });
                    }
                }
            }
            "cfill" => {
                let mask = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(14);
                let layer = instr.args.get(1).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let r = instr.args.get(2).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0).clamp(0, 255) as u8;
                let g = instr.args.get(3).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0).clamp(0, 255) as u8;
                let b = instr.args.get(4).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0).clamp(0, 255) as u8;
                let a = instr.args.get(5).and_then(|s| s.parse::<i32>().ok()).unwrap_or(255).clamp(0, 255) as u8;
                self.ensure_layer(layer, None, None);
                if let Some(surface) = self.layers.get_mut(&layer)
                    && !surface.pending_rects.is_empty()
                {
                    let rects = std::mem::take(&mut surface.pending_rects);
                    for rect in rects {
                        // Strictly clear only rect bounds on SRC (mask=12) without touching pixels outside!
                        if mask == 0x0c {
                            surface.canvas.clear_rect(rect.x, rect.y, rect.w, rect.h);
                        }
                        surface
                            .canvas
                            .fill_rect(rect.x, rect.y, rect.w, rect.h, [r, g, b, a]);
                    }
                    if layer == 0 {
                        self.has_frame = true;
                        self.dirty = true;
                    }
                }
            }
            "copy" => {
                let src_layer = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let src_x = instr.args.get(1).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let src_y = instr.args.get(2).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let src_w = instr.args.get(3).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let src_h = instr.args.get(4).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let mask = instr.args.get(5).and_then(|s| s.parse::<i32>().ok()).unwrap_or(12);
                let dst_layer = instr.args.get(6).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let dst_x = instr.args.get(7).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                let dst_y = instr.args.get(8).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);

                if src_w > 0 && src_h > 0 {
                    let clamped_w = src_w.min(MAX_LAYER_DIM as i32);
                    let clamped_h = src_h.min(MAX_LAYER_DIM as i32);
                    let clear_first = mask == 0x0c;
                    if src_layer == dst_layer {
                        if let Some(src_surface) = self.layers.get(&src_layer) {
                            let mut snapshot = RgbaCanvas::new(clamped_w as u32, clamped_h as u32);
                            snapshot.blit_from(&src_surface.canvas, src_x, src_y, clamped_w, clamped_h, 0, 0, true);
                            if let Some(dst_surface) = self.layers.get_mut(&dst_layer) {
                                dst_surface.canvas.blit_from(&snapshot, 0, 0, clamped_w, clamped_h, dst_x, dst_y, clear_first);
                            }
                        }
                    } else if self.layers.contains_key(&src_layer) {
                        self.ensure_layer(dst_layer, None, None);
                        // Borrow both distinct layers without cloning the entire source surface!
                        if let [Some(src_surface), Some(dst_surface)] =
                            self.layers.get_disjoint_mut([&src_layer, &dst_layer])
                        {
                            dst_surface.canvas.blit_from(
                                &src_surface.canvas,
                                src_x,
                                src_y,
                                clamped_w,
                                clamped_h,
                                dst_x,
                                dst_y,
                                clear_first,
                            );
                        }
                    }
                    if dst_layer == 0 {
                        self.has_frame = true;
                        self.dirty = true;
                    }
                }
            }
            "dispose" => {
                if let Some(layer) = instr.args.first().and_then(|s| s.parse::<i32>().ok())
                    && layer != 0
                {
                    self.layers.remove(&layer);
                }
            }
            "sync" => {
                self.frame_count += 1;
                self.last_sync_at = chrono::Utc::now().timestamp_millis();
                if self.dirty || self.frame_seq == 0 {
                    self.publish_layer0();
                    self.dirty = false;
                }
            }
            _ => {}
        }
    }

    /// Zero-copy frame ingestion for Direct VNC / Direct RDP engines.
    pub fn set_direct_frame(&mut self, frame: Arc<RgbaFrame>) {
        if self.disposed {
            return;
        }
        self.width = frame.width.max(1);
        self.height = frame.height.max(1);
        self.has_frame = true;
        self.frame_count += 1;
        self.frame_seq = frame.seq.max(self.frame_seq + 1);
        self.last_sync_at = chrono::Utc::now().timestamp_millis();
        self.latest_frame = frame.clone();
        self.frame_tx.send_replace(frame);
        self.dirty = false;
    }

    pub fn set_layer0_frame(&mut self, width: u32, height: u32, rgba: Vec<u8>) {
        if self.disposed {
            return;
        }
        let w = width.max(1);
        let h = height.max(1);
        let canvas = RgbaCanvas {
            width: w,
            height: h,
            data: rgba,
        };
        self.layers.insert(
            0,
            LayerSurface {
                canvas,
                pending_rects: Vec::new(),
            },
        );
        self.width = w;
        self.height = h;
        self.has_frame = true;
        self.frame_count += 1;
        self.last_sync_at = chrono::Utc::now().timestamp_millis();
        self.publish_layer0();
        self.dirty = false;
    }

    pub fn capture_png(&self) -> Result<Vec<u8>, String> {
        encode_rgba_as_png(self.latest_frame.width, self.latest_frame.height, &self.latest_frame.data)
    }

    pub fn capture_region_png(
        &self,
        region: Option<ScreenRegion>,
        with_grid: bool,
        max_width: Option<u32>,
        grid_step: Option<u32>,
    ) -> Result<CapturedScreenshot, String> {
        render_screenshot_from_rgba(
            &self.latest_frame,
            self.width,
            self.height,
            region,
            with_grid,
            max_width,
            grid_step,
        )
    }

    pub fn capture_jpeg_thumbnail(&self, max_w: u32, quality: u8) -> Result<Vec<u8>, String> {
        encode_rgba_as_jpeg_thumbnail(&self.latest_frame, max_w, quality)
    }

    pub fn emit_initial_sync_instructions(&mut self, name: Option<&str>) -> Result<Vec<String>, String> {
        let png = self.capture_png()?;
        let stream_idx = self.snapshot_stream_seq;
        self.snapshot_stream_seq += 1;
        let mut out = Vec::new();
        if let Some(n) = name {
            out.push(encode_instruction_owned("name", [n]));
        }
        out.push(encode_instruction_owned(
            "size",
            ["0".to_string(), self.width.to_string(), self.height.to_string()],
        ));
        out.extend(encode_image_stream(stream_idx, 0, "image/png", 0, 0, &png, 6048));
        out.push(encode_instruction_owned(
            "sync",
            [chrono::Utc::now().timestamp_millis().to_string()],
        ));
        Ok(out)
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
        self.image_streams.clear();
        self.layers.clear();
    }
}

pub fn encode_rgba_as_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(((width as usize) * (height as usize) / 2).max(4096));
    let encoder = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, PngFilterType::Sub);
    encoder
        .write_image(rgba, width, height, ColorType::Rgba8.into())
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(out)
}

pub fn encode_rgba_as_jpeg(
    width: u32,
    height: u32,
    rgba: &[u8],
    quality: u8,
) -> Result<Vec<u8>, String> {
    let pixel_count = (width as usize) * (height as usize);
    if rgba.len() < pixel_count * 4 {
        return Err("Invalid RGBA buffer dimensions".to_string());
    }
    let mut rgb = Vec::with_capacity(pixel_count * 3);
    for px in rgba[..pixel_count * 4].as_chunks::<4>().0 {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let mut out = Cursor::new(Vec::with_capacity((pixel_count / 4).max(4096)));
    let mut encoder = JpegEncoder::new_with_quality(&mut out, quality.clamp(10, 100));
    encoder
        .encode(&rgb, width, height, ColorType::Rgb8.into())
        .map_err(|e| format!("JPEG encode failed: {e}"))?;
    Ok(out.into_inner())
}

pub fn encode_rgba_as_jpeg_thumbnail(
    frame: &RgbaFrame,
    max_w: u32,
    quality: u8,
) -> Result<Vec<u8>, String> {
    let target_w = if frame.width > max_w { max_w.max(1) } else { frame.width.max(1) };
    let target_h = ((frame.height as f64 * target_w as f64) / frame.width.max(1) as f64)
        .round()
        .max(1.0) as u32;

    if target_w == frame.width && target_h == frame.height {
        return encode_rgba_as_jpeg(frame.width, frame.height, frame.data.as_slice(), quality);
    }

    let rgba_view = ImageBuffer::<Rgba<u8>, &[u8]>::from_raw(
        frame.width,
        frame.height,
        frame.data.as_slice(),
    )
    .ok_or_else(|| "Invalid RGBA buffer dimensions".to_string())?;
    let resized = image::imageops::resize(&rgba_view, target_w, target_h, FilterType::CatmullRom);
    encode_rgba_as_jpeg(target_w, target_h, resized.as_raw(), quality)
}

/// Encodes a two-tier DVR frame pair from a single RGBA framebuffer snapshot:
/// 1. High-resolution JPEG bounded by `(high_max_w, high_max_h)` without upscaling (stored in the
///    ephemeral owner-restricted session disk cache for crisp 720p/1080p replay exports & zoom).
/// 2. Compact thumbnail JPEG bounded by `thumb_max_w` (kept in RAM for filmstrip & WS/REST).
///
/// Uses `CatmullRom` resampling so small Windows UI fonts stay legible, and cascades the thumbnail
/// resize from the high-res intermediate when downscaling 4K/1440p sources to halve resize work.
pub fn encode_dvr_frame_pair(
    frame: &RgbaFrame,
    high_max_w: u32,
    high_max_h: u32,
    high_quality: u8,
    thumb_max_w: u32,
    thumb_quality: u8,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    if frame.width == 0 || frame.height == 0 {
        return Err("Invalid RGBA buffer dimensions".to_string());
    }
    let src_w = frame.width;
    let src_h = frame.height;
    let hi_scale = (high_max_w.max(1) as f64 / src_w as f64)
        .min(high_max_h.max(1) as f64 / src_h as f64)
        .min(1.0);
    let hi_w = ((src_w as f64 * hi_scale).round() as u32).clamp(1, high_max_w.max(1));
    let hi_h = ((src_h as f64 * hi_scale).round() as u32).clamp(1, high_max_h.max(1));

    let rgba_view = ImageBuffer::<Rgba<u8>, &[u8]>::from_raw(
        frame.width,
        frame.height,
        frame.data.as_slice(),
    )
    .ok_or_else(|| "Invalid RGBA buffer dimensions".to_string())?;

    let resized_hi = if hi_w == frame.width && hi_h == frame.height {
        None
    } else {
        Some(image::imageops::resize(
            &rgba_view,
            hi_w,
            hi_h,
            FilterType::CatmullRom,
        ))
    };

    let high_jpeg = match resized_hi.as_ref() {
        Some(buf) => encode_rgba_as_jpeg(hi_w, hi_h, buf.as_raw(), high_quality)?,
        None => encode_rgba_as_jpeg(frame.width, frame.height, frame.data.as_slice(), high_quality)?,
    };

    let th_w = if hi_w > thumb_max_w {
        thumb_max_w.max(1)
    } else {
        hi_w
    };
    let th_h = ((hi_h as f64 * th_w as f64) / hi_w as f64)
        .round()
        .max(1.0) as u32;

    let thumb_jpeg = if th_w == hi_w && th_h == hi_h {
        if thumb_quality == high_quality {
            high_jpeg.clone()
        } else {
            match resized_hi.as_ref() {
                Some(buf) => encode_rgba_as_jpeg(hi_w, hi_h, buf.as_raw(), thumb_quality)?,
                None => encode_rgba_as_jpeg(
                    frame.width,
                    frame.height,
                    frame.data.as_slice(),
                    thumb_quality,
                )?,
            }
        }
    } else {
        let thumb_buf = match resized_hi.as_ref() {
            Some(buf) => image::imageops::resize(buf, th_w, th_h, FilterType::CatmullRom),
            None => image::imageops::resize(&rgba_view, th_w, th_h, FilterType::CatmullRom),
        };
        encode_rgba_as_jpeg(th_w, th_h, thumb_buf.as_raw(), thumb_quality)?
    };

    Ok((high_jpeg, thumb_jpeg))
}

pub fn render_screenshot_from_rgba(
    frame: &RgbaFrame,
    desktop_width: u32,
    desktop_height: u32,
    region: Option<ScreenRegion>,
    with_grid: bool,
    max_width: Option<u32>,
    grid_step: Option<u32>,
) -> Result<CapturedScreenshot, String> {
    let cropped_region = match region {
        Some(r) => Some(normalize_region(
            PartialRegion {
                x: r.x as f64,
                y: r.y as f64,
                width: r.width as f64,
                height: r.height as f64,
            },
            desktop_width,
            desktop_height,
        )?),
        None => None,
    };

    let effective_region = cropped_region.unwrap_or(ScreenRegion {
        x: 0,
        y: 0,
        width: desktop_width,
        height: desktop_height,
    });

    if cropped_region.is_none()
        && !with_grid
        && max_width.map(|mw| desktop_width <= mw).unwrap_or(true)
        && frame.width == desktop_width
        && frame.height == desktop_height
    {
        let png = encode_rgba_as_png(frame.width, frame.height, &frame.data)?;
        return Ok(CapturedScreenshot {
            buffer: png,
            width: desktop_width,
            height: desktop_height,
            image_width: desktop_width,
            image_height: desktop_height,
            region: effective_region,
        });
    }

    let full_img = ImageBuffer::<Rgba<u8>, &[u8]>::from_raw(
        frame.width,
        frame.height,
        frame.data.as_slice(),
    )
    .ok_or_else(|| "Invalid framebuffer dimensions".to_string())?;
    let src_scale_x = frame.width as f64 / desktop_width.max(1) as f64;
    let src_scale_y = frame.height as f64 / desktop_height.max(1) as f64;

    let sx = ((effective_region.x as f64 * src_scale_x).round() as u32).min(frame.width.saturating_sub(1));
    let sy = ((effective_region.y as f64 * src_scale_y).round() as u32).min(frame.height.saturating_sub(1));
    let sw = ((effective_region.width as f64 * src_scale_x).round() as u32)
        .max(1)
        .min(frame.width - sx);
    let sh = ((effective_region.height as f64 * src_scale_y).round() as u32)
        .max(1)
        .min(frame.height - sy);

    let target_w = match max_width {
        Some(mw) if effective_region.width > mw => mw.max(1),
        _ => effective_region.width.max(1),
    };
    let scale = target_w as f64 / effective_region.width.max(1) as f64;
    let target_h = (effective_region.height as f64 * scale).round().max(1.0) as u32;

    let final_data = if sw == target_w && sh == target_h {
        let mut out = vec![0u8; (sw as usize) * (sh as usize) * 4];
        let src_stride = (frame.width as usize) * 4;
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
        image::imageops::resize(&*cropped, target_w, target_h, FilterType::Triangle).into_raw()
    };

    let mut canvas = RgbaCanvas {
        width: target_w,
        height: target_h,
        data: final_data,
    };

    if with_grid {
        draw_coordinate_grid(
            &mut canvas,
            effective_region,
            scale,
            target_w,
            target_h,
            cropped_region.is_some(),
            grid_step,
        );
    }

    let png = encode_rgba_as_png(canvas.width, canvas.height, &canvas.data)?;
    Ok(CapturedScreenshot {
        buffer: png,
        width: desktop_width,
        height: desktop_height,
        image_width: target_w,
        image_height: target_h,
        region: effective_region,
    })
}

fn draw_coordinate_grid(
    canvas: &mut RgbaCanvas,
    effective_region: ScreenRegion,
    scale: f64,
    target_w: u32,
    target_h: u32,
    is_cropped: bool,
    grid_step: Option<u32>,
) {
    let step = match grid_step {
        Some(s) if s >= 10 => s,
        _ if is_cropped && effective_region.width.min(effective_region.height) <= 320 => 25,
        _ if is_cropped && (effective_region.width < 900 || effective_region.height < 600) => 50,
        _ => 100,
    };
    let major_step = if step <= 50 { 100 } else { 200 };

    let first_gx = (effective_region.x + 1).div_ceil(step) * step;
    let mut last_label_x: i32 = -100;
    let mut gx = first_gx;
    while gx < effective_region.x + effective_region.width {
        let px = ((gx - effective_region.x) as f64 * scale).round() as i32;
        let col = if gx.is_multiple_of(major_step) {
            [56, 189, 248, 97]
        } else {
            [56, 189, 248, 43]
        };
        canvas.fill_rect(px, 0, 1, target_h as i32, col);

        if px >= 34 && px <= target_w as i32 - 22 && px - last_label_x >= 38 {
            let label = gx.to_string();
            let text_w = canvas.measure_text_width(&label, 1);
            let box_w = (text_w + 8).max(30);
            canvas.fill_rect(px - box_w / 2, 2, box_w, 13, [2, 6, 23, 194]);
            canvas.draw_text(&label, px, 5, 1, [125, 211, 252, 255], TextAlign::Center);
            last_label_x = px;
        }
        gx += step;
    }

    let first_gy = (effective_region.y + 1).div_ceil(step) * step;
    let mut last_label_y: i32 = -100;
    let mut gy = first_gy;
    while gy < effective_region.y + effective_region.height {
        let py = ((gy - effective_region.y) as f64 * scale).round() as i32;
        let col = if gy.is_multiple_of(major_step) {
            [56, 189, 248, 97]
        } else {
            [56, 189, 248, 43]
        };
        canvas.fill_rect(0, py, target_w as i32, 1, col);

        if py >= 18 && py <= target_h as i32 - 10 && py - last_label_y >= 18 {
            let label = gy.to_string();
            let text_w = canvas.measure_text_width(&label, 1);
            let box_w = (text_w + 8).max(30);
            canvas.fill_rect(2, py - 6, box_w, 13, [2, 6, 23, 194]);
            canvas.draw_text(&label, 5, py - 3, 1, [125, 211, 252, 255], TextAlign::Left);
            last_label_y = py;
        }
        gy += step;
    }
}

#[cfg(test)]
mod tests {
    use super::encode_dvr_frame_pair;
    use crate::types::RgbaFrame;
    use std::io::Cursor;
    use std::sync::Arc;

    fn jpeg_dims(bytes: &[u8]) -> (u32, u32) {
        image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .expect("guess jpeg")
            .into_dimensions()
            .expect("jpeg dims")
    }

    #[test]
    fn encode_dvr_frame_pair_handles_4k_portrait_small_fastpath_and_zero_dims() {
        // 1. Zero dimensions rejected cleanly
        let zero = RgbaFrame {
            width: 0,
            height: 100,
            data: Arc::new(Vec::new()),
            seq: 0,
        };
        assert!(encode_dvr_frame_pair(&zero, 1920, 1920, 84, 480, 74).is_err());

        // 2. 4K landscape cascades to 1920x1080 high-res + 480x270 thumbnail
        let uhd = RgbaFrame {
            width: 3840,
            height: 2160,
            data: Arc::new(vec![32u8; 3840 * 2160 * 4]),
            seq: 1,
        };
        let (hi_4k, th_4k) =
            encode_dvr_frame_pair(&uhd, 1920, 1920, 84, 480, 74).expect("4k pair");
        assert_eq!(jpeg_dims(&hi_4k), (1920, 1080));
        assert_eq!(jpeg_dims(&th_4k), (480, 270));

        // 3. Portrait 1080x1920 stays native 1080x1920 high-res + 480x853 thumbnail
        let portrait = RgbaFrame {
            width: 1080,
            height: 1920,
            data: Arc::new(vec![48u8; 1080 * 1920 * 4]),
            seq: 2,
        };
        let (hi_p, th_p) =
            encode_dvr_frame_pair(&portrait, 1920, 1920, 84, 480, 74).expect("portrait pair");
        assert_eq!(jpeg_dims(&hi_p), (1080, 1920));
        assert_eq!(jpeg_dims(&th_p), (480, 853));

        // 4. Small frame (<=480w) never upscales; same-quality reuses bytes directly
        let small = RgbaFrame {
            width: 320,
            height: 200,
            data: Arc::new(vec![64u8; 320 * 200 * 4]),
            seq: 3,
        };
        let (hi_s, th_s) =
            encode_dvr_frame_pair(&small, 1920, 1920, 80, 480, 80).expect("small pair");
        assert_eq!(jpeg_dims(&hi_s), (320, 200));
        assert_eq!(hi_s, th_s);
    }
}
