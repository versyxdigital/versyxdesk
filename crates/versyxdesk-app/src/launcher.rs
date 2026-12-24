use crate::state::VersyxDeskWorkbench;
use crate::theme::{self, SidebarTab};
use versyxdesk_core::desktop::session_manager::SESSION_MANAGER;
use versyxdesk_core::types::{HostProtocol, HostPublicConfig};
use gpui::{
    Bounds, Context, Corners, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, linear_color_stop,
    linear_gradient, point, prelude::FluentBuilder as _, px, rgba, size,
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

    let sandbox_host = if wb.is_sandbox_enabled() {
        wb.hosts
            .iter()
            .find(|h| h.protocol == HostProtocol::Sandbox)
            .cloned()
    } else {
        None
    };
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
        .flex()
        .flex_col()
        .min_h(px(0.))
        .overflow_hidden()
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
                                .max_w(px(1040.))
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
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .text_size(px(theme::TEXT_DISPLAY))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_white())
                                                        .child("VersyxDesk"),
                                                )
                                                .child(
                                                    div()
                                                        .max_w(px(640.))
                                                        .text_size(px(theme::TEXT_BASE))
                                                        .text_color(theme::text_secondary())
                                                        .child(
                                                            "Native remote desktop workbench for Versyx Native (DXGI), direct RDP, and VNC with live AI co-pilot, DVR replay, and a built-in Streamable HTTP MCP server.",
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .id("mc-fleet-playbook-cta")
                                                        .flex_none()
                                                        .h(px(32.))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .px(px(12.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(if wb.fleet_drawer.is_some() {
                                                            theme::bg_selected()
                                                        } else {
                                                            theme::bg_pill()
                                                        })
                                                        .border_1()
                                                        .border_color(if wb.fleet_drawer.is_some() {
                                                            theme::border_strong()
                                                        } else {
                                                            theme::border_subtle()
                                                        })
                                                        .text_size(px(theme::TEXT_SM))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_primary())
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::bg_pill_hover())
                                                                .text_color(theme::text_white())
                                                        })
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                if this.fleet_drawer.is_some() {
                                                                    this.close_fleet_dispatch(cx);
                                                                } else {
                                                                    this.open_fleet_dispatch(
                                                                        None, window, cx,
                                                                    );
                                                                }
                                                            },
                                                        ))
                                                        .child(
                                                            Icon::new(IconName::Bot)
                                                                .size(px(13.5))
                                                                .text_color(theme::text_secondary()),
                                                        )
                                                        .child("Fleet Playbook"),
                                                )
                                                .child(
                                                    div()
                                                        .id("mc-add-pc-cta")
                                                        .flex_none()
                                                        .h(px(32.))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .px(px(12.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::btn_elevated_bg())
                                                        .text_size(px(theme::TEXT_SM))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_white())
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::btn_elevated_hover())
                                                        })
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.open_new_host_modal(
                                                                    window, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            Icon::new(IconName::Plus)
                                                                .size(px(14.))
                                                                .text_color(theme::text_primary()),
                                                        )
                                                        .child("Add Windows PC"),
                                                ),
                                        ),
                                )
                                // Optional cross-account DPAPI unseal warning banner
                                .when(!wb.vault_status.unseal_warnings.is_empty(), |col| {
                                    let count = wb.vault_status.unseal_warnings.len();
                                    col.child(
                                        div()
                                            .w_full()
                                            .px(px(14.))
                                            .py(px(10.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::amber_bg_dark())
                                            .border_1()
                                            .border_color(theme::amber_border())
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(12.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::amber_200())
                                                    .child(format!(
                                                        "{count} saved credential(s) were encrypted on another Windows account and could not be unlocked. Open Security Vault to review or import a .vxdbackup."
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id("mc-open-vault-warn")
                                                    .flex_none()
                                                    .px(px(10.))
                                                    .py(px(5.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::bg_app())
                                                    .border_1()
                                                    .border_color(theme::amber_border())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                    .text_size(px(theme::TEXT_XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_white())
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.open_vault_modal(
                                                            crate::state::VaultModalTab::VaultLock,
                                                            window,
                                                            cx,
                                                        );
                                                    }))
                                                    .child("Security Vault"),
                                            ),
                                    )
                                })
                                // Smart Alerts Banner (Region Watcher notifications across open sessions)
                                .when(!wb.watcher_alerts.is_empty(), |col| {
                                    let count = wb.watcher_alerts.len();
                                    col.child(
                                        div()
                                            .w_full()
                                            .rounded(px(theme::RADIUS_MD))
                                            .bg(rgba(0x09160ef2))
                                            .border_1()
                                            .border_color(theme::signal_live_border())
                                            .p(px(10.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.))
                                                            .child(
                                                                div()
                                                                    .size(px(6.5))
                                                                    .rounded_full()
                                                                    .bg(theme::signal_live()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(theme::TEXT_2XS))
                                                                    .font_weight(
                                                                        gpui::FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(
                                                                        theme::signal_live_text(),
                                                                    )
                                                                    .child(format!(
                                                                        "REGION WATCHER ALERTS ({count})"
                                                                    )),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("mc-alerts-clear")
                                                            .text_size(px(10.))
                                                            .text_color(theme::text_muted())
                                                            .cursor_pointer()
                                                            .hover(|s| {
                                                                s.text_color(theme::text_white())
                                                            })
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.clear_all_watcher_alerts(
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child("Clear All"),
                                                    ),
                                            )
                                            .children(wb.watcher_alerts.iter().take(3).enumerate().map(
                                                |(ix, alert)| {
                                                    let sid_jump = alert.session_id.clone();
                                                    let aid_dismiss = alert.alert_id.clone();
                                                    let host_name = alert.host_name.clone();
                                                    let summary = match alert
                                                        .ocr_snippet
                                                        .as_deref()
                                                        .filter(|s| !s.is_empty())
                                                    {
                                                        Some(snip) => format!(
                                                            "{}: {} ({snip})",
                                                            alert.watcher_name, alert.summary
                                                        ),
                                                        None => format!(
                                                            "{}: {}",
                                                            alert.watcher_name, alert.summary
                                                        ),
                                                    };
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .px(px(8.))
                                                        .py(px(5.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::bg_card())
                                                        .border_1()
                                                        .border_color(theme::border_subtle())
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(8.))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(6.))
                                                                .child(
                                                                    div()
                                                                        .flex_none()
                                                                        .max_w(px(140.))
                                                                        .truncate()
                                                                        .text_size(px(
                                                                            theme::TEXT_XS,
                                                                        ))
                                                                        .font_weight(
                                                                            gpui::FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(
                                                                            theme::text_white(),
                                                                        )
                                                                        .child(host_name),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .font_family(
                                                                            theme::MONO_FONT,
                                                                        )
                                                                        .text_size(px(
                                                                            theme::TEXT_XS,
                                                                        ))
                                                                        .text_color(
                                                                            theme::text_secondary(),
                                                                        )
                                                                        .child(summary),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_none()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(5.))
                                                                .child(
                                                                    div()
                                                                        .id(("mc-alert-jump", ix))
                                                                        .px(px(7.))
                                                                        .py(px(2.))
                                                                        .rounded(px(
                                                                            theme::RADIUS_XS,
                                                                        ))
                                                                        .bg(theme::signal_live_bg())
                                                                        .text_size(px(10.))
                                                                        .font_weight(
                                                                            gpui::FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(
                                                                            theme::signal_live_text(
                                                                            ),
                                                                        )
                                                                        .cursor_pointer()
                                                                        .hover(|s| {
                                                                            s.bg(rgba(0x22c55e33))
                                                                        })
                                                                        .on_click(cx.listener(
                                                                            move |this,
                                                                                  _,
                                                                                  window,
                                                                                  cx| {
                                                                                this.jump_to_session(
                                                                                    &sid_jump,
                                                                                    false,
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        ))
                                                                        .child("Jump"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id(("mc-alert-del", ix))
                                                                        .size(px(18.))
                                                                        .rounded(px(
                                                                            theme::RADIUS_XS,
                                                                        ))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .text_color(
                                                                            theme::text_dim(),
                                                                        )
                                                                        .cursor_pointer()
                                                                        .hover(|s| {
                                                                            s.bg(
                                                                                theme::bg_pill_hover(
                                                                                ),
                                                                            )
                                                                            .text_color(
                                                                                theme::text_white(),
                                                                            )
                                                                        })
                                                                        .on_click(cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                this.dismiss_watcher_alert(
                                                                                    &aid_dismiss,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            Icon::new(
                                                                                IconName::Close,
                                                                            )
                                                                            .size(px(10.)),
                                                                        ),
                                                                ),
                                                        )
                                                },
                                            )),
                                    )
                                })
                                // Unified Cross-Session Pending Approvals Queue (visible even while on Mission Control)
                                .when(!wb.all_pending_approvals.is_empty(), |col| {
                                    col.child(
                                        crate::sidebar::agent_tab::render_unified_approvals_card(
                                            wb, "mc", cx,
                                        ),
                                    )
                                })
                                // Multi-Host Fleet Playbook Dispatch & Progress Panel (Mission Control inline)
                                .when(
                                    wb.fleet_drawer.is_some() || !wb.fleet_runs.is_empty(),
                                    |col| {
                                        col.child(
                                            crate::sidebar::agent_tab::render_fleet_dispatch_panel(
                                                wb, "mc", cx,
                                            ),
                                        )
                                    },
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
                                                .rounded(px(theme::RADIUS_MD))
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
                                                        .flex_1()
                                                        .flex()
                                                        .items_center()
                                                        .gap_3()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .size(px(34.))
                                                                .flex_none()
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(theme::bg_pill())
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
                                                                .flex_1()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_size(px(theme::TEXT_SM))
                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                        .text_color(theme::text_primary())
                                                                        .child("Native Engine"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .font_family(theme::MONO_FONT)
                                                                        .text_size(px(theme::TEXT_XS))
                                                                        .text_color(theme::text_muted())
                                                                        .child("Versyx Native · RDP · VNC"),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("mc-refresh-telemetry")
                                                        .flex_none()
                                                        .p(px(6.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::bg_hover()))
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
                                                                .size(px(14.))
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
                                                .rounded(px(theme::RADIUS_MD))
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_hairline())
                                                .p(px(14.))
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
                                                        .flex_1()
                                                        .flex()
                                                        .items_center()
                                                        .gap_3()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .size(px(34.))
                                                                .flex_none()
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(theme::bg_pill())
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
                                                                .flex_1()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_size(px(theme::TEXT_SM))
                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                        .text_color(theme::text_primary())
                                                                        .child("Local Ollama"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .font_family(theme::MONO_FONT)
                                                                        .text_size(px(theme::TEXT_XS))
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
                                                .child(div().flex_none().size(px(8.)).rounded_full().bg(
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
                                                .rounded(px(theme::RADIUS_MD))
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_hairline())
                                                .p(px(14.))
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
                                                        .flex_1()
                                                        .flex()
                                                        .items_center()
                                                        .gap_3()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .size(px(34.))
                                                                .flex_none()
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(theme::bg_pill())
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
                                                                .flex_1()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_size(px(theme::TEXT_SM))
                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                        .text_color(theme::text_primary())
                                                                        .child("CLI Harnesses"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .font_family(theme::MONO_FONT)
                                                                        .text_size(px(theme::TEXT_XS))
                                                                        .text_color(theme::text_muted())
                                                                        .child(if installed_harnesses.is_empty() {
                                                                            if wb.harnesses_scanned {
                                                                                "None installed".to_string()
                                                                            } else {
                                                                                "Scanning PATH…".to_string()
                                                                            }
                                                                        } else {
                                                                            installed_harnesses.join(", ")
                                                                        }),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .px(px(7.))
                                                        .py(px(2.))
                                                        .rounded(px(theme::RADIUS_XS))
                                                        .bg(theme::bg_selected())
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(theme::TEXT_XS))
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
                                            .rounded(px(theme::RADIUS_MD))
                                            .bg(theme::bg_topbar())
                                            .border_1()
                                            .border_color(theme::border_strong())
                                            .p(px(16.))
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
                                                                    .text_size(px(theme::TEXT_BASE))
                                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                                    .text_color(theme::text_white())
                                                                    .child("Active Persistent Sessions"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(theme::TEXT_XS))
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
                                                    .gap(px(12.))
                                                    .children(wb.sessions.iter().enumerate().map(
                                                        |(ix, sess)| {
                                                            let sid = sess.id.clone();
                                                            let sid_thumb = sess.id.clone();
                                                            let sid_end = sess.id.clone();
                                                            let is_headless =
                                                                wb.active_session_id.as_deref()
                                                                    != Some(sess.id.as_str());
                                                            let frame_word = if sess.timeline_count == 1 {
                                                                "DVR frame"
                                                            } else {
                                                                "DVR frames"
                                                            };
                                                            let thumb_img = wb
                                                                .session_thumbnails
                                                                .get(&sess.id)
                                                                .map(|(_, img)| img.clone());
                                                            let dot_col = if sess.connected {
                                                                theme::signal_live()
                                                            } else if sess.reconnect.is_some() {
                                                                theme::amber_400()
                                                            } else {
                                                                theme::rose_400()
                                                            };
                                                            let status_lbl = if sess.connected {
                                                                if is_headless { "HEADLESS" } else { "LIVE" }
                                                            } else if sess.reconnect.is_some() {
                                                                "RECONNECTING"
                                                            } else {
                                                                "DISCONNECTED"
                                                            };
                                                            let mon_count = wb.session_active_monitor_count(sess);
                                                            let res_label = format!(
                                                                "{}×{}",
                                                                sess.width, sess.height
                                                            );
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(theme::bg_card())
                                                                .border_1()
                                                                .border_color(theme::border_hairline())
                                                                .p(px(10.))
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(8.))
                                                                // Live 320×180 session thumbnail preview (direct window.paint_image, never gpui::Img)
                                                                .child(
                                                                    div()
                                                                        .id(("attach-sess-thumb", ix))
                                                                        .relative()
                                                                        .w_full()
                                                                        .h(px(148.))
                                                                        .rounded(px(theme::RADIUS_XS))
                                                                        .bg(rgba(0x050505ff))
                                                                        .border_1()
                                                                        .border_color(theme::border_subtle())
                                                                        .overflow_hidden()
                                                                        .cursor_pointer()
                                                                        .hover(|s| s.border_color(theme::border_strong()))
                                                                        .on_click(cx.listener(
                                                                            move |this, _, window, cx| {
                                                                                if let Some(s) =
                                                                                    SESSION_MANAGER.get_session(&sid_thumb)
                                                                                {
                                                                                    this.attach_session(s, window, cx);
                                                                                }
                                                                            },
                                                                        ))
                                                                        .child(if let Some(img) = thumb_img {
                                                                            canvas(
                                                                                |bounds, _, _| bounds,
                                                                                move |bounds, _, window, _| {
                                                                                    let bw: f32 = bounds.size.width.into();
                                                                                    let bh: f32 = bounds.size.height.into();
                                                                                    let ox: f32 = bounds.origin.x.into();
                                                                                    let oy: f32 = bounds.origin.y.into();
                                                                                    if bw <= 1.0 || bh <= 1.0 {
                                                                                        return;
                                                                                    }
                                                                                    let sz = img.size(0);
                                                                                    let iw = sz.width.0.max(1) as f32;
                                                                                    let ih = sz.height.0.max(1) as f32;
                                                                                    let scale = (bw / iw).min(bh / ih);
                                                                                    let dw = (iw * scale).max(1.0);
                                                                                    let dh = (ih * scale).max(1.0);
                                                                                    let dx = ox + (bw - dw) * 0.5;
                                                                                    let dy = oy + (bh - dh) * 0.5;
                                                                                    let dst = Bounds::new(
                                                                                        point(px(dx), px(dy)),
                                                                                        size(px(dw), px(dh)),
                                                                                    );
                                                                                    let _ = window.paint_image(
                                                                                        dst,
                                                                                        dst,
                                                                                        Corners::default(),
                                                                                        img.clone(),
                                                                                        0,
                                                                                        false,
                                                                                    );
                                                                                },
                                                                            )
                                                                            .size_full()
                                                                            .into_any_element()
                                                                        } else {
                                                                            div()
                                                                                .size_full()
                                                                                .flex()
                                                                                .flex_col()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .gap(px(4.))
                                                                                .child(
                                                                                    Icon::new(IconName::Globe)
                                                                                        .size(px(18.))
                                                                                        .text_color(theme::text_dim()),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .font_family(theme::MONO_FONT)
                                                                                        .text_size(px(theme::TEXT_2XS))
                                                                                        .text_color(theme::text_dim())
                                                                                        .child(if sess.connected {
                                                                                            "Capturing live preview…"
                                                                                        } else {
                                                                                            "Awaiting connection…"
                                                                                        }),
                                                                                )
                                                                                .into_any_element()
                                                                        })
                                                                        // Top-left status badge
                                                                        .child(
                                                                            div()
                                                                                .absolute()
                                                                                .top(px(6.))
                                                                                .left(px(6.))
                                                                                .px(px(6.))
                                                                                .py(px(2.))
                                                                                .rounded(px(theme::RADIUS_XS))
                                                                                .bg(rgba(0x0a0a0ad8))
                                                                                .border_1()
                                                                                .border_color(theme::border_subtle())
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap(px(5.))
                                                                                .child(
                                                                                    div()
                                                                                        .flex_none()
                                                                                        .size(px(5.5))
                                                                                        .rounded_full()
                                                                                        .bg(dot_col),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .font_family(theme::MONO_FONT)
                                                                                        .text_size(px(9.5))
                                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                                        .text_color(theme::text_primary())
                                                                                        .child(status_lbl),
                                                                                ),
                                                                        )
                                                                        // Top-right resolution & multi-monitor badge
                                                                        .child(
                                                                            div()
                                                                                .absolute()
                                                                                .top(px(6.))
                                                                                .right(px(6.))
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap(px(4.))
                                                                                .when(mon_count > 1, |row| {
                                                                                    row.child(
                                                                                        div()
                                                                                            .px(px(5.))
                                                                                            .py(px(2.))
                                                                                            .rounded(px(theme::RADIUS_XS))
                                                                                            .bg(rgba(0x0a0a0ad8))
                                                                                            .border_1()
                                                                                            .border_color(theme::signal_live_border())
                                                                                            .font_family(theme::MONO_FONT)
                                                                                            .text_size(px(9.5))
                                                                                            .text_color(theme::signal_live_text())
                                                                                            .child(format!("{mon_count}M")),
                                                                                    )
                                                                                })
                                                                                .child(
                                                                                    div()
                                                                                        .px(px(5.))
                                                                                        .py(px(2.))
                                                                                        .rounded(px(theme::RADIUS_XS))
                                                                                        .bg(rgba(0x0a0a0ad8))
                                                                                        .border_1()
                                                                                        .border_color(theme::border_subtle())
                                                                                        .font_family(theme::MONO_FONT)
                                                                                        .text_size(px(9.5))
                                                                                        .text_color(theme::text_muted())
                                                                                        .child(res_label),
                                                                                ),
                                                                        ),
                                                                )
                                                                // Footer metadata & Attach / End actions
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .gap_2()
                                                                        .child(
                                                                            div()
                                                                                .flex_1()
                                                                                .flex()
                                                                                .flex_col()
                                                                                .min_w_0()
                                                                                .gap(px(2.))
                                                                                .child(
                                                                                    div()
                                                                                        .w_full()
                                                                                        .truncate()
                                                                                        .text_size(px(theme::TEXT_SM))
                                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                                        .text_color(theme::text_primary())
                                                                                        .child(sess.host_name.clone()),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .w_full()
                                                                                        .truncate()
                                                                                        .font_family(theme::MONO_FONT)
                                                                                        .text_size(px(theme::TEXT_XS))
                                                                                        .text_color(theme::text_dim())
                                                                                        .child(format!(
                                                                                            "{} · {} {frame_word}",
                                                                                            sess.id,
                                                                                            sess.timeline_count
                                                                                        )),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .flex_none()
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap(px(6.))
                                                                                .child(
                                                                                    div()
                                                                                        .id(("attach-sess", ix))
                                                                                        .px(px(11.))
                                                                                        .py(px(5.))
                                                                                        .rounded(px(theme::RADIUS_SM))
                                                                                        .bg(theme::btn_elevated_bg())
                                                                                        .text_size(px(theme::TEXT_XS))
                                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                                        .text_color(theme::text_white())
                                                                                        .cursor_pointer()
                                                                                        .hover(|s| s.bg(theme::btn_elevated_hover()))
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
                                                                                        .p(px(5.))
                                                                                        .rounded(px(theme::RADIUS_SM))
                                                                                        .cursor_pointer()
                                                                                        .hover(|s| s.bg(theme::rose_bg()))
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
                                            .rounded(px(theme::RADIUS_MD))
                                            .bg(theme::bg_sandbox_card())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .p(px(20.))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(20.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_start()
                                                    .gap(px(14.))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .size(px(44.))
                                                            .flex_none()
                                                            .rounded(px(theme::RADIUS_SM))
                                                            .bg(theme::bg_app())
                                                            .border_1()
                                                            .border_color(theme::border_hairline())
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(theme::render_versyx_mark(28.)),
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
                                                                    .flex_wrap()
                                                                    .items_center()
                                                                    .gap_2()
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(theme::TEXT_LG))
                                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                                            .text_color(theme::text_white())
                                                                            .child(sb.name.clone()),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .flex_none()
                                                                            .px(px(6.))
                                                                            .py(px(1.))
                                                                            .rounded(px(theme::RADIUS_XS))
                                                                            .bg(theme::bg_selected())
                                                                            .font_family(theme::MONO_FONT)
                                                                            .text_size(px(theme::TEXT_2XS))
                                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                                            .text_color(theme::text_secondary())
                                                                            .child("ZERO SETUP"),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(theme::TEXT_SM))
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
                                                                                .px(px(7.))
                                                                                .py(px(2.))
                                                                                .rounded(px(theme::RADIUS_XS))
                                                                                .bg(theme::bg_input())
                                                                                .font_family(theme::MONO_FONT)
                                                                                .text_size(px(theme::TEXT_XS))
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
                                                    .h(px(34.))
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
                                                        .text_size(px(theme::TEXT_XS))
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
                                                        .rounded(px(theme::RADIUS_MD))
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
                                                                .size(px(38.))
                                                                .rounded_full()
                                                                .bg(theme::bg_pill())
                                                                .border_1()
                                                                .border_color(theme::border_hairline())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    Icon::new(IconName::Plus)
                                                                        .size(px(16.))
                                                                        .text_color(theme::text_primary()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(theme::TEXT_BASE))
                                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                                .text_color(theme::text_primary())
                                                                .child("Add Windows Target"),
                                                        )
                                                        .child(
                                                            div()
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(theme::TEXT_XS))
                                                                .text_color(theme::text_dim())
                                                                .child("Versyx Native (4685) · RDP (3389) · VNC (5900)"),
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
                                        .flex_wrap()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_XS))
                                                .text_color(theme::text_dim())
                                                .child(format!(
                                                    "VersyxDesk · Versyx Digital · v{}",
                                                    env!("CARGO_PKG_VERSION")
                                                )),
                                        )
                                        .child(
                                            div()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_XS))
                                                .text_color(theme::text_dim())
                                                .child(format!("MCP http://127.0.0.1:{}/mcp", wb.server_port)),
                                        ),
                                ),
                        ),
                ),
        )
}

fn render_host_card(
    wb: &VersyxDeskWorkbench,
    ix: usize,
    host: HostPublicConfig,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let hid_connect = host.id.clone();
    let hid_wake = host.id.clone();
    let hid_edit = host.id.clone();
    let hid_del = host.id.clone();
    let wol_mac = if host.protocol != HostProtocol::Sandbox {
        host.mac_address.clone()
    } else {
        None
    };
    let ssh_via = host
        .ssh_tunnel
        .as_ref()
        .filter(|s| s.enabled && !s.jump_host.trim().is_empty())
        .map(|s| {
            let hp = crate::state::format_host_port(&s.jump_host, s.jump_port);
            if s.username.trim().is_empty() {
                hp
            } else {
                format!("{}@{hp}", s.username.trim())
            }
        });
    let confirming_del = wb
        .pending_delete_host
        .as_ref()
        .map(|(id, exp)| id == &host.id && std::time::Instant::now() < *exp)
        .unwrap_or(false);
    let proto_label = match host.protocol {
        HostProtocol::Native => "NATIVE",
        HostProtocol::Rdp => "RDP",
        HostProtocol::Vnc => "VNC",
        HostProtocol::Sandbox => "SANDBOX",
    };
    let connect_label = match host.protocol {
        HostProtocol::Native => "Connect Native",
        HostProtocol::Rdp => "Connect RDP",
        HostProtocol::Vnc => "Connect VNC",
        HostProtocol::Sandbox => "Connect Sandbox",
    };
    let sec_label = format!(
        "{:?}",
        host.security
            .unwrap_or(versyxdesk_core::types::RdpSecurity::Any)
    )
    .to_uppercase();
    let res_label = format!(
        "{}×{}",
        host.width.unwrap_or(1280),
        host.height.unwrap_or(720)
    );
    let addr = match ssh_via.as_deref() {
        Some(via) => format!(
            "{} · via {via}",
            crate::state::format_host_port(&host.hostname, host.port)
        ),
        None => crate::state::format_host_port(&host.hostname, host.port),
    };

    div()
        .w_full()
        .min_w_0()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(16.))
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
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap_3()
                        .min_w_0()
                        .child(
                            div()
                                .size(px(36.))
                                .flex_none()
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_pill())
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
                                .flex_1()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(px(theme::TEXT_BASE))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .child(host.name.clone()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_muted())
                                        .child(addr),
                                ),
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
                                .id(("host-edit", ix))
                                .p(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_edit_host_modal(&hid_edit, window, cx);
                                }))
                                .child(
                                    Icon::new(IconName::Settings2)
                                        .size(px(14.))
                                        .text_color(theme::text_muted()),
                                ),
                        )
                        .child(
                            div()
                                .id(("host-del", ix))
                                .px(px(if confirming_del { 7. } else { 5. }))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if confirming_del {
                                    theme::rose_bg()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::rose_bg()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.request_delete_host(&hid_del, window, cx);
                                }))
                                .child(if confirming_del {
                                    div()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::rose_200())
                                        .child("Confirm?")
                                        .into_any_element()
                                } else {
                                    Icon::new(IconName::Close)
                                        .size(px(14.))
                                        .text_color(theme::text_dim())
                                        .into_any_element()
                                }),
                        ),
                ),
        )
        .when_some(host.description.clone(), |card, desc| {
            card.child(
                div()
                    .min_w_0()
                    .text_size(px(theme::TEXT_SM))
                    .line_height(px(19.))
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
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.))
                        .child(meta_pill(proto_label))
                        .child(if ssh_via.is_some() {
                            ssh_tunnel_badge().into_any_element()
                        } else {
                            direct_badge().into_any_element()
                        })
                        .when(host.protocol == HostProtocol::Native, |r| {
                            r.child(meta_pill("TLS 1.3 · DXGI"))
                        })
                        .when(host.protocol == HostProtocol::Rdp, |r| {
                            r.child(meta_pill(&sec_label))
                        })
                        .when(host.protocol != HostProtocol::Native, |r| {
                            r.child(meta_pill(&res_label))
                        })
                        .when(wol_mac.is_some(), |r| r.child(meta_pill("WOL"))),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when_some(wol_mac, |row, _mac| {
                            row.child(
                                div()
                                    .id(("host-wake", ix))
                                    .flex_none()
                                    .h(px(30.))
                                    .px(px(10.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_pill())
                                    .border_1()
                                    .border_color(theme::border_hairline())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover())
                                            .border_color(theme::border_strong())
                                            .text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.wake_saved_host(&hid_wake, cx);
                                    }))
                                    .child("Wake"),
                            )
                        })
                        .child(
                            div()
                                .id(("host-connect", ix))
                                .flex_none()
                                .h(px(30.))
                                .px(px(12.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::btn_primary_bg())
                                .border_1()
                                .border_color(theme::btn_primary_border())
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::btn_primary_hover())
                                        .border_color(theme::btn_primary_border_hover())
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.launch_host(&hid_connect, window, cx);
                                }))
                                .child(format!("▶  {connect_label}")),
                        ),
                ),
        )
}

fn direct_badge() -> impl IntoElement {
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(theme::RADIUS_XS))
        .bg(theme::signal_live_bg())
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::TEXT_2XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::signal_live_text())
        .child("DIRECT")
}

fn ssh_tunnel_badge() -> impl IntoElement {
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(theme::RADIUS_XS))
        .bg(theme::signal_live_bg())
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::TEXT_2XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::signal_live_text())
        .child("SSH TUNNEL")
}

fn meta_pill(text: &str) -> impl IntoElement + use<> {
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(theme::RADIUS_XS))
        .bg(theme::bg_input())
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::TEXT_2XS))
        .text_color(theme::text_muted())
        .child(text.to_string())
}
