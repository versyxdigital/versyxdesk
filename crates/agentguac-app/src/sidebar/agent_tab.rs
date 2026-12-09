use crate::state::AgentGuacWorkbench;
use crate::theme::{
    accent_cyan, accent_indigo, bg_card, bg_elevated, border_subtle, status_amber, status_green,
    status_red, text_muted, text_primary,
};
use agentguac_core::agent::runner::AGENT_RUNNER;
use agentguac_core::store::config::CONFIG_STORE;
use agentguac_core::types::{
    AgentRunStatus, AgentStepStatus, AutonomyMode, McpActivityStatus, McpApprovalMode, ProviderId,
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _,
    Window, div, prelude::FluentBuilder as _,
};
use gpui_component::Disableable as _;
use gpui_component::Sizable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::Input;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::text::TextView;
use serde_json::json;

pub fn render_agent_tab(
    wb: &AgentGuacWorkbench,
    window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    let active_provider = wb.sanitized_config.agent.active_provider;
    let providers = [
        ("ap-anth", "Anthropic", ProviderId::Anthropic),
        ("ap-oai", "OpenAI", ProviderId::OpenAISub),
        ("ap-cli", "Harness", ProviderId::LocalHarness),
        ("ap-ol", "Ollama", ProviderId::Ollama),
    ];

    let mcp_mode = wb
        .active_session
        .as_ref()
        .map(|s| s.get_info().mcp_approval_mode)
        .unwrap_or(McpApprovalMode::ConfirmSubmit);

    let mcp_modes = [
        ("mg-auto", "Auto", McpApprovalMode::Auto),
        ("mg-submit", "Submits", McpApprovalMode::ConfirmSubmit),
        ("mg-all", "All", McpApprovalMode::ConfirmAll),
    ];

    let autonomy_modes = [
        ("au-auto", "Auto", AutonomyMode::Autonomous),
        ("au-confirm", "Confirm", AutonomyMode::Confirm),
        ("au-ask", "Ask", AutonomyMode::Ask),
    ];

    let is_running = wb
        .active_run
        .as_ref()
        .map(|r| matches!(r.status, AgentRunStatus::Running | AgentRunStatus::AwaitingApproval))
        .unwrap_or(false);

    let mcp_recent: Vec<_> = wb.mcp_activities.iter().rev().take(12).cloned().collect();
    let display_run = wb.active_run.as_ref().or_else(|| wb.run_history.first());

    div()
        .id("agent-tab-scroll")
        .size_full()
        .p_3()
        .overflow_y_scrollbar()
        .flex()
        .flex_col()
        .gap_3()
        // Provider Quick Selector
        .child(
            div()
                .p_2p5()
                .rounded_md()
                .bg(bg_card())
                .border_1()
                .border_color(border_subtle())
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().text_xs().text_color(text_muted()).child("Active AI Provider"))
                .child(
                    div()
                        .grid()
                        .grid_cols(4)
                        .gap_1()
                        .children(providers.into_iter().map(|(id, lbl, pid)| {
                            let b = Button::new(id).label(lbl).xsmall();
                            (if active_provider == pid {
                                b.primary()
                            } else {
                                b.ghost()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                CONFIG_STORE.update_agent_defaults(json!({ "activeProvider": pid }));
                                this.refresh_all_snapshots(cx);
                            }))
                        })),
                ),
        )
        // MCP Co-Pilot Gate + Live MCP Activity Feed
        .child(
            div()
                .p_2p5()
                .rounded_md()
                .bg(bg_card())
                .border_1()
                .border_color(border_subtle())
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
                                .child("MCP Co-Pilot Gate"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .children(mcp_modes.into_iter().map(|(id, lbl, mode)| {
                                    let b = Button::new(id).label(lbl).xsmall();
                                    (if mcp_mode == mode { b.primary() } else { b.ghost() }).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(ref s) = this.active_session {
                                                s.set_mcp_approval_mode(mode);
                                                this.refresh_all_snapshots(cx);
                                            }
                                        }),
                                    )
                                })),
                        ),
                )
                .when(mcp_recent.is_empty(), |box_el| {
                    box_el.child(
                        div()
                            .text_xs()
                            .text_color(text_muted())
                            .child("No external MCP tool calls yet on this session."),
                    )
                })
                .children(mcp_recent.into_iter().enumerate().map(|(ix, act)| {
                    let status_col = match act.status {
                        McpActivityStatus::AwaitingApproval => status_amber(),
                        McpActivityStatus::Running => accent_cyan(),
                        McpActivityStatus::Completed => status_green(),
                        McpActivityStatus::Denied | McpActivityStatus::Error => status_red(),
                    };
                    let aid_yes = act.id.clone();
                    let aid_no = act.id.clone();

                    div()
                        .p_2()
                        .rounded_sm()
                        .bg(bg_elevated())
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
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(text_primary())
                                        .child(act.tool.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(status_col)
                                        .child(match act.status {
                                            McpActivityStatus::AwaitingApproval => "AWAITING",
                                            McpActivityStatus::Running => "RUNNING",
                                            McpActivityStatus::Completed => "OK",
                                            McpActivityStatus::Denied => "DENIED",
                                            McpActivityStatus::Error => "ERR",
                                        }),
                                ),
                        )
                        .child(div().text_xs().text_color(text_muted()).child(act.label.clone()))
                        .when_some(act.error.clone(), |el, err| {
                            el.child(div().text_xs().text_color(status_red()).child(err))
                        })
                        .when(act.status == McpActivityStatus::AwaitingApproval, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .pt_1()
                                    .child(
                                        Button::new(("mcp-app", ix))
                                            .label("Approve")
                                            .xsmall()
                                            .success()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ref s) = this.active_session {
                                                    s.resolve_mcp_approval(&aid_yes, true);
                                                    this.refresh_all_snapshots(cx);
                                                }
                                            })),
                                    )
                                    .child(
                                        Button::new(("mcp-den", ix))
                                            .label("Deny")
                                            .xsmall()
                                            .danger()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ref s) = this.active_session {
                                                    s.resolve_mcp_approval(&aid_no, false);
                                                    this.refresh_all_snapshots(cx);
                                                }
                                            })),
                                    ),
                            )
                        })
                })),
        )
        // Goal Composer
        .child(
            div()
                .p_2p5()
                .rounded_md()
                .bg(bg_card())
                .border_1()
                .border_color(accent_indigo())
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
                                .child("Goal Composer"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .children(autonomy_modes.into_iter().map(|(id, lbl, m)| {
                                    let b = Button::new(id).label(lbl).xsmall();
                                    (if wb.agent_autonomy_mode == m {
                                        b.primary()
                                    } else {
                                        b.ghost()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.agent_autonomy_mode = m;
                                        cx.notify();
                                    }))
                                })),
                        ),
                )
                .child(Input::new(&wb.agent_goal_input))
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
                                    Checkbox::new("ag-grid-vision")
                                        .label("Grid")
                                        .checked(wb.agent_grid_overlay)
                                        .on_click(cx.listener(|this, checked, _, cx| {
                                            this.agent_grid_overlay = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .children([10u32, 20, 40].into_iter().map(|n| {
                                            let b = Button::new(("ag-steps", n as usize))
                                                .label(format!("{n}s"))
                                                .xsmall();
                                            (if wb.agent_max_steps == n {
                                                b.primary()
                                            } else {
                                                b.ghost()
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.agent_max_steps = n;
                                                cx.notify();
                                            }))
                                        })),
                                ),
                        )
                        .child(if is_running {
                            Button::new("ag-stop")
                                .label("Stop Run")
                                .xsmall()
                                .danger()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    AGENT_RUNNER.stop_run();
                                    this.refresh_all_snapshots(cx);
                                }))
                        } else {
                            Button::new("ag-run")
                                .label("Run Agent")
                                .xsmall()
                                .primary()
                                .disabled(wb.active_session.is_none())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.start_agent_run(cx);
                                }))
                        }),
                ),
        )
        // Active / Recent Run Steps
        .when_some(display_run, |col, run| {
            let run = run.clone();
            let status_txt = match run.status {
                AgentRunStatus::Running => "RUNNING",
                AgentRunStatus::Paused => "PAUSED",
                AgentRunStatus::AwaitingApproval => "AWAITING APPROVAL",
                AgentRunStatus::Completed => "COMPLETED",
                AgentRunStatus::Stopped => "STOPPED",
                AgentRunStatus::Error => "ERROR",
            };
            let steps_rev: Vec<_> = run.steps.iter().rev().cloned().collect();
            col.child(
                div()
                    .p_2p5()
                    .rounded_md()
                    .bg(bg_card())
                    .border_1()
                    .border_color(border_subtle())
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
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(text_primary())
                                    .child(format!("Run · {}", run.model)),
                            )
                            .child(div().text_xs().text_color(accent_cyan()).child(status_txt)),
                    )
                    .child(div().text_xs().text_color(text_muted()).child(run.goal.clone()))
                    .when_some(run.final_summary.clone(), |el, summary| {
                        el.child(
                            div()
                                .p_2()
                                .rounded_sm()
                                .bg(bg_elevated())
                                .border_1()
                                .border_color(status_green())
                                .child(TextView::markdown(
                                    SharedString::from(format!("run-summary-{}", run.run_id)),
                                    summary,
                                    window,
                                    cx,
                                )),
                        )
                    })
                    .when_some(run.error.clone(), |el, err| {
                        el.child(div().text_xs().text_color(status_red()).child(err))
                    })
                    .children(steps_rev.into_iter().map(|step| {
                        let sid_yes = step.id.clone();
                        let sid_no = step.id.clone();
                        let st_badge = match step.status {
                            AgentStepStatus::Thinking => "THINKING",
                            AgentStepStatus::AwaitingApproval => "CONFIRM?",
                            AgentStepStatus::Executing => "EXEC",
                            AgentStepStatus::Completed => "DONE",
                            AgentStepStatus::Denied => "DENIED",
                            AgentStepStatus::Error => "ERROR",
                        };
                        div()
                            .p_2()
                            .rounded_sm()
                            .bg(bg_elevated())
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
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(text_primary())
                                            .child(format!(
                                                "Step {} · {}",
                                                step.step_number,
                                                step.action_summary.as_deref().unwrap_or("Reasoning")
                                            )),
                                    )
                                    .child(div().text_xs().text_color(text_muted()).child(st_badge)),
                            )
                            .when_some(step.thought.clone(), |el, th| {
                                el.child(div().text_xs().text_color(text_muted()).child(th))
                            })
                            .when_some(step.assistant_text.clone(), |el, txt| {
                                if txt.trim().is_empty() {
                                    el
                                } else {
                                    el.child(TextView::markdown(
                                        SharedString::from(format!("step-md-{}", step.id)),
                                        txt,
                                        window,
                                        cx,
                                    ))
                                }
                            })
                            .when_some(step.error.clone(), |el, err| {
                                el.child(div().text_xs().text_color(status_red()).child(err))
                            })
                            .when(step.status == AgentStepStatus::AwaitingApproval, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            Button::new(("step-app", step.step_number as usize))
                                                .label("Approve")
                                                .xsmall()
                                                .success()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    AGENT_RUNNER.resolve_approval(&sid_yes, true);
                                                    this.refresh_all_snapshots(cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(("step-den", step.step_number as usize))
                                                .label("Deny")
                                                .xsmall()
                                                .danger()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    AGENT_RUNNER.resolve_approval(&sid_no, false);
                                                    this.refresh_all_snapshots(cx);
                                                })),
                                        ),
                                )
                            })
                    })),
            )
        })
}
