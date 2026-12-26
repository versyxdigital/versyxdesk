use crate::assets::VersyxIcon;
use crate::markdown::{MarkdownVariant, render_copy_response_button, render_markdown};
use crate::state::{
    CoAgentScopeDraft, PlaybookEditorKind, PlaybookRecordingState, PlaybookScopeFilter,
    RecorderUiMode, VersyxDeskWorkbench,
};
use crate::theme::{self, SidebarTab};
use crate::{AgentChatCopyContextRun, AgentChatCopyConversation};
use versyxdesk_core::agent::runner::AGENT_RUNNER;
use versyxdesk_core::desktop::coop::sanitize_single_line_text;
use versyxdesk_core::fleet::MAX_FLEET_TARGETS;
use versyxdesk_core::recorder::RecordedStepKind;
use versyxdesk_core::types::{
    AgentRunState, AgentRunStatus, AgentStepRecord, AgentStepStatus, AutonomyMode, CoopBoardKind,
    DesktopAction, FleetDispatchRun, FleetDispatchStatus, FleetTargetState, McpActivityStatus,
    McpApprovalMode, PendingApprovalKind, Playbook, PlaybookKind, ProviderId, SessionInfo,
    SessionLeaseSnapshot,
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::input::Copy as TextCopyAction;
use gpui_component::label::Label;
use gpui_component::native_menu::NativeMenu;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ElementExt as _, GlobalState, Icon, IconName};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};

/// Formats a single agent run (prompt, final response or step outputs, and error if any) into clean
/// Markdown suitable for pasting into docs, tickets, or external chat windows.
pub fn format_run_markdown(run: &AgentRunState) -> String {
    let mut out = String::new();
    let goal = run.goal.trim();
    let agent_lbl = run
        .agent_label
        .as_deref()
        .map(|s| sanitize_single_line_text(s, 32))
        .filter(|s| !s.is_empty());
    let model_short = run.model.strip_prefix("harness:").unwrap_or(&run.model);

    if !goal.is_empty() {
        out.push_str("### User\n\n");
        out.push_str(goal);
    }

    let summary = run
        .final_summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let header_name = match agent_lbl {
        Some(lbl) if !model_short.is_empty() => format!("Assistant ({lbl} · {model_short})"),
        Some(lbl) => format!("Assistant ({lbl})"),
        None if !model_short.is_empty() => format!("Assistant ({model_short})"),
        None => "Assistant".to_string(),
    };

    if let Some(summary) = summary {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&format!("### {header_name}\n\n"));
        out.push_str(summary);
    } else {
        // When a run is still streaming or finished without a final summary, include any
        // non-empty step outputs/thoughts (and step errors if run.error is absent) so partial
        // conversations copy cleanly too.
        let mut fragments: Vec<String> = Vec::new();
        let has_run_err = run
            .error
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        for step in &run.steps {
            if let Some(out_txt) = distinct_step_output(step, None) {
                fragments.push(out_txt.to_string());
            } else if let Some(thought) = step
                .thought
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                fragments.push(thought.to_string());
            }
            if !has_run_err
                && let Some(step_err) = step
                    .error
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                fragments.push(format!("Step #{} error: {step_err}", step.step_number));
            }
        }
        if !fragments.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(&format!("### {header_name}\n\n"));
            out.push_str(&fragments.join("\n\n"));
        }
    }

    if let Some(err) = run
        .error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str("### Error\n\n");
        out.push_str(err);
    }

    out
}

/// Formats multiple agent runs into a single chronological Markdown conversation transcript
/// (`oldest -> newest`, matching natural reading order even though the sidebar renders newest-first).
pub fn format_conversation_markdown(runs: &[&AgentRunState]) -> String {
    if runs.is_empty() {
        return String::new();
    }
    let mut ordered: Vec<&AgentRunState> = runs.to_vec();
    // Feed order is newest-first; reverse first so equal/missing timestamps keep oldest-first order,
    // then stably sort by parsed RFC-3339 `started_at` using a strict total order.
    ordered.reverse();
    ordered.sort_by(|a, b| {
        let ta = chrono::DateTime::parse_from_rfc3339(&a.started_at).ok();
        let tb = chrono::DateTime::parse_from_rfc3339(&b.started_at).ok();
        match (ta, tb) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
    });

    ordered
        .into_iter()
        .map(format_run_markdown)
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n---\n\n")
}

