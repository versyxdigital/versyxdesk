use crate::state::AgentGuacWorkbench;
use crate::theme::{self, SidebarTab};
use agentguac_core::guac::session_manager::SESSION_MANAGER;
use agentguac_core::store::config::CONFIG_STORE;
use agentguac_core::types::{HostProtocol, HostPublicConfig};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};

pub fn render_launcher(
    wb: &AgentGuacWorkbench,
    _window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    let guacd_ok = wb.guacd_probe.as_ref().map(|p| p.reachable).unwrap_or(false);
    let guacd_ms = wb
        .guacd_probe
        .as_ref()
        .and_then(|p| p.latency_ms)
        .unwrap_or(0);
    let guacd_addr = format!(
        "{}:{}",
        wb.sanitized_config.guacd.host, wb.sanitized_config.guacd.port
    );

    let ollama_ok = wb
        .ollama_discovery
        .as_ref()
        .map(|o| o.reachable)
        .unwrap_or(false);
    let ollama_count = wb
        .ollama_discovery
        .as_ref()
        .map(|o| o.models.len())
        .unwrap_or(0);
    let ollama_vision = wb
        .ollama_discovery
        .as_ref()
        .map(|o| o.models.iter().filter(|m| m.capabilities.vision).count())
        .unwrap_or(0);

    let installed_harnesses: Vec<String> = wb
        .discovered_harnesses
        .iter()
        .filter(|h| h.found)
        .map(|h| h.name.to_string())
        .collect();

    let sandbox_host = wb
        .hosts
        .iter()
        .find(|h| h.protocol == HostProtocol::Sandbox)
        .cloned();
    let real_hosts: Vec<HostPublicConfig> = wb
        .hosts
        .iter()
        .filter(|h| h.protocol != HostProtocol::Sandbox)
        .cloned()
        .collect();
    let real_hosts_count = real_hosts.len();
    let host_cards: Vec<_> = real_hosts
        .into_iter()
        .enumerate()
        .map(|(ix, host)| render_host_card(wb, ix, host, cx))
        .collect();

    // IMPORTANT: `overflow_y_scrollbar()` moves styling from the outer container to the scroll wrapper,
    // so ALWAYS put the layout/padding/max-width inside a child div!
    div()
        .relative()
        .size_full()
        .bg(theme::bg_app())
        // Subtle ambient emerald top glow matching `radial-gradient` in HostLauncher.tsx
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(260.))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(rgba(0x10b98114), 0.),
                    linear_color_stop(rgba(0x090b0f00), 1.),
                )),
        )
        .child(
            div()
                .id("launcher-scroll")
                .size_full()
                .overflow_y_scrollbar()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .px(px(32.))
                        .py(px(32.))
                        .child(
                            div()
                                .w_full()
                                .max_w(px(1024.))
                                .flex()
                                .flex_col()
                                .gap(px(28.))
                                // ---------------- 1. HERO HEADER ----------------
                                .child(
                                    div()
                                        .flex()
                                        .items_end()
                                        .justify_between()
                                        .gap_4()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(6.))
                                                                .px(px(10.))
                                                                .py(px(4.))
                                                                .rounded_full()
                                                                .bg(theme::emerald_bg_soft())
                                                                .border_1()
                                                                .border_color(theme::emerald_border())
                                                                .text_size(px(11.))
                                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                                .text_color(theme::emerald_300())
                                                                .child(
                                                                    div()
                                                                        .size(px(6.))
                                                                        .rounded_full()
                                                                        .bg(theme::emerald_400()),
                                                                )
                                                                .child("Apache Guacamole + Agent-Native Windows Control"),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(28.))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(theme::text_white())
                                                        .child("Mission Control"),
                                                )
                                                .child(
                                                    div()
                                                        .max_w(px(640.))
                                                        .text_size(px(13.))
                                                        .text_color(theme::text_muted())
                                                        .child(
                                                            "Connect to remote Windows desktops via RDP or VNC with live human + AI co-pilot control, DVR timeline replay, and a native Streamable HTTP MCP server.",
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("mc-add-pc-cta")
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .px(px(16.))
                                                .py(px(10.))
                                                .rounded_xl()
                                                .bg(theme::emerald_500())
                                                .text_size(px(13.))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::text_dark())
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::emerald_400()))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_new_host_modal(window, cx);
                                                }))
                                                .child(
                                                    Icon::new(IconName::Plus)
                                                        .size(px(15.))
                                                        .text_color(theme::text_dark()),
                                                )
                                                .child("Add Windows PC (RDP)"),
                                        ),
                                )
                                // ---------------- 2. LIVE TELEMETRY STRIP (3 EQUAL CARDS) ----------------
                                .child(
                                    div()
                                        .w_full()
                                        .grid()
                                        .grid_cols(3)
                                        .gap(px(12.))
                                        // Card 1: Apache guacd Daemon
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .rounded_xl()
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_hairline())
                                                .p(px(14.))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_3()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .size(px(36.))
                                                                .rounded_lg()
                                                                .bg(if guacd_ok {
                                                                    theme::emerald_bg_soft()
                                                                } else {
                                                                    theme::amber_bg()
                                                                })
                                                                .border_1()
                                                                .border_color(if guacd_ok {
                                                                    theme::emerald_border()
                                                                } else {
                                                                    theme::amber_border()
                                                                })
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    Icon::new(IconName::Globe)
                                                                        .size(px(16.))
                                                                        .text_color(if guacd_ok {
                                                                            theme::emerald_400()
                                                                        } else {
                                                                            theme::amber_400()
                                                                        }),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.))
                                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                        .text_color(theme::text_primary())
                                                                        .child("Apache guacd Daemon"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .font_family("Consolas")
                                                                        .text_size(px(11.))
                                                                        .text_color(if guacd_ok {
                                                                            theme::emerald_300()
                                                                        } else {
                                                                            theme::amber_300()
                                                                        })
                                                                        .child(if guacd_ok {
                                                                            format!("{guacd_addr} · {guacd_ms}ms")
                                                                        } else {
                                                                            format!("{guacd_addr} · Offline")
                                                                        }),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("mc-refresh-telemetry")
                                                        .p(px(6.))
                                                        .rounded_md()
                                                        .bg(theme::bg_white_03())
                                                        .border_1()
                                                        .border_color(theme::border_subtle())
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::bg_white_06()))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.trigger_discovery(cx);
                                                            this.show_toast(
                                                                "Refreshing guacd, Ollama & CLI harnesses…",
                                                                "info",
                                                                cx,
                                                            );
                                                        }))
                                                        .child(
                                                            Icon::new(IconName::Redo2)
                                                                .size(px(13.))
                                                                .text_color(theme::text_muted()),
                                                        ),
                                                ),
                                        )
                                        // Card 2: Local Ollama
                                        .child(
                                            div()
                                                .id("mc-card-ollama")
                                                .w_full()
                                                .min_w_0()
                                                .rounded_xl()
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_hairline())
                                                .p(px(14.))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::bg_card_hover()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.show_sidebar = true;
                                                    this.sidebar_tab = SidebarTab::Providers;
                                                    this.providers_subtab =
                                                        crate::theme::ProvidersSubTab::Ollama;
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_3()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .size(px(36.))
                                                                .rounded_lg()
                                                                .bg(theme::sky_bg_soft())
                                                                .border_1()
                                                                .border_color(theme::sky_border())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    Icon::new(IconName::Bot)
                                                                        .size(px(16.))
                                                                        .text_color(theme::sky_400()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.))
                                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                        .text_color(theme::text_primary())
                                                                        .child("Local Ollama"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .text_size(px(11.))
                                                                        .text_color(theme::text_muted())
                                                                        .child(if ollama_ok {
                                                                            format!(
                                                                                "{ollama_count} model(s) · {ollama_vision} vision"
                                                                            )
                                                                        } else {
                                                                            "Not reachable".to_string()
                                                                        }),
                                                                ),
                                                        ),
                                                )
                                                .child(div().size(px(8.)).rounded_full().bg(
                                                    if ollama_ok {
                                                        theme::emerald_400()
                                                    } else {
                                                        theme::text_dim()
                                                    },
                                                )),
                                        )
                                        // Card 3: Local CLI Harnesses
                                        .child(
                                            div()
                                                .id("mc-card-harnesses")
                                                .w_full()
                                                .min_w_0()
                                                .rounded_xl()
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_hairline())
                                                .p(px(14.))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::bg_card_hover()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.show_sidebar = true;
                                                    this.sidebar_tab = SidebarTab::Providers;
                                                    this.providers_subtab =
                                                        crate::theme::ProvidersSubTab::LocalHarness;
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_3()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .size(px(36.))
                                                                .rounded_lg()
                                                                .bg(theme::emerald_bg_soft())
                                                                .border_1()
                                                                .border_color(theme::emerald_border())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    Icon::new(IconName::SquareTerminal)
                                                                        .size(px(16.))
                                                                        .text_color(theme::emerald_400()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.))
                                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                        .text_color(theme::text_primary())
                                                                        .child("Local CLI Harnesses"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .text_size(px(11.))
                                                                        .text_color(theme::text_muted())
                                                                        .child(if installed_harnesses.is_empty() {
                                                                            "Scanning PATH…".to_string()
                                                                        } else {
                                                                            installed_harnesses.join(", ")
                                                                        }),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .px(px(7.))
                                                        .py(px(2.))
                                                        .rounded_full()
                                                        .bg(theme::emerald_bg())
                                                        .border_1()
                                                        .border_color(theme::emerald_border())
                                                        .font_family("Consolas")
                                                        .text_size(px(10.))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(theme::emerald_300())
                                                        .child(installed_harnesses.len().to_string()),
                                                ),
                                        ),
                                )
                                // ---------------- 3. ACTIVE PERSISTENT SESSIONS ----------------
                                .when(!wb.sessions.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .rounded_2xl()
                                            .bg(theme::sky_bg_soft())
                                            .border_1()
                                            .border_color(theme::sky_border())
                                            .p(px(18.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(12.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap_2()
                                                            .child(
                                                                div()
                                                                    .size(px(8.))
                                                                    .rounded_full()
                                                                    .bg(theme::emerald_400()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(13.))
                                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                    .text_color(theme::text_white())
                                                                    .child("Active Persistent Sessions"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.))
                                                                    .text_color(theme::sky_300())
                                                                    .child("Survives detach · Ready for MCP & AI"),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .grid()
                                                    .grid_cols(2)
                                                    .gap(px(10.))
                                                    .children(wb.sessions.iter().enumerate().map(
                                                        |(ix, sess)| {
                                                            let sid = sess.id.clone();
                                                            let sid_end = sess.id.clone();
                                                            let is_headless =
                                                                wb.active_session_id.as_deref()
                                                                    != Some(sess.id.as_str());
                                                            let frame_word = if sess.timeline_count == 1 {
                                                                "DVR frame"
                                                            } else {
                                                                "DVR frames"
                                                            };
                                                            div()
                                                                .w_full()
                                                                .rounded_xl()
                                                                .bg(rgba(0x0d121cff))
                                                                .border_1()
                                                                .border_color(theme::border_hairline())
                                                                .px(px(14.))
                                                                .py(px(10.))
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap_2()
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_col()
                                                                        .min_w_0()
                                                                        .gap(px(2.))
                                                                        .child(
                                                                            div()
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap_2()
                                                                                .child(
                                                                                    div()
                                                                                        .truncate()
                                                                                        .text_size(px(13.))
                                                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                                        .text_color(theme::text_primary())
                                                                                        .child(sess.host_name.clone()),
                                                                                )
                                                                                .when(is_headless, |row| {
                                                                                    row.child(
                                                                                        div()
                                                                                            .px(px(6.))
                                                                                            .py(px(1.))
                                                                                            .rounded_full()
                                                                                            .bg(theme::emerald_bg())
                                                                                            .border_1()
                                                                                            .border_color(theme::emerald_border())
                                                                                            .text_size(px(9.))
                                                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                                            .text_color(theme::emerald_300())
                                                                                            .child("HEADLESS"),
                                                                                    )
                                                                                }),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .font_family("Consolas")
                                                                                .text_size(px(11.))
                                                                                .text_color(theme::text_dim())
                                                                                .child(format!(
                                                                                    "{}×{} · {} · {} {frame_word}",
                                                                                    sess.width,
                                                                                    sess.height,
                                                                                    sess.id,
                                                                                    sess.timeline_count
                                                                                )),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(6.))
                                                                        .child(
                                                                            div()
                                                                                .id(("attach-sess", ix))
                                                                                .px(px(12.))
                                                                                .py(px(6.))
                                                                                .rounded_lg()
                                                                                .bg(theme::sky_500())
                                                                                .text_size(px(12.))
                                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                                .text_color(theme::text_dark())
                                                                                .cursor_pointer()
                                                                                .hover(|s| s.bg(theme::sky_400()))
                                                                                .on_click(cx.listener(
                                                                                    move |this, _, window, cx| {
                                                                                        if let Some(s) =
                                                                                            SESSION_MANAGER.get_session(&sid)
                                                                                        {
                                                                                            this.attach_session(s, window, cx);
                                                                                        }
                                                                                    },
                                                                                ))
                                                                                .child("Attach"),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .id(("end-sess", ix))
                                                                                .p(px(6.))
                                                                                .rounded_lg()
                                                                                .bg(theme::rose_bg())
                                                                                .border_1()
                                                                                .border_color(theme::rose_border())
                                                                                .cursor_pointer()
                                                                                .on_click(cx.listener(
                                                                                    move |this, _, window, cx| {
                                                                                        this.end_session(&sid_end, window, cx);
                                                                                    },
                                                                                ))
                                                                                .child(
                                                                                    Icon::new(IconName::Close)
                                                                                        .size(px(13.))
                                                                                        .text_color(theme::rose_300()),
                                                                                ),
                                                                        ),
                                                                )
                                                        },
                                                    )),
                                            ),
                                    )
                                })
                                // ---------------- 4. FEATURED WINDOWS 11 SANDBOX HERO CARD ----------------
                                .when_some(sandbox_host, |col, sb| {
                                    let sb_id = sb.id.clone();
                                    let features = [
                                        "Guacamole Protocol",
                                        "Notepad",
                                        "PowerShell",
                                        "Calculator",
                                        "File Explorer",
                                        "Win+R / Start Menu",
                                    ];
                                    col.child(
                                        div()
                                            .w_full()
                                            .rounded_2xl()
                                            .bg(theme::bg_sandbox_card())
                                            .border_1()
                                            .border_color(theme::emerald_border())
                                            .p(px(22.))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(20.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_start()
                                                    .gap(px(16.))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .size(px(48.))
                                                            .flex_none()
                                                            .rounded_xl()
                                                            .bg(linear_gradient(
                                                                135.,
                                                                linear_color_stop(theme::sky_500(), 0.),
                                                                linear_color_stop(theme::blue_600(), 1.),
                                                            ))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(
                                                                Icon::new(IconName::LayoutDashboard)
                                                                    .size(px(24.))
                                                                    .text_color(theme::text_white()),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(6.))
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap_2()
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(16.))
                                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                            .text_color(theme::text_white())
                                                                            .child(sb.name.clone()),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .px(px(7.))
                                                                            .py(px(2.))
                                                                            .rounded_full()
                                                                            .bg(theme::sky_bg())
                                                                            .border_1()
                                                                            .border_color(theme::sky_border())
                                                                            .text_size(px(9.))
                                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                            .text_color(theme::sky_300())
                                                                            .child("ZERO SETUP"),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.))
                                                                    .text_color(theme::text_secondary())
                                                                    .child(
                                                                        "Built-in pure-Rust Windows 11 desktop simulator speaking native Apache Guacamole instructions. Test AI agents, MCP tools, clipboard, and DVR replay instantly without configuring RDP.",
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .pt(px(4.))
                                                                    .flex()
                                                                    .flex_wrap()
                                                                    .gap(px(6.))
                                                                    .children(features.into_iter().map(
                                                                        |feat| {
                                                                            div()
                                                                                .px(px(8.))
                                                                                .py(px(3.))
                                                                                .rounded_md()
                                                                                .bg(theme::bg_white_06())
                                                                                .border_1()
                                                                                .border_color(theme::border_subtle())
                                                                                .font_family("Consolas")
                                                                                .text_size(px(10.))
                                                                                .text_color(theme::text_secondary())
                                                                                .child(feat)
                                                                        },
                                                                    )),
                                                            ),
                                                    ),
                                            )
                                            // Crisp WHITE Launch Sandbox CTA button (exact match to HostLauncher.tsx!)
                                            .child(
                                                div()
                                                    .id("mc-launch-sandbox")
                                                    .flex_none()
                                                    .px(px(18.))
                                                    .py(px(11.))
                                                    .rounded_xl()
                                                    .bg(theme::text_white())
                                                    .text_size(px(13.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::text_dark())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::text_primary()))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.launch_host(&sb_id, window, cx);
                                                    }))
                                                    .child("▶  Launch Sandbox"),
                                            ),
                                    )
                                })
                                // ---------------- 5. SAVED WINDOWS PCs GRID ----------------
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap(px(12.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(theme::text_dim())
                                                        .child(format!(
                                                            "SAVED WINDOWS PCS ({real_hosts_count})"
                                                        )),
                                                )
                                                .when(!guacd_ok, |hdr| {
                                                    let copied = wb.is_copied("guacd-cmd");
                                                    hdr.child(
                                                        div()
                                                            .id("mc-copy-guacd-cmd")
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.))
                                                            .px(px(10.))
                                                            .py(px(4.))
                                                            .rounded_lg()
                                                            .bg(theme::amber_bg())
                                                            .border_1()
                                                            .border_color(theme::amber_border())
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.copy_to_local(
                                                                    "guacd-cmd",
                                                                    "docker compose up -d guacd",
                                                                    cx,
                                                                );
                                                            }))
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.))
                                                                    .text_color(theme::amber_300())
                                                                    .child("Start guacd for RDP:"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .font_family("Consolas")
                                                                    .text_size(px(11.))
                                                                    .text_color(theme::amber_200())
                                                                    .child(if copied {
                                                                        "Copied!"
                                                                    } else {
                                                                        "docker compose up -d guacd"
                                                                    }),
                                                            ),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .grid()
                                                .grid_cols(2)
                                                .gap(px(14.))
                                                .children(host_cards)
                                                // Dashed "+ Add New Windows RDP Target" card
                                                .child(
                                                    div()
                                                        .id("mc-add-host-card")
                                                        .w_full()
                                                        .min_h(px(156.))
                                                        .rounded_2xl()
                                                        .bg(theme::bg_white_03())
                                                        .border_1()
                                                        .border_dashed()
                                                        .border_color(theme::border_strong())
                                                        .flex()
                                                        .flex_col()
                                                        .items_center()
                                                        .justify_center()
                                                        .gap_2()
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::bg_white_06())
                                                                .border_color(theme::emerald_border())
                                                        })
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.open_new_host_modal(window, cx);
                                                        }))
                                                        .child(
                                                            div()
                                                                .size(px(36.))
                                                                .rounded_full()
                                                                .bg(theme::emerald_bg_soft())
                                                                .border_1()
                                                                .border_color(theme::emerald_border())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    Icon::new(IconName::Plus)
                                                                        .size(px(16.))
                                                                        .text_color(theme::emerald_400()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(13.))
                                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                                .text_color(theme::text_secondary())
                                                                .child("Add New Windows RDP Target"),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .text_color(theme::text_dim())
                                                                .child("Connect via RDP (3389) or VNC (5900)"),
                                                        ),
                                                ),
                                        ),
                                ),
                        ),
                ),
        )
}

