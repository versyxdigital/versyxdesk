use crate::assets::VersyxIcon;
use crate::sidebar::agent::{
    describe_run_scope_badge_localized, format_roster_agent_status_localized, stable_hash_id,
};
use crate::state::{CoAgentScopeDraft, VersyxDeskWorkbench};
use crate::theme;
use gpui::{
    Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};
use versyxdesk_core::desktop::coop::sanitize_single_line_text;
use versyxdesk_core::i18n::{self, MsgKey, ResolvedLanguage, t, t_fmt};
use versyxdesk_core::types::{
    AgentRunState, AgentRunStatus, CoopBoardKind, SessionInfo, SessionLeaseSnapshot,
};

pub fn render_board_view(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    session_live_runs: &[&AgentRunState],
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let Some(info) = active_info else {
        return div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p(px(24.))
            .gap(px(8.))
            .child(
                Icon::new(VersyxIcon::LayoutGrid)
                    .size(px(20.))
                    .text_color(theme::text_dim()),
            )
            .child(
                div()
                    .text_size(px(theme::TEXT_SM))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::text_secondary())
                    .child(t(lang, MsgKey::SidebarBoardTitle).into_owned()),
            )
            .child(
                div()
                    .max_w(px(260.))
                    .text_center()
                    .text_size(px(theme::TEXT_XS))
                    .line_height(px(18.))
                    .text_color(theme::text_dim())
                    .child(t(lang, MsgKey::SidebarBoardDisconnectedHint).into_owned()),
            )
            .into_any_element();
    };

    let live_count = session_live_runs.len();
    let max_agents = wb.max_agents_per_session() as usize;
    let coop_snap = wb.session_coop_snapshot.as_ref();
    let lease = coop_snap.map(|c| &c.lease);
    let claims = coop_snap.map(|c| c.board.claims.as_slice()).unwrap_or(&[]);
    let notes = coop_snap.map(|c| c.board.notes.as_slice()).unwrap_or(&[]);
    let peer_actions = coop_snap
        .map(|c| c.board.recent_peer_actions.as_slice())
        .unwrap_or(&[]);
    let board_has_content = !claims.is_empty() || !notes.is_empty() || !peer_actions.is_empty();

    div()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        // ---------------- TOP ROSTER & LEASE HEADER ----------------
        .child(render_session_roster_header(
            wb,
            session_live_runs,
            max_agents,
            lease,
            board_has_content,
            cx,
        ))
        // ---------------- INDEPENDENT SCROLLABLE BOARD BODY ----------------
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
                        .id("agent-board-scroll")
                        .size_full()
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .track_scroll(&wb.agent_board_scroll)
                        .child(
                            div()
                                .w_full()
                                .p(px(12.))
                                .flex()
                                .flex_col()
                                .gap(px(12.))
                                // Inline Add Co-Agent Composer
                                .when(wb.co_agent_composer_open, |col| {
                                    col.child(render_co_agent_composer(
                                        wb,
                                        info,
                                        live_count,
                                        max_agents,
                                        window,
                                        cx,
                                    ))
                                })
                                // Active Input Lease & FIFO Waiters Card
                                .when_some(
                                    lease.filter(|l| l.active.is_some() || !l.waiters.is_empty()),
                                    |col, l| col.child(render_lease_card(l, lang)),
                                )
                                // Active Claims
                                .when(!claims.is_empty(), |col| {
                                    let claims_cnt =
                                        i18n::format_integer(lang.locale, claims.len() as u64);
                                    col.child(
                                        div()
                                            .w_full()
                                            .rounded(px(theme::RADIUS_MD))
                                            .bg(theme::bg_card())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .p(px(10.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::text_muted())
                                                    .child(t_fmt(
                                                        lang,
                                                        MsgKey::SidebarBoardActiveClaims,
                                                        &[("count", claims_cnt.as_str())],
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap(px(5.))
                                                    .children(claims.iter().map(|cl| {
                                                        let dot = theme::agent_color_hsla(
                                                            Some(cl.agent_color.as_str()),
                                                            0xff,
                                                        );
                                                        let author = sanitize_single_line_text(
                                                            &cl.agent_label,
                                                            20,
                                                        );
                                                        let target = sanitize_single_line_text(
                                                            &cl.target_key,
                                                            30,
                                                        );
                                                        div()
                                                            .max_w(px(240.))
                                                            .px(px(6.))
                                                            .py(px(2.5))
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
                                                                    .bg(dot),
                                                            )
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(10.))
                                                                    .text_color(
                                                                        theme::text_primary(),
                                                                    )
                                                                    .child(format!(
                                                                        "{author} → {target}"
                                                                    )),
                                                            )
                                                    })),
                                            ),
                                    )
                                })
                                // Shared Notes Feed
                                .when(!notes.is_empty(), |col| {
                                    let notes_cnt =
                                        i18n::format_integer(lang.locale, notes.len() as u64);
                                    col.child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .flex_col()
                                            .gap(px(5.))
                                            .child(
                                                div()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::text_muted())
                                                    .child(t_fmt(
                                                        lang,
                                                        MsgKey::SidebarBoardSharedNotes,
                                                        &[("count", notes_cnt.as_str())],
                                                    )),
                                            )
                                            .children(notes.iter().map(|entry| {
                                                let dot = theme::agent_color_hsla(
                                                    Some(entry.author_color.as_str()),
                                                    0xff,
                                                );
                                                let author = sanitize_single_line_text(
                                                    &entry.author_label,
                                                    20,
                                                );
                                                let msg =
                                                    sanitize_single_line_text(&entry.message, 240);
                                                let (kind_tag, kind_col) = match entry.kind {
                                                    CoopBoardKind::Operator => (
                                                        t(lang, MsgKey::SidebarBoardKindOperator)
                                                            .into_owned(),
                                                        theme::amber_200(),
                                                    ),
                                                    CoopBoardKind::Claim => (
                                                        t(lang, MsgKey::SidebarBoardKindClaim)
                                                            .into_owned(),
                                                        theme::sky_200(),
                                                    ),
                                                    CoopBoardKind::Done => (
                                                        t(lang, MsgKey::SidebarBoardKindDone)
                                                            .into_owned(),
                                                        theme::signal_live_text(),
                                                    ),
                                                    CoopBoardKind::Note => (
                                                        t(lang, MsgKey::SidebarBoardKindNote)
                                                            .into_owned(),
                                                        theme::text_muted(),
                                                    ),
                                                };
                                                let target_str = entry
                                                    .target
                                                    .as_deref()
                                                    .map(|t| sanitize_single_line_text(t, 28))
                                                    .filter(|t| !t.is_empty());

                                                div()
                                                    .w_full()
                                                    .px(px(8.))
                                                    .py(px(6.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::bg_card())
                                                    .border_1()
                                                    .border_color(
                                                        if entry.kind == CoopBoardKind::Operator {
                                                            theme::amber_border()
                                                        } else {
                                                            theme::border_subtle()
                                                        },
                                                    )
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(3.))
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
                                                                    .gap(px(5.))
                                                                    .child(
                                                                        div()
                                                                            .flex_none()
                                                                            .size(px(5.5))
                                                                            .rounded_full()
                                                                            .bg(dot),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .min_w_0()
                                                                            .truncate()
                                                                            .text_size(px(
                                                                                theme::TEXT_XS,
                                                                            ))
                                                                            .font_weight(
                                                                                gpui::FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(
                                                                                theme::text_primary(),
                                                                            )
                                                                            .child(author),
                                                                    )
                                                                    .when_some(
                                                                        target_str,
                                                                        |row, tgt| {
                                                                            row.child(
                                                                                div()
                                                                                    .flex_none()
                                                                                    .max_w(px(120.))
                                                                                    .truncate()
                                                                                    .font_family(
                                                                                        theme::MONO_FONT,
                                                                                    )
                                                                                    .text_size(px(9.5))
                                                                                    .text_color(
                                                                                        theme::text_dim(),
                                                                                    )
                                                                                    .child(format!(
                                                                                        "[{tgt}]"
                                                                                    )),
                                                                            )
                                                                        },
                                                                    ),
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
                                            })),
                                    )
                                })
                                // Recent Peer Actions
                                .when(!peer_actions.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .rounded(px(theme::RADIUS_MD))
                                            .bg(theme::bg_card())
                                            .border_1()
                                            .border_color(theme::border_subtle())
                                            .p(px(9.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.))
                                            .child(
                                                div()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(9.5))
                                                    .text_color(theme::text_dim())
                                                    .child(
                                                        t(lang, MsgKey::SidebarBoardRecentPeerActions)
                                                            .into_owned(),
                                                    ),
                                            )
                                            .children(peer_actions.iter().rev().take(10).map(
                                                |line| {
                                                    let clean = sanitize_single_line_text(line, 180);
                                                    div()
                                                        .w_full()
                                                        .truncate()
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(10.5))
                                                        .text_color(theme::text_dim())
                                                        .child(format!("· {clean}"))
                                                },
                                            )),
                                    )
                                })
                                // Empty board guidance when no active claims/notes/composer
                                .when(!wb.co_agent_composer_open && !board_has_content && live_count == 0, |col| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .py(px(28.))
                                            .px(px(10.))
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .text_size(px(theme::TEXT_SM))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_secondary())
                                                    .child(t(lang, MsgKey::SidebarBoardEmptyTitle).into_owned()),
                                            )
                                            .child(
                                                div()
                                                    .max_w(px(280.))
                                                    .text_center()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .line_height(px(18.))
                                                    .text_color(theme::text_dim())
                                                    .child(t(lang, MsgKey::SidebarBoardEmptyHint).into_owned()),
                                            ),
                                    )
                                }),
                        ),
                )
                .vertical_scrollbar(&wb.agent_board_scroll),
        )
        // ---------------- ANCHORED OPERATOR STEER INPUT ----------------
        .child(
            div()
                .w_full()
                .flex_none()
                .bg(theme::bg_composer())
                .border_t_1()
                .border_color(theme::border_hairline())
                .px(px(12.))
                .py(px(9.))
                .flex()
                .items_center()
                .gap(px(6.))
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
                        .whitespace_nowrap()
                        .h(px(30.))
                        .px(px(10.))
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
                        .child(t(lang, MsgKey::SidebarBoardSteerBtn).into_owned()),
                ),
        )
        .into_any_element()
}

