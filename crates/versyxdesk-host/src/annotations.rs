//! Zero-driver Windows Click-Through On-Screen Annotation & Laser Pointer Overlay.
//!
//! Renders remote attended-support laser dots and freehand callout strokes directly over the
//! local host's monitors so a technician can visually guide the person sitting at the PC without
//! stealing focus or blocking physical mouse clicks:
//! - **Click-through & non-activating:** Uses `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST |
//!   WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` + `UpdateLayeredWindow` (`ULW_ALPHA`) per monitor.
//! - **Best-effort `WDA_EXCLUDEFROMCAPTURE`:** Attempts to exclude overlay windows from DXGI
//!   capture and verifies via `GetWindowDisplayAffinity`, reporting `captured_in_video` honestly
//!   in `0x47 AnnotationStatus` so the client draws a 0 ms local vector overlay only when excluded.
//! - **0.0% idle CPU & zero idle HWNDs:** The Win32 message-pump thread and layered windows are
//!   spawned lazily on the first active laser/stroke event and torn down completely once all
//!   annotations fade, are cleared, or the session disconnects / switches to the Secure Desktop.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use versyxdesk_core::desktop::native_proto::{
    AnnotationEventPayload, AnnotationPoint, AnnotationStatusPayload, DEFAULT_ANNOTATION_COLOR_RGB,
};

/// Maximum concurrent strokes retained in memory on the host overlay.
pub const MAX_ANNOTATION_STROKES: usize = 64;
/// Maximum vertices retained per individual stroke.
pub const MAX_POINTS_PER_STROKE: usize = 512;
/// How long the laser stays at full opacity after the last movement before fading out.
pub const LASER_HOLD_MS: u64 = 350;
/// Duration of the laser's smooth fade-out tail after `LASER_HOLD_MS`.
pub const LASER_FADE_MS: u64 = 850;
/// How long a completed stroke stays at full opacity before gently fading out.
pub const STROKE_HOLD_MS: u64 = 10_000;
/// Duration of a stroke's fade-out tail after `STROKE_HOLD_MS`.
pub const STROKE_FADE_MS: u64 = 2_000;
/// Maximum age for an unfinished stroke if the client stalls without sending `finished: true`.
pub const UNFINISHED_STROKE_TTL_MS: u64 = 15_000;

#[derive(Debug, Clone)]
pub struct ActiveLaser {
    pub monitor_index: u32,
    pub x: i32,
    pub y: i32,
    pub color_rgb: u32,
    pub updated_at: Instant,
}

