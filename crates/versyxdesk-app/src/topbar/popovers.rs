//! Floating anchored popovers & menus for VersyxDesk v1.0 Chrome.
//!
//! Invariants (Spec v1.0 §§02, 03, 05, 07, 08, 09):
//! - All popovers open below their row (`36 px` titlebar or `76 px` session row), clamp inside
//!   the logical window width via `clamp_popover_left`, use `8 px` (`RADIUS_LG`) corners, and
//!   scroll internally when vertical height is tight.
//! - The click-away backdrop carries `.occlude()` and consumes Left/Right/Middle clicks and scroll
//!   events so dismissing a menu NEVER passes a click to the remote desktop underneath.
//! - Menu items evaluate availability via `topbar::commands::evaluate_command` and surface
//!   explicit disabled reasons inline.

use crate::assets::VersyxIcon;
use crate::color_picker::{self, GridColorDrag};
use crate::state::{
    ActiveChromePopover, UpdateUiState, VersyxDeskWorkbench, ViewportDrawTarget,
};
use crate::theme::{self, ScaleMode, SidebarTab};
use crate::topbar::commands::{
    ChromeCommandId, CommandAvailability, CommandEvalContext, HELP_GUIDES_DISPLAY_URL,
    dispatch_command, evaluate_command,
};
use crate::topbar::layout::{
    OUTER_INSET, PaletteButtonStyle, PanelItemKind, ResolvedChromeLayout, TITLEBAR_HEIGHT,
    TOTAL_CHROME_HEIGHT, clamp_popover_left,
};
use crate::topbar::{
    AudioUiTone, ConnectionHealthState, RttTone, active_owner_label_for_session,
    audio_popover_controls_enabled, audio_topbar_button_presentation, audio_ui_status,
    evaluate_connection_health, format_bandwidth, format_clipboard_bytes,
    format_cwnd_bytes, format_fps, format_ram_gb, format_recording_hms, format_remaining_token_ttl,
    infer_active_rdp_layout_preset, rtt_tone, telemetry_protocol_badge,
};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div, prelude::FluentBuilder as _, px, relative, rgba,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};
use versyxdesk_core::desktop::session_manager::SESSION_MANAGER;
use versyxdesk_core::types::{
    ActiveTransportKind, ControlMode, HostProtocol, HostReachabilityState, KeyboardGrabEscapeChord,
    PinchGestureMode, RdpMonitorLayoutPreset, SessionInfo, VaultLockMode,
};

/// Canonical Help menu command order shared between the Title Bar `?` popover,
/// `< 900 px` `More (···)` overflow, and `↑`/`↓`/`Enter` keyboard navigation.
pub const HELP_MENU_COMMANDS: [ChromeCommandId; 7] = [
    ChromeCommandId::OpenHelpAbout,
    ChromeCommandId::OpenHelpShortcuts,
    ChromeCommandId::OpenHelpMcp,
    ChromeCommandId::OpenHelpGuides,
    ChromeCommandId::OpenSecurityVault,
    ChromeCommandId::OpenLanguagePicker,
    ChromeCommandId::CheckUpdates,
];

fn help_guides_tooltip() -> String {
    format!("Open online Help Guides ({HELP_GUIDES_DISPLAY_URL})")
}

/// Pure deterministic resolver for the ordered keyboard-selectable commands in a menu popover.
pub(crate) fn compute_popover_commands(
    pop: &ActiveChromePopover,
    on_session: bool,
    annotation_active: bool,
    layout: Option<&ResolvedChromeLayout>,
    vault_lock_eligible: bool,
) -> Vec<ChromeCommandId> {
    match pop {
        ActiveChromePopover::ModeMenu => vec![
            ChromeCommandId::SetControlMode(ControlMode::Human),
            ChromeCommandId::SetControlMode(ControlMode::Copilot),
            ChromeCommandId::SetControlMode(ControlMode::Autonomous),
            ChromeCommandId::SetControlMode(ControlMode::Watch),
        ],
        ActiveChromePopover::InputMenu => vec![
            ChromeCommandId::SendWin,
            ChromeCommandId::SendRun,
            ChromeCommandId::SendCad,
            ChromeCommandId::OpenClipboard,
        ],
        ActiveChromePopover::MoreMenu => {
            let mut cmds = Vec::new();
            if on_session {
                cmds.extend([
                    ChromeCommandId::SavePng,
                    ChromeCommandId::ToggleKeyboardGrab,
                    ChromeCommandId::ToggleVideoRecording,
                    ChromeCommandId::OpenGridSettings,
                    ChromeCommandId::OpenZonesSettings,
                    ChromeCommandId::ToggleLaserAnnotation,
                ]);
                if annotation_active {
                    cmds.push(ChromeCommandId::ClearAnnotations);
                }
                let mut audio_in_panels_overflow = false;
                if let Some(l) = layout {
                    if !l.titlebar.show_input_in_bar {
                        cmds.extend([
                            ChromeCommandId::SendWin,
                            ChromeCommandId::SendRun,
                            ChromeCommandId::SendCad,
                            ChromeCommandId::OpenClipboard,
                        ]);
                    }
                    if !l.titlebar.show_scale_in_bar {
                        cmds.extend([
                            ChromeCommandId::SetScaleFit,
                            ChromeCommandId::SetScaleFill,
                            ChromeCommandId::SetScaleNative,
                        ]);
                    }
                    for panel in &l.session_row.overflow_panels {
                        match panel {
                            PanelItemKind::Audio => {
                                audio_in_panels_overflow = true;
                                cmds.push(ChromeCommandId::OpenAudioOptions);
                            }
                            PanelItemKind::Chat => cmds.push(ChromeCommandId::ToggleSupportChat),
                            PanelItemKind::Shell => cmds.push(ChromeCommandId::ToggleRemoteShell),
                            PanelItemKind::Files => cmds.push(ChromeCommandId::ToggleFileBrowser),
                            PanelItemKind::Agent => cmds.push(ChromeCommandId::ToggleAgentSidebar),
                            PanelItemKind::Fullscreen => cmds.push(ChromeCommandId::ToggleFullscreen),
                        }
                    }
                }
                if !audio_in_panels_overflow {
                    cmds.push(ChromeCommandId::OpenAudioOptions);
                }
                cmds.push(ChromeCommandId::TogglePrivacyCurtain);
            }
            if layout.is_some_and(|l| l.titlebar.palette_style == PaletteButtonStyle::InMore) {
                cmds.push(ChromeCommandId::OpenCommandPalette);
            }
            if layout.is_some_and(|l| !l.titlebar.show_help_in_bar) {
                cmds.extend(HELP_MENU_COMMANDS);
            }
            if vault_lock_eligible {
                cmds.push(ChromeCommandId::LockVaultNow);
            }
            cmds
        }
        ActiveChromePopover::Help => HELP_MENU_COMMANDS.to_vec(),
        _ => Vec::new(),
    }
}

/// Returns the ordered list of selectable commands inside the currently open menu popover
/// (used for `↑`/`↓` + `Enter` keyboard navigation in `state.rs`).
pub fn active_popover_commands(
    wb: &VersyxDeskWorkbench,
    layout: Option<&ResolvedChromeLayout>,
) -> Vec<ChromeCommandId> {
    let Some(pop) = wb.active_chrome_popover.as_ref() else {
        return Vec::new();
    };
    compute_popover_commands(
        pop,
        wb.active_session.is_some(),
        wb.annotation_mode.is_some(),
        layout,
        wb.vault_status.mode != VaultLockMode::DpapiOnly && !wb.vault_status.locked,
    )
}

/// Renders the active floating popover/menu above the remote desktop stage with an `.occlude()`
/// click-consuming backdrop so dismissing a menu never clicks through to the remote host.
pub fn render_topbar_popovers(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    is_connecting: bool,
    layout: Option<&ResolvedChromeLayout>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    let pop = wb.active_chrome_popover.as_ref()?.clone();
    let client_w: f32 = window.viewport_size().width.into();
    let client_h: f32 = window.viewport_size().height.into();
    let is_fullscreen = window.is_fullscreen();
    let eval_ctx = CommandEvalContext::from_workbench(wb, active_info, is_fullscreen);
    let active_sid = active_info.map(|i| i.id.clone());

    let anchored_below_session_row = matches!(
        pop,
        ActiveChromePopover::SessionOverflowPicker
            | ActiveChromePopover::NewSessionPicker
            | ActiveChromePopover::TabContextMenu { .. }
            | ActiveChromePopover::TabCloseConfirm { .. }
            | ActiveChromePopover::Audio
    );
    let top_bar_origin = if is_fullscreen {
        44.0
    } else if anchored_below_session_row {
        TOTAL_CHROME_HEIGHT
    } else {
        TITLEBAR_HEIGHT
    };
    let max_pop_h = (client_h - top_bar_origin - 16.0).max(200.0);
    let default_anchor_x = wb.popover_anchor_x.unwrap_or(client_w - 180.0);

    let popover_el: AnyElement = match pop {
        ActiveChromePopover::ConnectionDiagnostics => {
            let info = active_info?;
            render_connection_diagnostics_popover(
                wb,
                info,
                is_connecting,
                default_anchor_x,
                client_w,
                max_pop_h,
                cx,
            )
        }
        ActiveChromePopover::ModeMenu => render_mode_menu_popover(
            wb,
            &eval_ctx,
            active_sid,
            default_anchor_x,
            client_w,
            cx,
        ),
        ActiveChromePopover::InputMenu => render_input_menu_popover(
            wb,
            &eval_ctx,
            active_sid,
            default_anchor_x,
            client_w,
            cx,
        ),
        ActiveChromePopover::ScalingMenu => render_scaling_display_popover(
            wb,
            active_info,
            &eval_ctx,
            active_sid,
            default_anchor_x,
            client_w,
            max_pop_h,
            cx,
        ),
        ActiveChromePopover::MoreMenu => render_more_menu_popover(
            wb,
            active_info,
            layout,
            &eval_ctx,
            active_sid,
            default_anchor_x,
            client_w,
            max_pop_h,
            cx,
        ),
        ActiveChromePopover::RecordingControls => {
            let info = active_info?;
            render_recording_controls_popover(wb, info, default_anchor_x, client_w, cx)
        }
        ActiveChromePopover::SessionOverflowPicker => render_session_overflow_picker(
            wb,
            default_anchor_x,
            client_w,
            max_pop_h,
            cx,
        ),
        ActiveChromePopover::NewSessionPicker => render_new_session_picker(
            wb,
            default_anchor_x,
            client_w,
            max_pop_h,
            cx,
        ),
        ActiveChromePopover::TabContextMenu { session_id } => {
            if !wb.sessions.iter().any(|s| s.id == session_id) {
                return None;
            }
            render_tab_context_menu(wb, &session_id, default_anchor_x, client_w, cx)
        }
        ActiveChromePopover::TabCloseConfirm { session_id } => {
            if !wb.sessions.iter().any(|s| s.id == session_id) {
                return None;
            }
            render_tab_close_confirm(wb, &session_id, default_anchor_x, client_w, cx)
        }
        ActiveChromePopover::Clipboard => render_clipboard_popover(
            wb,
            active_info,
            default_anchor_x,
            client_w,
            window,
            cx,
        ),
        ActiveChromePopover::Grid => {
            let pop_w = 420.0f32.min(client_w - 16.0);
            let left = clamp_popover_left(default_anchor_x, pop_w, client_w, true);
            color_picker::render_grid_popover(wb, left, window, cx)
        }
        ActiveChromePopover::Zones => {
            render_zones_popover(wb, default_anchor_x, client_w, cx)
        }
        ActiveChromePopover::Audio => {
            render_audio_popover(wb, active_info, default_anchor_x, client_w, cx)
        }
        ActiveChromePopover::Help => render_help_popover(wb, default_anchor_x, client_w, cx),
        ActiveChromePopover::LanguagePicker => {
            let (top_offset, lang_max_h) = if let Some(anchor_y) = wb.popover_anchor_y {
                let desired_top = (anchor_y - top_bar_origin).max(4.0);
                let max_top = (client_h - top_bar_origin - 216.0).max(4.0);
                let clamped_top = desired_top.min(max_top);
                let avail_h = (client_h - top_bar_origin - clamped_top - 12.0).max(160.0);
                (clamped_top, avail_h)
            } else {
                (4.0, max_pop_h)
            };
            crate::language_picker::render_language_picker_popover(
                wb,
                default_anchor_x,
                top_offset,
                client_w,
                lang_max_h,
                cx,
            )
        }
    };

    // Full-window click-away backdrop starting directly below the active chrome row.
    // `.occlude()` + stop_propagation guarantees outside click dismisses locally and NEVER
    // reaches the remote desktop canvas underneath!
    let layer = div()
        .id("topbar-popover-backdrop")
        .occlude()
        .absolute()
        .top(px(top_bar_origin))
        .left_0()
        .right_0()
        .bottom_0()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_topbar_popovers_and_restore_focus(window, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_topbar_popovers_and_restore_focus(window, cx);
            }),
        )
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .on_mouse_move(cx.listener(|this, evt: &MouseMoveEvent, window, cx| {
            if this.audio_volume_dragging {
                if evt.dragging() {
                    this.update_audio_volume_from_point(evt.position, cx);
                } else {
                    this.commit_audio_volume_drag(cx);
                }
            }
            match this.grid_dragging {
                GridColorDrag::Spectrum => {
                    this.update_grid_from_spectrum_point(evt.position, window, cx);
                }
                GridColorDrag::ValueSlider => {
                    this.update_grid_from_slider_point(evt.position, window, cx);
                }
                GridColorDrag::None => {}
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.grid_dragging = GridColorDrag::None;
                this.commit_audio_volume_drag(cx);
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.grid_dragging = GridColorDrag::None;
                this.commit_audio_volume_drag(cx);
            }),
        )
        .child(popover_el);

    Some(layer.into_any_element())
}