fn show_agent_chat_context_menu(
    this: &mut VersyxDeskWorkbench,
    run_id: Option<String>,
    position: gpui::Point<gpui::Pixels>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) {
    // Always focus `agent_feed_focus` so `Copy` routes to `Root`'s window-selection copy
    // (never to a previously focused `Input` inside the Co-Agent / Playbook / Coop Board area).
    // Focusing does not clear `TextSelection`.
    window.focus(&this.agent_feed_focus, cx);
    this.agent_chat_context_run_id = run_id.clone();
    let has_selection = !gpui_base::TextSelection::selected_text(window, cx)
        .trim()
        .is_empty();
    let has_runs = !this.visible_agent_runs().is_empty();
    let mut menu = NativeMenu::new().menu_with_disabled(
        "Copy Selection",
        !has_selection,
        Box::new(TextCopyAction),
    );
    if run_id.is_some() {
        menu = menu.menu("Copy This Turn", Box::new(AgentChatCopyContextRun));
    }
    menu = menu.separator().menu_with_disabled(
        "Copy Whole Conversation",
        !has_runs,
        Box::new(AgentChatCopyConversation),
    );
    menu.show(position, window, cx);
}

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
        ProviderId::Gemini => (
            "Google Gemini",
            wb.sanitized_config.providers.gemini.model.clone(),
        ),
        ProviderId::OpenAICompat => {
            let oc = &wb.sanitized_config.providers.openai_compat;
            let model_str = if oc.model.trim().is_empty() {
                oc.preset.clone()
            } else {
                oc.model.clone()
            };
            ("OpenAI-Compat", model_str)
        }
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

    let active_sid = active_info.map(|i| i.id.as_str());
    let session_live_runs: Vec<&AgentRunState> = match active_sid {
        Some(sid) => wb
            .active_runs
            .iter()
            .filter(|r| r.session_id == sid && r.status.is_live())
            .collect(),
        None => Vec::new(),
    };
    let live_count = session_live_runs.len();
    let max_agents = wb.max_agents_per_session() as usize;
    let at_agent_cap = live_count >= max_agents;
    let is_running = live_count > 0;

    let total_active_runs = wb.active_runs.iter().filter(|r| r.status.is_live()).count();
    let show_scope_toggle = active_sid.is_some()
        && (wb.agent_runs_scope_all
            || total_active_runs > live_count
            || (total_active_runs > 0 && !is_running)
            || wb.sessions.len() > 1
            || wb
                .run_history
                .iter()
                .any(|r| active_sid.is_some_and(|sid| r.session_id != sid)));

    // Borrow runs directly without deep-cloning step histories on every render.
    let all_runs: Vec<&AgentRunState> = wb.visible_agent_runs();

    let has_session = active_info.is_some();
    let show_roster_bar = has_session && (live_count > 0 || max_agents > 1);
    let coop_snap = wb.session_coop_snapshot.as_ref();
    let board_has_content = coop_snap.is_some_and(|c| {
        !c.board.claims.is_empty()
            || !c.board.notes.is_empty()
            || !c.board.recent_peer_actions.is_empty()
    });
    let show_coop_board =
        has_session && (live_count >= 2 || board_has_content || wb.coop_board_expanded == Some(true));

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
                            let subtab = match active_provider {
                                ProviderId::Anthropic => crate::theme::ProvidersSubTab::Anthropic,
                                ProviderId::OpenAISub => crate::theme::ProvidersSubTab::OpenAISub,
                                ProviderId::Gemini => crate::theme::ProvidersSubTab::Gemini,
                                ProviderId::OpenAICompat => {
                                    crate::theme::ProvidersSubTab::OpenAICompat
                                }
                                ProviderId::LocalHarness => {
                                    crate::theme::ProvidersSubTab::LocalHarness
                                }
                                ProviderId::Ollama => crate::theme::ProvidersSubTab::Ollama,
                            };
                            this.sidebar_tab = SidebarTab::Providers;
                            this.select_provider_card(subtab, active_provider, cx);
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
                })
                // Compact Session Agent Roster Bar (shown when >1 max agents or live agent exists)
                .when(show_roster_bar, |col| {
                    col.child(render_session_roster_bar(
                        wb,
                        &session_live_runs,
                        max_agents,
                        coop_snap.map(|c| &c.lease),
                        cx,
                    ))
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
                .relative()
                .child(
                    div()
                        .id("agent-feed-scroll")
                        .key_context("AgentChatFeed")
                        .track_focus(&wb.agent_feed_focus)
                        .on_action(cx.listener(|this, _: &AgentChatCopyContextRun, _, cx| {
                            if let Some(run_id) = this.agent_chat_context_run_id.clone() {
                                this.copy_agent_run_by_id(&run_id, cx);
                            }
                        }))
                        .on_action(cx.listener(|this, _: &AgentChatCopyConversation, _, cx| {
                            this.copy_visible_agent_conversation(cx);
                        }))
                        .size_full()
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .track_scroll(&wb.agent_feed_scroll)
                        .child(
                            div()
                                .w_full()
                                .p(px(12.))
                                .flex()
                                .flex_col()
                                .gap(px(12.))
                                // Inline Add Co-Agent Composer (strictly mounted once here)
                                .when(has_session && wb.co_agent_composer_open, |col| {
                                    col.child(render_co_agent_composer(
                                        wb,
                                        active_info.expect("has_session"),
                                        live_count,
                                        max_agents,
                                        window,
                                        cx,
                                    ))
                                })
                                // Unified Cross-Session Pending Approvals Queue (Mission Control renders this
                                // inline on the main canvas when `active_info.is_none()`, avoiding duplicate rendering)
                                .when(has_session && !wb.all_pending_approvals.is_empty(), |col| {
                                    col.child(render_unified_approvals_card(wb, "sb", cx))
                                })
                                // Collapsible Shared Coordination Board (Claims, Peer Notes, Redacted Actions, Steer Team)
                                .when(show_coop_board, |col| {
                                    col.child(render_coop_board_card(
                                        wb,
                                        coop_snap,
                                        live_count,
                                        board_has_content,
                                        cx,
                                    ))
                                })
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
                                                    let is_mcp_uia = matches!(
                                                        rec.tool.as_str(),
                                                        "desktop_inspect_ui"
                                                            | "desktop_click_element"
                                                            | "desktop_type_element"
                                                    );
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
                                                    let rec_agent_lbl = rec
                                                        .agent_label
                                                        .as_deref()
                                                        .map(|s| sanitize_single_line_text(s, 24))
                                                        .filter(|s| !s.is_empty());
                                                    let rec_agent_dot = theme::agent_color_hsla(
                                                        rec.agent_color.as_deref(),
                                                        0xff,
                                                    );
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
                                                                        .when_some(
                                                                            rec_agent_lbl,
                                                                            |row, lbl| {
                                                                                row.child(
                                                                                    div()
                                                                                        .flex_none()
                                                                                        .max_w(px(
                                                                                            92.,
                                                                                        ))
                                                                                        .px(px(4.))
                                                                                        .py(px(0.5))
                                                                                        .rounded(
                                                                                            px(theme::RADIUS_XS),
                                                                                        )
                                                                                        .bg(theme::bg_elevated())
                                                                                        .border_1()
                                                                                        .border_color(
                                                                                            theme::border_subtle(),
                                                                                        )
                                                                                        .flex()
                                                                                        .items_center()
                                                                                        .gap(px(3.5))
                                                                                        .child(
                                                                                            div()
                                                                                                .flex_none()
                                                                                                .size(px(4.5))
                                                                                                .rounded_full()
                                                                                                .bg(rec_agent_dot),
                                                                                        )
                                                                                        .child(
                                                                                            div()
                                                                                                .min_w_0()
                                                                                                .truncate()
                                                                                                .font_family(theme::MONO_FONT)
                                                                                                .text_size(px(9.5))
                                                                                                .text_color(theme::text_primary())
                                                                                                .child(lbl),
                                                                                        ),
                                                                                )
                                                                            },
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
                                // Playbooks, Reusable Workflows & Prompt Library (always reachable; expanded when empty)
                                .child(render_playbooks_section(
                                    wb,
                                    active_info,
                                    all_runs.is_empty(),
                                    window,
                                    cx,
                                ))
                                // Multi-Session Run Scope Filter (`This Session` | `All Sessions`) + Copy Whole Conversation
                                .when(show_scope_toggle || !all_runs.is_empty(), |col| {
                                    let all_scope = wb.agent_runs_scope_all;
                                    let all_label = if total_active_runs > 0 {
                                        format!("All ({total_active_runs} active)")
                                    } else {
                                        "All Sessions".to_string()
                                    };
                                    let conv_copied = wb.is_copied("agent-conv");
                                    let has_runs = !all_runs.is_empty();
                                    col.child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_dim())
                                                    .child("AGENT RUNS"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .when(has_runs, |row| {
                                                        row.child(
                                                            div()
                                                                .id("ag-copy-conversation")
                                                                .px(px(6.))
                                                                .py(px(2.))
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(4.))
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .font_weight(
                                                                    gpui::FontWeight::MEDIUM,
                                                                )
                                                                .text_color(if conv_copied {
                                                                    theme::signal_live_text()
                                                                } else {
                                                                    theme::text_muted()
                                                                })
                                                                .cursor_pointer()
                                                                .hover(|s| {
                                                                    s.bg(theme::bg_hover())
                                                                        .text_color(
                                                                            theme::text_white(),
                                                                        )
                                                                })
                                                                .tooltip(move |window, cx| {
                                                                    Tooltip::new(if conv_copied {
                                                                        "Conversation copied!"
                                                                    } else {
                                                                        "Copy whole conversation as Markdown"
                                                                    })
                                                                    .build(window, cx)
                                                                })
                                                                .on_mouse_down(
                                                                    MouseButton::Left,
                                                                    |_, _, cx| {
                                                                        GlobalState::suppress_text_selection(cx);
                                                                    },
                                                                )
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.copy_visible_agent_conversation(cx);
                                                                    },
                                                                ))
                                                                .child(
                                                                    Icon::new(if conv_copied {
                                                                        IconName::Check
                                                                    } else {
                                                                        IconName::Copy
                                                                    })
                                                                    .size(px(11.5))
                                                                    .text_color(if conv_copied {
                                                                        theme::signal_live_text()
                                                                    } else {
                                                                        theme::text_muted()
                                                                    }),
                                                                )
                                                                .child(if conv_copied {
                                                                    "Copied"
                                                                } else {
                                                                    "Copy Chat"
                                                                }),
                                                        )
                                                    })
                                                    .when(show_scope_toggle, |row| {
                                                        row.child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(2.))
                                                                .p(px(2.))
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(theme::bg_input())
                                                                .border_1()
                                                                .border_color(
                                                                    theme::border_subtle(),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id("ag-runs-scope-session")
                                                                        .px(px(6.))
                                                                        .py(px(1.5))
                                                                        .rounded(px(
                                                                            theme::RADIUS_XS,
                                                                        ))
                                                                        .bg(if !all_scope {
                                                                            theme::bg_selected()
                                                                        } else {
                                                                            rgba(0x00000000).into()
                                                                        })
                                                                        .text_size(px(10.))
                                                                        .font_weight(
                                                                            gpui::FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(if !all_scope {
                                                                            theme::text_white()
                                                                        } else {
                                                                            theme::text_muted()
                                                                        })
                                                                        .cursor_pointer()
                                                                        .on_mouse_down(
                                                                            MouseButton::Left,
                                                                            |_, _, cx| {
                                                                                GlobalState::suppress_text_selection(cx);
                                                                            },
                                                                        )
                                                                        .on_click(cx.listener(
                                                                            |this, _, _, cx| {
                                                                                this.agent_runs_scope_all = false;
                                                                                cx.notify();
                                                                            },
                                                                        ))
                                                                        .child("This Session"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id("ag-runs-scope-all")
                                                                        .px(px(6.))
                                                                        .py(px(1.5))
                                                                        .rounded(px(
                                                                            theme::RADIUS_XS,
                                                                        ))
                                                                        .bg(if all_scope {
                                                                            theme::bg_selected()
                                                                        } else {
                                                                            rgba(0x00000000).into()
                                                                        })
                                                                        .text_size(px(10.))
                                                                        .font_weight(
                                                                            gpui::FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(if all_scope {
                                                                            theme::text_white()
                                                                        } else {
                                                                            theme::text_muted()
                                                                        })
                                                                        .cursor_pointer()
                                                                        .on_mouse_down(
                                                                            MouseButton::Left,
                                                                            |_, _, cx| {
                                                                                GlobalState::suppress_text_selection(cx);
                                                                            },
                                                                        )
                                                                        .on_click(cx.listener(
                                                                            |this, _, _, cx| {
                                                                                this.agent_runs_scope_all = true;
                                                                                cx.notify();
                                                                            },
                                                                        ))
                                                                        .child(all_label),
                                                                ),
                                                        )
                                                    }),
                                            ),
                                    )
                                })
                                // Run History Cards (keyed by stable run_id hash; contained selection
                                // lets users highlight & copy across parts of or whole conversations!)
                                .when(!all_runs.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(12.))
                                            .on_mouse_down(
                                                MouseButton::Right,
                                                cx.listener(
                                                    |this,
                                                     evt: &MouseDownEvent,
                                                     window,
                                                     cx| {
                                                        show_agent_chat_context_menu(
                                                            this,
                                                            None,
                                                            evt.position,
                                                            window,
                                                            cx,
                                                        );
                                                        cx.stop_propagation();
                                                    },
                                                ),
                                            )
                                            .children(all_runs.into_iter().map(|run| {
                                                let show_host = wb.agent_runs_scope_all
                                                    || active_sid.is_none()
                                                    || active_sid
                                                        .is_some_and(|sid| sid != run.session_id);
                                                render_run_card(wb, run, show_host, cx)
                                            }))
                                            .contain_text_selection("agent-chat-runs"),
                                    )
                                }),
                        ),
                )
                .vertical_scrollbar(&wb.agent_feed_scroll),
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
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id("ag-save-playbook-btn")
                                        .flex_none()
                                        .h(px(30.))
                                        .px(px(8.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_pill())
                                        .border_1()
                                        .border_color(theme::border_subtle())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(4.))
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_secondary())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_white())
                                        })
                                        .tooltip(|window, cx| {
                                            Tooltip::new("Save current prompt as reusable Playbook")
                                                .build(window, cx)
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let draft =
                                                this.agent_goal_input.read(cx).value().to_string();
                                            this.open_new_playbook_editor(
                                                (!draft.trim().is_empty()).then_some(draft),
                                                None,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(Icon::new(IconName::Plus).size(px(11.)))
                                        .child("Playbook"),
                                )
                                .child(if at_agent_cap && is_running {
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
                                        .hover(|s| {
                                            s.bg(rgba(0xef444438)).text_color(theme::text_white())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(sid) = this.active_session_id.clone() {
                                                this.stop_agent_run_for_session(&sid, false, cx);
                                            }
                                        }))
                                        .child(if live_count > 1 {
                                            "■  Stop All"
                                        } else {
                                            "■  Stop Agent"
                                        })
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
                                        .child(if is_running {
                                            "▶  Add Agent"
                                        } else {
                                            "▶  Run Agent"
                                        })
                                        .into_any_element()
                                }),
                        ),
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
    show_host_badge: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let run_key = stable_hash_id(&run.run_id);
    let is_live_run = run.status.is_live();
    let host_label = wb.session_host_label(&run.session_id);
    let session_still_open = wb.sessions.iter().any(|s| s.id == run.session_id);
    let run_sid_jump = run.session_id.clone();
    let run_id_stop = run.run_id.clone();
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

    let run_id_for_collapse_btn = run.run_id.clone();
    let run_id_for_collapse_meta = run.run_id.clone();
    let run_id_for_ctx = run.run_id.clone();
    let run_id_for_steps = run.run_id.clone();

    let model_short = run
        .model
        .strip_prefix("harness:")
        .unwrap_or(&run.model)
        .to_string();
    let stale_suffix = if run.stale_retries > 0 {
        format!(" · {} retried", run.stale_retries)
    } else {
        String::new()
    };
    let meta_line = match &total_duration {
        Some(dur) => format!("{model_short} · {step_count_label} · {dur}{stale_suffix}"),
        None => format!("{model_short} · {step_count_label}{stale_suffix}"),
    };
    let is_selected_run = wb.selected_agent_run_id.as_deref() == Some(run.run_id.as_str())
        && is_live_run;
    let agent_badge_label = run
        .agent_label
        .as_deref()
        .map(|s| sanitize_single_line_text(s, 32))
        .filter(|s| !s.is_empty());
    let agent_dot_col = theme::agent_color_hsla(run.agent_color.as_deref(), 0xff);
    let card_border_col = if is_selected_run {
        theme::agent_color_hsla(run.agent_color.as_deref(), 0xb0)
    } else {
        theme::border_hairline()
    };
    let scope_badge = describe_run_scope_badge(run);
    let is_sub_agent = run.parent_run_id.is_some();

    div()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(card_border_col)
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(9.))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                show_agent_chat_context_menu(
                    this,
                    Some(run_id_for_ctx.clone()),
                    evt.position,
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        // Run Header (collapse toggle on chevron + metadata row so prompt text stays freely selectable!)
        .child(
            div()
                .id(("run-hdr", run_key))
                .w_full()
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
                                .pr(px(4.))
                                .flex()
                                .items_start()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .id(("run-collapse", run_key))
                                        .flex_none()
                                        .mt(px(1.))
                                        .size(px(18.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(if run_collapsed {
                                                "Expand turn"
                                            } else {
                                                "Collapse turn"
                                            })
                                            .build(window, cx)
                                        })
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.collapsed_runs.remove(&run_id_for_collapse_btn)
                                            {
                                                this.collapsed_runs
                                                    .insert(run_id_for_collapse_btn.clone());
                                            }
                                            cx.notify();
                                        }))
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
                                .child(if run_collapsed {
                                    div()
                                        .id(("run-goal-collapsed", run_key))
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .line_height(px(19.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            GlobalState::suppress_text_selection(cx);
                                        })
                                        .on_click({
                                            let rid = run.run_id.clone();
                                            cx.listener(move |this, _, _, cx| {
                                                this.collapsed_runs.remove(&rid);
                                                cx.notify();
                                            })
                                        })
                                        .child(run.goal.clone())
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .cursor_text()
                                        .child(
                                            Label::new(run.goal.clone())
                                                .id(("run-goal", run_key))
                                                .selectable(true)
                                                .w_full()
                                                .min_w_0()
                                                .text_size(px(theme::TEXT_SM))
                                                .line_height(px(19.))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_white()),
                                        )
                                        .into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child({
                                    let run_goal_save = run.goal.clone();
                                    div()
                                        .id(("run-save-pb", run_key))
                                        .size(px(20.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(theme::bg_pill())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(theme::text_dim())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_white())
                                        })
                                        .tooltip(|window, cx| {
                                            Tooltip::new("Save prompt as Playbook")
                                                .build(window, cx)
                                        })
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            let title: String = run_goal_save
                                                .chars()
                                                .take(40)
                                                .collect::<String>()
                                                .trim()
                                                .to_string();
                                            this.open_new_playbook_editor(
                                                Some(run_goal_save.clone()),
                                                (!title.is_empty()).then_some(title),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(Icon::new(IconName::Plus).size(px(10.)))
                                })
                                .when(is_live_run, |hdr| {
                                    hdr.child(
                                        div()
                                            .id(("run-stop", run_key))
                                            .flex_none()
                                            .px(px(5.))
                                            .py(px(1.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(theme::rose_bg())
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(9.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::rose_200())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(rgba(0xef444438))
                                                    .text_color(theme::text_white())
                                            })
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.stop_agent_run_by_id(&run_id_stop, cx);
                                            }))
                                            .child("Stop"),
                                    )
                                })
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
                        ),
                )
                .child(
                    div()
                        .id(("run-meta-toggle", run_key))
                        .pl(px(22.))
                        .w_full()
                        .min_w_0()
                        .rounded(px(theme::RADIUS_XS))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_white_03()))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            GlobalState::suppress_text_selection(cx);
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.collapsed_runs.remove(&run_id_for_collapse_meta) {
                                this.collapsed_runs.insert(run_id_for_collapse_meta.clone());
                            }
                            cx.notify();
                        }))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.))
                        .when_some(agent_badge_label, |row, lbl| {
                            row.child(
                                div()
                                    .flex_none()
                                    .px(px(5.))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_input())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(px(5.))
                                            .rounded_full()
                                            .bg(agent_dot_col),
                                    )
                                    .child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(9.5))
                                            .text_color(theme::text_primary())
                                            .child(lbl),
                                    ),
                            )
                        })
                        .when(is_sub_agent, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .px(px(4.))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_pill())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(9.))
                                    .text_color(theme::text_muted())
                                    .child("CO-AGENT"),
                            )
                        })
                        .when_some(scope_badge, |row, sc| {
                            row.child(
                                div()
                                    .flex_none()
                                    .max_w(px(150.))
                                    .truncate()
                                    .px(px(5.))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_input())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(9.5))
                                    .text_color(theme::text_secondary())
                                    .child(sc),
                            )
                        })
                        .when(show_host_badge, |row| {
                            row.child(
                                div()
                                    .id(("run-host-jump", run_key))
                                    .flex_none()
                                    .px(px(5.))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_pill())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(9.5))
                                    .text_color(if session_still_open {
                                        theme::text_primary()
                                    } else {
                                        theme::text_dim()
                                    })
                                    .when(session_still_open, |b| {
                                        b.cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.jump_to_session(
                                                    &run_sid_jump,
                                                    false,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                    })
                                    .child(host_label),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_dim())
                                .child(meta_line),
                        ),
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
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                GlobalState::suppress_text_selection(cx);
                            })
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
                                    run_key,
                                    msg,
                                    MarkdownVariant::Response,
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
                                .cursor_text()
                                .child(
                                    Label::new(err)
                                        .id(("run-err-txt", run_key))
                                        .selectable(true)
                                        .w_full()
                                        .min_w_0()
                                        .text_size(px(theme::TEXT_XS))
                                        .line_height(px(18.))
                                        .text_color(theme::rose_200()),
                                ),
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
    let is_semantic_ui = is_semantic_ui_step(step);
    let (status_icon, status_color) = match step.status {
        AgentStepStatus::Completed => (IconName::CircleCheck, theme::signal_live_text()),
        AgentStepStatus::AwaitingApproval => (IconName::TriangleAlert, theme::amber_300()),
        AgentStepStatus::StaleRetried => (IconName::RefreshCw, theme::amber_300()),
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
                    hdr.cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            GlobalState::suppress_text_selection(cx);
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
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
                        .when(is_semantic_ui, |row| {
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
                                    step_hash.wrapping_add(six * 17 + 1),
                                    thought,
                                    MarkdownVariant::Compact,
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
                                    step_hash.wrapping_add(six * 17 + 2),
                                    out,
                                    MarkdownVariant::Compact,
                                )),
                        )
                    })
                    .when_some(error_text, |body, err| {
                        body.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .cursor_text()
                                .child(
                                    Label::new(err.to_string())
                                        .id(("ag-step-err", step_hash))
                                        .selectable(true)
                                        .w_full()
                                        .min_w_0()
                                        .text_size(px(theme::TEXT_XS))
                                        .line_height(px(17.))
                                        .text_color(theme::rose_300()),
                                ),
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
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                GlobalState::suppress_text_selection(cx);
                            })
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
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                GlobalState::suppress_text_selection(cx);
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

