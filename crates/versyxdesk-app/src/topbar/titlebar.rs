//! Row 1 (`36 px`) Title Bar renderer for VersyxDesk v1.0 Chrome.
//!
//! Layout order (Spec v1.0 §01 & §02):
//! Cube (+ optional wordmark) · Connection status (or Home background alert) · Contiguous drag area ·
//! Mode selector · Live actions (Owner + Take over · Recording · Approvals · Curtain) ·
//! Input · Scaling · More · Command palette · Vault Lock · Help · Native Windows caption buttons.

use crate::assets::VersyxIcon;
use crate::state::{
    ActiveChromePopover, ChromeFocusTarget, RecordingUiPhase, TakeoverUiState, VersyxDeskWorkbench,
};
use crate::theme::{self, SidebarTab};
use crate::topbar::commands::{
    ChromeCommandId, CommandEvalContext, dispatch_command, evaluate_command,
};
use crate::topbar::layout::{
    CTRL_HEIGHT, CTRL_MIN_WIDTH, OUTER_INSET, PaletteButtonStyle, RecordingDisplayStyle,
    ResolvedTitlebarLayout, TAKEOVER_MIN_WIDTH, TITLEBAR_HEIGHT, TakeoverDisplayStyle,
};
use crate::topbar::{
    ConnectionHealthState, active_owner_label_for_session, control_mode_label,
    evaluate_connection_health, format_recording_hms, highest_priority_background_alert,
    scale_mode_label,
};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea, div,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};
use versyxdesk_core::i18n::{self, MsgKey};
use versyxdesk_core::types::{ControlMode, SessionInfo};