fn popover_shell(id: &'static str, left_px: f32, width_px: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .occlude()
        .absolute()
        .top(px(4.))
        .left(px(left_px))
        .w(px(width_px))
        .max_w_full()
        .rounded(px(theme::RADIUS_LG))
        .bg(theme::chrome_title_bg())
        .border_1()
        .border_color(theme::chrome_divider())
        .shadow_lg()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
}

fn menu_section_header(title: &'static str) -> impl IntoElement {
    div()
        .px(px(8.))
        .pt(px(6.))
        .pb(px(3.))
        .font_family(theme::MONO_FONT)
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme::chrome_text_secondary())
        .child(title)
}

#[allow(clippy::too_many_arguments)]
fn menu_command_row(
    id: impl Into<gpui::ElementId>,
    icon: AnyElement,
    label: String,
    shortcut: Option<&'static str>,
    trailing_icon: Option<IconName>,
    tooltip: Option<String>,
    av: &CommandAvailability,
    selected: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let enabled = av.enabled;
    let active = av.active;
    let reason = av.disabled_reason.clone();
    let badge = av.badge.clone();

    div()
        .id(id)
        .w_full()
        .px(px(8.))
        .py(px(6.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if selected {
            theme::chrome_selection_bg()
        } else if active {
            rgba(0xffffff0a).into()
        } else {
            rgba(0x00000000).into()
        })
        .flex()
        .flex_col()
        .gap(px(2.))
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(|s| s.bg(theme::chrome_hover_bg()))
                .active(|s| s.bg(theme::chrome_pressed_bg()))
        })
        .when_some(tooltip, |el, tip| {
            el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        })
        .on_click(on_click)
        .child(
            div()
                .w_full()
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
                        .gap(px(8.))
                        .child(icon)
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.))
                                .font_weight(if active {
                                    gpui::FontWeight::SEMIBOLD
                                } else {
                                    gpui::FontWeight::MEDIUM
                                })
                                .text_color(if !enabled {
                                    theme::chrome_text_disabled()
                                } else if active || selected {
                                    theme::chrome_text_selected()
                                } else {
                                    theme::chrome_text_primary()
                                })
                                .child(label),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when_some(badge, |r, b| {
                            r.child(
                                div()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if b == "REC" {
                                        theme::chrome_status_stop_bg()
                                    } else {
                                        theme::chrome_status_positive_bg()
                                    })
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(if b == "REC" {
                                        theme::chrome_status_stop()
                                    } else {
                                        theme::chrome_status_positive()
                                    })
                                    .child(b),
                            )
                        })
                        .when(active && av.badge.is_none(), |r| {
                            r.child(
                                Icon::new(IconName::Check)
                                    .size(px(12.))
                                    .text_color(theme::chrome_status_positive()),
                            )
                        })
                        .when_some(shortcut, |r, sc| {
                            r.child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.5))
                                    .text_color(theme::chrome_text_secondary())
                                    .child(sc),
                            )
                        })
                        .when_some(trailing_icon, |r, icon_name| {
                            r.child(
                                Icon::new(icon_name)
                                    .size(px(12.))
                                    .text_color(if !enabled {
                                        theme::chrome_text_disabled()
                                    } else {
                                        theme::chrome_text_secondary()
                                    }),
                            )
                        }),
                ),
        )
        .when_some(reason, |col, msg| {
            col.child(
                div()
                    .w_full()
                    .pl(px(22.))
                    .text_size(px(11.))
                    .text_color(theme::chrome_text_disabled())
                    .child(msg),
            )
        })
        .into_any_element()
}

// ==================== 1. Connection Diagnostics Popover (Spec §07) ====================

fn render_connection_diagnostics_popover(
    wb: &VersyxDeskWorkbench,
    info: &SessionInfo,
    is_connecting: bool,
    anchor_x: f32,
    client_w: f32,
    max_h: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 316.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, false);
    let health = evaluate_connection_health(
        info,
        is_connecting,
        wb.active_session_quic_loss_delta(&info.id),
    );
    let tel = info.telemetry.unwrap_or_default();
    let stale = !info.connected;
    let dash = "—".to_string();

    let effective_transport = info.active_transport.or_else(|| {
        info.ssh_jump_via
            .as_ref()
            .map(|_| ActiveTransportKind::SshTcp)
    });
    let session_proto = telemetry_protocol_badge(info.protocol, effective_transport);

    let rtt_str = if stale {
        "—".to_string()
    } else {
        tel.rtt_ms
            .map(|ms| format!("{ms} ms"))
            .unwrap_or_else(|| "—".to_string())
    };
    let fps_str = if stale {
        "—".to_string()
    } else {
        format_fps(tel.fps)
    };
    let transfer_str = if stale || info.protocol != HostProtocol::Native {
        dash.clone()
    } else {
        format_bandwidth(tel.rx_bytes_per_sec)
    };
    let (video_str, video_enc_sub) = if stale {
        ("— / —".to_string(), None)
    } else if let Some(vc) = info.video_codec.as_ref().filter(|_| info.video_codec_supported) {
        let codec_name = match vc.active_codec {
            versyxdesk_core::types::ActiveVideoCodec::Hevc => "HEVC",
            versyxdesk_core::types::ActiveVideoCodec::H264 => "H.264",
            versyxdesk_core::types::ActiveVideoCodec::Tiles => "LZ4 Tiles",
        };
        let accel = if vc.active_codec == versyxdesk_core::types::ActiveVideoCodec::Tiles {
            "Lossless"
        } else if vc.hardware_accelerated {
            "Hardware"
        } else {
            "Software"
        };
        (format!("{codec_name} / {accel}"), vc.encoder_name.clone())
    } else if info.protocol == HostProtocol::Native {
        ("LZ4 Tiles / —".to_string(), None)
    } else {
        ("— / —".to_string(), None)
    };

    let (status_color, header_icon) = match health.state {
        ConnectionHealthState::Connected => (
            theme::chrome_status_positive(),
            Icon::new(VersyxIcon::Signal)
                .size(px(15.))
                .text_color(theme::chrome_status_positive())
                .into_any_element(),
        ),
        ConnectionHealthState::Degraded { .. } | ConnectionHealthState::Connecting => (
            theme::chrome_status_warning(),
            Icon::new(IconName::TriangleAlert)
                .size(px(15.))
                .text_color(theme::chrome_status_warning())
                .into_any_element(),
        ),
        ConnectionHealthState::Reconnecting { .. } | ConnectionHealthState::Offline => (
            theme::chrome_status_stop(),
            Icon::new(IconName::TriangleAlert)
                .size(px(15.))
                .text_color(theme::chrome_status_stop())
                .into_any_element(),
        ),
    };

    let rtt_color = if stale {
        theme::chrome_text_disabled()
    } else {
        match rtt_tone(tel.rtt_ms) {
            RttTone::Good => theme::chrome_text_primary(),
            RttTone::Warn => theme::chrome_status_warning(),
            RttTone::High => theme::chrome_status_stop(),
            RttTone::Muted => theme::chrome_text_secondary(),
        }
    };

    let scope_detail = info.token_role.and_then(|role| {
        if role == versyxdesk_core::types::TokenRole::Owner && info.token_expires_at.is_none() {
            return None;
        }
        let ttl = info
            .token_expires_at
            .as_deref()
            .and_then(format_remaining_token_ttl);
        let badge = match ttl {
            Some(t) => format!("{} · {t}", role.label()),
            None => role.label().to_string(),
        };
        Some(badge)
    });

    popover_shell("popover-connection-diagnostics", left, pop_w)
        .max_h(px(max_h))
        .min_h(px(0.))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .id("popover-diag-scroll")
                .w_full()
                .max_h(px(max_h))
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .p(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        // Header: Signal + Active Host Name + Status Badge
                        .child(
                            div()
                                .w_full()
                                .pb(px(8.))
                                .border_b_1()
                                .border_color(theme::chrome_divider())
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
                                        .gap(px(7.))
                                        .child(header_icon)
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .text_size(px(12.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::chrome_text_primary())
                                                .child(info.host_name.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(12.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(status_color)
                                        .child(health.status_badge),
                                ),
                        )
                        // Structured spec key-value rows (tabular mono digits, "—" for unknown)
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(diag_kv_row(
                                    "Remote display",
                                    format!("{} × {}", info.width, info.height),
                                    theme::chrome_text_primary(),
                                ))
                                .child(diag_kv_row(
                                    "Session",
                                    session_proto.to_string(),
                                    theme::chrome_text_primary(),
                                ))
                                .child(diag_kv_row(
                                    "Latency and frame rate",
                                    format!("{rtt_str}  /  {fps_str}"),
                                    rtt_color,
                                ))
                                .child(diag_kv_row(
                                    "Transfer rate",
                                    transfer_str,
                                    if stale {
                                        theme::chrome_text_disabled()
                                    } else {
                                        theme::chrome_text_primary()
                                    },
                                ))
                                .child(diag_kv_row(
                                    "Video",
                                    video_str,
                                    if stale {
                                        theme::chrome_text_disabled()
                                    } else {
                                        theme::chrome_text_primary()
                                    },
                                ))
                                .when_some(info.ssh_jump_via.clone(), |col, via| {
                                    col.child(diag_kv_row(
                                        "SSH bastion",
                                        via,
                                        theme::chrome_text_secondary(),
                                    ))
                                })
                                .when_some(scope_detail, |col, scope| {
                                    col.child(diag_kv_row(
                                        "Access scope",
                                        scope,
                                        if info.input_allowed {
                                            theme::chrome_text_secondary()
                                        } else {
                                            theme::chrome_status_warning()
                                        },
                                    ))
                                }),
                        )
                        // QUIC packet loss & CWND when active
                        .when(
                            !stale
                                && (info.active_transport == Some(ActiveTransportKind::Quic)
                                    || tel.quic_lost_packets.is_some()),
                            |col| {
                                let lost = tel.quic_lost_packets.unwrap_or(0);
                                let cwnd = tel
                                    .quic_cwnd_bytes
                                    .map(format_cwnd_bytes)
                                    .unwrap_or_else(|| "—".into());
                                col.child(
                                    div()
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(5.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_input())
                                        .border_1()
                                        .border_color(theme::border_subtle())
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(11.))
                                        .child(
                                            div()
                                                .text_color(theme::chrome_text_secondary())
                                                .child(format!("QUIC lost: {lost} pkts")),
                                        )
                                        .child(
                                            div()
                                                .text_color(theme::chrome_text_primary())
                                                .child(format!("CWND {cwnd}")),
                                        ),
                                )
                            },
                        )
                        // Remote Host CPU & RAM bars (Native v0.1.8+)
                        .when(
                            !stale
                                && info.protocol == HostProtocol::Native
                                && (tel.host_cpu_percent.is_some()
                                    || tel.host_ram_total_mb.is_some_and(|t| t > 0)),
                            |col| {
                                col.child(
                                    div()
                                        .w_full()
                                        .pt(px(8.))
                                        .border_t_1()
                                        .border_color(theme::chrome_divider())
                                        .flex()
                                        .flex_col()
                                        .gap(px(7.))
                                        .when_some(tel.host_cpu_percent, |sec, cpu| {
                                            let c = if cpu.is_finite() {
                                                cpu.clamp(0.0, 100.0)
                                            } else {
                                                0.0
                                            };
                                            let bar_col = if c >= 85.0 {
                                                theme::chrome_status_stop()
                                            } else if c >= 65.0 {
                                                theme::chrome_status_warning()
                                            } else {
                                                theme::chrome_status_positive()
                                            };
                                            sec.child(diag_resource_bar(
                                                "Host CPU",
                                                format!("{c:.1}%"),
                                                c / 100.0,
                                                bar_col,
                                            ))
                                        })
                                        .when(tel.host_ram_total_mb.is_some_and(|t| t > 0), |sec| {
                                            let used = tel.host_ram_used_mb.unwrap_or(0);
                                            let total = tel.host_ram_total_mb.unwrap_or(1);
                                            let pct = tel
                                                .host_ram_percent
                                                .unwrap_or(0.0)
                                                .clamp(0.0, 100.0);
                                            let bar_col = if pct >= 90.0 {
                                                theme::chrome_status_stop()
                                            } else if pct >= 75.0 {
                                                theme::chrome_status_warning()
                                            } else {
                                                theme::chrome_status_positive()
                                            };
                                            sec.child(diag_resource_bar(
                                                "Host RAM",
                                                format!("{} ({pct:.0}%)", format_ram_gb(used, total)),
                                                pct / 100.0,
                                                bar_col,
                                            ))
                                        }),
                                )
                            },
                        )
                        // Reconnect / Cancel Retry controls when disconnected or reconnecting
                        .when(stale && info.protocol != HostProtocol::Sandbox, |col| {
                            let is_reconnecting = info.reconnect.is_some();
                            col.child(
                                div()
                                    .w_full()
                                    .pt(px(8.))
                                    .border_t_1()
                                    .border_color(theme::chrome_divider())
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .id("diag-reconnect")
                                            .flex_1()
                                            .h(px(28.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::chrome_selection_bg())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.))
                                            .text_size(px(12.))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::chrome_text_primary())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::chrome_hover_bg()))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.close_topbar_popovers();
                                                this.reconnect_active_session(window, cx);
                                            }))
                                            .child(Icon::new(VersyxIcon::RefreshCw).size(px(12.5)))
                                            .child("Reconnect now"),
                                    )
                                    .when(is_reconnecting, |row| {
                                        row.child(
                                            div()
                                                .id("diag-cancel-reconnect")
                                                .h(px(28.))
                                                .px(px(10.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::chrome_status_stop_bg())
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(12.))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::chrome_status_stop())
                                                .cursor_pointer()
                                                .hover(|s| s.bg(rgba(0xff928a38)))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.cancel_active_auto_reconnect(cx);
                                                }))
                                                .child("Cancel"),
                                        )
                                    }),
                            )
                        })
                        // Footer metadata
                        .when(video_enc_sub.is_some() || info.host_version.is_some(), |col| {
                            let ver = info
                                .host_version
                                .as_deref()
                                .map(|v| format!("Host v{v}"))
                                .unwrap_or_default();
                            let footer = match (video_enc_sub, ver.is_empty()) {
                                (Some(enc), false) => format!("{ver} · {enc}"),
                                (Some(enc), true) => enc,
                                (None, false) => ver,
                                (None, true) => String::new(),
                            };
                            col.child(
                                div()
                                    .w_full()
                                    .pt(px(6.))
                                    .border_t_1()
                                    .border_color(theme::border_subtle())
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.5))
                                    .text_color(theme::chrome_text_disabled())
                                    .child(footer),
                            )
                        }),
                ),
        )
        .into_any_element()
}