impl ActiveLaser {
    /// Returns `[0.0, 1.0]` opacity for this laser dot at `now` (`0.0` once expired).
    pub fn opacity_at(&self, now: Instant) -> f32 {
        let elapsed_ms = now.saturating_duration_since(self.updated_at).as_millis() as u64;
        if elapsed_ms <= LASER_HOLD_MS {
            1.0
        } else if elapsed_ms < LASER_HOLD_MS + LASER_FADE_MS {
            let t = (elapsed_ms - LASER_HOLD_MS) as f32 / (LASER_FADE_MS as f32);
            (1.0 - t).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone)]
pub struct ActiveStroke {
    pub stroke_id: u64,
    pub monitor_index: u32,
    pub color_rgb: u32,
    pub thickness_px: u8,
    pub points: Vec<AnnotationPoint>,
    pub updated_at: Instant,
    pub finished: bool,
}

impl ActiveStroke {
    /// Returns `[0.0, 1.0]` opacity for this stroke at `now` (`0.0` once expired).
    pub fn opacity_at(&self, now: Instant) -> f32 {
        let elapsed_ms = now.saturating_duration_since(self.updated_at).as_millis() as u64;
        let hold_ms = if self.finished {
            STROKE_HOLD_MS
        } else {
            UNFINISHED_STROKE_TTL_MS
        };
        if elapsed_ms <= hold_ms {
            1.0
        } else if elapsed_ms < hold_ms + STROKE_FADE_MS {
            let t = (elapsed_ms - hold_ms) as f32 / (STROKE_FADE_MS as f32);
            (1.0 - t).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// Pure-Rust annotation scene graph with bounded memory and smooth time-based decay.
#[derive(Debug, Default)]
pub struct AnnotationState {
    pub laser: Option<ActiveLaser>,
    pub strokes: VecDeque<ActiveStroke>,
}

impl AnnotationState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one sanitized `AnnotationEventPayload`. Returns `true` if visual state changed.
    pub fn apply_event(&mut self, ev: AnnotationEventPayload, now: Instant) -> bool {
        let clean = ev.sanitized();
        match clean {
            AnnotationEventPayload::LaserMove {
                monitor_index,
                x,
                y,
                color_rgb,
            } => {
                self.laser = Some(ActiveLaser {
                    monitor_index,
                    x,
                    y,
                    color_rgb: if color_rgb == 0 {
                        DEFAULT_ANNOTATION_COLOR_RGB
                    } else {
                        color_rgb
                    },
                    updated_at: now,
                });
                true
            }
            AnnotationEventPayload::LaserOff => self.laser.take().is_some(),
            AnnotationEventPayload::StrokeSegment {
                stroke_id,
                monitor_index,
                color_rgb,
                thickness_px,
                points,
                finished,
            } => {
                if let Some(existing) = self
                    .strokes
                    .iter_mut()
                    .find(|s| s.stroke_id == stroke_id && s.monitor_index == monitor_index)
                {
                    let room = MAX_POINTS_PER_STROKE.saturating_sub(existing.points.len());
                    for pt in points.into_iter().take(room) {
                        if existing.points.last().copied() != Some(pt) {
                            existing.points.push(pt);
                        }
                    }
                    existing.updated_at = now;
                    existing.finished |= finished;
                    return true;
                }
                if points.is_empty() {
                    return false;
                }
                while self.strokes.len() >= MAX_ANNOTATION_STROKES {
                    self.strokes.pop_front();
                }
                let mut deduped = Vec::with_capacity(points.len().min(MAX_POINTS_PER_STROKE));
                for pt in points.into_iter().take(MAX_POINTS_PER_STROKE) {
                    if deduped.last().copied() != Some(pt) {
                        deduped.push(pt);
                    }
                }
                self.strokes.push_back(ActiveStroke {
                    stroke_id,
                    monitor_index,
                    color_rgb,
                    thickness_px: thickness_px.clamp(2, 12),
                    points: deduped,
                    updated_at: now,
                    finished,
                });
                true
            }
            AnnotationEventPayload::ClearAll => {
                let had_any = self.laser.is_some() || !self.strokes.is_empty();
                self.laser = None;
                self.strokes.clear();
                had_any
            }
        }
    }

    /// Removes fully faded laser and stroke items. Returns `true` if anything was pruned.
    pub fn prune_expired(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if let Some(ref l) = self.laser
            && l.opacity_at(now) <= 0.001
        {
            self.laser = None;
            changed = true;
        }
        let before = self.strokes.len();
        self.strokes.retain(|s| s.opacity_at(now) > 0.001);
        if self.strokes.len() != before {
            changed = true;
        }
        changed
    }

    pub fn is_empty_at(&self, now: Instant) -> bool {
        let laser_live = self
            .laser
            .as_ref()
            .is_some_and(|l| l.opacity_at(now) > 0.001);
        let strokes_live = self.strokes.iter().any(|s| s.opacity_at(now) > 0.001);
        !laser_live && !strokes_live
    }

    pub fn clear(&mut self) -> bool {
        let had = self.laser.is_some() || !self.strokes.is_empty();
        self.laser = None;
        self.strokes.clear();
        had
    }
}

/// Blends a straight-alpha RGBA pixel `(sr, sg, sb, sa)` over a premultiplied BGRA8888 pixel
/// in-place (`dst = src_premul + dst * (1 - sa)`).
#[inline]
fn blend_premul_bgra(dst: &mut [u8], sr: f32, sg: f32, sb: f32, sa: f32) {
    if sa <= 0.001 {
        return;
    }
    let sa = sa.clamp(0.0, 1.0);
    let inv = 1.0 - sa;
    let db = dst[0] as f32;
    let dg = dst[1] as f32;
    let dr = dst[2] as f32;
    let da = dst[3] as f32;

    let ob = (sb * sa + db * inv).clamp(0.0, 255.0);
    let og = (sg * sa + dg * inv).clamp(0.0, 255.0);
    let or = (sr * sa + dr * inv).clamp(0.0, 255.0);
    let oa = (sa * 255.0 + da * inv).clamp(0.0, 255.0);

    dst[0] = ob.round() as u8;
    dst[1] = og.round() as u8;
    dst[2] = or.round() as u8;
    dst[3] = oa.round() as u8;
}

#[inline]
fn rgb_u32_to_f32(rgb: u32) -> (f32, f32, f32) {
    let r = ((rgb >> 16) & 0xFF) as f32;
    let g = ((rgb >> 8) & 0xFF) as f32;
    let b = (rgb & 0xFF) as f32;
    (r, g, b)
}

/// Rasterizes one anti-aliased rounded line segment (with a subtle dark contrast halo for
/// legibility on bright white windows) into a premultiplied BGRA8888 buffer.
#[allow(clippy::too_many_arguments)]
fn draw_aa_capsule(
    buf: &mut [u8],
    width: usize,
    height: usize,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    radius: f32,
    rgb: u32,
    opacity: f32,
) {
    if width == 0 || height == 0 || opacity <= 0.001 {
        return;
    }
    let halo_r = radius + 1.5;
    let pad = halo_r + 1.5;
    let min_x = (x0.min(x1) - pad).floor().max(0.0) as usize;
    let max_x = ((x0.max(x1) + pad).ceil() as usize).min(width.saturating_sub(1));
    let min_y = (y0.min(y1) - pad).floor().max(0.0) as usize;
    let max_y = ((y0.max(y1) + pad).ceil() as usize).min(height.saturating_sub(1));
    if min_x > max_x || min_y > max_y {
        return;
    }

    let (cr, cg, cb) = rgb_u32_to_f32(rgb);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx * dx + dy * dy;

    for py in min_y..=max_y {
        let fy = py as f32 + 0.5;
        let row_off = py * width * 4;
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            let t = if len_sq > 1e-4 {
                (((fx - x0) * dx + (fy - y0) * dy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cx = x0 + dx * t;
            let cy = y0 + dy * t;
            let dist = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            if dist > halo_r + 1.0 {
                continue;
            }
            let off = row_off + px * 4;
            // Subtle dark contrast halo underneath the stroke
            if dist <= halo_r + 0.8 {
                let halo_cov = ((halo_r + 0.8 - dist) / 1.4).clamp(0.0, 1.0);
                if halo_cov > 0.001 {
                    blend_premul_bgra(&mut buf[off..off + 4], 12.0, 12.0, 14.0, halo_cov * 0.45 * opacity);
                }
            }
            // Crisp colored stroke core
            if dist <= radius + 0.75 {
                let core_cov = ((radius + 0.75 - dist) / 1.25).clamp(0.0, 1.0);
                if core_cov > 0.001 {
                    blend_premul_bgra(&mut buf[off..off + 4], cr, cg, cb, core_cov * 0.94 * opacity);
                }
            }
        }
    }
}

/// Rasterizes a glowing multi-ring laser pointer dot into a premultiplied BGRA8888 buffer.
fn draw_laser_dot(
    buf: &mut [u8],
    width: usize,
    height: usize,
    lx: f32,
    ly: f32,
    rgb: u32,
    opacity: f32,
) {
    if width == 0 || height == 0 || opacity <= 0.001 {
        return;
    }
    let outer_r = 18.0_f32;
    let ring_r = 7.5_f32;
    let core_r = 3.5_f32;
    let min_x = (lx - outer_r - 1.0).floor().max(0.0) as usize;
    let max_x = ((lx + outer_r + 1.0).ceil() as usize).min(width.saturating_sub(1));
    let min_y = (ly - outer_r - 1.0).floor().max(0.0) as usize;
    let max_y = ((ly + outer_r + 1.0).ceil() as usize).min(height.saturating_sub(1));
    if min_x > max_x || min_y > max_y {
        return;
    }

    let (cr, cg, cb) = rgb_u32_to_f32(rgb);

    for py in min_y..=max_y {
        let fy = py as f32 + 0.5;
        let row_off = py * width * 4;
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            let dist = ((fx - lx).powi(2) + (fy - ly).powi(2)).sqrt();
            if dist > outer_r {
                continue;
            }
            let off = row_off + px * 4;
            // Soft radial glow aura
            let glow = (1.0 - dist / outer_r).clamp(0.0, 1.0).powi(2);
            if glow > 0.001 {
                blend_premul_bgra(&mut buf[off..off + 4], cr, cg, cb, glow * 0.52 * opacity);
            }
            // Saturated inner ring
            if dist <= ring_r + 0.8 {
                let ring_cov = ((ring_r + 0.8 - dist) / 1.4).clamp(0.0, 1.0);
                blend_premul_bgra(&mut buf[off..off + 4], cr, cg, cb, ring_cov * 0.92 * opacity);
            }
            // Crisp white hot-spot core
            if dist <= core_r + 0.6 {
                let core_cov = ((core_r + 0.6 - dist) / 1.2).clamp(0.0, 1.0);
                blend_premul_bgra(
                    &mut buf[off..off + 4],
                    255.0,
                    255.0,
                    255.0,
                    core_cov * 0.95 * opacity,
                );
            }
        }
    }
}

/// Clears `bgra_out` (`width * height * 4` bytes) and rasterizes all active annotations targeting
/// `monitor_index` into premultiplied BGRA8888 pixels. Returns `true` if at least one active
/// stroke or laser item was drawn for this monitor.
pub fn rasterize_monitor_overlay(
    state: &AnnotationState,
    monitor_index: u32,
    width: usize,
    height: usize,
    now: Instant,
    bgra_out: &mut [u8],
) -> bool {
    let expected = width.saturating_mul(height).saturating_mul(4);
    if width == 0 || height == 0 || bgra_out.len() < expected {
        return false;
    }
    bgra_out[..expected].fill(0);
    let mut drew_any = false;

    for stroke in &state.strokes {
        if stroke.monitor_index != monitor_index || stroke.points.is_empty() {
            continue;
        }
        let op = stroke.opacity_at(now);
        if op <= 0.001 {
            continue;
        }
        let radius = (f32::from(stroke.thickness_px) * 0.5).max(1.5);
        if stroke.points.len() == 1 {
            let p = stroke.points[0];
            draw_aa_capsule(
                bgra_out,
                width,
                height,
                p.x as f32,
                p.y as f32,
                p.x as f32,
                p.y as f32,
                radius,
                stroke.color_rgb,
                op,
            );
        } else {
            for pair in stroke.points.windows(2) {
                draw_aa_capsule(
                    bgra_out,
                    width,
                    height,
                    pair[0].x as f32,
                    pair[0].y as f32,
                    pair[1].x as f32,
                    pair[1].y as f32,
                    radius,
                    stroke.color_rgb,
                    op,
                );
            }
        }
        drew_any = true;
    }

    if let Some(ref laser) = state.laser
        && laser.monitor_index == monitor_index
    {
        let op = laser.opacity_at(now);
        if op > 0.001 {
            draw_laser_dot(
                bgra_out,
                width,
                height,
                laser.x as f32,
                laser.y as f32,
                laser.color_rgb,
                op,
            );
            drew_any = true;
        }
    }

    drew_any
}

// ==================== Host Annotation Overlay Manager ====================

pub type AnnotationStatusCallback = Arc<dyn Fn(bool, bool, Option<String>) + Send + Sync>;

struct ManagerInner {
    active: bool,
    captured_in_video: bool,
    shutting_down: bool,
    generation: u64,
    scene: Arc<Mutex<AnnotationState>>,
    #[cfg(target_os = "windows")]
    thread: Option<Arc<win_overlay::RunningAnnotationOverlay>>,
    #[cfg(target_os = "windows")]
    draining_threads: Vec<Arc<win_overlay::RunningAnnotationOverlay>>,
}

/// Manages the lifecycle of the click-through on-screen annotation overlay with `0.0%` idle CPU
/// and strict non-blocking updates for Tokio & GPUI callers.
pub struct HostAnnotationManager {
    inner: Mutex<ManagerInner>,
    on_change: Mutex<Option<AnnotationStatusCallback>>,
}

impl Default for HostAnnotationManager {
    fn default() -> Self {
        Self::new()
    }
}

impl HostAnnotationManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(ManagerInner {
                active: false,
                captured_in_video: false,
                shutting_down: false,
                generation: 0,
                scene: Arc::new(Mutex::new(AnnotationState::new())),
                #[cfg(target_os = "windows")]
                thread: None,
                #[cfg(target_os = "windows")]
                draining_threads: Vec::new(),
            }),
            on_change: Mutex::new(None),
        }
    }

