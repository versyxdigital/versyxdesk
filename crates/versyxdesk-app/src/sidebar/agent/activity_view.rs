use crate::assets::VersyxIcon;
use crate::markdown::{MarkdownVariant, render_markdown};
use crate::sidebar::agent::{
    distinct_step_output, format_duration_ms_localized, format_time_hhmm_localized,
    is_inspect_ui_step, is_semantic_ui_step, stable_hash_id,
};
use crate::state::VersyxDeskWorkbench;
use crate::theme::{self, ActivityFilterKind, AgentSubView};
use gpui::{
    Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::label::Label;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{ElementExt as _, Icon, IconName};
use versyxdesk_core::agent::runner::AGENT_RUNNER;
use versyxdesk_core::desktop::coop::sanitize_single_line_text;
use versyxdesk_core::i18n::{self, MsgKey, t, t_fmt};
use versyxdesk_core::types::{
    AgentRunState, AgentStepRecord, AgentStepStatus, McpActivityRecord, McpActivityStatus,
    SessionInfo,
};

pub enum ActivityEntry<'a> {
    McpTool(&'a McpActivityRecord),
    AgentStep {
        run: &'a AgentRunState,
        step: &'a AgentStepRecord,
    },
}

impl<'a> ActivityEntry<'a> {
    fn timestamp(&self) -> &'a str {
        match self {
            ActivityEntry::McpTool(r) => &r.timestamp,
            ActivityEntry::AgentStep { step, .. } => &step.timestamp,
        }
    }
}

/// Collects and filters live MCP tool calls and built-in agent execution steps, ordered newest-first
/// (or chronologically when filtered to a specific `run_id` so the user reads execution steps in order!).
pub fn collect_activity_entries<'a>(
    mcp_activities: &'a [McpActivityRecord],
    runs: &[&'a AgentRunState],
    filter_run_id: Option<&str>,
    filter_kind: ActivityFilterKind,
) -> Vec<ActivityEntry<'a>> {
    let mut entries: Vec<ActivityEntry<'a>> = Vec::new();

    if matches!(
        filter_kind,
        ActivityFilterKind::All | ActivityFilterKind::Tools | ActivityFilterKind::Errors
    ) {
        for rec in mcp_activities {
            if let Some(target_rid) = filter_run_id
                && rec.run_id.as_deref() != Some(target_rid)
            {
                continue;
            }
            if filter_kind == ActivityFilterKind::Errors
                && !matches!(
                    rec.status,
                    McpActivityStatus::Error | McpActivityStatus::Denied
                )
            {
                continue;
            }
            entries.push(ActivityEntry::McpTool(rec));
        }
    }

    if matches!(
        filter_kind,
        ActivityFilterKind::All | ActivityFilterKind::Steps | ActivityFilterKind::Errors
    ) {
        for run in runs {
            if let Some(target_rid) = filter_run_id
                && run.run_id != target_rid
            {
                continue;
            }
            for step in &run.steps {
                if filter_kind == ActivityFilterKind::Errors
                    && !matches!(
                        step.status,
                        AgentStepStatus::Error | AgentStepStatus::Denied
                    )
                {
                    continue;
                }
                entries.push(ActivityEntry::AgentStep { run, step });
            }
        }
    }

    // Chronological order when inspecting a single run (step 1 -> step N), newest-first in global stream.
    let ascending = filter_run_id.is_some();
    entries.sort_by(|a, b| {
        let ta = chrono::DateTime::parse_from_rfc3339(a.timestamp()).ok();
        let tb = chrono::DateTime::parse_from_rfc3339(b.timestamp()).ok();
        let ord = match (ta, tb) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        if ascending { ord } else { ord.reverse() }
    });

    entries
}