fn is_semantic_ui_step(step: &AgentStepRecord) -> bool {
    matches!(
        step.action,
        Some(
            DesktopAction::InspectUi { .. }
                | DesktopAction::ClickElement { .. }
                | DesktopAction::TypeElement { .. }
        )
    )
}

fn filter_visible_playbooks<'a>(
    playbooks: &'a [Playbook],
    scope: PlaybookScopeFilter,
    active_host_id: Option<&str>,
) -> Vec<&'a Playbook> {
    playbooks
        .iter()
        .filter(|pb| match scope {
            PlaybookScopeFilter::All => true,
            PlaybookScopeFilter::ThisHost => match (active_host_id, pb.host_id.as_deref()) {
                (Some(hid), Some(pb_hid)) => pb_hid == hid,
                (_, None) => true,
                (None, Some(_)) => false,
            },
        })
        .collect()
}

fn render_playbooks_section(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    runs_empty: bool,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active_host_id = active_info.map(|i| i.host_id.as_str());
    let saved_active_host_id = wb.active_saved_host_id();
    let visible = filter_visible_playbooks(&wb.playbooks, wb.playbooks_scope, active_host_id);
    let visible_count = visible.len();

    let is_recording = wb.is_recording_active_session();
    let is_reviewing_rec = wb
        .playbook_recording
        .as_ref()
        .is_some_and(|r| r.mode == RecorderUiMode::Review);
    let rec_step_count = wb
        .playbook_recording
        .as_ref()
        .map(|r| r.recorder.steps.len())
        .unwrap_or(0);
    let has_session = active_info.is_some();
    let force_open = wb.playbook_editor_open
        || wb.playbook_runner.is_some()
        || is_reviewing_rec
        || (has_session
            && (wb.fleet_drawer.is_some()
                || wb
                    .fleet_runs
                    .iter()
                    .any(|f| f.status == FleetDispatchStatus::Running)));
    let collapsed = if force_open {
        false
    } else {
        wb.playbooks_collapsed.unwrap_or(!runs_empty)
    };
    let next_collapsed = !collapsed;

    let scope_pill = |id: &'static str,
                      label: &'static str,
                      target: PlaybookScopeFilter,
                      current: PlaybookScopeFilter,
                      cx: &mut Context<VersyxDeskWorkbench>| {
        let active = current == target;
        div()
            .id(id)
            .px(px(6.))
            .py(px(1.5))
            .rounded(px(theme::RADIUS_XS))
            .bg(if active {
                theme::bg_selected()
            } else {
                rgba(0x00000000).into()
            })
            .text_size(px(10.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(if active {
                theme::text_white()
            } else {
                theme::text_dim()
            })
            .cursor_pointer()
            .hover(|s| {
                if active {
                    s
                } else {
                    s.bg(theme::bg_hover()).text_color(theme::text_primary())
                }
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.playbooks_scope = target;
                if let Some(runner) = this.playbook_runner.as_ref() {
                    let cur_host_id = this.active_session.as_ref().map(|s| s.host.id.as_str());
                    let runner_visible = this
                        .playbooks
                        .iter()
                        .find(|p| p.id == runner.playbook_id)
                        .is_some_and(|pb| match target {
                            PlaybookScopeFilter::All => true,
                            PlaybookScopeFilter::ThisHost => {
                                match (pb.host_id.as_deref(), cur_host_id) {
                                    (None, _) => true,
                                    (Some(hid), Some(cur)) => hid == cur,
                                    (Some(_), None) => false,
                                }
                            }
                        });
                    if !runner_visible {
                        this.playbook_runner = None;
                    }
                }
                cx.notify();
            }))
            .child(label)
    };

    div()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .flex()
        .flex_col()
        .overflow_hidden()
        // Header bar
        .child(
            div()
                .id("pb-section-hdr")
                .w_full()
                .px(px(10.))
                .py(px(7.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .when(!force_open, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(theme::bg_white_03()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.playbooks_collapsed = Some(next_collapsed);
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
                        .child(
                            Icon::new(if collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            })
                            .size(px(12.))
                            .text_color(theme::text_dim())
                            .flex_none(),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_secondary())
                                .child("PLAYBOOKS"),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(0.5))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_pill())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.))
                                .text_color(theme::text_muted())
                                .child(format!("{visible_count}")),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(scope_pill(
                            "pb-scope-host",
                            "Host",
                            PlaybookScopeFilter::ThisHost,
                            wb.playbooks_scope,
                            cx,
                        ))
                        .child(scope_pill(
                            "pb-scope-all",
                            "All",
                            PlaybookScopeFilter::All,
                            wb.playbooks_scope,
                            cx,
                        ))
                        .when(has_session, |row| {
                            row.child(
                                div()
                                    .id("pb-rec-btn")
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if is_recording {
                                        theme::rose_bg()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .border_1()
                                    .border_color(if is_recording {
                                        theme::rose_border()
                                    } else {
                                        theme::border_subtle()
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if is_recording {
                                        theme::rose_200()
                                    } else {
                                        theme::text_primary()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| {
                                        if is_recording {
                                            s.bg(rgba(0xef444444)).text_color(theme::text_white())
                                        } else {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_white())
                                        }
                                    })
                                    .tooltip(|window, cx| {
                                        Tooltip::new(
                                            "Record manual clicks, typing & hotkeys into a reusable Playbook",
                                        )
                                        .build(window, cx)
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        if this.is_recording_active_session() {
                                            this.stop_playbook_recording_for_review(window, cx);
                                        } else {
                                            this.start_playbook_recording(window, cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .size(px(5.5))
                                            .rounded_full()
                                            .bg(theme::rose_400()),
                                    )
                                    .child(if is_recording {
                                        format!("Stop ({rec_step_count})")
                                    } else {
                                        "Rec".to_string()
                                    }),
                            )
                        })
                        .child(
                            div()
                                .id("pb-fleet-hdr")
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_XS))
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
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                })
                                .tooltip(|window, cx| {
                                    Tooltip::new("Run a Playbook concurrently across multiple Windows PCs")
                                        .build(window, cx)
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    if this.fleet_drawer.is_some() {
                                        this.close_fleet_dispatch(cx);
                                    } else {
                                        this.open_fleet_dispatch(None, window, cx);
                                    }
                                }))
                                .child("Fleet"),
                        )
                        .child(
                            div()
                                .id("pb-new-btn")
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_pill())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_new_playbook_editor(None, None, window, cx);
                                }))
                                .child(Icon::new(IconName::Plus).size(px(10.)))
                                .child("New"),
                        ),
                ),
        )
        .when(!collapsed, |panel| {
            panel.child(
                div()
                    .w_full()
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    // Contextual empty-state hint when no runs have been started yet
                    .when(runs_empty && !wb.playbook_editor_open, |col| {
                        col.child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_muted())
                                .child(if has_session {
                                    "Launch a playbook below, save your own workflows, or describe a task in the composer."
                                } else if wb.is_sandbox_enabled() {
                                    "Connect to Sandbox or a Windows target to run playbooks."
                                } else {
                                    "Connect to a Windows target to run playbooks."
                                }),
                        )
                    })
                    // Inline Review & Parameterize Recording Panel
                    .when_some(
                        wb.playbook_recording
                            .as_ref()
                            .filter(|r| r.mode == RecorderUiMode::Review),
                        |col, rec| {
                            col.child(render_playbook_recording_review_card(wb, rec, cx))
                        },
                    )
                    // Inline Multi-Host Fleet Playbook Dispatch & Progress Panel (only mount in sidebar
                    // when a session is active; on Mission Control `launcher.rs` owns the single
                    // mounted instance so `Entity<InputState>` fields are never rendered twice!)
                    .when(
                        has_session && (wb.fleet_drawer.is_some() || !wb.fleet_runs.is_empty()),
                        |col| col.child(render_fleet_dispatch_panel(wb, "sb", cx)),
                    )
                    // Inline Playbook Editor
                    .when(wb.playbook_editor_open, |col| {
                        col.child(render_playbook_editor_card(
                            wb,
                            saved_active_host_id.clone(),
                            window,
                            cx,
                        ))
                    })
                    // Playbook rows
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .children(visible.into_iter().map(|pb| {
                                render_playbook_row(wb, pb, has_session, cx)
                            })),
                    ),
            )
        })
}

