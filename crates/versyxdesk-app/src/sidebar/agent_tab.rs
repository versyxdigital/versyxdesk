use crate::assets::VersyxIcon;
use crate::markdown::{MarkdownVariant, render_copy_response_button, render_markdown};
use crate::state::VersyxDeskWorkbench;
use crate::theme::{self, SidebarTab};
use versyxdesk_core::agent::runner::AGENT_RUNNER;
use versyxdesk_core::types::{
    AgentRunState, AgentRunStatus, AgentStepRecord, AgentStepStatus, AutonomyMode, DesktopAction,
    McpActivityStatus, McpApprovalMode, ProviderId, SessionInfo,
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};

const QUICK_RECIPES: [(&str, &str); 4] = [
    (
        "Open Notepad & write note",
        "Open Notepad via Win+R, type a quick status note with today's date, and verify it appears cleanly.",
    ),
    (
        "Check system info in PowerShell",
        "Open PowerShell, inspect the current environment and system info, and summarise what you see.",
    ),
    (
        "Launch Calculator & compute",
        "Open Windows Calculator and compute 1337 * 42, then report the exact result displayed.",
    ),
    (
        "Inspect current desktop state",
        "Take a screenshot of the current Windows desktop and describe every open window and taskbar item.",
    ),
];

fn stable_hash_id(s: &str) -> usize {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish() as usize
}