    pub fn set_status_callback(&self, cb: AnnotationStatusCallback) {
        if let Ok(mut g) = self.on_change.lock() {
            *g = Some(cb);
        }
    }

    fn emit_change(&self, active: bool, captured_in_video: bool, msg: Option<String>) {
        let cb = self.on_change.lock().ok().and_then(|g| g.clone());
        if let Some(f) = cb {
            f(active, captured_in_video, msg);
        }
    }

    pub fn is_active(&self) -> bool {
        self.inner
            .lock()
            .map(|g| g.active)
            .unwrap_or(false)
    }

    pub fn snapshot(&self, allowed: bool) -> AnnotationStatusPayload {
        let (active, captured_in_video) = self
            .inner
            .lock()
            .map(|g| (g.active, g.captured_in_video))
            .unwrap_or((false, false));
        AnnotationStatusPayload {
            allowed,
            active,
            captured_in_video,
            message: None,
            error: None,
        }
    }

    /// Applies an incoming `AnnotationEventPayload` without blocking the Tokio event loop.
    pub fn apply_event(self: &Arc<Self>, ev: AnnotationEventPayload) {
        let now = Instant::now();
        let is_clear = matches!(ev, AnnotationEventPayload::ClearAll);

        if is_clear {
            self.clear(None);
            return;
        }

        #[cfg(target_os = "windows")]
        {
            let notify_thread = {
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if g.shutting_down {
                    return;
                }
                g.draining_threads.retain(|t| t.is_alive());
                let changed = {
                    let mut scene = g.scene.lock().unwrap_or_else(|e| e.into_inner());
                    scene.apply_event(ev, now)
                };
                if !changed {
                    return;
                }
                let empty = g
                    .scene
                    .lock()
                    .map(|s| s.is_empty_at(now))
                    .unwrap_or(true);
                if empty {
                    // Only LaserOff arrived when no strokes exist: wake any running thread to exit.
                    g.thread.clone()
                } else {
                    let alive = g.thread.as_ref().is_some_and(|t| t.is_alive());
                    if alive {
                        g.thread.clone()
                    } else {
                        if let Some(old) = g.thread.take() {
                            g.draining_threads.push(old);
                        }
                        g.active = true;
                        g.generation = g.generation.wrapping_add(1);
                        let generation = g.generation;
                        let weak_mgr = Arc::downgrade(self);
                        // Spawn non-blocking under `self.inner` lock (OS thread spawn only —
                        // Win32 desktop attachment & queue creation run on the new thread,
                        // synchronized via `SeqCst` stop/tid handshake with zero Tokio blocking
                        // and zero `clear()` / `shutdown_sync()` overlap races).
                        match win_overlay::RunningAnnotationOverlay::spawn_nonblocking(
                            g.scene.clone(),
                            weak_mgr,
                            generation,
                        ) {
                            Ok(running) => {
                                let running = Arc::new(running);
                                g.thread = Some(running);
                                None
                            }
                            Err(err) => {
                                tracing::warn!(
                                    "Failed spawning host annotation overlay thread: {err}"
                                );
                                g.active = false;
                                g.captured_in_video = false;
                                None
                            }
                        }
                    }
                }
            };

            if let Some(t) = notify_thread {
                t.post_redraw();
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let mut scene = g.scene.lock().unwrap_or_else(|e| e.into_inner());
            scene.apply_event(ev, now);
            let now_active = !scene.is_empty_at(now);
            let prev = g.active;
            g.active = now_active;
            drop(scene);
            drop(g);
            if prev != now_active {
                self.emit_change(now_active, false, None);
            }
        }
    }

    /// Clears all active laser dots and strokes and tears down the overlay thread cleanly
    /// (non-blocking signal; thread destroys all HWNDs and exits cleanly on its own).
    /// Returns `true` if annotations were active prior to clearing.
    pub fn clear(&self, notice: Option<String>) -> bool {
        let (was_active, prev_thread) = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Ok(mut scene) = g.scene.lock() {
                scene.clear();
            }
            let was = g.active;
            g.active = false;
            g.captured_in_video = false;
            g.generation = g.generation.wrapping_add(1);
            #[cfg(target_os = "windows")]
            let t = {
                g.draining_threads.retain(|dt| dt.is_alive());
                let taken = g.thread.take();
                if let Some(ref tk) = taken {
                    g.draining_threads.push(tk.clone());
                }
                taken
            };
            #[cfg(not(target_os = "windows"))]
            let t: Option<()> = None;
            (was, t)
        };
        #[cfg(target_os = "windows")]
        if let Some(t) = prev_thread {
            t.signal_stop_nonblocking();
        }
        #[cfg(not(target_os = "windows"))]
        let _ = prev_thread;

        if was_active {
            self.emit_change(false, false, notice);
        }
        was_active
    }

