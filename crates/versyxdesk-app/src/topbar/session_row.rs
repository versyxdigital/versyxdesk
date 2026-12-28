//! Row 2 (`40 px`) Session Tabs & Right-Anchored Panel Controls renderer.
//!
//! Layout invariants (Spec v1.0 §§01, 02, 05, 08, 09):
//! - Always `40 px` high including bottom divider and active-tab indicator (`y = 76` total chrome).
//! - Home is pinned first; host tabs preserve source order with raised `#353739` active surface
//!   and bottom selection indicator; `"N more ▾"` appears only when `N > 0` tabs are hidden;
//!   `+` New Session sits immediately after the tab / overflow group.
//! - Right-side panel buttons (`Audio`, `Chat`, `Shell`, `Files`, `Agent`, `Fullscreen`) remain
//!   anchored to the exact same `8 px` right inset at every tab count.

use crate::assets::VersyxIcon;
use crate::state::{ActiveChromePopover, ChromeFocusTarget, VersyxDeskWorkbench};
use crate::theme;
use crate::topbar::commands::{
    ChromeCommandId, CommandEvalContext, dispatch_command, evaluate_command,
};
use crate::topbar::layout::{
    CTRL_HEIGHT, CTRL_MIN_WIDTH, OUTER_INSET, PanelItemKind, ResolvedSessionRowLayout,
    SESSION_ROW_HEIGHT, TAB_HEIGHT,
};
use crate::topbar::{AudioUiTone, audio_topbar_button_presentation, audio_ui_status};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};
use versyxdesk_core::desktop::session_manager::SESSION_MANAGER;
use versyxdesk_core::i18n::{self, MsgKey};
use versyxdesk_core::types::{HostProtocol, SessionInfo};