pub fn render_activity_view(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let filter_run_id = wb.activity_filter_run_id.as_deref();
    let is_executing = wb.is_activity_executing();

    // Gather all runs relevant to the active session (or the explicitly filtered run_id even across sessions).
    let active_sid = active_info.map(|i| i.id.as_str());
    let mut relevant_runs: Vec<&AgentRunState> = Vec::new();
    let mut seen_run_ids = std::collections::HashSet::new();
    for r in wb.active_runs.iter().chain(wb.run_history.iter()) {
        let matches = match (filter_run_id, active_sid) {
            (Some(frid), _) => r.run_id == frid,
            (None, Some(sid)) => r.session_id == sid,
            (None, None) => true,
        };
        if matches && seen_run_ids.insert(r.run_id.as_str()) {
            relevant_runs.push(r);
        }
    }

    let entries = collect_activity_entries(
        &wb.mcp_activities,
        &relevant_runs,
        filter_run_id,
        wb.activity_filter_kind,
    );
    let total_count = entries.len();

    let filtered_run_meta: Option<(String, String)> = filter_run_id.map(|frid| {
        if let Some(run) = wb
            .active_runs
            .iter()
            .chain(wb.run_history.iter())
            .find(|r| r.run_id == frid)
        {
            let lbl = run
                .agent_label
                .as_deref()
                .map(|s| sanitize_single_line_text(s, 20))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| t(lang, MsgKey::ViewportDefaultAgent).into_owned());
            let goal = sanitize_single_line_text(&run.goal, 44);
            (lbl, goal)
        } else {
            let short = sanitize_single_line_text(frid, 8);
            (
                t(lang, MsgKey::SidebarActivityExecFallback).into_owned(),
                t_fmt(
                    lang,
                    MsgKey::SidebarActivityRunFallback,
                    &[("id", short.as_str())],
                ),
            )
        }
    });
    let total_count_s = i18n::format_integer(lang.locale, total_count as u64);

    div()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        // ---------------- TOP FILTER HEADER ----------------
        .child(
            div()
                .w_full()
                .flex_none()
                .border_b_1()
                .border_color(theme::border_hairline())
                .px(px(12.))
                .py(px(8.))
                .flex()
                .flex_col()
                .gap(px(7.))
                // Optional Run Filter Chip (when opened from Chat's `✓ N steps · Xs ›`)
                .when_some(filtered_run_meta, |hdr, (agent_lbl, goal_preview)| {
                    hdr.child(
                        div()
                            .w_full()
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_elevated())
                            .border_1()
                            .border_color(theme::signal_live_border())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(10.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::signal_live_text())
                                            .child(t_fmt(
                                                lang,
                                                MsgKey::SidebarActivityFilteredHeader,
                                                &[
                                                    ("agent", agent_lbl.as_str()),
                                                    ("count", total_count_s.as_str()),
                                                ],
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::text_secondary())
                                            .child(goal_preview),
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
                                            .id("act-back-chat")
                                            .whitespace_nowrap()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(theme::bg_pill())
                                            .text_size(px(10.))
                                            .text_color(theme::text_primary())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.set_agent_sub_view(AgentSubView::Chat, cx);
                                            }))
                                            .child(
                                                t(lang, MsgKey::SidebarActivityBackChat)
                                                    .into_owned(),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("act-clear-filter")
                                            .whitespace_nowrap()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(theme::bg_input())
                                            .text_size(px(10.))
                                            .text_color(theme::text_muted())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.clear_activity_run_filter(cx);
                                            }))
                                            .child(
                                                t(lang, MsgKey::SidebarActivityShowAll)
                                                    .into_owned(),
                                            ),
                                    ),
                            ),
                    )
                })
                // Category Filter Pills + Executing Status
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(3.))
                                .child(activity_filter_pill(
                                    0,
                                    t(lang, MsgKey::SidebarActivityFilterAll).into_owned(),
                                    ActivityFilterKind::All,
                                    wb.activity_filter_kind,
                                    cx,
                                ))
                                .child(activity_filter_pill(
                                    1,
                                    t(lang, MsgKey::SidebarActivityFilterTools).into_owned(),
                                    ActivityFilterKind::Tools,
                                    wb.activity_filter_kind,
                                    cx,
                                ))
                                .child(activity_filter_pill(
                                    2,
                                    t(lang, MsgKey::SidebarActivityFilterSteps).into_owned(),
                                    ActivityFilterKind::Steps,
                                    wb.activity_filter_kind,
                                    cx,
                                ))
                                .child(activity_filter_pill(
                                    3,
                                    t(lang, MsgKey::SidebarActivityFilterErrors).into_owned(),
                                    ActivityFilterKind::Errors,
                                    wb.activity_filter_kind,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .when(is_executing, |r| {
                                    r.child(
                                        div()
                                            .flex_none()
                                            .size(px(6.))
                                            .rounded_full()
                                            .bg(theme::signal_live()),
                                    )
                                    .child(
                                        div()
                                            .whitespace_nowrap()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(10.))
                                            .text_color(theme::signal_live_text())
                                            .child(
                                                t(lang, MsgKey::SidebarActivityLiveBadge)
                                                    .into_owned(),
                                            ),
                                    )
                                })
                                .when(!is_executing, |r| {
                                    r.child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(10.))
                                            .text_color(theme::text_dim())
                                            .child(total_count_s.clone()),
                                    )
                                }),
                        ),
                ),
        )
        // ---------------- INDEPENDENT SCROLLABLE EXECUTION FEED ----------------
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
                        .id("agent-activity-scroll")
                        .size_full()
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .track_scroll(&wb.agent_activity_scroll)
                        .child(
                            div()
                                .w_full()
                                .p(px(12.))
                                .flex()
                                .flex_col()
                                .gap(px(7.))
                                .when(entries.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .py(px(36.))
                                            .px(px(12.))
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                Icon::new(VersyxIcon::Activity)
                                                    .size(px(18.))
                                                    .text_color(theme::text_dim()),
                                            )
                                            .child(
                                                div()
                                                    .text_center()
                                                    .text_size(px(theme::TEXT_SM))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_secondary())
                                                    .child(
                                                        t(
                                                            lang,
                                                            if filter_run_id.is_some() {
                                                                MsgKey::SidebarActivityEmptyRun
                                                            } else {
                                                                MsgKey::SidebarActivityEmptyGlobal
                                                            },
                                                        )
                                                        .into_owned(),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_center()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_dim())
                                                    .child(
                                                        t(lang, MsgKey::SidebarActivityEmptyHint)
                                                            .into_owned(),
                                                    ),
                                            ),
                                    )
                                })
                                .children(entries.into_iter().enumerate().map(|(ix, entry)| {
                                    match entry {
                                        ActivityEntry::McpTool(rec) => {
                                            render_mcp_activity_row(wb, ix, rec, cx)
                                                .into_any_element()
                                        }
                                        ActivityEntry::AgentStep { run, step } => {
                                            render_agent_step_row(wb, ix, run, step, cx)
                                                .into_any_element()
                                        }
                                    }
                                })),
                        )
                        .contain_text_selection("agent-activity-feed"),
                )
                .vertical_scrollbar(&wb.agent_activity_scroll),
        )
}