    /// Synchronous shutdown teardown (used on host exit / Drop). Joins both any active overlay
    /// thread and any previously cleared threads still draining so zero OS threads outlive exit.
    pub fn shutdown_sync(&self) {
        #[cfg(target_os = "windows")]
        {
            let threads = {
                let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.shutting_down = true;
                if let Ok(mut scene) = g.scene.lock() {
                    scene.clear();
                }
                g.active = false;
                g.captured_in_video = false;
                g.generation = g.generation.wrapping_add(1);
                let mut all = std::mem::take(&mut g.draining_threads);
                if let Some(t) = g.thread.take() {
                    all.push(t);
                }
                all
            };
            for t in threads {
                t.stop_and_join();
            }
        }
    }

    /// Notifies an active overlay thread to rebuild monitor windows after a display change.
    pub fn sync_geometry(&self) {
        #[cfg(target_os = "windows")]
        {
            let t = self
                .inner
                .lock()
                .ok()
                .and_then(|g| g.thread.clone());
            if let Some(t) = t {
                t.post_sync_geometry();
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn notify_overlay_ready(&self, generation: u64, captured_in_video: bool) {
        let emit = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !g.active || g.shutting_down || g.generation != generation {
                false
            } else {
                g.captured_in_video = captured_in_video;
                true
            }
        };
        if emit {
            self.emit_change(true, captured_in_video, None);
        }
    }

    #[cfg(target_os = "windows")]
    fn notify_overlay_exited(self: &Arc<Self>, generation: u64, reason: Option<String>) {
        let was_active = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.generation != generation {
                false
            } else {
                g.draining_threads.retain(|t| t.is_alive());
                // Natural fade-out race guard: if a fresh LaserMove / StrokeSegment landed after
                // the exiting thread left its `GetMessageW` loop and before it dropped its HWNDs,
                // keep `active = true` and spawn a fresh overlay thread immediately instead of
                // stranding the new scene state unrendered.
                let has_pending_scene = reason.is_none()
                    && !g.shutting_down
                    && !g
                        .scene
                        .lock()
                        .map(|s| s.is_empty_at(Instant::now()))
                        .unwrap_or(true);
                if has_pending_scene {
                    if let Some(old) = g.thread.take() {
                        g.draining_threads.push(old);
                    }
                    g.active = true;
                    g.generation = g.generation.wrapping_add(1);
                    let next_gen = g.generation;
                    let weak_mgr = Arc::downgrade(self);
                    match win_overlay::RunningAnnotationOverlay::spawn_nonblocking(
                        g.scene.clone(),
                        weak_mgr,
                        next_gen,
                    ) {
                        Ok(running) => {
                            g.thread = Some(Arc::new(running));
                            return;
                        }
                        Err(err) => {
                            tracing::warn!(
                                "Failed respawning host annotation overlay thread: {err}"
                            );
                            let was = g.active;
                            g.active = false;
                            g.captured_in_video = false;
                            was
                        }
                    }
                } else {
                    let was = g.active;
                    g.active = false;
                    g.captured_in_video = false;
                    g.thread = None;
                    was
                }
            }
        };
        if was_active {
            self.emit_change(false, false, reason);
        }
    }
}

impl Drop for HostAnnotationManager {
    fn drop(&mut self) {
        self.shutdown_sync();
    }
}

// ==================== Win32 Click-Through Layered Overlay Thread ====================

#[cfg(target_os = "windows")]
mod win_overlay {
    use super::{AnnotationState, HostAnnotationManager, rasterize_monitor_overlay};
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex, Weak};
    use std::thread::JoinHandle;
    use std::time::Instant;
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
        EnumDisplayMonitors, GetDC, GetMonitorInfoW, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITORINFO,
        ReleaseDC, SelectObject,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetWindowDisplayAffinity, HWND_TOPMOST, KillTimer, MSG, PM_NOREMOVE, PeekMessageW,
        PostQuitMessage, PostThreadMessageW, RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SetTimer, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
        TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WM_APP,
        WM_DISPLAYCHANGE, WM_QUIT, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };
    use windows::core::{BOOL, PCWSTR, w};

