use crate::sidebar::agent::stable_hash_id;
use crate::state::{
    PlaybookEditorKind, PlaybookRecordingState, PlaybookScopeFilter, RecorderUiMode,
    VersyxDeskWorkbench,
};
use crate::theme;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};
use versyxdesk_core::desktop::coop::sanitize_single_line_text;
use versyxdesk_core::fleet::MAX_FLEET_TARGETS;
use versyxdesk_core::i18n::{self, MsgKey};
use versyxdesk_core::playbooks::localize_builtin_playbook_display;
use versyxdesk_core::recorder::RecordedStepKind;
use versyxdesk_core::types::{
    FleetDispatchRun, FleetDispatchStatus, FleetTargetState, Playbook, PlaybookKind, SessionInfo,
};

pub fn filter_visible_playbooks<'a>(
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

pub fn render_playbooks_view(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let active_host_id = active_info.map(|i| i.host_id.as_str());
    let saved_active_host_id = wb.active_saved_host_id();
    let visible = filter_visible_playbooks(&wb.playbooks, wb.playbooks_scope, active_host_id);
    let visible_count = visible.len();

    let is_recording = wb.is_recording_active_session();
    let rec_step_count = wb
        .playbook_recording
        .as_ref()
        .map(|r| r.recorder.steps.len())
        .unwrap_or(0);
    let has_session = active_info.is_some();

    let scope_pill = |id: &'static str,
                      label: String,
                      target: PlaybookScopeFilter,
                      current: PlaybookScopeFilter,
                      cx: &mut Context<VersyxDeskWorkbench>| {
        let active = current == target;
        div()
            .id(id)
            .flex_none()
            .whitespace_nowrap()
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
            .on_click(cx.listener(move |this, _, _, cx| {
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
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        // ---------------- TOP TOOLBAR ----------------
        .child(
            div()
                .w_full()
                .flex_none()
                .border_b_1()
                .border_color(theme::border_hairline())
                .px(px(12.))
                .py(px(8.))
                .flex()
                .flex_wrap()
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
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_secondary())
                                .child(i18n::t(lang, MsgKey::SidebarPbHeader)),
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
                                .child(i18n::format_integer(lang.locale, visible_count as u64)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .child(scope_pill(
                            "pb-scope-host",
                            i18n::t(lang, MsgKey::SidebarPbScopeHost).into_owned(),
                            PlaybookScopeFilter::ThisHost,
                            wb.playbooks_scope,
                            cx,
                        ))
                        .child(scope_pill(
                            "pb-scope-all",
                            i18n::t(lang, MsgKey::SidebarActivityFilterAll).into_owned(),
                            PlaybookScopeFilter::All,
                            wb.playbooks_scope,
                            cx,
                        ))
                        .when(has_session, |row| {
                            let rec_tip = i18n::t(lang, MsgKey::SidebarPbRecTip).into_owned();
                            let rec_label = if is_recording {
                                let count_str = i18n::format_integer(lang.locale, rec_step_count as u64);
                                i18n::t_fmt(
                                    lang,
                                    MsgKey::SidebarPbRecStop,
                                    &[("count", &count_str)],
                                )
                            } else {
                                i18n::t(lang, MsgKey::SidebarPbRecStart).into_owned()
                            };
                            row.child(
                                div()
                                    .id("pb-rec-btn")
                                    .flex_none()
                                    .whitespace_nowrap()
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
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(rec_tip.clone()).build(window, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.is_recording_active_session() {
                                            this.stop_playbook_recording_for_review(window, cx);
                                        } else {
                                            this.start_playbook_recording(window, cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(px(5.5))
                                            .rounded_full()
                                            .bg(theme::rose_400()),
                                    )
                                    .child(rec_label),
                            )
                        })
                        .child({
                            let fleet_tip = i18n::t(lang, MsgKey::SidebarPbFleetTip).into_owned();
                            div()
                                .id("pb-fleet-hdr")
                                .flex_none()
                                .whitespace_nowrap()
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
                                .tooltip(move |window, cx| {
                                    Tooltip::new(fleet_tip.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if this.fleet_drawer.is_some() {
                                        this.close_fleet_dispatch(cx);
                                    } else {
                                        this.open_fleet_dispatch(None, window, cx);
                                    }
                                }))
                                .child(i18n::t(lang, MsgKey::SidebarPbFleetBtn))
                        })
                        .child(
                            div()
                                .id("pb-new-btn")
                                .flex_none()
                                .whitespace_nowrap()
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
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_new_playbook_editor(None, None, window, cx);
                                }))
                                .child(Icon::new(IconName::Plus).size(px(10.)))
                                .child(i18n::t(lang, MsgKey::SidebarPbNewBtn)),
                        ),
                ),
        )
        // ---------------- INDEPENDENT SCROLLABLE PLAYBOOKS BODY ----------------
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
                        .id("agent-playbooks-scroll")
                        .size_full()
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .track_scroll(&wb.agent_playbooks_scroll)
                        .child(
                            div()
                                .w_full()
                                .p(px(12.))
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                // Inline Review & Parameterize Recording Panel
                                .when_some(
                                    wb.playbook_recording
                                        .as_ref()
                                        .filter(|r| r.mode == RecorderUiMode::Review),
                                    |col, rec| {
                                        col.child(render_playbook_recording_review_card(
                                            wb, rec, cx,
                                        ))
                                    },
                                )
                                // Inline Multi-Host Fleet Playbook Dispatch & Progress Panel
                                // (mounted here only when a session is active; Mission Control
                                // `launcher.rs` owns the single mounted instance when disconnected)
                                .when(
                                    has_session
                                        && (wb.fleet_drawer.is_some() || !wb.fleet_runs.is_empty()),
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
                                        .gap(px(7.))
                                        .children(visible.into_iter().map(|pb| {
                                            render_playbook_row(wb, pb, has_session, cx)
                                        })),
                                ),
                        ),
                )
                .vertical_scrollbar(&wb.agent_playbooks_scroll),
        )
}