fn render_playbook_recording_review_card(
    wb: &VersyxDeskWorkbench,
    rec: &PlaybookRecordingState,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let step_count = rec.recorder.steps.len();
    let has_saved_host = wb.hosts.iter().any(|h| h.id == rec.host_id);
    let is_host_scoped = rec.host_scoped && has_saved_host;
    let pause_before_submit = rec.pause_before_submit;
    let pending_snaps = rec.pending_uia_snaps;
    let err_msg = rec.error.clone();
    let template_collisions = rec.recorder.literal_template_collisions();
    let step_word = if step_count == 1 { "STEP" } else { "STEPS" };

    div()
        .w_full()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(theme::rose_border())
        .p(px(10.))
        .flex()
        .flex_col()
        .gap(px(8.))
        // Header
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .flex_none()
                                .size(px(6.))
                                .rounded_full()
                                .bg(theme::rose_400()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_white())
                                .child(format!("REVIEW RECORDING · {step_count} {step_word}")),
                        ),
                )
                .child(
                    div()
                        .id("pb-rec-rev-close")
                        .flex_none()
                        .size(px(20.))
                        .rounded(px(theme::RADIUS_XS))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme::text_muted())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_playbook_recording(cx);
                        }))
                        .child(Icon::new(IconName::Close).size(px(11.))),
                ),
        )
        // Name & Description inputs
        .child(theme::styled_input(&rec.inputs.name))
        .child(theme::styled_input(&rec.inputs.description))
        // Scope & Pause before Enter toggles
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
                        .gap(px(3.))
                        .child(
                            div()
                                .id("pb-rec-scope-global")
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if !is_host_scoped {
                                    theme::bg_selected()
                                } else {
                                    theme::bg_input()
                                })
                                .text_size(px(10.))
                                .text_color(if !is_host_scoped {
                                    theme::text_white()
                                } else {
                                    theme::text_muted()
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(ref mut r) = this.playbook_recording {
                                        r.host_scoped = false;
                                        cx.notify();
                                    }
                                }))
                                .child("Global"),
                        )
                        .child(
                            div()
                                .id("pb-rec-scope-host")
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if is_host_scoped {
                                    theme::bg_selected()
                                } else {
                                    theme::bg_input()
                                })
                                .text_size(px(10.))
                                .text_color(if !has_saved_host {
                                    theme::text_dim()
                                } else if is_host_scoped {
                                    theme::text_white()
                                } else {
                                    theme::text_muted()
                                })
                                .when(has_saved_host, |el| {
                                    el.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(ref mut r) = this.playbook_recording {
                                            r.host_scoped = true;
                                            cx.notify();
                                        }
                                    }))
                                })
                                .child("This Host"),
                        ),
                )
                .child(
                    div()
                        .id("pb-rec-pause-submit")
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(if pause_before_submit {
                            theme::amber_bg()
                        } else {
                            theme::bg_input()
                        })
                        .text_size(px(10.))
                        .text_color(if pause_before_submit {
                            theme::amber_200()
                        } else {
                            theme::text_muted()
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(ref mut r) = this.playbook_recording {
                                r.pause_before_submit = !r.pause_before_submit;
                                cx.notify();
                            }
                        }))
                        .child(if pause_before_submit {
                            "Pause before Enter: On"
                        } else {
                            "Pause before Enter: Off"
                        }),
                ),
        )
        // Recorded step cards
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.))
                .children(rec.recorder.steps.iter().enumerate().map(|(ix, step)| {
                    let step_id = step.id;
                    let param_inputs = rec.inputs.step_param_inputs.get(&step_id).cloned();
                    let live_param_name = param_inputs
                        .as_ref()
                        .map(|(n, _)| n.read(cx).value().to_string());
                    let summary = step.summary_label_with_param_override(live_param_name.as_deref());
                    let has_snap = matches!(step.kind, RecordedStepKind::Click { .. })
                        && step
                            .snap
                            .as_ref()
                            .is_some_and(|s| s.has_semantic_identity());
                    let use_sem = step.use_semantic;
                    let is_type = matches!(step.kind, RecordedStepKind::TypeText { .. });
                    let is_redacted_pwd = matches!(
                        step.kind,
                        RecordedStepKind::TypeText {
                            redacted_literal: true,
                            ..
                        }
                    );
                    let param_cfg = step.param.clone();
                    let param_on = param_cfg.as_ref().is_some_and(|p| p.enabled);
                    let param_secret = param_cfg.as_ref().is_some_and(|p| p.secret);
                    let param_req = param_cfg.as_ref().is_some_and(|p| p.required);
                    let can_up = ix > 0;
                    let can_down = ix + 1 < step_count;

                    div()
                        .w_full()
                        .rounded(px(theme::RADIUS_XS))
                        .bg(theme::bg_card())
                        .border_1()
                        .border_color(if is_redacted_pwd {
                            theme::amber_border()
                        } else {
                            theme::border_subtle()
                        })
                        .p(px(6.))
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .child(
                                            div()
                                                .flex_none()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(10.))
                                                .text_color(theme::text_dim())
                                                .child(format!("{}.", ix + 1)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_primary())
                                                .child(summary),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        // Semantic UIA vs Coords toggle
                                        .when(has_snap, |r| {
                                            r.child(
                                                div()
                                                    .id(("pb-rec-sem", step_id as usize))
                                                    .px(px(4.5))
                                                    .py(px(1.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(if use_sem {
                                                        theme::sky_bg()
                                                    } else {
                                                        theme::bg_input()
                                                    })
                                                    .border_1()
                                                    .border_color(if use_sem {
                                                        theme::sky_border()
                                                    } else {
                                                        theme::border_subtle()
                                                    })
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(9.5))
                                                    .text_color(if use_sem {
                                                        theme::sky_200()
                                                    } else {
                                                        theme::text_muted()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_recorded_step_semantic(
                                                            step_id, cx,
                                                        );
                                                    }))
                                                    .child(if use_sem { "UIA" } else { "XY" }),
                                            )
                                        })
                                        // {{param}} toggle for TypeText steps
                                        .when(is_type, |r| {
                                            r.child(
                                                div()
                                                    .id(("pb-rec-param", step_id as usize))
                                                    .px(px(4.5))
                                                    .py(px(1.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(if param_on {
                                                        theme::amber_bg()
                                                    } else {
                                                        theme::bg_input()
                                                    })
                                                    .border_1()
                                                    .border_color(if param_on {
                                                        theme::amber_border()
                                                    } else {
                                                        theme::border_subtle()
                                                    })
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(9.5))
                                                    .text_color(if param_on {
                                                        theme::amber_200()
                                                    } else {
                                                        theme::text_muted()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.toggle_recorded_step_param(
                                                                step_id, window, cx,
                                                            );
                                                        },
                                                    ))
                                                    .child("{{p}}"),
                                            )
                                        })
                                        // Reorder up/down + delete
                                        .child(
                                            div()
                                                .id(("pb-rec-up", step_id as usize))
                                                .px(px(3.))
                                                .py(px(1.))
                                                .rounded(px(theme::RADIUS_XS))
                                                .text_size(px(10.))
                                                .text_color(if can_up {
                                                    theme::text_muted()
                                                } else {
                                                    theme::text_dim()
                                                })
                                                .when(can_up, |el| {
                                                    el.cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::bg_hover())
                                                                .text_color(theme::text_white())
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.move_recorded_step_up(ix, cx);
                                                            },
                                                        ))
                                                })
                                                .child("↑"),
                                        )
                                        .child(
                                            div()
                                                .id(("pb-rec-dn", step_id as usize))
                                                .px(px(3.))
                                                .py(px(1.))
                                                .rounded(px(theme::RADIUS_XS))
                                                .text_size(px(10.))
                                                .text_color(if can_down {
                                                    theme::text_muted()
                                                } else {
                                                    theme::text_dim()
                                                })
                                                .when(can_down, |el| {
                                                    el.cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::bg_hover())
                                                                .text_color(theme::text_white())
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.move_recorded_step_down(
                                                                    ix, cx,
                                                                );
                                                            },
                                                        ))
                                                })
                                                .child("↓"),
                                        )
                                        .child(
                                            div()
                                                .id(("pb-rec-del", step_id as usize))
                                                .size(px(16.))
                                                .rounded(px(theme::RADIUS_XS))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(theme::text_muted())
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::rose_bg())
                                                        .text_color(theme::rose_300())
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.delete_recorded_step(ix, cx);
                                                }))
                                                .child(Icon::new(IconName::Close).size(px(9.5))),
                                        ),
                                ),
                        )
                        // Parameter config sub-panel when {{p}} enabled
                        .when(param_on, |card| {
                            card.child(
                                div()
                                    .w_full()
                                    .pt(px(4.))
                                    .border_t_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .when(is_redacted_pwd, |pcol| {
                                        pcol.child(
                                            div()
                                                .w_full()
                                                .text_size(px(10.))
                                                .text_color(theme::amber_300())
                                                .child(
                                                    "Password field detected — literal input wiped & locked as secret parameter.",
                                                ),
                                        )
                                    })
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .when_some(
                                                param_inputs.as_ref().map(|(n, _)| n.clone()),
                                                |row, name_in| {
                                                    row.child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .child(theme::styled_compact_input(
                                                                &name_in,
                                                            )),
                                                    )
                                                },
                                            )
                                            .child(
                                                div()
                                                    .id(("pb-rec-preq", step_id as usize))
                                                    .flex_none()
                                                    .px(px(5.))
                                                    .py(px(2.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(if param_req {
                                                        theme::bg_selected()
                                                    } else {
                                                        theme::bg_input()
                                                    })
                                                    .text_size(px(10.))
                                                    .text_color(if param_req {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.toggle_recorded_step_param_required(
                                                                step_id, cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(if param_req { "Req" } else { "Opt" }),
                                            )
                                            .child(
                                                div()
                                                    .id(("pb-rec-psec", step_id as usize))
                                                    .flex_none()
                                                    .px(px(5.))
                                                    .py(px(2.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(if param_secret {
                                                        theme::amber_bg()
                                                    } else {
                                                        theme::bg_input()
                                                    })
                                                    .text_size(px(10.))
                                                    .text_color(if param_secret {
                                                        theme::amber_200()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.toggle_recorded_step_param_secret(
                                                                step_id, window, cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(if param_secret {
                                                        "Secret"
                                                    } else {
                                                        "Plain"
                                                    }),
                                            ),
                                    )
                                    .when(!param_secret, |pcol| {
                                        pcol.when_some(
                                            param_inputs.as_ref().map(|(_, d)| d.clone()),
                                            |c, def_in| {
                                                c.child(theme::styled_compact_input(&def_in))
                                            },
                                        )
                                    }),
                            )
                        })
                })),
        )
        .when(!template_collisions.is_empty(), |col| {
            let names = template_collisions
                .iter()
                .map(|n| format!("{{{{{n}}}}}"))
                .collect::<Vec<_>>()
                .join(", ");
            col.child(
                div()
                    .w_full()
                    .px(px(6.))
                    .py(px(4.))
                    .rounded(px(theme::RADIUS_XS))
                    .bg(theme::amber_bg())
                    .border_1()
                    .border_color(theme::amber_border())
                    .text_size(px(10.))
                    .text_color(theme::amber_200())
                    .child(format!(
                        "Note: literal text or a UIA label also contains {names}, which will interpolate at run time."
                    )),
            )
        })
        .when_some(err_msg, |col, msg| {
            col.child(
                div()
                    .w_full()
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(theme::rose_300())
                    .child(msg),
            )
        })
        // Footer buttons
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(10.))
                        .text_color(theme::text_dim())
                        .child(if pending_snaps > 0 {
                            "Resolving UI snaps…".to_string()
                        } else if wb.playbook_sequence_running {
                            "Sequence running…".to_string()
                        } else {
                            "Click+Type on inputs auto-merges".to_string()
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("pb-rec-discard")
                                .flex_none()
                                .px(px(9.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_pill())
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_playbook_recording(cx);
                                }))
                                .child("Discard"),
                        )
                        .child(
                            div()
                                .id("pb-rec-save")
                                .flex_none()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if pending_snaps > 0 {
                                    theme::bg_pill()
                                } else {
                                    theme::btn_primary_bg()
                                })
                                .border_1()
                                .border_color(if pending_snaps > 0 {
                                    theme::border_subtle()
                                } else {
                                    theme::btn_primary_border()
                                })
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if pending_snaps > 0 {
                                    theme::text_dim()
                                } else {
                                    theme::text_white()
                                })
                                .when(pending_snaps == 0, |btn| {
                                    btn.cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::btn_primary_hover())
                                                .border_color(theme::btn_primary_border_hover())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.save_recorded_playbook(cx);
                                        }))
                                })
                                .child(if pending_snaps > 0 {
                                    "Verifying UI…"
                                } else {
                                    "Save Playbook"
                                }),
                        ),
                ),
        )
}

fn render_playbook_editor_card(
    wb: &VersyxDeskWorkbench,
    saved_active_host_id: Option<String>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let is_editing = wb.playbook_editor_id.is_some();
    let is_seq = wb.playbook_editor_kind == PlaybookEditorKind::ActionSequence;
    let is_global = wb.playbook_editor_host_id.is_none();
    let is_active_host = saved_active_host_id
        .as_deref()
        .is_some_and(|hid| wb.playbook_editor_host_id.as_deref() == Some(hid));
    let other_host_label: Option<String> = wb
        .playbook_editor_host_id
        .as_deref()
        .filter(|hid| saved_active_host_id.as_deref() != Some(*hid))
        .map(|hid| {
            wb.hosts
                .iter()
                .find(|h| h.id == hid)
                .map(|h| h.name.clone())
                .unwrap_or_else(|| hid.to_string())
        });
    let has_saved_active_host = saved_active_host_id.is_some();
    let pause_before_submit = wb.playbook_editor_pause_before_submit;

    div()
        .w_full()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(theme::border_strong())
        .p(px(10.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::text_white())
                        .child(if is_editing {
                            "EDIT PLAYBOOK"
                        } else {
                            "NEW PLAYBOOK"
                        }),
                )
                .child(
                    div()
                        .id("pb-ed-close")
                        .size(px(20.))
                        .rounded(px(theme::RADIUS_XS))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme::text_muted())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_playbook_editor(cx);
                        }))
                        .child(Icon::new(IconName::Close).size(px(11.))),
                ),
        )
        // Kind + Scope toggles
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
                        .gap(px(3.))
                        .child(
                            div()
                                .id("pb-ed-kind-prompt")
                                .px(px(7.))
                                .py(px(2.5))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if !is_seq {
                                    theme::bg_selected()
                                } else {
                                    theme::bg_input()
                                })
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if !is_seq {
                                    theme::text_white()
                                } else {
                                    theme::text_muted()
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_playbook_editor_kind(
                                        PlaybookEditorKind::Prompt,
                                        window,
                                        cx,
                                    );
                                }))
                                .child("AI Prompt"),
                        )
                        .child(
                            div()
                                .id("pb-ed-kind-seq")
                                .px(px(7.))
                                .py(px(2.5))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if is_seq {
                                    theme::bg_selected()
                                } else {
                                    theme::bg_input()
                                })
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if is_seq {
                                    theme::text_white()
                                } else {
                                    theme::text_muted()
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_playbook_editor_kind(
                                        PlaybookEditorKind::ActionSequence,
                                        window,
                                        cx,
                                    );
                                }))
                                .child("Action Sequence"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(3.))
                        .child(
                            div()
                                .id("pb-ed-scope-global")
                                .px(px(6.))
                                .py(px(2.5))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if is_global {
                                    theme::bg_selected()
                                } else {
                                    theme::bg_input()
                                })
                                .text_size(px(10.))
                                .text_color(if is_global {
                                    theme::text_white()
                                } else {
                                    theme::text_muted()
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.playbook_editor_host_id = None;
                                    cx.notify();
                                }))
                                .child("Global"),
                        )
                        .child({
                            let target_hid = saved_active_host_id.clone();
                            div()
                                .id("pb-ed-scope-host")
                                .px(px(6.))
                                .py(px(2.5))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if is_active_host {
                                    theme::bg_selected()
                                } else {
                                    theme::bg_input()
                                })
                                .text_size(px(10.))
                                .text_color(if !has_saved_active_host {
                                    theme::text_dim()
                                } else if is_active_host {
                                    theme::text_white()
                                } else {
                                    theme::text_muted()
                                })
                                .when(has_saved_active_host, |el| {
                                    el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                        this.playbook_editor_host_id = target_hid.clone();
                                        cx.notify();
                                    }))
                                })
                                .child("This Host")
                        })
                        .when_some(other_host_label, |row, lbl| {
                            row.child(
                                div()
                                    .max_w(px(130.))
                                    .truncate()
                                    .px(px(6.))
                                    .py(px(2.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_selected())
                                    .text_size(px(10.))
                                    .text_color(theme::text_white())
                                    .child(format!("Host: {lbl}")),
                            )
                        }),
                ),
        )
        .child(theme::styled_input(&wb.playbook_editor_inputs.name))
        .child(theme::styled_input(&wb.playbook_editor_inputs.description))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.))
                        .text_color(theme::text_dim())
                        .child(if is_seq {
                            "STEPS JSON ARRAY (supports {{param}})"
                        } else {
                            "PROMPT TEMPLATE (use {{param}} for variables)"
                        }),
                )
                .when(is_seq, |row| {
                    row.child(
                        div()
                            .id("pb-ed-pause-submit")
                            .px(px(6.))
                            .py(px(1.5))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(if pause_before_submit {
                                theme::amber_bg()
                            } else {
                                theme::bg_input()
                            })
                            .text_size(px(10.))
                            .text_color(if pause_before_submit {
                                theme::amber_200()
                            } else {
                                theme::text_muted()
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.playbook_editor_pause_before_submit =
                                    !this.playbook_editor_pause_before_submit;
                                cx.notify();
                            }))
                            .child(if pause_before_submit {
                                "Pause before Enter: On"
                            } else {
                                "Pause before Enter: Off"
                            }),
                    )
                }),
        )
        .child(theme::styled_textarea(
            &wb.playbook_editor_inputs.body,
            92.,
            window,
            cx,
        ))
        // Auto-detected {{param}} rows
        .when(!wb.playbook_editor_params.is_empty(), |col| {
            col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(10.))
                            .text_color(theme::text_dim())
                            .child("DETECTED PARAMETERS"),
                    )
                    .children(wb.playbook_editor_params.iter().enumerate().map(|(ix, p)| {
                        let req = p.required;
                        let sec = p.secret;
                        div()
                            .w_full()
                            .rounded(px(theme::RADIUS_XS))
                            .bg(theme::bg_card())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .p(px(6.))
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_primary())
                                            .child(format!("{{{{{}}}}}", p.name)),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .id(("pb-p-req", ix))
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(if req {
                                                        theme::bg_selected()
                                                    } else {
                                                        theme::bg_input()
                                                    })
                                                    .text_size(px(10.))
                                                    .text_color(if req {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(d) =
                                                            this.playbook_editor_params.get_mut(ix)
                                                        {
                                                            d.required = !d.required;
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(if req { "Required" } else { "Optional" }),
                                            )
                                            .child(
                                                div()
                                                    .id(("pb-p-sec", ix))
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(if sec {
                                                        theme::amber_bg()
                                                    } else {
                                                        theme::bg_input()
                                                    })
                                                    .text_size(px(10.))
                                                    .text_color(if sec {
                                                        theme::amber_200()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        if let Some(d) =
                                                            this.playbook_editor_params.get_mut(ix)
                                                        {
                                                            d.secret = !d.secret;
                                                            if d.secret {
                                                                d.default_input.update(
                                                                    cx,
                                                                    |s, cx| {
                                                                        s.set_value(
                                                                            String::new(),
                                                                            window,
                                                                            cx,
                                                                        )
                                                                    },
                                                                );
                                                            }
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(if sec { "Secret" } else { "Plain" }),
                                            ),
                                    ),
                            )
                            .when(!sec, |pcard| {
                                pcard.child(theme::styled_compact_input(&p.default_input))
                            })
                    })),
            )
        })
        // Footer buttons
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .child(
                    div()
                        .id("pb-ed-cancel")
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_pill())
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_secondary())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_pill_hover()).text_color(theme::text_white()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_playbook_editor(cx);
                        }))
                        .child("Cancel"),
                )
                .child(
                    div()
                        .id("pb-ed-save")
                        .px(px(12.))
                        .py(px(4.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::btn_primary_bg())
                        .border_1()
                        .border_color(theme::btn_primary_border())
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_white())
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme::btn_primary_hover())
                                .border_color(theme::btn_primary_border_hover())
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_playbook_editor(window, cx);
                        }))
                        .child(if is_editing {
                            "Save Changes"
                        } else {
                            "Save Playbook"
                        }),
                ),
        )
}