fn diag_kv_row(label: &'static str, value: String, value_color: gpui::Hsla) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::chrome_text_secondary())
                .child(label),
        )
        .child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(11.5))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(value_color)
                .child(value),
        )
}

fn diag_resource_bar(
    label: &'static str,
    value: String,
    fill_frac: f32,
    fill_color: gpui::Hsla,
) -> impl IntoElement {
    let frac = fill_frac.clamp(0.0, 1.0);
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme::chrome_text_secondary())
                        .child(label),
                )
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(11.))
                        .text_color(theme::chrome_text_primary())
                        .child(value),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(4.))
                .rounded_full()
                .bg(theme::bg_pill())
                .overflow_hidden()
                .child(div().h_full().w(relative(frac)).rounded_full().bg(fill_color)),
        )
}

// ==================== 2. Mode Dropdown Popover (Spec §04 & §06) ====================

fn render_mode_menu_popover(
    wb: &VersyxDeskWorkbench,
    eval_ctx: &CommandEvalContext<'_>,
    active_sid: Option<String>,
    anchor_x: f32,
    client_w: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 248.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, false);
    let sel = wb.popover_selected_idx;

    let items = [
        (
            ControlMode::Human,
            "Human",
            "Normal local keyboard & mouse input",
            Icon::new(VersyxIcon::Keyboard).size(px(14.)),
        ),
        (
            ControlMode::Copilot,
            "Co-Pilot",
            "Review and approve each AI action",
            Icon::new(VersyxIcon::ShieldCheck).size(px(14.)),
        ),
        (
            ControlMode::Autonomous,
            "Auto",
            "Autonomous agent policy (manual start)",
            Icon::new(IconName::Bot).size(px(14.)),
        ),
        (
            ControlMode::Watch,
            "Watch",
            "View-only — remote input disabled",
            Icon::new(IconName::Eye).size(px(14.)),
        ),
    ];

    popover_shell("popover-mode-menu", left, pop_w)
        .p(px(6.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(menu_section_header("CONTROL MODE"))
        .children(items.into_iter().enumerate().map(|(ix, (mode, lbl, _desc, icon))| {
            let cmd = ChromeCommandId::SetControlMode(mode);
            let av = evaluate_command(cmd, eval_ctx);
            let sid = active_sid.clone();
            menu_command_row(
                ("mode-menu-item", ix),
                icon.text_color(if av.active {
                    theme::chrome_status_positive()
                } else if !av.enabled {
                    theme::chrome_text_disabled()
                } else {
                    theme::chrome_text_secondary()
                })
                .into_any_element(),
                lbl.to_string(),
                None,
                None,
                None,
                &av,
                sel == ix,
                cx.listener(move |this, _, window, cx| {
                    dispatch_command(this, cmd, sid.as_deref(), window, cx);
                }),
            )
        }))
        .into_any_element()
}

// ==================== 3. Input Menu Popover (Spec §03: Win, Run, CAD, Clip) ====================

fn render_input_menu_popover(
    wb: &VersyxDeskWorkbench,
    eval_ctx: &CommandEvalContext<'_>,
    active_sid: Option<String>,
    anchor_x: f32,
    client_w: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 256.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, false);
    let sel = wb.popover_selected_idx;

    let rows: [(ChromeCommandId, &str, Option<&'static str>, AnyElement); 4] = [
        (
            ChromeCommandId::SendWin,
            "Windows key",
            Some("Win"),
            Icon::new(VersyxIcon::Keyboard)
                .size(px(14.))
                .text_color(theme::chrome_text_secondary())
                .into_any_element(),
        ),
        (
            ChromeCommandId::SendRun,
            "Run dialog",
            Some("Win + R"),
            Icon::new(IconName::SquareTerminal)
                .size(px(14.))
                .text_color(theme::chrome_text_secondary())
                .into_any_element(),
        ),
        (
            ChromeCommandId::SendCad,
            "Ctrl + Alt + Del",
            Some("CAD"),
            Icon::new(VersyxIcon::ShieldCheck)
                .size(px(14.))
                .text_color(theme::chrome_status_warning())
                .into_any_element(),
        ),
        (
            ChromeCommandId::OpenClipboard,
            "Clipboard",
            None,
            Icon::new(IconName::Copy)
                .size(px(14.))
                .text_color(theme::chrome_text_secondary())
                .into_any_element(),
        ),
    ];

    popover_shell("popover-input-menu", left, pop_w)
        .p(px(6.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(menu_section_header("SEND INPUT"))
        .children(rows.into_iter().enumerate().map(|(ix, (cmd, label, sc, icon))| {
            let av = evaluate_command(cmd, eval_ctx);
            let sid = active_sid.clone();
            menu_command_row(
                ("input-menu-row", ix),
                icon,
                label.to_string(),
                sc,
                None,
                None,
                &av,
                sel == ix,
                cx.listener(move |this, _, window, cx| {
                    dispatch_command(this, cmd, sid.as_deref(), window, cx);
                }),
            )
        }))
        .into_any_element()
}

// ==================== 4. Scaling & Remote Display Popover (Spec §03) ====================

#[allow(clippy::too_many_arguments)]
fn render_scaling_display_popover(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    eval_ctx: &CommandEvalContext<'_>,
    active_sid: Option<String>,
    anchor_x: f32,
    client_w: f32,
    max_h: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 320.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, true);

    let presets: [(&str, u32, u32); 3] = [
        ("1280×720", 1280, 720),
        ("1600×900", 1600, 900),
        ("1920×1080", 1920, 1080),
    ];
    let is_native_sess = active_info.is_some_and(|i| i.protocol == HostProtocol::Native);
    let remote_monitors = active_info
        .map(|i| i.remote_monitors.clone())
        .unwrap_or_default();
    let active_mon_idx = active_info.map(|i| i.active_monitor_index).unwrap_or(0);

    let scale_choices = [
        (ScaleMode::Fit, "Fit", ChromeCommandId::SetScaleFit),
        (ScaleMode::Fill, "Fill", ChromeCommandId::SetScaleFill),
        (ScaleMode::Native, "1:1", ChromeCommandId::SetScaleNative),
    ];

    popover_shell("popover-scaling-display", left, pop_w)
        .max_h(px(max_h))
        .min_h(px(0.))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .id("popover-scaling-scroll")
                .w_full()
                .max_h(px(max_h))
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .p(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        // Section 1: Scaling Choices (clearly separated from remote monitors!)
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(menu_section_header("SCALING"))
                                .child(
                                    div()
                                        .w_full()
                                        .p(px(2.))
                                        .rounded(px(theme::RADIUS_MD))
                                        .bg(rgba(0xffffff08))
                                        .flex()
                                        .items_center()
                                        .gap(px(2.))
                                        .children(scale_choices.into_iter().enumerate().map(
                                            |(ix, (mode, lbl, cmd))| {
                                                let active = wb.scale_mode == mode;
                                                let sid = active_sid.clone();
                                                div()
                                                    .id(("scale-choice", ix))
                                                    .flex_1()
                                                    .h(px(28.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(if active {
                                                        theme::chrome_selection_bg()
                                                    } else {
                                                        rgba(0x00000000).into()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(12.))
                                                    .font_weight(if active {
                                                        gpui::FontWeight::SEMIBOLD
                                                    } else {
                                                        gpui::FontWeight::MEDIUM
                                                    })
                                                    .text_color(if active {
                                                        theme::chrome_text_selected()
                                                    } else {
                                                        theme::chrome_text_secondary()
                                                    })
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        if active {
                                                            s
                                                        } else {
                                                            s.bg(theme::chrome_hover_bg())
                                                                .text_color(theme::chrome_text_primary())
                                                        }
                                                    })
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        dispatch_command(
                                                            this,
                                                            cmd,
                                                            sid.as_deref(),
                                                            window,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(lbl)
                                            },
                                        )),
                                ),
                        )
                        // Divider separating Scaling choices from Remote Monitors list
                        .child(div().w_full().h(px(1.)).bg(theme::chrome_divider()))
                        // Section 2: Remote Monitors
                        .when(is_native_sess && remote_monitors.is_empty(), |col| {
                            col.child(
                                div()
                                    .px(px(8.))
                                    .py(px(6.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_input())
                                    .text_size(px(11.5))
                                    .text_color(theme::chrome_text_secondary())
                                    .child("Awaiting monitor list from VersyxDesk-Host…"),
                            )
                        })
                        .when(!remote_monitors.is_empty(), |col| {
                            let count = remote_monitors.len();
                            let mm_supported =
                                active_info.is_some_and(|i| i.multi_monitor_supported);
                            let sbs_active =
                                active_info.is_some_and(|i| wb.is_side_by_side_active(i));
                            let sid_for_pop = active_sid.clone().unwrap_or_default();

                            col.child(
                                div()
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
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.5))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::chrome_text_secondary())
                                                    .child(format!("REMOTE MONITORS ({count})")),
                                            )
                                            .when(count > 1 && mm_supported, |hdr| {
                                                hdr.child(
                                                    div()
                                                        .id("disp-side-by-side")
                                                        .px(px(7.))
                                                        .py(px(2.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(if sbs_active {
                                                            theme::chrome_status_positive_bg()
                                                        } else {
                                                            theme::bg_pill()
                                                        })
                                                        .border_1()
                                                        .border_color(if sbs_active {
                                                            theme::chrome_status_positive_border()
                                                        } else {
                                                            theme::chrome_divider()
                                                        })
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(10.5))
                                                        .text_color(if sbs_active {
                                                            theme::chrome_status_positive()
                                                        } else {
                                                            theme::chrome_text_secondary()
                                                        })
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::chrome_hover_bg()))
                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                            this.toggle_side_by_side_monitors(window, cx);
                                                        }))
                                                        .child(if sbs_active {
                                                            "Side-by-Side · On"
                                                        } else {
                                                            "Side-by-Side"
                                                        }),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.))
                                            .children(remote_monitors.into_iter().map(|mon| {
                                                let idx = mon.index;
                                                let is_cur = idx == active_mon_idx && !sbs_active;
                                                let is_sbs_member = sbs_active
                                                    && wb.side_by_side_monitors.contains(&idx);
                                                let is_popped = wb
                                                    .open_monitor_windows
                                                    .contains_key(&(sid_for_pop.clone(), idx));
                                                div()
                                                    .id(("disp-mon", idx as usize))
                                                    .px(px(8.))
                                                    .py(px(6.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(if is_cur || is_sbs_member {
                                                        theme::chrome_selection_bg()
                                                    } else {
                                                        rgba(0x00000000).into()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.))
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::chrome_hover_bg()))
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.focus_single_monitor(idx, window, cx);
                                                    }))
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
                                                                    .size(px(6.5))
                                                                    .rounded_full()
                                                                    .bg(if is_cur || is_sbs_member {
                                                                        theme::chrome_status_positive()
                                                                    } else {
                                                                        theme::chrome_text_disabled()
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .truncate()
                                                                    .text_size(px(12.))
                                                                    .font_weight(
                                                                        if is_cur || is_sbs_member {
                                                                            gpui::FontWeight::SEMIBOLD
                                                                        } else {
                                                                            gpui::FontWeight::MEDIUM
                                                                        },
                                                                    )
                                                                    .text_color(
                                                                        theme::chrome_text_primary(),
                                                                    )
                                                                    .child(mon.name.clone()),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.))
                                                            .child(
                                                                div()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(11.))
                                                                    .text_color(
                                                                        theme::chrome_text_secondary(),
                                                                    )
                                                                    .child(format!(
                                                                        "{}×{}",
                                                                        mon.width, mon.height
                                                                    )),
                                                            )
                                                            .when(mm_supported, |right| {
                                                                right.child(
                                                                    div()
                                                                        .id((
                                                                            "disp-mon-popout",
                                                                            idx as usize,
                                                                        ))
                                                                        .size(px(20.))
                                                                        .rounded(px(theme::RADIUS_XS))
                                                                        .bg(if is_popped {
                                                                            theme::chrome_selection_bg()
                                                                        } else {
                                                                            theme::bg_pill()
                                                                        })
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .hover(|s| {
                                                                            s.bg(theme::chrome_hover_bg())
                                                                        })
                                                                        .tooltip(move |window, cx| {
                                                                            Tooltip::new(if is_popped {
                                                                                "Focus pop-out monitor window"
                                                                            } else {
                                                                                "Pop out into separate window"
                                                                            })
                                                                            .build(window, cx)
                                                                        })
                                                                        .on_mouse_down(
                                                                            MouseButton::Left,
                                                                            |_, _, cx| {
                                                                                cx.stop_propagation()
                                                                            },
                                                                        )
                                                                        .on_click(cx.listener(
                                                                            move |this, _, window, cx| {
                                                                                cx.stop_propagation();
                                                                                this.open_or_focus_monitor_window(
                                                                                    idx, window, cx,
                                                                                );
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            Icon::new(
                                                                                IconName::ExternalLink,
                                                                            )
                                                                            .size(px(11.))
                                                                            .text_color(if is_popped {
                                                                                theme::chrome_status_positive()
                                                                            } else {
                                                                                theme::chrome_text_secondary()
                                                                            }),
                                                                        ),
                                                                )
                                                            }),
                                                    )
                                            })),
                                    ),
                            )
                        })
                        // RDP Live Multi-Monitor Layouts
                        .when_some(
                            active_info.filter(|i| i.protocol == HostProtocol::Rdp && i.connected),
                            |col, rdp_info| {
                                let tracked = wb
                                    .rdp_monitor_layout_by_session
                                    .get(&rdp_info.id)
                                    .copied();
                                let host_preset = wb
                                    .hosts
                                    .iter()
                                    .find(|h| h.id == rdp_info.host_id)
                                    .and_then(|h| h.rdp_monitor_layout);
                                let active_preset = infer_active_rdp_layout_preset(
                                    tracked,
                                    host_preset,
                                    &rdp_info.remote_monitors,
                                );
                                let layout_presets = [
                                    ("Single", RdpMonitorLayoutPreset::Single),
                                    ("Match Local", RdpMonitorLayoutPreset::MatchLocal),
                                    ("Dual 1080p", RdpMonitorLayoutPreset::Dual1080p),
                                    ("Dual 1440p", RdpMonitorLayoutPreset::Dual1440p),
                                ];
                                col.child(
                                    div()
                                        .pt(px(6.))
                                        .border_t_1()
                                        .border_color(theme::chrome_divider())
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.))
                                        .child(menu_section_header("RDP MONITOR LAYOUT"))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(5.))
                                                .children(layout_presets.into_iter().enumerate().map(
                                                    |(ix, (lbl, preset))| {
                                                        let is_act = active_preset == Some(preset);
                                                        div()
                                                            .id(("disp-rdp-layout", ix))
                                                            .px(px(8.))
                                                            .py(px(4.))
                                                            .rounded(px(theme::RADIUS_SM))
                                                            .bg(if is_act {
                                                                theme::chrome_selection_bg()
                                                            } else {
                                                                theme::bg_pill()
                                                            })
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(11.))
                                                            .text_color(theme::chrome_text_primary())
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(theme::chrome_hover_bg()))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.set_active_rdp_monitor_layout(
                                                                        preset, window, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(lbl)
                                                    },
                                                )),
                                        ),
                                )
                            },
                        )
                        // Non-Native resolution resize presets & Match Window
                        .when(!is_native_sess && active_info.is_some(), |col| {
                            col.child(
                                div()
                                    .pt(px(6.))
                                    .border_t_1()
                                    .border_color(theme::chrome_divider())
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(menu_section_header("RESOLUTION"))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(5.))
                                            .children(presets.into_iter().enumerate().map(
                                                |(ix, (lbl, w, h))| {
                                                    div()
                                                        .id(("disp-preset", ix))
                                                        .px(px(8.))
                                                        .py(px(4.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::bg_pill())
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(11.))
                                                        .text_color(theme::chrome_text_secondary())
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::chrome_hover_bg())
                                                                .text_color(theme::chrome_text_primary())
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                if let Some((nw, nh)) = this
                                                                    .request_active_session_resize(
                                                                        w, h, window, cx,
                                                                    )
                                                                {
                                                                    this.close_topbar_popovers();
                                                                    this.show_toast(
                                                                        format!(
                                                                            "Requested {nw}×{nh} display resize"
                                                                        ),
                                                                        "info",
                                                                        cx,
                                                                    );
                                                                    this.refresh_all_snapshots(cx);
                                                                }
                                                            },
                                                        ))
                                                        .child(lbl)
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .id("disp-match-window")
                                                    .px(px(8.))
                                                    .py(px(4.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::chrome_selection_bg())
                                                    .text_size(px(11.5))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::chrome_text_primary())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::chrome_hover_bg()))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.match_viewport_size(window, cx);
                                                    }))
                                                    .child("Match Window"),
                                            ),
                                    ),
                            )
                        })
                        // Native Input / Cursor / Relative Mouse / Pinch / Auto-Grab settings
                        .when(is_native_sess, |col| {
                            let rel_av =
                                evaluate_command(ChromeCommandId::ToggleRelativeMouse, eval_ctx);
                            let sid_rel = active_sid.clone();
                            col.child(
                                div()
                                    .pt(px(6.))
                                    .border_t_1()
                                    .border_color(theme::chrome_divider())
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(menu_section_header("POINTER & GRAB"))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(theme::chrome_text_primary())
                                                    .child("Remote Cursor Sync"),
                                            )
                                            .child(
                                                div()
                                                    .id("disp-cursor-sync")
                                                    .px(px(8.))
                                                    .py(px(3.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(if wb.remote_cursor_sync {
                                                        theme::chrome_status_positive_bg()
                                                    } else {
                                                        theme::bg_pill()
                                                    })
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(11.))
                                                    .text_color(if wb.remote_cursor_sync {
                                                        theme::chrome_status_positive()
                                                    } else {
                                                        theme::chrome_text_secondary()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_remote_cursor_sync(cx);
                                                    }))
                                                    .child(if wb.remote_cursor_sync {
                                                        "On"
                                                    } else {
                                                        "Off"
                                                    }),
                                            ),
                                    )
                                    .child(menu_command_row(
                                        "disp-rel-mouse-row",
                                        Icon::new(VersyxIcon::Lock)
                                            .size(px(13.5))
                                            .text_color(if rel_av.active {
                                                theme::chrome_status_positive()
                                            } else {
                                                theme::chrome_text_secondary()
                                            })
                                            .into_any_element(),
                                        "Relative Mouse Lock (3D / CAD)".into(),
                                        None,
                                        None,
                                        None,
                                        &rel_av,
                                        false,
                                        cx.listener(move |this, _, window, cx| {
                                            dispatch_command(
                                                this,
                                                ChromeCommandId::ToggleRelativeMouse,
                                                sid_rel.as_deref(),
                                                window,
                                                cx,
                                            );
                                        }),
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(theme::chrome_text_secondary())
                                                    .child("Pinch Zoom"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .children(
                                                        [
                                                            (PinchGestureMode::CtrlWheel, "Ctrl+Wheel"),
                                                            (PinchGestureMode::TouchPinch, "Touch"),
                                                        ]
                                                        .into_iter()
                                                        .enumerate()
                                                        .map(|(idx, (mode, lbl))| {
                                                            let sel = wb.pinch_gesture_mode == mode;
                                                            div()
                                                                .id(("disp-pinch", idx))
                                                                .px(px(6.))
                                                                .py(px(2.))
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(if sel {
                                                                    theme::chrome_selection_bg()
                                                                } else {
                                                                    theme::bg_pill()
                                                                })
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(10.5))
                                                                .text_color(theme::chrome_text_primary())
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.set_pinch_gesture_mode(
                                                                            mode, cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(lbl)
                                                        }),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(theme::chrome_text_secondary())
                                                    .child("Auto-Grab in Fullscreen"),
                                            )
                                            .child(
                                                div()
                                                    .id("disp-auto-grab")
                                                    .px(px(8.))
                                                    .py(px(2.5))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(if wb.auto_grab_in_fullscreen {
                                                        theme::chrome_status_positive_bg()
                                                    } else {
                                                        theme::bg_pill()
                                                    })
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.5))
                                                    .text_color(if wb.auto_grab_in_fullscreen {
                                                        theme::chrome_status_positive()
                                                    } else {
                                                        theme::chrome_text_secondary()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_auto_grab_in_fullscreen(cx);
                                                    }))
                                                    .child(if wb.auto_grab_in_fullscreen {
                                                        "On"
                                                    } else {
                                                        "Off"
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(4.))
                                            .children(
                                                KeyboardGrabEscapeChord::ALL
                                                    .into_iter()
                                                    .enumerate()
                                                    .map(|(idx, chord)| {
                                                        let sel =
                                                            wb.keyboard_grab_escape_chord == chord;
                                                        div()
                                                            .id(("disp-chord", idx))
                                                            .px(px(6.))
                                                            .py(px(3.))
                                                            .rounded(px(theme::RADIUS_SM))
                                                            .bg(if sel {
                                                                theme::chrome_selection_bg()
                                                            } else {
                                                                theme::bg_pill()
                                                            })
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(10.5))
                                                            .text_color(theme::chrome_text_primary())
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.set_keyboard_grab_escape_chord(
                                                                        chord, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(chord.label())
                                                    }),
                                            ),
                                    ),
                            )
                        }),
                ),
        )
        .into_any_element()
}