pub fn render_agent_tab(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let active_provider = wb.sanitized_config.agent.active_provider;
    let (prov_label, prov_model) = match active_provider {
        ProviderId::Anthropic => (
            "Anthropic API",
            wb.sanitized_config.providers.anthropic.model.clone(),
        ),
        ProviderId::OpenAISub => (
            "OpenAI Sub",
            wb.sanitized_config.providers.openai_sub.model.clone(),
        ),
        ProviderId::LocalHarness => {
            let h = &wb.sanitized_config.providers.local_harness;
            let t_lbl = if h.timeout_ms == 0 {
                "∞".to_string()
            } else if h.timeout_ms >= 3_600_000 {
                format!("{}h", h.timeout_ms / 3_600_000)
            } else {
                format!("{}m", (h.timeout_ms / 60_000).max(1))
            };
            let mode_str = match h.mode {
                versyxdesk_core::types::HarnessMode::Mcp => "mcp",
                versyxdesk_core::types::HarnessMode::VisionLoop => "vision",
            };
            (
                "Local Harness",
                format!("{} ({mode_str} · {t_lbl})", h.harness.command_name()),
            )
        }
        ProviderId::Ollama => (
            "Local Ollama",
            wb.sanitized_config.providers.ollama.model.clone(),
        ),
    };

    let current_mcp_gate = active_info
        .map(|i| i.mcp_approval_mode)
        .unwrap_or(McpApprovalMode::Auto);

    let is_running = wb
        .active_run
        .as_ref()
        .map(|r| {
            matches!(
                r.status,
                AgentRunStatus::Running | AgentRunStatus::AwaitingApproval
            )
        })
        .unwrap_or(false);

    // Borrow runs directly without deep-cloning step histories on every render
    let mut all_runs: Vec<&AgentRunState> = Vec::new();
    if let Some(ref ar) = wb.active_run {
        all_runs.push(ar);
    }
    for r in &wb.run_history {
        if wb.active_run.as_ref().map(|a| a.run_id.as_str()) != Some(r.run_id.as_str()) {
            all_runs.push(r);
        }
    }

    let has_session = active_info.is_some();

    div()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        // ---------------- TOP FIXED: FLAT PROVIDER BAR + MCP GATE ----------------
        .child(
            div()
                .w_full()
                .flex_none()
                .border_b_1()
                .border_color(theme::border_hairline())
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("ag-switch-provider")
                        .w_full()
                        .px(px(12.))
                        .py(px(8.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_white_03()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.providers_subtab = match active_provider {
                                ProviderId::Anthropic => crate::theme::ProvidersSubTab::Anthropic,
                                ProviderId::OpenAISub => crate::theme::ProvidersSubTab::OpenAISub,
                                ProviderId::LocalHarness => {
                                    crate::theme::ProvidersSubTab::LocalHarness
                                }
                                ProviderId::Ollama => crate::theme::ProvidersSubTab::Ollama,
                            };
                            this.sidebar_tab = SidebarTab::Providers;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(
                                    Icon::new(IconName::Bot)
                                        .size(px(13.5))
                                        .flex_none()
                                        .text_color(theme::text_secondary()),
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
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_primary())
                                                .child(prov_label),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_muted())
                                                .child(prov_model),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_SM))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .child("Switch ›"),
                        ),
                )
                .when(has_session, |col| {
                    col.child(
                        div()
                            .border_t_1()
                            .border_color(theme::border_subtle())
                            .px(px(12.))
                            .py(px(6.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Icon::new(IconName::TriangleAlert)
                                            .size(px(12.5))
                                            .text_color(if current_mcp_gate == McpApprovalMode::Auto {
                                                theme::signal_live()
                                            } else {
                                                theme::amber_400()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_muted())
                                            .child("MCP Gate"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .children([
                                        mcp_gate_pill(
                                            0,
                                            "Auto",
                                            McpApprovalMode::Auto,
                                            current_mcp_gate,
                                            cx,
                                        ),
                                        mcp_gate_pill(
                                            1,
                                            "Submits",
                                            McpApprovalMode::ConfirmSubmit,
                                            current_mcp_gate,
                                            cx,
                                        ),
                                        mcp_gate_pill(
                                            2,
                                            "All",
                                            McpApprovalMode::ConfirmAll,
                                            current_mcp_gate,
                                            cx,
                                        ),
                                    ]),
                            ),
                    )
                }),
        )
        // ---------------- MIDDLE SCROLLABLE FEED (explicit Flex wrapper!) ----------------
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .id("agent-feed-scroll")
                        .size_full()
                        .overflow_y_scrollbar()
                        .child(
                            div()
                                .w_full()
                                .p(px(12.))
                                .flex()
                                .flex_col()
                                .gap(px(12.))
                                // Live MCP Activity Stream (collapsible; pending approvals always remain visible)
                                .when(!wb.mcp_activities.is_empty(), |col| {
                                    let collapsed = wb.mcp_stream_collapsed;
                                    let awaiting_count = wb
                                        .mcp_activities
                                        .iter()
                                        .filter(|a| a.status == McpActivityStatus::AwaitingApproval)
                                        .count();
                                    let visible_items: Vec<_> = wb
                                        .mcp_activities
                                        .iter()
                                        .rev()
                                        .take(8)
                                        .filter(|rec| {
                                            !collapsed
                                                || rec.status
                                                    == McpActivityStatus::AwaitingApproval
                                        })
                                        .collect();

                                    col.child(
                                        div()
                                            .rounded(px(theme::RADIUS_MD))
                                            .bg(theme::bg_card())
                                            .border_1()
                                            .border_color(if awaiting_count > 0 {
                                                theme::amber_border()
                                            } else {
                                                theme::border_hairline()
                                            })
                                            .p(px(10.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .id("mcp-stream-toggle")
                                                    .w_full()
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .px(px(2.))
                                                    .py(px(1.))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::bg_white_03()))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.mcp_stream_collapsed =
                                                            !this.mcp_stream_collapsed;
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(5.))
                                                            .child(
                                                                Icon::new(if collapsed {
                                                                    IconName::ChevronRight
                                                                } else {
                                                                    IconName::ChevronDown
                                                                })
                                                                .size(px(12.))
                                                                .text_color(theme::text_dim()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(theme::TEXT_2XS))
                                                                    .font_weight(
                                                                        gpui::FontWeight::MEDIUM,
                                                                    )
                                                                    .text_color(theme::text_muted())
                                                                    .child(format!(
                                                                        "LIVE MCP STREAM ({})",
                                                                        wb.mcp_activities.len()
                                                                    )),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(if awaiting_count > 0 {
                                                                theme::amber_300()
                                                            } else {
                                                                theme::text_dim()
                                                            })
                                                            .child(if awaiting_count > 0 {
                                                                format!("{awaiting_count} awaiting")
                                                            } else if collapsed {
                                                                "Show".to_string()
                                                            } else {
                                                                "Hide".to_string()
                                                            }),
                                                    ),
                                            )
                                            .children(
                                                visible_items.into_iter().enumerate().map(|(ix, rec)| {
                                                    let is_wait = rec.status
                                                        == McpActivityStatus::AwaitingApproval;
                                                    let is_mcp_uia =
                                                        rec.tool == "desktop_inspect_ui";
                                                    let status_str = match rec.status {
                                                        McpActivityStatus::AwaitingApproval => {
                                                            "awaiting"
                                                        }
                                                        McpActivityStatus::Running => "running",
                                                        McpActivityStatus::Completed => "ok",
                                                        McpActivityStatus::Denied => "denied",
                                                        McpActivityStatus::Error => "error",
                                                    };
                                                    let aid_ok = rec.id.clone();
                                                    let aid_no = rec.id.clone();
                                                    div()
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::bg_input())
                                                        .border_1()
                                                        .border_color(if is_wait {
                                                            theme::amber_border()
                                                        } else {
                                                            theme::border_subtle()
                                                        })
                                                        .px(px(8.))
                                                        .py(px(6.))
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(4.))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap_2()
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(5.))
                                                                        .when(is_mcp_uia, |row| {
                                                                            row.child(
                                                                                Icon::new(
                                                                                    VersyxIcon::ScanSearch,
                                                                                )
                                                                                .size(px(11.5))
                                                                                .flex_none()
                                                                                .text_color(
                                                                                    theme::signal_live_text(),
                                                                                ),
                                                                            )
                                                                        })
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
                                                                                .font_weight(
                                                                                    gpui::FontWeight::MEDIUM,
                                                                                )
                                                                                .text_color(
                                                                                    theme::text_primary(),
                                                                                )
                                                                                .child(
                                                                                    rec.tool.clone(),
                                                                                ),
                                                                        )
                                                                        .when(is_mcp_uia, |row| {
                                                                            row.child(
                                                                                div()
                                                                                    .flex_none()
                                                                                    .px(px(4.))
                                                                                    .py(px(1.))
                                                                                    .rounded(px(
                                                                                        theme::RADIUS_XS,
                                                                                    ))
                                                                                    .bg(theme::bg_elevated())
                                                                                    .border_1()
                                                                                    .border_color(
                                                                                        theme::border_hairline(),
                                                                                    )
                                                                                    .font_family(
                                                                                        theme::MONO_FONT,
                                                                                    )
                                                                                    .text_size(px(10.))
                                                                                    .text_color(
                                                                                        theme::text_secondary(),
                                                                                    )
                                                                                    .child("UI"),
                                                                            )
                                                                        }),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_none()
                                                                        .font_family(
                                                                            theme::MONO_FONT,
                                                                        )
                                                                        .text_size(px(
                                                                            theme::TEXT_2XS,
                                                                        ))
                                                                        .text_color(
                                                                            if matches!(
                                                                                rec.status,
                                                                                McpActivityStatus::Error
                                                                                    | McpActivityStatus::Denied
                                                                            ) {
                                                                                theme::rose_300()
                                                                            } else if is_wait {
                                                                                theme::amber_300()
                                                                            } else {
                                                                                theme::signal_live_text()
                                                                            },
                                                                        )
                                                                        .child(status_str),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .text_size(px(theme::TEXT_XS))
                                                                .text_color(theme::text_secondary())
                                                                .child(rec.label.clone()),
                                                        )
                                                        .when(is_wait, |card| {
                                                            card.child(
                                                                div()
                                                                    .pt(px(2.))
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(6.))
                                                                    .child(
                                                                        div()
                                                                            .id(("mcp-ok", ix))
                                                                            .px(px(9.))
                                                                            .py(px(3.))
                                                                            .rounded(px(theme::RADIUS_SM))
                                                                            .bg(theme::signal_live_bg())
                                                                            .text_size(px(theme::TEXT_XS))
                                                                            .font_weight(
                                                                                gpui::FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(
                                                                                theme::signal_live_text(),
                                                                            )
                                                                            .cursor_pointer()
                                                                            .hover(|s| s.bg(rgba(0x22c55e33)))
                                                                            .on_click(
                                                                                cx.listener(
                                                                                    move |this,
                                                                                          _,
                                                                                          _,
                                                                                          cx| {
                                                                                        if let Some(
                                                                                            ref s,
                                                                                        ) = this
                                                                                            .active_session
                                                                                        {
                                                                                            let _ = s.resolve_mcp_approval(&aid_ok, true);
                                                                                            this.refresh_all_snapshots(cx);
                                                                                        }
                                                                                    },
                                                                                ),
                                                                            )
                                                                            .child("Approve"),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .id(("mcp-no", ix))
                                                                            .px(px(9.))
                                                                            .py(px(3.))
                                                                            .rounded(px(theme::RADIUS_SM))
                                                                            .bg(theme::rose_bg())
                                                                            .text_size(px(theme::TEXT_XS))
                                                                            .font_weight(
                                                                                gpui::FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(
                                                                                theme::rose_300(),
                                                                            )
                                                                            .cursor_pointer()
                                                                            .hover(|s| {
                                                                                s.bg(rgba(0xef444438))
                                                                                    .text_color(theme::rose_200())
                                                                            })
                                                                            .on_click(
                                                                                cx.listener(
                                                                                    move |this,
                                                                                          _,
                                                                                          _,
                                                                                          cx| {
                                                                                        if let Some(
                                                                                            ref s,
                                                                                        ) = this
                                                                                            .active_session
                                                                                        {
                                                                                            let _ = s.resolve_mcp_approval(&aid_no, false);
                                                                                            this.refresh_all_snapshots(cx);
                                                                                        }
                                                                                    },
                                                                                ),
                                                                            )
                                                                            .child("Deny"),
                                                                    ),
                                                            )
                                                        })
                                                }),
                                            ),
                                    )
                                })
                                // Empty State: Agent Ready + 4 Quick Windows Recipes
                                .when(all_runs.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .rounded(px(theme::RADIUS_MD))
                                            .bg(theme::bg_card())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .p(px(12.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(10.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .size(px(28.))
                                                            .rounded(px(theme::RADIUS_SM))
                                                            .bg(theme::bg_pill())
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(
                                                                Icon::new(IconName::Bot)
                                                                    .size(px(14.))
                                                                    .text_color(theme::text_primary()),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .child(
                                                                div()
                                                                    .text_size(px(theme::TEXT_BASE))
                                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                                    .text_color(theme::text_white())
                                                                    .child("Agent Ready"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .text_color(theme::text_muted())
                                                                    .child(if has_session {
                                                                        "Select a recipe or describe a task below."
                                                                    } else if wb.is_sandbox_enabled() {
                                                                        "Connect to Sandbox or a Windows target first."
                                                                    } else {
                                                                        "Connect to a Windows target first."
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(6.))
                                                    .children(
                                                        QUICK_RECIPES.into_iter().enumerate().map(
                                                            |(ix, (title, prompt))| {
                                                                div()
                                                                    .id(("ag-recipe", ix))
                                                                    .px(px(10.))
                                                                    .py(px(7.))
                                                                    .rounded(px(theme::RADIUS_SM))
                                                                    .bg(theme::bg_input())
                                                                    .cursor_pointer()
                                                                    .hover(|s| {
                                                                        s.bg(theme::bg_card_hover())
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        move |this, _, window, cx| {
                                                                            if this.active_session.is_some() {
                                                                                this.start_agent_run_with_goal(
                                                                                    prompt.to_string(),
                                                                                    this.agent_autonomy_mode,
                                                                                    None,
                                                                                    cx,
                                                                                );
                                                                            } else {
                                                                                this.agent_goal_input.update(
                                                                                    cx,
                                                                                    |st, cx| {
                                                                                        st.set_value(
                                                                                            prompt.to_string(),
                                                                                            window,
                                                                                            cx,
                                                                                        )
                                                                                    },
                                                                                );
                                                                                this.show_toast(
                                                                                    if this.is_sandbox_enabled() {
                                                                                        "Launch Sandbox or connect a PC first"
                                                                                    } else {
                                                                                        "Connect to a Windows target first"
                                                                                    },
                                                                                    "warning",
                                                                                    cx,
                                                                                );
                                                                            }
                                                                        },
                                                                    ))
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(theme::TEXT_SM))
                                                                            .font_weight(
                                                                                gpui::FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(
                                                                                theme::text_primary(),
                                                                            )
                                                                            .child(title),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(theme::TEXT_XS))
                                                                            .text_color(theme::text_dim())
                                                                            .child(prompt),
                                                                    )
                                                            },
                                                        ),
                                                    ),
                                            ),
                                    )
                                })
                                // Run History Cards (keyed by stable run_id hash, not shifting list index!)
                                .children(all_runs.into_iter().map(|run| {
                                    render_run_card(wb, run, cx)
                                })),
                        ),
                ),
        )
        // ---------------- BOTTOM FIXED COMPOSER ----------------
        .child(
            div()
                .w_full()
                .flex_none()
                .bg(theme::bg_composer())
                .border_t_1()
                .border_color(theme::border_hairline())
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .children([
                                    autonomy_pill(
                                        0,
                                        "Auto",
                                        AutonomyMode::Autonomous,
                                        wb.agent_autonomy_mode,
                                        cx,
                                    ),
                                    autonomy_pill(
                                        1,
                                        "Confirm",
                                        AutonomyMode::Confirm,
                                        wb.agent_autonomy_mode,
                                        cx,
                                    ),
                                    autonomy_pill(
                                        2,
                                        "Ask",
                                        AutonomyMode::Ask,
                                        wb.agent_autonomy_mode,
                                        cx,
                                    ),
                                ]),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .id("ag-grid-vision")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if wb.agent_grid_overlay {
                                            theme::bg_selected()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if wb.agent_grid_overlay {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| {
                                            if wb.agent_grid_overlay {
                                                s
                                            } else {
                                                s.bg(theme::bg_hover())
                                                    .text_color(theme::text_white())
                                            }
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.agent_grid_overlay = !this.agent_grid_overlay;
                                            cx.notify();
                                        }))
                                        .child(if wb.agent_grid_overlay {
                                            "Grid On"
                                        } else {
                                            "Grid Off"
                                        }),
                                )
                                .child(
                                    div()
                                        .id("ag-ui-tree")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if wb.agent_ui_automation {
                                            theme::bg_selected()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if wb.agent_ui_automation {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| {
                                            if wb.agent_ui_automation {
                                                s
                                            } else {
                                                s.bg(theme::bg_hover())
                                                    .text_color(theme::text_white())
                                            }
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_agent_ui_automation(cx);
                                        }))
                                        .child(
                                            Icon::new(VersyxIcon::ScanSearch)
                                                .size(px(11.5))
                                                .flex_none()
                                                .text_color(if wb.agent_ui_automation {
                                                    theme::signal_live_text()
                                                } else {
                                                    theme::text_dim()
                                                }),
                                        )
                                        .child(if wb.agent_ui_automation {
                                            "UI Tree"
                                        } else {
                                            "UI Off"
                                        }),
                                )
                                .child(
                                    div()
                                        .w(px(1.))
                                        .h(px(12.))
                                        .mx(px(2.))
                                        .bg(theme::toolbar_divider()),
                                )
                                .child(
                                    div()
                                        .id("ag-max-steps")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_muted())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_hover())
                                                .text_color(theme::text_white())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.agent_max_steps = match this.agent_max_steps {
                                                10 => 20,
                                                20 => 40,
                                                40 => 80,
                                                _ => 10,
                                            };
                                            cx.notify();
                                        }))
                                        .child(format!("Max {}", wb.agent_max_steps)),
                                ),
                        ),
                )
                .child(theme::styled_textarea(&wb.agent_goal_input, 74., window, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_dim())
                                .child(if has_session {
                                    "Ctrl+Enter to send · Esc stops"
                                } else {
                                    "No active session"
                                }),
                        )
                        .child(if is_running {
                            div()
                                .id("ag-stop-btn")
                                .flex_none()
                                .h(px(30.))
                                .px(px(12.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::rose_bg())
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::rose_200())
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xef444438)).text_color(theme::text_white()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    AGENT_RUNNER.stop_run();
                                    this.refresh_all_snapshots(cx);
                                }))
                                .child("■  Stop Agent")
                                .into_any_element()
                        } else {
                            div()
                                .id("ag-run-btn")
                                .flex_none()
                                .h(px(30.))
                                .px(px(12.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if has_session {
                                    theme::btn_primary_bg()
                                } else {
                                    theme::bg_pill()
                                })
                                .border_1()
                                .border_color(if has_session {
                                    theme::btn_primary_border()
                                } else {
                                    theme::border_subtle()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if has_session {
                                    theme::text_white()
                                } else {
                                    theme::text_dim()
                                })
                                .when(has_session, |b| {
                                    b.cursor_pointer().hover(|s| {
                                        s.bg(theme::btn_primary_hover())
                                            .border_color(theme::btn_primary_border_hover())
                                    })
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if this.active_session.is_none() {
                                        this.show_toast(
                                            "Connect to a Windows target first",
                                            "warning",
                                            cx,
                                        );
                                        return;
                                    }
                                    this.start_agent_run(window, cx);
                                }))
                                .child("▶  Run Agent")
                                .into_any_element()
                        }),
                ),
        )
}