fn render_playbook_recording_review_card(
    wb: &VersyxDeskWorkbench,
    rec: &PlaybookRecordingState,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let lang = wb.resolved_language;
    let step_count = rec.recorder.steps.len();
    let has_saved_host = wb.hosts.iter().any(|h| h.id == rec.host_id);
    let is_host_scoped = rec.host_scoped && has_saved_host;
    let pause_before_submit = rec.pause_before_submit;
    let pending_snaps = rec.pending_uia_snaps;
    let err_msg = rec.error.clone();
    let template_collisions = rec.recorder.literal_template_collisions();
    let review_title = i18n::t_plural(lang, MsgKey::SidebarPbReviewTitle, step_count as u64, &[]);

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
                        .child(div().flex_none().size(px(6.)).rounded_full().bg(theme::rose_400()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_white())
                                .child(review_title),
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
        .child(theme::styled_input(&rec.inputs.name))
        .child(theme::styled_input(&rec.inputs.description))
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
                                .whitespace_nowrap()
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
                                .child(i18n::t(lang, MsgKey::SidebarPbScopeGlobal)),
                        )
                        .child(
                            div()
                                .id("pb-rec-scope-host")
                                .whitespace_nowrap()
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
                                .child(i18n::t(lang, MsgKey::SidebarChatScopeThisHost)),
                        ),
                )
                .child(
                    div()
                        .id("pb-rec-pause-submit")
                        .whitespace_nowrap()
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
                        .child(i18n::t(
                            lang,
                            if pause_before_submit {
                                MsgKey::SidebarPbPauseSubmitOn
                            } else {
                                MsgKey::SidebarPbPauseSubmitOff
                            },
                        )),
                ),
        )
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
                    let summary =
                        step.summary_label_with_param_override(live_param_name.as_deref());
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
                                                    .child(i18n::t(
                                                        lang,
                                                        if use_sem {
                                                            MsgKey::SidebarPbBadgeUia
                                                        } else {
                                                            MsgKey::SidebarPbBadgeXy
                                                        },
                                                    )),
                                            )
                                        })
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
                                                .child(i18n::t(lang, MsgKey::SidebarPbRecPwdNotice)),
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
                                                    .whitespace_nowrap()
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
                                                    .child(i18n::t(
                                                        lang,
                                                        if param_req {
                                                            MsgKey::SidebarPbParamReqShort
                                                        } else {
                                                            MsgKey::SidebarPbParamOptShort
                                                        },
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id(("pb-rec-psec", step_id as usize))
                                                    .flex_none()
                                                    .whitespace_nowrap()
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
                                                    .child(i18n::t(
                                                        lang,
                                                        if param_secret {
                                                            MsgKey::SidebarPbParamSecret
                                                        } else {
                                                            MsgKey::SidebarPbParamPlain
                                                        },
                                                    )),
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
                    .child(i18n::t_fmt(
                        lang,
                        MsgKey::SidebarPbRecCollision,
                        &[("names", &names)],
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
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(10.))
                        .text_color(theme::text_dim())
                        .child(i18n::t(
                            lang,
                            if pending_snaps > 0 {
                                MsgKey::SidebarPbRecResolvingSnaps
                            } else if wb.playbook_sequence_running {
                                MsgKey::SidebarPbRecSeqRunning
                            } else {
                                MsgKey::SidebarPbRecMergeHint
                            },
                        )),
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
                                .whitespace_nowrap()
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
                                .child(i18n::t(lang, MsgKey::SidebarPbDiscard)),
                        )
                        .child(
                            div()
                                .id("pb-rec-save")
                                .flex_none()
                                .whitespace_nowrap()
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
                                .child(i18n::t(
                                    lang,
                                    if pending_snaps > 0 {
                                        MsgKey::SidebarPbVerifyingUi
                                    } else {
                                        MsgKey::SidebarPbSavePlaybook
                                    },
                                )),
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
    let lang = wb.resolved_language;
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
                        .child(i18n::t(
                            lang,
                            if is_editing {
                                MsgKey::SidebarPbEditTitle
                            } else {
                                MsgKey::SidebarPbNewTitle
                            },
                        )),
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
                                .whitespace_nowrap()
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
                                .child(i18n::t(lang, MsgKey::SidebarPbKindPrompt)),
                        )
                        .child(
                            div()
                                .id("pb-ed-kind-seq")
                                .whitespace_nowrap()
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
                                .child(i18n::t(lang, MsgKey::SidebarPbKindSeq)),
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
                                .whitespace_nowrap()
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
                                .child(i18n::t(lang, MsgKey::SidebarPbScopeGlobal)),
                        )
                        .child({
                            let target_hid = saved_active_host_id.clone();
                            div()
                                .id("pb-ed-scope-host")
                                .whitespace_nowrap()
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
                                    el.cursor_pointer().on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.playbook_editor_host_id = target_hid.clone();
                                            cx.notify();
                                        },
                                    ))
                                })
                                .child(i18n::t(lang, MsgKey::SidebarChatScopeThisHost))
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
                                    .child(i18n::t_fmt(
                                        lang,
                                        MsgKey::SidebarPbScopeOtherHost,
                                        &[("host", &lbl)],
                                    )),
                            )
                        }),
                ),
        )
        .child(theme::styled_input(&wb.playbook_editor_inputs.name))
        .child(theme::styled_input(&wb.playbook_editor_inputs.description))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(4.))
                .child(
                    div()
                        .min_w_0()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.))
                        .text_color(theme::text_dim())
                        .child(i18n::t_fmt(
                            lang,
                            if is_seq {
                                MsgKey::SidebarPbStepsJsonLabel
                            } else {
                                MsgKey::SidebarPbPromptTmplLabel
                            },
                            &[("token", "{{param}}")],
                        )),
                )
                .when(is_seq, |row| {
                    row.child(
                        div()
                            .id("pb-ed-pause-submit")
                            .flex_none()
                            .whitespace_nowrap()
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
                            .child(i18n::t(
                                lang,
                                if pause_before_submit {
                                    MsgKey::SidebarPbPauseSubmitOn
                                } else {
                                    MsgKey::SidebarPbPauseSubmitOff
                                },
                            )),
                    )
                }),
        )
        .child(theme::styled_textarea(
            &wb.playbook_editor_inputs.body,
            92.,
            window,
            cx,
        ))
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
                            .child(i18n::t(lang, MsgKey::SidebarPbDetectedParams)),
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
                                                    .whitespace_nowrap()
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
                                                    .child(i18n::t(
                                                        lang,
                                                        if req {
                                                            MsgKey::SidebarPbParamRequired
                                                        } else {
                                                            MsgKey::SidebarPbParamOptional
                                                        },
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id(("pb-p-sec", ix))
                                                    .whitespace_nowrap()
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
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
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
                                                        },
                                                    ))
                                                    .child(i18n::t(
                                                        lang,
                                                        if sec {
                                                            MsgKey::SidebarPbParamSecret
                                                        } else {
                                                            MsgKey::SidebarPbParamPlain
                                                        },
                                                    )),
                                            ),
                                    ),
                            )
                            .when(!sec, |pcard| {
                                pcard.child(theme::styled_compact_input(&p.default_input))
                            })
                    })),
            )
        })
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .child(
                    div()
                        .id("pb-ed-cancel")
                        .whitespace_nowrap()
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
                        .child(i18n::t(lang, MsgKey::CommonCancel)),
                )
                .child(
                    div()
                        .id("pb-ed-save")
                        .whitespace_nowrap()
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
                        .child(i18n::t(
                            lang,
                            if is_editing {
                                MsgKey::SidebarPbSaveChanges
                            } else {
                                MsgKey::SidebarPbSavePlaybook
                            },
                        )),
                ),
        )
}