// ==================== 5. More (···) Popover (Capture, Overlays & Overflow) ====================

#[allow(clippy::too_many_arguments)]
fn render_more_menu_popover(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    layout: Option<&ResolvedChromeLayout>,
    eval_ctx: &CommandEvalContext<'_>,
    active_sid: Option<String>,
    anchor_x: f32,
    client_w: f32,
    max_h: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 276.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, true);
    let on_session = active_info.is_some();
    let is_recording = active_info
        .and_then(|i| i.video_recording.as_ref())
        .is_some_and(|r| r.recording);
    let sel_idx = wb.popover_selected_idx;
    let mut row_idx = 0usize;

    let mut next_row = |cmd: ChromeCommandId,
                        icon: AnyElement,
                        label: String,
                        shortcut: Option<&'static str>| {
        let idx = row_idx;
        row_idx += 1;
        let av = evaluate_command(cmd, eval_ctx);
        let sid = active_sid.clone();
        let (trailing_icon, tooltip) = if cmd == ChromeCommandId::OpenHelpGuides {
            (Some(IconName::ExternalLink), Some(help_guides_tooltip()))
        } else {
            (None, None)
        };
        menu_command_row(
            ("more-row", idx),
            icon,
            label,
            shortcut,
            trailing_icon,
            tooltip,
            &av,
            sel_idx == idx,
            cx.listener(move |this, _, window, cx| {
                dispatch_command(this, cmd, sid.as_deref(), window, cx);
            }),
        )
    };

    let mut content = div()
        .w_full()
        .p(px(6.))
        .flex()
        .flex_col()
        .gap(px(2.));

    if on_session {
        // Capture section: Save PNG, Grab, Start/Stop recording (Spec §03)
        content = content
            .child(menu_section_header("CAPTURE"))
            .child(next_row(
                ChromeCommandId::SavePng,
                Icon::new(VersyxIcon::Camera)
                    .size(px(14.))
                    .text_color(theme::chrome_text_secondary())
                    .into_any_element(),
                "Save PNG snapshot".into(),
                None,
            ))
            .child(next_row(
                ChromeCommandId::ToggleKeyboardGrab,
                Icon::new(VersyxIcon::Keyboard)
                    .size(px(14.))
                    .text_color(if wb.keyboard_grab_enabled {
                        theme::chrome_status_positive()
                    } else {
                        theme::chrome_text_secondary()
                    })
                    .into_any_element(),
                if wb.keyboard_grab_enabled {
                    "Release Grab All Keys".into()
                } else {
                    "Grab All Keys".into()
                },
                None,
            ))
            .child(next_row(
                ChromeCommandId::ToggleVideoRecording,
                Icon::new(VersyxIcon::Video)
                    .size(px(14.))
                    .text_color(if is_recording {
                        theme::chrome_status_stop()
                    } else {
                        theme::chrome_text_secondary()
                    })
                    .into_any_element(),
                if is_recording {
                    "Stop recording".into()
                } else {
                    "Start recording".into()
                },
                None,
            ))
            .child(div().w_full().h(px(1.)).my(px(4.)).bg(theme::chrome_divider()))
            // Overlays section: Grid, Zones, Laser (Spec §03)
            .child(menu_section_header("OVERLAYS"))
            .child(next_row(
                ChromeCommandId::OpenGridSettings,
                Icon::new(IconName::Frame)
                    .size(px(14.))
                    .text_color(if wb.show_grid {
                        theme::chrome_status_positive()
                    } else {
                        theme::chrome_text_secondary()
                    })
                    .into_any_element(),
                "Coordinate Grid…".into(),
                None,
            ))
            .child(next_row(
                ChromeCommandId::OpenZonesSettings,
                Icon::new(VersyxIcon::Layers)
                    .size(px(14.))
                    .text_color(if wb.show_overlays {
                        theme::chrome_status_positive()
                    } else {
                        theme::chrome_text_secondary()
                    })
                    .into_any_element(),
                "Regions & Zones…".into(),
                None,
            ))
            .child(next_row(
                ChromeCommandId::ToggleLaserAnnotation,
                Icon::new(VersyxIcon::Crosshair)
                    .size(px(14.))
                    .text_color(if wb.annotation_mode.is_some() {
                        theme::chrome_status_warning()
                    } else {
                        theme::chrome_text_secondary()
                    })
                    .into_any_element(),
                if wb.annotation_mode.is_some() {
                    "Exit Laser / Annotations".into()
                } else {
                    "Laser Pointer & Annotations".into()
                },
                None,
            ))
            .when(wb.annotation_mode.is_some(), |col| {
                col.child(next_row(
                    ChromeCommandId::ClearAnnotations,
                    Icon::new(IconName::Close)
                        .size(px(14.))
                        .text_color(theme::chrome_text_secondary())
                        .into_any_element(),
                    "Clear On-Screen Annotations".into(),
                    None,
                ))
            });

        // Dynamic overflow: Input (when collapsed below 700 px)
        if layout.is_some_and(|l| !l.titlebar.show_input_in_bar) {
            content = content
                .child(div().w_full().h(px(1.)).my(px(4.)).bg(theme::chrome_divider()))
                .child(menu_section_header("INPUT"))
                .child(next_row(
                    ChromeCommandId::SendWin,
                    Icon::new(VersyxIcon::Keyboard)
                        .size(px(14.))
                        .text_color(theme::chrome_text_secondary())
                        .into_any_element(),
                    "Windows key".into(),
                    Some("Win"),
                ))
                .child(next_row(
                    ChromeCommandId::SendRun,
                    Icon::new(IconName::SquareTerminal)
                        .size(px(14.))
                        .text_color(theme::chrome_text_secondary())
                        .into_any_element(),
                    "Run dialog".into(),
                    Some("Win+R"),
                ))
                .child(next_row(
                    ChromeCommandId::SendCad,
                    Icon::new(VersyxIcon::ShieldCheck)
                        .size(px(14.))
                        .text_color(theme::chrome_status_warning())
                        .into_any_element(),
                    "Ctrl + Alt + Del".into(),
                    Some("CAD"),
                ))
                .child(next_row(
                    ChromeCommandId::OpenClipboard,
                    Icon::new(IconName::Copy)
                        .size(px(14.))
                        .text_color(theme::chrome_text_secondary())
                        .into_any_element(),
                    "Clipboard…".into(),
                    None,
                ));
        }

        // Dynamic overflow: Scaling (when collapsed at extreme narrow width)
        if layout.is_some_and(|l| !l.titlebar.show_scale_in_bar) {
            content = content
                .child(div().w_full().h(px(1.)).my(px(4.)).bg(theme::chrome_divider()))
                .child(menu_section_header("SCALING"))
                .child(next_row(
                    ChromeCommandId::SetScaleFit,
                    Icon::new(VersyxIcon::Monitor)
                        .size(px(14.))
                        .text_color(theme::chrome_text_secondary())
                        .into_any_element(),
                    "Scale: Fit".into(),
                    None,
                ))
                .child(next_row(
                    ChromeCommandId::SetScaleFill,
                    Icon::new(VersyxIcon::Monitor)
                        .size(px(14.))
                        .text_color(theme::chrome_text_secondary())
                        .into_any_element(),
                    "Scale: Fill".into(),
                    None,
                ))
                .child(next_row(
                    ChromeCommandId::SetScaleNative,
                    Icon::new(VersyxIcon::Monitor)
                        .size(px(14.))
                        .text_color(theme::chrome_text_secondary())
                        .into_any_element(),
                    "Scale: 1:1".into(),
                    None,
                ));
        }

        // Dynamic overflow: Panels (Spec §04 "< 700 px: More -> Panels")
        if let Some(ov_panels) = layout.map(|l| &l.session_row.overflow_panels)
            && !ov_panels.is_empty()
        {
            content = content
                .child(div().w_full().h(px(1.)).my(px(4.)).bg(theme::chrome_divider()))
                .child(menu_section_header("PANELS"));
            for &panel in ov_panels {
                let (cmd, ic, lbl, sc) = match panel {
                    PanelItemKind::Audio => (
                        ChromeCommandId::OpenAudioOptions,
                        Icon::new(VersyxIcon::Volume2)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        "Audio options…",
                        None,
                    ),
                    PanelItemKind::Chat => (
                        ChromeCommandId::ToggleSupportChat,
                        Icon::new(VersyxIcon::MessageSquare)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        "Host Support Chat",
                        None,
                    ),
                    PanelItemKind::Shell => (
                        ChromeCommandId::ToggleRemoteShell,
                        Icon::new(IconName::SquareTerminal)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        "Remote Shell",
                        Some("Ctrl+`"),
                    ),
                    PanelItemKind::Files => (
                        ChromeCommandId::ToggleFileBrowser,
                        Icon::new(VersyxIcon::Folder)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        "Remote File Browser",
                        None,
                    ),
                    PanelItemKind::Agent => (
                        ChromeCommandId::ToggleAgentSidebar,
                        Icon::new(IconName::Bot)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        "Agent Sidebar",
                        None,
                    ),
                    PanelItemKind::Fullscreen => (
                        ChromeCommandId::ToggleFullscreen,
                        Icon::new(VersyxIcon::Maximize2)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        "Full screen",
                        Some("F11"),
                    ),
                };
                content = content.child(next_row(cmd, ic, lbl.into(), sc));
            }
        }

        // Always keep Audio options & Privacy Curtain reachable from More for keyboard/single-icon discoverability
        let audio_in_panels_overflow = layout.is_some_and(|l| {
            l.session_row
                .overflow_panels
                .contains(&PanelItemKind::Audio)
        });
        content = content
            .child(div().w_full().h(px(1.)).my(px(4.)).bg(theme::chrome_divider()))
            .child(menu_section_header("SESSION"));
        if !audio_in_panels_overflow {
            content = content.child(next_row(
                ChromeCommandId::OpenAudioOptions,
                Icon::new(VersyxIcon::Volume2)
                    .size(px(14.))
                    .text_color(theme::chrome_text_secondary())
                    .into_any_element(),
                "Audio options…".into(),
                None,
            ));
        }
        content = content.child(next_row(
            ChromeCommandId::TogglePrivacyCurtain,
            Icon::new(IconName::EyeOff)
                .size(px(14.))
                .text_color(theme::chrome_text_secondary())
                .into_any_element(),
            if active_info.is_some_and(|i| i.privacy_curtain_active) {
                "Disable Privacy Curtain".into()
            } else {
                "Enable Privacy Curtain".into()
            },
            None,
        ));
    }

    // Dynamic overflow: Command Palette & Help (at < 900 px)
    let palette_in_more =
        layout.is_some_and(|l| l.titlebar.palette_style == PaletteButtonStyle::InMore);
    let help_in_more = layout.is_some_and(|l| !l.titlebar.show_help_in_bar);
    let lock_eligible = wb.vault_status.mode != VaultLockMode::DpapiOnly && !wb.vault_status.locked;

    if palette_in_more || help_in_more || lock_eligible {
        if on_session {
            content = content.child(div().w_full().h(px(1.)).my(px(4.)).bg(theme::chrome_divider()));
        }
        content = content.child(menu_section_header("WORKBENCH"));
        if palette_in_more {
            content = content.child(next_row(
                ChromeCommandId::OpenCommandPalette,
                Icon::new(IconName::Search)
                    .size(px(14.))
                    .text_color(theme::chrome_text_secondary())
                    .into_any_element(),
                "Command Palette".into(),
                Some("Ctrl+K"),
            ));
        }
        if help_in_more {
            for cmd in HELP_MENU_COMMANDS {
                let (icon, label) = match cmd {
                    ChromeCommandId::OpenHelpAbout => (
                        Icon::new(IconName::Info)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        "About & Diagnostics".to_string(),
                    ),
                    ChromeCommandId::OpenHelpShortcuts => (
                        Icon::new(VersyxIcon::Keyboard)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        "Keyboard Shortcuts".to_string(),
                    ),
                    ChromeCommandId::OpenHelpMcp => (
                        Icon::new(IconName::SquareTerminal)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        "MCP Quick-Setup".to_string(),
                    ),
                    ChromeCommandId::OpenHelpGuides => (
                        Icon::new(VersyxIcon::BookOpen)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        "Help Guides".to_string(),
                    ),
                    ChromeCommandId::OpenSecurityVault => (
                        Icon::new(VersyxIcon::ShieldCheck)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        "Security Vault & Backup".to_string(),
                    ),
                    ChromeCommandId::OpenLanguagePicker => (
                        Icon::new(IconName::Globe)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        format!(
                            "{} ({})",
                            versyxdesk_core::i18n::t(
                                wb.resolved_language,
                                versyxdesk_core::i18n::MsgKey::LangPickerMenuRow,
                            ),
                            crate::language_picker::language_badge_code(wb.resolved_language),
                        ),
                    ),
                    ChromeCommandId::CheckUpdates => (
                        Icon::new(VersyxIcon::RefreshCw)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary())
                            .into_any_element(),
                        "Check for updates".to_string(),
                    ),
                    _ => continue,
                };
                content = content.child(next_row(cmd, icon, label, None));
            }
        }
        if lock_eligible {
            content = content.child(next_row(
                ChromeCommandId::LockVaultNow,
                Icon::new(VersyxIcon::Lock)
                    .size(px(14.))
                    .text_color(theme::chrome_text_secondary())
                    .into_any_element(),
                "Lock Security Vault".into(),
                None,
            ));
        }
    }

    popover_shell("popover-more-menu", left, pop_w)
        .max_h(px(max_h))
        .min_h(px(0.))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .id("popover-more-scroll")
                .w_full()
                .max_h(px(max_h))
                .overflow_y_scroll()
                .child(content),
        )
        .into_any_element()
}