fn render_lease_card(
    lease: &SessionLeaseSnapshot,
    lang: ResolvedLanguage,
) -> impl IntoElement + use<> {
    let epoch_s = i18n::format_integer(lang.locale, lease.input_epoch);
    div()
        .w_full()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(10.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(10.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::text_muted())
                .child(t_fmt(
                    lang,
                    MsgKey::SidebarBoardLeaseEpoch,
                    &[("epoch", epoch_s.as_str())],
                )),
        )
        .when_some(lease.active.as_ref(), |col, active| {
            let dot = theme::agent_color_hsla(Some(active.agent_color.as_str()), 0xff);
            let lbl = sanitize_single_line_text(&active.agent_label, 24);
            let act = sanitize_single_line_text(&active.action_summary, 60);
            col.child(
                div()
                    .w_full()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::signal_live_bg())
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
                            .items_center()
                            .gap(px(5.))
                            .child(div().flex_none().size(px(6.)).rounded_full().bg(dot))
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text_white())
                                    .child(lbl),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.5))
                                    .text_color(theme::signal_live_text())
                                    .child(act),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(9.5))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::signal_live_text())
                            .child(t(lang, MsgKey::CommonActive).into_owned()),
                    ),
            )
        })
        .when(!lease.waiters.is_empty(), |col| {
            col.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .children(lease.waiters.iter().enumerate().map(|(ix, w)| {
                        let dot = theme::agent_color_hsla(Some(w.agent_color.as_str()), 0xff);
                        let lbl = sanitize_single_line_text(&w.agent_label, 22);
                        let act = sanitize_single_line_text(&w.action_summary, 48);
                        div()
                            .w_full()
                            .px(px(7.))
                            .py(px(3.5))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(theme::bg_input())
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
                                            .child(format!("#{}", ix + 1)),
                                    )
                                    .child(div().flex_none().size(px(5.)).rounded_full().bg(dot))
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(11.))
                                            .text_color(theme::text_primary())
                                            .child(lbl),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(10.))
                                            .text_color(theme::text_dim())
                                            .child(act),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(9.5))
                                    .text_color(theme::text_dim())
                                    .child(t(lang, MsgKey::SidebarBoardQueued).into_owned()),
                            )
                    })),
            )
        })
}

