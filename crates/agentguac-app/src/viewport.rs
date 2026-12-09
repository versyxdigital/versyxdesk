use crate::state::AgentGuacWorkbench;
use crate::theme::{
    ScaleMode, accent_cyan, accent_indigo, bg_canvas, bg_card, border_subtle, status_amber,
    status_green, text_muted, text_primary,
};
use agentguac_core::agent::runner::AGENT_RUNNER;
use agentguac_core::types::{McpActivityStatus, SessionInfo};
use gpui::{
    Bounds, Context, ExternalPaths, ImageSource, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point,
    ScrollWheelEvent, Styled as _, StyledImage as _, Window, canvas, div, fill, img,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::Sizable as _;
use gpui_component::button::{Button, ButtonVariants as _};

#[derive(Clone, Copy)]
struct RenderGeometry {
    offset_x: f32,
    offset_y: f32,
    draw_w: f32,
    draw_h: f32,
    scale: f32,
}

fn compute_geometry(
    viewport_w: f32,
    viewport_h: f32,
    desktop_w: f32,
    desktop_h: f32,
    mode: ScaleMode,
) -> RenderGeometry {
    let vw = viewport_w.max(1.0);
    let vh = viewport_h.max(1.0);
    let dw = desktop_w.max(1.0);
    let dh = desktop_h.max(1.0);

    let scale = match mode {
        ScaleMode::Fit => (vw / dw).min(vh / dh).max(0.01),
        ScaleMode::Fill => (vw / dw).max(vh / dh).max(0.01),
        ScaleMode::Native => 1.0,
    };

    let draw_w = dw * scale;
    let draw_h = dh * scale;
    let offset_x = (vw - draw_w) * 0.5;
    let offset_y = (vh - draw_h) * 0.5;
    RenderGeometry {
        offset_x,
        offset_y,
        draw_w,
        draw_h,
        scale,
    }
}

fn map_window_point_to_desktop(
    pos: Point<Pixels>,
    bounds: Option<Bounds<Pixels>>,
    desktop_w: u32,
    desktop_h: u32,
    mode: ScaleMode,
) -> Option<(i32, i32)> {
    let b = bounds?;
    let vw: f32 = b.size.width.into();
    let vh: f32 = b.size.height.into();
    let geom = compute_geometry(vw, vh, desktop_w as f32, desktop_h as f32, mode);
    let lx: f32 = (pos.x - b.origin.x).into();
    let ly: f32 = (pos.y - b.origin.y).into();

    let dx = ((lx - geom.offset_x) / geom.scale).round() as i32;
    let dy = ((ly - geom.offset_y) / geom.scale).round() as i32;
    Some((
        dx.clamp(0, desktop_w.saturating_sub(1) as i32),
        dy.clamp(0, desktop_h.saturating_sub(1) as i32),
    ))
}

pub fn render_viewport(
    wb: &AgentGuacWorkbench,
    info: &SessionInfo,
    _window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    let dw = info.width;
    let dh = info.height;
    let bounds_cell = wb.viewport_bounds.clone();
    let mode = wb.scale_mode;

    let vb = bounds_cell.get();
    let geom = vb
        .map(|b| compute_geometry(b.size.width.into(), b.size.height.into(), dw as f32, dh as f32, mode))
        .unwrap_or(RenderGeometry {
            offset_x: 0.0,
            offset_y: 0.0,
            draw_w: dw as f32,
            draw_h: dh as f32,
            scale: 1.0,
        });

    let bounds_down = bounds_cell.clone();
    let bounds_up = bounds_cell.clone();
    let bounds_move = bounds_cell.clone();
    let bounds_wheel = bounds_cell.clone();

    let pending_step = wb.active_run.as_ref().and_then(|run| {
        run.pending_approval_step_id.as_ref().and_then(|sid| {
            run.steps.iter().find(|s| &s.id == sid).cloned()
        })
    });
    let pending_mcp = wb
        .mcp_activities
        .iter()
        .find(|a| a.status == McpActivityStatus::AwaitingApproval)
        .cloned();

    div()
        .id("desktop-viewport-container")
        .relative()
        .size_full()
        .overflow_hidden()
        .bg(bg_canvas())
        .key_context("RemoteDesktopViewport")
        .track_focus(&wb.viewport_focus)
        .on_any_mouse_down(cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
            this.focus_viewport(window, cx);
            let bit = AgentGuacWorkbench::mouse_button_bit(evt.button);
            if bit == 0 {
                return;
            }
            if let Some((dx, dy)) =
                map_window_point_to_desktop(evt.position, bounds_down.get(), dw, dh, mode)
            {
                this.pressed_mouse_mask |= bit;
                if let Some(ref s) = this.active_session {
                    s.send_human_mouse(dx, dy, this.pressed_mouse_mask as i32);
                }
                cx.notify();
            }
        }))
        .capture_any_mouse_up(cx.listener(move |this, evt: &MouseUpEvent, _, _cx| {
            let bit = AgentGuacWorkbench::mouse_button_bit(evt.button);
            if bit == 0 {
                return;
            }
            this.pressed_mouse_mask &= !bit;
            if let Some((dx, dy)) =
                map_window_point_to_desktop(evt.position, bounds_up.get(), dw, dh, mode)
                && let Some(ref s) = this.active_session {
                    s.send_human_mouse(dx, dy, this.pressed_mouse_mask as i32);
                }
        }))
        .on_mouse_move(cx.listener(move |this, evt: &MouseMoveEvent, _, _cx| {
            if let Some((dx, dy)) =
                map_window_point_to_desktop(evt.position, bounds_move.get(), dw, dh, mode)
                && let Some(ref s) = this.active_session {
                    s.send_human_mouse(dx, dy, this.pressed_mouse_mask as i32);
                }
        }))
        .on_scroll_wheel(cx.listener(move |this, evt: &ScrollWheelEvent, _, _cx| {
            if let Some((dx, dy)) =
                map_window_point_to_desktop(evt.position, bounds_wheel.get(), dw, dh, mode)
            {
                let delta_y: f32 = evt.delta.pixel_delta(px(24.)).y.into();
                let bit = if delta_y > 0.0 { 8 } else { 16 };
                if let Some(ref s) = this.active_session {
                    s.send_human_mouse(dx, dy, bit);
                    s.send_human_mouse(dx, dy, this.pressed_mouse_mask as i32);
                }
            }
        }))
        .on_key_down(cx.listener(|this, evt, _, cx| {
            this.handle_viewport_key_down(evt, cx);
        }))
        .on_key_up(cx.listener(|this, evt, _, cx| {
            this.handle_viewport_key_up(evt, cx);
        }))
        .on_modifiers_changed(cx.listener(|this, evt, _, cx| {
            this.handle_modifiers_changed(evt, cx);
        }))
        .drag_over::<ExternalPaths>(|style, _, _, _| {
            style.border_2().border_color(accent_cyan())
        })
        .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
            this.stage_dropped_files(paths.paths(), cx);
        }))
        // Invisible bounds tracker updating real viewport bounds every layout
        .child(
            canvas(
                move |bounds, _, _| {
                    bounds_cell.set(Some(bounds));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        // Positioned Live Remote Desktop Framebuffer Texture (`RenderImage`)
        .when_some(wb.current_render_image.clone(), |root, render_img| {
            root.child(
                div()
                    .absolute()
                    .left(px(geom.offset_x))
                    .top(px(geom.offset_y))
                    .w(px(geom.draw_w))
                    .h(px(geom.draw_h))
                    .child(
                        img(ImageSource::Render(render_img))
                            .size_full()
                            .object_fit(gpui::ObjectFit::Fill),
                    ),
            )
        })
        // Cyan 100px Native Coordinate Grid Overlay
        .when(wb.show_grid, |root| {
            root.child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _cx| {
                        let line_color = rgba(0x22d3ee55);
                        let major_color = rgba(0x22d3ee88);
                        let gx0: f32 = bounds.origin.x.into();
                        let gy0: f32 = bounds.origin.y.into();

                        let mut x = 0u32;
                        while x <= dw {
                            let sx = gx0 + geom.offset_x + (x as f32) * geom.scale;
                            let col = if x.is_multiple_of(500) { major_color } else { line_color };
                            window.paint_quad(fill(
                                Bounds::new(
                                    Point::new(px(sx), px(gy0 + geom.offset_y)),
                                    gpui::size(px(1.), px(geom.draw_h)),
                                ),
                                col,
                            ));
                            x += 100;
                        }

                        let mut y = 0u32;
                        while y <= dh {
                            let sy = gy0 + geom.offset_y + (y as f32) * geom.scale;
                            let col = if y.is_multiple_of(500) { major_color } else { line_color };
                            window.paint_quad(fill(
                                Bounds::new(
                                    Point::new(px(gx0 + geom.offset_x), px(sy)),
                                    gpui::size(px(geom.draw_w), px(1.)),
                                ),
                                col,
                            ));
                            y += 100;
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
        })
        // Live AI Cursor Reticle & Label Overlay
        .when_some(wb.agent_cursor.as_ref(), |root, cur| {
            let cx_px = geom.offset_x + (cur.x as f32) * geom.scale;
            let cy_px = geom.offset_y + (cur.y as f32) * geom.scale;
            let fx_px = cur.from_x.map(|fx| geom.offset_x + (fx as f32) * geom.scale);
            let fy_px = cur.from_y.map(|fy| geom.offset_y + (fy as f32) * geom.scale);
            let reticle_border = if cur.action == "preview" {
                status_amber()
            } else {
                accent_cyan()
            };
            root.when_some(fx_px.zip(fy_px), |el, (x0, y0)| {
                el.child(
                    div()
                        .absolute()
                        .left(px(x0 - 5.))
                        .top(px(y0 - 5.))
                        .size(px(10.))
                        .rounded_full()
                        .border_1()
                        .border_color(accent_indigo()),
                )
            })
            .child(
                div()
                    .absolute()
                    .left(px(cx_px - 10.))
                    .top(px(cy_px - 10.))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .size(px(20.))
                            .rounded_full()
                            .border_2()
                            .border_color(reticle_border)
                            .bg(rgba(0x22d3ee33)),
                    )
                    .when(!cur.label.is_empty(), |pill| {
                        pill.child(
                            div()
                                .px_2()
                                .py(px(2.))
                                .rounded_md()
                                .bg(bg_card())
                                .border_1()
                                .border_color(reticle_border)
                                .text_xs()
                                .text_color(text_primary())
                                .child(cur.label.clone()),
                        )
                    }),
            )
        })
        // Top-Center Live HUD Toast Pill
        .when_some(wb.hud_toast.as_ref(), |root, toast| {
            let badge_col = match toast.kind.as_str() {
                "warning" => status_amber(),
                "key" | "type" => accent_cyan(),
                _ => accent_indigo(),
            };
            root.child(
                div()
                    .absolute()
                    .top(px(14.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .bg(bg_card())
                            .border_1()
                            .border_color(badge_col)
                            .shadow_md()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().size(px(7.)).rounded_full().bg(badge_col))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(text_primary())
                                    .child(toast.text.clone()),
                            ),
                    ),
            )
        })
        // Bottom-Center Floating Co-Pilot / MCP Approval Gate Banner
        .when(pending_step.is_some() || pending_mcp.is_some(), |root| {
            let (title, summary, is_mcp, id_val) = if let Some(ref mcp) = pending_mcp {
                (
                    "MCP Co-Pilot Gate Awaiting Approval",
                    format!("{} — {}", mcp.tool, mcp.label),
                    true,
                    mcp.id.clone(),
                )
            } else {
                let step = pending_step.as_ref().unwrap();
                (
                    "Agent Co-Pilot Awaiting Approval",
                    step.action_summary
                        .clone()
                        .unwrap_or_else(|| "Confirm desktop action".into()),
                    false,
                    step.id.clone(),
                )
            };
            let id_yes = id_val.clone();
            let id_no = id_val;

            root.child(
                div()
                    .absolute()
                    .bottom(px(18.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .px_4()
                            .py_2p5()
                            .rounded_lg()
                            .bg(bg_card())
                            .border_1()
                            .border_color(status_amber())
                            .shadow_xl()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(status_amber())
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(text_primary())
                                            .child(summary),
                                    ),
                            )
                            .child(
                                Button::new("vp-gate-approve")
                                    .label("Approve")
                                    .xsmall()
                                    .success()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if is_mcp {
                                            if let Some(ref s) = this.active_session {
                                                s.resolve_mcp_approval(&id_yes, true);
                                            }
                                        } else {
                                            AGENT_RUNNER.resolve_approval(&id_yes, true);
                                        }
                                        this.refresh_all_snapshots(cx);
                                    })),
                            )
                            .child(
                                Button::new("vp-gate-deny")
                                    .label("Deny")
                                    .xsmall()
                                    .danger()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if is_mcp {
                                            if let Some(ref s) = this.active_session {
                                                s.resolve_mcp_approval(&id_no, false);
                                            }
                                        } else {
                                            AGENT_RUNNER.resolve_approval(&id_no, false);
                                        }
                                        this.refresh_all_snapshots(cx);
                                    })),
                            ),
                    ),
            )
        })
        // Bottom-left focus & DnD hint pill
        .child(
            div()
                .absolute()
                .bottom(px(8.))
                .left(px(10.))
                .px_2()
                .py_0p5()
                .rounded_sm()
                .bg(rgba(0x070b12bb))
                .border_1()
                .border_color(border_subtle())
                .text_xs()
                .text_color(if wb.viewport_focus.is_focused(_window) {
                    status_green()
                } else {
                    text_muted()
                })
                .child(if wb.viewport_focus.is_focused(_window) {
                    "Keyboard Focused · Drop files to upload"
                } else {
                    "Click desktop to type · Drop files to upload"
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::keystroke_to_x11_keysym;
    use gpui::{Keystroke, size};

    #[test]
    fn viewport_coordinate_mapping_across_scale_modes() {
        // Viewport 1000x800, desktop 1280x720 -> Fit scale = min(1000/1280=0.78125, 800/720=1.1111) = 0.78125
        // draw_w = 1000, draw_h = 562.5, offset_x = 0, offset_y = 118.75
        let bounds = Bounds::new(Point::new(px(100.), px(50.)), size(px(1000.), px(800.)));

        // Center of viewport (600, 450) -> center of 1280x720 desktop (640, 360)
        let center_fit = map_window_point_to_desktop(
            Point::new(px(600.), px(450.)),
            Some(bounds),
            1280,
            720,
            ScaleMode::Fit,
        )
        .unwrap();
        assert_eq!(center_fit, (640, 360));

        // Fill mode scales by 800/720 = 1.11111, center still maps to (640, 360)
        let center_fill = map_window_point_to_desktop(
            Point::new(px(600.), px(450.)),
            Some(bounds),
            1280,
            720,
            ScaleMode::Fill,
        )
        .unwrap();
        assert_eq!(center_fill, (640, 360));

        // 1:1 Native mode with small viewport still clamps cleanly within [0..dw-1, 0..dh-1]
        let corner_native = map_window_point_to_desktop(
            Point::new(px(100.), px(50.)),
            Some(bounds),
            1280,
            720,
            ScaleMode::Native,
        )
        .unwrap();
        assert!(corner_native.0 >= 0 && corner_native.1 >= 0);
        assert!(corner_native.0 < 1280 && corner_native.1 < 720);
    }

    #[test]
    fn gpui_keystroke_to_x11_keysym_mapping() {
        let ks_enter = Keystroke {
            modifiers: Default::default(),
            key: "enter".into(),
            key_char: None,
        };
        assert_eq!(keystroke_to_x11_keysym(&ks_enter), Some(0xff0d));

        let ks_a = Keystroke {
            modifiers: Default::default(),
            key: "a".into(),
            key_char: Some("a".into()),
        };
        assert_eq!(keystroke_to_x11_keysym(&ks_a), Some('a' as u32));
    }
}