fn render_host_card(
    _wb: &AgentGuacWorkbench,
    ix: usize,
    host: HostPublicConfig,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement + use<> {
    let hid_connect = host.id.clone();
    let hid_edit = host.id.clone();
    let hid_del = host.id.clone();
    let proto_label = match host.protocol {
        HostProtocol::Rdp => "RDP",
        HostProtocol::Vnc => "VNC",
        HostProtocol::Sandbox => "SANDBOX",
    };
    let sec_label = format!(
        "{:?}",
        host.security
            .unwrap_or(agentguac_core::types::RdpSecurity::Any)
    )
    .to_uppercase();
    let res_label = format!(
        "{}×{}",
        host.width.unwrap_or(1280),
        host.height.unwrap_or(720)
    );
    let addr = format!("{}:{}", host.hostname, host.port);

    div()
        .w_full()
        .rounded_2xl()
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(18.))
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(14.))
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .min_w_0()
                        .child(
                            div()
                                .size(px(40.))
                                .flex_none()
                                .rounded_xl()
                                .bg(theme::emerald_bg_soft())
                                .border_1()
                                .border_color(theme::emerald_border())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(IconName::LayoutDashboard)
                                        .size(px(18.))
                                        .text_color(theme::emerald_400()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(14.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_white())
                                        .child(host.name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .font_family("Consolas")
                                        .text_size(px(11.))
                                        .text_color(theme::text_muted())
                                        .child(addr),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .id(("host-edit", ix))
                                .p(px(6.))
                                .rounded_lg()
                                .bg(theme::bg_white_03())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_white_06()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_edit_host_modal(&hid_edit, window, cx);
                                }))
                                .child(
                                    Icon::new(IconName::Settings2)
                                        .size(px(13.))
                                        .text_color(theme::text_muted()),
                                ),
                        )
                        .child(
                            div()
                                .id(("host-del", ix))
                                .p(px(6.))
                                .rounded_lg()
                                .bg(theme::rose_bg())
                                .border_1()
                                .border_color(theme::rose_border())
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = CONFIG_STORE.delete_host(&hid_del);
                                    this.refresh_all_snapshots(cx);
                                }))
                                .child(
                                    Icon::new(IconName::Close)
                                        .size(px(13.))
                                        .text_color(theme::rose_300()),
                                ),
                        ),
                ),
        )
        .when_some(host.description.clone(), |card, desc| {
            card.child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::text_muted())
                    .child(desc),
            )
        })
        .child(
            div()
                .pt(px(12.))
                .border_t_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(meta_pill(proto_label))
                        .when(host.protocol == HostProtocol::Rdp, |r| {
                            r.child(meta_pill(&sec_label))
                        })
                        .child(meta_pill(&res_label)),
                )
                .child(
                    div()
                        .id(("host-connect", ix))
                        .px(px(14.))
                        .py(px(7.))
                        .rounded_lg()
                        .bg(theme::emerald_500())
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::text_dark())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::emerald_400()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.launch_host(&hid_connect, window, cx);
                        }))
                        .child(format!("▶  Connect {proto_label}")),
                ),
        )
}

fn meta_pill(text: &str) -> impl IntoElement + use<> {
    div()
        .px(px(7.))
        .py(px(2.))
        .rounded_md()
        .bg(theme::bg_white_03())
        .border_1()
        .border_color(theme::border_subtle())
        .font_family("Consolas")
        .text_size(px(10.))
        .text_color(theme::text_muted())
        .child(text.to_string())
}