fn render_session_roster_header(
    wb: &VersyxDeskWorkbench,
    session_live_runs: &[&AgentRunState],
    max_agents: usize,
    lease: Option<&SessionLeaseSnapshot>,
    board_has_content: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let lang = wb.resolved_language;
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
                .map(|s| sanitize_single_line_text(s, 22))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| t(lang, MsgKey::ViewportDefaultAgent).into_owned());
            let scope = describe_run_scope_badge_localized(run, lang);
            let status = format_roster_agent_status_localized(run, lease, lang);
            let is_approval = run.status == AgentRunStatus::AwaitingApproval;
            let is_lease = !is_approval
                && run.status != AgentRunStatus::Paused
                && lease
                    .and_then(|l| l.active.as_ref())
                    .is_some_and(|a| a.holder_id == run.run_id);
            let dot_col = theme::agent_color_hsla(run.agent_color.as_deref(), 0xff);
            let border_col = if is_selected {
                theme::agent_color_hsla(run.agent_color.as_deref(), 0xcc)
            } else if is_approval {
                theme::amber_border()
            } else if is_lease {
                theme::signal_live_border()
            } else {
                theme::border_subtle()
            };
            let status_col = if is_approval {
                theme::amber_300()
            } else if is_lease {
                theme::signal_live_text()
            } else {
                theme::text_dim()
            };

            div()
                .id(("roster-pill", key))
                .max_w(px(260.))
                .px(px(6.))
                .py(px(3.))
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
                .when_some(scope, |p, sc| {
                    p.child(
                        div()
                            .max_w(px(90.))
                            .truncate()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(9.5))
                            .text_color(theme::text_dim())
                            .child(sc),
                    )
                })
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
        .flex_none()
        .border_b_1()
        .border_color(theme::border_hairline())
        .px(px(12.))
        .py(px(8.))
        .flex()
        .flex_col()
        .gap(px(6.))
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
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(if live_count > 0 {
                            theme::text_primary()
                        } else {
                            theme::text_muted()
                        })
                        .child({
                            let live_s = live_count.to_string();
                            let max_s = max_agents.to_string();
                            t_fmt(
                                lang,
                                MsgKey::SidebarBoardTeamCount,
                                &[("live", live_s.as_str()), ("max", max_s.as_str())],
                            )
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.))
                        .when(board_has_content, |row| {
                            row.child(
                                div()
                                    .id("coop-board-clear")
                                    .whitespace_nowrap()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .text_size(px(10.))
                                    .text_color(theme::text_muted())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_coop_board(window, cx);
                                    }))
                                    .child(t(lang, MsgKey::SidebarBoardClearBoard).into_owned()),
                            )
                        })
                        .when(live_count >= 1, |row| {
                            let sid_stop = active_sid.clone();
                            row.child(
                                div()
                                    .id("roster-stop-all")
                                    .whitespace_nowrap()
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
                                    .child(
                                        t(
                                            lang,
                                            if live_count > 1 {
                                                MsgKey::SidebarBoardStopAll
                                            } else {
                                                MsgKey::SidebarBoardStop
                                            },
                                        )
                                        .into_owned(),
                                    ),
                            )
                        })
                        .when(max_agents > 1, |row| {
                            row.child(
                                div()
                                    .id("roster-add-coagent")
                                    .whitespace_nowrap()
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
                                    .child(
                                        t(
                                            lang,
                                            if composer_open {
                                                MsgKey::CommonClose
                                            } else {
                                                MsgKey::SidebarBoardAddCoAgent
                                            },
                                        )
                                        .into_owned(),
                                    ),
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
    let lang = wb.resolved_language;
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
                .child(t_fmt(
                    lang,
                    MsgKey::SidebarAgentScopeRegion,
                    &[("name", display.as_str())],
                ))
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
                            t_fmt(
                                lang,
                                MsgKey::SidebarBoardMinWindow,
                                &[("label", label.as_str())],
                            )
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
                        .min_w_0()
                        .truncate()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::text_white())
                        .child({
                            let live_s = live_count.to_string();
                            let max_s = max_agents.to_string();
                            t_fmt(
                                lang,
                                MsgKey::SidebarBoardSpawnTitle,
                                &[("live", live_s.as_str()), ("max", max_s.as_str())],
                            )
                        }),
                )
                .child(
                    div()
                        .id("co-close-btn")
                        .flex_none()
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
                        .child(t(lang, MsgKey::SidebarBoardSpawnRoleLabel).into_owned()),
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
                        .gap(px(6.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.))
                                .text_color(theme::text_muted())
                                .child(t(lang, MsgKey::SidebarBoardSpawnScopeLabel).into_owned()),
                        )
                        .when(win_supported, |row| {
                            row.child(
                                div()
                                    .id("co-refresh-wins")
                                    .flex_none()
                                    .whitespace_nowrap()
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
                                    .child(
                                        t(
                                            lang,
                                            if wb.session_windows_loading {
                                                MsgKey::ModalHostNearbyScanning
                                            } else {
                                                MsgKey::SidebarBoardSpawnRefreshWins
                                            },
                                        )
                                        .into_owned(),
                                    ),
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
                                .whitespace_nowrap()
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
                                .child(
                                    t(lang, MsgKey::SidebarBoardSpawnFullDesktop).into_owned(),
                                ),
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
                            .child(t(lang, MsgKey::SidebarBoardSpawnWinRequires).into_owned()),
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
                        .child(t(lang, MsgKey::SidebarBoardSpawnGoalLabel).into_owned()),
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
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(theme::text_dim())
                        .child(t(lang, MsgKey::SidebarBoardSpawnHint).into_owned()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .id("co-cancel-btn")
                                .whitespace_nowrap()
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
                                .child(t(lang, MsgKey::CommonCancel).into_owned()),
                        )
                        .child(
                            div()
                                .id("co-spawn-submit")
                                .whitespace_nowrap()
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
                                .child(t(lang, MsgKey::SidebarBoardSpawnSubmit).into_owned()),
                        ),
                ),
        )
}