fn render_playbook_row(
    wb: &VersyxDeskWorkbench,
    pb: &Playbook,
    has_session: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let pb_key = stable_hash_id(&pb.id);
    let pb_for_run = pb.clone();
    let pb_id_fleet = pb.id.clone();
    let pb_for_dup = pb.clone();
    let pb_for_edit = pb.clone();
    let pb_id_del = pb.id.clone();

    let (kind_label, kind_is_seq) = match &pb.kind {
        PlaybookKind::Prompt { .. } => ("PROMPT".to_string(), false),
        PlaybookKind::ActionSequence { steps, .. } => (format!("SEQ · {}", steps.len()), true),
    };
    let scope_label = if pb.builtin {
        "STARTER"
    } else if pb.host_id.is_some() {
        "HOST"
    } else {
        "GLOBAL"
    };
    let subtitle = pb.description.clone().unwrap_or_else(|| match &pb.kind {
        PlaybookKind::Prompt { prompt, .. } => prompt.clone(),
        PlaybookKind::ActionSequence { steps, .. } => {
            format!("{} deterministic desktop action step(s)", steps.len())
        }
    });
    let confirm_delete = wb
        .pending_delete_playbook
        .as_ref()
        .is_some_and(|(id, _)| id == &pb.id);
    let runner_active = wb
        .playbook_runner
        .as_ref()
        .filter(|r| r.playbook_id == pb.id);

    let has_params = !pb.params.is_empty();
    let run_label = if kind_is_seq && wb.playbook_sequence_running {
        "Running…"
    } else if has_params {
        "Fill & Run"
    } else {
        "Run"
    };

    div()
        .w_full()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_input())
        .border_1()
        .border_color(if runner_active.is_some() {
            theme::border_strong()
        } else {
            theme::border_subtle()
        })
        .p(px(8.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .child(pb.name.clone()),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .px(px(4.))
                                        .py(px(0.5))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(if kind_is_seq {
                                            theme::amber_bg()
                                        } else {
                                            theme::bg_pill()
                                        })
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(9.5))
                                        .text_color(if kind_is_seq {
                                            theme::amber_200()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child(kind_label),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(9.5))
                                        .text_color(theme::text_dim())
                                        .child(scope_label),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_dim())
                                .child(subtitle),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .child(
                            div()
                                .id(("pb-run", pb_key))
                                .px(px(7.))
                                .py(px(3.))
                                .rounded(px(theme::RADIUS_XS))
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
                                .text_size(px(10.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if has_session {
                                    theme::text_white()
                                } else {
                                    theme::text_muted()
                                })
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::btn_primary_hover())
                                        .text_color(theme::text_white())
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.trigger_playbook(&pb_for_run, window, cx);
                                }))
                                .child(run_label),
                        )
                        .child(
                            div()
                                .id(("pb-fleet", pb_key))
                                .px(px(6.))
                                .py(px(3.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_pill())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .text_size(px(10.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                })
                                .tooltip(|window, cx| {
                                    Tooltip::new("Run this playbook across multiple Windows PCs")
                                        .build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_fleet_dispatch(Some(pb_id_fleet.clone()), window, cx);
                                }))
                                .child("Fleet"),
                        )
                        .child(
                            div()
                                .id(("pb-dup", pb_key))
                                .size(px(22.))
                                .rounded(px(theme::RADIUS_XS))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_dim())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                })
                                .tooltip(|window, cx| {
                                    Tooltip::new("Duplicate & customize playbook").build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_edit_playbook_editor(&pb_for_dup, true, window, cx);
                                }))
                                .child(Icon::new(IconName::Copy).size(px(11.))),
                        )
                        .when(!pb.builtin, |actions| {
                            actions
                                .child(
                                    div()
                                        .id(("pb-edit", pb_key))
                                        .size(px(22.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(theme::text_dim())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_white())
                                        })
                                        .tooltip(|window, cx| {
                                            Tooltip::new("Edit playbook").build(window, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_edit_playbook_editor(
                                                &pb_for_edit,
                                                false,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(Icon::new(IconName::Settings2).size(px(11.))),
                                )
                                .child(
                                    div()
                                        .id(("pb-del", pb_key))
                                        .px(px(if confirm_delete { 5. } else { 4. }))
                                        .h(px(22.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(if confirm_delete {
                                            theme::rose_bg()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(10.))
                                        .text_color(if confirm_delete {
                                            theme::rose_200()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::rose_bg()).text_color(theme::rose_200())
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.request_or_confirm_delete_playbook(
                                                pb_id_del.clone(),
                                                cx,
                                            );
                                        }))
                                        .child(if confirm_delete {
                                            "Delete?".into_any_element()
                                        } else {
                                            Icon::new(IconName::Close)
                                                .size(px(10.5))
                                                .into_any_element()
                                        }),
                                )
                        }),
                ),
        )
        // Parameter pill summary
        .when(has_params && runner_active.is_none(), |card| {
            card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .children(pb.params.iter().map(|p| {
                        let suffix = if p.secret {
                            " •"
                        } else if p.required {
                            "*"
                        } else {
                            ""
                        };
                        div()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(theme::bg_elevated())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .font_family(theme::MONO_FONT)
                            .text_size(px(10.))
                            .text_color(theme::text_muted())
                            .child(format!("{{{{{}}}}}{suffix}", p.name))
                    })),
            )
        })
        // Inline Parameter Runner Form
        .when_some(runner_active, |card, runner| {
            card.child(
                div()
                    .w_full()
                    .mt(px(2.))
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(runner.fields.iter().map(|(param, input_ent)| {
                        let lbl = param.label.as_deref().unwrap_or(&param.name);
                        let req_star = if param.required { " *" } else { "" };
                        let input_el = if param.secret {
                            theme::styled_secret_input(input_ent)
                        } else {
                            theme::styled_input(input_ent)
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.))
                                    .text_color(theme::text_secondary())
                                    .child(format!("{lbl}{req_star}")),
                            )
                            .child(input_el)
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id(("pb-run-cancel", pb_key))
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_pill())
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.playbook_runner = None;
                                        cx.notify();
                                    }))
                                    .child("Cancel"),
                            )
                            .child(
                                div()
                                    .id(("pb-run-submit", pb_key))
                                    .px(px(10.))
                                    .py(px(3.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::signal_live_bg())
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::signal_live_text())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0x22c55e33)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit_playbook_runner(cx);
                                    }))
                                    .child("▶ Run Playbook"),
                            ),
                    ),
            )
        })
}

/// Renders the Unified Cross-Session Pending Approvals Queue card covering both built-in Co-Pilot
/// (`AgentStep`) and external MCP (`McpCall`) approval gates across every open session.
pub fn render_unified_approvals_card(
    wb: &VersyxDeskWorkbench,
    id_prefix: &'static str,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let count = wb.all_pending_approvals.len();
    div()
        .w_full()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::amber_bg_dark())
        .border_1()
        .border_color(theme::amber_border())
        .p(px(10.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .size(px(6.5))
                                .rounded_full()
                                .bg(theme::amber_400()),
                        )
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::amber_200())
                                .child(format!("PENDING APPROVALS ({count})")),
                        ),
                )
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(9.5))
                        .text_color(theme::text_muted())
                        .child("ALL SESSIONS"),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(wb.all_pending_approvals.iter().map(|item| {
                    let key = stable_hash_id(&format!(
                        "{id_prefix}:{}:{}:{}",
                        item.session_id,
                        item.item_id,
                        match item.kind {
                            PendingApprovalKind::AgentStep => "ag",
                            PendingApprovalKind::McpCall => "mcp",
                        }
                    ));
                    let kind_badge = match item.kind {
                        PendingApprovalKind::AgentStep => "CO-PILOT",
                        PendingApprovalKind::McpCall => "MCP",
                    };
                    let host_name = item.host_name.clone();
                    let summary = sanitize_single_line_text(&item.action_summary, 200);
                    let item_agent_label = item
                        .agent_label
                        .as_deref()
                        .map(|s| sanitize_single_line_text(s, 32))
                        .filter(|s| !s.is_empty());
                    let item_agent_dot =
                        theme::agent_color_hsla(item.agent_color.as_deref(), 0xff);
                    let sid_jump = item.session_id.clone();
                    let run_id_jump = (item.kind == PendingApprovalKind::AgentStep)
                        .then(|| item.run_id.clone())
                        .flatten();
                    let item_approve = item.clone();
                    let item_deny = item.clone();
                    let is_active_sess =
                        wb.active_session_id.as_deref() == Some(item.session_id.as_str());
                    let can_focus_agent = is_active_sess
                        && run_id_jump.as_deref().is_some_and(|rid| {
                            wb.selected_agent_run_id.as_deref() != Some(rid)
                        });

                    div()
                        .w_full()
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_card())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .p(px(8.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .child(
                                            div()
                                                .flex_none()
                                                .px(px(4.5))
                                                .py(px(0.5))
                                                .rounded(px(theme::RADIUS_XS))
                                                .bg(theme::amber_bg())
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(9.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::amber_200())
                                                .child(kind_badge),
                                        )
                                        .when_some(item_agent_label, |row, lbl| {
                                            row.child(
                                                div()
                                                    .flex_none()
                                                    .max_w(px(120.))
                                                    .px(px(4.5))
                                                    .py(px(0.5))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::bg_elevated())
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .size(px(5.))
                                                            .rounded_full()
                                                            .bg(item_agent_dot),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(9.5))
                                                            .text_color(theme::text_primary())
                                                            .child(lbl),
                                                    ),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_white())
                                                .child(host_name),
                                        ),
                                )
                                .when(!is_active_sess || can_focus_agent, |row| {
                                    let btn_lbl = if is_active_sess { "Focus" } else { "Jump" };
                                    row.child(
                                        div()
                                            .id(("ua-jump", key))
                                            .flex_none()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(theme::bg_pill())
                                            .text_size(px(10.))
                                            .text_color(theme::text_secondary())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if !is_active_sess {
                                                    this.jump_to_session(
                                                        &sid_jump, true, window, cx,
                                                    );
                                                }
                                                if this.active_session_id.as_deref()
                                                    == Some(sid_jump.as_str())
                                                    && let Some(ref rid) = run_id_jump
                                                {
                                                    this.select_agent_run(Some(rid.clone()), cx);
                                                }
                                            }))
                                            .child(btn_lbl),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_secondary())
                                .child(summary),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id(("ua-ok", key))
                                        .flex_1()
                                        .py(px(4.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::signal_live_bg())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::signal_live_text())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgba(0x22c55e33)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.resolve_unified_approval(&item_approve, true, cx);
                                        }))
                                        .child("Approve"),
                                )
                                .child(
                                    div()
                                        .id(("ua-no", key))
                                        .flex_1()
                                        .py(px(4.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::rose_bg())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::rose_300())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(rgba(0xef444438))
                                                .text_color(theme::rose_200())
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.resolve_unified_approval(&item_deny, false, cx);
                                        }))
                                        .child("Deny"),
                                ),
                        )
                })),
        )
}

