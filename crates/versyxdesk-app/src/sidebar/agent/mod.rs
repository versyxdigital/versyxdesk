pub mod activity_view;
pub mod board_view;
pub mod chat_view;
pub mod playbooks_view;

pub use playbooks_view::render_fleet_dispatch_panel;

use crate::assets::VersyxIcon;
use crate::state::VersyxDeskWorkbench;
use crate::theme::{self, AgentSubView};
use gpui::{
    Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use versyxdesk_core::desktop::coop::sanitize_single_line_text;
use versyxdesk_core::types::{
    AgentRunState, AgentRunStatus, AgentStepRecord, AgentStepStatus, ConversationThread,
    DesktopAction, FleetDispatchStatus, McpApprovalMode, PendingApprovalKind, ProviderId,
    SessionInfo, SessionLeaseSnapshot, ThreadMessageRole,
};

pub fn stable_hash_id(s: &str) -> usize {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish() as usize
}

/// Returns `step.assistant_text` ONLY when it is genuinely distinct from both
/// `step.thought` and `run.final_summary` so the final Markdown response is never
/// repeated verbatim as raw text inside a step trace box.
pub fn distinct_step_output<'a>(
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

pub fn format_duration_ms(ms: u64) -> String {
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

/// Formats an RFC-3339 timestamp into local `HH:MM` (e.g. `13:17`).
pub fn format_time_hhmm(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|dt| dt.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

/// Formats an RFC-3339 timestamp into a compact relative age (`now`, `4m`, `3h`, `2d`, `Dec 26`).
pub fn format_relative_short(iso: &str) -> String {
    let Ok(dt) = chrono::DateTime::parse_from_rfc3339(iso) else {
        return String::new();
    };
    let now = chrono::Utc::now();
    let secs = (now - dt.with_timezone(&chrono::Utc)).num_seconds();
    if secs < 60 {
        "now".to_string()
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else if secs < 86_400 {
        format!("{}h", secs / 3600)
    } else if secs < 7 * 86_400 {
        format!("{}d", secs / 86_400)
    } else {
        dt.with_timezone(&chrono::Local).format("%b %d").to_string()
    }
}

pub fn run_total_duration_ms(run: &AgentRunState) -> Option<u64> {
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
    let summed: u64 = run.steps.iter().filter_map(|s| s.duration_ms).sum();
    if summed > 0 {
        return Some(summed);
    }
    None
}

pub fn is_inspect_ui_step(step: &AgentStepRecord) -> bool {
    matches!(step.action, Some(DesktopAction::InspectUi { .. }))
}

pub fn is_semantic_ui_step(step: &AgentStepRecord) -> bool {
    matches!(
        step.action,
        Some(
            DesktopAction::InspectUi { .. }
                | DesktopAction::ClickElement { .. }
                | DesktopAction::TypeElement { .. }
        )
    )
}

/// Concise provider badge label for the anchored Chat composer (`Codex`, `Anthropic`, `Gemini`, etc.).
pub fn short_provider_badge_label(wb: &VersyxDeskWorkbench) -> String {
    match wb.sanitized_config.agent.active_provider {
        ProviderId::Anthropic => "Claude".to_string(),
        ProviderId::OpenAISub => "OpenAI".to_string(),
        ProviderId::Gemini => "Gemini".to_string(),
        ProviderId::OpenAICompat => {
            let preset = wb.sanitized_config.providers.openai_compat.preset.trim();
            if preset.is_empty() {
                "OpenAI-Compat".to_string()
            } else {
                sanitize_single_line_text(preset, 18)
            }
        }
        ProviderId::LocalHarness => {
            let cmd = wb
                .sanitized_config
                .providers
                .local_harness
                .harness
                .command_name();
            let mut chars = cmd.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => "Harness".to_string(),
            }
        }
        ProviderId::Ollama => "Ollama".to_string(),
    }
}

/// Concise model display tag for assistant turn headers (`Codex`, `claude-sonnet-4`, etc.).
pub fn short_model_display(model: &str) -> String {
    let trimmed = model.trim();
    if let Some(rest) = trimmed.strip_prefix("harness:") {
        let mut chars = rest.chars();
        match chars.next() {
            Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
            None => "Harness".to_string(),
        }
    } else {
        sanitize_single_line_text(trimmed, 28)
    }
}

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
/// (`oldest -> newest`, matching natural reading order).
pub fn format_conversation_markdown(runs: &[&AgentRunState]) -> String {
    if runs.is_empty() {
        return String::new();
    }
    let mut ordered: Vec<&AgentRunState> = runs.to_vec();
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

/// Formats an entire chronological `ConversationThread` (including title, quoted replies,
/// `@Agent` mentions, assistant identities, responses, and errors) into clean Markdown.
pub fn format_thread_markdown(thread: &ConversationThread) -> String {
    if thread.messages.is_empty() {
        return String::new();
    }
    let mut blocks: Vec<String> = Vec::with_capacity(thread.messages.len() + 1);
    if !thread.title.trim().is_empty() {
        blocks.push(format!("# {}", thread.title.trim()));
    }
    for msg in &thread.messages {
        let mut section = String::new();
        match msg.role {
            ThreadMessageRole::User => {
                if let Some(ref target) = msg.target_agent_label
                    && !target.trim().is_empty()
                {
                    section.push_str(&format!("### User (→ @{})\n\n", target.trim()));
                } else {
                    section.push_str("### User\n\n");
                }
                if let Some(ref quote) = msg.reply_quote_preview
                    && !quote.trim().is_empty()
                {
                    section.push_str(&format!("> {}\n\n", quote.trim()));
                }
                section.push_str(msg.content.trim());
            }
            ThreadMessageRole::Assistant => {
                let lbl = msg
                    .agent_label
                    .as_deref()
                    .map(|s| sanitize_single_line_text(s, 32))
                    .filter(|s| !s.is_empty());
                let model = msg
                    .model
                    .as_deref()
                    .map(|m| m.strip_prefix("harness:").unwrap_or(m).trim())
                    .filter(|s| !s.is_empty());
                let hdr = match (lbl, model) {
                    (Some(l), Some(m)) => format!("Assistant ({l} · {m})"),
                    (Some(l), None) => format!("Assistant ({l})"),
                    (None, Some(m)) => format!("Assistant ({m})"),
                    (None, None) => "Assistant".to_string(),
                };
                section.push_str(&format!("### {hdr}\n\n"));
                let body = msg.content.trim();
                if !body.is_empty() {
                    section.push_str(body);
                }
                if let Some(err) = msg
                    .execution_summary
                    .as_ref()
                    .and_then(|s| s.error.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if !body.is_empty() {
                        section.push_str("\n\n");
                    }
                    section.push_str(&format!("**Error:** {err}"));
                }
            }
            ThreadMessageRole::System => {
                section.push_str("### System\n\n");
                section.push_str(msg.content.trim());
            }
        }
        if !section.trim().is_empty() {
            blocks.push(section);
        }
    }
    blocks.join("\n\n---\n\n")
}

/// Formats the concise live status badge for a running agent pill inside the Session Roster.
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
        return Some(format!(
            "{}×{} @ {},{}",
            reg.width, reg.height, reg.x, reg.y
        ));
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
        .p(px(9.))
        .flex()
        .flex_col()
        .gap(px(7.))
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
                        .child(div().size(px(6.5)).rounded_full().bg(theme::amber_400()))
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
                    let host_name = sanitize_single_line_text(&item.host_name, 36);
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

/// Top-level entry for the redesigned 4-view Agent sidebar (`Chat | Activity | Board | Playbooks`).
pub fn render_agent_tab(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let has_session = active_info.is_some();
    let is_connected = active_info.is_some_and(|i| i.connected);
    let host_upper = active_info
        .map(|i| sanitize_single_line_text(&i.host_name, 26).to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "NO SESSION".to_string());
    let current_mcp_gate = active_info
        .map(|i| i.mcp_approval_mode)
        .unwrap_or(McpApprovalMode::Auto);
    let mcp_gate_label = match current_mcp_gate {
        McpApprovalMode::Auto => "MCP Auto",
        McpApprovalMode::ConfirmSubmit => "MCP Submits",
        McpApprovalMode::ConfirmAll => "MCP Confirm All",
    };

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
    let active_session_approvals = match active_sid {
        Some(sid) => wb
            .all_pending_approvals
            .iter()
            .filter(|a| a.session_id == sid)
            .count(),
        None => 0,
    };
    let activity_executing = wb.is_activity_executing();
    let board_attention = wb.board_attention_count();
    let is_recording = wb.is_recording_active_session();
    let fleet_running = wb
        .fleet_runs
        .iter()
        .any(|f| f.status == FleetDispatchStatus::Running);
    let active_thread_id = wb.active_thread().map(|t| t.id.clone());
    let readonly_other_host = wb.is_viewing_readonly_other_host_thread();

    let view_body = match wb.agent_sub_view {
        AgentSubView::Chat => {
            chat_view::render_chat_view(wb, active_info, &session_live_runs, window, cx)
                .into_any_element()
        }
        AgentSubView::Activity => {
            activity_view::render_activity_view(wb, active_info, cx).into_any_element()
        }
        AgentSubView::Board => {
            board_view::render_board_view(wb, active_info, &session_live_runs, window, cx)
                .into_any_element()
        }
        AgentSubView::Playbooks => {
            playbooks_view::render_playbooks_view(wb, active_info, window, cx).into_any_element()
        }
    };

    div()
        .size_full()
        .relative()
        .flex()
        .flex_col()
        .overflow_hidden()
        // ---------------- 1. TOP CONTEXT HEADER (32px): ● HOST + MCP GATE ----------------
        .child(
            div()
                .w_full()
                .h(px(32.))
                .flex_none()
                .bg(theme::bg_topbar())
                .border_b_1()
                .border_color(theme::border_hairline())
                .px(px(12.))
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
                                .size(px(6.))
                                .rounded_full()
                                .bg(if is_connected {
                                    theme::signal_live()
                                } else if has_session {
                                    theme::amber_400()
                                } else {
                                    theme::text_dim()
                                }),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if has_session {
                                    theme::text_secondary()
                                } else {
                                    theme::text_dim()
                                })
                                .child(host_upper),
                        )
                        .when(live_count > 1, |row| {
                            row.child(
                                div()
                                    .id("ag-ctx-live-team")
                                    .flex_none()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::signal_live_bg())
                                    .border_1()
                                    .border_color(theme::signal_live_border())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(9.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::signal_live_text())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0x22c55e33)))
                                    .tooltip(|window, cx| {
                                        Tooltip::new("Open Coordination Board").build(window, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_agent_sub_view(AgentSubView::Board, cx);
                                    }))
                                    .child(format!("{live_count} live")),
                            )
                        }),
                )
                .when(has_session, |hdr| {
                    let is_auto = current_mcp_gate == McpApprovalMode::Auto;
                    hdr.child(
                        div()
                            .id("ag-mcp-gate-btn")
                            .flex_none()
                            .px(px(7.))
                            .py(px(2.5))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(if wb.mcp_gate_popover_open {
                                theme::bg_selected()
                            } else {
                                rgba(0x00000000).into()
                            })
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.mcp_gate_popover_open;
                                this.close_agent_popovers();
                                this.mcp_gate_popover_open = next;
                                cx.notify();
                            }))
                            .child(
                                Icon::new(VersyxIcon::ShieldCheck)
                                    .size(px(12.5))
                                    .flex_none()
                                    .text_color(if is_auto {
                                        theme::signal_live_text()
                                    } else {
                                        theme::amber_300()
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if is_auto {
                                        theme::text_primary()
                                    } else {
                                        theme::amber_200()
                                    })
                                    .child(mcp_gate_label),
                            )
                            .child(
                                Icon::new(IconName::ChevronDown)
                                    .size(px(11.))
                                    .flex_none()
                                    .text_color(theme::text_dim()),
                            ),
                    )
                }),
        )
        // ---------------- 2. PINNED CROSS-VIEW SAFETY STRIP ----------------
        // Active execution Emergency Stop bar (visible on ALL 4 views)
        .when(has_session && live_count > 0, |root| {
            let sid_stop = active_sid.map(str::to_string);
            let status_summary = if live_count == 1 {
                let r = session_live_runs[0];
                let lbl = r
                    .agent_label
                    .as_deref()
                    .map(|s| sanitize_single_line_text(s, 20))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Agent".to_string());
                if r.status == AgentRunStatus::AwaitingApproval {
                    format!("{lbl} awaiting approval")
                } else {
                    format!("{lbl} running…")
                }
            } else {
                format!("{live_count} agents running…")
            };
            root.child(
                div()
                    .w_full()
                    .flex_none()
                    .bg(theme::bg_card())
                    .border_b_1()
                    .border_color(theme::border_hairline())
                    .px(px(12.))
                    .py(px(5.5))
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
                                    .flex()
                                    .items_center()
                                    .gap(px(3.))
                                    .children(session_live_runs.iter().take(4).map(|r| {
                                        div()
                                            .size(px(6.))
                                            .rounded_full()
                                            .bg(theme::agent_color_hsla(
                                                r.agent_color.as_deref(),
                                                0xff,
                                            ))
                                    })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .child(status_summary),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .when(wb.agent_sub_view != AgentSubView::Activity, |row| {
                                row.child(
                                    div()
                                        .id("ag-safety-activity")
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .text_size(px(10.5))
                                        .text_color(theme::text_muted())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_hover()).text_color(theme::text_white())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_agent_sub_view(AgentSubView::Activity, cx);
                                        }))
                                        .child("Activity ›"),
                                )
                            })
                            .child(
                                div()
                                    .id("ag-safety-stop")
                                    .px(px(8.))
                                    .py(px(2.5))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::rose_bg())
                                    .border_1()
                                    .border_color(theme::rose_border())
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::rose_200())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(rgba(0xef444440)).text_color(theme::text_white())
                                    })
                                    .tooltip(|window, cx| {
                                        Tooltip::new("Emergency Stop (Esc)").build(window, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(ref sid) = sid_stop {
                                            this.stop_agent_run_for_session(sid, true, cx);
                                        }
                                    }))
                                    .child(if live_count > 1 {
                                        "■ Stop All"
                                    } else {
                                        "■ Stop"
                                    }),
                            ),
                    ),
            )
        })
        // Pinned Unified Cross-Session Approvals Queue (accessible from ALL 4 views)
        .when(has_session && !wb.all_pending_approvals.is_empty(), |root| {
            root.child(
                div()
                    .w_full()
                    .flex_none()
                    .max_h(px(210.))
                    .relative()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .bg(theme::bg_topbar())
                    .border_b_1()
                    .border_color(theme::amber_border())
                    .child(
                        div()
                            .id("ag-pinned-approvals-strip")
                            .w_full()
                            .flex_1()
                            .min_h(px(0.))
                            .flex()
                            .flex_col()
                            .overflow_y_scroll()
                            .track_scroll(&wb.agent_approvals_scroll)
                            .px(px(10.))
                            .py(px(8.))
                            .child(render_unified_approvals_card(wb, "sb", cx)),
                    )
                    .vertical_scrollbar(&wb.agent_approvals_scroll),
            )
        })
        // ---------------- 3. ACTIVE VIEW BODY (explicit Flex wrapper!) ----------------
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(view_body),
        )
        // ---------------- 4. FIXED BOTTOM SECONDARY NAV BAR (42px) ----------------
        .child(
            div()
                .w_full()
                .h(px(42.))
                .flex_none()
                .bg(theme::bg_tabbar())
                .border_t_1()
                .border_color(theme::border_hairline())
                .flex()
                .items_center()
                .child(bottom_nav_tab(
                    0,
                    "Chat",
                    VersyxIcon::MessageSquare,
                    AgentSubView::Chat,
                    wb.agent_sub_view,
                    BottomNavBadge::None,
                    cx,
                ))
                .child(bottom_nav_tab(
                    1,
                    "Activity",
                    VersyxIcon::Activity,
                    AgentSubView::Activity,
                    wb.agent_sub_view,
                    if active_session_approvals > 0 {
                        BottomNavBadge::AttentionCount(active_session_approvals)
                    } else if activity_executing {
                        BottomNavBadge::LiveDot
                    } else {
                        BottomNavBadge::None
                    },
                    cx,
                ))
                .child(bottom_nav_tab(
                    2,
                    "Board",
                    VersyxIcon::LayoutGrid,
                    AgentSubView::Board,
                    wb.agent_sub_view,
                    if board_attention > 0 {
                        BottomNavBadge::AttentionCount(board_attention)
                    } else if live_count >= 2 {
                        BottomNavBadge::LiveCount(live_count)
                    } else {
                        BottomNavBadge::None
                    },
                    cx,
                ))
                .child(bottom_nav_tab(
                    3,
                    "Playbooks",
                    VersyxIcon::BookOpen,
                    AgentSubView::Playbooks,
                    wb.agent_sub_view,
                    if is_recording {
                        BottomNavBadge::RecordingDot
                    } else if fleet_running {
                        BottomNavBadge::LiveDot
                    } else {
                        BottomNavBadge::None
                    },
                    cx,
                )),
        )
        // ---------------- 5. FLOATING MCP GATE POPOVER OVERLAY ----------------
        .when(has_session && wb.mcp_gate_popover_open, |root| {
            root.child(
                div()
                    .id("ag-mcp-gate-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.mcp_gate_popover_open = false;
                            cx.notify();
                        }),
                    ),
            )
            .child(
                div()
                    .id("ag-mcp-gate-popover")
                    .absolute()
                    .top(px(34.))
                    .right(px(8.))
                    .w(px(236.))
                    .rounded(px(theme::RADIUS_MD))
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(theme::border_strong())
                    .shadow_md()
                    .p(px(5.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(mcp_gate_option(
                        0,
                        "MCP Auto",
                        "Tools execute immediately without prompts",
                        McpApprovalMode::Auto,
                        current_mcp_gate,
                        cx,
                    ))
                    .child(mcp_gate_option(
                        1,
                        "Confirm Submits",
                        "Pause before Enter keys and submit clicks",
                        McpApprovalMode::ConfirmSubmit,
                        current_mcp_gate,
                        cx,
                    ))
                    .child(mcp_gate_option(
                        2,
                        "Confirm All",
                        "Require approval for every input action",
                        McpApprovalMode::ConfirmAll,
                        current_mcp_gate,
                        cx,
                    )),
            )
        })
        // ---------------- 6. FLOATING CHAT THREAD DROPDOWN (FULL-PANEL OVERLAY) ----------------
        .when(
            wb.agent_sub_view == AgentSubView::Chat && wb.thread_dropdown_open,
            |root| {
                root.child(chat_view::render_thread_dropdown_overlay(
                    wb,
                    active_thread_id,
                    cx,
                ))
            },
        )
        // ---------------- 7. FLOATING COMPOSER SETTINGS POPOVER ----------------
        .when(
            wb.agent_sub_view == AgentSubView::Chat
                && wb.composer_mode_popover_open
                && !readonly_other_host,
            |root| root.child(chat_view::render_composer_settings_popover(wb, cx)),
        )
}