pub fn render_titlebar(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    is_connecting: bool,
    layout: &ResolvedTitlebarLayout,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let is_maximized = window.is_maximized();
    let is_fullscreen = window.is_fullscreen();
    let chrome_focused = wb.chrome_focus.is_focused(window);
    let focus_target = if chrome_focused {
        wb.chrome_focus_target.as_ref()
    } else {
        None
    };

    let active_sid = active_info.map(|i| i.id.clone());
    let eval_ctx = CommandEvalContext::from_workbench(wb, active_info, is_fullscreen);
    let current_mode = active_info
        .map(|i| i.control_mode)
        .unwrap_or(ControlMode::Human);

    let health = active_info.map(|info| {
        evaluate_connection_health(
            info,
            is_connecting,
            wb.active_session_quic_loss_delta(&info.id),
            lang,
        )
    });
    let bg_alert = if active_info.is_none() {
        highest_priority_background_alert(wb)
    } else {
        None
    };

    let any_more_active = active_info.is_some_and(|i| {
        wb.show_grid
            || wb.show_overlays
            || wb.keyboard_grab_enabled
            || wb.annotation_mode.is_some()
            || (!layout.show_curtain_in_bar && i.privacy_curtain_active)
    });

    let pop = wb.active_chrome_popover.as_ref();
    let conn_open = matches!(pop, Some(ActiveChromePopover::ConnectionDiagnostics));
    let mode_open = matches!(pop, Some(ActiveChromePopover::ModeMenu));
    let input_open = matches!(
        pop,
        Some(ActiveChromePopover::InputMenu | ActiveChromePopover::Clipboard)
    );
    let scale_open = matches!(pop, Some(ActiveChromePopover::ScalingMenu));
    let more_open = matches!(
        pop,
        Some(
            ActiveChromePopover::MoreMenu
                | ActiveChromePopover::Grid
                | ActiveChromePopover::Zones
        )
    );
    let rec_open = matches!(pop, Some(ActiveChromePopover::RecordingControls));
    let help_open = matches!(pop, Some(ActiveChromePopover::Help))
        || (matches!(pop, Some(ActiveChromePopover::LanguagePicker))
            && wb.popover_opener_focus == Some(ChromeFocusTarget::Help));

    let client_w: f32 = window.viewport_size().width.into();
    let caption_w = if is_fullscreen {
        0.0
    } else {
        crate::topbar::WINDOW_CAPTION_WIDTH
    };
    let right_edge_x = client_w - caption_w - OUTER_INSET;

    div()
        .id("versyx-titlebar")
        .flex_none()
        .h(px(TITLEBAR_HEIGHT))
        .w_full()
        .bg(theme::chrome_title_bg())
        .border_b_1()
        .border_color(theme::chrome_divider())
        .pl(px(OUTER_INSET))
        .flex()
        .items_center()
        .overflow_hidden()
        // ==================== LEFT CLUSTER (Cube + Wordmark + Health / Home Alert) ====================
        .child(
            div()
                .flex_none()
                .h_full()
                .flex()
                .items_center()
                .gap(px(layout.group_gap))
                // Brand cube (+ optional wordmark)
                .child({
                    let focused = focus_target == Some(&ChromeFocusTarget::Brand);
                    let brand_tip = i18n::t(lang, MsgKey::ChromeBrandHomeTip).into_owned();
                    div()
                        .id("tb-brand")
                        .flex_none()
                        .h(px(CTRL_HEIGHT))
                        .min_w(px(CTRL_MIN_WIDTH))
                        .px(px(if layout.show_wordmark { 6. } else { 0. }))
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .cursor_pointer()
                        .when(focused, |el| {
                            el.border_2().border_color(theme::chrome_focus_ring())
                        })
                        .hover(|s| s.bg(theme::chrome_hover_bg()))
                        .active(|s| s.bg(theme::chrome_pressed_bg()))
                        .tooltip(move |window, cx| {
                            Tooltip::new(brand_tip.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.active_session.is_some() {
                                this.detach_session(window, cx);
                            } else {
                                this.close_topbar_popovers();
                                cx.notify();
                            }
                        }))
                        .child(theme::render_versyx_mark(19.))
                        .when(layout.show_wordmark, |brand| {
                            brand.child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::chrome_text_primary())
                                    .child("VersyxDesk"),
                            )
                        })
                })
                // Connection status health trigger (when attached to a session)
                .when_some(health, |left, h| {
                    let focused = focus_target == Some(&ChromeFocusTarget::ConnectionStatus);
                    let host_name = active_info
                        .map(|i| i.host_name.clone())
                        .unwrap_or_default();
                    let label = if layout.show_status_transport {
                        h.full_label.clone()
                    } else {
                        h.compact_label.clone()
                    };
                    let (icon_el, fg_col, bg_rest, border_rest, tip_text) = match h.state {
                        ConnectionHealthState::Connected => (
                            Icon::new(VersyxIcon::Signal)
                                .size(px(14.))
                                .text_color(theme::chrome_status_positive())
                                .into_any_element(),
                            theme::chrome_text_secondary(),
                            if conn_open {
                                theme::chrome_selection_bg()
                            } else {
                                rgba(0x00000000).into()
                            },
                            rgba(0x00000000).into(),
                            i18n::t_fmt(
                                lang,
                                MsgKey::ChromeHealthTipConnected,
                                &[
                                    ("host", host_name.as_str()),
                                    ("status", h.full_label.as_str()),
                                ],
                            ),
                        ),
                        ConnectionHealthState::Degraded { reason } => {
                            let reason_lbl = reason.localized_label(lang);
                            (
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(14.))
                                    .text_color(theme::chrome_status_warning())
                                    .into_any_element(),
                                theme::chrome_status_warning(),
                                if conn_open {
                                    theme::chrome_selection_bg()
                                } else {
                                    theme::chrome_status_warning_bg()
                                },
                                theme::chrome_status_warning_border(),
                                i18n::t_fmt(
                                    lang,
                                    MsgKey::ChromeHealthTipDegraded,
                                    &[
                                        ("host", host_name.as_str()),
                                        ("reason", reason_lbl.as_ref()),
                                    ],
                                ),
                            )
                        }
                        ConnectionHealthState::Reconnecting {
                            attempt,
                            max_attempts,
                        } => {
                            let att = attempt.to_string();
                            let max = max_attempts.to_string();
                            (
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(14.))
                                    .text_color(theme::chrome_status_stop())
                                    .into_any_element(),
                                theme::chrome_status_stop(),
                                if conn_open {
                                    theme::chrome_selection_bg()
                                } else {
                                    theme::chrome_status_stop_bg()
                                },
                                theme::chrome_status_stop_border(),
                                i18n::t_fmt(
                                    lang,
                                    MsgKey::ChromeHealthTipReconnecting,
                                    &[
                                        ("host", host_name.as_str()),
                                        ("attempt", att.as_str()),
                                        ("max", max.as_str()),
                                    ],
                                ),
                            )
                        }
                        ConnectionHealthState::Connecting => (
                            Icon::new(IconName::LoaderCircle)
                                .size(px(14.))
                                .text_color(theme::chrome_status_warning())
                                .into_any_element(),
                            theme::chrome_status_warning(),
                            if conn_open {
                                theme::chrome_selection_bg()
                            } else {
                                rgba(0x00000000).into()
                            },
                            rgba(0x00000000).into(),
                            i18n::t_fmt(
                                lang,
                                MsgKey::ChromeHealthTipConnecting,
                                &[("host", host_name.as_str())],
                            ),
                        ),
                        ConnectionHealthState::Offline => (
                            Icon::new(VersyxIcon::WifiOff)
                                .size(px(14.))
                                .text_color(theme::chrome_status_stop())
                                .into_any_element(),
                            theme::chrome_status_stop(),
                            if conn_open {
                                theme::chrome_selection_bg()
                            } else {
                                theme::chrome_status_stop_bg()
                            },
                            theme::chrome_status_stop_border(),
                            i18n::t_fmt(
                                lang,
                                MsgKey::ChromeHealthTipOffline,
                                &[("host", host_name.as_str())],
                            ),
                        ),
                    };

                    let anchor_x = if layout.show_wordmark { 114.0 } else { 42.0 };
                    left.child(
                        div()
                            .id("tb-connection-status")
                            .flex_none()
                            .h(px(CTRL_HEIGHT))
                            .min_w(px(CTRL_MIN_WIDTH))
                            .when(!layout.show_status_transport, |el| el.max_w(px(96.)))
                            .px(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(bg_rest)
                            .border_1()
                            .border_color(if focused {
                                theme::chrome_focus_ring()
                            } else {
                                border_rest
                            })
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .overflow_hidden()
                            .cursor_pointer()
                            .hover(|s| {
                                if conn_open {
                                    s
                                } else {
                                    s.bg(theme::chrome_hover_bg())
                                }
                            })
                            .active(|s| s.bg(theme::chrome_pressed_bg()))
                            .tooltip(move |window, cx| {
                                Tooltip::new(tip_text.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.toggle_chrome_popover(
                                    ActiveChromePopover::ConnectionDiagnostics,
                                    Some(anchor_x),
                                    Some(ChromeFocusTarget::ConnectionStatus),
                                    window,
                                    cx,
                                );
                            }))
                            .child(div().flex_none().flex().items_center().child(icon_el))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if conn_open {
                                        theme::chrome_text_selected()
                                    } else {
                                        fg_col
                                    })
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .child(
                                        Icon::new(IconName::ChevronDown)
                                            .size(px(11.))
                                            .text_color(theme::chrome_text_secondary()),
                                    ),
                            ),
                    )
                })
                // Home background control / recording / approval alert (Spec §05 & §06)
                .when_some(bg_alert, |left, alert| {
                    let jump_sid = alert.session_id.clone();
                    let takeover_sid = alert.session_id.clone();
                    let is_takeover = alert.is_agent_takeover;
                    let is_rec = alert.is_recording;
                    let (bg, border, dot_col, fg) = if is_takeover || is_rec {
                        (
                            theme::chrome_status_stop_bg(),
                            theme::chrome_status_stop_border(),
                            theme::chrome_status_stop(),
                            theme::chrome_status_stop(),
                        )
                    } else {
                        (
                            theme::chrome_status_warning_bg(),
                            theme::chrome_status_warning_border(),
                            theme::chrome_status_warning(),
                            theme::chrome_status_warning(),
                        )
                    };
                    let alert_tip = i18n::t_fmt(
                        lang,
                        MsgKey::ChromeHomeBgAlertTip,
                        &[("host", alert.host_name.as_str())],
                    );
                    let takeover_short = i18n::t(lang, MsgKey::ChromeTakeoverShort).into_owned();
                    left.child(
                        div()
                            .id("tb-home-bg-alert")
                            .flex_none()
                            .h(px(CTRL_HEIGHT))
                            .max_w(px(320.))
                            .px(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(bg)
                            .border_1()
                            .border_color(border)
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .tooltip(move |window, cx| {
                                Tooltip::new(alert_tip.clone()).build(window, cx)
                            })
                            .child(div().flex_none().size(px(6.)).rounded_full().bg(dot_col))
                            .child(
                                div()
                                    .id("tb-home-bg-jump")
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::chrome_text_primary())
                                    .cursor_pointer()
                                    .hover(|s| s.underline())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.jump_to_session(
                                            &jump_sid,
                                            alert.is_approval,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(alert.summary.clone()),
                            )
                            .when(is_takeover, |pill| {
                                pill.child(
                                    div()
                                        .id("tb-home-bg-takeover")
                                        .flex_none()
                                        .h(px(20.))
                                        .px(px(7.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(rgba(0xff928a38))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(rgba(0xff928a52))
                                                .text_color(theme::chrome_text_primary())
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.take_over_session(&takeover_sid, cx);
                                        }))
                                        .child(takeover_short),
                                )
                            }),
                    )
                }),
        )
        // ==================== PRIMARY CONTIGUOUS DRAG SPACER ====================
        .child(
            div()
                .flex_1()
                .h_full()
                .min_w(px(layout.left_drag_width.min(48.0)))
                .window_control_area(WindowControlArea::Drag),
        )
        // ==================== CENTER CLUSTER (Mode Selector + Live Actions) ====================
        .when(active_info.is_some(), |bar| {
            let sid_str = active_sid.as_deref().unwrap_or_default();
            let owner_lbl = active_owner_label_for_session(wb, sid_str);
            let takeover_st = wb.taking_over_sessions.get(sid_str).cloned();
            let rec_phase = wb.recording_ui_phase.get(sid_str).cloned();
            let rec_status = active_info.and_then(|i| i.video_recording.as_ref());
            let host_name = active_info
                .map(|i| i.host_name.clone())
                .unwrap_or_default();

            let pending_count = wb
                .all_pending_approvals
                .iter()
                .filter(|a| a.session_id == sid_str)
                .count();

            bar.child(
                div()
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(layout.control_gap))
                    // 1. Control Mode Selector (4-segment OR single labelled dropdown)
                    .child(if layout.mode_as_dropdown {
                        let focused = focus_target == Some(&ChromeFocusTarget::ModeDropdown);
                        let (bg_col, fg_col) = mode_dropdown_colors(current_mode, mode_open);
                        let anchor_x = client_w * 0.42;
                        let mode_lbl = control_mode_label(current_mode, lang);
                        let mode_tip = i18n::t_fmt(
                            lang,
                            MsgKey::ChromeModeDropdownTip,
                            &[("mode", mode_lbl.as_ref())],
                        );
                        div()
                            .id("tb-mode-dropdown")
                            .flex_none()
                            .h(px(CTRL_HEIGHT))
                            .max_w(px(118.))
                            .px(px(10.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(bg_col)
                            .border_1()
                            .border_color(if focused {
                                theme::chrome_focus_ring()
                            } else {
                                theme::chrome_divider()
                            })
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .overflow_hidden()
                            .cursor_pointer()
                            .hover(|s| {
                                if mode_open {
                                    s
                                } else {
                                    s.bg(theme::chrome_hover_bg())
                                }
                            })
                            .active(|s| s.bg(theme::chrome_pressed_bg()))
                            .tooltip(move |window, cx| {
                                Tooltip::new(mode_tip.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.toggle_chrome_popover(
                                    ActiveChromePopover::ModeMenu,
                                    Some(anchor_x),
                                    Some(ChromeFocusTarget::ModeDropdown),
                                    window,
                                    cx,
                                );
                            }))
                            .when(current_mode == ControlMode::Watch, |btn| {
                                btn.child(
                                    div()
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .child(
                                            Icon::new(IconName::Eye)
                                                .size(px(14.))
                                                .text_color(fg_col),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(fg_col)
                                    .child(mode_lbl.into_owned()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .child(
                                        Icon::new(IconName::ChevronDown)
                                            .size(px(11.))
                                            .text_color(theme::chrome_text_secondary()),
                                    ),
                            )
                            .into_any_element()
                    } else {
                        let pad_x = if layout.control_gap <= 2.0 { 7.0 } else { 9.0 };
                        div()
                            .id("tb-mode-group")
                            .flex_none()
                            .h(px(CTRL_HEIGHT))
                            .p(px(2.))
                            .rounded(px(theme::RADIUS_MD))
                            .bg(rgba(0xffffff07))
                            .flex()
                            .items_center()
                            .gap(px(layout.control_gap))
                            .children(
                                [
                                    ControlMode::Human,
                                    ControlMode::Copilot,
                                    ControlMode::Autonomous,
                                    ControlMode::Watch,
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(ix, mode)| {
                                    render_mode_segment(
                                        ix,
                                        mode,
                                        current_mode,
                                        &eval_ctx,
                                        active_sid.clone(),
                                        pad_x,
                                        focus_target == Some(&ChromeFocusTarget::Mode(mode)),
                                        cx,
                                    )
                                }),
                            )
                            .into_any_element()
                    })
                    // 2. Live Agent Input Owner & Take over · Esc (Spec §06)
                    .when(
                        layout.takeover_style != TakeoverDisplayStyle::Hidden,
                        |row| {
                            let focused = focus_target == Some(&ChromeFocusTarget::TakeOver);
                            let sid_takeover = sid_str.to_string();
                            let compact = layout.takeover_style == TakeoverDisplayStyle::Compact;
                            let is_pending = matches!(takeover_st, Some(TakeoverUiState::Pending { .. }));
                            let is_failed = matches!(takeover_st, Some(TakeoverUiState::Failed { .. }));
                            let btn_text = i18n::t(
                                lang,
                                if is_pending {
                                    MsgKey::ChromeTakeoverStopping
                                } else if is_failed {
                                    MsgKey::ChromeTakeoverRetry
                                } else {
                                    MsgKey::ChromeTakeoverEsc
                                },
                            )
                            .into_owned();
                            let owner_display = owner_lbl.clone().unwrap_or_else(|| {
                                i18n::t(lang, MsgKey::ChromePanelAgent).into_owned()
                            });
                            let owner_tip = i18n::t_fmt(
                                lang,
                                MsgKey::ChromeOwnerHoldsInputTip,
                                &[
                                    ("owner", owner_display.as_str()),
                                    ("host", host_name.as_str()),
                                ],
                            );

                            row.when_some(owner_lbl.clone(), |r, owner| {
                                let tip = owner_tip.clone();
                                r.child(
                                    div()
                                        .id("tb-input-owner")
                                        .flex_none()
                                        .h(px(CTRL_HEIGHT))
                                        .max_w(px(if compact { 68. } else { 104. }))
                                        .px(px(7.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::chrome_status_positive_bg())
                                        .border_1()
                                        .border_color(theme::chrome_status_positive_border())
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .overflow_hidden()
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(6.))
                                                .rounded_full()
                                                .bg(theme::chrome_status_positive()),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(12.))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::chrome_status_positive())
                                                .child(owner),
                                        ),
                                )
                            })
                            .child({
                                let tip_label = if is_pending {
                                    i18n::t_fmt(
                                        lang,
                                        MsgKey::ChromeTakeoverTipPending,
                                        &[("host", host_name.as_str())],
                                    )
                                } else if let Some(TakeoverUiState::Failed { ref message }) =
                                    takeover_st
                                {
                                    i18n::t_fmt(
                                        lang,
                                        MsgKey::ChromeTakeoverTipFailed,
                                        &[
                                            ("host", host_name.as_str()),
                                            ("message", message.as_str()),
                                        ],
                                    )
                                } else {
                                    i18n::t_fmt(
                                        lang,
                                        MsgKey::ChromeTakeoverTipActive,
                                        &[("host", host_name.as_str())],
                                    )
                                };
                                div()
                                    .id("tb-takeover")
                                    .flex_none()
                                    .h(px(CTRL_HEIGHT))
                                    .min_w(px(TAKEOVER_MIN_WIDTH))
                                    .px(px(if compact { 8. } else { 10. }))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::chrome_status_stop_bg())
                                    .border_1()
                                    .border_color(if focused {
                                        theme::chrome_focus_ring()
                                    } else {
                                        theme::chrome_status_stop_border()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(6.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xff928a3c)))
                                    .active(|s| s.bg(rgba(0xff928a4f)))
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tip_label.clone()).build(window, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !is_pending {
                                            this.take_over_session(&sid_takeover, cx);
                                        }
                                    }))
                                    .child(if is_pending {
                                        Icon::new(IconName::LoaderCircle)
                                            .size(px(12.))
                                            .text_color(theme::chrome_status_stop())
                                            .into_any_element()
                                    } else if compact {
                                        Icon::new(VersyxIcon::CircleStop)
                                            .size(px(14.))
                                            .text_color(theme::chrome_status_stop())
                                            .into_any_element()
                                    } else {
                                        div()
                                            .flex_none()
                                            .size(px(8.))
                                            .rounded(px(1.5))
                                            .bg(theme::chrome_status_stop())
                                            .into_any_element()
                                    })
                                    .when(!compact, |btn| {
                                        btn.child(
                                            div()
                                                .text_size(px(12.))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::chrome_status_stop())
                                                .child(btn_text),
                                        )
                                    })
                            })
                        },
                    )
                    // 3. Active Recording Lifecycle Pill (Starting / 00:12:38 / REC / Finishing / Failed)
                    .when(
                        layout.recording_style != RecordingDisplayStyle::Hidden,
                        |row| {
                            let focused = focus_target == Some(&ChromeFocusTarget::Recording);
                            let compact = layout.recording_style == RecordingDisplayStyle::CompactRec;
                            let sid_err = sid_str.to_string();
                            let anchor_x = client_w * 0.56;
                            let host_rec = host_name.clone();

                            match rec_phase {
                                Some(RecordingUiPhase::Starting) => {
                                    let tip = i18n::t_fmt(
                                        lang,
                                        MsgKey::ChromeRecStartingTip,
                                        &[("host", host_rec.as_str())],
                                    );
                                    let lbl = i18n::t(
                                        lang,
                                        if compact {
                                            MsgKey::ChromeRecEllipsis
                                        } else {
                                            MsgKey::CommonStarting
                                        },
                                    )
                                    .into_owned();
                                    row.child(
                                        div()
                                            .id("tb-recording-starting")
                                            .flex_none()
                                            .h(px(CTRL_HEIGHT))
                                            .when(compact, |el| el.max_w(px(72.)))
                                            .px(px(9.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::chrome_status_warning_bg())
                                            .border_1()
                                            .border_color(theme::chrome_status_warning_border())
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .overflow_hidden()
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(tip.clone()).build(window, cx)
                                            })
                                            .child(
                                                Icon::new(IconName::LoaderCircle)
                                                    .size(px(12.))
                                                    .text_color(theme::chrome_status_warning()),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(12.))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::chrome_status_warning())
                                                    .child(lbl),
                                            ),
                                    )
                                }
                                Some(RecordingUiPhase::Finishing) => {
                                    let tip = i18n::t_fmt(
                                        lang,
                                        MsgKey::ChromeRecFinishingTip,
                                        &[("host", host_rec.as_str())],
                                    );
                                    let lbl = i18n::t(
                                        lang,
                                        if compact {
                                            MsgKey::ChromeRecEllipsis
                                        } else {
                                            MsgKey::CommonFinishing
                                        },
                                    )
                                    .into_owned();
                                    row.child(
                                        div()
                                            .id("tb-recording-finishing")
                                            .flex_none()
                                            .h(px(CTRL_HEIGHT))
                                            .when(compact, |el| el.max_w(px(72.)))
                                            .px(px(9.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::chrome_selection_bg())
                                            .border_1()
                                            .border_color(theme::chrome_divider())
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .overflow_hidden()
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(tip.clone()).build(window, cx)
                                            })
                                            .child(
                                                Icon::new(IconName::LoaderCircle)
                                                    .size(px(12.))
                                                    .text_color(theme::chrome_text_secondary()),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(12.))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::chrome_text_primary())
                                                    .child(lbl),
                                            ),
                                    )
                                }
                                Some(RecordingUiPhase::Failed {
                                    host_name: err_host,
                                    reason,
                                }) => {
                                    let tip = i18n::t_fmt(
                                        lang,
                                        MsgKey::ChromeRecFailedTip,
                                        &[
                                            ("host", err_host.as_str()),
                                            ("reason", reason.as_str()),
                                        ],
                                    );
                                    let lbl = i18n::t(
                                        lang,
                                        if compact {
                                            MsgKey::ChromeRecShort
                                        } else {
                                            MsgKey::ChromeRecFailed
                                        },
                                    )
                                    .into_owned();
                                    row.child(
                                        div()
                                            .id("tb-recording-failed")
                                            .flex_none()
                                            .h(px(CTRL_HEIGHT))
                                            .when(compact, |el| el.max_w(px(72.)))
                                            .px(px(9.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::chrome_status_warning_bg())
                                            .border_1()
                                            .border_color(theme::chrome_status_warning_border())
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .overflow_hidden()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(rgba(0xffd28b36)))
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(tip.clone()).build(window, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dismiss_recording_error(&sid_err, cx);
                                            }))
                                            .child(
                                                Icon::new(IconName::TriangleAlert)
                                                    .size(px(13.))
                                                    .text_color(theme::chrome_status_warning()),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(12.))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::chrome_status_warning())
                                                    .child(lbl),
                                            ),
                                    )
                                }
                                None => {
                                    let dur_hms = rec_status
                                        .map(|r| format_recording_hms(r.duration_ms))
                                        .unwrap_or_else(|| "00:00:00".to_string());
                                    let rec_tip = i18n::t_fmt(
                                        lang,
                                        MsgKey::ChromeRecActiveTip,
                                        &[
                                            ("host", host_rec.as_str()),
                                            ("duration", dur_hms.as_str()),
                                        ],
                                    );
                                    let display = if compact {
                                        i18n::t(lang, MsgKey::ChromeRecShort).into_owned()
                                    } else {
                                        dur_hms
                                    };
                                    row.child(
                                        div()
                                            .id("tb-recording-active")
                                            .flex_none()
                                            .h(px(CTRL_HEIGHT))
                                            // Reserve fixed tabular width when showing HH:MM:SS so digits never shift neighbors.
                                            .when(!compact, |d| d.min_w(px(88.)))
                                            .when(compact, |d| d.max_w(px(72.)).overflow_hidden())
                                            .px(px(9.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if rec_open {
                                                rgba(0xff928a38).into()
                                            } else {
                                                theme::chrome_status_stop_bg()
                                            })
                                            .border_1()
                                            .border_color(if focused {
                                                theme::chrome_focus_ring()
                                            } else {
                                                theme::chrome_status_stop_border()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(rgba(0xff928a36)))
                                            .active(|s| s.bg(rgba(0xff928a4c)))
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(rec_tip.clone()).build(window, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.toggle_chrome_popover(
                                                    ActiveChromePopover::RecordingControls,
                                                    Some(anchor_x),
                                                    Some(ChromeFocusTarget::Recording),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .size(px(7.5))
                                                    .rounded_full()
                                                    .bg(theme::chrome_status_stop()),
                                            )
                                            .child(
                                                div()
                                                    .when(compact, |el| el.min_w_0().truncate())
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(11.5))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::chrome_status_stop())
                                                    .child(display),
                                            ),
                                    )
                                }
                            }
                        },
                    )
                    // 4. Pending Co-Pilot / MCP Approvals indicator (direct route to review)
                    .when(layout.show_approvals_in_bar && pending_count > 0, |row| {
                        let jump_sid = sid_str.to_string();
                        let pending_tip = i18n::t(lang, MsgKey::ChromePendingApprovalsTip).into_owned();
                        let pending_lbl = i18n::t_plural(
                            lang,
                            MsgKey::ChromePendingApprovals,
                            pending_count as u64,
                            &[],
                        );
                        row.child(
                            div()
                                .id("tb-pending-approvals")
                                .flex_none()
                                .h(px(CTRL_HEIGHT))
                                .px(px(8.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::chrome_status_warning_bg())
                                .border_1()
                                .border_color(theme::chrome_status_warning_border())
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xffd28b36)))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(pending_tip.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.jump_to_session(&jump_sid, true, window, cx);
                                }))
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(theme::chrome_status_warning()),
                                )
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::chrome_status_warning())
                                        .child(pending_lbl),
                                ),
                        )
                    })
                    // 5. Privacy Curtain active live indicator (1-click disable)
                    .when(layout.show_curtain_in_bar, |row| {
                        let curtain_tip = i18n::t(lang, MsgKey::ChromeCurtainActiveTip).into_owned();
                        let curtain_lbl = i18n::t(lang, MsgKey::ChromeCurtainShort).into_owned();
                        row.child(
                            div()
                                .id("tb-privacy-curtain")
                                .flex_none()
                                .h(px(CTRL_HEIGHT))
                                .px(px(8.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::chrome_status_warning_bg())
                                .border_1()
                                .border_color(theme::chrome_status_warning_border())
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xffd28b36)))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(curtain_tip.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_privacy_curtain_enabled(false, cx);
                                }))
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(theme::chrome_status_warning()),
                                )
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::chrome_status_warning())
                                        .child(curtain_lbl),
                                ),
                        )
                    }),
            )
        })
        // ==================== SECONDARY DRAG SPACER (Centers mode when space allows) ====================
        .when(active_info.is_some(), |bar| {
            let right_drag = layout.right_drag_width.max(layout.group_gap);
            bar.child(
                div()
                    .flex_shrink(1.0)
                    .w(px(right_drag))
                    .min_w(px(layout.group_gap))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
        })
        // ==================== RIGHT CLUSTER (Input, Scaling, More, Palette, Vault, Help) ====================
        .child(
            div()
                .flex_none()
                .h_full()
                .pr(px(if is_fullscreen { OUTER_INSET } else { layout.group_gap }))
                .flex()
                .items_center()
                .gap(px(layout.control_gap))
                // Input ▾
                .when(layout.show_input_in_bar, |r| {
                    let focused = focus_target == Some(&ChromeFocusTarget::Input);
                    let anchor_x = (right_edge_x - 210.0).max(OUTER_INSET);
                    let input_tip = i18n::t(lang, MsgKey::ChromeInputTip).into_owned();
                    let input_lbl = i18n::t(lang, MsgKey::ChromeInputLabel).into_owned();
                    r.child(
                        div()
                            .id("tb-input-menu")
                            .flex_none()
                            .h(px(CTRL_HEIGHT))
                            .min_w(px(CTRL_MIN_WIDTH))
                            .px(px(if layout.show_input_label { 8. } else { 0. }))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(if input_open {
                                theme::chrome_selection_bg()
                            } else {
                                rgba(0x00000000).into()
                            })
                            .when(focused, |el| {
                                el.border_2().border_color(theme::chrome_focus_ring())
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .hover(|s| {
                                if input_open {
                                    s
                                } else {
                                    s.bg(theme::chrome_hover_bg())
                                }
                            })
                            .active(|s| s.bg(theme::chrome_pressed_bg()))
                            .tooltip(move |window, cx| {
                                Tooltip::new(input_tip.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.toggle_chrome_popover(
                                    ActiveChromePopover::InputMenu,
                                    Some(anchor_x),
                                    Some(ChromeFocusTarget::Input),
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                Icon::new(VersyxIcon::Keyboard)
                                    .size(px(15.))
                                    .text_color(if input_open {
                                        theme::chrome_text_selected()
                                    } else {
                                        theme::chrome_text_secondary()
                                    }),
                            )
                            .when(layout.show_input_label, |btn| {
                                btn.child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if input_open {
                                            theme::chrome_text_selected()
                                        } else {
                                            theme::chrome_text_primary()
                                        })
                                        .child(input_lbl),
                                )
                                .child(
                                    Icon::new(IconName::ChevronDown)
                                        .size(px(11.))
                                        .text_color(theme::chrome_text_secondary()),
                                )
                            }),
                    )
                })
                // Scaling & Display ▾
                .when(layout.show_scale_in_bar, |r| {
                    let focused = focus_target == Some(&ChromeFocusTarget::Scaling);
                    let scale_lbl = scale_mode_label(wb.scale_mode, lang);
                    let scale_tip = i18n::t_fmt(
                        lang,
                        MsgKey::ChromeScaleTip,
                        &[("scale", scale_lbl.as_ref())],
                    );
                    let anchor_x = (right_edge_x - 140.0).max(OUTER_INSET);
                    r.child(
                        div()
                            .id("tb-scaling-menu")
                            .flex_none()
                            .h(px(CTRL_HEIGHT))
                            .min_w(px(CTRL_MIN_WIDTH))
                            .px(px(if layout.show_scale_label { 8. } else { 0. }))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(if scale_open {
                                theme::chrome_selection_bg()
                            } else {
                                rgba(0x00000000).into()
                            })
                            .when(focused, |el| {
                                el.border_2().border_color(theme::chrome_focus_ring())
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .hover(|s| {
                                if scale_open {
                                    s
                                } else {
                                    s.bg(theme::chrome_hover_bg())
                                }
                            })
                            .active(|s| s.bg(theme::chrome_pressed_bg()))
                            .tooltip(move |window, cx| {
                                Tooltip::new(scale_tip.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.toggle_chrome_popover(
                                    ActiveChromePopover::ScalingMenu,
                                    Some(anchor_x),
                                    Some(ChromeFocusTarget::Scaling),
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                Icon::new(VersyxIcon::Monitor)
                                    .size(px(15.))
                                    .text_color(if scale_open {
                                        theme::chrome_text_selected()
                                    } else {
                                        theme::chrome_text_secondary()
                                    }),
                            )
                            .when(layout.show_scale_label, |btn| {
                                btn.child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if scale_open {
                                            theme::chrome_text_selected()
                                        } else {
                                            theme::chrome_text_primary()
                                        })
                                        .child(scale_lbl.into_owned()),
                                )
                                .child(
                                    Icon::new(IconName::ChevronDown)
                                        .size(px(11.))
                                        .text_color(theme::chrome_text_secondary()),
                                )
                            }),
                    )
                })
                // More (···)
                .when(
                    active_info.is_some()
                        || !layout.show_help_in_bar
                        || layout.palette_style == PaletteButtonStyle::InMore,
                    |r| {
                        let focused = focus_target == Some(&ChromeFocusTarget::More);
                        let anchor_x = (right_edge_x - 80.0).max(OUTER_INSET);
                        let more_tip = i18n::t(lang, MsgKey::ChromeMoreTip).into_owned();
                        r.child(
                            div()
                                .id("tb-more-menu")
                                .relative()
                                .flex_none()
                                .size(px(CTRL_HEIGHT))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if more_open {
                                    theme::chrome_selection_bg()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .when(focused, |el| {
                                    el.border_2().border_color(theme::chrome_focus_ring())
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| {
                                    if more_open {
                                        s
                                    } else {
                                        s.bg(theme::chrome_hover_bg())
                                    }
                                })
                                .active(|s| s.bg(theme::chrome_pressed_bg()))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(more_tip.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.toggle_chrome_popover(
                                        ActiveChromePopover::MoreMenu,
                                        Some(anchor_x),
                                        Some(ChromeFocusTarget::More),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(
                                    Icon::new(VersyxIcon::Ellipsis)
                                        .size(px(15.))
                                        .text_color(if more_open {
                                            theme::chrome_text_selected()
                                        } else {
                                            theme::chrome_text_secondary()
                                        }),
                                )
                                .when(any_more_active, |btn| {
                                    btn.child(
                                        div()
                                            .absolute()
                                            .top(px(4.))
                                            .right(px(4.))
                                            .size(px(5.5))
                                            .rounded_full()
                                            .bg(theme::chrome_status_positive()),
                                    )
                                }),
                        )
                    },
                )
                // Group divider before Command Palette / Help when visible
                .when(
                    layout.palette_style != PaletteButtonStyle::InMore || layout.show_help_in_bar,
                    |r| {
                        r.child(
                            div()
                                .flex_none()
                                .w(px(1.))
                                .h(px(14.))
                                .mx(px((layout.group_gap - layout.control_gap).max(2.0)))
                                .bg(theme::chrome_divider()),
                        )
                    },
                )
                // Command Palette (Ctrl + K)
                .when(layout.palette_style != PaletteButtonStyle::InMore, |r| {
                    let focused = focus_target == Some(&ChromeFocusTarget::CommandPalette);
                    let full_pill = layout.palette_style == PaletteButtonStyle::FullPill;
                    let pal_tip = i18n::t(lang, MsgKey::ChromePaletteTip).into_owned();
                    r.child(
                        div()
                            .id("tb-command-palette")
                            .flex_none()
                            .h(px(CTRL_HEIGHT))
                            .min_w(px(CTRL_MIN_WIDTH))
                            .px(px(if full_pill { 8. } else { 0. }))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(if wb.command_palette_open {
                                theme::chrome_selection_bg()
                            } else if full_pill {
                                rgba(0xffffff08).into()
                            } else {
                                rgba(0x00000000).into()
                            })
                            .border_1()
                            .border_color(if focused {
                                theme::chrome_focus_ring()
                            } else if full_pill {
                                theme::chrome_divider()
                            } else {
                                rgba(0x00000000).into()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::chrome_hover_bg()))
                            .active(|s| s.bg(theme::chrome_pressed_bg()))
                            .tooltip(move |window, cx| {
                                Tooltip::new(pal_tip.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_command_palette(window, cx);
                            }))
                            .child(
                                Icon::new(IconName::Search)
                                    .size(px(14.))
                                    .text_color(if wb.command_palette_open {
                                        theme::chrome_text_selected()
                                    } else {
                                        theme::chrome_text_secondary()
                                    }),
                            )
                            .when(full_pill, |btn| {
                                btn.child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(11.))
                                        .text_color(theme::chrome_text_secondary())
                                        .child("Ctrl + K"),
                                )
                            }),
                    )
                })
                // Vault Quick Lock (when non-DPAPI vault lock is configured)
                .when(layout.show_vault_lock_in_bar, |r| {
                    let lock_tip = i18n::t(lang, MsgKey::ChromeVaultLockTip).into_owned();
                    r.child(
                        div()
                            .id("tb-lock-vault")
                            .flex_none()
                            .size(px(CTRL_HEIGHT))
                            .rounded(px(theme::RADIUS_SM))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::chrome_hover_bg()))
                            .active(|s| s.bg(theme::chrome_pressed_bg()))
                            .tooltip(move |window, cx| {
                                Tooltip::new(lock_tip.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.lock_vault_now(window, cx);
                            }))
                            .child(
                                Icon::new(VersyxIcon::Lock)
                                    .size(px(14.))
                                    .text_color(theme::chrome_text_secondary()),
                            ),
                    )
                })
                // Help (?)
                .when(layout.show_help_in_bar, |r| {
                    let focused = focus_target == Some(&ChromeFocusTarget::Help);
                    let show_update_dot = wb.has_visible_update_indicator();
                    let anchor_x = right_edge_x;
                    let help_tip = i18n::t(lang, MsgKey::ChromeHelpTip).into_owned();
                    r.child(
                        div()
                            .id("tb-help")
                            .relative()
                            .flex_none()
                            .size(px(CTRL_HEIGHT))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(if help_open {
                                theme::chrome_selection_bg()
                            } else {
                                rgba(0x00000000).into()
                            })
                            .when(focused, |el| {
                                el.border_2().border_color(theme::chrome_focus_ring())
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| {
                                if help_open {
                                    s
                                } else {
                                    s.bg(theme::chrome_hover_bg())
                                }
                            })
                            .active(|s| s.bg(theme::chrome_pressed_bg()))
                            .tooltip(move |window, cx| {
                                Tooltip::new(help_tip.clone()).build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.toggle_chrome_popover(
                                    ActiveChromePopover::Help,
                                    Some(anchor_x),
                                    Some(ChromeFocusTarget::Help),
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                Icon::new(VersyxIcon::CircleHelp)
                                    .size(px(15.))
                                    .text_color(if help_open {
                                        theme::chrome_text_selected()
                                    } else {
                                        theme::chrome_text_secondary()
                                    }),
                            )
                            .when(show_update_dot, |btn| {
                                btn.child(
                                    div()
                                        .absolute()
                                        .top(px(4.))
                                        .right(px(4.))
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(theme::chrome_status_positive())
                                        .border_1()
                                        .border_color(theme::chrome_title_bg()),
                                )
                            }),
                    )
                }),
        )
        // ==================== NATIVE WINDOWS 11 CAPTION BUTTONS ====================
        .when(!is_fullscreen, |bar| {
            bar.child(
                div()
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .w(px(1.))
                            .h(px(14.))
                            .bg(theme::chrome_divider()),
                    )
                    .child(window_caption_btn(
                        "win-minimize",
                        IconName::WindowMinimize,
                        WindowControlArea::Min,
                        false,
                    ))
                    .child(window_caption_btn(
                        "win-maximize",
                        if is_maximized {
                            IconName::WindowRestore
                        } else {
                            IconName::WindowMaximize
                        },
                        WindowControlArea::Max,
                        false,
                    ))
                    .child(window_caption_btn(
                        "win-close",
                        IconName::WindowClose,
                        WindowControlArea::Close,
                        true,
                    )),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn render_mode_segment(
    ix: usize,
    mode: ControlMode,
    current: ControlMode,
    eval_ctx: &CommandEvalContext<'_>,
    expected_sid: Option<String>,
    pad_x: f32,
    focused: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let active = mode == current;
    let av = evaluate_command(ChromeCommandId::SetControlMode(mode), eval_ctx);
    let (active_bg, active_fg) = match mode {
        ControlMode::Human => (theme::chrome_selection_bg(), theme::chrome_text_selected()),
        ControlMode::Copilot => (
            theme::chrome_status_warning_bg(),
            theme::chrome_status_warning(),
        ),
        ControlMode::Autonomous => (
            theme::chrome_status_positive_bg(),
            theme::chrome_status_positive(),
        ),
        ControlMode::Watch => (theme::chrome_selection_bg(), theme::chrome_text_selected()),
    };
    let lang = eval_ctx.lang;
    let tip = av
        .disabled_reason
        .clone()
        .unwrap_or_else(|| {
            i18n::t(
                lang,
                match mode {
                    ControlMode::Human => MsgKey::ChromeModeTipHuman,
                    ControlMode::Copilot => MsgKey::ChromeModeTipCopilot,
                    ControlMode::Autonomous => MsgKey::ChromeModeTipAuto,
                    ControlMode::Watch => MsgKey::ChromeModeTipWatch,
                },
            )
            .into_owned()
        });

    div()
        .id(("tb-mode", ix))
        .flex_none()
        .h_full()
        .px(px(pad_x))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active {
            active_bg
        } else {
            rgba(0x00000000).into()
        })
        .when(focused, |el| {
            el.border_2().border_color(theme::chrome_focus_ring())
        })
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .text_size(px(12.))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .text_color(if active {
            active_fg
        } else if !av.enabled {
            theme::chrome_text_disabled()
        } else {
            theme::chrome_text_secondary()
        })
        .when(av.enabled, |el| {
            el.cursor_pointer().hover(|s| {
                if active {
                    s
                } else {
                    s.bg(theme::chrome_hover_bg())
                        .text_color(theme::chrome_text_primary())
                }
            })
        })
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(cx.listener(move |this, _, window, cx| {
            dispatch_command(
                this,
                ChromeCommandId::SetControlMode(mode),
                expected_sid.as_deref(),
                window,
                cx,
            );
        }))
        .when(mode == ControlMode::Watch, |el| {
            el.child(Icon::new(IconName::Eye).size(px(13.)))
        })
        .child(control_mode_label(mode, lang).into_owned())
        .into_any_element()
}

fn mode_dropdown_colors(mode: ControlMode, open: bool) -> (gpui::Hsla, gpui::Hsla) {
    if open {
        return (theme::chrome_selection_bg(), theme::chrome_text_selected());
    }
    match mode {
        ControlMode::Autonomous => (
            theme::chrome_status_positive_bg(),
            theme::chrome_status_positive(),
        ),
        ControlMode::Copilot => (
            theme::chrome_status_warning_bg(),
            theme::chrome_status_warning(),
        ),
        ControlMode::Human | ControlMode::Watch => {
            (theme::chrome_selection_bg(), theme::chrome_text_selected())
        }
    }
}

fn window_caption_btn(
    id: &'static str,
    icon: IconName,
    area: WindowControlArea,
    is_close: bool,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(if is_close { 46. } else { 42. }))
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme::chrome_text_secondary())
        .window_control_area(area)
        .hover(move |s| {
            if is_close {
                s.bg(theme::window_close_hover())
                    .text_color(rgba(0xffffffff))
            } else {
                s.bg(theme::chrome_hover_bg())
                    .text_color(theme::chrome_text_primary())
            }
        })
        .active(move |s| {
            if is_close {
                s.bg(rgba(0xa82417ff)).text_color(rgba(0xffffffff))
            } else {
                s.bg(theme::chrome_pressed_bg())
                    .text_color(theme::chrome_text_primary())
            }
        })
        .child(Icon::new(icon).size(px(14.)))
}

#[allow(dead_code)]
fn _keep_sidebar_tab_import(_: SidebarTab) {}