// ==================== 6. Recording Controls Popover (Spec §07) ====================

fn render_recording_controls_popover(
    wb: &VersyxDeskWorkbench,
    info: &SessionInfo,
    anchor_x: f32,
    client_w: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 280.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, false);
    let rec = info.video_recording.as_ref();
    let duration = rec
        .map(|r| format_recording_hms(r.duration_ms))
        .unwrap_or_else(|| "00:00:00".into());
    let format_lbl = rec
        .map(|r| r.format.label())
        .unwrap_or_else(|| wb.recording_format.label());
    let codec_lbl = rec
        .and_then(|r| r.codec)
        .map(|c| c.badge_label(false))
        .unwrap_or("Awaiting keyframe");
    let frames = rec.map(|r| r.video_frames).unwrap_or(0);
    let size_mb = rec.map(|r| r.bytes_written as f64 / (1024.0 * 1024.0)).unwrap_or(0.0);
    let busy = wb.recording_busy.contains(&info.id);

    popover_shell("popover-recording-controls", left, pop_w)
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .min_w_0()
                        .child(
                            div()
                                .flex_none()
                                .size(px(8.))
                                .rounded_full()
                                .bg(theme::chrome_status_stop()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::chrome_text_primary())
                                .child(format!("Recording {}", info.host_name)),
                        ),
                )
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::chrome_status_stop())
                        .child(duration),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(diag_kv_row(
                    "Container",
                    format_lbl.to_string(),
                    theme::chrome_text_primary(),
                ))
                .child(diag_kv_row(
                    "Video stream",
                    codec_lbl.to_string(),
                    theme::chrome_text_primary(),
                ))
                .child(diag_kv_row(
                    "Captured",
                    format!("{frames} frames · {size_mb:.1} MB"),
                    theme::chrome_text_secondary(),
                )),
        )
        .child(
            div()
                .id("rec-pop-stop")
                .w_full()
                .h(px(30.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::chrome_status_stop_bg())
                .border_1()
                .border_color(theme::chrome_status_stop_border())
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::chrome_status_stop())
                .when(!busy, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(rgba(0xff928a3c)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_topbar_popovers();
                            this.toggle_session_video_recording(cx);
                        }))
                })
                .child(
                    div()
                        .size(px(8.))
                        .rounded(px(1.5))
                        .bg(theme::chrome_status_stop()),
                )
                .child(if busy {
                    "Finishing…"
                } else {
                    "Stop recording"
                }),
        )
        .into_any_element()
}

// ==================== 7. Session Overflow Picker ("N more ▾", Spec §05) ====================