fn activity_filter_pill(
    ix: usize,
    label: String,
    kind: ActivityFilterKind,
    current: ActivityFilterKind,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = kind == current;
    div()
        .id(("act-flt", ix))
        .whitespace_nowrap()
        .px(px(7.))
        .py(px(2.5))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active {
            theme::bg_selected()
        } else {
            rgba(0x00000000).into()
        })
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if active {
            theme::text_white()
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .hover(|s| {
            if active {
                s
            } else {
                s.bg(theme::bg_hover()).text_color(theme::text_primary())
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.activity_filter_kind = kind;
            cx.notify();
        }))
        .child(label)
}

fn render_mcp_activity_row(
    wb: &VersyxDeskWorkbench,
    ix: usize,
    rec: &McpActivityRecord,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let lang = wb.resolved_language;
    let key = format!("mcp:{}", rec.id);
    let key_hash = stable_hash_id(&key);
    let is_wait = rec.status == McpActivityStatus::AwaitingApproval;
    let is_err = matches!(
        rec.status,
        McpActivityStatus::Error | McpActivityStatus::Denied
    );
    let default_open = is_err;
    let expanded = if wb.expanded_activity_ids.contains(&key) {
        !default_open
    } else {
        default_open
    };
    let tool_clean = sanitize_single_line_text(&rec.tool, 48);
    let label_clean = sanitize_single_line_text(&rec.label, 180);
    let is_mcp_uia = matches!(
        rec.tool.as_str(),
        "desktop_inspect_ui" | "desktop_click_element" | "desktop_type_element"
    );
    let (status_txt, status_col) = match rec.status {
        McpActivityStatus::AwaitingApproval => (
            t(lang, MsgKey::SidebarActivityStatusAwaiting).into_owned(),
            theme::amber_300(),
        ),
        McpActivityStatus::Running => (
            t(lang, MsgKey::SidebarActivityStatusRunning).into_owned(),
            theme::signal_live(),
        ),
        McpActivityStatus::Completed => (
            t(lang, MsgKey::SidebarActivityStatusOk).into_owned(),
            theme::signal_live_text(),
        ),
        McpActivityStatus::Denied => (
            t(lang, MsgKey::SidebarActivityStatusDenied).into_owned(),
            theme::rose_300(),
        ),
        McpActivityStatus::Error => (
            t(lang, MsgKey::SidebarActivityStatusError).into_owned(),
            theme::rose_300(),
        ),
    };
    let agent_lbl = rec
        .agent_label
        .as_deref()
        .map(|s| sanitize_single_line_text(s, 22))
        .filter(|s| !s.is_empty());
    let agent_dot = theme::agent_color_hsla(rec.agent_color.as_deref(), 0xff);
    let dur_txt = rec
        .duration_ms
        .map(|ms| format_duration_ms_localized(ms, lang));
    let ts_txt = format_time_hhmm_localized(&rec.timestamp, lang);
    let key_toggle = key.clone();
    let aid_ok = rec.id.clone();
    let aid_no = rec.id.clone();
    let args_pretty = if expanded {
        let trimmed = rec.args_summary.trim();
        if trimmed.is_empty() || trimmed == "{}" {
            None
        } else {
            Some(trimmed.to_string())
        }
    } else {
        None
    };
    let result_summary = rec
        .result_summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let error_txt = rec
        .error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    div()
        .w_full()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_card())
        .border_1()
        .border_color(if is_wait {
            theme::amber_border()
        } else if is_err {
            theme::rose_border()
        } else {
            theme::border_subtle()
        })
        .px(px(9.))
        .py(px(7.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .id(("act-mcp-hdr", key_hash.wrapping_add(ix)))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_activity_item_expanded(key_toggle.clone(), cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            Icon::new(if expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .size(px(11.5))
                            .flex_none()
                            .text_color(theme::text_dim()),
                        )
                        .when(is_mcp_uia, |row| {
                            row.child(
                                Icon::new(VersyxIcon::ScanSearch)
                                    .size(px(11.5))
                                    .flex_none()
                                    .text_color(theme::signal_live_text()),
                            )
                        })
                        .when_some(agent_lbl, |row, lbl| {
                            row.child(
                                div()
                                    .flex_none()
                                    .max_w(px(86.))
                                    .px(px(4.))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .items_center()
                                    .gap(px(3.5))
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(px(4.5))
                                            .rounded_full()
                                            .bg(agent_dot),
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
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(tool_clean),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .when_some(dur_txt, |r, d| {
                            r.child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.))
                                    .text_color(theme::text_dim())
                                    .child(d),
                            )
                        })
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.))
                                .text_color(status_col)
                                .child(status_txt),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .pl(px(16.))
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
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_secondary())
                        .child(label_clean),
                )
                .when(!ts_txt.is_empty(), |r| {
                    r.child(
                        div()
                            .flex_none()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(10.))
                            .text_color(theme::text_dim())
                            .child(ts_txt),
                    )
                }),
        )
        // Expanded Arguments / Result / Error
        .when(expanded, |card| {
            card.child(
                div()
                    .w_full()
                    .pt(px(5.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .when_some(args_pretty, |body, json_str| {
                        body.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(9.5))
                                        .text_color(theme::text_dim())
                                        .child(
                                            t(lang, MsgKey::SidebarActivitySectionArgs)
                                                .into_owned(),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(theme::bg_input())
                                        .p(px(6.))
                                        .cursor_text()
                                        .child(
                                            Label::new(json_str)
                                                .id(("act-mcp-args", key_hash))
                                                .selectable(true)
                                                .w_full()
                                                .min_w_0()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(10.5))
                                                .line_height(px(15.))
                                                .text_color(theme::text_secondary()),
                                        ),
                                ),
                        )
                    })
                    .when_some(result_summary, |body, res| {
                        body.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(9.5))
                                        .text_color(theme::text_dim())
                                        .child(
                                            t(lang, MsgKey::SidebarActivitySectionResult)
                                                .into_owned(),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_primary())
                                        .child(res),
                                ),
                        )
                    })
                    .when_some(error_txt.clone(), |body, err| {
                        body.child(
                            div()
                                .w_full()
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::rose_bg())
                                .border_1()
                                .border_color(theme::rose_border())
                                .p(px(6.))
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::rose_200())
                                .child(err),
                        )
                    }),
            )
        })
        // Inline Approve / Deny when awaiting MCP approval
        .when(is_wait, |card| {
            card.child(
                div()
                    .pt(px(3.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .id(("act-mcp-ok", key_hash))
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
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(ref s) = this.active_session {
                                    let _ = s.resolve_mcp_approval(&aid_ok, true);
                                    this.refresh_all_snapshots(cx);
                                }
                            }))
                            .child(t(lang, MsgKey::CommonApprove).into_owned()),
                    )
                    .child(
                        div()
                            .id(("act-mcp-no", key_hash))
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
                                s.bg(rgba(0xef444438)).text_color(theme::rose_200())
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(ref s) = this.active_session {
                                    let _ = s.resolve_mcp_approval(&aid_no, false);
                                    this.refresh_all_snapshots(cx);
                                }
                            }))
                            .child(t(lang, MsgKey::CommonDeny).into_owned()),
                    ),
            )
        })
}