fn render_playbook_row(
    wb: &VersyxDeskWorkbench,
    pb: &Playbook,
    has_session: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let lang = wb.resolved_language;
    let display_pb = localize_builtin_playbook_display(pb, lang);
    let pb_key = stable_hash_id(&pb.id);
    let pb_for_run = pb.clone();
    let pb_id_fleet = pb.id.clone();
    let pb_for_dup = pb.clone();
    let pb_for_edit = pb.clone();
    let pb_id_del = pb.id.clone();

    let (kind_label, kind_is_seq) = match &pb.kind {
        PlaybookKind::Prompt { .. } => (
            i18n::t(lang, MsgKey::SidebarChatBadgePrompt).into_owned(),
            false,
        ),
        PlaybookKind::ActionSequence { steps, .. } => {
            let count_str = i18n::format_integer(lang.locale, steps.len() as u64);
            (
                i18n::t_fmt(lang, MsgKey::SidebarPbKindSeqCount, &[("count", &count_str)]),
                true,
            )
        }
    };
    let scope_label = i18n::t(
        lang,
        if pb.builtin {
            MsgKey::SidebarPbScopeStarter
        } else if pb.host_id.is_some() {
            MsgKey::SidebarPbScopeHostUpper
        } else {
            MsgKey::SidebarPbScopeGlobalUpper
        },
    );
    let subtitle = display_pb
        .description
        .clone()
        .unwrap_or_else(|| match &pb.kind {
            PlaybookKind::Prompt { prompt, .. } => prompt.clone(),
            PlaybookKind::ActionSequence { steps, .. } => {
                i18n::t_plural(lang, MsgKey::SidebarPbSeqStepsSubtitle, steps.len() as u64, &[])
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
    let run_label = i18n::t(
        lang,
        if kind_is_seq && wb.playbook_sequence_running {
            MsgKey::SidebarPbRunning
        } else if has_params {
            MsgKey::SidebarPbFillAndRun
        } else {
            MsgKey::SidebarPbRun
        },
    );
    let fleet_tip = i18n::t(lang, MsgKey::SidebarPbRowFleetTip).into_owned();
    let dup_tip = i18n::t(lang, MsgKey::SidebarPbRowDupTip).into_owned();
    let edit_tip = i18n::t(lang, MsgKey::SidebarPbRowEditTip).into_owned();

    div()
        .w_full()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_card())
        .border_1()
        .border_color(if runner_active.is_some() {
            theme::border_strong()
        } else {
            theme::border_subtle()
        })
        .p(px(9.))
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
                                        .child(display_pb.name.clone()),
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
                                .whitespace_nowrap()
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
                                .whitespace_nowrap()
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
                                .tooltip(move |window, cx| {
                                    Tooltip::new(fleet_tip.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_fleet_dispatch(Some(pb_id_fleet.clone()), window, cx);
                                }))
                                .child(i18n::t(lang, MsgKey::SidebarPbFleetBtn)),
                        )
                        .child(
                            div()
                                .id(("pb-dup", pb_key))
                                .flex_none()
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
                                .tooltip(move |window, cx| {
                                    Tooltip::new(dup_tip.clone()).build(window, cx)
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
                                        .flex_none()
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
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(edit_tip.clone()).build(window, cx)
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
                                        .flex_none()
                                        .whitespace_nowrap()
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
                                            i18n::t(lang, MsgKey::SidebarChatDeleteConfirm)
                                                .into_owned()
                                                .into_any_element()
                                        } else {
                                            Icon::new(IconName::Close)
                                                .size(px(10.5))
                                                .into_any_element()
                                        }),
                                )
                        }),
                ),
        )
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
                        let lbl = pb
                            .params
                            .iter()
                            .position(|p| p.name == param.name)
                            .and_then(|ix| display_pb.params.get(ix))
                            .and_then(|dp| dp.label.as_deref())
                            .or(param.label.as_deref())
                            .unwrap_or(&param.name);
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
                            .flex_wrap()
                            .items_center()
                            .justify_end()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id(("pb-run-cancel", pb_key))
                                    .whitespace_nowrap()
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
                                    .child(i18n::t(lang, MsgKey::CommonCancel)),
                            )
                            .child(
                                div()
                                    .id(("pb-run-submit", pb_key))
                                    .whitespace_nowrap()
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
                                    .child(i18n::t(lang, MsgKey::SidebarPbRunPlaybook)),
                            ),
                    ),
            )
        })
}