enum BottomNavBadge {
    None,
    LiveDot,
    RecordingDot,
    LiveCount(usize),
    AttentionCount(usize),
}

fn bottom_nav_tab(
    ix: usize,
    label: &'static str,
    icon: VersyxIcon,
    view: AgentSubView,
    current: AgentSubView,
    badge: BottomNavBadge,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = view == current;
    div()
        .id(("ag-subnav", ix))
        .relative()
        .flex_1()
        .h_full()
        .min_w_0()
        .px(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.bg(theme::bg_white_03())
            } else {
                s
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.set_agent_sub_view(view, cx);
        }))
        .when(active, |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(6.))
                    .right(px(6.))
                    .h(px(2.))
                    .bg(theme::signal_live()),
            )
        })
        .child(
            Icon::new(icon)
                .size(px(13.))
                .flex_none()
                .text_color(if active {
                    theme::signal_live_text()
                } else {
                    theme::text_dim()
                }),
        )
        .child(
            div()
                .whitespace_nowrap()
                .truncate()
                .text_size(px(theme::TEXT_XS))
                .font_weight(if active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::MEDIUM
                })
                .text_color(if active {
                    theme::text_white()
                } else {
                    theme::text_muted()
                })
                .child(label),
        )
        .child(match badge {
            BottomNavBadge::None => div().into_any_element(),
            BottomNavBadge::LiveDot => div()
                .flex_none()
                .size(px(6.))
                .rounded_full()
                .bg(theme::signal_live())
                .into_any_element(),
            BottomNavBadge::RecordingDot => div()
                .flex_none()
                .size(px(6.))
                .rounded_full()
                .bg(theme::rose_400())
                .into_any_element(),
            BottomNavBadge::LiveCount(n) => div()
                .flex_none()
                .px(px(4.))
                .py(px(0.5))
                .rounded(px(theme::RADIUS_XS))
                .bg(theme::signal_live_bg())
                .font_family(theme::MONO_FONT)
                .text_size(px(9.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::signal_live_text())
                .child(n.to_string())
                .into_any_element(),
            BottomNavBadge::AttentionCount(n) => div()
                .flex_none()
                .px(px(4.))
                .py(px(0.5))
                .rounded(px(theme::RADIUS_XS))
                .bg(theme::amber_bg())
                .font_family(theme::MONO_FONT)
                .text_size(px(9.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::amber_200())
                .child(n.to_string())
                .into_any_element(),
        })
}

fn mcp_gate_option(
    ix: usize,
    title: &'static str,
    subtitle: &'static str,
    mode: McpApprovalMode,
    current: McpApprovalMode,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = mode == current;
    let is_auto = mode == McpApprovalMode::Auto;
    div()
        .id(("ag-mcp-opt", ix))
        .w_full()
        .px(px(8.))
        .py(px(6.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active {
            theme::bg_selected()
        } else {
            rgba(0x00000000).into()
        })
        .flex()
        .items_start()
        .justify_between()
        .gap(px(6.))
        .cursor_pointer()
        .hover(|s| {
            if active {
                s
            } else {
                s.bg(theme::bg_hover())
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(ref s) = this.active_session {
                s.set_mcp_approval_mode(mode);
            }
            this.mcp_gate_popover_open = false;
            this.refresh_all_snapshots(cx);
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.5))
                .child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(if active {
                            theme::text_white()
                        } else {
                            theme::text_primary()
                        })
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme::text_dim())
                        .child(subtitle),
                ),
        )
        .when(active, |row| {
            row.child(
                Icon::new(IconName::Check)
                    .size(px(12.))
                    .flex_none()
                    .mt(px(2.))
                    .text_color(if is_auto {
                        theme::signal_live_text()
                    } else {
                        theme::amber_300()
                    }),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::PlaybookScopeFilter;
    use versyxdesk_core::types::{
        AutonomyMode, McpActivityRecord, McpActivityStatus, Playbook, PlaybookKind,
        RunExecutionSummary, ThreadMessage,
    };

    fn mk_step(
        status: AgentStepStatus,
        thought: Option<&str>,
        text: Option<&str>,
    ) -> AgentStepRecord {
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
        let summary =
            "I opened PowerShell and verified the system report.\n\n- **Host** — `DEMO-HOST`";
        let step = mk_step(AgentStepStatus::Completed, None, Some(summary));
        assert_eq!(distinct_step_output(&step, Some(summary)), None);
        assert_eq!(
            distinct_step_output(&step, Some(&format!("  {summary}\n"))),
            None
        );
    }

    #[test]
    fn suppresses_step_output_matching_thought_or_substring_when_completed() {
        let step = mk_step(
            AgentStepStatus::Completed,
            Some("Checking system info"),
            Some("Checking system info"),
        );
        assert_eq!(distinct_step_output(&step, None), None);

        let full = "Intro.\n\n- **Computer and OS** — DEMO-HOST running Windows 11 Home 26H2.";
        let partial = "- **Computer and OS** — DEMO-HOST running Windows 11 Home 26H2.";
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
    fn formats_durations_and_timestamps_human_readably() {
        assert_eq!(format_duration_ms(450), "0.5s");
        assert_eq!(format_duration_ms(14_230), "14.2s");
        assert_eq!(format_duration_ms(60_000), "1m");
        assert_eq!(format_duration_ms(92_400), "1m 32s");
        assert_eq!(format_duration_ms(3_600_000), "1h");
        assert_eq!(format_duration_ms(3_720_000), "1h 2m");

        let hhmm = format_time_hhmm("2026-12-26T13:17:00Z");
        assert_eq!(hhmm.len(), 5);
        assert_eq!(&hhmm[2..3], ":");
        assert_eq!(format_time_hhmm("not-a-date"), "");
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

        let host_a: Vec<&str> = playbooks_view::filter_visible_playbooks(
            &list,
            PlaybookScopeFilter::ThisHost,
            Some("host-a"),
        )
        .into_iter()
        .map(|p| p.id.as_str())
        .collect();
        assert_eq!(host_a, vec!["pb-host-a", "pb-global"]);

        let disconnected: Vec<&str> = playbooks_view::filter_visible_playbooks(
            &list,
            PlaybookScopeFilter::ThisHost,
            None,
        )
        .into_iter()
        .map(|p| p.id.as_str())
        .collect();
        assert_eq!(disconnected, vec!["pb-global"]);

        let all: Vec<&str> = playbooks_view::filter_visible_playbooks(
            &list,
            PlaybookScopeFilter::All,
            Some("host-a"),
        )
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
            thread_id: None,
            user_message_id: None,
            assistant_message_id: None,
            reply_to_message_id: None,
            tool_call_count: 0,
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
        assert_eq!(
            format_roster_agent_status(&run, Some(&lease_holding)),
            "LEASE"
        );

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
        assert_eq!(
            describe_run_scope_badge(&run).as_deref(),
            Some("Win: Notepad")
        );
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
            thread_id: None,
            user_message_id: None,
            assistant_message_id: None,
            reply_to_message_id: None,
            tool_call_count: 0,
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
            thread_id: None,
            user_message_id: None,
            assistant_message_id: None,
            reply_to_message_id: None,
            tool_call_count: 0,
        };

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

    #[test]
    fn format_thread_markdown_preserves_quotes_mentions_and_errors() {
        let thread = ConversationThread {
            id: "thr-1".into(),
            host_id: "h-1".into(),
            title: "Repair Ubuntu on WSL".into(),
            title_edited: false,
            created_at: "2026-12-26T13:17:00Z".into(),
            updated_at: "2026-12-26T13:19:00Z".into(),
            parent_thread_id: None,
            parent_message_id: None,
            parent_thread_title: None,
            archived: false,
            messages: vec![
                ThreadMessage {
                    id: "m1".into(),
                    thread_id: "thr-1".into(),
                    role: ThreadMessageRole::User,
                    content: "Does the missing `ext4.vhdx` mean WSL is broken?".into(),
                    created_at: "2026-12-26T13:17:00Z".into(),
                    reply_to_message_id: None,
                    reply_quote_preview: None,
                    run_id: Some("r1".into()),
                    agent_label: None,
                    agent_color: None,
                    provider: None,
                    model: None,
                    target_agent_label: None,
                    execution_summary: None,
                },
                ThreadMessage {
                    id: "m2".into(),
                    thread_id: "thr-1".into(),
                    role: ThreadMessageRole::Assistant,
                    content: "A clean install removes Ubuntu's files. Should I try a backup first?"
                        .into(),
                    created_at: "2026-12-26T13:18:00Z".into(),
                    reply_to_message_id: None,
                    reply_quote_preview: None,
                    run_id: Some("r1".into()),
                    agent_label: Some("Agent 1".into()),
                    agent_color: Some("#22c55e".into()),
                    provider: Some(ProviderId::LocalHarness),
                    model: Some("harness:codex".into()),
                    target_agent_label: None,
                    execution_summary: Some(RunExecutionSummary {
                        run_id: "r1".into(),
                        status: AgentRunStatus::Completed,
                        step_count: 3,
                        tool_call_count: 3,
                        duration_ms: Some(26_400),
                        error: None,
                    }),
                },
                ThreadMessage {
                    id: "m3".into(),
                    thread_id: "thr-1".into(),
                    role: ThreadMessageRole::User,
                    content: "No backup. Please keep Docker Desktop running.".into(),
                    created_at: "2026-12-26T13:18:30Z".into(),
                    reply_to_message_id: Some("m2".into()),
                    reply_quote_preview: Some("Should I try a backup first?".into()),
                    run_id: Some("r2".into()),
                    agent_label: None,
                    agent_color: None,
                    provider: None,
                    model: None,
                    target_agent_label: Some("Agent 1".into()),
                    execution_summary: None,
                },
            ],
        };
        let md = format_thread_markdown(&thread);
        assert!(md.starts_with("# Repair Ubuntu on WSL"));
        assert!(md.contains("### Assistant (Agent 1 · codex)"));
        assert!(md.contains("### User (→ @Agent 1)"));
        assert!(md.contains("> Should I try a backup first?"));
        assert!(md.contains("No backup. Please keep Docker Desktop running."));
    }

    #[test]
    fn activity_filter_matches_run_id_and_category_cleanly() {
        use crate::theme::ActivityFilterKind;

        let mcp_ok = McpActivityRecord {
            id: "a1".into(),
            tool: "desktop_screenshot".into(),
            label: "Captured screen".into(),
            args_summary: r#"{"format":"png"}"#.into(),
            status: McpActivityStatus::Completed,
            timestamp: "2026-12-26T13:17:01Z".into(),
            duration_ms: Some(120),
            error: None,
            action: None,
            action_meta: None,
            run_id: Some("run-A".into()),
            result_summary: Some("1920x1080".into()),
            agent_label: Some("Agent 1".into()),
            agent_color: Some("#22c55e".into()),
        };
        let mcp_err = McpActivityRecord {
            id: "a2".into(),
            tool: "desktop_click".into(),
            label: "Blocked click".into(),
            args_summary: r#"{"x":10,"y":10}"#.into(),
            status: McpActivityStatus::Error,
            timestamp: "2026-12-26T13:17:02Z".into(),
            duration_ms: Some(15),
            error: Some("Protected zone".into()),
            action: None,
            action_meta: None,
            run_id: Some("run-B".into()),
            result_summary: None,
            agent_label: Some("Agent 2".into()),
            agent_color: Some("#38bdf8".into()),
        };
        let run_a = AgentRunState {
            run_id: "run-A".into(),
            session_id: "s1".into(),
            goal: "Check WSL".into(),
            provider: ProviderId::Anthropic,
            model: "claude".into(),
            autonomy_mode: AutonomyMode::Autonomous,
            status: AgentRunStatus::Completed,
            started_at: "2026-12-26T13:17:00Z".into(),
            ended_at: Some("2026-12-26T13:17:05Z".into()),
            max_steps: 10,
            steps: vec![mk_step(AgentStepStatus::Completed, Some("Checking"), None)],
            pending_approval_step_id: None,
            final_summary: Some("Done".into()),
            error: None,
            parent_run_id: None,
            agent_label: Some("Agent 1".into()),
            agent_color: Some("#22c55e".into()),
            workspace_region: None,
            workspace_region_name: None,
            target_window: None,
            stale_retries: 0,
            thread_id: None,
            user_message_id: None,
            assistant_message_id: None,
            reply_to_message_id: None,
            tool_call_count: 1,
        };

        let mcps = [mcp_ok, mcp_err];
        let all_entries = activity_view::collect_activity_entries(
            &mcps,
            &[&run_a],
            None,
            ActivityFilterKind::All,
        );
        assert_eq!(all_entries.len(), 3);

        let only_run_a = activity_view::collect_activity_entries(
            &mcps,
            &[&run_a],
            Some("run-A"),
            ActivityFilterKind::All,
        );
        assert_eq!(only_run_a.len(), 2);

        let only_errors = activity_view::collect_activity_entries(
            &mcps,
            &[&run_a],
            None,
            ActivityFilterKind::Errors,
        );
        assert_eq!(only_errors.len(), 1);

        let only_steps = activity_view::collect_activity_entries(
            &mcps,
            &[&run_a],
            None,
            ActivityFilterKind::Steps,
        );
        assert_eq!(only_steps.len(), 1);

        // Sort direction: descending (newest-first) for unfiltered global Activity stream,
        // ascending (chronological) when filtered to a specific execution run_id.
        let mut mcp_early = mcps[0].clone();
        mcp_early.id = "early".into();
        mcp_early.timestamp = "2026-12-26T13:17:01Z".into();
        let mut mcp_late = mcps[0].clone();
        mcp_late.id = "late".into();
        mcp_late.timestamp = "2026-12-26T13:17:09Z".into();
        let pair = [mcp_early, mcp_late];

        let global_desc = activity_view::collect_activity_entries(
            &pair,
            &[],
            None,
            ActivityFilterKind::Tools,
        );
        let global_ids: Vec<&str> = global_desc
            .iter()
            .filter_map(|e| match e {
                activity_view::ActivityEntry::McpTool(r) => Some(r.id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(global_ids, vec!["late", "early"]);

        let run_asc = activity_view::collect_activity_entries(
            &pair,
            &[],
            Some("run-A"),
            ActivityFilterKind::Tools,
        );
        let run_ids: Vec<&str> = run_asc
            .iter()
            .filter_map(|e| match e {
                activity_view::ActivityEntry::McpTool(r) => Some(r.id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(run_ids, vec!["early", "late"]);
    }

    #[test]
    fn short_model_display_and_error_only_thread_markdown_handle_edge_cases() {
        assert_eq!(short_model_display("harness:codex"), "Codex");
        assert_eq!(short_model_display("harness:claude"), "Claude");
        assert_eq!(short_model_display("claude-sonnet-4"), "claude-sonnet-4");
        assert_eq!(short_model_display("harness:"), "Harness");

        let err_thread = ConversationThread {
            id: "thr-err".into(),
            host_id: "h-1".into(),
            title: "Error Turn".into(),
            title_edited: false,
            created_at: "2026-12-26T13:17:00Z".into(),
            updated_at: "2026-12-26T13:17:05Z".into(),
            parent_thread_id: None,
            parent_message_id: None,
            parent_thread_title: None,
            archived: false,
            messages: vec![ThreadMessage {
                id: "m-err".into(),
                thread_id: "thr-err".into(),
                role: ThreadMessageRole::Assistant,
                content: String::new(),
                created_at: "2026-12-26T13:17:05Z".into(),
                reply_to_message_id: None,
                reply_quote_preview: None,
                run_id: Some("r-err".into()),
                agent_label: Some("Agent 1".into()),
                agent_color: None,
                provider: Some(ProviderId::Anthropic),
                model: Some("claude-sonnet-4".into()),
                target_agent_label: None,
                execution_summary: Some(RunExecutionSummary {
                    run_id: "r-err".into(),
                    status: AgentRunStatus::Error,
                    step_count: 1,
                    tool_call_count: 0,
                    duration_ms: Some(1_200),
                    error: Some("Rate limit exceeded".into()),
                }),
            }],
        };
        let md = format_thread_markdown(&err_thread);
        assert!(md.contains("### Assistant (Agent 1 · claude-sonnet-4)"));
        assert!(md.contains("**Error:** Rate limit exceeded"));
        assert!(!md.contains("\n\n\n\n"));
    }
}