pub fn render_session_row(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    layout: &ResolvedSessionRowLayout,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let is_home = wb.active_session_id.is_none();
    let is_fullscreen = window.is_fullscreen();
    let chrome_focused = wb.chrome_focus.is_focused(window);
    let focus_target = if chrome_focused {
        wb.chrome_focus_target.as_ref()
    } else {
        None
    };

    let eval_ctx = CommandEvalContext::from_workbench(wb, active_info, is_fullscreen);
    let active_sid = active_info.map(|i| i.id.clone());
    let pop = wb.active_chrome_popover.as_ref();
    let overflow_open = matches!(pop, Some(ActiveChromePopover::SessionOverflowPicker));
    let new_sess_open = matches!(pop, Some(ActiveChromePopover::NewSessionPicker));
    let audio_open = matches!(pop, Some(ActiveChromePopover::Audio));

    let client_w: f32 = window.viewport_size().width.into();

    // Compute approximate horizontal anchors for popovers spawned from the left cluster.
    let mut cursor_x = OUTER_INSET + layout.home_width + layout.control_gap;
    let tab_anchors: Vec<f32> = layout
        .visible_tabs
        .iter()
        .map(|t| {
            let x = cursor_x;
            cursor_x += t.width + layout.control_gap;
            x
        })
        .collect();
    let overflow_anchor_x = cursor_x;
    if !layout.hidden_session_ids.is_empty() {
        cursor_x += layout.overflow_picker_width + layout.control_gap;
    }
    let new_session_anchor_x = cursor_x;

    div()
        .id("versyx-session-row")
        .flex_none()
        .h(px(SESSION_ROW_HEIGHT))
        .w_full()
        .bg(theme::chrome_row_bg())
        .border_b_1()
        .border_color(theme::chrome_divider())
        .px(px(OUTER_INSET))
        .flex()
        .items_center()
        .justify_between()
        .overflow_hidden()
        // ==================== LEFT CLUSTER (Home · Tabs · N more · +) ====================
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap(px(layout.control_gap))
                .overflow_hidden()
                // 1. Pinned Home tab
                .child({
                    let focused = focus_target == Some(&ChromeFocusTarget::HomeTab);
                    let home_tip = i18n::t(lang, MsgKey::ChromeHomeTip).into_owned();
                    let home_lbl = i18n::t(lang, MsgKey::ChromeHomeLabel).into_owned();
                    div()
                        .id("sr-home")
                        .relative()
                        .flex_none()
                        .h(px(TAB_HEIGHT))
                        .w(px(layout.home_width))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if is_home {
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
                            if is_home {
                                s
                            } else {
                                s.bg(theme::chrome_hover_bg())
                            }
                        })
                        .active(|s| s.bg(theme::chrome_pressed_bg()))
                        .tooltip(move |window, cx| {
                            Tooltip::new(home_tip.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.active_session.is_some() {
                                this.detach_session(window, cx);
                            } else {
                                this.close_topbar_popovers();
                                cx.notify();
                            }
                        }))
                        .child(
                            Icon::new(VersyxIcon::House)
                                .size(px(15.))
                                .text_color(if is_home {
                                    theme::chrome_text_selected()
                                } else {
                                    theme::chrome_text_secondary()
                                }),
                        )
                        .when(!layout.compact_home, |btn| {
                            btn.child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(if is_home {
                                        gpui::FontWeight::SEMIBOLD
                                    } else {
                                        gpui::FontWeight::MEDIUM
                                    })
                                    .text_color(if is_home {
                                        theme::chrome_text_selected()
                                    } else {
                                        theme::chrome_text_secondary()
                                    })
                                    .child(home_lbl),
                            )
                        })
                        .when(is_home, |btn| {
                            btn.child(
                                div()
                                    .absolute()
                                    .bottom(px(-6.))
                                    .left(px(6.))
                                    .right(px(6.))
                                    .h(px(2.))
                                    .rounded_full()
                                    .bg(theme::chrome_text_primary()),
                            )
                        })
                })
                // 2. Visible host session tabs (source order)
                .children(layout.visible_tabs.iter().enumerate().filter_map(|(ix, rtab)| {
                    let sess = wb.sessions.iter().find(|s| s.id == rtab.session_id)?;
                    let anchor_x = tab_anchors.get(ix).copied().unwrap_or(OUTER_INSET + 80.0);
                    Some(render_session_tab(
                        ix,
                        wb,
                        sess,
                        rtab,
                        anchor_x,
                        focus_target == Some(&ChromeFocusTarget::SessionTab(sess.id.clone())),
                        cx,
                    ))
                }))
                // 3. Overflow picker ("N more ▾") — shown ONLY when N > 0 tabs are hidden
                .when(!layout.hidden_session_ids.is_empty(), |strip| {
                    let hidden_n = layout.hidden_session_ids.len();
                    let focused = focus_target == Some(&ChromeFocusTarget::OverflowPicker);
                    let more_tip =
                        i18n::t_plural(lang, MsgKey::ChromeTabsMoreTip, hidden_n as u64, &[]);
                    let more_lbl =
                        i18n::t_plural(lang, MsgKey::ChromeTabsMore, hidden_n as u64, &[]);
                    let any_hidden_alert = layout.hidden_session_ids.iter().any(|hid| {
                        wb.sessions.iter().any(|s| {
                            s.id == *hid
                                && (s.video_recording.as_ref().is_some_and(|r| r.recording)
                                    || wb.all_session_leases.contains_key(&s.id)
                                    || wb
                                        .active_runs
                                        .iter()
                                        .any(|r| r.session_id == s.id && r.status.is_live())
                                    || wb
                                        .all_pending_approvals
                                        .iter()
                                        .any(|a| a.session_id == s.id))
                        })
                    });
                    strip.child(
                        div()
                            .id("sr-overflow-picker")
                            .relative()
                            .flex_none()
                            .h(px(TAB_HEIGHT))
                            .px(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(if overflow_open {
                                theme::chrome_selection_bg()
                            } else {
                                rgba(0xffffff08).into()
                            })
                            .border_1()
                            .border_color(if focused {
                                theme::chrome_focus_ring()
                            } else {
                                theme::chrome_divider()
                            })
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .cursor_pointer()
                            .hover(|s| {
                                if overflow_open {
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
                                    ActiveChromePopover::SessionOverflowPicker,
                                    Some(overflow_anchor_x),
                                    Some(ChromeFocusTarget::OverflowPicker),
                                    window,
                                    cx,
                                );
                            }))
                            .when(any_hidden_alert, |btn| {
                                btn.child(
                                    div()
                                        .flex_none()
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(theme::chrome_status_stop()),
                                )
                            })
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if overflow_open {
                                        theme::chrome_text_selected()
                                    } else {
                                        theme::chrome_text_primary()
                                    })
                                    .child(more_lbl),
                            )
                            .child(
                                Icon::new(IconName::ChevronDown)
                                    .size(px(11.))
                                    .text_color(theme::chrome_text_secondary()),
                            ),
                    )
                })
                // 4. "+" New Session button immediately following the tabs / overflow group
                .child({
                    let focused = focus_target == Some(&ChromeFocusTarget::NewSession);
                    let new_tip = i18n::t(lang, MsgKey::ChromeTabsNewTip).into_owned();
                    div()
                        .id("sr-new-session")
                        .flex_none()
                        .size(px(CTRL_HEIGHT))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if new_sess_open {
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
                            if new_sess_open {
                                s
                            } else {
                                s.bg(theme::chrome_hover_bg())
                            }
                        })
                        .active(|s| s.bg(theme::chrome_pressed_bg()))
                        .tooltip(move |window, cx| {
                            Tooltip::new(new_tip.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.toggle_chrome_popover(
                                ActiveChromePopover::NewSessionPicker,
                                Some(new_session_anchor_x),
                                Some(ChromeFocusTarget::NewSession),
                                window,
                                cx,
                            );
                        }))
                        .child(
                            Icon::new(IconName::Plus)
                                .size(px(15.))
                                .text_color(if new_sess_open {
                                    theme::chrome_text_selected()
                                } else {
                                    theme::chrome_text_secondary()
                                }),
                        )
                }),
        )
        // ==================== RIGHT CLUSTER (Fixed-Inset Panel Toggles) ====================
        .child(
            div()
                .flex_none()
                .h_full()
                .pl(px(layout.group_gap))
                .flex()
                .items_center()
                .gap(px(layout.control_gap))
                .children(layout.visible_panels.iter().copied().map(|panel| {
                    let focused = focus_target == Some(&ChromeFocusTarget::Panel(panel));
                    render_panel_button(
                        panel,
                        wb,
                        active_info,
                        &eval_ctx,
                        active_sid.clone(),
                        layout.show_panel_labels,
                        layout.show_agent_label,
                        audio_open,
                        is_fullscreen,
                        client_w,
                        focused,
                        cx,
                    )
                })),
        )
}