fn render_session_overflow_picker(
    wb: &VersyxDeskWorkbench,
    anchor_x: f32,
    client_w: f32,
    max_h: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 312.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, false);
    let query = wb
        .session_picker_input
        .read(cx)
        .value()
        .trim()
        .to_lowercase();
    let active_sid = wb.active_session_id.as_deref();

    let matching: Vec<&SessionInfo> = wb
        .sessions
        .iter()
        .filter(|s| {
            if query.is_empty() {
                return true;
            }
            s.host_name.to_lowercase().contains(&query)
                || s.id.to_lowercase().contains(&query)
                || wb
                    .hosts
                    .iter()
                    .find(|h| h.id == s.host_id)
                    .is_some_and(|h| h.hostname.to_lowercase().contains(&query))
        })
        .collect();
    let list_max_h = (max_h - 84.0).max(120.0);

    popover_shell("popover-session-overflow", left, pop_w)
        .p(px(8.))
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
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::chrome_text_secondary())
                        .child(format!("OPEN SESSIONS ({})", wb.sessions.len())),
                )
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(theme::chrome_text_disabled())
                        .child("Ctrl+Tab"),
                ),
        )
        .child(theme::styled_compact_input(&wb.session_picker_input))
        .child(
            div()
                .w_full()
                .max_h(px(list_max_h))
                .min_h(px(0.))
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .id("session-picker-scroll")
                        .w_full()
                        .max_h(px(list_max_h))
                        .overflow_y_scroll()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .when(matching.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .px(px(8.))
                                            .py(px(10.))
                                            .text_size(px(12.))
                                            .text_color(theme::chrome_text_disabled())
                                            .child("No matching open sessions."),
                                    )
                                })
                                .children(matching.into_iter().enumerate().map(|(ix, sess)| {
                                    let is_active = active_sid == Some(sess.id.as_str());
                                    let is_rec = sess
                                        .video_recording
                                        .as_ref()
                                        .is_some_and(|r| r.recording);
                                    let owner = active_owner_label_for_session(wb, &sess.id);
                                    let pending_n = wb
                                        .all_pending_approvals
                                        .iter()
                                        .filter(|a| a.session_id == sess.id)
                                        .count();
                                    let dot_col = if sess.connected {
                                        theme::chrome_status_positive()
                                    } else if sess.reconnect.is_some() {
                                        theme::chrome_status_warning()
                                    } else {
                                        theme::chrome_status_stop()
                                    };
                                    let endpoint = wb
                                        .hosts
                                        .iter()
                                        .find(|h| h.id == sess.host_id)
                                        .map(|h| {
                                            if h.protocol == HostProtocol::Sandbox {
                                                "Windows 11 Sandbox".to_string()
                                            } else {
                                                crate::state::format_host_port(&h.hostname, h.port)
                                            }
                                        })
                                        .unwrap_or_default();
                                    let sid_open = sess.id.clone();
                                    let sid_close = sess.id.clone();

                                    div()
                                        .id(("sp-row", ix))
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if is_active {
                                            theme::chrome_selection_bg()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.))
                                        .cursor_pointer()
                                        .hover(|s| {
                                            if is_active {
                                                s
                                            } else {
                                                s.bg(theme::chrome_hover_bg())
                                            }
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.close_topbar_popovers();
                                            if let Some(s) = SESSION_MANAGER.get_session(&sid_open) {
                                                this.attach_session(s, window, cx);
                                            }
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .gap(px(7.))
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .size(px(6.5))
                                                        .rounded_full()
                                                        .bg(dot_col),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .truncate()
                                                                .text_size(px(12.))
                                                                .font_weight(if is_active {
                                                                    gpui::FontWeight::SEMIBOLD
                                                                } else {
                                                                    gpui::FontWeight::MEDIUM
                                                                })
                                                                .text_color(
                                                                    theme::chrome_text_primary(),
                                                                )
                                                                .child(sess.host_name.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .truncate()
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(10.5))
                                                                .text_color(
                                                                    theme::chrome_text_secondary(),
                                                                )
                                                                .child(endpoint),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .when(is_rec, |r| {
                                                    r.child(
                                                        div()
                                                            .px(px(4.))
                                                            .py(px(1.))
                                                            .rounded(px(theme::RADIUS_XS))
                                                            .bg(theme::chrome_status_stop_bg())
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(9.5))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(theme::chrome_status_stop())
                                                            .child("REC"),
                                                    )
                                                })
                                                .when(pending_n > 0, |r| {
                                                    r.child(
                                                        div()
                                                            .px(px(4.))
                                                            .py(px(1.))
                                                            .rounded(px(theme::RADIUS_XS))
                                                            .bg(theme::chrome_status_warning_bg())
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(9.5))
                                                            .text_color(
                                                                theme::chrome_status_warning(),
                                                            )
                                                            .child(format!("{pending_n}!")),
                                                    )
                                                })
                                                .when_some(owner, |r, o| {
                                                    r.child(
                                                        div()
                                                            .max_w(px(64.))
                                                            .truncate()
                                                            .px(px(4.))
                                                            .py(px(1.))
                                                            .rounded(px(theme::RADIUS_XS))
                                                            .bg(theme::chrome_status_positive_bg())
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(9.5))
                                                            .text_color(
                                                                theme::chrome_status_positive(),
                                                            )
                                                            .child(o),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .id(("sp-close", ix))
                                                        .size(px(20.))
                                                        .rounded(px(theme::RADIUS_XS))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_color(theme::chrome_text_secondary())
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::chrome_status_stop_bg())
                                                                .text_color(
                                                                    theme::chrome_status_stop(),
                                                                )
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.request_close_session_tab(
                                                                    &sid_close,
                                                                    Some(left),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            Icon::new(IconName::Close)
                                                                .size(px(11.)),
                                                        ),
                                                ),
                                        )
                                })),
                        ),
                ),
        )
        .into_any_element()
}

// ==================== 8. New Session Connection Picker ("+", Spec §05) ====================

fn render_new_session_picker(
    wb: &VersyxDeskWorkbench,
    anchor_x: f32,
    client_w: f32,
    max_h: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 320.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, false);
    let query = wb
        .new_session_picker_input
        .read(cx)
        .value()
        .trim()
        .to_lowercase();
    let show_sandbox = wb.is_sandbox_enabled();

    let visible_hosts: Vec<_> = wb
        .hosts
        .iter()
        .filter(|host| {
            if host.protocol == HostProtocol::Sandbox && !show_sandbox {
                return false;
            }
            if query.is_empty() {
                return true;
            }
            host.name.to_lowercase().contains(&query)
                || host.hostname.to_lowercase().contains(&query)
                || host.tags.as_deref().is_some_and(|tags| {
                    tags.iter()
                        .any(|t| t.to_lowercase().contains(&query))
                })
        })
        .collect();
    let list_max_h = (max_h - 92.0).max(120.0);

    popover_shell("popover-new-session", left, pop_w)
        .p(px(8.))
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
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::chrome_text_secondary())
                        .child("NEW SESSION"),
                )
                .child(
                    div()
                        .id("nsp-add-pc")
                        .px(px(7.))
                        .py(px(3.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::chrome_selection_bg())
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::chrome_text_primary())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::chrome_hover_bg()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_topbar_popovers();
                            this.open_new_host_modal(window, cx);
                        }))
                        .child("+ Add PC"),
                ),
        )
        .child(theme::styled_compact_input(&wb.new_session_picker_input))
        .child(
            div()
                .w_full()
                .max_h(px(list_max_h))
                .min_h(px(0.))
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .id("new-session-scroll")
                        .w_full()
                        .max_h(px(list_max_h))
                        .overflow_y_scroll()
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .when(visible_hosts.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .px(px(8.))
                                            .py(px(10.))
                                            .text_size(px(12.))
                                            .text_color(theme::chrome_text_disabled())
                                            .child("No matching saved PCs. Click + Add PC to add one."),
                                    )
                                })
                                .children(visible_hosts.into_iter().enumerate().map(|(ix, host)| {
                                    let hid = host.id.clone();
                                    let existing_sid = wb
                                        .sessions
                                        .iter()
                                        .find(|s| s.host_id == host.id)
                                        .map(|s| s.id.clone());
                                    let reach =
                                        wb.host_reachability.get(&host.id).map(|r| r.state);
                                    let dot_col = if existing_sid.is_some()
                                        || reach == Some(HostReachabilityState::Online)
                                    {
                                        theme::chrome_status_positive()
                                    } else if reach == Some(HostReachabilityState::Sleeping) {
                                        theme::chrome_status_warning()
                                    } else {
                                        theme::chrome_text_disabled()
                                    };
                                    let proto = match host.protocol {
                                        HostProtocol::Native => "Native",
                                        HostProtocol::Sandbox => "Sandbox",
                                        HostProtocol::Rdp => "RDP",
                                        HostProtocol::Vnc => "VNC",
                                    };
                                    let sub = if host.protocol == HostProtocol::Sandbox {
                                        "Built-in Windows 11 Simulator".to_string()
                                    } else {
                                        format!(
                                            "{} · {proto}",
                                            crate::state::format_host_port(&host.hostname, host.port)
                                        )
                                    };
                                    div()
                                        .id(("nsp-host", ix))
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::chrome_hover_bg()))
                                        // Clicking opens a new session tab; existing open session is
                                        // reused ONLY if the user explicitly clicks "Switch" (Spec §05).
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.close_topbar_popovers();
                                            this.launch_new_session_for_host(&hid, window, cx);
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .gap(px(7.))
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .size(px(6.5))
                                                        .rounded_full()
                                                        .bg(dot_col),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .truncate()
                                                                .text_size(px(12.))
                                                                .font_weight(
                                                                    gpui::FontWeight::MEDIUM,
                                                                )
                                                                .text_color(
                                                                    theme::chrome_text_primary(),
                                                                )
                                                                .child(host.name.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .truncate()
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(10.5))
                                                                .text_color(
                                                                    theme::chrome_text_secondary(),
                                                                )
                                                                .child(sub),
                                                        ),
                                                ),
                                        )
                                        .when_some(existing_sid, |row, sid_switch| {
                                            row.child(
                                                div()
                                                    .id(("nsp-switch", ix))
                                                    .flex_none()
                                                    .px(px(7.))
                                                    .py(px(3.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::chrome_status_positive_bg())
                                                    .border_1()
                                                    .border_color(
                                                        theme::chrome_status_positive_border(),
                                                    )
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.5))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::chrome_status_positive())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(rgba(0x72e2ac38)))
                                                    .tooltip(|window, cx| {
                                                        Tooltip::new(
                                                            "Switch to existing open session tab",
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation()
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            cx.stop_propagation();
                                                            this.close_topbar_popovers();
                                                            if let Some(s) =
                                                                SESSION_MANAGER
                                                                    .get_session(&sid_switch)
                                                            {
                                                                this.attach_session(s, window, cx);
                                                            }
                                                        },
                                                    ))
                                                    .child("Switch"),
                                            )
                                        })
                                })),
                        ),
                ),
        )
        .into_any_element()
}

// ==================== 9. Tab Context Menu (Right-click / Menu key, Spec §05) ====================

fn render_tab_context_menu(
    wb: &VersyxDeskWorkbench,
    session_id: &str,
    anchor_x: f32,
    client_w: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let Some(sess) = wb.sessions.iter().find(|s| s.id == session_id) else {
        return div().into_any_element();
    };
    let pop_w = 248.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, false);
    let endpoint = wb
        .hosts
        .iter()
        .find(|h| h.id == sess.host_id)
        .map(|h| {
            if h.protocol == HostProtocol::Sandbox {
                "Windows 11 Sandbox".to_string()
            } else {
                crate::state::format_host_port(&h.hostname, h.port)
            }
        })
        .unwrap_or_default();
    let sid_details = sess.id.clone();
    let sid_recon = sess.id.clone();
    let sid_close = sess.id.clone();
    let can_reconnect = !sess.connected && sess.protocol != HostProtocol::Sandbox;

    popover_shell("popover-tab-context", left, pop_w)
        .p(px(6.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .px(px(8.))
                .py(px(6.))
                .border_b_1()
                .border_color(theme::chrome_divider())
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::chrome_text_primary())
                        .child(sess.host_name.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(theme::chrome_text_secondary())
                        .child(endpoint),
                ),
        )
        .child(
            div()
                .id("tab-ctx-details")
                .w_full()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(theme::RADIUS_SM))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::chrome_text_primary())
                .cursor_pointer()
                .hover(|s| s.bg(theme::chrome_hover_bg()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_topbar_popovers();
                    if this.active_session_id.as_deref() != Some(sid_details.as_str())
                        && let Some(s) = SESSION_MANAGER.get_session(&sid_details)
                    {
                        this.attach_session(s, window, cx);
                    }
                    this.open_chrome_popover(
                        ActiveChromePopover::ConnectionDiagnostics,
                        Some(44.0),
                        None,
                        window,
                        cx,
                    );
                }))
                .child(
                    Icon::new(VersyxIcon::Signal)
                        .size(px(14.))
                        .text_color(theme::chrome_text_secondary()),
                )
                .child("Connection details"),
        )
        .when(can_reconnect, |menu| {
            menu.child(
                div()
                    .id("tab-ctx-reconnect")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(theme::RADIUS_SM))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::chrome_text_primary())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::chrome_hover_bg()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_topbar_popovers();
                        if this.active_session_id.as_deref() != Some(sid_recon.as_str())
                            && let Some(s) = SESSION_MANAGER.get_session(&sid_recon)
                        {
                            this.attach_session(s, window, cx);
                        }
                        this.reconnect_active_session(window, cx);
                    }))
                    .child(
                        Icon::new(VersyxIcon::RefreshCw)
                            .size(px(14.))
                            .text_color(theme::chrome_text_secondary()),
                    )
                    .child("Reconnect"),
            )
        })
        .child(div().w_full().h(px(1.)).my(px(2.)).bg(theme::chrome_divider()))
        .child(
            div()
                .id("tab-ctx-disconnect")
                .w_full()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(theme::RADIUS_SM))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::chrome_status_stop())
                .cursor_pointer()
                .hover(|s| s.bg(theme::chrome_status_stop_bg()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_topbar_popovers();
                    this.request_close_session_tab(&sid_close, Some(left), window, cx);
                }))
                .child(
                    Icon::new(IconName::Close)
                        .size(px(14.))
                        .text_color(theme::chrome_status_stop()),
                )
                .child("Disconnect"),
        )
        .into_any_element()
}