/// Renders the Multi-Host Fleet Playbook Dispatch configuration drawer (when open) AND
/// live/recent Fleet Dispatch progress cards (shared cleanly between Mission Control and Agent sidebar).
pub fn render_fleet_dispatch_panel(
    wb: &VersyxDeskWorkbench,
    id_prefix: &'static str,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let eligible_hosts = wb.fleet_eligible_hosts();
    let connected_host_ids: std::collections::HashSet<&str> = wb
        .sessions
        .iter()
        .filter(|s| s.connected)
        .map(|s| s.host_id.as_str())
        .collect();
    let recent_dispatches: Vec<&FleetDispatchRun> = wb.fleet_runs.iter().take(3).collect();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.))
        // Fleet Dispatch Config Card (when open)
        .when_some(wb.fleet_drawer.as_ref(), |col, drawer| {
            let selected_pb = wb.playbooks.iter().find(|p| p.id == drawer.playbook_id);
            let selected_count = drawer
                .selected_host_ids
                .iter()
                .filter(|hid| eligible_hosts.iter().any(|h| &h.id == *hid))
                .count();
            let cross_host_warn = selected_pb
                .and_then(|pb| pb.host_id.as_deref())
                .is_some_and(|scoped_hid| {
                    drawer
                        .selected_host_ids
                        .iter()
                        .any(|hid| hid.as_str() != scoped_hid)
                });
            let hdr_key = stable_hash_id(&format!("{id_prefix}:fleet-drawer"));

            col.child(
                div()
                    .w_full()
                    .rounded(px(theme::RADIUS_MD))
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(theme::border_strong())
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    // Header
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::text_white())
                                            .child("FLEET PLAYBOOK DISPATCH"),
                                    )
                                    .child(
                                        div()
                                            .px(px(5.))
                                            .py(px(0.5))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(theme::bg_pill())
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(9.5))
                                            .text_color(theme::text_muted())
                                            .child(format!("{selected_count}/{MAX_FLEET_TARGETS}")),
                                    ),
                            )
                            .child(
                                div()
                                    .id(("fl-close", hdr_key))
                                    .size(px(20.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(theme::text_dim())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_fleet_dispatch(cx);
                                    }))
                                    .child(Icon::new(IconName::Close).size(px(11.))),
                            ),
                    )
                    // Step 1: Playbook selector chips
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.))
                                    .text_color(theme::text_muted())
                                    .child("1. SELECT PLAYBOOK"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(wb.playbooks.iter().map(|pb| {
                                        let is_sel = pb.id == drawer.playbook_id;
                                        let pb_id = pb.id.clone();
                                        let chip_key = stable_hash_id(&format!(
                                            "{id_prefix}:fl-pb:{}",
                                            pb.id
                                        ));
                                        let is_seq =
                                            matches!(pb.kind, PlaybookKind::ActionSequence { .. });
                                        div()
                                            .id(("fl-pb", chip_key))
                                            .px(px(7.))
                                            .py(px(3.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if is_sel {
                                                theme::bg_selected()
                                            } else {
                                                theme::bg_input()
                                            })
                                            .border_1()
                                            .border_color(if is_sel {
                                                theme::border_strong()
                                            } else {
                                                theme::border_subtle()
                                            })
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(if is_sel {
                                                theme::text_white()
                                            } else {
                                                theme::text_secondary()
                                            })
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.select_fleet_playbook(
                                                    pb_id.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(pb.name.clone())
                                            .when(is_seq, |chip| {
                                                chip.child(
                                                    div()
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(9.))
                                                        .text_color(theme::amber_200())
                                                        .child("SEQ"),
                                                )
                                            })
                                    })),
                            ),
                    )
                    // Step 2: Target Windows PCs checklist
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(10.))
                                            .text_color(theme::text_muted())
                                            .child("2. TARGET HOSTS"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .id(("fl-all", hdr_key))
                                                    .text_size(px(10.))
                                                    .text_color(theme::text_secondary())
                                                    .cursor_pointer()
                                                    .hover(|s| s.text_color(theme::text_white()))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.select_all_fleet_hosts(cx);
                                                    }))
                                                    .child("Select All"),
                                            )
                                            .child(
                                                div()
                                                    .id(("fl-none", hdr_key))
                                                    .text_size(px(10.))
                                                    .text_color(theme::text_dim())
                                                    .cursor_pointer()
                                                    .hover(|s| s.text_color(theme::text_white()))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.clear_fleet_hosts(cx);
                                                    }))
                                                    .child("Clear"),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(5.))
                                    .children(eligible_hosts.iter().map(|host| {
                                        let checked = drawer.selected_host_ids.contains(&host.id);
                                        let is_conn = connected_host_ids.contains(host.id.as_str());
                                        let hid = host.id.clone();
                                        let hkey = stable_hash_id(&format!(
                                            "{id_prefix}:fl-host:{}",
                                            host.id
                                        ));
                                        div()
                                            .id(("fl-host", hkey))
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if checked {
                                                theme::bg_selected()
                                            } else {
                                                theme::bg_input()
                                            })
                                            .border_1()
                                            .border_color(if checked {
                                                theme::border_strong()
                                            } else {
                                                theme::border_subtle()
                                            })
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(if checked {
                                                theme::text_white()
                                            } else {
                                                theme::text_secondary()
                                            })
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_fleet_host(hid.clone(), cx);
                                            }))
                                            .child(
                                                div()
                                                    .size(px(5.5))
                                                    .rounded_full()
                                                    .bg(if is_conn {
                                                        theme::signal_live()
                                                    } else if checked {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_dim()
                                                    }),
                                            )
                                            .child(host.name.clone())
                                            .child(
                                                div()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(9.5))
                                                    .text_color(if checked {
                                                        theme::signal_live_text()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .child(if checked { "✓" } else { "+" }),
                                            )
                                    })),
                            ),
                    )
                    // Optional cross-host notice for host-scoped playbooks
                    .when(cross_host_warn, |card| {
                        card.child(
                            div()
                                .w_full()
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::amber_bg())
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::amber_200())
                                .child("Note: This playbook was originally scoped to a single host and will run across all selected targets."),
                        )
                    })
                    // Step 3: Shared parameters (if any)
                    .when(!drawer.fields.is_empty(), |card| {
                        card.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(10.))
                                        .text_color(theme::text_muted())
                                        .child("3. PARAMETERS"),
                                )
                                .children(drawer.fields.iter().map(|(param, input_ent)| {
                                    let lbl = param.label.as_deref().unwrap_or(&param.name);
                                    let req_star = if param.required { " *" } else { "" };
                                    let input_el = if param.secret {
                                        theme::styled_secret_input(input_ent)
                                    } else {
                                        theme::styled_input(input_ent)
                                    };
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.))
                                        .child(
                                            div()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(10.))
                                                .text_color(theme::text_secondary())
                                                .child(format!("{lbl}{req_star}")),
                                        )
                                        .child(input_el)
                                })),
                        )
                    })
                    // Inline validation error
                    .when_some(drawer.error.clone(), |card, err| {
                        card.child(
                            div()
                                .w_full()
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::rose_bg())
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::rose_200())
                                .child(err),
                        )
                    })
                    // Footer Actions
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id(("fl-cancel", hdr_key))
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_pill())
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_fleet_dispatch(cx);
                                    }))
                                    .child("Cancel"),
                            )
                            .child(
                                div()
                                    .id(("fl-submit", hdr_key))
                                    .px(px(12.))
                                    .py(px(4.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if selected_count > 0 {
                                        theme::signal_live_bg()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .border_1()
                                    .border_color(if selected_count > 0 {
                                        theme::signal_live_border()
                                    } else {
                                        theme::border_subtle()
                                    })
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if selected_count > 0 {
                                        theme::signal_live_text()
                                    } else {
                                        theme::text_dim()
                                    })
                                    .when(selected_count > 0, |btn| {
                                        btn.cursor_pointer().hover(|s| s.bg(rgba(0x22c55e33)))
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit_fleet_dispatch(cx);
                                    }))
                                    .child(format!(
                                        "Dispatch to {selected_count} Host{}",
                                        if selected_count == 1 { "" } else { "s" }
                                    )),
                            ),
                    ),
            )
        })
        // Live & Recent Fleet Dispatches
        .children(recent_dispatches.into_iter().map(|dispatch| {
            let dkey = stable_hash_id(&format!("{id_prefix}:fl-run:{}", dispatch.dispatch_id));
            let is_running = dispatch.status == FleetDispatchStatus::Running;
            let (st_label, st_bg, st_col) = match dispatch.status {
                FleetDispatchStatus::Running => {
                    ("RUNNING", theme::signal_live_bg(), theme::signal_live_text())
                }
                FleetDispatchStatus::Completed => {
                    ("DONE", theme::signal_live_bg(), theme::signal_live_text())
                }
                FleetDispatchStatus::PartialFailure => {
                    ("PARTIAL", theme::amber_bg(), theme::amber_200())
                }
                FleetDispatchStatus::Failed => ("FAILED", theme::rose_bg(), theme::rose_300()),
                FleetDispatchStatus::Cancelled => {
                    ("CANCELLED", theme::bg_white_06(), theme::text_muted())
                }
            };
            let did_cancel = dispatch.dispatch_id.clone();
            let did_dismiss = dispatch.dispatch_id.clone();

            div()
                .w_full()
                .rounded(px(theme::RADIUS_MD))
                .bg(theme::bg_card())
                .border_1()
                .border_color(if is_running {
                    theme::border_strong()
                } else {
                    theme::border_hairline()
                })
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(7.))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .flex_none()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(9.5))
                                        .text_color(theme::text_dim())
                                        .child("FLEET"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .child(dispatch.playbook_name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .when(is_running, |row| {
                                    row.child(
                                        div()
                                            .id(("fl-stop", dkey))
                                            .px(px(6.))
                                            .py(px(1.5))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(theme::rose_bg())
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(9.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::rose_200())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(rgba(0xef444438))
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.cancel_fleet_dispatch(did_cancel.clone(), cx);
                                            }))
                                            .child("Stop Fleet"),
                                    )
                                })
                                .child(
                                    div()
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(st_bg)
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(9.5))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(st_col)
                                        .child(st_label),
                                )
                                .when(!is_running, |row| {
                                    row.child(
                                        div()
                                            .id(("fl-dismiss", dkey))
                                            .size(px(18.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(theme::text_dim())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .tooltip(|window, cx| {
                                                Tooltip::new("Dismiss finished Fleet dispatch")
                                                    .build(window, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dismiss_fleet_dispatch(
                                                    did_dismiss.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child(Icon::new(IconName::Close).size(px(10.))),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(dispatch.targets.iter().map(|t| {
                            let tkey = stable_hash_id(&format!(
                                "{id_prefix}:fl-t:{}:{}",
                                dispatch.dispatch_id, t.host_id
                            ));
                            let (dot_col, state_txt) = match t.state {
                                FleetTargetState::Queued => (theme::text_dim(), "QUEUED"),
                                FleetTargetState::Connecting => (theme::amber_400(), "CONNECTING"),
                                FleetTargetState::Running => (theme::signal_live(), "RUNNING"),
                                FleetTargetState::AwaitingApproval => {
                                    (theme::amber_400(), "APPROVAL")
                                }
                                FleetTargetState::PausedBeforeSubmit => {
                                    (theme::amber_400(), "PAUSED")
                                }
                                FleetTargetState::Completed => (theme::signal_live(), "DONE"),
                                FleetTargetState::Failed => (theme::rose_400(), "FAILED"),
                                FleetTargetState::Cancelled => (theme::text_dim(), "CANCELLED"),
                            };
                            let jump_sid = t.session_id.clone().filter(|sid| {
                                wb.sessions.iter().any(|s| &s.id == sid)
                            });

                            div()
                                .w_full()
                                .min_w_0()
                                .px(px(7.))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_input())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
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
                                                .size(px(6.))
                                                .rounded_full()
                                                .bg(dot_col),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .max_w(px(140.))
                                                .truncate()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_primary())
                                                .child(t.host_name.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(10.))
                                                .text_color(theme::text_dim())
                                                .child(t.message.clone()),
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
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(9.5))
                                                .text_color(dot_col)
                                                .child(state_txt),
                                        )
                                        .when_some(jump_sid, |row, sid| {
                                            row.child(
                                                div()
                                                    .id(("fl-jump", tkey))
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::bg_pill())
                                                    .text_size(px(9.5))
                                                    .text_color(theme::text_secondary())
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(theme::bg_pill_hover())
                                                            .text_color(theme::text_white())
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.jump_to_session(
                                                                &sid, true, window, cx,
                                                            );
                                                        },
                                                    ))
                                                    .child("Jump"),
                                            )
                                        }),
                                )
                        })),
                )
        }))
}

/// Formats the concise live status badge for a running agent pill inside the Session Roster Bar.
pub fn format_roster_agent_status(
    run: &AgentRunState,
    lease: Option<&SessionLeaseSnapshot>,
) -> String {
    if run.status == AgentRunStatus::AwaitingApproval {
        return "APPROVAL".to_string();
    }
    if run.status == AgentRunStatus::Paused {
        return "PAUSED".to_string();
    }
    if let Some(l) = lease {
        if l.active
            .as_ref()
            .is_some_and(|a| a.holder_id == run.run_id)
        {
            return "LEASE".to_string();
        }
        if let Some(pos) = l.waiters.iter().position(|w| w.holder_id == run.run_id) {
            return format!("WAIT #{}", pos + 1);
        }
    }
    "THINKING".to_string()
}

/// Formats a compact sanitized scope tag for region- or window-scoped agent runs.
pub fn describe_run_scope_badge(run: &AgentRunState) -> Option<String> {
    if let Some(ref rn) = run.workspace_region_name {
        let clean = sanitize_single_line_text(rn, 32);
        if !clean.is_empty() {
            return Some(format!("Region: {clean}"));
        }
    }
    if let Some(reg) = run.workspace_region {
        return Some(format!("{}×{} @ {},{}", reg.width, reg.height, reg.x, reg.y));
    }
    if let Some(ref tw) = run.target_window {
        let win_lbl = tw
            .title
            .as_deref()
            .map(|s| sanitize_single_line_text(s, 32))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("HWND 0x{:X}", tw.hwnd));
        return Some(format!("Win: {win_lbl}"));
    }
    None
}