fn render_agent_step_row(
    wb: &VersyxDeskWorkbench,
    ix: usize,
    run: &AgentRunState,
    step: &AgentStepRecord,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let lang = wb.resolved_language;
    let key = format!("step:{}:{}", run.run_id, step.id);
    let key_hash = stable_hash_id(&key);
    let thought_text = step
        .thought
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let output_text = distinct_step_output(step, run.final_summary.as_deref());
    let error_text = step
        .error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let has_details = thought_text.is_some() || output_text.is_some() || error_text.is_some();
    let default_open = matches!(
        step.status,
        AgentStepStatus::Error | AgentStepStatus::AwaitingApproval
    );
    let expanded = if wb.expanded_activity_ids.contains(&key) {
        !default_open
    } else {
        default_open
    };

    let step_fallback = match step.status {
        AgentStepStatus::Thinking => t(lang, MsgKey::SidebarActivityStepObserving),
        _ => t(lang, MsgKey::SidebarActivityStepFallback),
    };
    let step_action = sanitize_single_line_text(
        step.action_summary.as_deref().unwrap_or(step_fallback.as_ref()),
        180,
    );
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
    let dur_label = step
        .duration_ms
        .map(|ms| format_duration_ms_localized(ms, lang));
    let agent_lbl = run
        .agent_label
        .as_deref()
        .map(|s| sanitize_single_line_text(s, 20))
        .filter(|s| !s.is_empty());
    let agent_dot = theme::agent_color_hsla(run.agent_color.as_deref(), 0xff);
    let is_awaiting = step.status == AgentStepStatus::AwaitingApproval;
    let key_toggle = key.clone();
    let approve_step_id = step.id.clone();
    let deny_step_id = step.id.clone();

    div()
        .w_full()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_card())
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
        .child(
            div()
                .id(("act-step-hdr", key_hash.wrapping_add(ix)))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .when(has_details, |hdr| {
                    hdr.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_activity_item_expanded(key_toggle.clone(), cx);
                    }))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(if is_inspect_ui && step.status == AgentStepStatus::Completed {
                            Icon::new(VersyxIcon::ScanSearch)
                                .size(px(12.))
                                .flex_none()
                                .text_color(theme::signal_live_text())
                                .into_any_element()
                        } else {
                            Icon::new(status_icon)
                                .size(px(12.))
                                .flex_none()
                                .text_color(status_color)
                                .into_any_element()
                        })
                        .child(
                            div()
                                .flex_none()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.))
                                .text_color(theme::text_dim())
                                .child(format!("#{}", step.step_number)),
                        )
                        .when_some(agent_lbl, |row, lbl| {
                            row.child(
                                div()
                                    .flex_none()
                                    .max_w(px(80.))
                                    .px(px(4.))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .items_center()
                                    .gap(px(3.5))
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(px(4.5))
                                            .rounded_full()
                                            .bg(agent_dot),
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
                        .when(is_semantic_ui, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .px(px(4.))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_hairline())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(9.5))
                                    .text_color(theme::text_secondary())
                                    .child(t(lang, MsgKey::SidebarActivityBadgeUi).into_owned()),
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
                                .child(step_action),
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
                                    .text_size(px(10.))
                                    .text_color(theme::text_dim())
                                    .child(d),
                            )
                        })
                        .when(has_details, |r| {
                            r.child(
                                Icon::new(if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .size(px(11.5))
                                .text_color(theme::text_dim()),
                            )
                        }),
                ),
        )
        .when(has_details && expanded, |card| {
            card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .pt(px(5.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .when_some(thought_text, |body, thought| {
                        body.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(9.5))
                                        .text_color(theme::text_dim())
                                        .child(
                                            t(lang, MsgKey::SidebarActivitySectionReasoning)
                                                .into_owned(),
                                        ),
                                )
                                .child(render_markdown(
                                    key_hash.wrapping_add(1),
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
                                .gap(px(2.))
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(9.5))
                                        .text_color(theme::text_dim())
                                        .child(
                                            t(lang, MsgKey::SidebarActivitySectionOutput)
                                                .into_owned(),
                                        ),
                                )
                                .child(render_markdown(
                                    key_hash.wrapping_add(2),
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
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::rose_bg())
                                .border_1()
                                .border_color(theme::rose_border())
                                .p(px(6.))
                                .cursor_text()
                                .child(
                                    Label::new(err.to_string())
                                        .id(("act-step-err", key_hash))
                                        .selectable(true)
                                        .w_full()
                                        .min_w_0()
                                        .text_size(px(theme::TEXT_XS))
                                        .line_height(px(17.))
                                        .text_color(theme::rose_200()),
                                ),
                        )
                    }),
            )
        })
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
                            .id(("act-step-ok", key_hash))
                            .flex_1()
                            .py(px(4.5))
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
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                AGENT_RUNNER.resolve_approval(&approve_step_id, true);
                                this.refresh_all_snapshots(cx);
                            }))
                            .child(t(lang, MsgKey::CommonApprove).into_owned()),
                    )
                    .child(
                        div()
                            .id(("act-step-no", key_hash))
                            .flex_1()
                            .py(px(4.5))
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
                                s.bg(rgba(0xef444438)).text_color(theme::rose_200())
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                AGENT_RUNNER.resolve_approval(&deny_step_id, false);
                                this.refresh_all_snapshots(cx);
                            }))
                            .child(t(lang, MsgKey::SidebarActivitySkip).into_owned()),
                    ),
            )
        })
}