// ==================== 10. Active-Work Tab Close Confirmation (Spec §05) ====================

fn render_tab_close_confirm(
    wb: &VersyxDeskWorkbench,
    session_id: &str,
    anchor_x: f32,
    client_w: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let Some(sess) = wb.sessions.iter().find(|s| s.id == session_id) else {
        return div().into_any_element();
    };
    let pop_w = 292.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, false);
    let reason = wb
        .session_has_active_work(session_id)
        .unwrap_or("active session work");
    let sid_confirm = sess.id.clone();

    popover_shell("popover-tab-close-confirm", left, pop_w)
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .size(px(15.))
                        .text_color(theme::chrome_status_warning()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::chrome_text_primary())
                        .child(format!("Disconnect {}?", sess.host_name)),
                ),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::chrome_text_secondary())
                .child(format!(
                    "This session has {reason}. Disconnecting will stop it immediately."
                )),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .child(
                    div()
                        .id("tab-close-cancel")
                        .h(px(28.))
                        .px(px(10.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_pill())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::chrome_text_primary())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::chrome_hover_bg()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_topbar_popovers_and_restore_focus(window, cx);
                        }))
                        .child("Keep open"),
                )
                .child(
                    div()
                        .id("tab-close-confirm")
                        .h(px(28.))
                        .px(px(10.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::chrome_status_stop_bg())
                        .border_1()
                        .border_color(theme::chrome_status_stop_border())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::chrome_status_stop())
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xff928a3c)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_topbar_popovers();
                            this.confirm_close_session_tab(&sid_confirm, window, cx);
                        }))
                        .child("Stop & Disconnect"),
                ),
        )
        .into_any_element()
}

// ==================== 11. Preserved Existing Popovers (Clipboard, Zones, Audio, Help) ====================

fn render_clipboard_popover(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    anchor_x: f32,
    client_w: f32,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 388.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, true);
    let remote_img_meta = active_info.and_then(|i| i.clipboard_image.clone());
    let is_legacy = active_info.is_some_and(|i| {
        i.protocol == HostProtocol::Native && i.connected && !i.clipboard_image_supported
    });
    let auto_sync = wb.clipboard_auto_sync;

    popover_shell("popover-clipboard", left, pop_w)
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .overflow_hidden()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::chrome_text_primary())
                        .child("Clipboard Sync"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("clip-auto-sync")
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if auto_sync {
                                    theme::chrome_status_positive_bg()
                                } else {
                                    theme::bg_pill()
                                })
                                .border_1()
                                .border_color(if auto_sync {
                                    theme::chrome_status_positive_border()
                                } else {
                                    theme::chrome_divider()
                                })
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_clipboard_auto_sync(cx);
                                }))
                                .child(div().size(px(5.5)).rounded_full().bg(if auto_sync {
                                    theme::chrome_status_positive()
                                } else {
                                    theme::chrome_text_disabled()
                                }))
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(10.5))
                                        .text_color(if auto_sync {
                                            theme::chrome_status_positive()
                                        } else {
                                            theme::chrome_text_secondary()
                                        })
                                        .child(if auto_sync {
                                            "Auto-Sync On"
                                        } else {
                                            "Auto-Sync Off"
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .id("clip-close")
                                .p(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::chrome_hover_bg()))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_topbar_popovers_and_restore_focus(window, cx);
                                }))
                                .child(
                                    Icon::new(IconName::Close)
                                        .size(px(13.))
                                        .text_color(theme::chrome_text_secondary()),
                                ),
                        ),
                ),
        )
        .when_some(remote_img_meta, |col, meta| {
            col.child(
                div()
                    .w_full()
                    .px(px(9.))
                    .py(px(7.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::bg_input())
                    .border_1()
                    .border_color(theme::chrome_divider())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::chrome_text_primary())
                                    .child("Synced Clipboard Image"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.5))
                                    .text_color(theme::chrome_text_secondary())
                                    .child(format!(
                                        "{}×{} · {}",
                                        meta.width,
                                        meta.height,
                                        format_clipboard_bytes(meta.bytes_len)
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("clip-copy-image")
                            .flex_none()
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::chrome_selection_bg())
                            .text_size(px(11.5))
                            .text_color(theme::chrome_text_primary())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::chrome_hover_bg()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.copy_remote_image_to_local(cx);
                            }))
                            .child("Copy Image"),
                    ),
            )
        })
        .when(is_legacy, |col| {
            col.child(
                div()
                    .text_size(px(11.))
                    .text_color(theme::chrome_text_disabled())
                    .child("Image clipboard sync requires VersyxDesk-Host v0.1.8+."),
            )
        })
        .child(theme::styled_textarea(&wb.clipboard_input, 110., window, cx))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(4.))
                .child(
                    div()
                        .id("clip-local-to-pc")
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(theme::RADIUS_SM))
                        .text_size(px(11.5))
                        .text_color(theme::chrome_text_secondary())
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme::chrome_hover_bg())
                                .text_color(theme::chrome_text_primary())
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.paste_from_local_clipboard(window, cx);
                        }))
                        .child("Sync Local → PC"),
                )
                .child(
                    div()
                        .id("clip-copy-local")
                        .px(px(8.))
                        .py(px(5.))
                        .rounded(px(theme::RADIUS_SM))
                        .text_size(px(11.5))
                        .text_color(theme::chrome_text_secondary())
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme::chrome_hover_bg())
                                .text_color(theme::chrome_text_primary())
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pull_remote_clipboard_to_local(window, cx);
                        }))
                        .child("Copy Text"),
                )
                .child(
                    div()
                        .id("clip-push-pc")
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::chrome_selection_bg())
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::chrome_text_primary())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::chrome_hover_bg()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.sync_clipboard_to_remote(window, cx);
                        }))
                        .child("Push Text"),
                ),
        )
        .into_any_element()
}

fn render_zones_popover(
    wb: &VersyxDeskWorkbench,
    anchor_x: f32,
    client_w: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 280.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, true);
    let region_count = wb.active_host_regions.len();
    let zone_count = wb.active_host_guardrails.protected_zones.len();
    let overlays_on = wb.show_overlays;

    popover_shell("popover-zones", left, pop_w)
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::chrome_text_primary())
                        .child("Regions & Zones"),
                )
                .child(
                    div()
                        .id("zones-pop-toggle")
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if overlays_on {
                            theme::sky_bg()
                        } else {
                            theme::bg_pill()
                        })
                        .border_1()
                        .border_color(if overlays_on {
                            theme::sky_border()
                        } else {
                            theme::chrome_divider()
                        })
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_overlays(cx);
                        }))
                        .child(
                            Icon::new(if overlays_on {
                                IconName::Eye
                            } else {
                                IconName::EyeOff
                            })
                            .size(px(12.))
                            .text_color(if overlays_on {
                                theme::sky_300()
                            } else {
                                theme::chrome_text_secondary()
                            }),
                        )
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.5))
                                .text_color(if overlays_on {
                                    theme::sky_200()
                                } else {
                                    theme::chrome_text_secondary()
                                })
                                .child(if overlays_on {
                                    "Overlays On"
                                } else {
                                    "Overlays Off"
                                }),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_input())
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme::chrome_text_secondary())
                                .child("Regions"),
                        )
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(11.5))
                                .text_color(theme::sky_300())
                                .child(region_count.to_string()),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_input())
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme::chrome_text_secondary())
                                .child("No-Click"),
                        )
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(11.5))
                                .text_color(theme::chrome_status_warning())
                                .child(zone_count.to_string()),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .id("zones-pop-draw-region")
                        .w_full()
                        .px(px(9.))
                        .py(px(7.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::sky_bg())
                        .border_1()
                        .border_color(theme::sky_border())
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::sky_bg_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.start_viewport_draw(
                                ViewportDrawTarget::SavedRegion { editing_name: None },
                                window,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::sky_200())
                                .child("+ Draw Saved Region"),
                        )
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.5))
                                .text_color(theme::sky_300())
                                .child("AI / OCR"),
                        ),
                )
                .child(
                    div()
                        .id("zones-pop-draw-zone")
                        .w_full()
                        .px(px(9.))
                        .py(px(7.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::chrome_status_warning_bg())
                        .border_1()
                        .border_color(theme::chrome_status_warning_border())
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffd28b36)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.start_viewport_draw(
                                ViewportDrawTarget::new_protected_zone(),
                                window,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::chrome_status_warning())
                                .child("+ Draw Protected Zone"),
                        )
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.5))
                                .text_color(theme::chrome_status_warning())
                                .child("No-Click"),
                        ),
                ),
        )
        .child(
            div()
                .id("zones-pop-manage")
                .w_full()
                .pt(px(6.))
                .border_t_1()
                .border_color(theme::chrome_divider())
                .px(px(6.))
                .py(px(5.))
                .rounded(px(theme::RADIUS_SM))
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(|s| s.bg(theme::chrome_hover_bg()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_topbar_popovers();
                    this.show_sidebar = true;
                    this.sidebar_tab = SidebarTab::Controls;
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::chrome_text_secondary())
                        .child("Manage in Controls"),
                )
                .child(
                    Icon::new(IconName::ChevronRight)
                        .size(px(12.))
                        .text_color(theme::chrome_text_disabled()),
                ),
        )
        .into_any_element()
}

fn render_audio_popover(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    anchor_x: f32,
    client_w: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 276.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, true);
    let audio_ui = audio_ui_status(active_info, wb.audio_muted, wb.audio_volume_percent);
    let pct = wb.audio_volume_percent.min(100);
    let effective_muted = wb.is_active_audio_effectively_muted();
    let fill_frac = if effective_muted {
        0.0
    } else {
        f32::from(pct) / 100.0
    };
    let slider_bounds = wb.audio_slider_bounds.clone();
    let (badge_bg, badge_fg) = match audio_ui.tone {
        AudioUiTone::Live => (
            theme::chrome_status_positive_bg(),
            theme::chrome_status_positive(),
        ),
        AudioUiTone::Warn => (
            theme::chrome_status_warning_bg(),
            theme::chrome_status_warning(),
        ),
        AudioUiTone::Muted => (theme::bg_pill(), theme::chrome_text_secondary()),
    };

    popover_shell("popover-audio", left, pop_w)
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(10.))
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
                        .gap(px(6.))
                        .child(
                            Icon::new(if audio_topbar_button_presentation(&audio_ui, pct).0 {
                                VersyxIcon::Volume2
                            } else {
                                VersyxIcon::VolumeX
                            })
                            .size(px(14.))
                            .text_color(theme::chrome_text_primary()),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::chrome_text_primary())
                                .child("Remote Audio"),
                        ),
                )
                .child(
                    div()
                        .px(px(7.))
                        .py(px(2.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(badge_bg)
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(badge_fg)
                        .child(audio_ui.badge),
                ),
        )
        .when(audio_popover_controls_enabled(active_info, &audio_ui), |col| {
            col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .id("audio-pop-mute")
                                    .flex_none()
                                    .size(px(28.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if effective_muted {
                                        theme::chrome_selection_bg()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::chrome_hover_bg()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_audio_mute(cx);
                                    }))
                                    .child(
                                        Icon::new(if effective_muted || pct == 0 {
                                            VersyxIcon::VolumeX
                                        } else {
                                            VersyxIcon::Volume2
                                        })
                                        .size(px(14.))
                                        .text_color(theme::chrome_text_primary()),
                                    ),
                            )
                            .child(
                                div()
                                    .id("audio-volume-slider")
                                    .relative()
                                    .flex_1()
                                    .h(px(22.))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, evt: &MouseDownEvent, _, cx| {
                                            this.audio_volume_dragging = true;
                                            this.update_audio_volume_from_point(evt.position, cx);
                                            cx.stop_propagation();
                                        }),
                                    )
                                    .child(
                                        div()
                                            .relative()
                                            .w_full()
                                            .h(px(4.))
                                            .rounded_full()
                                            .bg(theme::chrome_selection_bg())
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .h_full()
                                                    .w(relative(fill_frac))
                                                    .bg(theme::chrome_text_primary()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .left(relative(fill_frac))
                                            .ml(px(-5.5))
                                            .size(px(11.))
                                            .rounded_full()
                                            .bg(theme::chrome_text_primary()),
                                    )
                                    .child(
                                        canvas(
                                            |bounds, _, _| bounds,
                                            move |bounds, _, _, _| {
                                                slider_bounds.set(Some(bounds));
                                            },
                                        )
                                        .absolute()
                                        .inset_0(),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(34.))
                                    .text_right()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(11.5))
                                    .text_color(theme::chrome_text_primary())
                                    .child(if effective_muted {
                                        "0%".to_string()
                                    } else {
                                        format!("{pct}%")
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .children(
                                [
                                    ("Mute", 0u8, true),
                                    ("25%", 25, false),
                                    ("50%", 50, false),
                                    ("75%", 75, false),
                                    ("100%", 100, false),
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(ix, (lbl, preset_pct, is_mute))| {
                                    let sel = if is_mute {
                                        effective_muted
                                    } else {
                                        !effective_muted && pct == preset_pct
                                    };
                                    div()
                                        .id(("audio-preset", ix))
                                        .flex_1()
                                        .py(px(4.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if sel {
                                            theme::chrome_selection_bg()
                                        } else {
                                            theme::bg_pill()
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(10.5))
                                        .text_color(theme::chrome_text_primary())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::chrome_hover_bg()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if is_mute {
                                                this.set_audio_muted_state(true, cx);
                                            } else {
                                                this.set_audio_volume_live(preset_pct, true, cx);
                                            }
                                        }))
                                        .child(lbl)
                                }),
                            ),
                    ),
            )
        })
        .when_some(audio_ui.detail, |col, msg| {
            col.child(
                div()
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::bg_input())
                    .text_size(px(11.5))
                    .text_color(if audio_ui.tone == AudioUiTone::Warn {
                        theme::chrome_status_warning()
                    } else {
                        theme::chrome_text_secondary()
                    })
                    .child(msg),
            )
        })
        .into_any_element()
}

