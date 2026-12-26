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
                                    .on_click(cx.listener(move |this, _, window, cx| {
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
                                    Tooltip::new(
                                        "Run a Playbook concurrently across multiple Windows PCs",
                                    )
                                    .build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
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
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_new_playbook_editor(None, None, window, cx);
                                }))
                                .child(Icon::new(IconName::Plus).size(px(10.)))
                                .child("New"),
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
                                                    .child(if use_sem { "UIA" } else { "XY" }),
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
                                    el.cursor_pointer().on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.playbook_editor_host_id = target_hid.clone();
                                            cx.notify();
                                        },
                                    ))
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

/// Renders the Multi-Host Fleet Playbook Dispatch configuration drawer (when open) AND
/// live/recent Fleet Dispatch progress cards (shared cleanly between Mission Control and Playbooks view).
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