/// Returns `step.assistant_text` ONLY when it is genuinely distinct from both
/// `step.thought` and `run.final_summary` so the final Markdown response is never
/// repeated verbatim as raw text inside a step trace box.
fn distinct_step_output<'a>(
    step: &'a AgentStepRecord,
    final_summary: Option<&str>,
) -> Option<&'a str> {
    let text = step.assistant_text.as_deref()?.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(thought) = step.thought.as_deref().map(str::trim)
        && !thought.is_empty()
        && thought == text
    {
        return None;
    }
    if let Some(summary) = final_summary.map(str::trim)
        && !summary.is_empty()
    {
        if summary == text {
            return None;
        }
        if step.status == AgentStepStatus::Completed
            && text.len() > 24
            && (summary.contains(text) || text.contains(summary))
        {
            return None;
        }
    }
    Some(text)
}

fn format_duration_ms(ms: u64) -> String {
    if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        let total_sec = (ms + 500) / 1000;
        let hours = total_sec / 3600;
        let mins = (total_sec % 3600) / 60;
        let rem_sec = total_sec % 60;
        if hours > 0 {
            if mins > 0 {
                format!("{hours}h {mins}m")
            } else {
                format!("{hours}h")
            }
        } else if rem_sec > 0 {
            format!("{mins}m {rem_sec}s")
        } else {
            format!("{mins}m")
        }
    }
}