fn render_help_popover(
    wb: &VersyxDeskWorkbench,
    anchor_x: f32,
    client_w: f32,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let pop_w = 248.0f32.min(client_w - 16.0);
    let left = clamp_popover_left(anchor_x, pop_w, client_w, true);
    let current_ver = versyxdesk_core::core_version();
    let sel = wb.popover_selected_idx;

    let (update_label, update_badge, update_live) = match &wb.update_state {
        UpdateUiState::Checking => ("Checking for updates…", None, false),
        UpdateUiState::Available { release } if !wb.is_version_skipped(&release.version) => (
            "Update available",
            Some(format!("v{}", release.version)),
            true,
        ),
        UpdateUiState::Downloading { release, .. } => (
            "Downloading update…",
            Some(format!("v{}", release.version)),
            false,
        ),
        UpdateUiState::ReadyToInstall { release, .. } => (
            "Restart to update",
            Some(format!("v{}", release.version)),
            true,
        ),
        UpdateUiState::Installing { release } => (
            "Installing update…",
            Some(format!("v{}", release.version)),
            false,
        ),
        _ => ("Check for updates", None, false),
    };

    let vault_badge = match wb.vault_status.mode {
        VaultLockMode::DpapiOnly => "DPAPI",
        VaultLockMode::WindowsHello => "Hello",
        VaultLockMode::Passphrase => "Pass",
    };
    let sandbox_enabled = wb.is_sandbox_enabled();

    #[derive(Clone, Copy)]
    enum HelpBadgeTone {
        Neutral,
        Positive,
        Warning,
    }

    type HelpRowClick = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>;
    let help_row = |id: &'static str,
                    idx: usize,
                    icon: AnyElement,
                    title: String,
                    badge: Option<(&str, HelpBadgeTone)>,
                    trailing_icon: Option<IconName>,
                    tooltip: Option<String>,
                    on_click: HelpRowClick| {
        div()
            .id(id)
            .w_full()
            .px(px(8.))
            .py(px(6.))
            .rounded(px(theme::RADIUS_SM))
            .bg(if sel == idx {
                theme::chrome_selection_bg()
            } else {
                rgba(0x00000000).into()
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::chrome_hover_bg()))
            .when_some(tooltip, |el, tip| {
                el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            })
            .on_click(move |e, w, cx| on_click(e, w, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::chrome_text_primary())
                            .child(title),
                    ),
            )
            .when_some(badge, |r, (txt, tone)| {
                let (bg, fg) = match tone {
                    HelpBadgeTone::Positive => (
                        theme::chrome_status_positive_bg(),
                        theme::chrome_status_positive(),
                    ),
                    HelpBadgeTone::Warning => (
                        theme::chrome_status_warning_bg(),
                        theme::chrome_status_warning(),
                    ),
                    HelpBadgeTone::Neutral => (theme::bg_pill(), theme::chrome_text_secondary()),
                };
                r.child(
                    div()
                        .flex_none()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(bg)
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.))
                        .text_color(fg)
                        .child(txt.to_string()),
                )
            })
            .when_some(trailing_icon, |r, icon_name| {
                r.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .child(
                            Icon::new(icon_name)
                                .size(px(12.))
                                .text_color(theme::chrome_text_secondary()),
                        ),
                )
            })
    };

    let mut menu = popover_shell("popover-help", left, pop_w)
        .p(px(6.))
        .flex()
        .flex_col()
        .gap(px(2.));

    for (idx, cmd) in HELP_MENU_COMMANDS.into_iter().enumerate() {
        if cmd == ChromeCommandId::CheckUpdates {
            menu = menu.child(div().w_full().h(px(1.)).my(px(4.)).bg(theme::chrome_divider()));
        }
        let (id, icon, title, badge, trailing_icon, tooltip) = match cmd {
            ChromeCommandId::OpenHelpAbout => (
                "help-about",
                Icon::new(IconName::Info)
                    .size(px(14.))
                    .text_color(theme::chrome_text_secondary())
                    .into_any_element(),
                "About & Diagnostics".to_string(),
                None,
                None,
                None,
            ),
            ChromeCommandId::OpenHelpShortcuts => (
                "help-shortcuts",
                Icon::new(VersyxIcon::Keyboard)
                    .size(px(14.))
                    .text_color(theme::chrome_text_secondary())
                    .into_any_element(),
                "Keyboard Shortcuts".to_string(),
                None,
                None,
                None,
            ),
            ChromeCommandId::OpenHelpMcp => (
                "help-mcp",
                Icon::new(IconName::SquareTerminal)
                    .size(px(14.))
                    .text_color(theme::chrome_text_secondary())
                    .into_any_element(),
                "MCP Quick-Setup".to_string(),
                None,
                None,
                None,
            ),
            ChromeCommandId::OpenHelpGuides => (
                "help-guides",
                Icon::new(VersyxIcon::BookOpen)
                    .size(px(14.))
                    .text_color(theme::chrome_text_secondary())
                    .into_any_element(),
                "Help Guides".to_string(),
                None,
                Some(IconName::ExternalLink),
                Some(help_guides_tooltip()),
            ),
            ChromeCommandId::OpenSecurityVault => (
                "help-vault",
                Icon::new(VersyxIcon::ShieldCheck)
                    .size(px(14.))
                    .text_color(theme::chrome_text_secondary())
                    .into_any_element(),
                "Security Vault & Backup".to_string(),
                Some((vault_badge, HelpBadgeTone::Neutral)),
                None,
                None,
            ),
            ChromeCommandId::OpenLanguagePicker => (
                "help-language",
                Icon::new(IconName::Globe)
                    .size(px(14.))
                    .text_color(theme::chrome_text_secondary())
                    .into_any_element(),
                versyxdesk_core::i18n::t(
                    wb.resolved_language,
                    versyxdesk_core::i18n::MsgKey::LangPickerMenuRow,
                )
                .into_owned(),
                Some((
                    crate::language_picker::language_badge_code(wb.resolved_language),
                    if wb.resolved_language.pseudo {
                        HelpBadgeTone::Warning
                    } else {
                        HelpBadgeTone::Neutral
                    },
                )),
                Some(IconName::ChevronRight),
                Some(
                    versyxdesk_core::i18n::t(
                        wb.resolved_language,
                        versyxdesk_core::i18n::MsgKey::LangPickerTriggerTooltip,
                    )
                    .into_owned(),
                ),
            ),
            ChromeCommandId::CheckUpdates => (
                "help-updates",
                Icon::new(if update_live {
                    VersyxIcon::Download
                } else {
                    VersyxIcon::RefreshCw
                })
                .size(px(14.))
                .text_color(if update_live {
                    theme::chrome_status_positive()
                } else {
                    theme::chrome_text_secondary()
                })
                .into_any_element(),
                update_label.to_string(),
                update_badge.as_deref().map(|b| {
                    (
                        b,
                        if update_live {
                            HelpBadgeTone::Positive
                        } else {
                            HelpBadgeTone::Neutral
                        },
                    )
                }),
                None,
                None,
            ),
            _ => continue,
        };
        menu = menu.child(help_row(
            id,
            idx,
            icon,
            title,
            badge,
            trailing_icon,
            tooltip,
            Box::new(cx.listener(move |this, _, window, cx| {
                dispatch_command(this, cmd, None, window, cx);
            })),
        ));
    }

    menu.child(div().w_full().h(px(1.)).my(px(4.)).bg(theme::chrome_divider()))
        .child(help_row(
            "help-sandbox",
            HELP_MENU_COMMANDS.len(),
            Icon::new(if sandbox_enabled {
                IconName::EyeOff
            } else {
                IconName::Eye
            })
            .size(px(14.))
            .text_color(theme::chrome_text_secondary())
            .into_any_element(),
            if sandbox_enabled {
                "Hide Windows Sandbox".to_string()
            } else {
                "Show Windows Sandbox".to_string()
            },
            None,
            None,
            None,
            Box::new(cx.listener(|this, _, window, cx| {
                this.toggle_sandbox_visibility(window, cx);
            })),
        ))
        .child(
            div()
                .mt(px(4.))
                .pt(px(6.))
                .px(px(8.))
                .border_t_1()
                .border_color(theme::chrome_divider())
                .flex()
                .items_center()
                .justify_between()
                .font_family(theme::MONO_FONT)
                .text_size(px(10.5))
                .text_color(theme::chrome_text_disabled())
                .child(format!("VersyxDesk v{current_ver}"))
                .child(if theme::is_high_contrast_enabled() {
                    "High Contrast"
                } else {
                    "Windows"
                }),
        )
        .into_any_element()
}

#[allow(dead_code)]
fn _keep_outer_inset() -> f32 {
    OUTER_INSET
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topbar::layout::{
        ChromeLayoutInput, ChromeLayoutResolver, DeterministicTextMeasurer, TabLayoutInput,
        WINDOW_CAPTION_WIDTH,
    };

    fn resolve_layout_at(width: f32, on_session: bool) -> ResolvedChromeLayout {
        let tabs = if on_session {
            vec![TabLayoutInput {
                session_id: "sess-1".into(),
                host_id: "host-1".into(),
                host_name: "LAB-PC".into(),
                endpoint_hint: "192.0.2.10:4685".into(),
                is_active: true,
                last_focused_seq: 1,
                has_recording: false,
                has_agent_activity: false,
                has_pending_approval: false,
                unread_chat: 0,
            }]
        } else {
            Vec::new()
        };
        let input = ChromeLayoutInput {
            client_width: width,
            caption_width: WINDOW_CAPTION_WIDTH,
            on_session,
            active_mode_label: "Human".into(),
            active_mode_is_watch: false,
            active_scale_label: "Fit".into(),
            status_full_text: "QUIC 4 ms".into(),
            status_compact_text: "4 ms".into(),
            status_is_alert: false,
            live_owner_label: None,
            takeover_label: None,
            has_recording_pill: false,
            recording_full_text: "00:00:00".into(),
            pending_approvals_count: 0,
            curtain_active: false,
            vault_lock_eligible: false,
            home_background_alert: None,
            chat_unread_count: 0,
            shell_live_tabs: 0,
            tabs,
        };
        let mut resolver = ChromeLayoutResolver::default();
        let mut measurer = DeterministicTextMeasurer;
        resolver.resolve(&input, &mut measurer)
    }

    #[test]
    fn help_popover_commands_include_help_guides_at_expected_index() {
        for on_session in [false, true] {
            let cmds = compute_popover_commands(
                &ActiveChromePopover::Help,
                on_session,
                false,
                None,
                false,
            );
            assert_eq!(cmds, HELP_MENU_COMMANDS);
            assert_eq!(cmds[2], ChromeCommandId::OpenHelpMcp);
            assert_eq!(cmds[3], ChromeCommandId::OpenHelpGuides);
            assert_eq!(cmds[4], ChromeCommandId::OpenSecurityVault);
            assert_eq!(cmds[5], ChromeCommandId::OpenLanguagePicker);
            assert_eq!(cmds[6], ChromeCommandId::CheckUpdates);
        }
    }

    #[test]
    fn more_menu_overflows_help_guides_below_900px_and_omits_at_or_above_900px() {
        for on_session in [false, true] {
            for wide_w in [1280.0, 900.0] {
                let layout = resolve_layout_at(wide_w, on_session);
                assert!(
                    layout.titlebar.show_help_in_bar,
                    "expected Help icon visible in bar at {wide_w}px (on_session={on_session})"
                );
                let cmds = compute_popover_commands(
                    &ActiveChromePopover::MoreMenu,
                    on_session,
                    false,
                    Some(&layout),
                    false,
                );
                assert!(
                    !cmds.contains(&ChromeCommandId::OpenHelpGuides),
                    "Help Guides should not duplicate into More menu at {wide_w}px"
                );
            }

            for narrow_w in [899.0, 800.0, 640.0] {
                let layout = resolve_layout_at(narrow_w, on_session);
                assert!(
                    !layout.titlebar.show_help_in_bar,
                    "expected Help icon overflowed into More at {narrow_w}px (on_session={on_session})"
                );
                let cmds = compute_popover_commands(
                    &ActiveChromePopover::MoreMenu,
                    on_session,
                    false,
                    Some(&layout),
                    false,
                );
                let pos = cmds
                    .iter()
                    .position(|c| *c == ChromeCommandId::OpenHelpAbout)
                    .expect("overflowed Help block must appear in More menu below 900px");
                assert_eq!(
                    &cmds[pos..pos + HELP_MENU_COMMANDS.len()],
                    &HELP_MENU_COMMANDS,
                    "overflowed Help commands at {narrow_w}px must preserve exact Help menu order"
                );
            }
        }
    }
}
