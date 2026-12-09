use crate::state::AgentGuacWorkbench;
use crate::theme::{
    ScaleMode, accent_cyan, accent_indigo, bg_card, bg_elevated, bg_surface, border_subtle,
    status_green, status_red, text_muted, text_primary,
};
use agentguac_core::types::{ControlMode, HostProtocol, MonitorPreset};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::Input;
use gpui_component::{IconName, Sizable as _};

fn pill_btn(
    id: &'static str,
    label: &'static str,
    active: bool,
) -> Button {
    let b = Button::new(id).label(label).xsmall();
    if active { b.primary() } else { b.ghost() }
}

pub fn render_topbar(
    wb: &AgentGuacWorkbench,
    _window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    let session = wb.active_session.as_ref().map(|s| s.get_info());
    let has_sess = session.is_some();

    div()
        .w_full()
        .h(px(46.))
        .px_3()
        .flex()
        .items_center()
        .justify_between()
        .bg(bg_surface())
        .border_b_1()
        .border_color(border_subtle())
        // Left: Brand + Active Session Badge + Detach/End
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id("brand-logo")
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(bg_card())
                        .border_1()
                        .border_color(border_subtle())
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.active_session.is_some() {
                                this.detach_session(window, cx);
                            }
                        }))
                        .child(div().size(px(8.)).rounded_full().bg(accent_indigo()))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(text_primary())
                                .child("AgentGuac"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(accent_cyan())
                                .child("NATIVE"),
                        ),
                )
                .when_some(session.as_ref(), |row, info| {
                    let proto_label = match info.protocol {
                        HostProtocol::Sandbox => "SANDBOX",
                        HostProtocol::Rdp => "RDP",
                        HostProtocol::Vnc => "VNC",
                    };
                    let sess_id_end = info.id.clone();
                    row.child(
                        div()
                            .id("top-host-switcher")
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(bg_card())
                            .border_1()
                            .border_color(if wb.host_switcher_open {
                                accent_indigo()
                            } else {
                                border_subtle()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.host_switcher_open = !this.host_switcher_open;
                                this.clipboard_popover_open = false;
                                this.display_popover_open = false;
                                cx.notify();
                            }))
                            .child(div().size(px(7.)).rounded_full().bg(if info.connected {
                                status_green()
                            } else {
                                status_red()
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(text_primary())
                                    .child(info.host_name.clone()),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded_sm()
                                    .bg(bg_elevated())
                                    .text_color(accent_cyan())
                                    .text_xs()
                                    .child(proto_label),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(text_muted())
                                    .child(format!("{}×{} ▾", info.width, info.height)),
                            ),
                    )
                    .child(
                        Button::new("top-detach")
                            .label("Detach")
                            .xsmall()
                            .ghost()
                            .tooltip("Return to Mission Control while keeping this session running headless for AI/MCP agents")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.detach_session(window, cx);
                            })),
                    )
                    .child(
                        Button::new("top-end-session")
                            .label("End")
                            .xsmall()
                            .danger()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.end_session(&sess_id_end, window, cx);
                            })),
                    )
                }),
        )
        // Center: Control Mode Segmented Bar
        .when_some(session.as_ref(), |bar, info| {
            let mode = info.control_mode;
            let modes = [
                ("cm-human", "Human", ControlMode::Human),
                ("cm-copilot", "Co-Pilot", ControlMode::Copilot),
                ("cm-auto", "Auto", ControlMode::Autonomous),
                ("cm-watch", "Watch", ControlMode::Watch),
            ];
            bar.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_1p5()
                    .py_0p5()
                    .rounded_md()
                    .bg(bg_card())
                    .border_1()
                    .border_color(border_subtle())
                    .children(modes.into_iter().map(|(id, label, m)| {
                        pill_btn(id, label, mode == m).on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(ref s) = this.active_session {
                                s.set_control_mode(m);
                                this.refresh_all_snapshots(cx);
                            }
                        }))
                    })),
            )
        })
        // Right: Quick Keys, Clipboard, Grid, Scale, Display, PNG, Sidebar
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .when(has_sess, |row| {
                    row.child(
                        Button::new("top-hk-win")
                            .label("Win")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.send_human_hotkey(&["win"], cx);
                            })),
                    )
                    .child(
                        Button::new("top-hk-winr")
                            .label("Win+R")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.send_human_hotkey(&["win", "r"], cx);
                            })),
                    )
                    .child(
                        Button::new("top-hk-cad")
                            .label("CAD")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.send_human_hotkey(&["ctrl", "alt", "del"], cx);
                            })),
                    )
                    .child(
                        pill_btn("top-clip", "Clip", wb.clipboard_popover_open).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.clipboard_popover_open = !this.clipboard_popover_open;
                                this.display_popover_open = false;
                                if this.clipboard_popover_open
                                    && let Some(ref s) = this.active_session {
                                        let txt = s.clipboard_text();
                                        this.clipboard_input
                                            .update(cx, |st, cx| st.set_value(txt, window, cx));
                                    }
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        pill_btn("top-grid", "Grid", wb.show_grid).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.show_grid = !this.show_grid;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .px_1()
                            .py_0p5()
                            .rounded_md()
                            .bg(bg_card())
                            .border_1()
                            .border_color(border_subtle())
                            .child(
                                pill_btn("top-fit", "FIT", wb.scale_mode == ScaleMode::Fit).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.scale_mode = ScaleMode::Fit;
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(
                                pill_btn("top-fill", "FILL", wb.scale_mode == ScaleMode::Fill).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.scale_mode = ScaleMode::Fill;
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(
                                pill_btn("top-1to1", "1:1", wb.scale_mode == ScaleMode::Native).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.scale_mode = ScaleMode::Native;
                                        cx.notify();
                                    }),
                                ),
                            ),
                    )
                    .child(
                        pill_btn("top-display", "Display", wb.display_popover_open).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.display_popover_open = !this.display_popover_open;
                                this.clipboard_popover_open = false;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        Button::new("top-png")
                            .label("PNG")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_png_snapshot(cx);
                            })),
                    )
                })
                .child(
                    Button::new("top-sidebar-toggle")
                        .icon(if wb.show_sidebar {
                            IconName::PanelRightClose
                        } else {
                            IconName::PanelRightOpen
                        })
                        .xsmall()
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_sidebar = !this.show_sidebar;
                            cx.notify();
                        })),
                ),
        )
}

