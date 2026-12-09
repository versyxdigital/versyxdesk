use crate::state::AgentGuacWorkbench;
use crate::theme::{
    accent_cyan, accent_indigo, bg_canvas, bg_card, bg_elevated, border_subtle, status_amber,
    status_green, text_muted, text_primary,
};
use agentguac_core::store::config::CONFIG_STORE;
use agentguac_core::types::HostProtocol;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::Sizable as _;

pub fn render_launcher(
    wb: &AgentGuacWorkbench,
    _window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    let g_cfg = CONFIG_STORE.get_guacd_config();
    let guacd_ok = wb
        .guacd_probe
        .as_ref()
        .map(|p| p.reachable)
        .unwrap_or(false);
    let harness_count = wb
        .discovered_harnesses
        .iter()
        .filter(|h| h.found)
        .count();
    let ollama_ok = wb
        .ollama_discovery
        .as_ref()
        .map(|o| o.reachable)
        .unwrap_or(false);
    let ollama_models = wb
        .ollama_discovery
        .as_ref()
        .map(|o| o.models.len())
        .unwrap_or(0);

    let active_sessions = wb.sessions.clone();
    let saved_hosts: Vec<_> = wb
        .hosts
        .iter()
        .filter(|h| h.id != "sandbox-win11")
        .cloned()
        .collect();

    div()
        .id("mission-control-scroll")
        .size_full()
        .bg(bg_canvas())
        .p_6()
        .overflow_y_scrollbar()
        .child(
            div()
                .max_w(px(1080.))
                .mx_auto()
                .flex()
                .flex_col()
                .gap_5()
                // Header Row
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xl()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(text_primary())
                                        .child("Mission Control"),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(text_muted())
                                        .child(format!(
                                            "Native Rust Windows 11 & Remote PC Workbench · Local MCP: http://127.0.0.1:{}/mcp",
                                            wb.server_port
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new("mc-refresh")
                                        .label("Refresh Status")
                                        .small()
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.trigger_discovery(cx);
                                            this.refresh_all_snapshots(cx);
                                        })),
                                )
                                .child(
                                    Button::new("mc-add-host")
                                        .label("+ Add Windows PC")
                                        .small()
                                        .primary()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_new_host_modal(window, cx);
                                        })),
                                ),
                        ),
                )
                // Active Persistent / Headless Sessions Banner
                .when(!active_sessions.is_empty(), |col| {
                    col.child(
                        div()
                            .p_4()
                            .rounded_lg()
                            .bg(bg_card())
                            .border_1()
                            .border_color(accent_indigo())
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
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(text_primary())
                                            .child(format!(
                                                "Active Persistent Sessions ({})",
                                                active_sessions.len()
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(text_muted())
                                            .child("Keep sessions alive for headless MCP/Agent operation or reattach instantly"),
                                    ),
                            )
                            .children(active_sessions.into_iter().map(|sess| {
                                let sid_attach = sess.id.clone();
                                let sid_end = sess.id.clone();
                                div()
                                    .p_2p5()
                                    .rounded_md()
                                    .bg(bg_elevated())
                                    .border_1()
                                    .border_color(border_subtle())
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(div().size(px(8.)).rounded_full().bg(status_green()))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(text_primary())
                                                    .child(sess.host_name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .py(px(1.))
                                                    .rounded_sm()
                                                    .bg(bg_card())
                                                    .text_xs()
                                                    .text_color(status_amber())
                                                    .child("HEADLESS"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(text_muted())
                                                    .child(format!("{}×{} · {}", sess.width, sess.height, sess.id)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                Button::new(("attach-sess", sess.id.len()))
                                                    .label("Attach")
                                                    .xsmall()
                                                    .primary()
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        if let Some(found) =
                                                            agentguac_core::guac::session_manager::SESSION_MANAGER
                                                                .get_session(&sid_attach)
                                                        {
                                                            this.attach_session(found, window, cx);
                                                        }
                                                    })),
                                            )
                                            .child(
                                                Button::new(("end-sess", sess.id.len()))
                                                    .label("End")
                                                    .xsmall()
                                                    .danger()
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.end_session(&sid_end, window, cx);
                                                    })),
                                            ),
                                    )
                            })),
                    )
                })
                // Infrastructure Telemetry Strip
                .child(
                    div()
                        .grid()
                        .grid_cols(3)
                        .gap_3()
                        .child(
                            div()
                                .p_3p5()
                                .rounded_lg()
                                .bg(bg_card())
                                .border_1()
                                .border_color(border_subtle())
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(div().text_xs().text_color(text_muted()).child("Apache guacd"))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(if guacd_ok { status_green() } else { status_amber() })
                                                .child(if guacd_ok { "ONLINE" } else { "OFFLINE" }),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(text_primary())
                                        .child(format!("{}:{}", g_cfg.host, g_cfg.port)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(text_muted())
                                        .child("Required only for external RDP/VNC PCs"),
                                ),
                        )
                        .child(
                            div()
                                .p_3p5()
                                .rounded_lg()
                                .bg(bg_card())
                                .border_1()
                                .border_color(border_subtle())
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(div().text_xs().text_color(text_muted()).child("Local Ollama"))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(if ollama_ok { status_green() } else { text_muted() })
                                                .child(if ollama_ok { "REACHABLE" } else { "OFFLINE" }),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(text_primary())
                                        .child(format!("{ollama_models} local models")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(text_muted())
                                        .child(wb.sanitized_config.providers.ollama.base_url.clone()),
                                ),
                        )
                        .child(
                            div()
                                .p_3p5()
                                .rounded_lg()
                                .bg(bg_card())
                                .border_1()
                                .border_color(border_subtle())
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(div().text_xs().text_color(text_muted()).child("CLI Harnesses"))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(accent_cyan())
                                                .child(format!("{harness_count} DETECTED")),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(text_primary())
                                        .child("Claude · Codex · OpenCode · Gemini"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(text_muted())
                                        .child("Configurable in right sidebar -> Providers"),
                                ),
                        ),
                )
                // Hero Card: Launch Windows 11 Sandbox
                .child(
                    div()
                        .p_5()
                        .rounded_lg()
                        .bg(bg_card())
                        .border_1()
                        .border_color(accent_indigo())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_lg()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(text_primary())
                                                .child("Windows 11 Agent Sandbox"),
                                        )
                                        .child(
                                            div()
                                                .px_2()
                                                .py(px(2.))
                                                .rounded_sm()
                                                .bg(bg_elevated())
                                                .text_xs()
                                                .text_color(accent_cyan())
                                                .child("BUILT-IN"),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(text_muted())
                                        .child("Zero-setup interactive Windows 11 desktop simulator in pure Rust (Notepad, PowerShell, Calculator, Explorer, Run Dialog, Clipboard, DVR & MCP)."),
                                ),
                        )
                        .child(
                            Button::new("mc-launch-sandbox")
                                .label("Launch Sandbox")
                                .primary()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.launch_host("sandbox-win11", window, cx);
                                })),
                        ),
                )
                // Saved Remote Windows Hosts Grid
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(text_primary())
                                .child(format!("Saved Windows PCs ({})", saved_hosts.len())),
                        )
                        .child(
                            div()
                                .grid()
                                .grid_cols(2)
                                .gap_3()
                                .children(saved_hosts.into_iter().enumerate().map(|(ix, host)| {
                                    let hid_connect = host.id.clone();
                                    let hid_edit = host.id.clone();
                                    let hid_test = host.id.clone();
                                    let hid_del = host.id.clone();
                                    let proto = match host.protocol {
                                        HostProtocol::Rdp => "RDP",
                                        HostProtocol::Vnc => "VNC",
                                        HostProtocol::Sandbox => "SANDBOX",
                                    };
                                    let test_status = wb.host_test_results.get(&host.id).cloned();
                                    let locked_count = host.guardrails.blocked_hotkeys.len();
                                    let zone_count = host.guardrails.protected_zones.len();

                                    div()
                                        .p_4()
                                        .rounded_lg()
                                        .bg(bg_card())
                                        .border_1()
                                        .border_color(border_subtle())
                                        .flex()
                                        .flex_col()
                                        .justify_between()
                                        .gap_3()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .text_sm()
                                                                .font_weight(gpui::FontWeight::BOLD)
                                                                .text_color(text_primary())
                                                                .child(host.name.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .px_1p5()
                                                                .py(px(1.))
                                                                .rounded_sm()
                                                                .bg(bg_elevated())
                                                                .text_xs()
                                                                .text_color(accent_cyan())
                                                                .child(proto),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(text_muted())
                                                        .child(format!(
                                                            "{}:{} · {}×{}",
                                                            host.hostname,
                                                            host.port,
                                                            host.width.unwrap_or(1920),
                                                            host.height.unwrap_or(1080)
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(text_muted())
                                                        .child(format!(
                                                            "Guardrails: {locked_count} hotkeys blocked · {zone_count} protected zones"
                                                        )),
                                                )
                                                .when_some(test_status, |el, msg| {
                                                    el.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(accent_cyan())
                                                            .child(msg),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    Button::new(("host-connect", ix))
                                                        .label("Connect")
                                                        .xsmall()
                                                        .primary()
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.launch_host(&hid_connect, window, cx);
                                                        })),
                                                )
                                                .child(
                                                    Button::new(("host-test", ix))
                                                        .label("Test")
                                                        .xsmall()
                                                        .ghost()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.test_host_connection(hid_test.clone(), cx);
                                                        })),
                                                )
                                                .child(
                                                    Button::new(("host-edit", ix))
                                                        .label("Edit")
                                                        .xsmall()
                                                        .ghost()
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            this.open_edit_host_modal(&hid_edit, window, cx);
                                                        })),
                                                )
                                                .child(
                                                    Button::new(("host-del", ix))
                                                        .label("Delete")
                                                        .xsmall()
                                                        .danger()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            CONFIG_STORE.delete_host(&hid_del);
                                                            this.refresh_all_snapshots(cx);
                                                        })),
                                                ),
                                        )
                                })),
                        ),
                ),
        )
}