    const OVERLAY_CLASS_NAME: PCWSTR = w!("VersyxDeskAnnotationOverlayClass");
    const TIMER_RENDER_ID: usize = 1;
    const RENDER_INTERVAL_MS: u32 = 16; // ~60 Hz only while annotations are non-empty
    const WM_ANNOT_REDRAW: u32 = WM_APP + 201;
    const WM_ANNOT_SYNC_GEOMETRY: u32 = WM_APP + 202;

    thread_local! {
        static GEOMETRY_SYNC_PENDING: Cell<bool> = const { Cell::new(false) };
    }

    pub struct RunningAnnotationOverlay {
        thread_id: Arc<AtomicU32>,
        alive: Arc<AtomicBool>,
        stop_requested: Arc<AtomicBool>,
        handle: Mutex<Option<JoinHandle<()>>>,
    }

    impl RunningAnnotationOverlay {
        pub fn spawn_nonblocking(
            scene: Arc<Mutex<AnnotationState>>,
            manager: Weak<HostAnnotationManager>,
            generation: u64,
        ) -> Result<Self, String> {
            let thread_id = Arc::new(AtomicU32::new(0));
            let alive = Arc::new(AtomicBool::new(true));
            let stop_requested = Arc::new(AtomicBool::new(false));

            let tid_bg = thread_id.clone();
            let alive_bg = alive.clone();
            let stop_bg = stop_requested.clone();

            let handle = std::thread::Builder::new()
                .name("versyxdesk-host-annotations".into())
                .spawn(move || {
                    run_overlay_thread(scene, manager, generation, tid_bg, alive_bg, stop_bg);
                })
                .map_err(|e| format!("Failed spawning annotation overlay thread: {e}"))?;

            Ok(Self {
                thread_id,
                alive,
                stop_requested,
                handle: Mutex::new(Some(handle)),
            })
        }

        pub fn is_alive(&self) -> bool {
            self.alive.load(Ordering::Acquire)
        }

