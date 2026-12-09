use crate::state::AgentGuacWorkbench;
use crate::theme::{self, SidebarTab};
use agentguac_core::agent::runner::AGENT_RUNNER;
use agentguac_core::types::{
    AgentRunState, AgentRunStatus, AutonomyMode, McpActivityStatus, McpApprovalMode, ProviderId,
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::text::TextView;
use gpui_component::{Icon, IconName};

const QUICK_RECIPES: [(&str, &str); 4] = [
    (
        "Open Notepad & write note",
        "Open Notepad via Win+R, type a quick status note with today's date, and verify it appears cleanly.",
    ),
    (
        "Check system info in PowerShell",
        "Open PowerShell, inspect the current environment and system info, and summarize what you see.",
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

pub fn render_agent_tab(
    wb: &AgentGuacWorkbench,
    window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    let active_provider = wb.sanitized_config.agent.active_provider;
    let (prov_label, prov_model, prov_bg, prov_border, prov_col) = match active_provider {
        ProviderId::Anthropic => (
            "Anthropic API",
            wb.sanitized_config.providers.anthropic.model.clone(),
            theme::amber_bg(),
            theme::amber_border(),
            theme::amber_300(),
        ),
        ProviderId::OpenAISub => (
            "OpenAI Sub",
            wb.sanitized_config.providers.openai_sub.model.clone(),
            theme::emerald_bg(),
            theme::emerald_border(),
            theme::emerald_300(),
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
                theme::violet_bg(),
                theme::violet_border(),
                theme::violet_300(),
            )
        }
        ProviderId::Ollama => (
            "Local Ollama",
            wb.sanitized_config.providers.ollama.model.clone(),
            theme::sky_bg(),
            theme::sky_border(),
            theme::sky_300(),
        ),
    };

    let current_mcp_gate = wb
        .active_session
        .as_ref()
        .map(|s| s.get_info().mcp_approval_mode)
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

    // Combine active run + history (avoid duplicating active run id)
    let mut all_runs: Vec<AgentRunState> = Vec::new();
    if let Some(ref ar) = wb.active_run {
        all_runs.push(ar.clone());
    }
    for r in &wb.run_history {
        if wb.active_run.as_ref().map(|a| a.run_id.as_str()) != Some(r.run_id.as_str()) {
            all_runs.push(r.clone());
        }
    }

    let has_session = wb.active_session.is_some();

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
                // Provider Quick Card (full-card click matching AgentChatTab.tsx)
                .child(
                    div()
                        .id("ag-switch-provider")
                        .w_full()
                        .rounded_lg()
                        .bg(rgba(0x131924ff))
                        .border_1()
                        .border_color(theme::border_hairline())
                        .px(px(10.))
                        .py(px(8.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0x171f2dff)).border_color(theme::border_strong()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar_tab = SidebarTab::Providers;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(
                                    Icon::new(IconName::Bot)
                                        .size(px(14.))
                                        .text_color(theme::emerald_400()),
                                )
                                .child(
                                    div()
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
                                                        .bg(prov_bg)
                                                        .border_1()
                                                        .border_color(prov_border)
                                                        .font_family("Consolas")
                                                        .text_size(px(10.))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(prov_col)
                                                        .child(prov_label),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .font_family("Consolas")
                                                .text_size(px(11.))
                                                .text_color(theme::text_secondary())
                                                .child(prov_model),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .child("Switch ›"),
                        ),
                )
                // MCP Gate selector card (matching AgentChatTab.tsx)
                .when(has_session, |col| {
                    col.child(
                        div()
                            .rounded_lg()
                            .bg(rgba(0x0e131cff))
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
                                            .size(px(11.))
                                            .text_color(theme::amber_400()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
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
                                    .bg(rgba(0x080b11ff))
                                    .border_1()
                                    .border_color(theme::border_hairline())
                                    .children([
                                        mcp_gate_pill(0, "Auto", McpApprovalMode::Auto, current_mcp_gate, cx),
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
        // ---------------- MIDDLE SCROLLABLE FEED ----------------
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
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
                                // Live MCP Activity Stream (when non-empty)
                                .when(!wb.mcp_activities.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .rounded_xl()
                                            .bg(theme::violet_bg())
                                            .border_1()
                                            .border_color(theme::violet_border())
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
                                                            .text_size(px(10.))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(theme::violet_300())
                                                            .child(format!(
                                                                "LIVE MCP STREAM ({})",
                                                                wb.mcp_activities.len()
                                                            )),
                                                    ),
                                            )
                                            .children(wb.mcp_activities.iter().rev().take(8).enumerate().map(
                                                |(ix, rec)| {
                                                    let is_wait = rec.status == McpActivityStatus::AwaitingApproval;
                                                    let status_str = match rec.status {
                                                        McpActivityStatus::AwaitingApproval => "awaiting",
                                                        McpActivityStatus::Running => "running",
                                                        McpActivityStatus::Completed => "ok",
                                                        McpActivityStatus::Denied => "denied",
                                                        McpActivityStatus::Error => "error",
                                                    };
                                                    let aid_ok = rec.id.clone();
                                                    let aid_no = rec.id.clone();
                                                    div()
                                                        .rounded_lg()
                                                        .bg(rgba(0x0d1118d0))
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
                                                                        .font_family("Consolas")
                                                                        .text_size(px(10.))
                                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                        .text_color(theme::violet_300())
                                                                        .child(rec.tool.clone()),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .font_family("Consolas")
                                                                        .text_size(px(9.))
                                                                        .text_color(if matches!(rec.status, McpActivityStatus::Error | McpActivityStatus::Denied) {
                                                                            theme::rose_300()
                                                                        } else if is_wait {
                                                                            theme::amber_300()
                                                                        } else {
                                                                            theme::emerald_300()
                                                                        })
                                                                        .child(status_str),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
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
                                                                            .bg(theme::emerald_500())
                                                                            .text_size(px(10.))
                                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                            .text_color(theme::text_dark())
                                                                            .cursor_pointer()
                                                                            .on_click(cx.listener(
                                                                                move |this, _, _, cx| {
                                                                                    if let Some(ref s) = this.active_session {
                                                                                        let _ = s.resolve_mcp_approval(&aid_ok, true);
                                                                                        this.refresh_all_snapshots(cx);
                                                                                    }
                                                                                },
                                                                            ))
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
                                                                            .border_color(theme::rose_border())
                                                                            .text_size(px(10.))
                                                                            .text_color(theme::rose_300())
                                                                            .cursor_pointer()
                                                                            .on_click(cx.listener(
                                                                                move |this, _, _, cx| {
                                                                                    if let Some(ref s) = this.active_session {
                                                                                        let _ = s.resolve_mcp_approval(&aid_no, false);
                                                                                        this.refresh_all_snapshots(cx);
                                                                                    }
                                                                                },
                                                                            ))
                                                                            .child("Deny"),
                                                                    ),
                                                            )
                                                        })
                                                },
                                            )),
                                    )
                                })
                                // Empty State: Agent Ready + 4 Quick Windows Recipes
                                .when(all_runs.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .rounded_xl()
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
                                                            .bg(theme::emerald_bg_soft())
                                                            .border_1()
                                                            .border_color(theme::emerald_border())
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(
                                                                Icon::new(IconName::Bot)
                                                                    .size(px(15.))
                                                                    .text_color(theme::emerald_400()),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .child(
                                                                div()
                                                                    .text_size(px(13.))
                                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                    .text_color(theme::text_white())
                                                                    .child("Agent Ready"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.))
                                                                    .text_color(theme::text_muted())
                                                                    .child(if has_session {
                                                                        "Click a quick recipe or describe a task below."
                                                                    } else {
                                                                        "Connect to Sandbox or a Windows PC first."
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(6.))
                                                    .children(QUICK_RECIPES.into_iter().enumerate().map(
                                                        |(ix, (title, prompt))| {
                                                            div()
                                                                .id(("ag-recipe", ix))
                                                                .px(px(10.))
                                                                .py(px(8.))
                                                                .rounded_lg()
                                                                .bg(theme::bg_white_03())
                                                                .border_1()
                                                                .border_color(theme::border_subtle())
                                                                .cursor_pointer()
                                                                .hover(|s| {
                                                                    s.bg(theme::bg_white_06())
                                                                        .border_color(theme::emerald_border())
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
                                                                            this.agent_goal_input.update(cx, |st, cx| {
                                                                                st.set_value(prompt.to_string(), window, cx)
                                                                            });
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
                                                                        .text_size(px(12.))
                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                        .text_color(theme::text_primary())
                                                                        .child(title),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(10.))
                                                                        .text_color(theme::text_dim())
                                                                        .child(prompt),
                                                                )
                                                        },
                                                    )),
                                            ),
                                    )
                                })
                                // Run History Cards
                                .children(all_runs.into_iter().enumerate().map(|(rix, run)| {
                                    render_run_card(wb, rix, run, window, cx)
                                })),
                        ),
                ),
        )
        // ---------------- BOTTOM FIXED COMPOSER (#0c1018) ----------------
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
                // Mode pills + Grid toggle + Max Steps
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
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
                                    autonomy_pill(0, "Auto", AutonomyMode::Autonomous, wb.agent_autonomy_mode, cx),
                                    autonomy_pill(1, "Confirm", AutonomyMode::Confirm, wb.agent_autonomy_mode, cx),
                                    autonomy_pill(2, "Ask", AutonomyMode::Ask, wb.agent_autonomy_mode, cx),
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
                                        .py(px(3.))
                                        .rounded_md()
                                        .bg(if wb.agent_grid_overlay {
                                            theme::sky_bg()
                                        } else {
                                            theme::bg_pill()
                                        })
                                        .border_1()
                                        .border_color(if wb.agent_grid_overlay {
                                            theme::sky_border()
                                        } else {
                                            theme::border_subtle()
                                        })
                                        .font_family("Consolas")
                                        .text_size(px(10.))
                                        .text_color(if wb.agent_grid_overlay {
                                            theme::sky_300()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .cursor_pointer()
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
                                        .py(px(3.))
                                        .rounded_md()
                                        .bg(theme::bg_pill())
                                        .border_1()
                                        .border_color(theme::border_subtle())
                                        .font_family("Consolas")
                                        .text_size(px(10.))
                                        .text_color(theme::text_muted())
                                        .cursor_pointer()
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
                // Multiline Goal Input
                .child(theme::styled_textarea(&wb.agent_goal_input, 68.))
                // Run / Stop CTA Row
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(10.))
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
                                .px(px(14.))
                                .py(px(7.))
                                .rounded_lg()
                                .bg(theme::rose_500())
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_white())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::rose_400()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    AGENT_RUNNER.stop_run();
                                    this.refresh_all_snapshots(cx);
                                }))
                                .child("■  Stop Agent")
                                .into_any_element()
                        } else {
                            div()
                                .id("ag-run-btn")
                                .px(px(14.))
                                .py(px(7.))
                                .rounded_lg()
                                .bg(if has_session {
                                    theme::emerald_500()
                                } else {
                                    theme::bg_pill()
                                })
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(if has_session {
                                    theme::text_dark()
                                } else {
                                    theme::text_dim()
                                })
                                .cursor_pointer()
                                .when(has_session, |b| b.hover(|s| s.bg(theme::emerald_400())))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_agent_run(window, cx);
                                }))
                                .child("▶  Run Agent")
                                .into_any_element()
                        }),
                ),
        )
}