pub fn render_topbar_popovers(
    wb: &AgentGuacWorkbench,
    _window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> Option<impl IntoElement> {
    if !wb.clipboard_popover_open && !wb.display_popover_open && !wb.host_switcher_open {
        return None;
    }

    if wb.host_switcher_open {
        let hosts = wb.hosts.clone();
        let active_hid = wb.active_session.as_ref().map(|s| s.host.id.clone());
        return Some(
            div()
                .id("topbar-host-popover")
                .absolute()
                .top(px(52.))
                .left(px(120.))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .w(px(300.))
                        .p_2p5()
                        .rounded_lg()
                        .bg(bg_card())
                        .border_1()
                        .border_color(border_subtle())
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .pb_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(text_primary())
                                        .child("Switch Host / Session"),
                                )
                                .child(
                                    Button::new("hs-close")
                                        .icon(IconName::Close)
                                        .xsmall()
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.host_switcher_open = false;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .children(hosts.into_iter().enumerate().map(|(ix, h)| {
                            let is_cur = active_hid.as_deref() == Some(h.id.as_str());
                            let hid = h.id.clone();
                            Button::new(("hs-item", ix))
                                .label(format!(
                                    "{} ({})",
                                    h.name,
                                    if h.protocol == HostProtocol::Sandbox {
                                        "Sandbox"
                                    } else if h.protocol == HostProtocol::Vnc {
                                        "VNC"
                                    } else {
                                        "RDP"
                                    }
                                ))
                                .xsmall()
                                .with_variant(if is_cur {
                                    gpui_component::button::ButtonVariant::Primary
                                } else {
                                    gpui_component::button::ButtonVariant::Ghost
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.host_switcher_open = false;
                                    this.launch_host(&hid, window, cx);
                                }))
                        })),
                ),
        );
    }

    let content = if wb.clipboard_popover_open {
        div()
            .w(px(360.))
            .p_3()
            .rounded_lg()
            .bg(bg_card())
            .border_1()
            .border_color(border_subtle())
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(text_primary())
                            .child("Remote Windows Clipboard Sync"),
                    )
                    .child(
                        Button::new("clip-close")
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.clipboard_popover_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(Input::new(&wb.clipboard_input))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        Button::new("clip-send")
                            .label("Send to PC")
                            .xsmall()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sync_clipboard_to_remote(cx);
                            })),
                    )
                    .child(
                        Button::new("clip-from-local")
                            .label("From Local PC")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.paste_from_local_clipboard(window, cx);
                            })),
                    )
                    .child(
                        Button::new("clip-to-local")
                            .label("Copy to Local")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.pull_remote_clipboard_to_local(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    } else {
        let info = wb.active_session.as_ref().map(|s| s.get_info());
        let presets: &[(&str, u32, u32)] = &[
            ("1280×720 (HD)", 1280, 720),
            ("1600×900", 1600, 900),
            ("1920×1080 (FHD)", 1920, 1080),
            ("2560×1440 (QHD)", 2560, 1440),
        ];
        let monitors = [
            ("mon-primary", "Primary", MonitorPreset::Primary),
            ("mon-all", "All Monitors", MonitorPreset::All),
            ("mon-1", "Display 1", MonitorPreset::Monitor1),
            ("mon-2", "Display 2", MonitorPreset::Monitor2),
        ];
        div()
            .w(px(340.))
            .p_3()
            .rounded_lg()
            .bg(bg_card())
            .border_1()
            .border_color(border_subtle())
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(text_primary())
                            .child("Display Resolution & Monitors"),
                    )
                    .child(
                        Button::new("disp-close")
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.display_popover_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(div().text_xs().text_color(text_muted()).child("Resolution Presets"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1p5()
                    .children(presets.iter().enumerate().map(|(i, (lbl, w, h))| {
                        let w = *w;
                        let h = *h;
                        Button::new(("res-preset", i))
                            .label(*lbl)
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(ref s) = this.active_session {
                                    let (nw, nh) = s.request_resize(w, h);
                                    this.resize_w_input
                                        .update(cx, |st, cx| st.set_value(nw.to_string(), window, cx));
                                    this.resize_h_input
                                        .update(cx, |st, cx| st.set_value(nh.to_string(), window, cx));
                                    this.refresh_all_snapshots(cx);
                                }
                            }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(div().w(px(80.)).child(Input::new(&wb.resize_w_input).small()))
                    .child(div().text_xs().text_color(text_muted()).child("×"))
                    .child(div().w(px(80.)).child(Input::new(&wb.resize_h_input).small()))
                    .child(
                        Button::new("res-apply")
                            .label("Apply")
                            .xsmall()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let w = this
                                    .resize_w_input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .parse::<u32>()
                                    .unwrap_or(1280);
                                let h = this
                                    .resize_h_input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .parse::<u32>()
                                    .unwrap_or(720);
                                if let Some(ref s) = this.active_session {
                                    s.request_resize(w, h);
                                    this.refresh_all_snapshots(cx);
                                }
                            })),
                    ),
            )
            .child(div().text_xs().text_color(text_muted()).child("Monitor Preset (RDP)"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(monitors.into_iter().map(|(id, lbl, preset)| {
                        let active = info
                            .as_ref()
                            .map(|i| i.monitor_preset == preset)
                            .unwrap_or(false);
                        pill_btn(id, lbl, active).on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(ref s) = this.active_session {
                                s.set_monitor_preset(preset);
                                this.refresh_all_snapshots(cx);
                            }
                        }))
                    })),
            )
            .into_any_element()
    };

    Some(
        div()
            .id("topbar-popover-layer")
            .absolute()
            .top(px(52.))
            .right(px(16.))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(content),
    )
}
