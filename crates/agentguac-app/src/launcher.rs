use crate::state::VersyxDeskWorkbench;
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
    wb: &VersyxDeskWorkbench,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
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

    div()
        .relative()
        .size_full()
        .bg(theme::bg_app())
        // Subtle monochrome light sheen at top edge — "Light is the accent."
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(220.))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(rgba(0xffffff0b), 0.),
                    linear_color_stop(rgba(0x06060600), 1.),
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
                                                        .gap(px(8.))
                                                        .child(
                                                            div()
                                                                .size(px(6.))
                                                                .rounded_full()
                                                                .bg(theme::signal_live()),
                                                        )
                                                        .child(
                                                            div()
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(11.))
                                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                                .text_color(theme::text_muted())
                                                                .child("VERSYX DIGITAL · DIRECT RDP & VNC"),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(30.))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_white())
                                                        .child("VersyxDesk"),
                                                )
                                                .child(
                                                    div()
                                                        .max_w(px(620.))
                                                        .text_size(px(13.))
                                                        .text_color(theme::text_secondary())
                                                        .child(
                                                            "Native remote desktop workbench for direct RDP and VNC with live AI co-pilot, DVR replay, and a built-in Streamable HTTP MCP server.",
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("mc-add-pc-cta")
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .px(px(18.))
                                                .py(px(10.))
                                                .rounded_full()
                                                .bg(theme::accent_solid())
                                                .text_size(px(13.))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::accent_fg())
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::accent_solid_hover()))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_new_host_modal(window, cx);
                                                }))
                                                .child(
                                                    Icon::new(IconName::Plus)
                                                        .size(px(14.))
                                                        .text_color(theme::accent_fg()),
                                                )
                                                .child("Add Windows PC"),
                                        ),
                                )
                                // ---------------- 2. LIVE TELEMETRY STRIP (3 EQUAL CARDS) ----------------
                                .child(
                                    div()
                                        .w_full()
                                        .grid()
                                        .grid_cols(3)
                                        .gap(px(12.))
                                        // Card 1: Direct Native Engine
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .rounded(px(16.))
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_hairline())
                                                .p(px(16.))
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
                                                                .flex_none()
                                                                .rounded(px(10.))
                                                                .bg(theme::bg_pill())
                                                                .border_1()
                                                                .border_color(theme::border_hairline())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    Icon::new(IconName::Globe)
                                                                        .size(px(16.))
                                                                        .text_color(theme::text_primary()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.))
                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                        .text_color(theme::text_primary())
                                                                        .child("Native Engine"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .font_family(theme::MONO_FONT)
                                                                        .text_size(px(10.))
                                                                        .text_color(theme::text_muted())
                                                                        .child("Direct RFB 3.8 + IronRDP"),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("mc-refresh-telemetry")
                                                        .p(px(6.))
                                                        .rounded_md()
                                                        .bg(theme::bg_pill())
                                                        .border_1()
                                                        .border_color(theme::border_subtle())
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::bg_pill_hover()))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.trigger_discovery(cx);
                                                            this.show_toast(
                                                                "Refreshing Ollama and CLI harnesses…",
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
                                                .rounded(px(16.))
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_hairline())
                                                .p(px(16.))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::bg_card_hover())
                                                        .border_color(theme::border_strong())
                                                })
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
                                                                .flex_none()
                                                                .rounded(px(10.))
                                                                .bg(theme::bg_pill())
                                                                .border_1()
                                                                .border_color(theme::border_hairline())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    Icon::new(IconName::Bot)
                                                                        .size(px(16.))
                                                                        .text_color(theme::text_primary()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.))
                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                        .text_color(theme::text_primary())
                                                                        .child("Local Ollama"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .font_family(theme::MONO_FONT)
                                                                        .text_size(px(10.))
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
                                                .child(div().size(px(7.)).rounded_full().bg(
                                                    if ollama_ok {
                                                        theme::signal_live()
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
                                                .rounded(px(16.))
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_hairline())
                                                .p(px(16.))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::bg_card_hover())
                                                        .border_color(theme::border_strong())
                                                })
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
                                                                .flex_none()
                                                                .rounded(px(10.))
                                                                .bg(theme::bg_pill())
                                                                .border_1()
                                                                .border_color(theme::border_hairline())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    Icon::new(IconName::SquareTerminal)
                                                                        .size(px(16.))
                                                                        .text_color(theme::text_primary()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.))
                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                        .text_color(theme::text_primary())
                                                                        .child("CLI Harnesses"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .font_family(theme::MONO_FONT)
                                                                        .text_size(px(10.))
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
                                                        .bg(theme::bg_pill())
                                                        .border_1()
                                                        .border_color(theme::border_hairline())
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(10.))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_primary())
                                                        .child(installed_harnesses.len().to_string()),
                                                ),
                                        ),
                                )
                                // ---------------- 3. ACTIVE PERSISTENT SESSIONS ----------------
                                .when(!wb.sessions.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .rounded(px(16.))
                                            .bg(theme::bg_topbar())
                                            .border_1()
                                            .border_color(theme::border_strong())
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
                                                                    .size(px(7.))
                                                                    .rounded_full()
                                                                    .bg(theme::signal_live()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(13.))
                                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                                    .text_color(theme::text_white())
                                                                    .child("Active Persistent Sessions"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(10.))
                                                                    .text_color(theme::text_muted())
                                                                    .child("Survives detach · Ready for MCP"),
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
                                                                .rounded(px(12.))
                                                                .bg(theme::bg_card())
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
                                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                                        .text_color(theme::text_primary())
                                                                                        .child(sess.host_name.clone()),
                                                                                )
                                                                                .when(is_headless, |row| {
                                                                                    row.child(
                                                                                        div()
                                                                                            .px(px(6.))
                                                                                            .py(px(1.))
                                                                                            .rounded_full()
                                                                                            .bg(theme::signal_live_bg())
                                                                                            .border_1()
                                                                                            .border_color(theme::signal_live_border())
                                                                                            .font_family(theme::MONO_FONT)
                                                                                            .text_size(px(9.))
                                                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                                                            .text_color(theme::signal_live_text())
                                                                                            .child("HEADLESS"),
                                                                                    )
                                                                                }),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .font_family(theme::MONO_FONT)
                                                                                .text_size(px(10.))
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
                                                                                .rounded_full()
                                                                                .bg(theme::accent_solid())
                                                                                .text_size(px(11.))
                                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                                .text_color(theme::accent_fg())
                                                                                .cursor_pointer()
                                                                                .hover(|s| s.bg(theme::accent_solid_hover()))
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
                                                                                .rounded_full()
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
                                        "Pure-Rust Simulator",
                                        "Notepad",
                                        "PowerShell",
                                        "Calculator",
                                        "File Explorer",
                                        "Win+R / Start Menu",
                                    ];
                                    col.child(
                                        div()
                                            .w_full()
                                            .rounded(px(16.))
                                            .bg(theme::bg_sandbox_card())
                                            .border_1()
                                            .border_color(theme::border_hairline())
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
                                                            .rounded(px(12.))
                                                            .bg(theme::bg_app())
                                                            .border_1()
                                                            .border_color(theme::border_hairline())
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(theme::render_versyx_mark(30.)),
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
                                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                                            .text_color(theme::text_white())
                                                                            .child(sb.name.clone()),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .px(px(7.))
                                                                            .py(px(2.))
                                                                            .rounded_full()
                                                                            .bg(theme::bg_pill())
                                                                            .border_1()
                                                                            .border_color(theme::border_hairline())
                                                                            .font_family(theme::MONO_FONT)
                                                                            .text_size(px(9.))
                                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                                            .text_color(theme::text_secondary())
                                                                            .child("ZERO SETUP"),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.))
                                                                    .text_color(theme::text_secondary())
                                                                    .child(
                                                                        "Built-in Windows 11 simulator for validating AI agents, MCP tools, clipboard sync, and DVR replay with zero external dependencies.",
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
                                                                                .bg(theme::bg_input())
                                                                                .border_1()
                                                                                .border_color(theme::border_subtle())
                                                                                .font_family(theme::MONO_FONT)
                                                                                .text_size(px(10.))
                                                                                .text_color(theme::text_muted())
                                                                                .child(feat)
                                                                        },
                                                                    )),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("mc-launch-sandbox")
                                                    .flex_none()
                                                    .px(px(18.))
                                                    .py(px(11.))
                                                    .rounded_full()
                                                    .bg(theme::accent_solid())
                                                    .text_size(px(13.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::accent_fg())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::accent_solid_hover()))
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
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(11.))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_muted())
                                                        .child(format!(
                                                            "SAVED WINDOWS TARGETS ({real_hosts_count})"
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .grid()
                                                .grid_cols(2)
                                                .gap(px(14.))
                                                .children(host_cards)
                                                // Dashed "+ Add New Windows Target" card
                                                .child(
                                                    div()
                                                        .id("mc-add-host-card")
                                                        .w_full()
                                                        .min_h(px(156.))
                                                        .rounded(px(16.))
                                                        .bg(theme::bg_topbar())
                                                        .border_1()
                                                        .border_dashed()
                                                        .border_color(theme::border_hairline())
                                                        .flex()
                                                        .flex_col()
                                                        .items_center()
                                                        .justify_center()
                                                        .gap_2()
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::bg_card())
                                                                .border_color(theme::border_strong())
                                                        })
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.open_new_host_modal(window, cx);
                                                        }))
                                                        .child(
                                                            div()
                                                                .size(px(36.))
                                                                .rounded_full()
                                                                .bg(theme::bg_pill())
                                                                .border_1()
                                                                .border_color(theme::border_hairline())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    Icon::new(IconName::Plus)
                                                                        .size(px(15.))
                                                                        .text_color(theme::text_primary()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(13.))
                                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                                .text_color(theme::text_primary())
                                                                .child("Add Windows Target"),
                                                        )
                                                        .child(
                                                            div()
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(10.))
                                                                .text_color(theme::text_dim())
                                                                .child("Direct RDP (3389) or VNC (5900)"),
                                                        ),
                                                ),
                                        ),
                                )
                                // ---------------- 6. VERSYX FOOTER TRACE ----------------
                                .child(
                                    div()
                                        .pt(px(12.))
                                        .border_t_1()
                                        .border_color(theme::border_subtle())
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(10.))
                                                .text_color(theme::text_dim())
                                                .child("VersyxDesk · Versyx Digital · versyx.digital"),
                                        )
                                        .child(
                                            div()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(10.))
                                                .text_color(theme::text_dim())
                                                .child(format!("MCP http://127.0.0.1:{}/mcp", wb.server_port)),
                                        ),
                                ),
                        ),
                ),
        )
}