fn render_run_card(
    wb: &AgentGuacWorkbench,
    rix: usize,
    run: AgentRunState,
    window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement + use<> {
    let (status_txt, status_bg, status_col) = match run.status {
        AgentRunStatus::Running => ("RUNNING", theme::emerald_bg(), theme::emerald_300()),
        AgentRunStatus::Paused => ("PAUSED", theme::amber_bg(), theme::amber_300()),
        AgentRunStatus::AwaitingApproval => ("APPROVAL", theme::amber_bg(), theme::amber_300()),
        AgentRunStatus::Completed => ("DONE", theme::emerald_bg_soft(), theme::emerald_300()),
        AgentRunStatus::Stopped => ("STOPPED", theme::bg_white_06(), theme::text_muted()),
        AgentRunStatus::Error => ("ERROR", theme::rose_bg(), theme::rose_300()),
    };

    div()
        .rounded_xl()
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(8.))
        // Header: Goal + Status badge
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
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
                        .font_family("Consolas")
                        .text_size(px(9.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(status_col)
                        .child(status_txt),
                ),
        )
        // Steps list
        .children(run.steps.iter().enumerate().map(|(six, step)| {
            let thought_key = format!("{}:{six}", run.run_id);
            let thought_open = wb.expanded_thoughts.contains(&thought_key);
            let tk_toggle = thought_key.clone();
            let thought_text = step.thought.as_deref().unwrap_or("").trim().to_string();
            let has_thought = !thought_text.is_empty();
            let step_action = step
                .action_summary
                .as_deref()
                .unwrap_or("thinking");

            div()
                .rounded_lg()
                .bg(theme::bg_white_03())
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
                                .font_family("Consolas")
                                .text_size(px(10.))
                                .text_color(theme::emerald_300())
                                .child(format!("Step {} · {step_action}", step.step_number)),
                        )
                        .when(has_thought, |r| {
                            r.child(
                                div()
                                    .id(("ag-thought", rix * 100 + six))
                                    .text_size(px(10.))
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
                            .text_size(px(11.))
                            .text_color(theme::text_muted())
                            .child(thought_text),
                    )
                })
                .when_some(step.assistant_text.clone(), |card, res| {
                    card.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme::text_secondary())
                            .child(res),
                    )
                })
                .when_some(step.error.clone(), |card, err| {
                    card.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme::rose_300())
                            .child(err),
                    )
                })
        }))
        // Final GFM Markdown Summary
        .when_some(run.final_summary.clone(), |card, msg| {
            card.child(
                div()
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .text_size(px(12.))
                    .text_color(theme::text_primary())
                    .child(TextView::markdown(("run-md", rix), msg, window, cx).selectable(true)),
            )
        })
        // Error banner
        .when_some(run.error.clone(), |card, err| {
            card.child(
                div()
                    .rounded_lg()
                    .bg(theme::rose_bg())
                    .border_1()
                    .border_color(theme::rose_border())
                    .p(px(8.))
                    .text_size(px(11.))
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
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement + use<> {
    let active = mode == current;
    let is_auto = mode == McpApprovalMode::Auto;
    div()
        .id(("mcp-gate", ix))
        .px(px(7.))
        .py(px(2.))
        .rounded(px(4.))
        .bg(if active {
            if is_auto {
                theme::emerald_bg()
            } else {
                theme::amber_bg()
            }
        } else {
            rgba(0x00000000).into()
        })
        .font_family("Consolas")
        .text_size(px(9.))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .text_color(if active {
            if is_auto {
                theme::emerald_300()
            } else {
                theme::amber_200()
            }
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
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
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement + use<> {
    let active = mode == current;
    let (bg, border, col) = match mode {
        AutonomyMode::Autonomous => (theme::emerald_bg(), theme::emerald_border(), theme::emerald_300()),
        AutonomyMode::Confirm => (theme::amber_bg(), theme::amber_border(), theme::amber_300()),
        AutonomyMode::Ask => (theme::sky_bg(), theme::sky_border(), theme::sky_300()),
    };
    div()
        .id(("ag-mode", ix))
        .px(px(9.))
        .py(px(3.))
        .rounded_md()
        .bg(if active { bg } else { rgba(0x00000000).into() })
        .border_1()
        .border_color(if active { border } else { rgba(0x00000000).into() })
        .text_size(px(10.))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .text_color(if active { col } else { theme::text_dim() })
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.agent_autonomy_mode = mode;
            cx.notify();
        }))
        .child(label)
}
