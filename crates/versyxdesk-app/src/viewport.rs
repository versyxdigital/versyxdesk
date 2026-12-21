use crate::assets::VersyxIcon;
use crate::color_picker;
use crate::state::{
    MIN_DRAW_RECT_PX, OverlayHighlightTarget, VersyxDeskWorkbench, ViewportDrawTarget,
    clip_rect_to_desktop,
};
use crate::theme::{self, ScaleMode};
use crate::{ViewportShiftTab, ViewportTab};
use versyxdesk_core::agent::runner::AGENT_RUNNER;
use versyxdesk_core::types::{
    AgentRunStatus, ControlMode, HostProtocol, McpActivityStatus, MonitorInfo, ScreenRegion,
    SessionInfo,
};
use gpui::{
    AnyElement, Bounds, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, PathBuilder, Pixels, Point,
    ScrollWheelEvent, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, fill,
    point, prelude::FluentBuilder as _, px, rgba, size,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct ViewportTransform {
    pub offset_x: f32,
    pub offset_y: f32,
    pub draw_w: f32,
    pub draw_h: f32,
    pub scale_x: f32,
    pub scale_y: f32,
}

pub fn compute_viewport_transform(
    stage_w: f32,
    stage_h: f32,
    remote_w: u32,
    remote_h: u32,
    mode: ScaleMode,
) -> ViewportTransform {
    let rw = (remote_w.max(1)) as f32;
    let rh = (remote_h.max(1)) as f32;
    let vw = stage_w.max(1.0);
    let vh = stage_h.max(1.0);

    match mode {
        ScaleMode::Fit => {
            let pad = 20.0;
            let avail_w = (vw - pad).max(64.0);
            let avail_h = (vh - pad).max(64.0);
            let scale = (avail_w / rw).min(avail_h / rh).max(0.05);
            let draw_w = rw * scale;
            let draw_h = rh * scale;
            ViewportTransform {
                offset_x: (vw - draw_w) * 0.5,
                offset_y: (vh - draw_h) * 0.5,
                draw_w,
                draw_h,
                scale_x: scale,
                scale_y: scale,
            }
        }
        ScaleMode::Fill => ViewportTransform {
            offset_x: 0.0,
            offset_y: 0.0,
            draw_w: vw,
            draw_h: vh,
            scale_x: vw / rw,
            scale_y: vh / rh,
        },
        ScaleMode::Native => {
            let draw_w = rw;
            let draw_h = rh;
            ViewportTransform {
                offset_x: ((vw - draw_w) * 0.5).max(0.0),
                offset_y: ((vh - draw_h) * 0.5).max(0.0),
                draw_w,
                draw_h,
                scale_x: 1.0,
                scale_y: 1.0,
            }
        }
    }
}

pub fn map_canvas_point_to_remote(
    pos: Point<Pixels>,
    canvas_bounds: Bounds<Pixels>,
    remote_w: u32,
    remote_h: u32,
) -> Option<(i32, i32)> {
    let bx: f32 = canvas_bounds.origin.x.into();
    let by: f32 = canvas_bounds.origin.y.into();
    let bw: f32 = canvas_bounds.size.width.into();
    let bh: f32 = canvas_bounds.size.height.into();
    if bw <= 0.5 || bh <= 0.5 {
        return None;
    }
    let px_f: f32 = pos.x.into();
    let py_f: f32 = pos.y.into();
    let rel_x = (px_f - bx) / bw;
    let rel_y = (py_f - by) / bh;
    if !(-0.02..=1.02).contains(&rel_x) || !(-0.02..=1.02).contains(&rel_y) {
        return None;
    }
    let rx = (rel_x * remote_w as f32)
        .round()
        .clamp(0.0, (remote_w.saturating_sub(1)) as f32) as i32;
    let ry = (rel_y * remote_h as f32)
        .round()
        .clamp(0.0, (remote_h.saturating_sub(1)) as f32) as i32;
    Some((rx, ry))
}

/// Maps a canvas point to remote desktop pixel boundaries `[0, remote_w] × [0, remote_h]`,
/// clamping pointers dragged outside the frame so screen-edge / taskbar rectangles snap cleanly
/// to `0` or `remote_w`/`remote_h`.
pub fn map_canvas_point_to_remote_clamped(
    pos: Point<Pixels>,
    canvas_bounds: Bounds<Pixels>,
    remote_w: u32,
    remote_h: u32,
) -> Option<(i32, i32)> {
    let bx: f32 = canvas_bounds.origin.x.into();
    let by: f32 = canvas_bounds.origin.y.into();
    let bw: f32 = canvas_bounds.size.width.into();
    let bh: f32 = canvas_bounds.size.height.into();
    if bw <= 0.5 || bh <= 0.5 || remote_w == 0 || remote_h == 0 {
        return None;
    }
    let px_f: f32 = pos.x.into();
    let py_f: f32 = pos.y.into();
    let rel_x = ((px_f - bx) / bw).clamp(0.0, 1.0);
    let rel_y = ((py_f - by) / bh).clamp(0.0, 1.0);
    let max_x = i32::try_from(remote_w).unwrap_or(i32::MAX);
    let max_y = i32::try_from(remote_h).unwrap_or(i32::MAX);
    let rx = (rel_x * remote_w as f32).round().clamp(0.0, max_x as f32) as i32;
    let ry = (rel_y * remote_h as f32).round().clamp(0.0, max_y as f32) as i32;
    Some((rx, ry))
}

#[derive(Clone)]
struct OverlayPaintRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    is_zone: bool,
    highlighted: bool,
}

#[derive(Clone, Copy)]
struct DraftPaintRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    is_zone: bool,
    valid: bool,
}

fn paint_rect_outline(
    window: &mut Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    thickness: f32,
    color: gpui::Hsla,
) {
    let t = thickness.min(w * 0.5).min(h * 0.5).max(1.0);
    // Top
    window.paint_quad(fill(
        Bounds::new(point(px(x), px(y)), size(px(w), px(t))),
        color,
    ));
    // Bottom
    window.paint_quad(fill(
        Bounds::new(point(px(x), px(y + h - t)), size(px(w), px(t))),
        color,
    ));
    let inner_h = (h - 2.0 * t).max(0.0);
    if inner_h > 0.0 {
        // Left
        window.paint_quad(fill(
            Bounds::new(point(px(x), px(y + t)), size(px(t), px(inner_h))),
            color,
        ));
        // Right
        window.paint_quad(fill(
            Bounds::new(point(px(x + w - t), px(y + t)), size(px(t), px(inner_h))),
            color,
        ));
    }
}

/// Paints clipped 45° diagonal caution hatch lines strictly inside `[x0, x1] × [y0, y1]`.
fn paint_diagonal_hatch(
    window: &mut Window,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    step: f32,
    color: gpui::Hsla,
) {
    let w = x1 - x0;
    let h = y1 - y0;
    if w < 10.0 || h < 10.0 {
        return;
    }
    let span = w + h;
    // Dynamically widen spacing for huge zones so paint cost stays bounded (<= 140 strokes).
    let eff_step = step.max(span / 140.0);
    let mut d = eff_step;
    while d < span {
        // Line x + y = (x0 + y0) + d clipped to [x0, x1] × [y0, y1]
        let sx = x0 + (d - h).max(0.0);
        let sy = (y0 + d).min(y1);
        let ex = (x0 + d).min(x1);
        let ey = y0 + (d - w).max(0.0);
        if (ex - sx).abs() > 1.0 || (ey - sy).abs() > 1.0 {
            let mut pb = PathBuilder::stroke(px(1.0));
            pb.move_to(point(px(sx), px(sy)));
            pb.line_to(point(px(ex), px(ey)));
            if let Ok(path) = pb.build() {
                window.paint_path(path, color);
            }
        }
        d += eff_step;
    }
}

/// Formats the live auto-reconnect countdown string for the Viewport HUD card.
pub fn format_reconnect_countdown(next_retry_at_ms: i64, now_ms: i64, is_connecting: bool) -> String {
    if is_connecting {
        return "Connecting now…".to_string();
    }
    let rem_ms = next_retry_at_ms.saturating_sub(now_ms).max(0);
    let secs = rem_ms.saturating_add(999) / 1000;
    if secs == 0 {
        "Retrying now…".to_string()
    } else {
        format!("Retrying in {secs}s…")
    }
}

