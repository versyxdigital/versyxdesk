//! Shared viewport scaling, touch-to-desktop coordinate projection, pinch-zoom focal anchoring,
//! and keyboard-safe panning math for iOS (`SwiftUI`/`Metal`) and Android (`Compose`/`SurfaceView`).

/// Minimum visual clearance (logical points / dp) maintained between the active desktop cursor
/// and the top edge of the soft keyboard + accessory bar during keyboard-safe panning.
pub const KEYBOARD_SAFE_CLEARANCE_MARGIN: f32 = 24.0;
const MIN_ZOOM_FIT_FILL: f32 = 1.0;
const MIN_ZOOM_ONE_TO_ONE: f32 = 0.25;
const MAX_ZOOM: f32 = 8.0;

/// Desktop-to-mobile viewport fit behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileViewportScaleMode {
    /// Letterboxed / pillarboxed full desktop fit inside the mobile viewport.
    Fit,
    /// Aspect-preserving crop-to-fill covering the entire mobile viewport.
    Fill,
    /// Native 1:1 desktop pixel scale (`base_scale = 1.0`), freely pannable/zoomable.
    OneToOne,
}

/// Clamped zoom & pan transform state in viewport logical points / dp.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct MobileViewportTransform {
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
}

/// Fully resolved desktop surface geometry inside a mobile viewport (logical points / dp).
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct MobileViewportLayout {
    pub viewport_w: f32,
    pub viewport_h: f32,
    pub desktop_w: u32,
    pub desktop_h: u32,
    pub scale_mode: MobileViewportScaleMode,
    pub base_scale: f32,
    pub zoom: f32,
    pub effective_scale: f32,
    pub rendered_w: f32,
    pub rendered_h: f32,
    /// Top-left X coordinate of the rendered desktop surface inside the viewport.
    pub offset_x: f32,
    /// Top-left Y coordinate of the rendered desktop surface inside the viewport.
    pub offset_y: f32,
    pub pan_x: f32,
    pub pan_y: f32,
    pub bottom_inset_h: f32,
}

/// Clamped remote desktop pixel coordinate projected from a viewport touch/pointer location.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct MobileDesktopPoint {
    pub x: i32,
    pub y: i32,
    /// `true` when the touch fell directly inside the rendered desktop rectangle.
    pub in_bounds: bool,
}

#[inline]
fn sanitize_positive(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v
    } else {
        fallback
    }
}

#[inline]
fn sanitize_finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[inline]
fn sanitize_nonneg(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}

#[inline]
fn clamp_zoom(scale_mode: MobileViewportScaleMode, zoom: f32) -> f32 {
    let min_zoom = match scale_mode {
        MobileViewportScaleMode::OneToOne => MIN_ZOOM_ONE_TO_ONE,
        MobileViewportScaleMode::Fit | MobileViewportScaleMode::Fill => MIN_ZOOM_FIT_FILL,
    };
    let z = if zoom.is_finite() { zoom } else { 1.0 };
    z.clamp(min_zoom, MAX_ZOOM)
}

/// Computes the exact rendered desktop rectangle and clamped pan coordinates for a mobile viewport,
/// honoring optional `bottom_inset_h` (soft keyboard + accessory bar height) so bottom-of-screen
/// desktop controls (such as the Windows taskbar) can be panned cleanly above the IME even in `Fit`.
#[uniffi::export]
#[allow(clippy::too_many_arguments)]
pub fn compute_viewport_layout(
    viewport_w: f32,
    viewport_h: f32,
    desktop_w: u32,
    desktop_h: u32,
    scale_mode: MobileViewportScaleMode,
    zoom: f32,
    pan_x: f32,
    pan_y: f32,
    bottom_inset_h: f32,
) -> MobileViewportLayout {
    let vw = sanitize_positive(viewport_w, 1.0);
    let vh = sanitize_positive(viewport_h, 1.0);
    let dw_u = desktop_w.clamp(1, i32::MAX as u32);
    let dh_u = desktop_h.clamp(1, i32::MAX as u32);
    let dw = dw_u as f32;
    let dh = dh_u as f32;
    let clamped_bottom_inset = sanitize_nonneg(bottom_inset_h).min((vh - 1.0).max(0.0));

    let base_scale = match scale_mode {
        MobileViewportScaleMode::Fit => (vw / dw).min(vh / dh),
        MobileViewportScaleMode::Fill => (vw / dw).max(vh / dh),
        MobileViewportScaleMode::OneToOne => 1.0,
    };
    let clamped_zoom = clamp_zoom(scale_mode, zoom);
    let effective_scale = (base_scale * clamped_zoom).max(1e-4);

    let rendered_w = dw * effective_scale;
    let rendered_h = dh * effective_scale;

    let max_pan_x = ((rendered_w - vw) * 0.5).max(0.0);
    let clamped_pan_x = sanitize_finite(pan_x).clamp(-max_pan_x, max_pan_x);

    let center_y = (vh - rendered_h) * 0.5;
    let max_pan_y_down = ((rendered_h - vh) * 0.5).max(0.0);
    let visible_h = (vh - clamped_bottom_inset).max(1.0);
    let max_pan_y_up = ((center_y + rendered_h) - visible_h).max(0.0);
    let clamped_pan_y = sanitize_finite(pan_y).clamp(-max_pan_y_up, max_pan_y_down);

    let offset_x = (vw - rendered_w) * 0.5 + clamped_pan_x;
    let offset_y = center_y + clamped_pan_y;

    MobileViewportLayout {
        viewport_w: vw,
        viewport_h: vh,
        desktop_w: dw_u,
        desktop_h: dh_u,
        scale_mode,
        base_scale,
        zoom: clamped_zoom,
        effective_scale,
        rendered_w,
        rendered_h,
        offset_x,
        offset_y,
        pan_x: clamped_pan_x,
        pan_y: clamped_pan_y,
        bottom_inset_h: clamped_bottom_inset,
    }
}