fn run_total_duration_ms(run: &AgentRunState) -> Option<u64> {
    let summed: u64 = run.steps.iter().filter_map(|s| s.duration_ms).sum();
    if summed > 0 {
        return Some(summed);
    }
    if let Some(ref ended) = run.ended_at
        && let (Ok(start), Ok(end)) = (
            chrono::DateTime::parse_from_rfc3339(&run.started_at),
            chrono::DateTime::parse_from_rfc3339(ended),
        )
    {
        let diff = (end - start).num_milliseconds();
        if diff > 0 {
            return Some(diff as u64);
        }
    }
    None
}

fn render_run_card(
    wb: &VersyxDeskWorkbench,
    run: &AgentRunState,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let run_key = stable_hash_id(&run.run_id);
    let (status_txt, status_bg, status_col) = match run.status {
        AgentRunStatus::Running => ("RUNNING", theme::signal_live_bg(), theme::signal_live_text()),
        AgentRunStatus::Paused => ("PAUSED", theme::amber_bg(), theme::amber_300()),
        AgentRunStatus::AwaitingApproval => ("APPROVAL", theme::amber_bg(), theme::amber_300()),
        AgentRunStatus::Completed => ("DONE", theme::signal_live_bg(), theme::signal_live_text()),
        AgentRunStatus::Stopped => ("STOPPED", theme::bg_white_06(), theme::text_muted()),
        AgentRunStatus::Error => ("ERROR", theme::rose_bg(), theme::rose_300()),
    };

    let run_collapsed = wb.collapsed_runs.contains(&run.run_id);
    let final_summary = run
        .final_summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let has_summary = final_summary.is_some();

    // Auto-collapse step traces once a run finishes cleanly with a Markdown response;
    // keep expanded while active, awaiting approval, errored, or when there is no summary.
    let default_steps_open = matches!(
        run.status,
        AgentRunStatus::Running
            | AgentRunStatus::AwaitingApproval
            | AgentRunStatus::Paused
            | AgentRunStatus::Error
    ) || !has_summary;
    let steps_open = wb
        .steps_expanded_overrides
        .get(&run.run_id)
        .copied()
        .unwrap_or(default_steps_open);

    let total_duration = run_total_duration_ms(run).map(format_duration_ms);
    let step_count = run.steps.len();
    let step_count_label = if step_count == 1 {
        "1 step".to_string()
    } else {
        format!("{step_count} steps")
    };

    let trace_summary_label = if step_count == 1 {
        let action = run
            .steps
            .first()
            .and_then(|s| s.action_summary.as_deref())
            .unwrap_or("Step 1");
        format!("1 step · {action}")
    } else {
        let last_action = run
            .steps
            .last()
            .and_then(|s| s.action_summary.as_deref())
            .unwrap_or("Execution trace");
        format!("{step_count_label} · {last_action}")
    };

    let run_id_for_collapse = run.run_id.clone();
    let run_id_for_steps = run.run_id.clone();

    let model_short = run
        .model
        .strip_prefix("harness:")
        .unwrap_or(&run.model)
        .to_string();
    let meta_line = match &total_duration {
        Some(dur) => format!("{model_short} · {step_count_label} · {dur}"),
        None => format!("{model_short} · {step_count_label}"),
    };

    div()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(9.))
        // Clickable Run Header (collapses/expands entire run card)
        .child(
            div()
                .id(("run-hdr", run_key))
                .w_full()
                .rounded(px(theme::RADIUS_SM))
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_white_03()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.collapsed_runs.remove(&run_id_for_collapse) {
                        this.collapsed_runs.insert(run_id_for_collapse.clone());
                    }
                    cx.notify();
                }))
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .pr(px(4.))
                                .flex()
                                .items_start()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_none()
                                        .pt(px(3.))
                                        .child(
                                            Icon::new(if run_collapsed {
                                                IconName::ChevronRight
                                            } else {
                                                IconName::ChevronDown
                                            })
                                            .size(px(13.))
                                            .text_color(theme::text_dim()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(theme::TEXT_SM))
                                        .line_height(px(19.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .when(run_collapsed, |d| d.truncate())
                                        .child(run.goal.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(status_bg)
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(status_col)
                                .child(status_txt),
                        ),
                )
                .child(
                    div()
                        .pl(px(19.))
                        .truncate()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(meta_line),
                ),
        )
        // Collapsible Execution Trace / Steps Section
        .when(!run_collapsed && !run.steps.is_empty(), |card| {
            card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    // Collapsible Trace Toggle Bar
                    .child(
                        div()
                            .id(("run-steps-toggle", run_key))
                            .w_full()
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_input())
                            .px(px(9.))
                            .py(px(6.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_card_hover()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = !steps_open;
                                this.steps_expanded_overrides
                                    .insert(run_id_for_steps.clone(), next);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        Icon::new(if steps_open {
                                            IconName::ChevronDown
                                        } else {
                                            IconName::ChevronRight
                                        })
                                        .size(px(12.))
                                        .flex_none()
                                        .text_color(theme::text_dim()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_secondary())
                                            .child(trace_summary_label),
                                    ),
                            )
                            .when_some(total_duration.clone(), |row, dur| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_dim())
                                        .child(dur),
                                )
                            }),
                    )
                    // Individual Collapsible Step Cards
                    .when(steps_open, |trace| {
                        trace.children(run.steps.iter().enumerate().map(|(six, step)| {
                            render_step_box(wb, run, six, step, final_summary, cx)
                        }))
                    }),
            )
        })
        // Nicely Formatted Markdown Response + ChatGPT/Codex-style Copy Icon Footer
        .when_some(
            (!run_collapsed).then_some(final_summary).flatten(),
            |card, msg| {
                let copy_tag = format!("run-resp:{}", run.run_id);
                card.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .pt(px(10.))
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .px(px(2.))
                                .child(render_markdown(
                                    wb,
                                    run_key,
                                    msg,
                                    MarkdownVariant::Response,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .w_full()
                                .pt(px(2.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(render_copy_response_button(
                                    wb,
                                    ("run-copy-resp", run_key),
                                    copy_tag,
                                    msg.to_string(),
                                    cx,
                                )),
                        ),
                )
            },
        )
        // Run Error Callout (with Copy icon when no final summary is shown)
        .when_some(
            (!run_collapsed).then_some(run.error.clone()).flatten(),
            |card, err| {
                let err_copy_tag = format!("run-err:{}", run.run_id);
                let err_for_copy = err.clone();
                card.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::rose_bg())
                                .border_1()
                                .border_color(theme::rose_border())
                                .p(px(9.))
                                .text_size(px(theme::TEXT_XS))
                                .line_height(px(18.))
                                .text_color(theme::rose_200())
                                .child(err),
                        )
                        .when(!has_summary, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .child(render_copy_response_button(
                                        wb,
                                        ("run-copy-err", run_key),
                                        err_copy_tag,
                                        err_for_copy,
                                        cx,
                                    )),
                            )
                        }),
                )
            },
        )
}