pub fn render_viewport(
    wb: &VersyxDeskWorkbench,
    info: &SessionInfo,
    is_connecting: bool,
    last_error: Option<String>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let remote_w = info.width.max(1);
    let remote_h = info.height.max(1);
    let stage_bounds_cell = wb.viewport_bounds.clone();
    let canvas_bounds_cell = wb.viewport_canvas_bounds.clone();

    let stage_w: f32 = stage_bounds_cell
        .get()
        .map(|b| b.size.width.into())
        .unwrap_or(1040.0);
    let stage_h: f32 = stage_bounds_cell
        .get()
        .map(|b| b.size.height.into())
        .unwrap_or(820.0);
    let tf = compute_viewport_transform(stage_w, stage_h, remote_w, remote_h, wb.scale_mode);

    let is_focused = wb.viewport_focus.is_focused(window);

    let awaiting_agent = wb
        .active_run
        .as_ref()
        .filter(|r| r.session_id == info.id && r.status == AgentRunStatus::AwaitingApproval);
    let running_agent = wb
        .active_run
        .as_ref()
        .filter(|r| r.session_id == info.id && r.status == AgentRunStatus::Running);
    let pending_mcp = wb
        .mcp_activities
        .iter()
        .find(|m| m.status == McpActivityStatus::AwaitingApproval);

    let draw_mode = wb.viewport_draw.as_ref();
    let is_drawing = draw_mode.is_some();

    let border_col = if let Some(dm) = draw_mode {
        if dm.target.is_protected_zone() {
            theme::amber_400()
        } else {
            theme::sky_400()
        }
    } else if awaiting_agent.is_some() || pending_mcp.is_some() {
        theme::amber_400()
    } else if running_agent.is_some() {
        theme::signal_live()
    } else if is_focused {
        theme::border_strong()
    } else {
        theme::border_hairline()
    };

    let border_thick =
        is_drawing || awaiting_agent.is_some() || pending_mcp.is_some() || running_agent.is_some();

    let cb_measure = canvas_bounds_cell.clone();
    let cb_move = canvas_bounds_cell.clone();
    let cb_down_l = canvas_bounds_cell.clone();
    let cb_down_m = canvas_bounds_cell.clone();
    let cb_down_r = canvas_bounds_cell.clone();
    let cb_up_l = canvas_bounds_cell.clone();
    let cb_up_m = canvas_bounds_cell.clone();
    let cb_up_r = canvas_bounds_cell.clone();
    let cb_scroll = canvas_bounds_cell.clone();
    let cb_stage_down = canvas_bounds_cell.clone();
    let cb_stage_move = canvas_bounds_cell.clone();
    let cb_stage_up = canvas_bounds_cell.clone();
    let cb_stage_up_out = canvas_bounds_cell.clone();

    let apply_remote_cursor = wb.should_apply_remote_cursor(info);
    wb.remote_cursor_render_ctx
        .set((apply_remote_cursor, remote_w, remote_h));
    let canvas_cursor = if is_drawing {
        gpui::CursorStyle::Crosshair
    } else if apply_remote_cursor {
        wb.remote_cursor_style
    } else {
        gpui::CursorStyle::Arrow
    };

    // In FILL mode, size `frame_box` with `size_full()` instead of echoing measured `stage_w`/`stage_h`
    // back into layout — eliminates Taffy feedback loops and sidebar height desync!
    let mut frame_box = div()
        .id("remote-desktop-canvas")
        .relative()
        .flex()
        .bg(rgba(0x000000ff))
        .overflow_hidden()
        .cursor(canvas_cursor)
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            if !hovered {
                this.update_remote_cursor_local_pos(None, cx);
            }
        }))
        .when(wb.scale_mode == ScaleMode::Fill, |d| d.size_full())
        .when(wb.scale_mode != ScaleMode::Fill, |d| {
            d.flex_none().w(px(tf.draw_w)).h(px(tf.draw_h)).rounded_lg()
        })
        .when(border_thick, |d| d.border_2().border_color(border_col))
        .when(!border_thick && wb.scale_mode != ScaleMode::Fill, |d| {
            d.border_1().border_color(border_col)
        })
        // Track exact rendered bounds of the canvas box for 100% pixel-accurate mouse mapping
        .child(
            canvas(
                move |bounds, _window, _cx| {
                    cb_measure.set(Some(bounds));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        // Mouse events on canvas box (coalesced hover to eliminate high-Hz UI layout storms;
        // completely intercepted in interactive Draw Mode so zero accidental input leaks to remote PC!)
        .on_mouse_move(cx.listener(move |this, evt: &MouseMoveEvent, window, cx| {
            let Some(cb) = cb_move.get() else {
                return;
            };
            if this.viewport_draw.is_some() {
                if this.is_viewport_draw_dragging() {
                    if evt.dragging() {
                        if let Some((rx, ry)) =
                            map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                        {
                            this.update_viewport_draw_drag(rx, ry, cx);
                        }
                    } else {
                        let end = map_canvas_point_to_remote_clamped(
                            evt.position,
                            cb,
                            remote_w,
                            remote_h,
                        );
                        this.finish_viewport_draw_drag(end, remote_w, remote_h, window, cx);
                    }
                    cx.stop_propagation();
                } else if let Some((rx, ry)) =
                    map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                {
                    if map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h).is_some() {
                        this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    }
                    this.update_hover_coords_now(rx, ry, cx);
                }
                return;
            }
            if let Some((rx, ry)) = map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
            {
                this.update_remote_cursor_local_pos(Some(evt.position), cx);
                this.handle_viewport_mouse_move(rx, ry, cx);
            } else {
                this.update_remote_cursor_local_pos(None, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                if this.viewport_draw.is_some() {
                    if let Some(cb) = cb_down_l.get()
                        && let Some((rx, ry)) =
                            map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                    {
                        this.begin_viewport_draw_drag(rx, ry, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                this.focus_viewport(window, cx);
                this.pressed_mouse_mask |= VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                if let Some(cb) = cb_down_l.get()
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    this.update_hover_coords_now(rx, ry, cx);
                    if let Some(ref s) = this.active_session {
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    }
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                if this.viewport_draw.is_some() {
                    cx.stop_propagation();
                    return;
                }
                this.focus_viewport(window, cx);
                this.pressed_mouse_mask |=
                    VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                if let Some(cb) = cb_down_m.get()
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    this.update_hover_coords_now(rx, ry, cx);
                    if let Some(ref s) = this.active_session {
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    }
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                if this.viewport_draw.is_some() {
                    cx.stop_propagation();
                    return;
                }
                this.focus_viewport(window, cx);
                this.pressed_mouse_mask |=
                    VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                if let Some(cb) = cb_down_r.get()
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    this.update_hover_coords_now(rx, ry, cx);
                    if let Some(ref s) = this.active_session {
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    }
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseUpEvent, window, cx| {
                if this.viewport_draw.is_some() {
                    if this.is_viewport_draw_dragging() {
                        let end = cb_up_l.get().and_then(|cb| {
                            map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                        });
                        this.finish_viewport_draw_drag(end, remote_w, remote_h, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                this.pressed_mouse_mask &=
                    !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                if let (Some(cb), Some(s)) = (cb_up_l.get(), &this.active_session)
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    let s = s.clone();
                    this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Middle,
            cx.listener(move |this, evt: &MouseUpEvent, _, cx| {
                if this.viewport_draw.is_some() {
                    cx.stop_propagation();
                    return;
                }
                this.pressed_mouse_mask &=
                    !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                if let (Some(cb), Some(s)) = (cb_up_m.get(), &this.active_session)
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    let s = s.clone();
                    this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(move |this, evt: &MouseUpEvent, _, cx| {
                if this.viewport_draw.is_some() {
                    cx.stop_propagation();
                    return;
                }
                this.pressed_mouse_mask &=
                    !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                if let (Some(cb), Some(s)) = (cb_up_r.get(), &this.active_session)
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    let s = s.clone();
                    this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, _cx| {
                // During Draw Mode, let viewport-stage / root handlers finalize the drag using
                // the live MouseUpEvent position so edge/taskbar drags snap cleanly to 0/max!
                if this.viewport_draw.is_some() {
                    return;
                }
                let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                if this.pressed_mouse_mask & bit != 0 {
                    this.pressed_mouse_mask &= !bit;
                    if let Some(ref s) = this.active_session {
                        let (rx, ry) = this.hover_coords.unwrap_or((0, 0));
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    }
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Middle,
            cx.listener(|this, _, _, _cx| {
                if this.viewport_draw.is_some() {
                    return;
                }
                let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                if this.pressed_mouse_mask & bit != 0 {
                    this.pressed_mouse_mask &= !bit;
                    if let Some(ref s) = this.active_session {
                        let (rx, ry) = this.hover_coords.unwrap_or((0, 0));
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    }
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Right,
            cx.listener(|this, _, _, _cx| {
                if this.viewport_draw.is_some() {
                    return;
                }
                let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                if this.pressed_mouse_mask & bit != 0 {
                    this.pressed_mouse_mask &= !bit;
                    if let Some(ref s) = this.active_session {
                        let (rx, ry) = this.hover_coords.unwrap_or((0, 0));
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    }
                }
            }),
        )
        .on_scroll_wheel(cx.listener(move |this, evt: &ScrollWheelEvent, _, cx| {
            if this.viewport_draw.is_some() {
                return;
            }
            let Some(cb) = cb_scroll.get() else {
                return;
            };
            let Some((rx, ry)) = map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
            else {
                return;
            };
            this.update_remote_cursor_local_pos(Some(evt.position), cx);
            let Some(ref s) = this.active_session else {
                return;
            };
            let delta = evt.delta.pixel_delta(px(24.));
            let dy: f32 = delta.y.into();
            let dx: f32 = delta.x.into();
            if dy.abs() > 0.5 || dx.abs() > 0.5 {
                let wheel_y = if dy.abs() > 0.5 {
                    let scaled = (dy / 24.0 * 120.0).round().clamp(-600.0, 600.0) as i16;
                    if scaled == 0 {
                        if dy > 0.0 { 120 } else { -120 }
                    } else {
                        scaled
                    }
                } else {
                    0
                };
                let wheel_x = if dx.abs() > 0.5 {
                    (dx / 24.0 * 120.0).round().clamp(-600.0, 600.0) as i16
                } else {
                    0
                };
                let base = i32::from(this.pressed_mouse_mask);
                s.send_human_wheel(rx, ry, base, wheel_y, wheel_x);
                // Stop propagation so scrolling the remote PC does not double-scroll 1:1 viewport!
                cx.stop_propagation();
            }
        }));

    // Isolated 60fps DesktopFrameView entity — swaps & paints GPU RenderImage without
    // re-rendering TopBar, Sidebar, DVR lists, or Markdown on every video frame!
    frame_box = frame_box.child(
        div()
            .absolute()
            .inset_0()
            .child(wb.desktop_frame_view.clone()),
    );

    // Coordinate Grid Overlay (batched 1px quads tinted dynamically by the live Grid colour picker)
    if wb.show_grid {
        let sx = tf.scale_x;
        let sy = tf.scale_y;
        let (gr, gg, gb) = wb.grid_rgb();
        let major_col = color_picker::rgb_to_hsla(gr, gg, gb, 0x9e);
        let minor_col = color_picker::rgb_to_hsla(gr, gg, gb, 0x48);
        let is_dark_grid = color_picker::relative_luminance(gr, gg, gb) < 0.35;
        let label_bg = if is_dark_grid {
            rgba(0xf4f4f4e4)
        } else {
            rgba(0x060606dd)
        };
        let label_border = color_picker::rgb_to_hsla(gr, gg, gb, if is_dark_grid { 0x66 } else { 0x55 });
        let label_fg = color_picker::rgb_to_hsla(gr, gg, gb, 0xff);

        frame_box = frame_box.child(
            canvas(
                move |bounds, _, _| bounds,
                move |bounds, _, window, _cx| {
                    let ox: f32 = bounds.origin.x.into();
                    let oy: f32 = bounds.origin.y.into();
                    let w: f32 = bounds.size.width.into();
                    let h: f32 = bounds.size.height.into();
                    let actual_sx = if w > 1.0 { w / remote_w as f32 } else { sx };
                    let actual_sy = if h > 1.0 { h / remote_h as f32 } else { sy };

                    let mut x = 100u32;
                    while x < remote_w {
                        let px_x = (ox + x as f32 * actual_sx).round();
                        let col = if x.is_multiple_of(200) {
                            major_col
                        } else {
                            minor_col
                        };
                        window.paint_quad(fill(
                            Bounds::new(point(px(px_x), px(oy)), size(px(1.), px(h))),
                            col,
                        ));
                        x += 100;
                    }

                    let mut y = 100u32;
                    while y < remote_h {
                        let px_y = (oy + y as f32 * actual_sy).round();
                        let col = if y.is_multiple_of(200) {
                            major_col
                        } else {
                            minor_col
                        };
                        window.paint_quad(fill(
                            Bounds::new(point(px(ox), px(px_y)), size(px(w), px(1.))),
                            col,
                        ));
                        y += 100;
                    }
                },
            )
            .absolute()
            .inset_0(),
        );

        let step = if tf.scale_x >= 0.55 {
            100u32
        } else if tf.scale_x >= 0.28 {
            200u32
        } else {
            400u32
        };
        let mut x_lbl = step;
        while x_lbl < remote_w {
            let left_px = x_lbl as f32 * tf.scale_x + 3.0;
            frame_box = frame_box.child(
                div()
                    .absolute()
                    .top(px(3.))
                    .left(px(left_px))
                    .px(px(4.))
                    .py(px(1.))
                    .rounded(px(3.))
                    .bg(label_bg)
                    .border_1()
                    .border_color(label_border)
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(label_fg)
                    .child(x_lbl.to_string()),
            );
            x_lbl += step;
        }
        let mut y_lbl = step;
        while y_lbl < remote_h {
            let top_px = y_lbl as f32 * tf.scale_y + 3.0;
            frame_box = frame_box.child(
                div()
                    .absolute()
                    .left(px(3.))
                    .top(px(top_px))
                    .px(px(4.))
                    .py(px(1.))
                    .rounded(px(3.))
                    .bg(label_bg)
                    .border_1()
                    .border_color(label_border)
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(label_fg)
                    .child(y_lbl.to_string()),
            );
            y_lbl += step;
        }
    }

    // Saved Region & Protected No-Click Zone Overlays + Active Rubber-Band Draw Canvas
    if wb.show_overlays || is_drawing {
        let editing_region_lower = draw_mode.and_then(|dm| match &dm.target {
            ViewportDrawTarget::SavedRegion { editing_name } => {
                editing_name.as_deref().map(str::to_lowercase)
            }
            ViewportDrawTarget::ProtectedZone { .. } => None,
        });
        let editing_zone_index = draw_mode.and_then(|dm| match &dm.target {
            ViewportDrawTarget::ProtectedZone { editing_index, .. } => *editing_index,
            ViewportDrawTarget::SavedRegion { .. } => None,
        });

        let mut overlay_rects: Vec<OverlayPaintRect> = Vec::new();
        let mut label_items: Vec<(String, f32, f32, bool, bool)> = Vec::new();

        for reg in &wb.active_host_regions {
            let reg_lower = reg.name.to_lowercase();
            if editing_region_lower.as_deref() == Some(reg_lower.as_str()) {
                continue;
            }
            let Some(vis) = clip_rect_to_desktop(
                i64::from(reg.x),
                i64::from(reg.y),
                reg.width,
                reg.height,
                remote_w,
                remote_h,
            ) else {
                continue;
            };
            let highlighted = wb.hovered_overlay.as_ref().is_some_and(|h| {
                matches!(h, OverlayHighlightTarget::Region(n) if n.to_lowercase() == reg_lower)
            });
            overlay_rects.push(OverlayPaintRect {
                x: vis.x as f32,
                y: vis.y as f32,
                w: vis.width as f32,
                h: vis.height as f32,
                is_zone: false,
                highlighted,
            });
            label_items.push((
                reg.name.clone(),
                vis.x as f32,
                vis.y as f32,
                false,
                highlighted,
            ));
        }

        for (ix, zone) in wb.active_host_guardrails.protected_zones.iter().enumerate() {
            if editing_zone_index == Some(ix) {
                continue;
            }
            let Some(vis) = clip_rect_to_desktop(
                i64::from(zone.x),
                i64::from(zone.y),
                zone.width,
                zone.height,
                remote_w,
                remote_h,
            ) else {
                continue;
            };
            let highlighted = wb.hovered_overlay == Some(OverlayHighlightTarget::ProtectedZone(ix));
            overlay_rects.push(OverlayPaintRect {
                x: vis.x as f32,
                y: vis.y as f32,
                w: vis.width as f32,
                h: vis.height as f32,
                is_zone: true,
                highlighted,
            });
            label_items.push((
                zone.name.clone(),
                vis.x as f32,
                vis.y as f32,
                true,
                highlighted,
            ));
        }

        let live_draft: Option<(DraftPaintRect, ScreenRegion)> = draw_mode.and_then(|dm| {
            let is_zone = dm.target.is_protected_zone();
            if let (Some(a), Some(b)) = (dm.drag_start, dm.drag_current) {
                let max_x = i32::try_from(remote_w).unwrap_or(i32::MAX);
                let max_y = i32::try_from(remote_h).unwrap_or(i32::MAX);
                let x1 = a.0.min(b.0).clamp(0, max_x);
                let y1 = a.1.min(b.1).clamp(0, max_y);
                let x2 = a.0.max(b.0).clamp(0, max_x);
                let y2 = a.1.max(b.1).clamp(0, max_y);
                let rw = u32::try_from((x2 - x1).max(0)).unwrap_or(0);
                let rh = u32::try_from((y2 - y1).max(0)).unwrap_or(0);
                let valid = rw >= MIN_DRAW_RECT_PX && rh >= MIN_DRAW_RECT_PX;
                let reg = ScreenRegion {
                    x: u32::try_from(x1).unwrap_or(0),
                    y: u32::try_from(y1).unwrap_or(0),
                    width: rw,
                    height: rh,
                };
                Some((
                    DraftPaintRect {
                        x: reg.x as f32,
                        y: reg.y as f32,
                        w: reg.width as f32,
                        h: reg.height as f32,
                        is_zone,
                        valid,
                    },
                    reg,
                ))
            } else {
                dm.draft_rect.map(|reg| {
                    (
                        DraftPaintRect {
                            x: reg.x as f32,
                            y: reg.y as f32,
                            w: reg.width as f32,
                            h: reg.height as f32,
                            is_zone,
                            valid: true,
                        },
                        reg,
                    )
                })
            }
        });

        let draft_paint = live_draft.map(|(d, _)| d);
        let sx = tf.scale_x;
        let sy = tf.scale_y;

        if !overlay_rects.is_empty() || draft_paint.is_some() {
            frame_box = frame_box.child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |bounds, _, window, _cx| {
                        let ox: f32 = bounds.origin.x.into();
                        let oy: f32 = bounds.origin.y.into();
                        let bw: f32 = bounds.size.width.into();
                        let bh: f32 = bounds.size.height.into();
                        let actual_sx = if bw > 1.0 { bw / remote_w as f32 } else { sx };
                        let actual_sy = if bh > 1.0 { bh / remote_h as f32 } else { sy };

                        for item in &overlay_rects {
                            let x0 = (ox + item.x * actual_sx).clamp(ox, ox + bw);
                            let y0 = (oy + item.y * actual_sy).clamp(oy, oy + bh);
                            let x1 = (ox + (item.x + item.w) * actual_sx).clamp(ox, ox + bw);
                            let y1 = (oy + (item.y + item.h) * actual_sy).clamp(oy, oy + bh);
                            let rw = x1 - x0;
                            let rh = y1 - y0;
                            if rw < 1.0 || rh < 1.0 {
                                continue;
                            }
                            let (fill_col, border_col, border_w) = if item.is_zone {
                                if item.highlighted {
                                    (rgba(0xf59e0b3d), theme::amber_300(), 2.5)
                                } else {
                                    (rgba(0xf59e0b22), theme::amber_400(), 1.5)
                                }
                            } else if item.highlighted {
                                (rgba(0x38bdf838), theme::sky_300(), 2.5)
                            } else {
                                (rgba(0x38bdf820), theme::sky_border_strong(), 1.5)
                            };
                            window.paint_quad(fill(
                                Bounds::new(point(px(x0), px(y0)), size(px(rw), px(rh))),
                                fill_col,
                            ));
                            if item.is_zone {
                                let hatch_col = if item.highlighted {
                                    rgba(0xfbbf2458).into()
                                } else {
                                    rgba(0xfbbf2432).into()
                                };
                                paint_diagonal_hatch(window, x0, y0, x1, y1, 14.0, hatch_col);
                            }
                            paint_rect_outline(window, x0, y0, rw, rh, border_w, border_col);
                        }

                        if let Some(d) = draft_paint {
                            let x0 = (ox + d.x * actual_sx).clamp(ox, ox + bw);
                            let y0 = (oy + d.y * actual_sy).clamp(oy, oy + bh);
                            let x1 = (ox + (d.x + d.w) * actual_sx).clamp(ox, ox + bw);
                            let y1 = (oy + (d.y + d.h) * actual_sy).clamp(oy, oy + bh);
                            let rw = (x1 - x0).max(1.0);
                            let rh = (y1 - y0).max(1.0);
                            let (fill_col, border_col, handle_col) = if !d.valid {
                                (rgba(0xef444424), theme::rose_400(), theme::rose_300())
                            } else if d.is_zone {
                                (rgba(0xf59e0b33), theme::amber_400(), theme::amber_200())
                            } else {
                                (rgba(0x38bdf830), theme::sky_400(), theme::sky_200())
                            };
                            window.paint_quad(fill(
                                Bounds::new(point(px(x0), px(y0)), size(px(rw), px(rh))),
                                fill_col,
                            ));
                            if d.is_zone && d.valid {
                                paint_diagonal_hatch(
                                    window,
                                    x0,
                                    y0,
                                    x0 + rw,
                                    y0 + rh,
                                    14.0,
                                    rgba(0xfbbf244a).into(),
                                );
                            }
                            paint_rect_outline(window, x0, y0, rw, rh, 2.0, border_col);
                            // Crisp 6×6 corner handles on the active rubber-band / draft rectangle
                            if d.valid && rw >= 12.0 && rh >= 12.0 {
                                let hs = 6.0;
                                let corners = [
                                    (x0 - hs * 0.5, y0 - hs * 0.5),
                                    (x0 + rw - hs * 0.5, y0 - hs * 0.5),
                                    (x0 - hs * 0.5, y0 + rh - hs * 0.5),
                                    (x0 + rw - hs * 0.5, y0 + rh - hs * 0.5),
                                ];
                                for (cx_h, cy_h) in corners {
                                    let hx = cx_h.clamp(ox, (ox + bw - hs).max(ox));
                                    let hy = cy_h.clamp(oy, (oy + bh - hs).max(oy));
                                    window.paint_quad(fill(
                                        Bounds::new(point(px(hx), px(hy)), size(px(hs), px(hs))),
                                        handle_col,
                                    ));
                                }
                            }
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        }

        // Non-interactive clamped corner labels for saved regions & protected zones
        for (name, rx, ry, is_zone, highlighted) in label_items {
            let left_px = (rx * tf.scale_x + 4.0).clamp(4.0, (tf.draw_w - 96.0).max(4.0));
            let top_px = (ry * tf.scale_y + 4.0).clamp(4.0, (tf.draw_h - 24.0).max(4.0));
            let label_max_w = (tf.draw_w - left_px - 4.0).clamp(48.0, 176.0);
            let (bg_col, border_col, fg_col) = if is_zone {
                (
                    theme::amber_bg_dark(),
                    if highlighted {
                        theme::amber_300()
                    } else {
                        theme::amber_border()
                    },
                    theme::amber_200(),
                )
            } else {
                (
                    theme::sky_bg_dark(),
                    if highlighted {
                        theme::sky_300()
                    } else {
                        theme::sky_border()
                    },
                    theme::sky_200(),
                )
            };
            let display_text = if is_zone {
                format!("⊘ {name}")
            } else {
                name
            };
            frame_box = frame_box.child(
                div()
                    .absolute()
                    .left(px(left_px))
                    .top(px(top_px))
                    .flex()
                    .child(
                        div()
                            .max_w(px(label_max_w))
                            .truncate()
                            .px(px(5.))
                            .py(px(1.5))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(bg_col)
                            .border_1()
                            .border_color(border_col)
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_2XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(fg_col)
                            .child(display_text),
                    ),
            );
        }

        // Live dimension readout badge tucked next to the active draft/rubber-band rectangle
        if let Some((d, reg)) = live_draft {
            let raw_left = d.x * tf.scale_x + 4.0;
            let raw_top = if d.y * tf.scale_y >= 26.0 {
                d.y * tf.scale_y - 24.0
            } else {
                d.y * tf.scale_y + 4.0
            };
            let left_px = raw_left.clamp(4.0, (tf.draw_w - 168.0).max(4.0));
            let top_px = raw_top.clamp(4.0, (tf.draw_h - 24.0).max(4.0));
            let (bg_col, border_col, fg_col) = if !d.valid {
                (rgba(0x1f0c0ff0).into(), theme::rose_border(), theme::rose_200())
            } else if d.is_zone {
                (theme::amber_bg_dark(), theme::amber_border_strong(), theme::amber_200())
            } else {
                (theme::sky_bg_dark(), theme::sky_border_strong(), theme::sky_200())
            };
            frame_box = frame_box.child(
                div()
                    .absolute()
                    .left(px(left_px))
                    .top(px(top_px))
                    .whitespace_nowrap()
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(theme::RADIUS_XS))
                    .bg(bg_col)
                    .border_1()
                    .border_color(border_col)
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_2XS))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(fg_col)
                    .child(format!(
                        "{}×{} @ ({},{})",
                        reg.width, reg.height, reg.x, reg.y
                    )),
            );
        }
    }

    // AI Cursor Reticle & Drag Path Overlay
    if let Some(ref cur) = wb.agent_cursor {
        let cx_px = cur.x as f32 * tf.scale_x;
        let cy_px = cur.y as f32 * tf.scale_y;
        let drag_from = cur
            .from_x
            .zip(cur.from_y)
            .map(|(fx, fy)| (fx as f32 * tf.scale_x, fy as f32 * tf.scale_y));

        if let Some((fx_px, fy_px)) = drag_from {
            frame_box = frame_box.child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |bounds, _, window, _cx| {
                        let ox: f32 = bounds.origin.x.into();
                        let oy: f32 = bounds.origin.y.into();
                        let mut pb = PathBuilder::stroke(px(2.));
                        pb.move_to(point(px(ox + fx_px), px(oy + fy_px)));
                        pb.line_to(point(px(ox + cx_px), px(oy + cy_px)));
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, rgba(0xecececcc));
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        }

        let (reticle_bg, reticle_border) = if cur.action == "right_click" {
            (theme::amber_bg(), theme::amber_400())
        } else {
            (theme::signal_live_bg(), theme::signal_live())
        };
        let label_text = if cur.label.is_empty() {
            cur.action.clone()
        } else {
            cur.label.clone()
        };

        let flip_left = cx_px > (tf.draw_w - 150.0).max(160.0);
        let top_clamped = (cy_px - 14.0).clamp(4.0, (tf.draw_h - 32.0).max(4.0));
        let left_clamped = (cx_px - 14.0).clamp(4.0, (tf.draw_w - 32.0).max(4.0));
        let right_clamped = (tf.draw_w - cx_px - 14.0).clamp(4.0, (tf.draw_w - 32.0).max(4.0));

        let reticle_dot = div()
            .size(px(28.))
            .flex_none()
            .rounded_full()
            .bg(reticle_bg)
            .border_2()
            .border_color(reticle_border)
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(6.)).rounded_full().bg(theme::text_white()));

        let reticle_lbl = (!label_text.is_empty()).then(|| {
            div()
                .max_w(px(140.))
                .truncate()
                .px(px(6.))
                .py(px(2.))
                .rounded(px(theme::RADIUS_SM))
                .bg(rgba(0x0e0e0eef))
                .border_1()
                .border_color(theme::border_strong())
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_2XS))
                .text_color(theme::text_primary())
                .child(label_text)
        });

        let reticle_row = if flip_left {
            div()
                .absolute()
                .right(px(right_clamped))
                .top(px(top_clamped))
                .flex()
                .items_center()
                .gap(px(6.))
                .children(reticle_lbl)
                .child(reticle_dot)
        } else {
            div()
                .absolute()
                .left(px(left_clamped))
                .top(px(top_clamped))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(reticle_dot)
                .children(reticle_lbl)
        };
        frame_box = frame_box.child(reticle_row);
    }

    // Isolated RemoteCursorView entity — renders custom/extended remote cursors (diagonal resize,
    // 4-way move, custom app shapes) at zero-lag client coordinates without repainting Workbench.
    frame_box = frame_box.child(
        div()
            .absolute()
            .inset_0()
            .child(wb.remote_cursor_view.clone()),
    );

    // Wrap frame box:
    // - Side-by-Side multi-monitor stage when 2+ monitors are active simultaneously
    // - `Native` (1:1): safe centering ONLY when remote fits inside stage (prevents Taffy negative scroll clipping!)
    // - `Fill`: direct full-size container
    // - `Fit`: centered stage
    let desktop_content = if wb.is_side_by_side_active(info) {
        render_side_by_side_stage(wb, info, stage_w, stage_h, window, cx)
    } else {
        match wb.scale_mode {
            ScaleMode::Native => {
                let center_x = (remote_w as f32) <= stage_w;
                let center_y = (remote_h as f32) <= stage_h;
                div()
                    .id("viewport-native-scroll")
                    .size_full()
                    .overflow_scrollbar()
                    .child(
                        div()
                            .min_w_full()
                            .min_h_full()
                            .flex()
                            .when(center_x, |d| d.justify_center())
                            .when(!center_x, |d| d.justify_start())
                            .when(center_y, |d| d.items_center())
                            .when(!center_y, |d| d.items_start())
                            .child(frame_box),
                    )
                    .into_any_element()
            }
            ScaleMode::Fill => div().size_full().flex().child(frame_box).into_any_element(),
            ScaleMode::Fit => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(frame_box)
                .into_any_element(),
        }
    };

    // Focus status telemetry label
    let (focus_dot, focus_text, focus_col) = if let Some(dm) = draw_mode {
        if dm.target.is_protected_zone() {
            (theme::amber_400(), "Drawing Protected Zone", theme::amber_300())
        } else {
            (theme::sky_400(), "Drawing Saved Region", theme::sky_300())
        }
    } else if info.control_mode == ControlMode::Watch {
        (theme::amber_400(), "Watch Only", theme::amber_300())
    } else if running_agent.is_some() {
        (theme::signal_live(), "AI Driving", theme::signal_live_text())
    } else if is_focused {
        (theme::text_white(), "Remote Focus", theme::text_primary())
    } else {
        (theme::text_dim(), "Click Canvas to Type", theme::text_muted())
    };

    let sb_measure = stage_bounds_cell.clone();
    let draw_hud_state = info.connected.then(|| wb.viewport_draw.clone()).flatten();
    let canvas_rel_top = wb
        .viewport_canvas_bounds
        .get()
        .zip(stage_bounds_cell.get())
        .map(|(cb, sb)| {
            let cy: f32 = cb.origin.y.into();
            let sy: f32 = sb.origin.y.into();
            cy - sy
        })
        .unwrap_or(tf.offset_y);

    div()
        .id("viewport-stage")
        .key_context("RemoteViewport")
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme::bg_stage())
        .overflow_hidden()
        .track_focus(&wb.viewport_focus)
        // Allow initiating Draw Mode drags smoothly even from the Fit-mode letterbox margins
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                if this.viewport_draw.is_some()
                    && let Some(cb) = cb_stage_down.get()
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                {
                    this.begin_viewport_draw_drag(rx, ry, window, cx);
                    cx.stop_propagation();
                }
            }),
        )
        .on_mouse_move(cx.listener(move |this, evt: &MouseMoveEvent, window, cx| {
            if !this.is_viewport_draw_dragging() {
                return;
            }
            let Some(cb) = cb_stage_move.get() else {
                return;
            };
            if evt.dragging() {
                if let Some((rx, ry)) =
                    map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                {
                    this.update_viewport_draw_drag(rx, ry, cx);
                }
            } else {
                let end =
                    map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h);
                this.finish_viewport_draw_drag(end, remote_w, remote_h, window, cx);
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseUpEvent, window, cx| {
                if !this.is_viewport_draw_dragging() {
                    return;
                }
                let end = cb_stage_up.get().and_then(|cb| {
                    map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                });
                this.finish_viewport_draw_drag(end, remote_w, remote_h, window, cx);
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseUpEvent, window, cx| {
                if this.is_viewport_draw_dragging() {
                    let end = cb_stage_up_out.get().and_then(|cb| {
                        map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                    });
                    this.finish_viewport_draw_drag(end, remote_w, remote_h, window, cx);
                }
            }),
        )
        .on_action(cx.listener(|this, _: &ViewportTab, _, cx| {
            this.handle_viewport_tab(false, cx);
        }))
        .on_action(cx.listener(|this, _: &ViewportShiftTab, _, cx| {
            this.handle_viewport_tab(true, cx);
        }))
        .on_key_down(cx.listener(|this, evt, window, cx| {
            this.handle_viewport_key_down(evt, window, cx);
        }))
        .on_key_up(cx.listener(|this, evt, _, cx| {
            this.handle_viewport_key_up(evt, cx);
        }))
        .on_modifiers_changed(cx.listener(|this, evt, _, cx| {
            this.handle_modifiers_changed(evt, cx);
        }))
        .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
            this.stage_dropped_files(paths.paths(), cx);
        }))
        .drag_over::<gpui::ExternalPaths>(|style, _, _, _| {
            style
                .border_2()
                .border_color(theme::text_white())
                .bg(rgba(0xffffff12))
        })
        // Measure outer stage bounds & trigger immediate refresh when window/sidebar size changes
        .child(
            canvas(
                move |bounds, window, _cx| {
                    let prev_size = sb_measure.get().map(|b| b.size);
                    sb_measure.set(Some(bounds));
                    if prev_size != Some(bounds.size) {
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        // Main remote desktop surface
        .child(desktop_content)
        // ---------------- WAITING FOR FIRST GRAPHICAL FRAME OVERLAY ----------------
        .when(info.connected && !info.headless_ready, |stage| {
            stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(460.))
                            .px(px(14.))
                            .py(px(9.))
                            .rounded(px(theme::RADIUS_MD))
                            .bg(rgba(0x0e0e0ef0))
                            .border_1()
                            .border_color(theme::border_hairline())
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                Icon::new(IconName::LoaderCircle)
                                    .size(px(16.))
                                    .text_color(theme::text_primary())
                                    .flex_none(),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::TEXT_SM))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child(format!(
                                        "Connected to {} — awaiting first frame…",
                                        info.host_name
                                    )),
                            ),
                    ),
            )
        })
        // ---------------- AUTO-RECONNECT HUD OVERLAY ----------------
        .when_some(
            (!info.connected).then_some(info.reconnect.as_ref()).flatten(),
            |stage, rec| {
                let now_ms = chrono::Utc::now().timestamp_millis();
                let countdown =
                    format_reconnect_countdown(rec.next_retry_at_ms, now_ms, is_connecting);
                let detail = rec
                    .last_error
                    .as_deref()
                    .or(last_error.as_deref())
                    .unwrap_or("Connection interrupted — waiting for host to come back online.")
                    .to_string();
            stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x060606dc))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(430.))
                            .max_w_full()
                            .rounded(px(theme::RADIUS_MD))
                            .bg(theme::bg_topbar())
                            .border_1()
                            .border_color(theme::amber_border())
                            .p_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .child(
                                Icon::new(IconName::LoaderCircle)
                                    .size(px(26.))
                                    .text_color(theme::amber_400()),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_center()
                                    .text_size(px(theme::TEXT_LG))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .child(format!("Reconnecting to {}…", info.host_name)),
                            )
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(3.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::amber_bg())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::amber_300())
                                    .child(format!(
                                        "Attempt {} of {} · {countdown}",
                                        rec.attempt, rec.max_attempts
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .max_h(px(96.))
                                    .overflow_hidden()
                                    .text_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_muted())
                                    .child(detail),
                            )
                            .child(
                                div()
                                    .pt_2()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("vp-retry-now")
                                            .h(px(32.))
                                            .px(px(13.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::btn_primary_bg())
                                            .border_1()
                                            .border_color(theme::btn_primary_border())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(theme::TEXT_SM))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_white())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::btn_primary_hover())
                                                    .border_color(theme::btn_primary_border_hover())
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.reconnect_active_session(window, cx);
                                            }))
                                            .child("Retry Now"),
                                    )
                                    .child(
                                        div()
                                            .id("vp-cancel-reconnect")
                                            .h(px(32.))
                                            .px(px(12.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::rose_bg())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(theme::TEXT_SM))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::rose_300())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(rgba(0xef444438))
                                                    .text_color(theme::rose_200())
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.cancel_active_auto_reconnect(cx);
                                            }))
                                            .child("Cancel"),
                                    )
                                    .child(
                                        div()
                                            .id("vp-reconnect-mc")
                                            .h(px(32.))
                                            .px(px(12.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_pill())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(theme::TEXT_SM))
                                            .text_color(theme::text_secondary())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.detach_session(window, cx);
                                            }))
                                            .child("Mission Control"),
                                    ),
                            ),
                    ),
            )
        })
        // ---------------- CONNECTING OVERLAY ----------------
        .when(is_connecting && !info.connected && info.reconnect.is_none(), |stage| {
            stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x060606dc))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(360.))
                            .max_w_full()
                            .rounded(px(theme::RADIUS_MD))
                            .bg(theme::bg_topbar())
                            .border_1()
                            .border_color(theme::border_hairline())
                            .p_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .child(
                                Icon::new(IconName::LoaderCircle)
                                    .size(px(26.))
                                    .text_color(theme::text_primary()),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_center()
                                    .text_size(px(theme::TEXT_BASE))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .child(format!("Connecting to {}…", info.host_name)),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_muted())
                                    .child(match info.protocol {
                                        HostProtocol::Native => {
                                            "Establishing encrypted VersyxDesk Native (TLS 1.3) stream"
                                        }
                                        HostProtocol::Vnc => "Negotiating direct RFB/VNC handshake",
                                        HostProtocol::Rdp => {
                                            "Negotiating direct RDP (TLS / CredSSP) handshake"
                                        }
                                        HostProtocol::Sandbox => {
                                            "Initialising built-in Windows 11 Sandbox"
                                        }
                                    }),
                            ),
                    ),
            )
        })
        // ---------------- DISCONNECTED / ERROR OVERLAY ----------------
        .when(!is_connecting && !info.connected && info.reconnect.is_none(), |stage| {
            let err_msg = last_error.unwrap_or_else(|| {
                "Connection closed or host unreachable. Check hostname, port, and credentials."
                    .to_string()
            });
            stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x060606e2))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(410.))
                            .max_w_full()
                            .rounded(px(theme::RADIUS_MD))
                            .bg(theme::bg_topbar())
                            .border_1()
                            .border_color(theme::rose_border())
                            .p_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(26.))
                                    .text_color(theme::rose_400()),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_LG))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .child("Session Disconnected"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .max_h(px(140.))
                                    .overflow_hidden()
                                    .text_center()
                                    .text_size(px(theme::TEXT_SM))
                                    .text_color(theme::text_secondary())
                                    .child(err_msg),
                            )
                            .child(
                                div()
                                    .pt_2()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("vp-reconnect")
                                            .h(px(32.))
                                            .px(px(14.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::btn_primary_bg())
                                            .border_1()
                                            .border_color(theme::btn_primary_border())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(theme::TEXT_SM))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_white())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::btn_primary_hover())
                                                    .border_color(theme::btn_primary_border_hover())
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.reconnect_active_session(window, cx);
                                            }))
                                            .child("Reconnect"),
                                    )
                                    .child(
                                        div()
                                            .id("vp-back-mc")
                                            .h(px(32.))
                                            .px(px(12.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_pill())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(theme::TEXT_SM))
                                            .text_color(theme::text_secondary())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.detach_session(window, cx);
                                            }))
                                            .child("Mission Control"),
                                    ),
                            ),
                    ),
            )
        })
        // ---------------- BOTTOM-LEFT INPUT FOCUS + LIVE COORDS ----------------
        // Pure click-through translucent status HUD (no cursor override or occlusion so Fill-mode
        // bottom-left remote clicks like Windows Start still pass through with a single cursor).
        .child(
            div()
                .absolute()
                .left(px(12.))
                .bottom(px(12.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(9.))
                        .py(px(3.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(rgba(0x0e0e0ee8))
                        .border_1()
                        .border_color(theme::border_hairline())
                        .child(div().size(px(6.)).rounded_full().bg(focus_dot))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(focus_col)
                                .child(focus_text),
                        ),
                )
                .child(wb.hover_coords_view.clone()),
        )
        // ---------------- PRIORITY SINGLE BOTTOM-RIGHT/CENTER ACTION BANNER ----------------
        // Priority order: Co-Pilot Approval > External MCP Approval > AI Active (eliminates stacking
        // collisions and stays clear of bottom-left focus/coords pills!)
        .when(
            awaiting_agent.is_some() || pending_mcp.is_some() || running_agent.is_some(),
            |stage| {
                let banner = if let Some(run) = awaiting_agent {
                    let pending_step_id = run.pending_approval_step_id.clone().unwrap_or_default();
                    let pending_step_id_rej = pending_step_id.clone();
                    let pending_desc = run
                        .steps
                        .iter()
                        .find(|s| s.id == pending_step_id)
                        .and_then(|s| s.action_summary.clone().or_else(|| s.thought.clone()))
                        .unwrap_or_else(|| "Pending desktop action".to_string());
                    div()
                        .max_w(px(560.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(theme::RADIUS_MD))
                        .bg(theme::amber_bg_dark())
                        .border_1()
                        .border_color(theme::amber_border())
                        .shadow_lg()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            Icon::new(IconName::TriangleAlert)
                                .size(px(15.))
                                .text_color(theme::amber_400())
                                .flex_none(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::amber_300())
                                        .child("CO-PILOT APPROVAL REQUIRED"),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .text_color(theme::text_primary())
                                        .child(pending_desc),
                                ),
                        )
                        .child(
                            div()
                                .id("vp-approve-agent")
                                .flex_none()
                                .px(px(11.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::signal_live_bg())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::signal_live_text())
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0x22c55e33)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = AGENT_RUNNER.resolve_approval(&pending_step_id, true);
                                    this.refresh_all_snapshots(cx);
                                }))
                                .child("Approve"),
                        )
                        .child(
                            div()
                                .id("vp-reject-agent")
                                .flex_none()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::rose_bg())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::rose_300())
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xef444438)).text_color(theme::rose_200()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ =
                                        AGENT_RUNNER.resolve_approval(&pending_step_id_rej, false);
                                    this.refresh_all_snapshots(cx);
                                }))
                                .child("Reject"),
                        )
                        .into_any_element()
                } else if let Some(rec) = pending_mcp {
                    let aid = rec.id.clone();
                    let aid_deny = rec.id.clone();
                    let desc = format!("{} — {}", rec.tool, rec.label);
                    div()
                        .max_w(px(560.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(theme::RADIUS_MD))
                        .bg(theme::amber_bg_dark())
                        .border_1()
                        .border_color(theme::amber_border())
                        .shadow_lg()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::amber_300())
                                        .child("EXTERNAL MCP ACTION PENDING"),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .text_color(theme::text_primary())
                                        .child(desc),
                                ),
                        )
                        .child(
                            div()
                                .id("vp-approve-mcp")
                                .flex_none()
                                .px(px(11.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::signal_live_bg())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::signal_live_text())
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0x22c55e33)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(ref s) = this.active_session {
                                        let _ = s.resolve_mcp_approval(&aid, true);
                                        this.refresh_all_snapshots(cx);
                                    }
                                }))
                                .child("Approve"),
                        )
                        .child(
                            div()
                                .id("vp-deny-mcp")
                                .flex_none()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::rose_bg())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::rose_300())
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xef444438)).text_color(theme::rose_200()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(ref s) = this.active_session {
                                        let _ = s.resolve_mcp_approval(&aid_deny, false);
                                        this.refresh_all_snapshots(cx);
                                    }
                                }))
                                .child("Deny"),
                        )
                        .into_any_element()
                } else {
                    let run = running_agent.expect("checked above");
                    let step_txt = format!("AI Active · Step {}/{}", run.steps.len(), run.max_steps);
                    div()
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(theme::RADIUS_MD))
                        .bg(rgba(0x0e0e0ef2))
                        .border_1()
                        .border_color(theme::signal_live_border())
                        .shadow_lg()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(div().size(px(7.)).rounded_full().bg(theme::signal_live()))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_primary())
                                .child(step_txt),
                        )
                        .child(
                            div()
                                .id("vp-takeover")
                                .flex_none()
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::rose_bg())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::rose_300())
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xef444438)).text_color(theme::rose_200()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    AGENT_RUNNER.stop_run();
                                    this.show_toast("Agent stopped — human takeover", "warning", cx);
                                    this.refresh_all_snapshots(cx);
                                }))
                                .child("Take Over (Esc)"),
                        )
                        .into_any_element()
                };

                stage.child(
                    div()
                        .id("vp-action-banner")
                        .absolute()
                        .bottom(px(12.))
                        .right(px(12.))
                        .occlude()
                        .cursor_default()
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            if *hovered {
                                this.update_remote_cursor_local_pos(None, cx);
                            }
                        }))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                        .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                        .child(banner),
                )
            },
        )
        // ---------------- FLOATING INTERACTIVE DRAW MODE HUD BAR ----------------
        .when_some(draw_hud_state, |stage, dm| {
            let is_zone = dm.target.is_protected_zone();
            let is_editing = dm.target.is_editing();
            let is_dragging = dm.drag_start.is_some();
            let (accent_dot, badge_bg, badge_border, badge_fg, save_bg, save_hover, save_fg) =
                if is_zone {
                    (
                        theme::amber_400(),
                        theme::amber_bg(),
                        theme::amber_border(),
                        theme::amber_200(),
                        theme::amber_bg(),
                        rgba(0xf59e0b3a),
                        theme::amber_200(),
                    )
                } else {
                    (
                        theme::sky_400(),
                        theme::sky_bg(),
                        theme::sky_border(),
                        theme::sky_200(),
                        theme::sky_bg(),
                        rgba(0x38bdf83a),
                        theme::sky_200(),
                    )
                };

            let dock_bottom = !is_dragging
                && dm
                    .draft_rect
                    .is_some_and(|r| (canvas_rel_top + r.y as f32 * tf.scale_y) < 84.0);
            let show_hud_coords = stage_w >= 580.0;

            let badge_label = match (is_zone, is_editing) {
                (false, false) => "DRAW REGION",
                (false, true) => "EDIT REGION",
                (true, false) => "DRAW ZONE",
                (true, true) => "EDIT ZONE",
            };

            let hud_card = if !is_dragging && let Some(rect) = dm.draft_rect {
                div()
                    .id("vp-draw-hud-draft")
                    .occlude()
                    .cursor_default()
                    .max_w(px((stage_w - 24.0).clamp(240.0, 660.0)))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(theme::RADIUS_MD))
                    .bg(rgba(0x0e0e0ef5))
                    .border_1()
                    .border_color(badge_border)
                    .shadow_lg()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(badge_bg)
                            .border_1()
                            .border_color(badge_border)
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(div().size(px(5.5)).rounded_full().bg(accent_dot))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(badge_fg)
                                    .child(badge_label),
                            ),
                    )
                    .when(show_hud_coords, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_muted())
                                .child(format!(
                                    "{}×{} @ ({},{})",
                                    rect.width, rect.height, rect.x, rect.y
                                )),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(110.))
                            .max_w(px(200.))
                            .child(theme::styled_compact_input(&wb.draw_name_input)),
                    )
                    .child(
                        div()
                            .id("vp-draw-save")
                            .flex_none()
                            .h(px(30.))
                            .px(px(11.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(save_bg)
                            .border_1()
                            .border_color(badge_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(save_fg)
                            .cursor_pointer()
                            .hover(move |s| s.bg(save_hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.commit_viewport_draw(window, cx);
                            }))
                            .child("Save"),
                    )
                    .child(
                        div()
                            .id("vp-draw-redraw")
                            .flex_none()
                            .h(px(30.))
                            .px(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.reset_viewport_draw_rect(window, cx);
                            }))
                            .child("Redraw"),
                    )
                    .child(
                        div()
                            .id("vp-draw-cancel")
                            .flex_none()
                            .size(px(28.))
                            .rounded(px(theme::RADIUS_SM))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_hover()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.cancel_viewport_draw(window, cx);
                            }))
                            .child(
                                Icon::new(IconName::Close)
                                    .size(px(13.))
                                    .text_color(theme::text_muted()),
                            ),
                    )
                    .into_any_element()
            } else {
                let prompt_text = if is_dragging {
                    "Release mouse to set bounds — Esc to cancel"
                } else if is_zone {
                    "Click & drag on the desktop to define a Protected No-Click Zone"
                } else {
                    "Click & drag on the desktop to define a Saved Region"
                };
                div()
                    .id("vp-draw-hud-prompt")
                    .cursor_default()
                    .max_w_full()
                    .px(px(11.))
                    .py(px(6.))
                    .rounded(px(theme::RADIUS_MD))
                    .bg(rgba(0x0e0e0ef2))
                    .border_1()
                    .border_color(badge_border)
                    .shadow_lg()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .when(!is_dragging, |el| {
                        el.on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                            .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    })
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    .child(div().flex_none().size(px(6.5)).rounded_full().bg(accent_dot))
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_2XS))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(badge_fg)
                            .child(badge_label),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::text_secondary())
                            .child(prompt_text),
                    )
                    .child(
                        div()
                            .id("vp-draw-cancel-hint")
                            .flex_none()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_pill())
                            .text_size(px(theme::TEXT_2XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_pill_hover()).text_color(theme::text_white()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.cancel_viewport_draw(window, cx);
                            }))
                            .child("Cancel (Esc)"),
                    )
                    .into_any_element()
            };

            let top_offset = if window.is_fullscreen() && wb.is_fullscreen_pill_shown() {
                50.
            } else {
                12.
            };
            stage.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .when(dock_bottom, |d| d.bottom(px(52.)))
                    .when(!dock_bottom, |d| d.top(px(top_offset)))
                    .flex()
                    .justify_center()
                    .px(px(12.))
                    .child(hud_card),
            )
        })
        // ---------------- FULLSCREEN AUTO-HIDING TOP-CENTER FLOATING PILL ----------------
        .when(window.is_fullscreen(), |stage| {
            if wb.is_fullscreen_pill_shown() {
                let grab_on = wb.keyboard_grab_enabled;
                let grab_armed = wb.is_keyboard_grab_armed(window);
                let esc_badge = wb.keyboard_grab_escape_chord.short_badge();
                let esc_full = wb.keyboard_grab_escape_chord.label();
                let status_dot = if !info.connected {
                    theme::rose_400()
                } else if info.control_mode == ControlMode::Watch {
                    theme::amber_400()
                } else {
                    theme::signal_live()
                };
                let pinned = wb.fullscreen_pill_pinned;
                let show_sidebar = wb.show_sidebar;
                let scale_label = match wb.scale_mode {
                    ScaleMode::Fit => "Fit",
                    ScaleMode::Fill => "Fill",
                    ScaleMode::Native => "1:1",
                };
                let multi_mon_label = (info.remote_monitors.len() > 1).then(|| {
                    let cur_num = info
                        .remote_monitors
                        .iter()
                        .position(|m| m.index == info.active_monitor_index)
                        .map(|i| i + 1)
                        .unwrap_or(1);
                    format!("Disp {}/{}", cur_num, info.remote_monitors.len())
                });

                let is_draw_dragging = wb.is_viewport_draw_dragging();
                let show_esc_badge = stage_w >= 640.0;
                let pill_max_w = (stage_w - 16.0).max(240.0);

                // Non-occluding top-edge hover bridge (`pt(8.)`) eliminates the 0..8px Fitts's-Law
                // gap so parking the pointer at y = 0 keeps the pill open seamlessly, while only
                // the inner pill card carries `.occlude()`.
                stage.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .px(px(8.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id("vp-fullscreen-pill-bridge")
                                .pt(px(8.))
                                .max_w_full()
                                .flex()
                                .justify_center()
                                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                    this.on_fullscreen_pill_hover(*hovered, cx);
                                }))
                                .child(
                                    div()
                                        .id("vp-fullscreen-pill")
                                        .max_w(px(pill_max_w))
                                        .min_w_0()
                                        .overflow_hidden()
                                        .h(px(32.))
                                        .px(px(9.))
                                        .rounded(px(theme::RADIUS_MD))
                                        .bg(rgba(0x0c0c0cf2))
                                        .border_1()
                                        .border_color(theme::border_strong())
                                        .shadow_lg()
                                        .occlude()
                                        .cursor_default()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_mouse_down(MouseButton::Middle, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_mouse_down(MouseButton::Right, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .when(!is_draw_dragging, |el| {
                                            el.on_mouse_up(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_mouse_up(MouseButton::Middle, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_mouse_up(MouseButton::Right, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                        })
                                        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        // Host identity + live status dot
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(6.5))
                                                .rounded_full()
                                                .bg(status_dot),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .max_w(px(150.))
                                                .truncate()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_primary())
                                                .child(info.host_name.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .w(px(1.))
                                                .h(px(14.))
                                                .bg(theme::border_subtle()),
                                        )
                                        // Keyboard Grab toggle + Escape chord badge
                                        .child(
                                            div()
                                                .id("fsp-grab")
                                                .flex_none()
                                                .h(px(22.))
                                                .px(px(7.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if grab_armed {
                                                    theme::signal_live_bg()
                                                } else if grab_on {
                                                    theme::bg_selected()
                                                } else {
                                                    theme::bg_pill()
                                                })
                                                .border_1()
                                                .border_color(if grab_armed {
                                                    theme::signal_live_border()
                                                } else {
                                                    theme::border_subtle()
                                                })
                                                .flex()
                                                .items_center()
                                                .gap(px(5.))
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    if grab_armed {
                                                        s
                                                    } else {
                                                        s.bg(theme::bg_pill_hover())
                                                    }
                                                })
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(if grab_on {
                                                        format!(
                                                            "Keyboard Grab active — release with {esc_full} or click"
                                                        )
                                                    } else {
                                                        format!(
                                                            "Grab All Keys (Alt+Tab, Win+*) — escape with {esc_full}"
                                                        )
                                                    })
                                                    .build(window, cx)
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_keyboard_grab(window, cx);
                                                }))
                                                .child(
                                                    Icon::new(VersyxIcon::Keyboard)
                                                        .size(px(11.5))
                                                        .text_color(if grab_armed {
                                                            theme::signal_live()
                                                        } else if grab_on {
                                                            theme::text_white()
                                                        } else {
                                                            theme::text_muted()
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(if grab_armed {
                                                            theme::signal_live_text()
                                                        } else if grab_on {
                                                            theme::text_white()
                                                        } else {
                                                            theme::text_secondary()
                                                        })
                                                        .child(if grab_on {
                                                            "Grabbed"
                                                        } else {
                                                            "Grab"
                                                        }),
                                                )
                                                .when(show_esc_badge, |btn| {
                                                    btn.child(
                                                        div()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(theme::text_dim())
                                                            .child(esc_badge),
                                                    )
                                                }),
                                        )
                                        // Quick Monitor cycle (only when >1 monitor)
                                        .when_some(multi_mon_label, |row, mon_lbl| {
                                            row.child(
                                                div()
                                                    .id("fsp-monitor")
                                                    .flex_none()
                                                    .h(px(22.))
                                                    .px(px(7.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::bg_pill())
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::text_secondary())
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(theme::bg_pill_hover())
                                                            .text_color(theme::text_white())
                                                    })
                                                    .tooltip(|window, cx| {
                                                        Tooltip::new(
                                                            "Switch active remote monitor",
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        this.cycle_active_monitor(window, cx);
                                                    }))
                                                    .child(mon_lbl),
                                            )
                                        })
                                        // Fit / Fill quick toggle
                                        .child(
                                            div()
                                                .id("fsp-scale")
                                                .flex_none()
                                                .h(px(22.))
                                                .px(px(7.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::bg_pill())
                                                .border_1()
                                                .border_color(theme::border_subtle())
                                                .flex()
                                                .items_center()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_secondary())
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::bg_pill_hover())
                                                        .text_color(theme::text_white())
                                                })
                                                .tooltip(|window, cx| {
                                                    Tooltip::new("Toggle Fit / Fill scaling")
                                                        .build(window, cx)
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.scale_mode = match this.scale_mode {
                                                        ScaleMode::Fill => ScaleMode::Fit,
                                                        ScaleMode::Fit | ScaleMode::Native => {
                                                            ScaleMode::Fill
                                                        }
                                                    };
                                                    this.restore_viewport_focus_if_unblocked(
                                                        window,
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(scale_label),
                                        )
                                        // Sidebar toggle
                                        .child(
                                            div()
                                                .id("fsp-sidebar")
                                                .flex_none()
                                                .size(px(22.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if show_sidebar {
                                                    theme::bg_selected()
                                                } else {
                                                    rgba(0x00000000).into()
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(if show_sidebar {
                                                        "Hide AI sidebar"
                                                    } else {
                                                        "Show AI sidebar"
                                                    })
                                                    .build(window, cx)
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.show_sidebar = !this.show_sidebar;
                                                    if !this.show_sidebar {
                                                        this.hovered_overlay = None;
                                                        this.restore_viewport_focus_if_unblocked(
                                                            window,
                                                        );
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(
                                                    Icon::new(IconName::Bot)
                                                        .size(px(12.))
                                                        .text_color(if show_sidebar {
                                                            theme::text_white()
                                                        } else {
                                                            theme::text_muted()
                                                        }),
                                                ),
                                        )
                                        // Pin pill toggle
                                        .child(
                                            div()
                                                .id("fsp-pin")
                                                .flex_none()
                                                .size(px(22.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if pinned {
                                                    theme::bg_selected()
                                                } else {
                                                    rgba(0x00000000).into()
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(if pinned {
                                                        "Unpin floating toolbar (auto-hide)"
                                                    } else {
                                                        "Pin floating toolbar"
                                                    })
                                                    .build(window, cx)
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_fullscreen_pill_pinned(window, cx);
                                                }))
                                                .child(
                                                    Icon::new(if pinned {
                                                        VersyxIcon::Pin
                                                    } else {
                                                        VersyxIcon::PinOff
                                                    })
                                                    .size(px(11.5))
                                                    .text_color(if pinned {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_muted()
                                                    }),
                                                ),
                                        )
                                        // Exit Fullscreen
                                        .child(
                                            div()
                                                .id("fsp-exit")
                                                .flex_none()
                                                .h(px(22.))
                                                .px(px(7.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::bg_pill())
                                                .border_1()
                                                .border_color(theme::border_subtle())
                                                .flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .text_size(px(theme::TEXT_2XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_secondary())
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::bg_pill_hover())
                                                        .text_color(theme::text_white())
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_fullscreen_mode(window, cx);
                                                }))
                                                .child(Icon::new(IconName::Minimize).size(px(11.)))
                                                .child("Exit"),
                                        ),
                                ),
                        ),
                )
            } else {
                // Non-occluding 6px x 360px top-center hover hotzone (leaves remote browser tabs
                // completely unobstructed and clickable while revealing the floating pill on hover).
                stage.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id("vp-fullscreen-hotzone")
                                .w(px(360.))
                                .h(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                    if *hovered {
                                        this.on_fullscreen_pill_hotzone_hover(cx);
                                    }
                                }))
                                .child(
                                    div()
                                        .w(px(32.))
                                        .h(px(2.))
                                        .rounded_full()
                                        .bg(rgba(0xffffff38)),
                                ),
                        ),
                )
            }
        })
}