/// Renders the Multi-Host Fleet Playbook Dispatch configuration drawer (when open) AND
/// live/recent Fleet Dispatch progress cards (shared cleanly between Mission Control and Playbooks view).
pub fn render_fleet_dispatch_panel(
    wb: &VersyxDeskWorkbench,
    id_prefix: &'static str,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let lang = wb.resolved_language;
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
        .when_some(wb.fleet_drawer.as_ref(), |col, drawer| {
            let selected_pb = wb.playbooks.iter().find(|p| p.id == drawer.playbook_id);
            let selected_display_pb =
                selected_pb.map(|pb| localize_builtin_playbook_display(pb, lang));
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
            let fleet_count_badge = format!(
                "{}/{}",
                i18n::format_integer(lang.locale, selected_count as u64),
                i18n::format_integer(lang.locale, MAX_FLEET_TARGETS as u64)
            );
            let dispatch_btn_label = i18n::t_plural(
                lang,
                MsgKey::SidebarFleetDispatchBtn,
                selected_count as u64,
                &[],
            );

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
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::text_white())
                                            .child(i18n::t(lang, MsgKey::SidebarFleetTitle)),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .px(px(5.))
                                            .py(px(0.5))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(theme::bg_pill())
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(9.5))
                                            .text_color(theme::text_muted())
                                            .child(fleet_count_badge),
                                    ),
                            )
                            .child(
                                div()
                                    .id(("fl-close", hdr_key))
                                    .flex_none()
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
                                    .child(i18n::t(lang, MsgKey::SidebarFleetStepPlaybook)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .children(wb.playbooks.iter().map(|pb| {
                                        let disp_pb = localize_builtin_playbook_display(pb, lang);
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
                                            .child(disp_pb.name)
                                            .when(is_seq, |chip| {
                                                chip.child(
                                                    div()
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(9.))
                                                        .text_color(theme::amber_200())
                                                        .child(i18n::t(
                                                            lang,
                                                            MsgKey::SidebarChatBadgeSeq,
                                                        )),
                                                )
                                            })
                                    })),
                            ),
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
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(10.))
                                            .text_color(theme::text_muted())
                                            .child(i18n::t(lang, MsgKey::SidebarFleetStepHosts)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .id(("fl-all", hdr_key))
                                                    .whitespace_nowrap()
                                                    .text_size(px(10.))
                                                    .text_color(theme::text_secondary())
                                                    .cursor_pointer()
                                                    .hover(|s| s.text_color(theme::text_white()))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.select_all_fleet_hosts(cx);
                                                    }))
                                                    .child(i18n::t(
                                                        lang,
                                                        MsgKey::SidebarFleetSelectAll,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id(("fl-none", hdr_key))
                                                    .whitespace_nowrap()
                                                    .text_size(px(10.))
                                                    .text_color(theme::text_dim())
                                                    .cursor_pointer()
                                                    .hover(|s| s.text_color(theme::text_white()))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.clear_fleet_hosts(cx);
                                                    }))
                                                    .child(i18n::t(lang, MsgKey::CommonClear)),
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
                                .child(i18n::t(lang, MsgKey::SidebarFleetCrossHostWarn)),
                        )
                    })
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
                                        .child(i18n::t(lang, MsgKey::SidebarFleetStepParams)),
                                )
                                .children(drawer.fields.iter().map(|(param, input_ent)| {
                                    let lbl = selected_pb
                                        .zip(selected_display_pb.as_ref())
                                        .and_then(|(pb, dpb)| {
                                            pb.params
                                                .iter()
                                                .position(|p| p.name == param.name)
                                                .and_then(|ix| dpb.params.get(ix))
                                        })
                                        .and_then(|dp| dp.label.as_deref())
                                        .or(param.label.as_deref())
                                        .unwrap_or(&param.name);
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
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_end()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id(("fl-cancel", hdr_key))
                                    .whitespace_nowrap()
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
                                    .child(i18n::t(lang, MsgKey::CommonCancel)),
                            )
                            .child(
                                div()
                                    .id(("fl-submit", hdr_key))
                                    .whitespace_nowrap()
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
                                    .child(dispatch_btn_label),
                            ),
                    ),
            )
        })
        .children(recent_dispatches.into_iter().map(|dispatch| {
            let dkey = stable_hash_id(&format!("{id_prefix}:fl-run:{}", dispatch.dispatch_id));
            let is_running = dispatch.status == FleetDispatchStatus::Running;
            let (st_key, st_bg, st_col) = match dispatch.status {
                FleetDispatchStatus::Running => (
                    MsgKey::SidebarFleetStatusRunning,
                    theme::signal_live_bg(),
                    theme::signal_live_text(),
                ),
                FleetDispatchStatus::Completed => (
                    MsgKey::SidebarFleetStatusDone,
                    theme::signal_live_bg(),
                    theme::signal_live_text(),
                ),
                FleetDispatchStatus::PartialFailure => (
                    MsgKey::SidebarFleetStatusPartial,
                    theme::amber_bg(),
                    theme::amber_200(),
                ),
                FleetDispatchStatus::Failed => (
                    MsgKey::SidebarFleetStatusFailed,
                    theme::rose_bg(),
                    theme::rose_300(),
                ),
                FleetDispatchStatus::Cancelled => (
                    MsgKey::SidebarFleetStatusCancelled,
                    theme::bg_white_06(),
                    theme::text_muted(),
                ),
            };
            let st_label = i18n::t(lang, st_key);
            let dispatch_pb_name = wb
                .playbooks
                .iter()
                .find(|p| p.id == dispatch.playbook_id)
                .map(|p| localize_builtin_playbook_display(p, lang).name)
                .unwrap_or_else(|| dispatch.playbook_name.clone());
            let dismiss_tip = i18n::t(lang, MsgKey::SidebarFleetDismissTip).into_owned();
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
                                        .child(i18n::t(lang, MsgKey::SidebarFleetBadge)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .child(dispatch_pb_name),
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
                                            .whitespace_nowrap()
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
                                            .child(i18n::t(lang, MsgKey::SidebarFleetStop)),
                                    )
                                })
                                .child(
                                    div()
                                        .whitespace_nowrap()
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
                                            .flex_none()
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
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(dismiss_tip.clone()).build(window, cx)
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
                            let (dot_col, state_key) = match t.state {
                                FleetTargetState::Queued => {
                                    (theme::text_dim(), MsgKey::SidebarBoardQueued)
                                }
                                FleetTargetState::Connecting => {
                                    (theme::amber_400(), MsgKey::SidebarFleetStatusConnecting)
                                }
                                FleetTargetState::Running => {
                                    (theme::signal_live(), MsgKey::SidebarFleetStatusRunning)
                                }
                                FleetTargetState::AwaitingApproval => {
                                    (theme::amber_400(), MsgKey::SidebarAgentStatusApproval)
                                }
                                FleetTargetState::PausedBeforeSubmit => {
                                    (theme::amber_400(), MsgKey::SidebarAgentStatusPaused)
                                }
                                FleetTargetState::Completed => {
                                    (theme::signal_live(), MsgKey::SidebarFleetStatusDone)
                                }
                                FleetTargetState::Failed => {
                                    (theme::rose_400(), MsgKey::SidebarFleetStatusFailed)
                                }
                                FleetTargetState::Cancelled => {
                                    (theme::text_dim(), MsgKey::SidebarFleetStatusCancelled)
                                }
                            };
                            let state_txt = i18n::t(lang, state_key);
                            let jump_sid = t
                                .session_id
                                .clone()
                                .filter(|sid| wb.sessions.iter().any(|s| &s.id == sid));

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
                                                .child(sanitize_single_line_text(&t.host_name, 36)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(10.))
                                                .text_color(theme::text_dim())
                                                .child(sanitize_single_line_text(&t.message, 180)),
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
                                                .whitespace_nowrap()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(9.5))
                                                .text_color(dot_col)
                                                .child(state_txt),
                                        )
                                        .when_some(jump_sid, |row, sid| {
                                            row.child(
                                                div()
                                                    .id(("fl-jump", tkey))
                                                    .whitespace_nowrap()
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
                                                    .child(i18n::t(lang, MsgKey::CommonJump)),
                                            )
                                        }),
                                )
                        })),
                )
        }))
}
