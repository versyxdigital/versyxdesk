use crate::state::AgentGuacWorkbench;
use crate::theme::{self, ScaleMode};
use agentguac_core::agent::runner::AGENT_RUNNER;
use agentguac_core::types::{
    AgentRunStatus, ControlMode, HostProtocol, HostTransport, McpActivityStatus, SessionInfo,
};
use gpui::{
    Bounds, Context, ExternalPaths, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement as _, PathBuilder,
    Pixels, Point, ScrollWheelEvent, StatefulInteractiveElement as _, Styled as _, StyledImage as _,
    Window, canvas, div, img, point, prelude::FluentBuilder as _, px, rgba,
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
            let pad = 20.0; // matches p-2.5 (10px each side) in GuacViewport.tsx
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

pub fn render_viewport(
    wb: &AgentGuacWorkbench,
    info: &SessionInfo,
    window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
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
    let is_connecting = wb
        .active_session
        .as_ref()
        .map(|s| s.is_connecting())
        .unwrap_or(false);
    let last_error = wb
        .active_session
        .as_ref()
        .and_then(|s| s.last_error());

    let awaiting_agent = wb
        .active_run
        .as_ref()
        .filter(|r| r.status == AgentRunStatus::AwaitingApproval)
        .cloned();
    let running_agent = wb
        .active_run
        .as_ref()
        .filter(|r| r.status == AgentRunStatus::Running)
        .cloned();
    let pending_mcp = wb
        .mcp_activities
        .iter()
        .find(|m| m.status == McpActivityStatus::AwaitingApproval)
        .cloned();

    let border_col = if awaiting_agent.is_some() || pending_mcp.is_some() {
        theme::amber_400()
    } else if running_agent.is_some() {
        theme::emerald_400()
    } else if is_focused {
        theme::sky_border()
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

    let mut frame_box = div()
        .id("remote-desktop-canvas")
        .relative()
        .flex_none()
        .w(px(tf.draw_w))
        .h(px(tf.draw_h))
        .bg(rgba(0x000000ff))
        .overflow_hidden()
        .when(wb.scale_mode != ScaleMode::Fill, |d| d.rounded_lg())
        .when(border_thick, |d| d.border_2().border_color(border_col))
        .when(!border_thick, |d| d.border_1().border_color(border_col))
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
                this.pressed_mouse_mask |= AgentGuacWorkbench::mouse_button_bit(MouseButton::Left);
                if let (Some(cb), Some(s)) = (cb_down_l.get(), &this.active_session)
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                this.focus_viewport(window, cx);
                this.pressed_mouse_mask |=
                    AgentGuacWorkbench::mouse_button_bit(MouseButton::Middle);
                if let (Some(cb), Some(s)) = (cb_down_m.get(), &this.active_session)
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                this.focus_viewport(window, cx);
                this.pressed_mouse_mask |= AgentGuacWorkbench::mouse_button_bit(MouseButton::Right);
                if let (Some(cb), Some(s)) = (cb_down_r.get(), &this.active_session)
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseUpEvent, _, _cx| {
                this.pressed_mouse_mask &=
                    !AgentGuacWorkbench::mouse_button_bit(MouseButton::Left);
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
                    !AgentGuacWorkbench::mouse_button_bit(MouseButton::Middle);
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
                    !AgentGuacWorkbench::mouse_button_bit(MouseButton::Right);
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
                if this.pressed_mouse_mask != 0 {
                    this.pressed_mouse_mask = 0;
                    if let (Some((rx, ry)), Some(s)) = (this.hover_coords, &this.active_session)
                    {
                        s.send_human_mouse(rx, ry, 0);
                    }
                }
            }),
        )
        .on_scroll_wheel(cx.listener(move |this, evt: &ScrollWheelEvent, _, _cx| {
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
            if dy.abs() > 0.5 {
                let bit = if dy > 0.0 { 8i32 } else { 16i32 };
                let base = i32::from(this.pressed_mouse_mask);
                s.send_human_mouse(rx, ry, base | bit);
                s.send_human_mouse(rx, ry, base);
            }
        }));

    // Live framebuffer GPU RenderImage
    if let Some(ref render_img) = wb.current_render_image {
        frame_box = frame_box.child(
            img(render_img.clone())
                .w_full()
                .h_full()
                .object_fit(ObjectFit::Fill),
        );
    }

    // Coordinate Grid Overlay (lines + dark coordinate pills along top & left edges!)
    if wb.show_grid {
        let sx = tf.scale_x;
        let sy = tf.scale_y;
        frame_box = frame_box.child(
            canvas(
                move |bounds, _, _| bounds,
                move |bounds, _, window, _cx| {
                    let ox: f32 = bounds.origin.x.into();
                    let oy: f32 = bounds.origin.y.into();
                    let w: f32 = bounds.size.width.into();
                    let h: f32 = bounds.size.height.into();

                    let mut x = 100u32;
                    while x < remote_w {
                        let px_x = ox + x as f32 * sx;
                        let major = x.is_multiple_of(200);
                        let col = if major {
                            rgba(0x38bdf878)
                        } else {
                            rgba(0x38bdf833)
                        };
                        let mut pb = PathBuilder::stroke(px(1.));
                        pb.move_to(point(px(px_x), px(oy)));
                        pb.line_to(point(px(px_x), px(oy + h)));
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, col);
                        }
                        x += 100;
                    }

                    let mut y = 100u32;
                    while y < remote_h {
                        let px_y = oy + y as f32 * sy;
                        let major = y.is_multiple_of(200);
                        let col = if major {
                            rgba(0x38bdf878)
                        } else {
                            rgba(0x38bdf833)
                        };
                        let mut pb = PathBuilder::stroke(px(1.));
                        pb.move_to(point(px(ox), px(px_y)));
                        pb.line_to(point(px(ox + w), px(px_y)));
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, col);
                        }
                        y += 100;
                    }
                },
            )
            .absolute()
            .inset_0(),
        );

        // Top numeric coordinate badges (every 200px or 100px if wide enough)
        let step = if tf.scale_x >= 0.55 { 100u32 } else { 200u32 };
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
                    .bg(rgba(0x090b0fd8))
                    .font_family("Consolas")
                    .text_size(px(9.))
                    .text_color(theme::sky_300())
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
                    .bg(rgba(0x090b0fd8))
                    .font_family("Consolas")
                    .text_size(px(9.))
                    .text_color(theme::sky_300())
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
                            window.paint_path(path, rgba(0x34d399cc));
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        }

        let (reticle_bg, reticle_border) = if cur.action == "right_click" {
            (theme::amber_bg(), theme::amber_400())
        } else if cur.action == "drag" {
            (theme::sky_bg(), theme::sky_400())
        } else {
            (theme::emerald_bg(), theme::emerald_400())
        };
        let label_text = if cur.label.is_empty() {
            cur.action.clone()
        } else {
            cur.label.clone()
        };

        frame_box = frame_box.child(
            div()
                .absolute()
                .left(px((cx_px - 14.0).max(0.0)))
                .top(px((cy_px - 14.0).max(0.0)))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .size(px(28.))
                        .rounded_full()
                        .bg(reticle_bg)
                        .border_2()
                        .border_color(reticle_border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().size(px(6.)).rounded_full().bg(theme::text_white())),
                )
                .when(!label_text.is_empty(), |el| {
                    el.child(
                        div()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded_md()
                            .bg(rgba(0x0d1118e8))
                            .border_1()
                            .border_color(theme::emerald_border())
                            .font_family("Consolas")
                            .text_size(px(10.))
                            .text_color(theme::emerald_200())
                            .child(label_text),
                    )
                }),
        );
    }

    // Wrap frame box inside either centered FIT/FILL stage or scrollable 1:1 container
    let desktop_content = if wb.scale_mode == ScaleMode::Native {
        div()
            .id("viewport-native-scroll")
            .size_full()
            .overflow_scrollbar()
            .child(
                div()
                    .min_w_full()
                    .min_h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(frame_box),
            )
            .into_any_element()
    } else {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(frame_box)
            .into_any_element()
    };

    // Focus status telemetry label
    let (focus_dot, focus_text, focus_col) = if info.control_mode == ControlMode::Watch {
        (theme::amber_400(), "Watch Only (Locked)", theme::amber_300())
    } else if running_agent.is_some() {
        (theme::emerald_400(), "AI Driving", theme::emerald_300())
    } else if is_focused {
        (theme::sky_400(), "Remote Focus", theme::sky_300())
    } else {
        (theme::text_dim(), "Click Canvas to Type", theme::text_muted())
    };

    let sb_measure = stage_bounds_cell.clone();

    div()
        .id("viewport-stage")
        .relative()
        .size_full()
        .bg(theme::bg_stage())
        .overflow_hidden()
        .track_focus(&wb.viewport_focus)
        .on_key_down(cx.listener(|this, evt, _, cx| {
            this.handle_viewport_key_down(evt, cx);
        }))
        .on_key_up(cx.listener(|this, evt, _, cx| {
            this.handle_viewport_key_up(evt, cx);
        }))
        .on_modifiers_changed(cx.listener(|this, evt, _, cx| {
            this.handle_modifiers_changed(evt, cx);
        }))
        .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
            this.stage_dropped_files(paths.paths(), cx);
        }))
        .drag_over::<ExternalPaths>(|style, _, _, _| {
            style
                .border_2()
                .border_color(theme::emerald_400())
                .bg(rgba(0x10b98114))
        })
        // Measure outer stage bounds for Fit / Fill / Match Window
        .child(
            canvas(
                move |bounds, _window, _cx| {
                    sb_measure.set(Some(bounds));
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
                            .px(px(18.))
                            .py(px(12.))
                            .rounded_xl()
                            .bg(rgba(0x0f1520eb))
                            .border_1()
                            .border_color(theme::border_strong())
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                Icon::new(IconName::LoaderCircle)
                                    .size(px(16.))
                                    .text_color(theme::emerald_400()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child(format!(
                                        "Connected to {} — waiting for first desktop frame…",
                                        info.host_name
                                    )),
                            ),
                    ),
            )
        })
        // ---------------- CONNECTING OVERLAY ----------------
        .when(is_connecting && !info.connected, |stage| {
            stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x07090dd8))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(340.))
                            .rounded_2xl()
                            .bg(theme::bg_elevated())
                            .border_1()
                            .border_color(theme::border_strong())
                            .p_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .child(
                                Icon::new(IconName::LoaderCircle)
                                    .size(px(28.))
                                    .text_color(theme::emerald_400()),
                            )
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text_white())
                                    .child(format!("Connecting to {}…", info.host_name)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme::text_muted())
                                    .child(match (info.transport, info.protocol) {
                                        (HostTransport::Direct, HostProtocol::Vnc) => {
                                            "Negotiating direct native RFB/VNC handshake"
                                        }
                                        (HostTransport::Direct, HostProtocol::Rdp) => {
                                            "Negotiating direct native RDP (TLS / CredSSP) handshake"
                                        }
                                        _ => "Negotiating Apache Guacamole handshake",
                                    }),
                            ),
                    ),
            )
        })
        // ---------------- DISCONNECTED / ERROR OVERLAY ----------------
        .when(!is_connecting && !info.connected, |stage| {
            let err_msg = last_error.unwrap_or_else(|| match info.transport {
                HostTransport::Direct => {
                    "Connection closed or host unreachable. Check hostname, port, and credentials."
                        .to_string()
                }
                HostTransport::Guacd => {
                    "Connection closed or guacd unreachable. Check host credentials and guacd status."
                        .to_string()
                }
            });
            stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x07090de0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(400.))
                            .rounded_2xl()
                            .bg(theme::bg_elevated())
                            .border_1()
                            .border_color(theme::rose_border())
                            .p_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(28.))
                                    .text_color(theme::rose_400()),
                            )
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text_white())
                                    .child("Session Disconnected"),
                            )
                            .child(
                                div()
                                    .text_center()
                                    .text_size(px(12.))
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
                                            .px(px(16.))
                                            .py(px(7.))
                                            .rounded_lg()
                                            .bg(theme::emerald_500())
                                            .text_size(px(12.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::text_dark())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::emerald_400()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.reconnect_active_session(cx);
                                            }))
                                            .child("Reconnect"),
                                    )
                                    .child(
                                        div()
                                            .id("vp-back-mc")
                                            .px(px(14.))
                                            .py(px(7.))
                                            .rounded_lg()
                                            .bg(theme::bg_pill())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .text_size(px(12.))
                                            .text_color(theme::text_secondary())
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.detach_session(window, cx);
                                            }))
                                            .child("Mission Control"),
                                    ),
                            ),
                    ),
            )
        })
        // ---------------- TOP-CENTER HUD TOAST ----------------
        .when_some(wb.hud_toast.as_ref(), |stage, toast| {
            let (bg, border, col) = match toast.kind.as_str() {
                "warning" => (theme::amber_bg_dark(), theme::amber_border(), theme::amber_200()),
                "key" | "type" => (rgba(0x0c1929ec).into(), theme::sky_border(), theme::sky_200()),
                _ => (rgba(0x091c16ec).into(), theme::emerald_border(), theme::emerald_200()),
            };
            stage.child(
                div()
                    .absolute()
                    .top(px(14.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(6.))
                            .rounded_full()
                            .bg(bg)
                            .border_1()
                            .border_color(border)
                            .shadow_md()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(col)
                            .child(toast.text.clone()),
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
                        .px(px(10.))
                        .py(px(4.))
                        .rounded_full()
                        .bg(rgba(0x0d1118de))
                        .border_1()
                        .border_color(theme::border_hairline())
                        .child(div().size(px(6.)).rounded_full().bg(focus_dot))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(focus_col)
                                .child(focus_text),
                        ),
                )
                .when_some(wb.hover_coords, |row, (hx, hy)| {
                    row.child(
                        div()
                            .px(px(8.))
                            .py(px(4.))
                            .rounded_full()
                            .bg(rgba(0x0d1118de))
                            .border_1()
                            .border_color(theme::border_hairline())
                            .font_family("Consolas")
                            .text_size(px(10.))
                            .text_color(theme::text_muted())
                            .child(format!("({hx}, {hy})")),
                    )
                }),
        )
        // ---------------- BOTTOM-CENTER AGENT / CO-PILOT / MCP BANNERS ----------------
        .when_some(awaiting_agent, |stage, run| {
            let pending_step_id = run.pending_approval_step_id.clone().unwrap_or_default();
            let pending_step_id_rej = pending_step_id.clone();
            let pending_desc = run
                .steps
                .iter()
                .find(|s| s.id == pending_step_id)
                .and_then(|s| s.action_summary.clone().or_else(|| s.thought.clone()))
                .unwrap_or_else(|| "Pending desktop action".to_string());
            stage.child(
                div()
                    .absolute()
                    .bottom(px(14.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(620.))
                            .px(px(16.))
                            .py(px(10.))
                            .rounded_xl()
                            .bg(theme::amber_bg_dark())
                            .border_1()
                            .border_color(theme::amber_border())
                            .shadow_lg()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(16.))
                                    .text_color(theme::amber_400()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::amber_300())
                                            .child("CO-PILOT APPROVAL REQUIRED"),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(theme::text_primary())
                                            .child(pending_desc),
                                    ),
                            )
                            .child(
                                div()
                                    .id("vp-approve-agent")
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded_lg()
                                    .bg(theme::emerald_500())
                                    .text_size(px(11.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text_dark())
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = AGENT_RUNNER.resolve_approval(&pending_step_id, true);
                                        this.refresh_all_snapshots(cx);
                                    }))
                                    .child("Approve"),
                            )
                            .child(
                                div()
                                    .id("vp-reject-agent")
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded_lg()
                                    .bg(theme::rose_bg())
                                    .border_1()
                                    .border_color(theme::rose_border())
                                    .text_size(px(11.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::rose_300())
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = AGENT_RUNNER.resolve_approval(&pending_step_id_rej, false);
                                        this.refresh_all_snapshots(cx);
                                    }))
                                    .child("Reject"),
                            ),
                    ),
            )
        })
        .when_some(pending_mcp, |stage, rec| {
            let aid = rec.id.clone();
            let aid_deny = rec.id.clone();
            let desc = format!("{} — {}", rec.tool, rec.label);
            stage.child(
                div()
                    .absolute()
                    .bottom(px(14.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(620.))
                            .px(px(16.))
                            .py(px(10.))
                            .rounded_xl()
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
                                            .text_size(px(11.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::amber_300())
                                            .child("EXTERNAL MCP ACTION PENDING"),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(theme::text_primary())
                                            .child(desc),
                                    ),
                            )
                            .child(
                                div()
                                    .id("vp-approve-mcp")
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded_lg()
                                    .bg(theme::emerald_500())
                                    .text_size(px(11.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text_dark())
                                    .cursor_pointer()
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
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded_lg()
                                    .bg(theme::rose_bg())
                                    .border_1()
                                    .border_color(theme::rose_border())
                                    .text_size(px(11.))
                                    .text_color(theme::rose_300())
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(ref s) = this.active_session {
                                            let _ = s.resolve_mcp_approval(&aid_deny, false);
                                            this.refresh_all_snapshots(cx);
                                        }
                                    }))
                                    .child("Deny"),
                            ),
                    ),
            )
        })
        .when_some(running_agent, |stage, run| {
            let step_txt = format!("AI Active · Step {}/{}", run.steps.len(), run.max_steps);
            stage.child(
                div()
                    .absolute()
                    .bottom(px(14.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(7.))
                            .rounded_full()
                            .bg(rgba(0x091c16ec))
                            .border_1()
                            .border_color(theme::emerald_border())
                            .shadow_lg()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(div().size(px(7.)).rounded_full().bg(theme::emerald_400()))
                            .child(
                                div()
                                    .font_family("Consolas")
                                    .text_size(px(11.))
                                    .text_color(theme::emerald_200())
                                    .child(step_txt),
                            )
                            .child(
                                div()
                                    .id("vp-takeover")
                                    .px(px(10.))
                                    .py(px(3.))
                                    .rounded_full()
                                    .bg(theme::rose_bg())
                                    .border_1()
                                    .border_color(theme::rose_border())
                                    .text_size(px(11.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::rose_200())
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        AGENT_RUNNER.stop_run();
                                        this.show_toast("Agent stopped — human takeover", "warning", cx);
                                        this.refresh_all_snapshots(cx);
                                    }))
                                    .child("Take Over (Esc)"),
                            ),
                    ),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::keystroke_to_x11_keysym;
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
    fn test_shifted_keysym_prefers_key_char() {
        let shift_a = Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Default::default()
            },
            key: "a".to_string(),
            key_char: Some("A".to_string()),
        };
        assert_eq!(keystroke_to_x11_keysym(&shift_a), Some('A' as u32));

        let shift_1 = Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Default::default()
            },
            key: "1".to_string(),
            key_char: Some("!".to_string()),
        };
        assert_eq!(keystroke_to_x11_keysym(&shift_1), Some('!' as u32));

        let ctrl_c = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Default::default()
            },
            key: "c".to_string(),
            key_char: Some("\x03".to_string()),
        };
        assert_eq!(keystroke_to_x11_keysym(&ctrl_c), Some('c' as u32));
    }
}