/// Renders 2..=4 remote displays simultaneously in Side-by-Side (2 displays) or 2×2 grid (3–4
/// displays) layout, with isolated `DesktopFrameView` entities per monitor and atomic per-monitor
/// mouse/wheel dispatch (`0x2C MonitorMouseEvent`).
fn render_side_by_side_stage(
    wb: &VersyxDeskWorkbench,
    info: &SessionInfo,
    stage_w: f32,
    stage_h: f32,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let monitors: Vec<MonitorInfo> = wb
        .side_by_side_monitors
        .iter()
        .filter_map(|&idx| info.remote_monitors.iter().find(|m| m.index == idx).cloned())
        .collect();
    if monitors.len() < 2 {
        return div().size_full().into_any_element();
    }

    let pad = 12.0_f32;
    let gap = 10.0_f32;
    let bar_h = 26.0_f32;
    let tile_hdr_h = 26.0_f32;
    let cols = 2usize;
    let rows = monitors.len().div_ceil(cols);
    let avail_w = (stage_w - pad * 2.0 - gap * (cols.saturating_sub(1) as f32)).max(160.0);
    let avail_h = (stage_h - bar_h - pad * 2.0 - gap * (rows.saturating_sub(1) as f32)).max(120.0);
    let cell_w = (avail_w / cols as f32).max(120.0);
    let cell_h = (avail_h / rows as f32).max(90.0);
    let canvas_avail_h = (cell_h - tile_hdr_h - 4.0).max(60.0);
    let canvas_avail_w = (cell_w - 4.0).max(80.0);

    let apply_cursor = wb.should_apply_remote_cursor(info);
    // Side-by-Side does not mount the single-monitor `RemoteCursorView` bitmap overlay, so
    // fall back to `Arrow` whenever the remote PC is showing a custom bitmap cursor (avoiding
    // `CursorStyle::None` making the local pointer vanish completely!).
    let canvas_cursor = if apply_cursor && !wb.remote_cursor_has_custom_image {
        wb.remote_cursor_style
    } else {
        gpui::CursorStyle::Arrow
    };

    let render_tile = |mon: MonitorInfo, cx: &mut Context<VersyxDeskWorkbench>| {
        let mon_idx = mon.index;
        let rw = mon.width.max(1);
        let rh = mon.height.max(1);
        let is_primary = mon_idx == info.active_monitor_index;
        let is_popped = wb
            .open_monitor_windows
            .contains_key(&(info.id.clone(), mon_idx));
        let is_hovered_mon = wb.hovered_monitor_index == Some(mon_idx);

        let scale = (canvas_avail_w / rw as f32)
            .min(canvas_avail_h / rh as f32)
            .max(0.05);
        let draw_w = (rw as f32 * scale).floor().max(64.0);
        let draw_h = (rh as f32 * scale).floor().max(48.0);

        let frame_entity = if is_primary {
            Some(wb.desktop_frame_view.clone())
        } else {
            wb.secondary_frame_views.get(&mon_idx).cloned()
        };
        let bounds_cell = if is_primary {
            wb.viewport_canvas_bounds.clone()
        } else {
            wb.secondary_canvas_bounds
                .get(&mon_idx)
                .cloned()
                .unwrap_or_else(|| std::rc::Rc::new(std::cell::Cell::new(None)))
        };

        let cb_measure = bounds_cell.clone();
        let cb_move = bounds_cell.clone();
        let cb_down_l = bounds_cell.clone();
        let cb_down_m = bounds_cell.clone();
        let cb_down_r = bounds_cell.clone();
        let cb_up_l = bounds_cell.clone();
        let cb_up_m = bounds_cell.clone();
        let cb_up_r = bounds_cell.clone();
        let cb_scroll = bounds_cell;

        div()
            .id(("sbs-tile", mon_idx as usize))
            .flex_none()
            .w(px(draw_w + 2.0))
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::bg_topbar())
            .border_1()
            .border_color(if is_hovered_mon {
                theme::border_strong()
            } else {
                theme::border_hairline()
            })
            .overflow_hidden()
            .flex()
            .flex_col()
            // Compact 26px tile header strip
            .child(
                div()
                    .flex_none()
                    .h(px(tile_hdr_h))
                    .w_full()
                    .px(px(8.))
                    .bg(theme::bg_card())
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().flex_none().size(px(6.)).rounded_full().bg(
                                if is_primary {
                                    theme::signal_live()
                                } else {
                                    theme::text_muted()
                                },
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .child(format!("Display {} · {rw}×{rh}", mon_idx + 1)),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .id(("sbs-focus", mon_idx as usize))
                                    .px(px(6.))
                                    .py(px(1.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_pill())
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.focus_single_monitor(mon_idx, window, cx);
                                    }))
                                    .child("Focus"),
                            )
                            .child(
                                div()
                                    .id(("sbs-popout", mon_idx as usize))
                                    .size(px(19.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if is_popped {
                                        theme::bg_selected()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(if is_popped {
                                        theme::signal_live()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(if is_popped {
                                            "Focus pop-out window"
                                        } else {
                                            "Pop out display into its own window"
                                        })
                                        .build(window, cx)
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.open_or_focus_monitor_window(mon_idx, window, cx);
                                    }))
                                    .child(Icon::new(IconName::ExternalLink).size(px(10.))),
                            ),
                    ),
            )
            // Live remote canvas for this monitor
            .child(
                div()
                    .id(("sbs-canvas", mon_idx as usize))
                    .relative()
                    .flex_none()
                    .w(px(draw_w))
                    .h(px(draw_h))
                    .bg(rgba(0x000000ff))
                    .overflow_hidden()
                    .cursor(canvas_cursor)
                    .child(
                        canvas(
                            move |bounds, _, _| cb_measure.set(Some(bounds)),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .when_some(frame_entity, |box_div, fv| {
                        box_div.child(div().absolute().inset_0().child(fv))
                    })
                    .on_mouse_move(cx.listener(move |this, evt: &MouseMoveEvent, _, cx| {
                        let Some(cb) = cb_move.get() else {
                            return;
                        };
                        if let Some((rx, ry)) = map_canvas_point_to_remote(evt.position, cb, rw, rh)
                        {
                            this.handle_side_by_side_mouse_move(mon_idx, rx, ry, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                            this.focus_viewport(window, cx);
                            this.hovered_monitor_index = Some(mon_idx);
                            this.pressed_mouse_mask |=
                                VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                            if let Some(cb) = cb_down_l.get()
                                && let Some((rx, ry)) =
                                    map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                this.update_hover_coords_now(rx, ry, cx);
                                if let Some(ref s) = this.active_session {
                                    s.send_human_mouse_on_monitor(
                                        mon_idx,
                                        rx,
                                        ry,
                                        i32::from(this.pressed_mouse_mask),
                                    );
                                }
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                            this.focus_viewport(window, cx);
                            this.hovered_monitor_index = Some(mon_idx);
                            this.pressed_mouse_mask |=
                                VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                            if let Some(cb) = cb_down_m.get()
                                && let Some((rx, ry)) =
                                    map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                this.update_hover_coords_now(rx, ry, cx);
                                if let Some(ref s) = this.active_session {
                                    s.send_human_mouse_on_monitor(
                                        mon_idx,
                                        rx,
                                        ry,
                                        i32::from(this.pressed_mouse_mask),
                                    );
                                }
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                            this.focus_viewport(window, cx);
                            this.hovered_monitor_index = Some(mon_idx);
                            this.pressed_mouse_mask |=
                                VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                            if let Some(cb) = cb_down_r.get()
                                && let Some((rx, ry)) =
                                    map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                this.update_hover_coords_now(rx, ry, cx);
                                if let Some(ref s) = this.active_session {
                                    s.send_human_mouse_on_monitor(
                                        mon_idx,
                                        rx,
                                        ry,
                                        i32::from(this.pressed_mouse_mask),
                                    );
                                }
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, evt: &MouseUpEvent, _, _| {
                            this.pressed_mouse_mask &=
                                !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                            if let (Some(cb), Some(s)) = (cb_up_l.get(), &this.active_session)
                                && let Some((rx, ry)) =
                                    map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                s.send_human_mouse_on_monitor(
                                    mon_idx,
                                    rx,
                                    ry,
                                    i32::from(this.pressed_mouse_mask),
                                );
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(move |this, evt: &MouseUpEvent, _, _| {
                            this.pressed_mouse_mask &=
                                !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                            if let (Some(cb), Some(s)) = (cb_up_m.get(), &this.active_session)
                                && let Some((rx, ry)) =
                                    map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                s.send_human_mouse_on_monitor(
                                    mon_idx,
                                    rx,
                                    ry,
                                    i32::from(this.pressed_mouse_mask),
                                );
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Right,
                        cx.listener(move |this, evt: &MouseUpEvent, _, _| {
                            this.pressed_mouse_mask &=
                                !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                            if let (Some(cb), Some(s)) = (cb_up_r.get(), &this.active_session)
                                && let Some((rx, ry)) =
                                    map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                s.send_human_mouse_on_monitor(
                                    mon_idx,
                                    rx,
                                    ry,
                                    i32::from(this.pressed_mouse_mask),
                                );
                            }
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, _| {
                            // Only release on this tile if it was the last hovered tile — prevents
                            // cross-tile drags from warping button-up back onto the origin monitor!
                            if !this.hovered_monitor_index.is_none_or(|m| m == mon_idx) {
                                return;
                            }
                            let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                            if this.pressed_mouse_mask & bit != 0 {
                                this.pressed_mouse_mask &= !bit;
                                if let Some(ref s) = this.active_session {
                                    let (rx, ry) = this.hover_coords.unwrap_or((0, 0));
                                    s.send_human_mouse_on_monitor(
                                        mon_idx,
                                        rx,
                                        ry,
                                        i32::from(this.pressed_mouse_mask),
                                    );
                                }
                            }
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Middle,
                        cx.listener(move |this, _, _, _| {
                            if !this.hovered_monitor_index.is_none_or(|m| m == mon_idx) {
                                return;
                            }
                            let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                            if this.pressed_mouse_mask & bit != 0 {
                                this.pressed_mouse_mask &= !bit;
                                if let Some(ref s) = this.active_session {
                                    let (rx, ry) = this.hover_coords.unwrap_or((0, 0));
                                    s.send_human_mouse_on_monitor(
                                        mon_idx,
                                        rx,
                                        ry,
                                        i32::from(this.pressed_mouse_mask),
                                    );
                                }
                            }
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, _| {
                            if !this.hovered_monitor_index.is_none_or(|m| m == mon_idx) {
                                return;
                            }
                            let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                            if this.pressed_mouse_mask & bit != 0 {
                                this.pressed_mouse_mask &= !bit;
                                if let Some(ref s) = this.active_session {
                                    let (rx, ry) = this.hover_coords.unwrap_or((0, 0));
                                    s.send_human_mouse_on_monitor(
                                        mon_idx,
                                        rx,
                                        ry,
                                        i32::from(this.pressed_mouse_mask),
                                    );
                                }
                            }
                        }),
                    )
                    .on_scroll_wheel(cx.listener(move |this, evt: &ScrollWheelEvent, _, cx| {
                        let Some(cb) = cb_scroll.get() else {
                            return;
                        };
                        let Some((rx, ry)) =
                            map_canvas_point_to_remote(evt.position, cb, rw, rh)
                        else {
                            return;
                        };
                        let Some(ref s) = this.active_session else {
                            return;
                        };
                        let delta = evt.delta.pixel_delta(px(24.));
                        let dy: f32 = delta.y.into();
                        let dx: f32 = delta.x.into();
                        if dy.abs() > 0.5 || dx.abs() > 0.5 {
                            let wy = if dy.abs() > 0.5 {
                                let scaled =
                                    (dy / 24.0 * 120.0).round().clamp(-600.0, 600.0) as i16;
                                if scaled == 0 {
                                    if dy > 0.0 { 120 } else { -120 }
                                } else {
                                    scaled
                                }
                            } else {
                                0
                            };
                            let wx = if dx.abs() > 0.5 {
                                (dx / 24.0 * 120.0).round().clamp(-600.0, 600.0) as i16
                            } else {
                                0
                            };
                            s.send_human_wheel_on_monitor(
                                mon_idx,
                                rx,
                                ry,
                                i32::from(this.pressed_mouse_mask),
                                wy,
                                wx,
                            );
                            cx.stop_propagation();
                        }
                    })),
            )
    };

    let mon_count = monitors.len();
    let row_chunks: Vec<Vec<MonitorInfo>> = monitors.chunks(cols).map(|c| c.to_vec()).collect();
    let rows_el: Vec<AnyElement> = row_chunks
        .into_iter()
        .map(|chunk| {
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(gap))
                .children(chunk.into_iter().map(|m| render_tile(m, cx)))
                .into_any_element()
        })
        .collect();

    div()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        // Subtle 26px Side-by-Side bar with 1-click Exit back to Single Display
        .child(
            div()
                .flex_none()
                .h(px(bar_h))
                .w_full()
                .px(px(12.))
                .bg(rgba(0x0b0b0be8))
                .border_b_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().size(px(6.)).rounded_full().bg(theme::signal_live()))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_secondary())
                                .child(format!("SIDE-BY-SIDE · {mon_count} DISPLAYS STREAMING")),
                        ),
                )
                .child(
                    div()
                        .id("sbs-exit")
                        .px(px(7.))
                        .py(px(2.))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(theme::bg_pill())
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_pill_hover()).text_color(theme::text_white()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.exit_side_by_side_monitors(window, cx);
                            this.restore_viewport_focus_if_unblocked(window);
                            cx.notify();
                        }))
                        .child("Exit Side-by-Side"),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .p(px(pad))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(gap))
                .overflow_hidden()
                .children(rows_el),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{contain_rect, keystroke_to_x11_keysym};
    use gpui::{Keystroke, Modifiers, size};

    #[test]
    fn test_fit_scale_and_click_mapping() {
        let tf = compute_viewport_transform(1000.0, 600.0, 1280, 720, ScaleMode::Fit);
        assert!((tf.scale_x - tf.scale_y).abs() < 1e-4);
        assert!(tf.draw_w <= 980.1 && tf.draw_h <= 580.1);

        let cb = Bounds {
            origin: point(px(tf.offset_x), px(tf.offset_y)),
            size: size(px(tf.draw_w), px(tf.draw_h)),
        };
        let center = point(px(500.0), px(300.0));
        let mapped = map_canvas_point_to_remote(center, cb, 1280, 720).unwrap();
        assert!((mapped.0 - 640).abs() <= 1);
        assert!((mapped.1 - 360).abs() <= 1);
    }

    #[test]
    fn test_fill_non_uniform_scale_mapping() {
        let tf = compute_viewport_transform(1400.0, 700.0, 1280, 720, ScaleMode::Fill);
        assert_eq!(tf.offset_x, 0.0);
        assert_eq!(tf.offset_y, 0.0);
        assert_eq!(tf.draw_w, 1400.0);
        assert_eq!(tf.draw_h, 700.0);

        let cb = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(1400.0), px(700.0)),
        };
        let mapped = map_canvas_point_to_remote(point(px(700.0), px(350.0)), cb, 1280, 720).unwrap();
        assert_eq!(mapped, (640, 360));
    }

    #[test]
    fn test_contain_rect_preserves_aspect_without_overflow() {
        let container = Bounds::new(point(px(10.0), px(20.0)), size(px(400.0), px(196.0)));
        let r = contain_rect(container, 1280.0, 720.0);
        let rw: f32 = r.size.width.into();
        let rh: f32 = r.size.height.into();
        assert!(rw <= 400.1);
        assert!(rh <= 196.1);
        assert!(((rw / rh) - (1280.0 / 720.0)).abs() < 0.02);
    }

    #[test]
    fn test_shifted_and_capslock_keysyms() {
        let shift_a = Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Default::default()
            },
            key: "a".to_string(),
            key_char: Some("A".to_string()),
        };
        assert_eq!(keystroke_to_x11_keysym(&shift_a, false), Some('A' as u32));
        assert_eq!(keystroke_to_x11_keysym(&shift_a, true), Some('a' as u32));

        let plain_a = Keystroke {
            modifiers: Modifiers::default(),
            key: "a".to_string(),
            key_char: Some("a".to_string()),
        };
        assert_eq!(keystroke_to_x11_keysym(&plain_a, true), Some('A' as u32));

        let shift_1 = Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Default::default()
            },
            key: "1".to_string(),
            key_char: Some("!".to_string()),
        };
        assert_eq!(keystroke_to_x11_keysym(&shift_1, false), Some('!' as u32));

        let ctrl_c = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Default::default()
            },
            key: "c".to_string(),
            key_char: Some("\x03".to_string()),
        };
        assert_eq!(keystroke_to_x11_keysym(&ctrl_c, false), Some('c' as u32));

        let menu = Keystroke {
            modifiers: Modifiers::default(),
            key: "menu".to_string(),
            key_char: None,
        };
        assert_eq!(keystroke_to_x11_keysym(&menu, false), Some(0xFF67));
    }

    #[test]
    fn test_reconnect_countdown_formatting() {
        assert_eq!(format_reconnect_countdown(5_000, 1_000, true), "Connecting now…");
        assert_eq!(format_reconnect_countdown(4_001, 1_000, false), "Retrying in 4s…");
        assert_eq!(format_reconnect_countdown(2_000, 1_000, false), "Retrying in 1s…");
        assert_eq!(format_reconnect_countdown(1_001, 1_000, false), "Retrying in 1s…");
        assert_eq!(format_reconnect_countdown(1_000, 1_000, false), "Retrying now…");
        assert_eq!(format_reconnect_countdown(500, 1_000, false), "Retrying now…");
    }

    #[test]
    fn test_normalize_drag_rect_all_quadrants_clamping_and_min_size() {
        use crate::state::normalize_drag_rect;

        // Top-left -> bottom-right
        assert_eq!(
            normalize_drag_rect((100, 200), (420, 380), 1920, 1080),
            Some(ScreenRegion {
                x: 100,
                y: 200,
                width: 320,
                height: 180,
            })
        );
        // Bottom-right -> top-left
        assert_eq!(
            normalize_drag_rect((420, 380), (100, 200), 1920, 1080),
            Some(ScreenRegion {
                x: 100,
                y: 200,
                width: 320,
                height: 180,
            })
        );
        // Bottom-left -> top-right
        assert_eq!(
            normalize_drag_rect((100, 380), (420, 200), 1920, 1080),
            Some(ScreenRegion {
                x: 100,
                y: 200,
                width: 320,
                height: 180,
            })
        );
        // Top-right -> bottom-left
        assert_eq!(
            normalize_drag_rect((420, 200), (100, 380), 1920, 1080),
            Some(ScreenRegion {
                x: 100,
                y: 200,
                width: 320,
                height: 180,
            })
        );
        // Clamping beyond desktop bounds produces exact full-desktop rect
        assert_eq!(
            normalize_drag_rect((-50, -30), (2500, 1400), 1920, 1080),
            Some(ScreenRegion {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            })
        );
        // Rejects tiny clicks (< 8×8 px), tiny remote dims, and same-side out-of-bounds drags
        assert_eq!(normalize_drag_rect((100, 100), (107, 150), 1920, 1080), None);
        assert_eq!(normalize_drag_rect((100, 100), (150, 107), 1920, 1080), None);
        assert_eq!(normalize_drag_rect((100, 100), (100, 100), 1920, 1080), None);
        assert_eq!(normalize_drag_rect((0, 0), (100, 100), 7, 1080), None);
        assert_eq!(normalize_drag_rect((0, 0), (100, 100), 1920, 4), None);
        assert_eq!(normalize_drag_rect((-50, -50), (-10, -10), 1920, 1080), None);
        assert_eq!(normalize_drag_rect((2000, 100), (2500, 500), 1920, 1080), None);
        // Exact 8×8 minimum passes
        assert_eq!(
            normalize_drag_rect((100, 100), (108, 108), 1920, 1080),
            Some(ScreenRegion {
                x: 100,
                y: 100,
                width: 8,
                height: 8,
            })
        );
    }

    #[test]
    fn test_map_canvas_point_to_remote_clamped_fit_fill_native() {
        // Fit mode with padding offset
        let tf_fit = compute_viewport_transform(1000.0, 600.0, 1920, 1080, ScaleMode::Fit);
        let cb_fit = Bounds {
            origin: point(px(tf_fit.offset_x), px(tf_fit.offset_y)),
            size: size(px(tf_fit.draw_w), px(tf_fit.draw_h)),
        };
        assert_eq!(
            map_canvas_point_to_remote_clamped(point(px(-50.0), px(-50.0)), cb_fit, 1920, 1080),
            Some((0, 0))
        );
        assert_eq!(
            map_canvas_point_to_remote_clamped(point(px(2000.0), px(2000.0)), cb_fit, 1920, 1080),
            Some((1920, 1080))
        );

        // Fill mode (non-uniform stretch)
        let cb_fill = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(1400.0), px(700.0)),
        };
        assert_eq!(
            map_canvas_point_to_remote_clamped(point(px(700.0), px(350.0)), cb_fill, 1920, 1080),
            Some((960, 540))
        );

        // Native 1:1 mode (both un-scrolled and scrolled negative origin offsets)
        let cb_native = Bounds {
            origin: point(px(10.0), px(20.0)),
            size: size(px(1280.0), px(720.0)),
        };
        assert_eq!(
            map_canvas_point_to_remote_clamped(point(px(110.0), px(220.0)), cb_native, 1280, 720),
            Some((100, 200))
        );
        let cb_scrolled_native = Bounds {
            origin: point(px(-300.0), px(-150.0)),
            size: size(px(1920.0), px(1080.0)),
        };
        assert_eq!(
            map_canvas_point_to_remote_clamped(
                point(px(50.0), px(75.0)),
                cb_scrolled_native,
                1920,
                1080
            ),
            Some((350, 225))
        );
        assert_eq!(
            map_canvas_point_to_remote_clamped(
                point(px(10.0), px(20.0)),
                Bounds::new(point(px(0.0), px(0.0)), size(px(0.0), px(0.0))),
                1280,
                720
            ),
            None
        );
    }

    #[test]
    fn test_clip_rect_and_preseed_protected_zone_bounds() {
        use crate::state::{clip_rect_to_desktop, preseed_protected_zone_rect};
        use versyxdesk_core::types::ProtectedZone;

        // Completely off-screen or zero-size yields None (no ghost labels)
        assert_eq!(clip_rect_to_desktop(1400, 100, 200, 100, 1280, 720), None);
        assert_eq!(clip_rect_to_desktop(-200, 50, 100, 100, 1280, 720), None);
        assert_eq!(clip_rect_to_desktop(100, 100, 0, 100, 1280, 720), None);
        assert_eq!(clip_rect_to_desktop(100, 100, 100, 0, 1280, 720), None);

        // Partial negative & overflow clipping preserves exact visible intersection
        assert_eq!(
            clip_rect_to_desktop(-50, 680, 200, 100, 1280, 720),
            Some(ScreenRegion {
                x: 0,
                y: 680,
                width: 150,
                height: 40,
            })
        );

        // Pre-seeding negative ProtectedZone preserves half-open right/bottom edges
        let neg_zone = ProtectedZone {
            name: "left_edge".into(),
            x: -50,
            y: -20,
            width: 200,
            height: 80,
        };
        assert_eq!(
            preseed_protected_zone_rect(&neg_zone),
            Some(ScreenRegion {
                x: 0,
                y: 0,
                width: 150,
                height: 60,
            })
        );
        let fully_neg = ProtectedZone {
            name: "offscreen".into(),
            x: -200,
            y: -100,
            width: 50,
            height: 50,
        };
        assert_eq!(preseed_protected_zone_rect(&fully_neg), None);
    }

    #[test]
    fn test_saved_region_and_protected_zone_commit_validation() {
        use crate::state::{validate_protected_zone_commit, validate_saved_region_commit};
        use versyxdesk_core::types::{ProtectedZone, SavedRegion};

        let regions = vec![
            SavedRegion {
                name: "chat_input".into(),
                description: Some("Main chat box".into()),
                x: 10,
                y: 20,
                width: 300,
                height: 80,
            },
            SavedRegion {
                name: "Über".into(),
                description: None,
                x: 50,
                y: 60,
                width: 120,
                height: 40,
            },
        ];

        // Creating a new region with a unique name succeeds with no old deletion
        assert_eq!(
            validate_saved_region_commit(&regions, None, "sidebar"),
            Ok(None)
        );
        // Creating a new region colliding with existing (ASCII or Unicode case-insensitive) fails
        assert!(validate_saved_region_commit(&regions, None, "CHAT_INPUT").is_err());
        assert!(validate_saved_region_commit(&regions, None, "über").is_err());
        // Renaming to a different existing region fails (no silent overwrite!)
        assert!(validate_saved_region_commit(&regions, Some("chat_input"), "über").is_err());
        // Renaming to a unique new name deletes old name
        assert_eq!(
            validate_saved_region_commit(&regions, Some("chat_input"), "composer"),
            Ok(Some("chat_input".to_string()))
        );
        // Unicode case-only rename ("Über" -> "über") updates in place without post-delete!
        assert_eq!(
            validate_saved_region_commit(&regions, Some("Über"), "über"),
            Ok(None)
        );

        let z0 = ProtectedZone {
            name: "taskbar".into(),
            x: 0,
            y: 1030,
            width: 1920,
            height: 50,
        };
        let z1 = ProtectedZone {
            name: "power_menu".into(),
            x: 0,
            y: 900,
            width: 200,
            height: 130,
        };
        let zones = vec![z0.clone(), z1.clone()];

        // Creating a duplicate zone name is rejected
        assert!(validate_protected_zone_commit(&zones, None, None, "TASKBAR").is_err());
        // Creating a unique zone appends
        assert_eq!(
            validate_protected_zone_commit(&zones, None, None, "system_tray"),
            Ok(None)
        );
        // Editing index 1 after index 0 was externally removed resolves shifted index 0!
        let shifted = vec![z1.clone()];
        assert_eq!(
            validate_protected_zone_commit(&shifted, Some(1), Some(&z1), "power_menu_v2"),
            Ok(Some(0))
        );
        // Editing a zone that was externally deleted does not overwrite another zone at index 0
        let replaced = vec![z0.clone()];
        assert_eq!(
            validate_protected_zone_commit(&replaced, Some(0), Some(&z1), "power_menu_restored"),
            Ok(None)
        );
        // Renaming edited zone to collide with another zone is rejected
        assert!(
            validate_protected_zone_commit(&zones, Some(1), Some(&z1), "taskbar").is_err()
        );
    }

    #[test]
    fn test_suggest_unique_overlay_name() {
        use crate::state::suggest_unique_overlay_name;

        assert_eq!(suggest_unique_overlay_name("region", &[]), "region_1");
        assert_eq!(
            suggest_unique_overlay_name("region", &["REGION_1".into(), "region_2".into()]),
            "region_3"
        );
        assert_eq!(
            suggest_unique_overlay_name("zone", &["zone_1".into(), "zone_3".into()]),
            "zone_2"
        );
    }

    #[test]
    fn test_compute_remote_cursor_scale_hidpi_and_fit() {
        use crate::state::compute_remote_cursor_scale;

        // 100% DPI, 1:1 canvas -> exact 1.0 logical scale (32 logical px = 32 physical px)
        let s1 = compute_remote_cursor_scale(1920.0, 1080.0, 1920, 1080, 32, 32, 1.0);
        assert!((s1 - 1.0).abs() < 1e-4);

        // 150% DPI, 1920x1080 remote filling 1280x720 logical canvas -> 1/1.5 = 0.6667 logical
        // (32 * 0.6667 * 1.5 = 32 physical px on screen — exact 1:1 physical bitmap pixel ratio)
        let s150 = compute_remote_cursor_scale(1280.0, 720.0, 1920, 1080, 32, 32, 1.5);
        assert!((s150 - (1.0 / 1.5)).abs() < 1e-4);

        // 200% DPI, Native 1:1 mode (canvas 1920x1080 logical) -> capped at 1/2.0 = 0.5 logical
        // so cursor is NOT blown up to 2x native size!
        let s200 = compute_remote_cursor_scale(1920.0, 1080.0, 1920, 1080, 32, 32, 2.0);
        assert!((s200 - 0.5).abs() < 1e-4);

        // 100% DPI, 4K remote fitted into 960x540 -> 32px cursor floors at 24 logical px (0.75)
        let s4k = compute_remote_cursor_scale(960.0, 540.0, 3840, 2160, 32, 32, 1.0);
        assert!((s4k - 0.75).abs() < 1e-4);

        // 200% DPI, tiny 16x16 cursor -> min_scale clamps cleanly to max_scale (0.5) without panic
        let stiny = compute_remote_cursor_scale(640.0, 360.0, 3840, 2160, 16, 16, 2.0);
        assert!((stiny - 0.5).abs() < 1e-4);
    }
}