fn render_session_roster_bar(
    wb: &VersyxDeskWorkbench,
    session_live_runs: &[&AgentRunState],
    max_agents: usize,
    lease: Option<&SessionLeaseSnapshot>,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let live_count = session_live_runs.len();
    let at_cap = live_count >= max_agents;
    let composer_open = wb.co_agent_composer_open;
    let active_sid = wb.active_session_id.clone();

    let pills: Vec<_> = session_live_runs
        .iter()
        .map(|run| {
            let run_id = run.run_id.clone();
            let run_id_sel = run.run_id.clone();
            let run_id_stop = run.run_id.clone();
            let key = stable_hash_id(&run.run_id);
            let is_selected = wb.selected_agent_run_id.as_deref() == Some(run.run_id.as_str());
            let label = run
                .agent_label
                .as_deref()
                .map(|s| sanitize_single_line_text(s, 24))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Agent".to_string());
            let status = format_roster_agent_status(run, lease);
            let dot_col = theme::agent_color_hsla(run.agent_color.as_deref(), 0xff);
            let border_col = if is_selected {
                theme::agent_color_hsla(run.agent_color.as_deref(), 0xcc)
            } else if status == "APPROVAL" {
                theme::amber_border()
            } else if status == "LEASE" {
                theme::signal_live_border()
            } else {
                theme::border_subtle()
            };
            let status_col = if status == "APPROVAL" {
                theme::amber_300()
            } else if status == "LEASE" {
                theme::signal_live_text()
            } else {
                theme::text_dim()
            };

            div()
                .id(("roster-pill", key))
                .max_w(px(210.))
                .px(px(6.))
                .py(px(2.5))
                .rounded(px(theme::RADIUS_SM))
                .bg(if is_selected {
                    theme::bg_selected()
                } else {
                    theme::bg_input()
                })
                .border_1()
                .border_color(border_col)
                .flex()
                .items_center()
                .gap(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_pill_hover()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let next = if this.selected_agent_run_id.as_deref() == Some(run_id_sel.as_str())
                    {
                        None
                    } else {
                        Some(run_id_sel.clone())
                    };
                    this.select_agent_run(next, cx);
                }))
                .child(div().flex_none().size(px(5.5)).rounded_full().bg(dot_col))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .child(label),
                )
                .child(
                    div()
                        .flex_none()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(9.5))
                        .text_color(status_col)
                        .child(format!("[{status}]")),
                )
                .child(
                    div()
                        .id(("roster-stop", stable_hash_id(&format!("stop:{run_id}"))))
                        .flex_none()
                        .size(px(15.))
                        .rounded(px(theme::RADIUS_XS))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme::text_dim())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::rose_bg()).text_color(theme::rose_200()))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.stop_agent_run_by_id(&run_id_stop, cx);
                        }))
                        .child(Icon::new(IconName::Close).size(px(9.5))),
                )
        })
        .collect();

    div()
        .w_full()
        .border_t_1()
        .border_color(theme::border_subtle())
        .px(px(12.))
        .py(px(6.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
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
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if live_count > 0 {
                                    theme::text_primary()
                                } else {
                                    theme::text_muted()
                                })
                                .child(format!("TEAM {live_count} / {max_agents}")),
                        )
                        .when_some(
                            lease
                                .and_then(|l| l.active.as_ref())
                                .filter(|_| live_count >= 2),
                            |row, holder| {
                                let dot = theme::agent_color_hsla(
                                    Some(holder.agent_color.as_str()),
                                    0xff,
                                );
                                let clean = sanitize_single_line_text(&holder.agent_label, 18);
                                let lbl = if clean.is_empty() {
                                    "Agent".to_string()
                                } else {
                                    clean
                                };
                                row.child(
                                    div()
                                        .min_w_0()
                                        .max_w(px(130.))
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(theme::signal_live_bg())
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(4.5))
                                                .rounded_full()
                                                .bg(dot),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(9.5))
                                                .text_color(theme::signal_live_text())
                                                .child(format!("{lbl} LEASE")),
                                        ),
                                )
                            },
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .when(live_count >= 1, |row| {
                            let sid_stop = active_sid.clone();
                            row.child(
                                div()
                                    .id("roster-stop-all")
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::rose_bg())
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::rose_200())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(rgba(0xef444438)).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(ref sid) = sid_stop {
                                            this.stop_agent_run_for_session(sid, false, cx);
                                        }
                                    }))
                                    .child(if live_count > 1 { "Stop All" } else { "Stop" }),
                            )
                        })
                        .when(max_agents > 1, |row| {
                            row.child(
                                div()
                                    .id("roster-add-coagent")
                                    .px(px(7.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if composer_open {
                                        theme::bg_selected()
                                    } else if at_cap {
                                        theme::bg_input()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .border_1()
                                    .border_color(if composer_open {
                                        theme::border_strong()
                                    } else {
                                        theme::border_subtle()
                                    })
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if at_cap {
                                        theme::text_dim()
                                    } else if composer_open {
                                        theme::text_white()
                                    } else {
                                        theme::text_primary()
                                    })
                                    .when(!at_cap || composer_open, |b| {
                                        b.cursor_pointer().hover(|s| {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_white())
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.co_agent_composer_open {
                                            this.close_co_agent_composer(cx);
                                        } else if !at_cap {
                                            this.open_co_agent_composer(window, cx);
                                        }
                                    }))
                                    .child(if composer_open {
                                        "Close"
                                    } else {
                                        "+ Co-Agent"
                                    }),
                            )
                        }),
                ),
        )
        .when(!pills.is_empty(), |col| {
            col.child(div().w_full().flex().flex_wrap().gap(px(4.)).children(pills))
        })
}

fn render_co_agent_composer(
    wb: &VersyxDeskWorkbench,
    info: &SessionInfo,
    live_count: usize,
    max_agents: usize,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let at_cap = live_count >= max_agents;
    let is_full = matches!(wb.co_agent_scope, CoAgentScopeDraft::FullDesktop);
    let win_supported = info.window_control_supported;

    let region_chips: Vec<_> = wb
        .active_host_regions
        .iter()
        .enumerate()
        .map(|(ix, reg)| {
            let selected = matches!(
                &wb.co_agent_scope,
                CoAgentScopeDraft::SavedRegion(n) if n.eq_ignore_ascii_case(&reg.name)
            );
            let rname = reg.name.clone();
            let display = sanitize_single_line_text(&reg.name, 26);
            div()
                .id(("co-scope-reg", ix))
                .px(px(6.))
                .py(px(2.5))
                .rounded(px(theme::RADIUS_SM))
                .bg(if selected {
                    theme::sky_bg()
                } else {
                    theme::bg_input()
                })
                .border_1()
                .border_color(if selected {
                    theme::sky_border()
                } else {
                    theme::border_subtle()
                })
                .text_size(px(10.5))
                .text_color(if selected {
                    theme::sky_200()
                } else {
                    theme::text_secondary()
                })
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_pill_hover()).text_color(theme::text_white()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.co_agent_scope = CoAgentScopeDraft::SavedRegion(rname.clone());
                    cx.notify();
                }))
                .child(format!("Region: {display}"))
        })
        .collect();

    let window_chips: Vec<_> = wb
        .session_windows_cache
        .iter()
        .take(10)
        .enumerate()
        .map(|(ix, win)| {
            let selected = matches!(
                &wb.co_agent_scope,
                CoAgentScopeDraft::Window { hwnd, .. } if *hwnd == win.hwnd
            );
            let title_clean = sanitize_single_line_text(&win.title, 28);
            let label = match win
                .process_name
                .as_deref()
                .map(|p| sanitize_single_line_text(p, 18))
                .filter(|p| !p.is_empty())
            {
                Some(proc_name) if !title_clean.is_empty() => format!("{title_clean} ({proc_name})"),
                Some(proc_name) => proc_name,
                None if !title_clean.is_empty() => title_clean.clone(),
                None => format!("HWND 0x{:X}", win.hwnd),
            };
            let hwnd = win.hwnd;
            let title_owned = win.title.clone();
            let proc_owned = win.process_name.clone();

            div()
                .id(("co-scope-win", ix))
                .max_w(px(220.))
                .px(px(6.))
                .py(px(2.5))
                .rounded(px(theme::RADIUS_SM))
                .bg(if selected {
                    theme::signal_live_bg()
                } else {
                    theme::bg_input()
                })
                .border_1()
                .border_color(if selected {
                    theme::signal_live_border()
                } else {
                    theme::border_subtle()
                })
                .flex()
                .items_center()
                .gap(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_pill_hover()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.co_agent_scope = CoAgentScopeDraft::Window {
                        hwnd,
                        title: title_owned.clone(),
                        process_name: proc_owned.clone(),
                    };
                    cx.notify();
                }))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(10.5))
                        .text_color(if selected {
                            theme::signal_live_text()
                        } else if win.minimized {
                            theme::text_dim()
                        } else {
                            theme::text_secondary()
                        })
                        .child(if win.minimized {
                            format!("[min] {label}")
                        } else {
                            label
                        }),
                )
        })
        .collect();

    div()
        .w_full()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(theme::border_strong())
        .p(px(10.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::text_white())
                        .child(format!("SPAWN CO-AGENT ({live_count}/{max_agents})")),
                )
                .child(
                    div()
                        .id("co-close-btn")
                        .size(px(20.))
                        .rounded(px(theme::RADIUS_XS))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme::text_dim())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_pill_hover()).text_color(theme::text_white()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_co_agent_composer(cx);
                        }))
                        .child(Icon::new(IconName::Close).size(px(11.))),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.))
                        .text_color(theme::text_muted())
                        .child("NAME / ROLE (OPTIONAL)"),
                )
                .child(theme::styled_compact_input(
                    &wb.agent_coop_inputs.co_agent_label,
                )),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.))
                                .text_color(theme::text_muted())
                                .child("WORKSPACE SCOPE"),
                        )
                        .when(win_supported, |row| {
                            row.child(
                                div()
                                    .id("co-refresh-wins")
                                    .px(px(6.))
                                    .py(px(1.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_pill())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(9.5))
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_session_windows_async(cx);
                                    }))
                                    .child(if wb.session_windows_loading {
                                        "Scanning…"
                                    } else {
                                        "Refresh Windows"
                                    }),
                            )
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .child(
                            div()
                                .id("co-scope-full")
                                .px(px(7.))
                                .py(px(2.5))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if is_full {
                                    theme::bg_selected()
                                } else {
                                    theme::bg_input()
                                })
                                .border_1()
                                .border_color(if is_full {
                                    theme::border_strong()
                                } else {
                                    theme::border_subtle()
                                })
                                .text_size(px(10.5))
                                .text_color(if is_full {
                                    theme::text_white()
                                } else {
                                    theme::text_secondary()
                                })
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.co_agent_scope = CoAgentScopeDraft::FullDesktop;
                                    cx.notify();
                                }))
                                .child("Full Desktop"),
                        )
                        .children(region_chips),
                )
                .when(win_supported && !window_chips.is_empty(), |col| {
                    col.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .children(window_chips),
                    )
                })
                .when_some(
                    win_supported
                        .then_some(wb.session_windows_error.as_deref())
                        .flatten(),
                    |col, err| {
                        col.child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::rose_300())
                                .child(sanitize_single_line_text(err, 160)),
                        )
                    },
                )
                .when(!win_supported, |col| {
                    col.child(
                        div()
                            .text_size(px(10.))
                            .text_color(theme::text_dim())
                            .child(
                                "Live window targeting requires Versyx Native v0.1.24+ or Windows Sandbox.",
                            ),
                    )
                }),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.))
                        .text_color(theme::text_muted())
                        .child("SUBTASK GOAL"),
                )
                .child(theme::styled_textarea(
                    &wb.agent_coop_inputs.co_agent_goal,
                    64.,
                    window,
                    cx,
                )),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(theme::text_dim())
                        .child("Ctrl+Enter to spawn"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .id("co-cancel-btn")
                                .px(px(8.))
                                .py(px(3.5))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_pill())
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_co_agent_composer(cx);
                                }))
                                .child("Cancel"),
                        )
                        .child(
                            div()
                                .id("co-spawn-submit")
                                .px(px(10.))
                                .py(px(3.5))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if at_cap {
                                    theme::bg_pill()
                                } else {
                                    theme::signal_live_bg()
                                })
                                .border_1()
                                .border_color(if at_cap {
                                    theme::border_subtle()
                                } else {
                                    theme::signal_live_border()
                                })
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(if at_cap {
                                    theme::text_dim()
                                } else {
                                    theme::signal_live_text()
                                })
                                .when(!at_cap, |b| {
                                    b.cursor_pointer().hover(|s| s.bg(rgba(0x22c55e33)))
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if !at_cap {
                                        this.submit_co_agent_spawn(window, cx);
                                    }
                                }))
                                .child("▶ Spawn Co-Agent"),
                        ),
                ),
        )
}