fn render_step_box(
    wb: &VersyxDeskWorkbench,
    run: &AgentRunState,
    six: usize,
    step: &AgentStepRecord,
    final_summary: Option<&str>,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let step_key = format!("{}:{}", run.run_id, step.id);
    let step_hash = stable_hash_id(&step_key);

    let thought_text = step
        .thought
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let output_text = distinct_step_output(step, final_summary);
    let error_text = step
        .error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let has_details = thought_text.is_some() || output_text.is_some() || error_text.is_some();
    let default_step_open = matches!(
        step.status,
        AgentStepStatus::Error | AgentStepStatus::AwaitingApproval | AgentStepStatus::Executing
    );
    let step_open = wb
        .step_detail_overrides
        .get(&step_key)
        .copied()
        .unwrap_or(default_step_open);

    let step_action = match step.status {
        AgentStepStatus::Thinking => step
            .action_summary
            .as_deref()
            .unwrap_or("Observing & planning…"),
        _ => step.action_summary.as_deref().unwrap_or("Step"),
    };

    let is_inspect_ui = is_inspect_ui_step(step);
    let (status_icon, status_color) = match step.status {
        AgentStepStatus::Completed => (IconName::CircleCheck, theme::signal_live_text()),
        AgentStepStatus::AwaitingApproval => (IconName::TriangleAlert, theme::amber_300()),
        AgentStepStatus::Error | AgentStepStatus::Denied => (IconName::CircleX, theme::rose_300()),
        AgentStepStatus::Thinking | AgentStepStatus::Executing => {
            (IconName::LoaderCircle, theme::signal_live())
        }
    };

    let dur_label = step.duration_ms.map(format_duration_ms);
    let step_key_toggle = step_key.clone();
    let is_awaiting = step.status == AgentStepStatus::AwaitingApproval;
    let approve_step_id = step.id.clone();
    let deny_step_id = step.id.clone();

    let show_section_labels = thought_text.is_some() && output_text.is_some();

    div()
        .w_full()
        .min_w_0()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_input())
        .border_1()
        .border_color(if is_awaiting {
            theme::amber_border()
        } else if step.status == AgentStepStatus::Error {
            theme::rose_border()
        } else {
            theme::border_subtle()
        })
        .px(px(9.))
        .py(px(7.))
        .flex()
        .flex_col()
        .gap(px(5.))
        // Step Header Row (click anywhere on header to expand/collapse details)
        .child(
            div()
                .id(("ag-step-hdr", step_hash))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .when(has_details, |hdr| {
                    hdr.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                        this.step_detail_overrides
                            .insert(step_key_toggle.clone(), !step_open);
                        cx.notify();
                    }))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(if is_inspect_ui && step.status == AgentStepStatus::Completed {
                            Icon::new(VersyxIcon::ScanSearch)
                                .size(px(12.5))
                                .flex_none()
                                .text_color(theme::signal_live_text())
                                .into_any_element()
                        } else {
                            Icon::new(status_icon)
                                .size(px(12.5))
                                .flex_none()
                                .text_color(status_color)
                                .into_any_element()
                        })
                        .child(
                            div()
                                .flex_none()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_dim())
                                .child(format!("#{}", step.step_number)),
                        )
                        .when(is_inspect_ui, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .px(px(4.))
                                    .py(px(1.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_hairline())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.))
                                    .text_color(theme::text_secondary())
                                    .child("UI"),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_primary())
                                .child(step_action.to_string()),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .when_some(dur_label, |r, d| {
                            r.child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_dim())
                                    .child(d),
                            )
                        })
                        .when(has_details, |r| {
                            r.child(
                                Icon::new(if step_open {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .size(px(12.))
                                .text_color(theme::text_dim()),
                            )
                        }),
                ),
        )
        // Collapsible Step Details Body (Reasoning / Distinct Output / Error)
        .when(has_details && step_open, |card| {
            card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .when_some(thought_text, |body, thought| {
                        body.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .when(show_section_labels, |d| {
                                    d.child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(10.))
                                            .text_color(theme::text_dim())
                                            .child("REASONING"),
                                    )
                                })
                                .child(render_markdown(
                                    wb,
                                    step_hash.wrapping_add(six * 17 + 1),
                                    thought,
                                    MarkdownVariant::Compact,
                                    cx,
                                )),
                        )
                    })
                    .when_some(output_text, |body, out| {
                        body.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .when(show_section_labels, |d| {
                                    d.child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(10.))
                                            .text_color(theme::text_dim())
                                            .child("OUTPUT"),
                                    )
                                })
                                .child(render_markdown(
                                    wb,
                                    step_hash.wrapping_add(six * 17 + 2),
                                    out,
                                    MarkdownVariant::Compact,
                                    cx,
                                )),
                        )
                    })
                    .when_some(error_text, |body, err| {
                        body.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(theme::TEXT_XS))
                                .line_height(px(17.))
                                .text_color(theme::rose_300())
                                .child(err.to_string()),
                        )
                    }),
            )
        })
        // Inline Co-Pilot Approval Buttons (always visible when awaiting approval)
        .when(is_awaiting, |card| {
            card.child(
                div()
                    .pt(px(4.))
                    .border_t_1()
                    .border_color(theme::amber_border())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .id(("step-ok", step_hash))
                            .flex_1()
                            .py(px(5.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::signal_live_bg())
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.))
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::signal_live_text())
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(0x22c55e33)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                AGENT_RUNNER.resolve_approval(&approve_step_id, true);
                                this.refresh_all_snapshots(cx);
                            }))
                            .child("Approve"),
                    )
                    .child(
                        div()
                            .id(("step-no", step_hash))
                            .flex_1()
                            .py(px(5.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::rose_bg())
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.))
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::rose_300())
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(rgba(0xef444438))
                                    .text_color(theme::rose_200())
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                AGENT_RUNNER.resolve_approval(&deny_step_id, false);
                                this.refresh_all_snapshots(cx);
                            }))
                            .child("Skip"),
                    ),
            )
        })
}