fn render_host_card(
    _wb: &VersyxDeskWorkbench,
    ix: usize,
    host: HostPublicConfig,
    cx: &mut Context<VersyxDeskWorkbench>,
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
        .rounded(px(16.))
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
                                .rounded(px(10.))
                                .bg(theme::bg_pill())
                                .border_1()
                                .border_color(theme::border_hairline())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(IconName::LayoutDashboard)
                                        .size(px(17.))
                                        .text_color(theme::text_primary()),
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
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .child(host.name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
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
                                .bg(theme::bg_pill())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_pill_hover()))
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
                        .child(direct_badge())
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
                        .rounded_full()
                        .bg(theme::accent_solid())
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::accent_fg())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::accent_solid_hover()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.launch_host(&hid_connect, window, cx);
                        }))
                        .child(format!("▶  Connect {proto_label}")),
                ),
        )
}

fn direct_badge() -> impl IntoElement {
    div()
        .px(px(7.))
        .py(px(2.))
        .rounded_md()
        .bg(theme::signal_live_bg())
        .border_1()
        .border_color(theme::signal_live_border())
        .font_family(theme::MONO_FONT)
        .text_size(px(10.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::signal_live_text())
        .child("DIRECT")
}

fn meta_pill(text: &str) -> impl IntoElement + use<> {
    div()
        .px(px(7.))
        .py(px(2.))
        .rounded_md()
        .bg(theme::bg_input())
        .border_1()
        .border_color(theme::border_subtle())
        .font_family(theme::MONO_FONT)
        .text_size(px(10.))
        .text_color(theme::text_muted())
        .child(text.to_string())
}