fn render_coop_board_card(
    wb: &VersyxDeskWorkbench,
    coop_snap: Option<&versyxdesk_core::types::SessionCoopSnapshot>,
    live_count: usize,
    board_has_content: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let expanded = wb
        .coop_board_expanded
        .unwrap_or(live_count >= 2 || board_has_content);
    let claims = coop_snap
        .map(|c| c.board.claims.as_slice())
        .unwrap_or(&[]);
    let notes = coop_snap
        .map(|c| c.board.notes.as_slice())
        .unwrap_or(&[]);
    let peer_actions = coop_snap
        .map(|c| c.board.recent_peer_actions.as_slice())
        .unwrap_or(&[]);

    let summary_txt = format!("{} claims · {} notes", claims.len(), notes.len());

    let claim_pills: Vec<_> = claims
        .iter()
        .map(|cl| {
            let dot = theme::agent_color_hsla(Some(cl.agent_color.as_str()), 0xff);
            let author = sanitize_single_line_text(&cl.agent_label, 20);
            let target = sanitize_single_line_text(&cl.target_key, 28);
            div()
                .max_w(px(220.))
                .px(px(6.))
                .py(px(2.))
                .rounded(px(theme::RADIUS_XS))
                .bg(theme::bg_input())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .gap(px(4.))
                .child(div().flex_none().size(px(5.)).rounded_full().bg(dot))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.))
                        .text_color(theme::text_primary())
                        .child(format!("{author} → {target}")),
                )
        })
        .collect();

    let note_rows: Vec<_> = notes
        .iter()
        .rev()
        .take(8)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|entry| {
            let dot = theme::agent_color_hsla(Some(entry.author_color.as_str()), 0xff);
            let author = sanitize_single_line_text(&entry.author_label, 20);
            let msg = sanitize_single_line_text(&entry.message, 200);
            let (kind_tag, kind_col) = match entry.kind {
                CoopBoardKind::Operator => ("OPERATOR", theme::amber_200()),
                CoopBoardKind::Claim => ("CLAIM", theme::sky_200()),
                CoopBoardKind::Done => ("DONE", theme::signal_live_text()),
                CoopBoardKind::Note => ("NOTE", theme::text_muted()),
            };
            let target_str = entry
                .target
                .as_deref()
                .map(|t| sanitize_single_line_text(t, 28))
                .filter(|t| !t.is_empty());

            div()
                .w_full()
                .px(px(7.))
                .py(px(4.5))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_input())
                .border_1()
                .border_color(if entry.kind == CoopBoardKind::Operator {
                    theme::amber_border()
                } else {
                    theme::border_subtle()
                })
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(5.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(div().flex_none().size(px(5.)).rounded_full().bg(dot))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(10.5))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .child(author),
                                )
                                .when_some(target_str, |row, tgt| {
                                    row.child(
                                        div()
                                            .flex_none()
                                            .max_w(px(110.))
                                            .truncate()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(9.5))
                                            .text_color(theme::text_dim())
                                            .child(format!("[{tgt}]")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(9.))
                                .text_color(kind_col)
                                .child(kind_tag),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_secondary())
                        .child(msg),
                )
        })
        .collect();

    let action_rows: Vec<_> = peer_actions
        .iter()
        .rev()
        .take(5)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|line| {
            let clean = sanitize_single_line_text(line, 160);
            div()
                .w_full()
                .truncate()
                .font_family(theme::MONO_FONT)
                .text_size(px(10.))
                .text_color(theme::text_dim())
                .child(format!("· {clean}"))
        })
        .collect();

    div()
        .w_full()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(10.))
        .flex()
        .flex_col()
        .gap(px(7.))
        .child(
            div()
                .id("coop-board-toggle")
                .w_full()
                .rounded(px(theme::RADIUS_SM))
                .px(px(2.))
                .py(px(1.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_white_03()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.coop_board_expanded = Some(!expanded);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            Icon::new(if expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .size(px(12.))
                            .text_color(theme::text_dim()),
                        )
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .child("SHARED COORDINATION BOARD"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_dim())
                                .child(summary_txt),
                        )
                        .when(board_has_content, |row| {
                            row.child(
                                div()
                                    .id("coop-board-clear")
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .text_size(px(10.))
                                    .text_color(theme::text_muted())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.clear_coop_board(window, cx);
                                    }))
                                    .child("Clear"),
                            )
                        }),
                ),
        )
        .when(expanded, |card| {
            card.when(!claim_pills.is_empty(), |c| {
                c.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(9.5))
                                .text_color(theme::text_dim())
                                .child("ACTIVE CLAIMS"),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .children(claim_pills),
                        ),
                )
            })
            .when(!note_rows.is_empty(), |c| {
                c.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(note_rows),
                )
            })
            .when(!action_rows.is_empty(), |c| {
                c.child(
                    div()
                        .w_full()
                        .pt(px(2.))
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(9.5))
                                .text_color(theme::text_dim())
                                .child("RECENT PEER ACTIONS"),
                        )
                        .children(action_rows),
                )
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(theme::styled_compact_input(
                                &wb.agent_coop_inputs.coop_board_note,
                            )),
                    )
                    .child(
                        div()
                            .id("coop-board-send")
                            .flex_none()
                            .h(px(30.))
                            .px(px(9.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::btn_elevated_bg())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text_white())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::btn_elevated_hover()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_coop_board_note(window, cx);
                            }))
                            .child("Steer"),
                    ),
            )
        })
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
        assert!(!is_semantic_ui_step(&step));
        step.action = Some(DesktopAction::InspectUi {
            scope: None,
            filter_text: Some("Save".into()),
            roles: None,
            ocr_fallback: None,
        });
        assert!(is_inspect_ui_step(&step));
        assert!(is_semantic_ui_step(&step));

        step.action = Some(DesktopAction::ClickElement {
            target: versyxdesk_core::types::UiElementSelector {
                role: Some("button".into()),
                name: Some("Save".into()),
                ..Default::default()
            },
            button: None,
            double_click: None,
            resolved_x: Some(100),
            resolved_y: Some(200),
            resolved_rect: None,
            resolved_label: None,
        });
        assert!(!is_inspect_ui_step(&step));
        assert!(is_semantic_ui_step(&step));
    }

    #[test]
    fn filters_playbooks_by_host_and_all_scopes() {
        let mk_pb = |id: &str, host_id: Option<&str>| Playbook {
            id: id.into(),
            name: id.into(),
            description: None,
            host_id: host_id.map(str::to_string),
            tags: vec![],
            params: vec![],
            kind: PlaybookKind::Prompt {
                prompt: "hi".into(),
                autonomy_mode: None,
                max_steps: None,
            },
            builtin: false,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let list = vec![
            mk_pb("pb-host-a", Some("host-a")),
            mk_pb("pb-host-b", Some("host-b")),
            mk_pb("pb-global", None),
        ];

        let host_a: Vec<&str> =
            filter_visible_playbooks(&list, PlaybookScopeFilter::ThisHost, Some("host-a"))
                .into_iter()
                .map(|p| p.id.as_str())
                .collect();
        assert_eq!(host_a, vec!["pb-host-a", "pb-global"]);

        let disconnected: Vec<&str> =
            filter_visible_playbooks(&list, PlaybookScopeFilter::ThisHost, None)
                .into_iter()
                .map(|p| p.id.as_str())
                .collect();
        assert_eq!(disconnected, vec!["pb-global"]);

        let all: Vec<&str> =
            filter_visible_playbooks(&list, PlaybookScopeFilter::All, Some("host-a"))
                .into_iter()
                .map(|p| p.id.as_str())
                .collect();
        assert_eq!(all, vec!["pb-host-a", "pb-host-b", "pb-global"]);
    }

    #[test]
    fn formats_roster_agent_status_and_scope_badges() {
        use versyxdesk_core::types::{
            ActiveInputLease, AgentWindowTarget, LeaseWaiterInfo, ScreenRegion,
        };

        let mut run = AgentRunState {
            run_id: "run-1".into(),
            session_id: "sess-1".into(),
            goal: "Paint".into(),
            provider: ProviderId::Anthropic,
            model: "claude".into(),
            autonomy_mode: AutonomyMode::Autonomous,
            status: AgentRunStatus::Running,
            started_at: "2026-12-24T00:00:00Z".into(),
            ended_at: None,
            max_steps: 20,
            steps: vec![],
            pending_approval_step_id: None,
            final_summary: None,
            error: None,
            parent_run_id: None,
            agent_label: Some("Agent 1".into()),
            agent_color: Some("#22c55e".into()),
            workspace_region: None,
            workspace_region_name: None,
            target_window: None,
            stale_retries: 0,
        };

        assert_eq!(format_roster_agent_status(&run, None), "THINKING");
        assert_eq!(describe_run_scope_badge(&run), None);

        let lease_holding = SessionLeaseSnapshot {
            input_epoch: 3,
            active: Some(ActiveInputLease {
                holder_id: "run-1".into(),
                agent_label: "Agent 1".into(),
                agent_color: "#22c55e".into(),
                action_summary: "Click".into(),
                acquired_at_ms: 0,
            }),
            waiters: vec![],
        };
        assert_eq!(format_roster_agent_status(&run, Some(&lease_holding)), "LEASE");

        let lease_waiting = SessionLeaseSnapshot {
            input_epoch: 3,
            active: Some(ActiveInputLease {
                holder_id: "run-0".into(),
                agent_label: "Agent 0".into(),
                agent_color: "#38bdf8".into(),
                action_summary: "Type".into(),
                acquired_at_ms: 0,
            }),
            waiters: vec![
                LeaseWaiterInfo {
                    holder_id: "run-other".into(),
                    agent_label: "Agent 2".into(),
                    agent_color: "#f59e0b".into(),
                    action_summary: "Drag".into(),
                },
                LeaseWaiterInfo {
                    holder_id: "run-1".into(),
                    agent_label: "Agent 1".into(),
                    agent_color: "#22c55e".into(),
                    action_summary: "Click".into(),
                },
            ],
        };
        assert_eq!(
            format_roster_agent_status(&run, Some(&lease_waiting)),
            "WAIT #2"
        );

        run.status = AgentRunStatus::AwaitingApproval;
        assert_eq!(
            format_roster_agent_status(&run, Some(&lease_holding)),
            "APPROVAL"
        );

        run.workspace_region = Some(ScreenRegion {
            x: 10,
            y: 20,
            width: 300,
            height: 200,
        });
        assert_eq!(
            describe_run_scope_badge(&run).as_deref(),
            Some("300×200 @ 10,20")
        );
        run.workspace_region_name = Some("left_pane".into());
        assert_eq!(
            describe_run_scope_badge(&run).as_deref(),
            Some("Region: left_pane")
        );
        run.workspace_region = None;
        run.workspace_region_name = None;
        run.target_window = Some(AgentWindowTarget {
            hwnd: 0x2A,
            title: Some("Notepad".into()),
            process_name: Some("notepad.exe".into()),
        });
        assert_eq!(describe_run_scope_badge(&run).as_deref(), Some("Win: Notepad"));
    }

    #[test]
    fn format_run_and_conversation_markdown_orders_chronologically_and_includes_errors() {
        let older = AgentRunState {
            run_id: "r1".into(),
            session_id: "s1".into(),
            goal: "Check disk space on C:".into(),
            autonomy_mode: AutonomyMode::Autonomous,
            provider: ProviderId::Anthropic,
            model: "claude-sonnet-4".into(),
            status: AgentRunStatus::Completed,
            max_steps: 10,
            steps: vec![],
            started_at: "2026-12-26T10:00:00Z".into(),
            ended_at: Some("2026-12-26T10:00:05Z".into()),
            final_summary: Some("`C:` has **97.6 GiB** free.".into()),
            error: None,
            pending_approval_step_id: None,
            agent_label: Some("Agent 1".into()),
            agent_color: Some("#22c55e".into()),
            parent_run_id: None,
            workspace_region: None,
            workspace_region_name: None,
            target_window: None,
            stale_retries: 0,
        };
        let newer = AgentRunState {
            run_id: "r2".into(),
            session_id: "s1".into(),
            goal: "Restart spooler service".into(),
            autonomy_mode: AutonomyMode::Confirm,
            provider: ProviderId::LocalHarness,
            model: "harness:codex".into(),
            status: AgentRunStatus::Error,
            max_steps: 10,
            steps: vec![AgentStepRecord {
                id: "st1".into(),
                step_number: 1,
                timestamp: "2026-12-26T10:01:01Z".into(),
                status: AgentStepStatus::Error,
                thought: Some("Checking service privileges.".into()),
                action: None,
                action_summary: Some("Inspect".into()),
                assistant_text: None,
                error: Some("Access denied".into()),
                screenshot_data_url: None,
                duration_ms: Some(420),
            }],
            started_at: "2026-12-26T10:01:00Z".into(),
            ended_at: Some("2026-12-26T10:01:02Z".into()),
            final_summary: None,
            error: Some("Elevation required".into()),
            pending_approval_step_id: None,
            agent_label: None,
            agent_color: None,
            parent_run_id: None,
            workspace_region: None,
            workspace_region_name: None,
            target_window: None,
            stale_retries: 0,
        };

        // Feed order is newest-first (`[newer, older]`); formatted conversation MUST be oldest-first.
        let conv = format_conversation_markdown(&[&newer, &older]);
        let idx_old = conv.find("Check disk space on C:").expect("older prompt");
        let idx_new = conv.find("Restart spooler service").expect("newer prompt");
        assert!(idx_old < idx_new, "conversation should be chronological");
        assert!(conv.contains("### Assistant (Agent 1 · claude-sonnet-4)"));
        assert!(conv.contains("`C:` has **97.6 GiB** free."));
        assert!(conv.contains("### Assistant (codex)"));
        assert!(conv.contains("Checking service privileges."));
        assert!(conv.contains("### Error\n\nElevation required"));
        assert!(conv.contains("\n\n---\n\n"));
        assert!(format_conversation_markdown(&[]).is_empty());

        // Regression test (B5 & N4): mixed valid, empty, and malformed timestamps must never
        // panic in `sort_by`, and failed steps without `run.error` still surface their error text.
        let mut unparseable = newer.clone();
        unparseable.run_id = "r3".into();
        unparseable.goal = "Run unparseable timestamp check".into();
        unparseable.started_at = "not-a-timestamp".into();
        unparseable.error = None;
        let mut empty_ts = older.clone();
        empty_ts.run_id = "r4".into();
        empty_ts.goal = "Run empty timestamp check".into();
        empty_ts.started_at = String::new();

        let mixed = format_conversation_markdown(&[&unparseable, &newer, &empty_ts, &older]);
        let pos_old = mixed.find("Check disk space on C:").expect("old");
        let pos_new = mixed.find("Restart spooler service").expect("new");
        let pos_empty = mixed.find("Run empty timestamp check").expect("empty");
        let pos_bad = mixed.find("Run unparseable timestamp check").expect("bad");
        assert!(pos_old < pos_new);
        assert!(pos_new < pos_empty);
        assert!(pos_empty < pos_bad);
        assert!(mixed.contains("Step #1 error: Access denied"));
    }
}