fn mcp_gate_pill(
    ix: usize,
    label: &'static str,
    mode: McpApprovalMode,
    current: McpApprovalMode,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = mode == current;
    let (bg, col) = match mode {
        McpApprovalMode::Auto => (theme::signal_live_bg(), theme::signal_live_text()),
        McpApprovalMode::ConfirmSubmit | McpApprovalMode::ConfirmAll => {
            (theme::amber_bg(), theme::amber_300())
        }
    };
    div()
        .id(("mcp-gate", ix))
        .px(px(7.))
        .py(px(3.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active { bg } else { rgba(0x00000000).into() })
        .text_size(px(theme::TEXT_XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if active { col } else { theme::text_muted() })
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.bg(theme::bg_hover()).text_color(theme::text_white())
            } else {
                s
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(ref s) = this.active_session {
                s.set_mcp_approval_mode(mode);
                this.refresh_all_snapshots(cx);
            }
        }))
        .child(label)
}

fn autonomy_pill(
    ix: usize,
    label: &'static str,
    mode: AutonomyMode,
    current: AutonomyMode,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = mode == current;
    let (bg, col) = match mode {
        AutonomyMode::Autonomous => (theme::signal_live_bg(), theme::signal_live_text()),
        AutonomyMode::Confirm => (theme::amber_bg(), theme::amber_300()),
        AutonomyMode::Ask => (theme::bg_selected(), theme::text_white()),
    };
    div()
        .id(("ag-mode", ix))
        .px(px(8.))
        .py(px(3.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active { bg } else { rgba(0x00000000).into() })
        .text_size(px(theme::TEXT_XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if active { col } else { theme::text_muted() })
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.bg(theme::bg_hover()).text_color(theme::text_white())
            } else {
                s
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.agent_autonomy_mode = mode;
            cx.notify();
        }))
        .child(label)
}