fn render_session_tab(
    ix: usize,
    wb: &VersyxDeskWorkbench,
    sess: &SessionInfo,
    rtab: &crate::topbar::layout::ResolvedTab,
    anchor_x: f32,
    focused: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let is_active = rtab.is_active;
    let is_recording = sess.video_recording.as_ref().is_some_and(|r| r.recording)
        || wb.playbook_recording.as_ref().is_some_and(|r| {
            r.mode == crate::state::RecorderUiMode::Recording && r.session_id == sess.id
        });
    let has_agent = wb.all_session_leases.contains_key(&sess.id)
        || wb
            .active_runs
            .iter()
            .any(|r| r.session_id == sess.id && r.status.is_live());
    let has_approval = wb
        .all_pending_approvals
        .iter()
        .any(|a| a.session_id == sess.id);
    let unread = wb.support_chat_unread.get(&sess.id).copied().unwrap_or(0);

    let dot_color = if !sess.connected {
        if sess.reconnect.is_some() || sess.approval_pending.is_some() {
            theme::chrome_status_warning()
        } else {
            theme::chrome_status_stop()
        }
    } else if sess.protocol == HostProtocol::Native
        && sess
            .telemetry
            .and_then(|t| t.rtt_ms)
            .is_some_and(|ms| ms >= 120)
    {
        theme::chrome_status_warning()
    } else {
        theme::chrome_status_positive()
    };

    let lang = wb.resolved_language;
    let endpoint = wb
        .hosts
        .iter()
        .find(|h| h.id == sess.host_id)
        .map(|h| crate::state::format_host_port(&h.hostname, h.port))
        .unwrap_or_default();
    let mut tip_parts = vec![sess.host_name.clone()];
    if !endpoint.is_empty() && sess.protocol != HostProtocol::Sandbox {
        tip_parts.push(endpoint);
    }
    if is_recording {
        tip_parts.push(i18n::t(lang, MsgKey::ChromeTabsTipRecording).into_owned());
    }
    if has_agent {
        tip_parts.push(i18n::t(lang, MsgKey::ChromeTabsTipAgent).into_owned());
    }
    if has_approval {
        tip_parts.push(i18n::t(lang, MsgKey::ChromeTabsTipApproval).into_owned());
    }
    if unread > 0 {
        tip_parts.push(i18n::t_plural(
            lang,
            MsgKey::ChromeTabsTipUnread,
            unread as u64,
            &[],
        ));
    }
    let summary = tip_parts.join(" · ");
    let tip_text = i18n::t_fmt(
        lang,
        MsgKey::ChromeTabsTipFooter,
        &[("summary", summary.as_str())],
    );
    let close_tip = i18n::t_fmt(
        lang,
        MsgKey::ChromeTabsDisconnectTip,
        &[("host", sess.host_name.as_str())],
    );

    let sid_down = sess.id.clone();
    let sid_open = sess.id.clone();
    let sid_ctx = sess.id.clone();
    let sid_close = sess.id.clone();

    div()
        .id(("sr-tab", ix))
        .relative()
        .flex_none()
        .h(px(TAB_HEIGHT))
        .w(px(rtab.width))
        .pl(px(9.))
        .pr(px(5.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if is_active {
            theme::chrome_selection_bg()
        } else {
            rgba(0x00000000).into()
        })
        .when(focused, |el| {
            el.border_2().border_color(theme::chrome_focus_ring())
        })
        .flex()
        .items_center()
        .gap(px(6.))
        .cursor_pointer()
        .hover(|s| {
            if is_active {
                s
            } else {
                s.bg(theme::chrome_hover_bg())
            }
        })
        .active(|s| s.bg(theme::chrome_pressed_bg()))
        .tooltip(move |window, cx| Tooltip::new(tip_text.clone()).build(window, cx))
        // Record pressed tab on mouse down so releasing over a different tab cancels activation (Spec §08).
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, _| {
                this.pressed_tab_id = Some(sid_down.clone());
            }),
        )
        // Right-click opens Tab Context Menu (Full name, Connection details, Reconnect, Disconnect).
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_chrome_popover(
                    ActiveChromePopover::TabContextMenu {
                        session_id: sid_ctx.clone(),
                    },
                    Some(anchor_x),
                    Some(ChromeFocusTarget::SessionTab(sid_ctx.clone())),
                    window,
                    cx,
                );
            }),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            let matches_down = this.pressed_tab_id.take().as_deref() == Some(sid_open.as_str());
            if !matches_down {
                return;
            }
            // Cancel any open session menu BEFORE retargeting (Spec §05).
            this.close_topbar_popovers();
            if this.active_session_id.as_deref() == Some(sid_open.as_str()) {
                this.focus_viewport(window, cx);
                return;
            }
            if let Some(s) = SESSION_MANAGER.get_session(&sid_open) {
                this.attach_session(s, window, cx);
            }
        }))
        // Connection glyph dot
        .child(div().flex_none().size(px(6.)).rounded_full().bg(dot_color))
        // Disambiguated single-line label
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.))
                .font_weight(if is_active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::MEDIUM
                })
                .text_color(if is_active {
                    theme::chrome_text_selected()
                } else {
                    theme::chrome_text_secondary()
                })
                .child(rtab.display_label.clone()),
        )
        // Subtle live indicators on background/active tabs
        .when(is_recording, |tab| {
            tab.child(
                div()
                    .flex_none()
                    .size(px(6.))
                    .rounded_full()
                    .bg(theme::chrome_status_stop()),
            )
        })
        .when(!is_recording && has_approval, |tab| {
            tab.child(
                div()
                    .flex_none()
                    .size(px(6.))
                    .rounded_full()
                    .bg(theme::chrome_status_warning()),
            )
        })
        .when(!is_recording && !has_approval && has_agent, |tab| {
            tab.child(
                div()
                    .flex_none()
                    .size(px(6.))
                    .rounded_full()
                    .bg(theme::chrome_status_positive()),
            )
        })
        // Close affordance (12 px glyph inside 20 px hit target)
        .child(
            div()
                .id(("sr-tab-close", ix))
                .flex_none()
                .size(px(18.))
                .rounded(px(theme::RADIUS_XS))
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme::chrome_text_secondary())
                .cursor_pointer()
                .hover(|s| {
                    s.bg(theme::chrome_status_stop_bg())
                        .text_color(theme::chrome_status_stop())
                })
                .tooltip(move |window, cx| {
                    Tooltip::new(close_tip.clone()).build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.request_close_session_tab(&sid_close, Some(anchor_x), window, cx);
                }))
                .child(Icon::new(IconName::Close).size(px(11.))),
        )
        // Bottom active-tab selection bar (flush at bottom of 40 px row)
        .when(is_active, |tab| {
            tab.child(
                div()
                    .absolute()
                    .bottom(px(-6.))
                    .left(px(6.))
                    .right(px(6.))
                    .h(px(2.))
                    .rounded_full()
                    .bg(dot_color),
            )
        })
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_panel_button(
    panel: PanelItemKind,
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    eval_ctx: &CommandEvalContext<'_>,
    expected_sid: Option<String>,
    show_panel_labels: bool,
    show_agent_label: bool,
    audio_open: bool,
    is_fullscreen: bool,
    client_w: f32,
    focused: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let lang = wb.resolved_language;
    match panel {
        PanelItemKind::Audio => {
            let audio_ui = audio_ui_status(active_info, wb.audio_muted, wb.audio_volume_percent, lang);
            let (show_speaker, tip) =
                audio_topbar_button_presentation(&audio_ui, wb.audio_volume_percent, lang);
            let av = evaluate_command(ChromeCommandId::ToggleAudioMute, eval_ctx);
            let open_pop_on_click = audio_ui.tone == AudioUiTone::Warn || !av.enabled;
            let icon = if show_speaker {
                VersyxIcon::Volume2
            } else {
                VersyxIcon::VolumeX
            };
            let icon_col = if audio_open {
                theme::chrome_text_selected()
            } else if !av.enabled && audio_ui.tone != AudioUiTone::Warn {
                theme::chrome_text_disabled()
            } else {
                match audio_ui.tone {
                    AudioUiTone::Live => theme::chrome_text_primary(),
                    AudioUiTone::Warn => theme::chrome_status_warning(),
                    AudioUiTone::Muted => theme::chrome_text_secondary(),
                }
            };
            let audio_tip = av.disabled_reason.clone().unwrap_or(tip);
            let anchor_x = (client_w - 220.0).max(OUTER_INSET);

            div()
                .id("sr-panel-audio")
                .relative()
                .flex_none()
                .size(px(CTRL_HEIGHT))
                .rounded(px(theme::RADIUS_SM))
                .bg(if audio_open {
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
                    if audio_open {
                        s
                    } else {
                        s.bg(theme::chrome_hover_bg())
                    }
                })
                .active(|s| s.bg(theme::chrome_pressed_bg()))
                .tooltip(move |window, cx| Tooltip::new(audio_tip.clone()).build(window, cx))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.toggle_chrome_popover(
                            ActiveChromePopover::Audio,
                            Some(anchor_x),
                            Some(ChromeFocusTarget::Panel(PanelItemKind::Audio)),
                            window,
                            cx,
                        );
                    }),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if open_pop_on_click {
                        this.toggle_chrome_popover(
                            ActiveChromePopover::Audio,
                            Some(anchor_x),
                            Some(ChromeFocusTarget::Panel(PanelItemKind::Audio)),
                            window,
                            cx,
                        );
                    } else {
                        dispatch_command(
                            this,
                            ChromeCommandId::ToggleAudioMute,
                            expected_sid.as_deref(),
                            window,
                            cx,
                        );
                    }
                }))
                .child(Icon::new(icon).size(px(15.)).text_color(icon_col))
                .when(
                    matches!(audio_ui.tone, AudioUiTone::Live | AudioUiTone::Warn),
                    |btn| {
                        btn.child(
                            div()
                                .absolute()
                                .top(px(4.))
                                .right(px(4.))
                                .size(px(5.))
                                .rounded_full()
                                .bg(match audio_ui.tone {
                                    AudioUiTone::Live => theme::chrome_status_positive(),
                                    AudioUiTone::Warn => theme::chrome_status_warning(),
                                    AudioUiTone::Muted => theme::chrome_text_disabled(),
                                }),
                        )
                    },
                )
                .into_any_element()
        }
        PanelItemKind::Chat => {
            let av = evaluate_command(ChromeCommandId::ToggleSupportChat, eval_ctx);
            let active = av.active;
            let unread = eval_ctx.support_chat_unread;
            let tip = av.disabled_reason.clone().unwrap_or_else(|| {
                if active {
                    i18n::t(lang, MsgKey::ChromePanelChatCloseTip).into_owned()
                } else if unread > 0 {
                    i18n::t_plural(lang, MsgKey::ChromePanelChatUnreadTip, unread as u64, &[])
                } else {
                    i18n::t(lang, MsgKey::ChromePanelChatOpenTip).into_owned()
                }
            });
            panel_toggle_btn(
                "sr-panel-chat",
                Icon::new(VersyxIcon::MessageSquare).size(px(15.)),
                show_panel_labels
                    .then(|| SharedString::from(i18n::t(lang, MsgKey::ChromePanelChat).into_owned())),
                active,
                av.enabled,
                (unread > 0).then(|| (unread.min(99).to_string(), theme::chrome_status_warning())),
                focused,
                tip,
                cx.listener(move |this, _, window, cx| {
                    dispatch_command(
                        this,
                        ChromeCommandId::ToggleSupportChat,
                        expected_sid.as_deref(),
                        window,
                        cx,
                    );
                }),
            )
        }
        PanelItemKind::Shell => {
            let av = evaluate_command(ChromeCommandId::ToggleRemoteShell, eval_ctx);
            let active = av.active;
            let live_tabs = eval_ctx.shell_live_tabs;
            let tip = av.disabled_reason.clone().unwrap_or_else(|| {
                if active {
                    i18n::t(lang, MsgKey::ChromePanelShellCloseTip).into_owned()
                } else if live_tabs > 0 {
                    i18n::t_plural(lang, MsgKey::ChromePanelShellLiveTip, live_tabs as u64, &[])
                } else {
                    i18n::t(lang, MsgKey::ChromePanelShellOpenTip).into_owned()
                }
            });
            panel_toggle_btn(
                "sr-panel-shell",
                Icon::new(IconName::SquareTerminal).size(px(15.)),
                show_panel_labels
                    .then(|| SharedString::from(i18n::t(lang, MsgKey::ChromePanelShell).into_owned())),
                active,
                av.enabled,
                (live_tabs > 0)
                    .then(|| (live_tabs.to_string(), theme::chrome_status_positive())),
                focused,
                tip,
                cx.listener(move |this, _, window, cx| {
                    dispatch_command(
                        this,
                        ChromeCommandId::ToggleRemoteShell,
                        expected_sid.as_deref(),
                        window,
                        cx,
                    );
                }),
            )
        }
        PanelItemKind::Files => {
            let av = evaluate_command(ChromeCommandId::ToggleFileBrowser, eval_ctx);
            let active = av.active;
            let tip = av.disabled_reason.clone().unwrap_or_else(|| {
                i18n::t(
                    lang,
                    if active {
                        MsgKey::ChromePanelFilesCloseTip
                    } else {
                        MsgKey::ChromePanelFilesOpenTip
                    },
                )
                .into_owned()
            });
            panel_toggle_btn(
                "sr-panel-files",
                Icon::new(VersyxIcon::Folder).size(px(15.)),
                show_panel_labels
                    .then(|| SharedString::from(i18n::t(lang, MsgKey::ChromePanelFiles).into_owned())),
                active,
                av.enabled,
                None,
                focused,
                tip,
                cx.listener(move |this, _, window, cx| {
                    dispatch_command(
                        this,
                        ChromeCommandId::ToggleFileBrowser,
                        expected_sid.as_deref(),
                        window,
                        cx,
                    );
                }),
            )
        }
        PanelItemKind::Agent => {
            let active = wb.show_sidebar;
            let tip = i18n::t(
                lang,
                if active {
                    MsgKey::ChromePanelAgentCloseTip
                } else {
                    MsgKey::ChromePanelAgentOpenTip
                },
            )
            .into_owned();
            panel_toggle_btn(
                "sr-panel-agent",
                Icon::new(IconName::Bot).size(px(15.)),
                show_agent_label
                    .then(|| SharedString::from(i18n::t(lang, MsgKey::ChromePanelAgent).into_owned())),
                active,
                true,
                None,
                focused,
                tip,
                cx.listener(move |this, _, window, cx| {
                    dispatch_command(
                        this,
                        ChromeCommandId::ToggleAgentSidebar,
                        None,
                        window,
                        cx,
                    );
                }),
            )
        }
        PanelItemKind::Fullscreen => {
            let icon = if is_fullscreen {
                VersyxIcon::Minimize2
            } else {
                VersyxIcon::Maximize2
            };
            let tip = i18n::t(
                lang,
                if is_fullscreen {
                    MsgKey::ChromePanelFullscreenExitTip
                } else {
                    MsgKey::ChromePanelFullscreenEnterTip
                },
            )
            .into_owned();
            div()
                .id("sr-panel-fullscreen")
                .flex_none()
                .size(px(CTRL_HEIGHT))
                .rounded(px(theme::RADIUS_SM))
                .bg(if is_fullscreen {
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
                .hover(|s| s.bg(theme::chrome_hover_bg()))
                .active(|s| s.bg(theme::chrome_pressed_bg()))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(|this, _, window, cx| {
                    dispatch_command(this, ChromeCommandId::ToggleFullscreen, None, window, cx);
                }))
                .child(
                    Icon::new(icon)
                        .size(px(15.))
                        .text_color(if is_fullscreen {
                            theme::chrome_text_selected()
                        } else {
                            theme::chrome_text_secondary()
                        }),
                )
                .into_any_element()
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn panel_toggle_btn(
    id: &'static str,
    icon: Icon,
    label: Option<SharedString>,
    active: bool,
    enabled: bool,
    badge: Option<(String, gpui::Hsla)>,
    focused: bool,
    tooltip: String,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let fg = if active {
        theme::chrome_text_selected()
    } else if !enabled {
        theme::chrome_text_disabled()
    } else {
        theme::chrome_text_secondary()
    };
    let has_label = label.is_some();

    div()
        .id(id)
        .flex_none()
        .h(px(CTRL_HEIGHT))
        .min_w(px(CTRL_MIN_WIDTH))
        .px(px(if has_label { 8. } else { 6. }))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active {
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
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(|s| {
                    if active {
                        s
                    } else {
                        s.bg(theme::chrome_hover_bg())
                            .text_color(theme::chrome_text_primary())
                    }
                })
                .active(|s| s.bg(theme::chrome_pressed_bg()))
        })
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_click(on_click)
        .child(icon.text_color(fg))
        .when_some(label, |btn, lbl| {
            btn.child(
                div()
                    .text_size(px(12.))
                    .font_weight(if active {
                        gpui::FontWeight::SEMIBOLD
                    } else {
                        gpui::FontWeight::MEDIUM
                    })
                    .text_color(if active {
                        theme::chrome_text_selected()
                    } else if !enabled {
                        theme::chrome_text_disabled()
                    } else {
                        theme::chrome_text_primary()
                    })
                    .child(lbl),
            )
        })
        .when_some(badge, |btn, (txt, bg_col)| {
            btn.child(
                div()
                    .px(px(4.))
                    .py(px(0.5))
                    .rounded(px(theme::RADIUS_XS))
                    .bg(bg_col)
                    .font_family(theme::MONO_FONT)
                    .text_size(px(10.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(rgba(0x0b0b0bff))
                    .child(txt),
            )
        })
        .into_any_element()
}
