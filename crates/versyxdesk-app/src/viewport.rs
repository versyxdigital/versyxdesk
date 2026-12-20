use crate::color_picker;
use crate::state::VersyxDeskWorkbench;
use crate::theme::{self, ScaleMode};
use crate::{ViewportShiftTab, ViewportTab};
use versyxdesk_core::agent::runner::AGENT_RUNNER;
use versyxdesk_core::types::{
    AgentRunStatus, ControlMode, HostProtocol, McpActivityStatus, SessionInfo,
};
use gpui::{
    Bounds, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, PathBuilder, Pixels, Point,
    ScrollWheelEvent, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, fill,
    point, prelude::FluentBuilder as _, px, rgba, size,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};
use std::cell::Cell;
use std::rc::Rc;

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
    let canvas_bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));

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

    let border_col = if awaiting_agent.is_some() || pending_mcp.is_some() {
        theme::amber_400()
    } else if running_agent.is_some() {
        theme::signal_live()
    } else if is_focused {
        theme::border_strong()
    } else {
        theme::border_hairline()
    };

    let border_thick = awaiting_agent.is_some() || pending_mcp.is_some() || running_agent.is_some();

    let cb_measure = canvas_bounds_cell.clone();
    let cb_move = canvas_bounds_cell.clone();
    let cb_down_l = canvas_bounds_cell.clone();
    let cb_down_m = canvas_bounds_cell.clone();
    let cb_down_r = canvas_bounds_cell.clone();
    let cb_up_l = canvas_bounds_cell.clone();
    let cb_up_m = canvas_bounds_cell.clone();
    let cb_up_r = canvas_bounds_cell.clone();
    let cb_scroll = canvas_bounds_cell.clone();

    // In FILL mode, size `frame_box` with `size_full()` instead of echoing measured `stage_w`/`stage_h`
    // back into layout — eliminates Taffy feedback loops and sidebar height desync!
    let mut frame_box = div()
        .id("remote-desktop-canvas")
        .relative()
        .bg(rgba(0x000000ff))
        .overflow_hidden()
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
        // Mouse events on canvas box (coalesced hover to eliminate high-Hz UI layout storms)
        .on_mouse_move(cx.listener(move |this, evt: &MouseMoveEvent, _, cx| {
            let Some(cb) = cb_move.get() else {
                return;
            };
            if let Some((rx, ry)) = map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
            {
                this.handle_viewport_mouse_move(rx, ry, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                this.focus_viewport(window, cx);
                this.pressed_mouse_mask |= VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                if let Some(cb) = cb_down_l.get()
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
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
                this.focus_viewport(window, cx);
                this.pressed_mouse_mask |=
                    VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                if let Some(cb) = cb_down_m.get()
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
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
                this.focus_viewport(window, cx);
                this.pressed_mouse_mask |=
                    VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                if let Some(cb) = cb_down_r.get()
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    this.update_hover_coords_now(rx, ry, cx);
                    if let Some(ref s) = this.active_session {
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    }
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseUpEvent, _, _cx| {
                this.pressed_mouse_mask &=
                    !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                if let (Some(cb), Some(s)) = (cb_up_l.get(), &this.active_session)
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Middle,
            cx.listener(move |this, evt: &MouseUpEvent, _, _cx| {
                this.pressed_mouse_mask &=
                    !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                if let (Some(cb), Some(s)) = (cb_up_m.get(), &this.active_session)
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(move |this, evt: &MouseUpEvent, _, _cx| {
                this.pressed_mouse_mask &=
                    !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                if let (Some(cb), Some(s)) = (cb_up_r.get(), &this.active_session)
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, _cx| {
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
            let Some(cb) = cb_scroll.get() else {
                return;
            };
            let Some((rx, ry)) = map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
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

    // Wrap frame box:
    // - `Native` (1:1): safe centering ONLY when remote fits inside stage (prevents Taffy negative scroll clipping!)
    // - `Fill`: direct full-size container
    // - `Fit`: centered stage
    let desktop_content = match wb.scale_mode {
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
        ScaleMode::Fill => div().size_full().child(frame_box).into_any_element(),
        ScaleMode::Fit => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(frame_box)
            .into_any_element(),
    };

    // Focus status telemetry label
    let (focus_dot, focus_text, focus_col) = if info.control_mode == ControlMode::Watch {
        (theme::amber_400(), "Watch Only", theme::amber_300())
    } else if running_agent.is_some() {
        (theme::signal_live(), "AI Driving", theme::signal_live_text())
    } else if is_focused {
        (theme::text_white(), "Remote Focus", theme::text_primary())
    } else {
        (theme::text_dim(), "Click Canvas to Type", theme::text_muted())
    };

    let sb_measure = stage_bounds_cell.clone();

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
                        .absolute()
                        .bottom(px(12.))
                        .right(px(12.))
                        .child(banner),
                )
            },
        )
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
}