fn is_inspect_ui_step(step: &AgentStepRecord) -> bool {
    matches!(step.action, Some(DesktopAction::InspectUi { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_step(status: AgentStepStatus, thought: Option<&str>, text: Option<&str>) -> AgentStepRecord {
        AgentStepRecord {
            id: "step-1".into(),
            step_number: 1,
            timestamp: "2026-12-09T16:00:00Z".into(),
            status,
            thought: thought.map(str::to_string),
            assistant_text: text.map(str::to_string),
            action: None,
            action_summary: Some("MCP Native Harness Session".into()),
            screenshot_data_url: None,
            duration_ms: Some(14_230),
            error: None,
        }
    }

    #[test]
    fn suppresses_step_output_matching_final_summary() {
        let summary = "I opened PowerShell and verified the system report.\n\n- **Host** — `HOMESERVER`";
        let step = mk_step(AgentStepStatus::Completed, None, Some(summary));
        assert_eq!(distinct_step_output(&step, Some(summary)), None);
        assert_eq!(distinct_step_output(&step, Some(&format!("  {summary}\n"))), None);
    }

    #[test]
    fn suppresses_step_output_matching_thought_or_substring_when_completed() {
        let step = mk_step(
            AgentStepStatus::Completed,
            Some("Checking system info"),
            Some("Checking system info"),
        );
        assert_eq!(distinct_step_output(&step, None), None);

        let full = "Intro.\n\n- **Computer and OS** — HOMESERVER running Windows 11 Home 26H2.";
        let partial = "- **Computer and OS** — HOMESERVER running Windows 11 Home 26H2.";
        let step2 = mk_step(AgentStepStatus::Completed, None, Some(partial));
        assert_eq!(distinct_step_output(&step2, Some(full)), None);
    }

    #[test]
    fn preserves_distinct_intermediate_or_error_output() {
        let step = mk_step(
            AgentStepStatus::Completed,
            Some("Opening PowerShell first"),
            Some("Clicked Start menu and launched pwsh.exe."),
        );
        assert_eq!(
            distinct_step_output(&step, Some("Done — PowerShell reported Windows 11 26H2.")),
            Some("Clicked Start menu and launched pwsh.exe.")
        );

        let err_step = mk_step(
            AgentStepStatus::Error,
            None,
            Some("Partial stdout before timeout"),
        );
        assert_eq!(
            distinct_step_output(&err_step, None),
            Some("Partial stdout before timeout")
        );
    }

    #[test]
    fn formats_durations_human_readably() {
        assert_eq!(format_duration_ms(450), "0.5s");
        assert_eq!(format_duration_ms(14_230), "14.2s");
        assert_eq!(format_duration_ms(60_000), "1m");
        assert_eq!(format_duration_ms(92_400), "1m 32s");
        assert_eq!(format_duration_ms(3_600_000), "1h");
        assert_eq!(format_duration_ms(3_720_000), "1h 2m");
    }

    #[test]
    fn identifies_inspect_ui_steps_for_badge_rendering() {
        let mut step = mk_step(AgentStepStatus::Completed, None, Some("UI Tree (uia)"));
        assert!(!is_inspect_ui_step(&step));
        step.action = Some(DesktopAction::InspectUi {
            scope: None,
            filter_text: Some("Save".into()),
            roles: None,
            ocr_fallback: None,
        });
        assert!(is_inspect_ui_step(&step));
    }
}