        pub fn post_redraw(&self) {
            let tid = self.thread_id.load(Ordering::SeqCst);
            if tid != 0 && self.is_alive() {
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_ANNOT_REDRAW, WPARAM(0), LPARAM(0));
                }
            }
        }

        pub fn post_sync_geometry(&self) {
            let tid = self.thread_id.load(Ordering::SeqCst);
            if tid != 0 && self.is_alive() {
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_ANNOT_SYNC_GEOMETRY, WPARAM(0), LPARAM(0));
                }
            }
        }

        pub fn signal_stop_nonblocking(&self) {
            // SeqCst barrier pairs with `tid_slot.store(SeqCst)` -> `stop_requested.load(SeqCst)`
            // in `run_overlay_thread`: either we see the non-zero tid and post `WM_QUIT` to an
            // initialized message queue, or the thread sees `stop_requested == true` and exits
            // immediately before creating windows or entering `GetMessageW`.
            self.stop_requested.store(true, Ordering::SeqCst);
            let tid = self.thread_id.load(Ordering::SeqCst);
            if tid != 0 && self.is_alive() {
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
                }
            }
        }

        pub fn stop_and_join(&self) {
            self.signal_stop_nonblocking();
            if let Ok(mut guard) = self.handle.lock()
                && let Some(h) = guard.take()
            {
                let _ = h.join();
            }
        }
    }

    struct MonitorOverlaySurface {
        monitor_index: u32,
        hwnd: HWND,
        rect: RECT,
        width: usize,
        height: usize,
        mem_dc: HDC,
        old_bmp: HGDIOBJ,
        dib: HBITMAP,
        dib_bits: *mut u8,
        has_drawn_content: bool,
    }

    impl Drop for MonitorOverlaySurface {
        fn drop(&mut self) {
            unsafe {
                // Restore original stock bitmap BEFORE deleting the DIB section so GDI releases
                // both the handle and backing 32-bpp pixel memory cleanly.
                if !self.mem_dc.is_invalid() && !self.old_bmp.is_invalid() {
                    let _ = SelectObject(self.mem_dc, self.old_bmp);
                }
                if !self.dib.is_invalid() {
                    let _ = DeleteObject(self.dib.into());
                }
                if !self.mem_dc.is_invalid() {
                    let _ = DeleteDC(self.mem_dc);
                }
                if !self.hwnd.is_invalid() {
                    let _ = DestroyWindow(self.hwnd);
                }
            }
        }
    }

    fn enumerate_monitor_rects() -> Vec<(u32, RECT)> {
        // Reuse the exact DXGI monitor enumeration from `capture.rs` so `monitor_index` always
        // has 1:1 parity with captured displays (including cloned/VDD/negative-left topologies).
        let dxgi = crate::capture::enumerate_monitors();
        if !dxgi.is_empty() {
            return dxgi
                .into_iter()
                .map(|m| {
                    let left = m.info.x;
                    let top = m.info.y;
                    let right = left.saturating_add(m.info.width.min(i32::MAX as u32) as i32);
                    let bottom = top.saturating_add(m.info.height.min(i32::MAX as u32) as i32);
                    (
                        m.info.index,
                        RECT {
                            left,
                            top,
                            right,
                            bottom,
                        },
                    )
                })
                .collect();
        }

        // GDI fallback only if DXGI enumeration returned empty.
        unsafe extern "system" fn enum_proc(
            hmon: HMONITOR,
            _hdc: HDC,
            _lprc: *mut RECT,
            lparam: LPARAM,
        ) -> BOOL {
            let list = unsafe { &mut *(lparam.0 as *mut Vec<RECT>) };
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(hmon, &mut info) }.as_bool() {
                list.push(info.rcMonitor);
            }
            BOOL(1)
        }

        let mut rects: Vec<RECT> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(enum_proc),
                LPARAM(&mut rects as *mut Vec<RECT> as isize),
            );
        }
        rects.sort_by_key(|r| (i32::from(!(r.left == 0 && r.top == 0)), r.left, r.top));
        rects
            .into_iter()
            .enumerate()
            .map(|(i, r)| (i as u32, r))
            .collect()
    }

    unsafe extern "system" fn overlay_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_DISPLAYCHANGE => {
                // Coalesce multi-monitor `WM_DISPLAYCHANGE` notifications so N monitors trigger
                // exactly 1 surface rebuild.
                let should_post = GEOMETRY_SYNC_PENDING.with(|flag| {
                    if flag.get() {
                        false
                    } else {
                        flag.set(true);
                        true
                    }
                });
                if should_post {
                    let tid = unsafe { GetCurrentThreadId() };
                    unsafe {
                        let _ =
                            PostThreadMessageW(tid, WM_ANNOT_SYNC_GEOMETRY, WPARAM(0), LPARAM(0));
                    }
                }
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn create_monitor_surfaces(hinst: HINSTANCE) -> (Vec<MonitorOverlaySurface>, bool) {
        let rects = enumerate_monitor_rects();
        let mut surfaces = Vec::with_capacity(rects.len());
        let mut any_captured_in_video = false;

        for (monitor_index, rect) in rects {
            let w_i32 = (rect.right - rect.left).max(1);
            let h_i32 = (rect.bottom - rect.top).max(1);
            let width = w_i32 as usize;
            let height = h_i32 as usize;

            let ex_style = WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE;
            let hwnd = match unsafe {
                CreateWindowExW(
                    ex_style,
                    OVERLAY_CLASS_NAME,
                    w!("VersyxDesk Support Overlay"),
                    WS_POPUP,
                    rect.left,
                    rect.top,
                    w_i32,
                    h_i32,
                    None,
                    None,
                    Some(hinst),
                    None,
                )
            } {
                Ok(h) if !h.is_invalid() => h,
                _ => continue,
            };

            // Best-effort capture exclusion: report `captured_in_video` honestly to clients.
            let excluded = unsafe {
                if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_ok() {
                    let mut actual = 0u32;
                    GetWindowDisplayAffinity(hwnd, &mut actual).is_ok()
                        && actual == WDA_EXCLUDEFROMCAPTURE.0
                } else {
                    false
                }
            };
            if !excluded {
                any_captured_in_video = true;
            }

            let screen_dc = unsafe { GetDC(None) };
            let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
            if !screen_dc.is_invalid() {
                unsafe {
                    let _ = ReleaseDC(None, screen_dc);
                }
            }
            if mem_dc.is_invalid() {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                continue;
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w_i32,
                    biHeight: -h_i32, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
            let dib = match unsafe {
                CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
            } {
                Ok(b) if !b.is_invalid() && !bits_ptr.is_null() => b,
                _ => {
                    unsafe {
                        let _ = DeleteDC(mem_dc);
                        let _ = DestroyWindow(hwnd);
                    }
                    continue;
                }
            };
            let old_bmp = unsafe { SelectObject(mem_dc, dib.into()) };
            if old_bmp.is_invalid() {
                unsafe {
                    let _ = DeleteObject(dib.into());
                    let _ = DeleteDC(mem_dc);
                    let _ = DestroyWindow(hwnd);
                }
                continue;
            }
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }

            surfaces.push(MonitorOverlaySurface {
                monitor_index,
                hwnd,
                rect,
                width,
                height,
                mem_dc,
                old_bmp,
                dib,
                dib_bits: bits_ptr as *mut u8,
                has_drawn_content: false,
            });
        }

        (surfaces, any_captured_in_video)
    }

    fn present_surface(surface: &mut MonitorOverlaySurface, state: &AnnotationState, now: Instant) {
        let byte_len = surface
            .width
            .saturating_mul(surface.height)
            .saturating_mul(4);
        if byte_len == 0 || surface.dib_bits.is_null() {
            return;
        }
        let pixels = unsafe { std::slice::from_raw_parts_mut(surface.dib_bits, byte_len) };
        let drew_any = rasterize_monitor_overlay(
            state,
            surface.monitor_index,
            surface.width,
            surface.height,
            now,
            pixels,
        );
        if !drew_any && !surface.has_drawn_content {
            return;
        }
        surface.has_drawn_content = drew_any;

        let pt_dst = POINT {
            x: surface.rect.left,
            y: surface.rect.top,
        };
        let sz = SIZE {
            cx: surface.width as i32,
            cy: surface.height as i32,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                surface.hwnd,
                None,
                Some(&pt_dst),
                Some(&sz),
                Some(surface.mem_dc),
                Some(&pt_src),
                windows::Win32::Foundation::COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    fn run_overlay_thread(
        scene: Arc<Mutex<AnnotationState>>,
        manager: Weak<HostAnnotationManager>,
        generation: u64,
        tid_slot: Arc<AtomicU32>,
        alive: Arc<AtomicBool>,
        stop_requested: Arc<AtomicBool>,
    ) {
        struct AliveGuard(Arc<AtomicBool>);
        impl Drop for AliveGuard {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _alive_guard = AliveGuard(alive);
        GEOMETRY_SYNC_PENDING.with(|f| f.set(false));

        if stop_requested.load(Ordering::SeqCst) {
            if let Some(mgr) = manager.upgrade() {
                mgr.notify_overlay_exited(generation, None);
            }
            return;
        }

        // In SYSTEM service Session-1 worker mode, explicitly attach this fresh OS thread to the
        // interactive "Default" desktop BEFORE registering/creating Win32 windows, and fail CLOSED
        // whenever Secure Desktop (`Winlogon` / `Screen-saver` / unreadable) is active.
        if crate::desktop_switch::is_input_desktop_secure() {
            if let Ok(mut s) = scene.lock() {
                s.clear();
            }
            if let Some(mgr) = manager.upgrade() {
                mgr.notify_overlay_exited(
                    generation,
                    Some(
                        "Annotations unavailable while Secure Desktop (UAC / Lock Screen) is active."
                            .into(),
                    ),
                );
            }
            return;
        }
        let mut desktop_tracker = crate::desktop_switch::InputDesktopTracker::new();
        match desktop_tracker.sync_to_input_desktop() {
            Ok(_) if desktop_tracker.current_desktop_name().eq_ignore_ascii_case("Default") => {}
            Ok(_) => {
                if let Ok(mut s) = scene.lock() {
                    s.clear();
                }
                if let Some(mgr) = manager.upgrade() {
                    mgr.notify_overlay_exited(
                        generation,
                        Some(
                            "Annotations unavailable while Secure Desktop (UAC / Lock Screen) is active."
                                .into(),
                        ),
                    );
                }
                return;
            }
            Err(err) => {
                if let Ok(mut s) = scene.lock() {
                    s.clear();
                }
                if let Some(mgr) = manager.upgrade() {
                    mgr.notify_overlay_exited(
                        generation,
                        Some(format!(
                            "Annotations could not attach to interactive desktop: {err}"
                        )),
                    );
                }
                return;
            }
        }

        // Force message queue creation BEFORE publishing `tid_slot` (`SeqCst`) and checking
        // `stop_requested` (`SeqCst`) so `signal_stop_nonblocking()` and `post_redraw()` are
        // 100% race-free without blocking the Tokio caller.
        unsafe {
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        }
        let tid = unsafe { GetCurrentThreadId() };
        tid_slot.store(tid, Ordering::SeqCst);

        if stop_requested.load(Ordering::SeqCst) {
            tid_slot.store(0, Ordering::SeqCst);
            if let Some(mgr) = manager.upgrade() {
                mgr.notify_overlay_exited(generation, None);
            }
            return;
        }

        let hinst: HINSTANCE = unsafe {
            GetModuleHandleW(None)
                .map(Into::into)
                .unwrap_or_default()
        };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinst,
            lpszClassName: OVERLAY_CLASS_NAME,
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }

        let (mut surfaces, mut captured_in_video) = create_monitor_surfaces(hinst);
        if surfaces.is_empty() {
            tid_slot.store(0, Ordering::Release);
            if let Some(mgr) = manager.upgrade() {
                mgr.notify_overlay_exited(
                    generation,
                    Some(
                        "Unable to initialize click-through annotation overlay on current desktop."
                            .into(),
                    ),
                );
            }
            return;
        }

        if let Some(mgr) = manager.upgrade() {
            mgr.notify_overlay_ready(generation, captured_in_video);
        }

        let timer_hwnd = surfaces[0].hwnd;
        unsafe {
            let _ = SetTimer(Some(timer_hwnd), TIMER_RENDER_ID, RENDER_INTERVAL_MS, None);
        }

        let render_and_check = |surfaces: &mut [MonitorOverlaySurface]| -> Option<Option<String>> {
            if stop_requested.load(Ordering::Acquire) {
                return Some(None);
            }
            if crate::desktop_switch::is_input_desktop_secure() {
                if let Ok(mut s) = scene.lock() {
                    s.clear();
                }
                return Some(Some(
                    "Annotations cleared: Windows switched to Secure Desktop (UAC / Lock Screen)."
                        .into(),
                ));
            }
            let now = Instant::now();
            let mut guard = scene.lock().unwrap_or_else(|e| e.into_inner());
            guard.prune_expired(now);
            let empty = guard.is_empty_at(now);
            for surf in surfaces.iter_mut() {
                present_surface(surf, &guard, now);
            }
            drop(guard);
            if empty { Some(None) } else { None }
        };

        let mut exit_reason = render_and_check(&mut surfaces);
        if exit_reason.is_none() {
            let mut msg = MSG::default();
            let mut tick_count: u32 = 0;
            loop {
                let res = unsafe { GetMessageW(&mut msg, None, 0, 0) };
                if res.0 <= 0 {
                    break;
                }
                match msg.message {
                    WM_ANNOT_SYNC_GEOMETRY => {
                        GEOMETRY_SYNC_PENDING.with(|f| f.set(false));
                        unsafe {
                            if let Some(first) = surfaces.first() {
                                let _ = KillTimer(Some(first.hwnd), TIMER_RENDER_ID);
                            }
                        }
                        surfaces.clear();
                        let (next_surfs, next_captured) = create_monitor_surfaces(hinst);
                        surfaces = next_surfs;
                        if surfaces.is_empty() {
                            break;
                        }
                        if next_captured != captured_in_video {
                            captured_in_video = next_captured;
                            if let Some(mgr) = manager.upgrade() {
                                mgr.notify_overlay_ready(generation, captured_in_video);
                            }
                        }
                        unsafe {
                            let _ = SetTimer(
                                Some(surfaces[0].hwnd),
                                TIMER_RENDER_ID,
                                RENDER_INTERVAL_MS,
                                None,
                            );
                        }
                        if let Some(reason) = render_and_check(&mut surfaces) {
                            exit_reason = Some(reason);
                            unsafe { PostQuitMessage(0) };
                            break;
                        }
                    }
                    WM_ANNOT_REDRAW => {
                        if let Some(reason) = render_and_check(&mut surfaces) {
                            exit_reason = Some(reason);
                            unsafe { PostQuitMessage(0) };
                            break;
                        }
                    }
                    WM_TIMER if msg.wParam.0 == TIMER_RENDER_ID => {
                        tick_count = tick_count.wrapping_add(1);
                        // Re-assert topmost Z-order every ~0.5 s without activating.
                        if tick_count.is_multiple_of(30) {
                            for surf in &surfaces {
                                unsafe {
                                    let _ = SetWindowPos(
                                        surf.hwnd,
                                        Some(HWND_TOPMOST),
                                        0,
                                        0,
                                        0,
                                        0,
                                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                                    );
                                }
                            }
                        }
                        if let Some(reason) = render_and_check(&mut surfaces) {
                            exit_reason = Some(reason);
                            unsafe { PostQuitMessage(0) };
                            break;
                        }
                    }
                    _ => unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    },
                }
            }
        }

        unsafe {
            if let Some(first) = surfaces.first() {
                let _ = KillTimer(Some(first.hwnd), TIMER_RENDER_ID);
            }
        }
        surfaces.clear();
        tid_slot.store(0, Ordering::Release);

        if let Some(mgr) = manager.upgrade() {
            mgr.notify_overlay_exited(generation, exit_reason.flatten());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn annotation_state_bounds_fade_and_rasterizer() {
        let mut st = AnnotationState::new();
        let t0 = Instant::now();

        assert!(st.is_empty_at(t0));

        // Laser move populates active laser and fades smoothly to 0 after HOLD + FADE
        assert!(st.apply_event(
            AnnotationEventPayload::LaserMove {
                monitor_index: 0,
                x: 40,
                y: 30,
                color_rgb: 0x00EF_4444,
            },
            t0
        ));
        assert!(!st.is_empty_at(t0));
        let l = st.laser.as_ref().unwrap();
        assert!((l.opacity_at(t0 + Duration::from_millis(LASER_HOLD_MS)) - 1.0).abs() < 1e-4);
        let mid_op = l.opacity_at(t0 + Duration::from_millis(LASER_HOLD_MS + LASER_FADE_MS / 2));
        assert!(mid_op > 0.3 && mid_op < 0.7);
        assert_eq!(
            l.opacity_at(t0 + Duration::from_millis(LASER_HOLD_MS + LASER_FADE_MS + 10)),
            0.0
        );

        // Stroke appends & caps point count + stroke ring capacity cleanly
        for sid in 1..=(MAX_ANNOTATION_STROKES as u64 + 10) {
            st.apply_event(
                AnnotationEventPayload::StrokeSegment {
                    stroke_id: sid,
                    monitor_index: 0,
                    color_rgb: 0x0038_BDF8,
                    thickness_px: 4,
                    points: vec![
                        AnnotationPoint { x: 10, y: 10 },
                        AnnotationPoint { x: 50, y: 40 },
                    ],
                    finished: true,
                },
                t0,
            );
        }
        assert_eq!(st.strokes.len(), MAX_ANNOTATION_STROKES);

        // Premultiplied BGRA8888 rasterizer produces valid non-zero premultiplied pixels
        let w = 96usize;
        let h = 64usize;
        let mut bgra = vec![0u8; w * h * 4];
        assert!(rasterize_monitor_overlay(&st, 0, w, h, t0, &mut bgra));
        let mut non_zero = 0usize;
        for px in bgra.as_chunks::<4>().0 {
            let a = px[3];
            // Premultiplied invariant: every channel <= alpha
            assert!(px[0] <= a && px[1] <= a && px[2] <= a);
            if a > 0 {
                non_zero += 1;
            }
        }
        assert!(non_zero > 50, "expected visible laser + stroke pixels, got {non_zero}");
        // Non-targeted monitor renders completely transparent
        assert!(!rasterize_monitor_overlay(&st, 1, w, h, t0, &mut bgra));
        assert!(bgra.iter().all(|&b| b == 0));

        // Expiry pruning empties scene completely
        assert!(st.prune_expired(t0 + Duration::from_millis(STROKE_HOLD_MS + STROKE_FADE_MS + 50)));
        assert!(st.is_empty_at(t0 + Duration::from_millis(STROKE_HOLD_MS + STROKE_FADE_MS + 50)));
    }
}