/// Projects a mobile viewport touch/pointer coordinate `(view_x, view_y)` into clamped remote
/// desktop pixel coordinates `[0..desktop_w-1] x [0..desktop_h-1]`, reporting whether the input
/// landed inside the active rendered desktop area.
#[uniffi::export]
pub fn viewport_point_to_desktop(
    view_x: f32,
    view_y: f32,
    layout: MobileViewportLayout,
) -> MobileDesktopPoint {
    let dw = layout.desktop_w.clamp(1, i32::MAX as u32);
    let dh = layout.desktop_h.clamp(1, i32::MAX as u32);
    let scale = sanitize_positive(layout.effective_scale, 1.0);
    let vx = sanitize_finite(view_x);
    let vy = sanitize_finite(view_y);

    let raw_x = (vx - layout.offset_x) / scale;
    let raw_y = (vy - layout.offset_y) / scale;
    let in_bounds = raw_x >= 0.0 && raw_x < dw as f32 && raw_y >= 0.0 && raw_y < dh as f32;

    let max_x = (dw - 1) as i32;
    let max_y = (dh - 1) as i32;
    let x = (raw_x.floor() as i32).clamp(0, max_x);
    let y = (raw_y.floor() as i32).clamp(0, max_y);

    MobileDesktopPoint { x, y, in_bounds }
}

/// Updates zoom & pan from an existing [`MobileViewportLayout`] while keeping the exact desktop
/// pixel under `(focus_x, focus_y)` anchored beneath the user's fingers during pinch-to-zoom.
#[uniffi::export]
pub fn apply_pinch_zoom(
    layout: MobileViewportLayout,
    target_zoom: f32,
    focus_x: f32,
    focus_y: f32,
) -> MobileViewportTransform {
    let old_scale = sanitize_positive(layout.effective_scale, 1.0);
    let fx = sanitize_finite(focus_x);
    let fy = sanitize_finite(focus_y);

    let anchor_dx = (fx - layout.offset_x) / old_scale;
    let anchor_dy = (fy - layout.offset_y) / old_scale;

    let unpanned = compute_viewport_layout(
        layout.viewport_w,
        layout.viewport_h,
        layout.desktop_w,
        layout.desktop_h,
        layout.scale_mode,
        target_zoom,
        0.0,
        0.0,
        layout.bottom_inset_h,
    );

    let desired_offset_x = fx - anchor_dx * unpanned.effective_scale;
    let desired_offset_y = fy - anchor_dy * unpanned.effective_scale;
    let desired_pan_x = desired_offset_x - (unpanned.viewport_w - unpanned.rendered_w) * 0.5;
    let desired_pan_y = desired_offset_y - (unpanned.viewport_h - unpanned.rendered_h) * 0.5;

    let clamped = compute_viewport_layout(
        layout.viewport_w,
        layout.viewport_h,
        layout.desktop_w,
        layout.desktop_h,
        layout.scale_mode,
        unpanned.zoom,
        desired_pan_x,
        desired_pan_y,
        layout.bottom_inset_h,
    );

    MobileViewportTransform {
        zoom: clamped.zoom,
        pan_x: clamped.pan_x,
        pan_y: clamped.pan_y,
    }
}

