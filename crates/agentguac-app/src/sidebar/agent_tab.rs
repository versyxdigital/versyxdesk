use crate::state::VersyxDeskWorkbench;
use crate::theme::{self, SidebarTab};
use agentguac_core::agent::runner::AGENT_RUNNER;
use agentguac_core::types::{
    AgentRunState, AgentRunStatus, AutonomyMode, McpActivityStatus, McpApprovalMode, ProviderId,
    SessionInfo,
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::text::TextView;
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
                agentguac_core::types::HarnessMode::Mcp => "mcp",
                agentguac_core::types::HarnessMode::VisionLoop => "vision",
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
        // ---------------- TOP FIXED: PROVIDER QUICK CARD + MCP GATE ----------------
        .child(
            div()
                .w_full()
                .flex_none()
                .p(px(12.))
                .border_b_1()
                .border_color(theme::border_hairline())
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .id("ag-switch-provider")
                        .w_full()
                        .rounded(px(10.))
                        .bg(theme::bg_card())
                        .border_1()
                        .border_color(theme::border_hairline())
                        .px(px(10.))
                        .py(px(8.))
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
                                        .size(px(14.))
                                        .flex_none()
                                        .text_color(theme::text_primary()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(1.))
                                                        .rounded(px(4.))
                                                        .bg(theme::bg_pill())
                                                        .border_1()
                                                        .border_color(theme::border_hairline())
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_primary())
                                                        .child(prov_label),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_XS))
                                                .text_color(theme::text_secondary())
                                                .child(prov_model),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .child("Switch ›"),
                        ),
                )
                .when(has_session, |col| {
                    col.child(
                        div()
                            .rounded_lg()
                            .bg(theme::bg_card())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .px(px(8.))
                            .py(px(6.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(
                                        Icon::new(IconName::TriangleAlert)
                                            .size(px(13.))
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
                                    .p(px(2.))
                                    .rounded_md()
                                    .bg(theme::bg_input())
                                    .border_1()
                                    .border_color(theme::border_hairline())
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
                                // Live MCP Activity Stream
                                .when(!wb.mcp_activities.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .rounded(px(12.))
                                            .bg(theme::bg_card())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .p(px(10.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(theme::text_muted())
                                                            .child(format!(
                                                                "LIVE MCP STREAM ({})",
                                                                wb.mcp_activities.len()
                                                            )),
                                                    ),
                                            )
                                            .children(
                                                wb.mcp_activities
                                                    .iter()
                                                    .rev()
                                                    .take(8)
                                                    .enumerate()
                                                    .map(|(ix, rec)| {
                                                        let is_wait = rec.status
                                                            == McpActivityStatus::AwaitingApproval;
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
                                                            .rounded_lg()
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
                                                                            .truncate()
                                                                            .font_family(theme::MONO_FONT)
                                                                            .text_size(px(theme::TEXT_XS))
                                                                            .font_weight(
                                                                                gpui::FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(
                                                                                theme::text_primary(),
                                                                            )
                                                                            .child(rec.tool.clone()),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .flex_none()
                                                                            .font_family(theme::MONO_FONT)
                                                                            .text_size(px(theme::TEXT_2XS))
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
                                                                                .rounded_md()
                                                                                .bg(theme::signal_live_bg())
                                                                                .border_1()
                                                                                .border_color(theme::signal_live_border())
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
                                                                                .rounded_md()
                                                                                .bg(theme::rose_bg())
                                                                                .border_1()
                                                                                .border_color(
                                                                                    theme::rose_border(),
                                                                                )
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
                                            .rounded(px(14.))
                                            .bg(theme::bg_card())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .p(px(14.))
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
                                                            .size(px(30.))
                                                            .rounded_lg()
                                                            .bg(theme::bg_pill())
                                                            .border_1()
                                                            .border_color(theme::border_hairline())
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(
                                                                Icon::new(IconName::Bot)
                                                                    .size(px(15.))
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
                                                                    } else {
                                                                        "Connect to Sandbox or a Windows target first."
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
                                                                    .py(px(8.))
                                                                    .rounded_lg()
                                                                    .bg(theme::bg_input())
                                                                    .border_1()
                                                                    .border_color(theme::border_subtle())
                                                                    .cursor_pointer()
                                                                    .hover(|s| {
                                                                        s.bg(theme::bg_card_hover())
                                                                            .border_color(theme::border_strong())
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
                                                                                    "Launch Sandbox or connect a PC first",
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
                                    render_run_card(wb, run, window, cx)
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
                                .p(px(2.))
                                .rounded_lg()
                                .bg(theme::bg_input())
                                .border_1()
                                .border_color(theme::border_subtle())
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
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .id("ag-grid-vision")
                                        .px(px(7.))
                                        .py(px(4.))
                                        .rounded_md()
                                        .bg(if wb.agent_grid_overlay {
                                            theme::bg_tab_active()
                                        } else {
                                            theme::bg_pill()
                                        })
                                        .border_1()
                                        .border_color(if wb.agent_grid_overlay {
                                            theme::border_strong()
                                        } else {
                                            theme::border_subtle()
                                        })
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(if wb.agent_grid_overlay {
                                            theme::text_white()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_primary())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.agent_grid_overlay = !this.agent_grid_overlay;
                                            cx.notify();
                                        }))
                                        .child(if wb.agent_grid_overlay {
                                            "Grid ON"
                                        } else {
                                            "Grid OFF"
                                        }),
                                )
                                .child(
                                    div()
                                        .id("ag-max-steps")
                                        .px(px(7.))
                                        .py(px(4.))
                                        .rounded_md()
                                        .bg(theme::bg_pill())
                                        .border_1()
                                        .border_color(theme::border_subtle())
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_muted())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_primary())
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
                                    "Esc stops autonomous run"
                                } else {
                                    "No active session"
                                }),
                        )
                        .child(if is_running {
                            div()
                                .id("ag-stop-btn")
                                .flex_none()
                                .h(px(32.))
                                .px(px(13.))
                                .rounded_lg()
                                .bg(theme::rose_bg())
                                .border_1()
                                .border_color(theme::rose_border())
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
                                .h(px(32.))
                                .px(px(13.))
                                .rounded_lg()
                                .bg(if has_session {
                                    theme::accent_solid()
                                } else {
                                    theme::bg_pill()
                                })
                                .border_1()
                                .border_color(if has_session {
                                    theme::accent_solid()
                                } else {
                                    theme::border_subtle()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(if has_session {
                                    theme::accent_fg()
                                } else {
                                    theme::text_dim()
                                })
                                .when(has_session, |b| {
                                    b.cursor_pointer()
                                        .hover(|s| s.bg(theme::accent_solid_hover()))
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

fn render_run_card(
    wb: &VersyxDeskWorkbench,
    run: &AgentRunState,
    window: &mut Window,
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

    div()
        .rounded(px(12.))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(8.))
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
                        .text_size(px(theme::TEXT_SM))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_white())
                        .child(run.goal.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .py(px(2.))
                        .rounded_md()
                        .bg(status_bg)
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(status_col)
                        .child(status_txt),
                ),
        )
        .children(run.steps.iter().enumerate().map(|(six, step)| {
            let thought_key = format!("{}:{six}", run.run_id);
            let thought_id = stable_hash_id(&thought_key);
            let thought_open = wb.expanded_thoughts.contains(&thought_key);
            let tk_toggle = thought_key.clone();
            let thought_text = step.thought.as_deref().unwrap_or("").trim().to_string();
            let has_thought = !thought_text.is_empty();
            let step_action = step.action_summary.as_deref().unwrap_or("thinking");

            div()
                .rounded_lg()
                .bg(theme::bg_input())
                .border_1()
                .border_color(theme::border_subtle())
                .px(px(9.))
                .py(px(7.))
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
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_primary())
                                .child(format!("Step {} · {step_action}", step.step_number)),
                        )
                        .when(has_thought, |r| {
                            r.child(
                                div()
                                    .id(("ag-thought", thought_id))
                                    .flex_none()
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_dim())
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(theme::text_secondary()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.expanded_thoughts.remove(&tk_toggle) {
                                            this.expanded_thoughts.insert(tk_toggle.clone());
                                        }
                                        cx.notify();
                                    }))
                                    .child(if thought_open {
                                        "Hide thought ▴"
                                    } else {
                                        "Thought ▾"
                                    }),
                            )
                        }),
                )
                .when(has_thought && thought_open, |card| {
                    card.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::text_muted())
                            .child(thought_text),
                    )
                })
                .when_some(step.assistant_text.clone(), |card, res| {
                    card.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::text_secondary())
                            .child(res),
                    )
                })
                .when_some(step.error.clone(), |card, err| {
                    card.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::rose_300())
                            .child(err),
                    )
                })
        }))
        .when_some(run.final_summary.clone(), |card, msg| {
            card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .text_size(px(theme::TEXT_SM))
                    .text_color(theme::text_primary())
                    .child(TextView::markdown(("run-md", run_key), msg, window, cx).selectable(true)),
            )
        })
        .when_some(run.error.clone(), |card, err| {
            card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .rounded_lg()
                    .bg(theme::rose_bg())
                    .border_1()
                    .border_color(theme::rose_border())
                    .p(px(8.))
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::rose_200())
                    .child(err),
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
    let (bg, border, col) = match mode {
        McpApprovalMode::Auto => (
            theme::signal_live_bg(),
            theme::signal_live_border(),
            theme::signal_live_text(),
        ),
        McpApprovalMode::ConfirmSubmit | McpApprovalMode::ConfirmAll => {
            (theme::amber_bg(), theme::amber_border(), theme::amber_300())
        }
    };
    div()
        .id(("mcp-gate", ix))
        .px(px(7.))
        .py(px(2.))
        .rounded(px(4.))
        .bg(if active { bg } else { rgba(0x00000000).into() })
        .border_1()
        .border_color(if active {
            border
        } else {
            rgba(0x00000000).into()
        })
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::TEXT_2XS))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .text_color(if active { col } else { theme::text_muted() })
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.bg(theme::bg_white_03()).text_color(theme::text_primary())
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
    let (bg, border, col) = match mode {
        AutonomyMode::Autonomous => (
            theme::signal_live_bg(),
            theme::signal_live_border(),
            theme::signal_live_text(),
        ),
        AutonomyMode::Confirm => (theme::amber_bg(), theme::amber_border(), theme::amber_300()),
        AutonomyMode::Ask => (
            theme::bg_tab_active(),
            theme::border_strong(),
            theme::text_primary(),
        ),
    };
    div()
        .id(("ag-mode", ix))
        .px(px(9.))
        .py(px(4.))
        .rounded_md()
        .bg(if active { bg } else { rgba(0x00000000).into() })
        .border_1()
        .border_color(if active {
            border
        } else {
            rgba(0x00000000).into()
        })
        .text_size(px(theme::TEXT_XS))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .text_color(if active { col } else { theme::text_dim() })
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.bg(theme::bg_white_03()).text_color(theme::text_primary())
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