/// Convenience wrapper computing a focal-anchored pinch-zoom transform directly from raw viewport
/// parameters. Equivalent to `apply_pinch_zoom(compute_viewport_layout(...), ...)`.
#[uniffi::export]
#[allow(clippy::too_many_arguments)]
pub fn compute_pinch_zoom_pan(
    viewport_w: f32,
    viewport_h: f32,
    desktop_w: u32,
    desktop_h: u32,
    scale_mode: MobileViewportScaleMode,
    current_zoom: f32,
    current_pan_x: f32,
    current_pan_y: f32,
    target_zoom: f32,
    focus_x: f32,
    focus_y: f32,
    bottom_inset_h: f32,
) -> MobileViewportTransform {
    let layout = compute_viewport_layout(
        viewport_w,
        viewport_h,
        desktop_w,
        desktop_h,
        scale_mode,
        current_zoom,
        current_pan_x,
        current_pan_y,
        bottom_inset_h,
    );
    apply_pinch_zoom(layout, target_zoom, focus_x, focus_y)
}

/// Computes the minimal upward viewport pan required so the active remote desktop cursor remains
/// visible with a `24 pt/dp` clearance margin above the soft keyboard and accessory toolbar.
///
/// The returned transform is clamped with `bottom_inset_h = keyboard_inset_h + toolbar_h`, so
/// feeding it back into [`compute_viewport_layout`] with the same inset is an exact fixed point.
#[uniffi::export]
pub fn compute_keyboard_safe_pan(
    viewport_w: f32,
    viewport_h: f32,
    keyboard_inset_h: f32,
    toolbar_h: f32,
    cursor_desktop_x: i32,
    cursor_desktop_y: i32,
    layout: MobileViewportLayout,
) -> MobileViewportTransform {
    let _ = cursor_desktop_x;
    let vw = sanitize_positive(viewport_w, layout.viewport_w);
    let vh = sanitize_positive(viewport_h, layout.viewport_h);
    let occlusion = (sanitize_nonneg(keyboard_inset_h) + sanitize_nonneg(toolbar_h))
        .min((vh - 1.0).max(0.0));

    if occlusion <= 0.0 {
        let reset = compute_viewport_layout(
            vw,
            vh,
            layout.desktop_w,
            layout.desktop_h,
            layout.scale_mode,
            layout.zoom,
            layout.pan_x,
            layout.pan_y,
            0.0,
        );
        return MobileViewportTransform {
            zoom: reset.zoom,
            pan_x: reset.pan_x,
            pan_y: reset.pan_y,
        };
    }

    let current = compute_viewport_layout(
        vw,
        vh,
        layout.desktop_w,
        layout.desktop_h,
        layout.scale_mode,
        layout.zoom,
        layout.pan_x,
        layout.pan_y,
        occlusion,
    );

    let max_dy = (current.desktop_h.clamp(1, i32::MAX as u32) - 1) as i32;
    let clamped_cy = cursor_desktop_y.clamp(0, max_dy) as f32;
    let cursor_view_y = current.offset_y + clamped_cy * current.effective_scale;
    let safe_bottom = (vh - occlusion - KEYBOARD_SAFE_CLEARANCE_MARGIN).max(0.0);

    let desired_pan_y = if cursor_view_y > safe_bottom {
        current.pan_y + (safe_bottom - cursor_view_y)
    } else {
        current.pan_y
    };

    let adjusted = compute_viewport_layout(
        vw,
        vh,
        current.desktop_w,
        current.desktop_h,
        current.scale_mode,
        current.zoom,
        current.pan_x,
        desired_pan_y,
        occlusion,
    );

    MobileViewportTransform {
        zoom: adjusted.zoom,
        pan_x: adjusted.pan_x,
        pan_y: adjusted.pan_y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_u32_max_desktop_dimensions_without_panicking() {
        let layout = compute_viewport_layout(
            390.0,
            844.0,
            u32::MAX,
            u32::MAX,
            MobileViewportScaleMode::Fit,
            1.0,
            0.0,
            0.0,
            0.0,
        );
        assert_eq!(layout.desktop_w, i32::MAX as u32);
        assert_eq!(layout.desktop_h, i32::MAX as u32);

        let pt = viewport_point_to_desktop(195.0, 422.0, layout);
        assert!(pt.x >= 0 && pt.x < i32::MAX);
        assert!(pt.y >= 0 && pt.y < i32::MAX);

        let pan = compute_keyboard_safe_pan(390.0, 844.0, 260.0, 44.0, 100, 100, layout);
        assert!(pan.zoom.is_finite() && pan.pan_x.is_finite() && pan.pan_y.is_finite());
    }
}
