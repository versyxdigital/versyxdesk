use crate::assets::VersyxIcon;
use crate::color_picker::{self, GridColorDrag};
use crate::state::{UpdateUiState, VersyxDeskWorkbench, ViewportDrawTarget};
use crate::theme::{self, ScaleMode, SidebarTab};
use versyxdesk_core::desktop::session_manager::SESSION_MANAGER;
use versyxdesk_core::types::{
    ActiveTransportKind, ControlMode, HostProtocol, KeyboardGrabEscapeChord, PinchGestureMode,
    RdpMonitorLayoutPreset, SessionInfo, VaultLockMode,
};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window,
    WindowControlArea, canvas, div, prelude::FluentBuilder as _, px, relative, rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};

pub const TOPBAR_HEIGHT: f32 = 40.0;
pub const TABBAR_HEIGHT: f32 = 30.0;
const CTRL_HEIGHT: f32 = 26.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioUiTone {
    Live,
    Warn,
    Muted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioUiSummary {
    pub badge: &'static str,
    pub tone: AudioUiTone,
    pub is_audible: bool,
    pub legacy_host: bool,
    pub detail: Option<String>,
}

/// Computes the presentation state for the TopBar Audio control & popover from live session telemetry.
pub fn audio_ui_status(
    info: Option<&SessionInfo>,
    muted: bool,
    volume_percent: u8,
) -> AudioUiSummary {
    let Some(info) = info else {
        return AudioUiSummary {
            badge: "Idle",
            tone: AudioUiTone::Muted,
            is_audible: false,
            legacy_host: false,
            detail: None,
        };
    };
    if !info.connected {
        return AudioUiSummary {
            badge: "Connecting…",
            tone: AudioUiTone::Muted,
            is_audible: false,
            legacy_host: false,
            detail: None,
        };
    }
    let is_rdp = info.protocol == HostProtocol::Rdp;
    if !info.audio_supported {
        if is_rdp {
            return AudioUiSummary {
                badge: "Unavailable",
                tone: AudioUiTone::Warn,
                is_audible: false,
                legacy_host: false,
                detail: Some(
                    info.audio_status_message
                        .clone()
                        .unwrap_or_else(|| "Remote RDP server did not enable audio redirection.".into()),
                ),
            };
        }
        return AudioUiSummary {
            badge: "Host < v0.1.7",
            tone: AudioUiTone::Warn,
            is_audible: false,
            legacy_host: true,
            detail: Some(
                "Update VersyxDesk-Host to v0.1.7+ on the remote PC to enable system audio."
                    .to_string(),
            ),
        };
    }
    if !info.audio_allowed {
        return AudioUiSummary {
            badge: if is_rdp { "Disabled" } else { "Blocked on host" },
            tone: AudioUiTone::Warn,
            is_audible: false,
            legacy_host: false,
            detail: Some(info.audio_status_message.clone().unwrap_or_else(|| {
                if is_rdp {
                    "Enable Audio in Edit Host and reconnect to open RDP audio playback.".to_string()
                } else {
                    "Re-enable System audio in the remote VersyxDesk Host card.".to_string()
                }
            })),
        };
    }
    if !muted && volume_percent == 0 {
        return AudioUiSummary {
            badge: "Volume 0%",
            tone: AudioUiTone::Muted,
            is_audible: false,
            legacy_host: false,
            detail: (!info.audio_streaming).then(|| {
                if is_rdp {
                    "RDP audio playback silenced at 0% volume.".into()
                } else {
                    "Audio stream paused — zero audio bandwidth used at 0% volume.".into()
                }
            }),
        };
    }
    if muted || !info.audio_streaming {
        return AudioUiSummary {
            badge: "Muted",
            tone: AudioUiTone::Muted,
            is_audible: false,
            legacy_host: false,
            detail: Some(if is_rdp {
                "RDP audio playback muted locally.".into()
            } else {
                "Audio stream paused — zero audio bandwidth used while muted.".into()
            }),
        };
    }
    if !info.audio_active {
        if let Some(ref msg) = info.audio_status_message {
            return AudioUiSummary {
                badge: "Unavailable",
                tone: AudioUiTone::Warn,
                is_audible: false,
                legacy_host: false,
                detail: Some(msg.clone()),
            };
        }
        return AudioUiSummary {
            badge: if is_rdp { "Standby" } else { "Starting…" },
            tone: AudioUiTone::Muted,
            is_audible: false,
            legacy_host: false,
            detail: Some(if is_rdp {
                "RDPSND channel ready — waiting for remote Windows RDP audio…".into()
            } else {
                "Waiting for remote Windows audio capture to start…".into()
            }),
        };
    }
    AudioUiSummary {
        badge: if is_rdp { "RDP Audio" } else { "48 kHz Opus" },
        tone: AudioUiTone::Live,
        is_audible: true,
        legacy_host: false,
        detail: None,
    }
}

/// Returns whether the TopBar audio popover should show interactive mute/volume controls.
pub fn audio_popover_controls_enabled(
    info: Option<&SessionInfo>,
    audio_ui: &AudioUiSummary,
) -> bool {
    if audio_ui.legacy_host {
        return false;
    }
    info.is_none_or(|i| {
        !i.connected || (i.audio_supported && (i.protocol != HostProtocol::Rdp || i.audio_allowed))
    })
}

/// Computes the TopBar audio split-button icon state (`true` = speaker on, `false` = crossed-out muted)
/// and hover tooltip text consistently across Native and Direct RDP states.
pub fn audio_topbar_button_presentation(
    audio_ui: &AudioUiSummary,
    volume_percent: u8,
) -> (bool, String) {
    let show_speaker_icon = audio_ui.is_audible
        || matches!(audio_ui.badge, "Connecting…" | "Starting…" | "Standby");
    let tip_text = if audio_ui.legacy_host {
        "Remote host update needed for audio (v0.1.7+)".to_string()
    } else if audio_ui.tone == AudioUiTone::Warn {
        format!(
            "Remote audio {} — click for details",
            audio_ui.badge.to_ascii_lowercase()
        )
    } else if audio_ui.is_audible {
        format!("Mute remote audio ({volume_percent}%)")
    } else if audio_ui.badge == "Standby" {
        "Remote audio: Standby — click to mute".to_string()
    } else if matches!(audio_ui.badge, "Connecting…" | "Starting…") {
        format!("Remote audio: {}", audio_ui.badge)
    } else {
        format!("Unmute remote audio ({})", audio_ui.badge)
    };
    (show_speaker_icon, tip_text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RttTone {
    Good,
    Warn,
    High,
    Muted,
}

/// Classifies RTT latency into visual severity buckets (`<45 ms` good, `45..120 ms` warn, `>=120 ms` high).
pub fn rtt_tone(rtt_ms: Option<u32>) -> RttTone {
    match rtt_ms {
        None => RttTone::Muted,
        Some(ms) if ms < 45 => RttTone::Good,
        Some(ms) if ms < 120 => RttTone::Warn,
        Some(_) => RttTone::High,
    }
}

/// Formats stream throughput cleanly (`B/s`, `KB/s`, `MB/s`).
pub fn format_bandwidth(bytes_per_sec: u64) -> String {
    if bytes_per_sec < 1024 {
        format!("{bytes_per_sec} B/s")
    } else if bytes_per_sec < 1024 * 1024 {
        format!("{} KB/s", (bytes_per_sec + 512) / 1024)
    } else {
        format!("{:.1} MB/s", bytes_per_sec as f64 / (1024.0 * 1024.0))
    }
}

/// Formats live FPS cleanly (`0fps`, `8.5fps`, `60fps`).
pub fn format_fps(fps: f32) -> String {
    if !fps.is_finite() || fps <= 0.0 {
        "0fps".to_string()
    } else if fps >= 10.0 {
        format!("{}fps", fps.round() as u32)
    } else {
        format!("{fps:.1}fps")
    }
}

/// Formats host physical RAM (`used_mb`, `total_mb`) in gigabytes (`8.0 / 16.0 GB`).
pub fn format_ram_gb(used_mb: u64, total_mb: u64) -> String {
    format!(
        "{:.1} / {:.1} GB",
        used_mb as f64 / 1024.0,
        total_mb as f64 / 1024.0
    )
}

/// Formats clipboard PNG byte length (`312 KB PNG`, `1.8 MB PNG`).
pub fn format_clipboard_bytes(bytes_len: usize) -> String {
    if bytes_len < 1024 {
        format!("{bytes_len} B PNG")
    } else if bytes_len < 1024 * 1024 {
        format!("{} KB PNG", (bytes_len + 512) / 1024)
    } else {
        format!("{:.1} MB PNG", bytes_len as f64 / (1024.0 * 1024.0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelemetryStripDensity {
    /// `< 1180px` (`1080px` min-width safe): `"12ms"` / `"3/22"` / `"30fps"`
    Minimal,
    /// `1180..1480px`: `"12ms · 60fps"` / `"Retry 3/22"` / `"30fps"`
    Compact,
    /// `>= 1480px`: `"12ms · 60fps · 1.5 MB/s"` / `"Retry 3/22"` / `"30fps"`
    Full,
}

/// Formats the compact inline TopBar telemetry label for the active session across width tiers.
/// Returns `None` for the local Sandbox or when no live telemetry should be shown.
pub fn format_telemetry_strip(
    info: &SessionInfo,
    density: TelemetryStripDensity,
) -> Option<String> {
    if info.protocol == HostProtocol::Sandbox {
        return None;
    }
    if let Some(ref rec) = info.reconnect
        && !info.connected
    {
        return Some(match density {
            TelemetryStripDensity::Minimal => format!("{}/{}", rec.attempt, rec.max_attempts),
            TelemetryStripDensity::Compact | TelemetryStripDensity::Full => {
                format!("Retry {}/{}", rec.attempt, rec.max_attempts)
            }
        });
    }
    if !info.connected {
        return None;
    }
    match info.protocol {
        HostProtocol::Native => {
            let Some(tel) = info.telemetry else {
                return Some("…".to_string());
            };
            let rtt = tel
                .rtt_ms
                .map(|ms| format!("{ms}ms"))
                .unwrap_or_else(|| "…".to_string());
            let fps = format_fps(tel.fps);
            let bw = format_bandwidth(tel.rx_bytes_per_sec);
            match density {
                TelemetryStripDensity::Minimal => Some(rtt),
                TelemetryStripDensity::Compact => Some(format!("{rtt} · {fps}")),
                TelemetryStripDensity::Full => Some(format!("{rtt} · {fps} · {bw}")),
            }
        }
        HostProtocol::Vnc | HostProtocol::Rdp => {
            let fps = info.telemetry.map(|t| t.fps).unwrap_or(0.0);
            Some(format_fps(fps))
        }
        HostProtocol::Sandbox => None,
    }
}

fn telemetry_metric_card(
    label: &'static str,
    value: String,
    value_color: gpui::Hsla,
) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .px(px(8.))
        .py(px(7.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_input())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .w_full()
                .truncate()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_2XS))
                .text_color(theme::text_dim())
                .child(label),
        )
        .child(
            div()
                .w_full()
                .truncate()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_SM))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(value_color)
                .child(value),
        )
}

fn telemetry_resource_bar(
    label: &'static str,
    value: String,
    fill_frac: f32,
    fill_color: gpui::Hsla,
) -> impl IntoElement {
    let frac = if fill_frac.is_finite() {
        fill_frac.clamp(0.0, 1.0)
    } else {
        0.0
    };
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
                .gap_2()
                .child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_secondary())
                        .child(label),
                )
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_primary())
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

fn toolbar_sep(ultra_tight: bool) -> impl IntoElement {
    div()
        .flex_none()
        .w(px(1.))
        .h(px(14.))
        .mx(px(if ultra_tight { 2. } else { 4. }))
        .bg(theme::toolbar_divider())
}

/// Compact `30px` browser-style Session Tab Bar rendered below the TopBar whenever at least 1
/// persistent session is open (hidden in Fullscreen). Supports 1-click switching across live PCs,
/// instant Mission Control Home access, multi-monitor/audio status badges, and `Ctrl+Tab` cycling.
pub fn render_session_tabbar(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let vp_w = window.viewport_size().width;
    let is_home = wb.active_session_id.is_none();
    let active_sid = wb.active_session_id.as_deref();
    let active_audio_live = active_info.is_some_and(|i| {
        matches!(i.protocol, HostProtocol::Native | HostProtocol::Rdp)
            && i.connected
            && i.audio_supported
            && i.audio_allowed
            && i.audio_active
            && i.audio_streaming
            && !wb.is_active_audio_effectively_muted()
    });
    let show_shortcut_hint = wb.sessions.len() >= 2 && vp_w >= px(1200.);
    let on_session = active_sid.is_some();
    let pending_approval_count = wb.all_pending_approvals.len();
    let first_pending_sid = wb
        .all_pending_approvals
        .first()
        .map(|a| a.session_id.clone());

    div()
        .id("session-tabbar")
        .flex_none()
        .h(px(TABBAR_HEIGHT))
        .w_full()
        .bg(theme::bg_topbar())
        .border_b_1()
        .border_color(theme::border_hairline())
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(4.))
        .overflow_hidden()
        // Home / Mission Control tab
        .child(
            div()
                .id("tab-home")
                .flex_none()
                .h(px(22.))
                .px(px(8.))
                .rounded(px(theme::RADIUS_SM))
                .bg(if is_home {
                    theme::bg_selected()
                } else {
                    rgba(0x00000000).into()
                })
                .border_1()
                .border_color(if is_home {
                    theme::border_strong()
                } else {
                    rgba(0x00000000).into()
                })
                .flex()
                .items_center()
                .gap(px(5.))
                .text_size(px(theme::TEXT_XS))
                .font_weight(if is_home {
                    gpui::FontWeight::MEDIUM
                } else {
                    gpui::FontWeight::NORMAL
                })
                .text_color(if is_home {
                    theme::text_white()
                } else {
                    theme::text_secondary()
                })
                .cursor_pointer()
                .hover(|s| {
                    if is_home {
                        s
                    } else {
                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                    }
                })
                .tooltip(|window, cx| {
                    Tooltip::new("Mission Control (detach without closing sessions)")
                        .build(window, cx)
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
                    Icon::new(IconName::LayoutDashboard)
                        .size(px(11.5))
                        .text_color(if is_home {
                            theme::text_white()
                        } else {
                            theme::text_muted()
                        }),
                )
                .child("Home"),
        )
        .child(
            div()
                .flex_none()
                .w(px(1.))
                .h(px(13.))
                .mx(px(2.))
                .bg(theme::toolbar_divider()),
        )
        // Session tabs strip
        .child(
            div()
                .id("session-tab-strip")
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap(px(3.))
                .overflow_hidden()
                .children(wb.sessions.iter().enumerate().map(|(ix, sess)| {
                    let is_active = active_sid == Some(sess.id.as_str());
                    let is_recording_tab = wb.playbook_recording.as_ref().is_some_and(|r| {
                        r.mode == crate::state::RecorderUiMode::Recording
                            && r.session_id == sess.id
                    }) || sess
                        .video_recording
                        .as_ref()
                        .is_some_and(|r| r.recording);
                    let has_pending_approval = wb
                        .all_pending_approvals
                        .iter()
                        .any(|a| a.session_id == sess.id);
                    let has_active_ai_run = wb
                        .active_runs
                        .iter()
                        .any(|r| r.session_id == sess.id && r.status.is_live());
                    let sid_open = sess.id.clone();
                    let sid_close = sess.id.clone();
                    let dot_color = if sess.connected {
                        theme::signal_live()
                    } else if sess.reconnect.is_some() || sess.approval_pending.is_some() {
                        theme::amber_400()
                    } else {
                        theme::rose_400()
                    };
                    let multi_mon_count = wb.session_active_monitor_count(sess);
                    let show_mon_badge = multi_mon_count > 1;
                    let show_audio = is_active && active_audio_live;
                    let host_name = sess.host_name.clone();

                    div()
                        .id(("session-tab", ix))
                        .h(px(22.))
                        .min_w(px(76.))
                        .max_w(px(210.))
                        .flex_shrink(1.)
                        .pl(px(8.))
                        .pr(px(4.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if is_active {
                            theme::bg_selected()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .border_1()
                        .border_color(if is_active {
                            theme::border_strong()
                        } else {
                            theme::border_subtle()
                        })
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .cursor_pointer()
                        .hover(|s| {
                            if is_active {
                                s
                            } else {
                                s.bg(theme::bg_hover())
                            }
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.active_session_id.as_deref() == Some(sid_open.as_str()) {
                                this.focus_viewport(window, cx);
                                return;
                            }
                            if let Some(s) = SESSION_MANAGER.get_session(&sid_open) {
                                this.attach_session(s, window, cx);
                            }
                        }))
                        .child(div().flex_none().size(px(6.)).rounded_full().bg(dot_color))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(if is_active {
                                    gpui::FontWeight::MEDIUM
                                } else {
                                    gpui::FontWeight::NORMAL
                                })
                                .text_color(if is_active {
                                    theme::text_white()
                                } else {
                                    theme::text_secondary()
                                })
                                .child(host_name),
                        )
                        .when(has_pending_approval, |tab| {
                            tab.child(
                                div()
                                    .flex_none()
                                    .px(px(3.5))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::amber_bg())
                                    .border_1()
                                    .border_color(theme::amber_border())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(8.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::amber_200())
                                    .child("APPROVE"),
                            )
                        })
                        .when(!has_pending_approval && has_active_ai_run, |tab| {
                            tab.child(
                                div()
                                    .flex_none()
                                    .px(px(3.5))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::signal_live_bg())
                                    .border_1()
                                    .border_color(theme::signal_live_border())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(8.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::signal_live_text())
                                    .child("AI"),
                            )
                        })
                        .when(is_recording_tab, |tab| {
                            tab.child(
                                div()
                                    .flex_none()
                                    .px(px(3.5))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::rose_bg())
                                    .border_1()
                                    .border_color(theme::rose_border())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(8.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::rose_200())
                                    .child("REC"),
                            )
                        })
                        .when(show_audio, |tab| {
                            tab.child(
                                Icon::new(VersyxIcon::Volume2)
                                    .size(px(10.5))
                                    .flex_none()
                                    .text_color(theme::signal_live()),
                            )
                        })
                        .when(show_mon_badge, |tab| {
                            tab.child(
                                div()
                                    .flex_none()
                                    .px(px(4.))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_pill())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(9.5))
                                    .text_color(theme::text_muted())
                                    .child(format!("{multi_mon_count}M")),
                            )
                        })
                        .child(
                            div()
                                .id(("session-tab-close", ix))
                                .flex_none()
                                .size(px(16.))
                                .rounded(px(theme::RADIUS_XS))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_dim())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::rose_bg()).text_color(theme::rose_300())
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.end_session(&sid_close, window, cx);
                                }))
                                .child(Icon::new(IconName::Close).size(px(10.))),
                        )
                })),
        )
        // + New Session / Mission Control button kept outside overflow_hidden tab strip so it
        // remains clickable even when 10+ sessions are open!
        .child(
            div()
                .id("tab-new-session")
                .flex_none()
                .size(px(22.))
                .rounded(px(theme::RADIUS_SM))
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme::text_muted())
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                .tooltip(move |window, cx| {
                    Tooltip::new(if on_session {
                        "Open another PC (Mission Control)"
                    } else {
                        "Add Windows PC"
                    })
                    .build(window, cx)
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.active_session.is_some() {
                        this.detach_session(window, cx);
                    } else {
                        this.open_new_host_modal(window, cx);
                    }
                }))
                .child(Icon::new(IconName::Plus).size(px(12.))),
        )
        .when(pending_approval_count > 0, |bar| {
            let jump_sid = first_pending_sid.clone();
            bar.child(
                div()
                    .id("tab-pending-approvals")
                    .flex_none()
                    .h(px(22.))
                    .px(px(7.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::amber_bg())
                    .border_1()
                    .border_color(theme::amber_border())
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .font_family(theme::MONO_FONT)
                    .text_size(px(10.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::amber_200())
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xf59e0b38)).text_color(theme::text_white()))
                    .tooltip(|window, cx| {
                        Tooltip::new("Review pending Co-Pilot & MCP approvals across all sessions")
                            .build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(ref sid) = jump_sid {
                            this.jump_to_session(sid, true, window, cx);
                        } else {
                            this.show_sidebar = true;
                            this.sidebar_tab = SidebarTab::Agent;
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .size(px(5.5))
                            .rounded_full()
                            .bg(theme::amber_400()),
                    )
                    .child(format!("{pending_approval_count} Pending")),
            )
        })
        .when(show_shortcut_hint, |bar| {
            bar.child(
                div()
                    .flex_none()
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(px(theme::RADIUS_XS))
                    .bg(theme::bg_input())
                    .font_family(theme::MONO_FONT)
                    .text_size(px(9.5))
                    .text_color(theme::text_dim())
                    .child("Ctrl+Tab"),
            )
        })
}

pub fn render_topbar(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    is_connecting: bool,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let is_connected = active_info.map(|i| i.connected).unwrap_or(false);
    let is_reconnecting = active_info.is_some_and(|i| !i.connected && i.reconnect.is_some());
    let current_mode = active_info
        .map(|i| i.control_mode)
        .unwrap_or(ControlMode::Copilot);
    let is_maximized = window.is_maximized();
    let is_fullscreen = window.is_fullscreen();
    let vp_w = window.viewport_size().width;
    let ultra_tight_bar = vp_w < px(1200.);
    let tight_bar = vp_w < px(1480.);
    let medium_bar = vp_w < px(1600.);
    let compact_bar = vp_w < px(1760.);
    let telemetry_density = if ultra_tight_bar {
        TelemetryStripDensity::Minimal
    } else if tight_bar || medium_bar {
        TelemetryStripDensity::Compact
    } else {
        TelemetryStripDensity::Full
    };
    let telemetry_label = active_info.and_then(|i| format_telemetry_strip(i, telemetry_density));
    let telemetry_rtt_tone = active_info
        .and_then(|i| i.telemetry)
        .map(|t| rtt_tone(t.rtt_ms))
        .unwrap_or(RttTone::Muted);

    div()
        .h(px(TOPBAR_HEIGHT))
        .w_full()
        .flex_none()
        .bg(theme::bg_topbar())
        .border_b_1()
        .border_color(theme::border_hairline())
        .pl(px(8.))
        .flex()
        .items_center()
        .overflow_hidden()
        // ---------------- LEFT CLUSTER (Icon-Only Mark | Host Switcher | Flat Meta) ----------------
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .min_w_0()
                .overflow_hidden()
                // Icon-only Versyx cube mark (returns to Mission Control)
                .child(
                    div()
                        .id("topbar-brand")
                        .flex_none()
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(theme::RADIUS_SM))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.active_session.is_some() {
                                this.detach_session(window, cx);
                            } else {
                                this.close_topbar_popovers();
                                cx.notify();
                            }
                        }))
                        .child(theme::render_versyx_mark(21.)),
                )
                .child(toolbar_sep(ultra_tight_bar))
                // Borderless Host / Session Picker
                .child(
                    div()
                        .id("topbar-host-switcher")
                        .h(px(CTRL_HEIGHT))
                        .flex()
                        .items_center()
                        .gap(px(if ultra_tight_bar { 4. } else { 6. }))
                        .min_w_0()
                        .overflow_hidden()
                        .px(px(if ultra_tight_bar { 5. } else { 7. }))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if wb.host_switcher_open {
                            theme::bg_selected()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .cursor_pointer()
                        .hover(|s| {
                            if wb.host_switcher_open {
                                s
                            } else {
                                s.bg(theme::bg_hover())
                            }
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            let next = !this.host_switcher_open;
                            this.close_topbar_popovers();
                            this.host_switcher_open = next;
                            if next {
                                this.release_held_modifiers(cx);
                            } else {
                                this.restore_viewport_focus_if_unblocked(window, cx);
                            }
                            cx.notify();
                        }))
                        .child(div().flex_none().size(px(7.)).rounded_full().bg(
                            if is_connected {
                                theme::signal_live()
                            } else if is_connecting || is_reconnecting {
                                theme::amber_400()
                            } else {
                                theme::text_dim()
                            },
                        ))
                        .child(
                            div()
                                .min_w_0()
                                .max_w(px(if ultra_tight_bar {
                                    108.
                                } else if tight_bar {
                                    132.
                                } else if medium_bar {
                                    140.
                                } else if compact_bar {
                                    160.
                                } else {
                                    176.
                                }))
                                .truncate()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if active_info.is_some() {
                                    theme::text_primary()
                                } else {
                                    theme::text_muted()
                                })
                                .child(
                                    active_info
                                        .map(|i| i.host_name.clone())
                                        .unwrap_or_else(|| "Select Windows PC…".to_string()),
                                ),
                        )
                        .child(
                            Icon::new(IconName::ChevronDown)
                                .size(px(11.))
                                .text_color(theme::text_dim())
                                .flex_none(),
                        ),
                )
                // Flat metadata telemetry (no boxed pill!)
                .when(!compact_bar || active_info.is_none(), |left| {
                    left.child(toolbar_sep(ultra_tight_bar)).child(if let Some(info) = active_info {
                        let proto = match info.protocol {
                            HostProtocol::Native => "Native",
                            HostProtocol::Sandbox => "Sandbox",
                            HostProtocol::Rdp => "RDP",
                            HostProtocol::Vnc => "VNC",
                        };
                        div()
                            .flex_none()
                            .px(px(4.))
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::text_dim())
                            .child(format!("{}×{} · {proto}", info.width, info.height))
                            .into_any_element()
                    } else {
                        div()
                            .id("topbar-native-meta")
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(4.))
                            .child(div().size(px(5.5)).rounded_full().bg(theme::signal_live()))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_dim())
                                    .child("Native · RDP · VNC"),
                            )
                            .into_any_element()
                    })
                })
                // Compact active transport badge: SSH Jump-Host, QUIC (UDP + TLS 1.3), or Native TCP
                .when_some(
                    active_info.and_then(|i| {
                        if let Some(ref via) = i.ssh_jump_via {
                            Some((
                                "SSH",
                                true,
                                format!(
                                    "Tunneled via SSH jump host: {via} (zero local ports)"
                                ),
                            ))
                        } else if !i.connected {
                            None
                        } else {
                            match i.active_transport {
                                Some(ActiveTransportKind::SshTcp) => Some((
                                    "SSH",
                                    true,
                                    "Tunneled via SSH jump host (zero local ports)".to_string(),
                                )),
                                Some(ActiveTransportKind::Quic) if !ultra_tight_bar => Some((
                                    "QUIC",
                                    true,
                                    "QUIC (UDP + TLS 1.3) multiplexed transport — zero head-of-line blocking"
                                        .to_string(),
                                )),
                                Some(ActiveTransportKind::Tcp)
                                    if !ultra_tight_bar && i.protocol == HostProtocol::Native =>
                                {
                                    Some((
                                        "TCP",
                                        false,
                                        "TCP TLS 1.3 transport (QUIC disabled or fallback)"
                                            .to_string(),
                                    ))
                                }
                                _ => None,
                            }
                        }
                    }),
                    |left, (badge_lbl, is_live, tip)| {
                        left.child(toolbar_sep(ultra_tight_bar)).child(
                            div()
                                .id("tb-active-transport")
                                .flex_none()
                                .h(px(CTRL_HEIGHT))
                                .px(px(6.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if is_live {
                                    theme::signal_live_bg()
                                } else {
                                    theme::bg_pill()
                                })
                                .border_1()
                                .border_color(if is_live {
                                    theme::signal_live_border()
                                } else {
                                    theme::border_subtle()
                                })
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tip.clone()).build(window, cx)
                                })
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if is_live {
                                            theme::signal_live_text()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child(badge_lbl),
                                ),
                        )
                    },
                )
                // Clickable Live Telemetry Strip (RTT · FPS · Bandwidth, or Reconnect status)
                .when_some(telemetry_label, |left, label| {
                    let dot_color = if is_reconnecting {
                        theme::amber_400()
                    } else {
                        match telemetry_rtt_tone {
                            RttTone::Good => theme::signal_live(),
                            RttTone::Warn => theme::amber_400(),
                            RttTone::High => theme::rose_400(),
                            RttTone::Muted => theme::text_dim(),
                        }
                    };
                    let text_col = if is_reconnecting {
                        theme::amber_300()
                    } else if wb.telemetry_popover_open {
                        theme::text_white()
                    } else {
                        match telemetry_rtt_tone {
                            RttTone::High => theme::rose_300(),
                            RttTone::Warn => theme::amber_300(),
                            _ => theme::text_muted(),
                        }
                    };
                    left.child(toolbar_sep(ultra_tight_bar)).child(
                        div()
                            .id("tb-telemetry")
                            .flex_none()
                            .h(px(CTRL_HEIGHT))
                            .px(px(if tight_bar { 5. } else { 7. }))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(if wb.telemetry_popover_open {
                                theme::bg_selected()
                            } else {
                                rgba(0x00000000).into()
                            })
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .cursor_pointer()
                            .hover(|s| {
                                if wb.telemetry_popover_open {
                                    s
                                } else {
                                    s.bg(theme::bg_hover()).text_color(theme::text_white())
                                }
                            })
                            .tooltip(|window, cx| {
                                Tooltip::new("Live stream telemetry & host CPU/RAM")
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = !this.telemetry_popover_open;
                                this.close_topbar_popovers();
                                this.telemetry_popover_open = next;
                                if next {
                                    this.release_held_modifiers(cx);
                                } else {
                                    this.restore_viewport_focus_if_unblocked(window, cx);
                                }
                                cx.notify();
                            }))
                            .child(div().flex_none().size(px(5.5)).rounded_full().bg(dot_color))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(text_col)
                                    .child(label),
                            )
                            .when_some(
                                (!ultra_tight_bar
                                    && active_info
                                        .is_some_and(|i| i.connected && i.video_codec_supported))
                                .then(|| active_info.and_then(|i| i.video_codec.as_ref()))
                                .flatten(),
                                |pill, vc| {
                                    let badge = vc.active_codec.badge_label(vc.hardware_accelerated);
                                    pill.child(
                                        div()
                                            .flex_none()
                                            .px(px(4.5))
                                            .py(px(1.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(if vc.hardware_accelerated {
                                                theme::signal_live_bg()
                                            } else {
                                                theme::bg_pill()
                                            })
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(if vc.hardware_accelerated {
                                                theme::signal_live_text()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .child(badge),
                                    )
                                },
                            ),
                    )
                })
                // Concise scoped access token pill for non-owner tokens (e.g. `View-Only`, `Guest · 42m`, `AI Agent`)
                .when_some(
                    active_info.and_then(|info| {
                        if !info.connected {
                            return None;
                        }
                        let role = info.token_role?;
                        if role == versyxdesk_core::types::TokenRole::Owner
                            && info.token_expires_at.is_none()
                        {
                            return None;
                        }
                        let rem_suffix = info
                            .token_expires_at
                            .as_deref()
                            .and_then(format_remaining_token_ttl);
                        let badge_text = match rem_suffix {
                            Some(ttl) => format!("{} · {ttl}", role.short_badge()),
                            None => role.short_badge().to_string(),
                        };
                        let label_detail = info
                            .token_label
                            .clone()
                            .unwrap_or_else(|| role.label().to_string());
                        let is_view_only = !info.input_allowed;
                        Some((badge_text, label_detail, is_view_only, info.clipboard_allowed, info.files_allowed))
                    }),
                    |left, (badge_text, label_detail, is_view_only, clip_ok, files_ok)| {
                        let tip = format!(
                            "Scoped access: {label_detail} (input: {}, clipboard: {}, files: {})",
                            if is_view_only { "blocked" } else { "allowed" },
                            if clip_ok { "allowed" } else { "blocked" },
                            if files_ok { "allowed" } else { "blocked" },
                        );
                        left.child(toolbar_sep(ultra_tight_bar)).child(
                            div()
                                .id("tb-token-scope")
                                .flex_none()
                                .h(px(CTRL_HEIGHT))
                                .px(px(6.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if is_view_only {
                                    theme::amber_bg()
                                } else {
                                    theme::bg_pill()
                                })
                                .border_1()
                                .border_color(if is_view_only {
                                    theme::amber_border()
                                } else {
                                    theme::border_subtle()
                                })
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if is_view_only {
                                            theme::amber_300()
                                        } else {
                                            theme::text_secondary()
                                        })
                                        .child(badge_text),
                                ),
                        )
                    },
                )
                // Subtle Privacy Curtain Active indicator pill (click to disable)
                .when(
                    active_info.is_some_and(|i| i.connected && i.privacy_curtain_active),
                    |left| {
                        let locked = active_info
                            .is_some_and(|i| i.privacy_curtain_local_input_locked);
                        left.child(toolbar_sep(ultra_tight_bar)).child(
                            div()
                                .id("tb-privacy-curtain")
                                .flex_none()
                                .h(px(CTRL_HEIGHT))
                                .px(px(6.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::amber_bg())
                                .border_1()
                                .border_color(theme::amber_border())
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xf59e0b36)))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(if locked {
                                        "Privacy Curtain active (local input locked) · Click to disable"
                                    } else {
                                        "Privacy Curtain active · Click to disable"
                                    })
                                    .build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_privacy_curtain_enabled(false, cx);
                                }))
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(5.5))
                                        .rounded_full()
                                        .bg(theme::amber_400()),
                                )
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::amber_300())
                                        .child("Curtain"),
                                ),
                        )
                    },
                ),
        )
        // ---------------- DRAG SPACER #1 (Native Windows Title Bar Drag & Snap) ----------------
        .child(
            div()
                .flex_1()
                .h_full()
                .min_w(px(8.))
                .window_control_area(WindowControlArea::Drag),
        )
        // ---------------- CENTER CLUSTER (Flat Borderless Control Mode Strip) ----------------
        .when(active_info.is_some(), |bar| {
            bar.child(
                div()
                    .flex_none()
                    .h(px(CTRL_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .children([
                        control_mode_item(
                            0,
                            "Human",
                            ControlMode::Human,
                            current_mode,
                            theme::bg_selected(),
                            theme::text_white(),
                            ultra_tight_bar,
                            tight_bar,
                            cx,
                        ),
                        control_mode_item(
                            1,
                            "Co-Pilot",
                            ControlMode::Copilot,
                            current_mode,
                            theme::amber_bg(),
                            theme::amber_300(),
                            ultra_tight_bar,
                            tight_bar,
                            cx,
                        ),
                        control_mode_item(
                            2,
                            "Auto",
                            ControlMode::Autonomous,
                            current_mode,
                            theme::signal_live_bg(),
                            theme::signal_live_text(),
                            ultra_tight_bar,
                            tight_bar,
                            cx,
                        ),
                        control_mode_item(
                            3,
                            "Watch",
                            ControlMode::Watch,
                            current_mode,
                            theme::bg_selected(),
                            theme::text_white(),
                            ultra_tight_bar,
                            tight_bar,
                            cx,
                        ),
                    ]),
            )
        })
        // ---------------- DRAG SPACER #2 (Native Windows Title Bar Drag & Snap) ----------------
        .when(active_info.is_some(), |bar| {
            bar.child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w(px(8.))
                    .window_control_area(WindowControlArea::Drag),
            )
        })
        // ---------------- RIGHT COMMAND BAR (Flat Zed/JetBrains Toolbar Groups) ----------------
        .child(
            div()
                .flex_none()
                .pr(px(4.))
                .flex()
                .items_center()
                .gap(px(1.))
                .when(active_info.is_some(), |r| {
                    r
                        // Group 1: Win  Run  CAD
                        .child(hotkey_action(
                            "tb-win",
                            "Win",
                            theme::text_secondary(),
                            theme::text_white(),
                            theme::bg_hover(),
                            &["win"],
                            ultra_tight_bar,
                            tight_bar,
                            cx,
                        ))
                        .child(hotkey_action(
                            "tb-run",
                            "Run",
                            theme::text_secondary(),
                            theme::text_white(),
                            theme::bg_hover(),
                            &["win", "r"],
                            ultra_tight_bar,
                            tight_bar,
                            cx,
                        ))
                        .child(hotkey_action(
                            "tb-cad",
                            "CAD",
                            theme::amber_fg_muted(),
                            theme::amber_300(),
                            theme::amber_hover_bg(),
                            &["ctrl", "alt", "delete"],
                            ultra_tight_bar,
                            tight_bar,
                            cx,
                        ))
                        .child(toolbar_sep(ultra_tight_bar))
                        // Group 2: Clip  Grid ▾  Zones ▾  [🔊 • | ▾]
                        .child(
                            div()
                                .id("tb-clipboard")
                                .h(px(CTRL_HEIGHT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(5.))
                                .px(px(if ultra_tight_bar {
                                    4.5
                                } else if tight_bar {
                                    6.
                                } else {
                                    7.
                                }))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if wb.clipboard_popover_open {
                                    theme::bg_selected()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if wb.clipboard_popover_open {
                                    theme::text_white()
                                } else {
                                    theme::text_secondary()
                                })
                                .cursor_pointer()
                                .hover(|s| {
                                    if wb.clipboard_popover_open {
                                        s
                                    } else {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    }
                                })
                                .when(tight_bar, |btn| {
                                    btn.tooltip(|window, cx| {
                                        Tooltip::new("Clipboard sync").build(window, cx)
                                    })
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let next = !this.clipboard_popover_open;
                                    this.close_topbar_popovers();
                                    this.clipboard_popover_open = next;
                                    if next {
                                        this.release_held_modifiers(cx);
                                        if let Some(ref s) = this.active_session {
                                            let clip = s.clipboard_text();
                                            this.clipboard_input.update(cx, |st, cx| {
                                                st.set_value(clip, window, cx);
                                                st.focus(window, cx);
                                            });
                                        }
                                    } else {
                                        this.restore_viewport_focus_if_unblocked(window, cx);
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    Icon::new(IconName::Copy)
                                        .size(px(12.5))
                                        .text_color(if wb.clipboard_popover_open {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        }),
                                )
                                .when(!tight_bar, |btn| btn.child("Clip")),
                        )
                        .child({
                            let (gr, gg, gb) = wb.grid_rgb();
                            let active_btn = wb.show_grid || wb.grid_popover_open;
                            div()
                                .id("tb-grid")
                                .h(px(CTRL_HEIGHT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(if tight_bar { 3. } else { 5. }))
                                .px(px(if ultra_tight_bar {
                                    4.5
                                } else if tight_bar {
                                    6.
                                } else {
                                    7.
                                }))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if active_btn {
                                    theme::bg_selected()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if active_btn {
                                    theme::text_white()
                                } else {
                                    theme::text_secondary()
                                })
                                .cursor_pointer()
                                .hover(|s| {
                                    if active_btn {
                                        s
                                    } else {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    }
                                })
                                .when(tight_bar, |btn| {
                                    btn.tooltip(|window, cx| {
                                        Tooltip::new("Coordinate grid & color picker")
                                            .build(window, cx)
                                    })
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let next = !this.grid_popover_open;
                                    this.close_topbar_popovers();
                                    this.grid_popover_open = next;
                                    if next {
                                        this.release_held_modifiers(cx);
                                        this.sync_grid_color_inputs(true, true, window, cx);
                                    } else {
                                        this.restore_viewport_focus_if_unblocked(window, cx);
                                    }
                                    cx.notify();
                                }))
                                .child(if wb.show_grid {
                                    div()
                                        .flex_none()
                                        .size(px(8.5))
                                        .rounded(px(2.))
                                        .bg(color_picker::rgb_to_hsla(gr, gg, gb, 0xff))
                                        .border_1()
                                        .border_color(rgba(0xffffff55))
                                        .into_any_element()
                                } else {
                                    Icon::new(IconName::Frame)
                                        .size(px(12.5))
                                        .text_color(if wb.grid_popover_open {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .into_any_element()
                                })
                                .when(!tight_bar, |btn| btn.child("Grid"))
                                .when(!ultra_tight_bar, |btn| {
                                    btn.child(
                                        Icon::new(IconName::ChevronDown)
                                            .size(px(11.))
                                            .text_color(theme::text_dim()),
                                    )
                                })
                        })
                        .child({
                            let total_zones = wb.active_host_regions.len()
                                + wb.active_host_guardrails.protected_zones.len();
                            let drawing_zone = wb
                                .viewport_draw
                                .as_ref()
                                .is_some_and(|d| d.target.is_protected_zone());
                            let active_btn = wb.show_overlays
                                || wb.zones_popover_open
                                || wb.viewport_draw.is_some();
                            let dot_color = if drawing_zone {
                                theme::amber_400()
                            } else {
                                theme::sky_400()
                            };
                            div()
                                .id("tb-zones")
                                .h(px(CTRL_HEIGHT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(if tight_bar { 3. } else { 5. }))
                                .px(px(if ultra_tight_bar {
                                    4.5
                                } else if tight_bar {
                                    6.
                                } else {
                                    7.
                                }))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if active_btn {
                                    theme::bg_selected()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if active_btn {
                                    theme::text_white()
                                } else {
                                    theme::text_secondary()
                                })
                                .cursor_pointer()
                                .hover(|s| {
                                    if active_btn {
                                        s
                                    } else {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    }
                                })
                                .when(tight_bar, |btn| {
                                    btn.tooltip(|window, cx| {
                                        Tooltip::new("Saved regions & protected zone overlays")
                                            .build(window, cx)
                                    })
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let next = !this.zones_popover_open;
                                    this.close_topbar_popovers();
                                    this.zones_popover_open = next;
                                    if next {
                                        this.refresh_active_host_cache();
                                        this.release_held_modifiers(cx);
                                    } else {
                                        this.restore_viewport_focus_if_unblocked(window, cx);
                                    }
                                    cx.notify();
                                }))
                                .child(if wb.show_overlays || wb.viewport_draw.is_some() {
                                    div()
                                        .flex_none()
                                        .size(px(7.5))
                                        .rounded_full()
                                        .bg(dot_color)
                                        .into_any_element()
                                } else {
                                    Icon::new(VersyxIcon::ScanSearch)
                                        .size(px(12.5))
                                        .text_color(if wb.zones_popover_open {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .into_any_element()
                                })
                                .when(!tight_bar, |btn| btn.child("Zones"))
                                .when(total_zones > 0 && !tight_bar, |btn| {
                                    btn.child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(if active_btn {
                                                theme::sky_300()
                                            } else {
                                                theme::text_dim()
                                            })
                                            .child(total_zones.to_string()),
                                    )
                                })
                                .when(!ultra_tight_bar, |btn| {
                                    btn.child(
                                        Icon::new(IconName::ChevronDown)
                                            .size(px(11.))
                                            .text_color(theme::text_dim()),
                                    )
                                })
                        })
                        // Remote System Audio split control ([🔊 • | ▾]) for Versyx Native and Direct RDP
                        .when(
                            active_info.is_some_and(|i| {
                                matches!(i.protocol, HostProtocol::Native | HostProtocol::Rdp)
                            }),
                            |r| {
                                let audio_ui = audio_ui_status(
                                    active_info,
                                    wb.audio_muted,
                                    wb.audio_volume_percent,
                                );
                                let open_popover_on_click = audio_ui.tone == AudioUiTone::Warn;
                                let (show_speaker_icon, tip_text) =
                                    audio_topbar_button_presentation(
                                        &audio_ui,
                                        wb.audio_volume_percent,
                                    );
                                let icon = if show_speaker_icon {
                                    VersyxIcon::Volume2
                                } else {
                                    VersyxIcon::VolumeX
                                };
                                let icon_color = match audio_ui.tone {
                                    AudioUiTone::Live => theme::text_white(),
                                    AudioUiTone::Warn => theme::amber_300(),
                                    AudioUiTone::Muted => theme::text_muted(),
                                };
                                r.child(
                                    div()
                                        .h(px(CTRL_HEIGHT))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if wb.audio_popover_open {
                                            theme::bg_selected()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .flex()
                                        .items_center()
                                        .child(
                                            div()
                                                .id("tb-audio-mute")
                                                .h_full()
                                                .pl(px(if tight_bar { 5. } else { 7. }))
                                                .pr(px(4.))
                                                .rounded_l(px(theme::RADIUS_SM))
                                                .flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    if wb.audio_popover_open {
                                                        s
                                                    } else {
                                                        s.bg(theme::bg_hover())
                                                    }
                                                })
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(tip_text.clone()).build(window, cx)
                                                })
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    if open_popover_on_click {
                                                        let next = !this.audio_popover_open;
                                                        this.close_topbar_popovers();
                                                        this.audio_popover_open = next;
                                                        if next {
                                                            this.release_held_modifiers(cx);
                                                        } else {
                                                            this.restore_viewport_focus_if_unblocked(
                                                                window, cx,
                                                            );
                                                        }
                                                        cx.notify();
                                                    } else {
                                                        this.toggle_audio_mute(cx);
                                                    }
                                                }))
                                                .on_mouse_down(
                                                    MouseButton::Right,
                                                    cx.listener(|this, _, window, cx| {
                                                        let next = !this.audio_popover_open;
                                                        this.close_topbar_popovers();
                                                        this.audio_popover_open = next;
                                                        if next {
                                                            this.release_held_modifiers(cx);
                                                        } else {
                                                            this.restore_viewport_focus_if_unblocked(
                                                                window, cx,
                                                            );
                                                        }
                                                        cx.notify();
                                                    }),
                                                )
                                                .child(
                                                    Icon::new(icon)
                                                        .size(px(13.))
                                                        .text_color(icon_color),
                                                )
                                                .when(
                                                    matches!(
                                                        audio_ui.tone,
                                                        AudioUiTone::Live | AudioUiTone::Warn
                                                    ),
                                                    |btn| {
                                                        btn.child(
                                                            div()
                                                                .flex_none()
                                                                .size(px(5.))
                                                                .rounded_full()
                                                                .bg(match audio_ui.tone {
                                                                    AudioUiTone::Live => {
                                                                        theme::signal_live()
                                                                    }
                                                                    AudioUiTone::Warn => {
                                                                        theme::amber_400()
                                                                    }
                                                                    AudioUiTone::Muted => {
                                                                        theme::text_dim()
                                                                    }
                                                                }),
                                                        )
                                                    },
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("tb-audio-menu")
                                                .h_full()
                                                .px(px(4.))
                                                .rounded_r(px(theme::RADIUS_SM))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    if wb.audio_popover_open {
                                                        s
                                                    } else {
                                                        s.bg(theme::bg_hover())
                                                    }
                                                })
                                                .tooltip(|window, cx| {
                                                    Tooltip::new("Audio volume & status")
                                                        .build(window, cx)
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    let next = !this.audio_popover_open;
                                                    this.close_topbar_popovers();
                                                    this.audio_popover_open = next;
                                                    if next {
                                                        this.release_held_modifiers(cx);
                                                    } else {
                                                        this.restore_viewport_focus_if_unblocked(
                                                            window, cx,
                                                        );
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(
                                                    Icon::new(IconName::ChevronDown)
                                                        .size(px(10.5))
                                                        .text_color(theme::text_dim()),
                                                ),
                                        ),
                                )
                            },
                        )
                        .child(toolbar_sep(ultra_tight_bar))
                        // Group 3: Fit  Fill  1:1 (sentence case, fill reserved for selected!)
                        .child(
                            div()
                                .h(px(CTRL_HEIGHT))
                                .flex()
                                .items_center()
                                .gap(px(if ultra_tight_bar { 1. } else { 2. }))
                                .children([
                                    scale_mode_item(
                                        0,
                                        "Fit",
                                        ScaleMode::Fit,
                                        wb.scale_mode,
                                        ultra_tight_bar,
                                        tight_bar,
                                        cx,
                                    ),
                                    scale_mode_item(
                                        1,
                                        "Fill",
                                        ScaleMode::Fill,
                                        wb.scale_mode,
                                        ultra_tight_bar,
                                        tight_bar,
                                        cx,
                                    ),
                                    scale_mode_item(
                                        2,
                                        "1:1",
                                        ScaleMode::Native,
                                        wb.scale_mode,
                                        ultra_tight_bar,
                                        tight_bar,
                                        cx,
                                    ),
                                ]),
                        )
                        .child(toolbar_sep(ultra_tight_bar))
                        // Group 4: Display ▾  PNG  ↗
                        .child(
                            div()
                                .id("tb-display")
                                .h(px(CTRL_HEIGHT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(4.))
                                .px(px(if tight_bar { 5. } else { 7. }))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if wb.display_popover_open {
                                    theme::bg_selected()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if wb.display_popover_open {
                                    theme::text_white()
                                } else {
                                    theme::text_secondary()
                                })
                                .cursor_pointer()
                                .hover(|s| {
                                    if wb.display_popover_open {
                                        s
                                    } else {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    }
                                })
                                .when(tight_bar, |btn| {
                                    btn.tooltip(|window, cx| {
                                        Tooltip::new("Display & Multi-Monitor").build(window, cx)
                                    })
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let next = !this.display_popover_open;
                                    this.close_topbar_popovers();
                                    this.display_popover_open = next;
                                    if next {
                                        this.release_held_modifiers(cx);
                                        if let Some(ref s) = this.active_session {
                                            let (w, h) = s.dimensions();
                                            this.resize_w_input.update(cx, |st, cx| {
                                                st.set_value(w.to_string(), window, cx)
                                            });
                                            this.resize_h_input.update(cx, |st, cx| {
                                                st.set_value(h.to_string(), window, cx)
                                            });
                                        }
                                    } else {
                                        this.restore_viewport_focus_if_unblocked(window, cx);
                                    }
                                    cx.notify();
                                }))
                                .child(if ultra_tight_bar {
                                    Icon::new(IconName::LayoutDashboard)
                                        .size(px(12.5))
                                        .text_color(if wb.display_popover_open {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .into_any_element()
                                } else if tight_bar {
                                    "Disp".into_any_element()
                                } else {
                                    "Display".into_any_element()
                                })
                                .child(
                                    Icon::new(IconName::ChevronDown)
                                        .size(px(11.))
                                        .text_color(theme::text_dim()),
                                ),
                        )
                        .child(
                            div()
                                .id("tb-snap")
                                .h(px(CTRL_HEIGHT))
                                .px(px(if ultra_tight_bar {
                                    4.
                                } else if tight_bar {
                                    5.
                                } else {
                                    7.
                                }))
                                .rounded(px(theme::RADIUS_SM))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_png_snapshot(cx);
                                }))
                                .child("PNG"),
                        )
                        .child({
                            let grab_on = wb.keyboard_grab_enabled;
                            let grab_armed = wb.is_keyboard_grab_armed(window);
                            let esc_label = wb.keyboard_grab_escape_chord.label();
                            let tip = if grab_on {
                                format!(
                                    "Keyboard Grab active (Alt+Tab / Win forwarded) — click or press {esc_label} to release"
                                )
                            } else {
                                format!(
                                    "Grab All Keys — forward Alt+Tab, Win+D, Win+1..9 to remote (Escape: {esc_label})"
                                )
                            };
                            div()
                                .id("tb-grab")
                                .flex_none()
                                .h(px(CTRL_HEIGHT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(if tight_bar { 3. } else { 5. }))
                                .px(px(if ultra_tight_bar {
                                    4.5
                                } else if tight_bar {
                                    6.
                                } else {
                                    7.
                                }))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if grab_armed {
                                    theme::signal_live_bg()
                                } else if grab_on {
                                    theme::bg_selected()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .border_1()
                                .border_color(if grab_armed {
                                    theme::signal_live_border()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if grab_armed {
                                    theme::signal_live_text()
                                } else if grab_on {
                                    theme::text_white()
                                } else {
                                    theme::text_secondary()
                                })
                                .cursor_pointer()
                                .hover(|s| {
                                    if grab_armed {
                                        s
                                    } else {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    }
                                })
                                .tooltip(move |window, cx| {
                                    Tooltip::new(tip.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_keyboard_grab(window, cx);
                                }))
                                .child(
                                    Icon::new(VersyxIcon::Keyboard)
                                        .size(px(12.5))
                                        .text_color(if grab_armed {
                                            theme::signal_live()
                                        } else if grab_on {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        }),
                                )
                                .when(!tight_bar, |btn| {
                                    btn.child(if grab_on { "Grabbed" } else { "Grab" })
                                })
                        })
                        // 1-click Zero-Re-Encode Session Video Recording toggle (Native v0.1.17+ H.264/HEVC)
                        .when_some(
                            active_info.filter(|i| {
                                i.protocol == HostProtocol::Native && i.video_codec_supported
                            }),
                            |row, info| {
                                let rec = info.video_recording.as_ref();
                                let is_rec = rec.is_some_and(|r| r.recording);
                                let awaiting_idr = rec.is_some_and(|r| r.recording && r.awaiting_keyframe);
                                let dur_secs = rec.map(|r| r.duration_ms / 1000).unwrap_or(0);
                                let rec_label = if !is_rec {
                                    "Rec".to_string()
                                } else if awaiting_idr {
                                    "IDR…".to_string()
                                } else {
                                    format!("{:02}:{:02}", dur_secs / 60, dur_secs % 60)
                                };
                                let tip = if let Some(r) = rec.filter(|r| r.recording) {
                                    let mb = r.bytes_written as f64 / (1024.0 * 1024.0);
                                    let codec_str = r
                                        .codec
                                        .map(|c| c.badge_label(false))
                                        .unwrap_or("Awaiting keyframe");
                                    format!(
                                        "Stop {} recording ({codec_str} · {} frames · {mb:.1} MB)",
                                        r.format.label(),
                                        r.video_frames
                                    )
                                } else {
                                    format!(
                                        "Record session to {} (zero re-encode H.264/HEVC + Opus)",
                                        wb.recording_format.label()
                                    )
                                };
                                let can_click =
                                    !wb.recording_busy.contains(&info.id) && (is_rec || info.connected);
                                row.child(
                                    div()
                                        .id("tb-record-session")
                                        .flex_none()
                                        .h(px(CTRL_HEIGHT))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(if tight_bar { 3. } else { 5. }))
                                        .px(px(if ultra_tight_bar {
                                            5.
                                        } else if tight_bar {
                                            6.
                                        } else {
                                            7.
                                        }))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if is_rec {
                                            theme::rose_bg()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .border_1()
                                        .border_color(if is_rec {
                                            theme::rose_border()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .font_family(if is_rec {
                                            theme::MONO_FONT
                                        } else {
                                            theme::UI_FONT
                                        })
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if is_rec {
                                            theme::rose_200()
                                        } else if can_click {
                                            theme::text_secondary()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .when(can_click, |el| {
                                            el.cursor_pointer()
                                                .hover(|s| {
                                                    if is_rec {
                                                        s
                                                    } else {
                                                        s.bg(theme::bg_hover())
                                                            .text_color(theme::text_white())
                                                    }
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_session_video_recording(cx);
                                                }))
                                        })
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(7.))
                                                .rounded_full()
                                                .bg(if is_rec {
                                                    theme::rose_400()
                                                } else {
                                                    theme::text_muted()
                                                }),
                                        )
                                        .when(!tight_bar || is_rec, |btn| btn.child(rec_label)),
                                )
                            },
                        )
                        // Attended Support: Click-Through Laser Pointer / Freehand Annotations
                        .when_some(
                            active_info.filter(|i| {
                                i.protocol == HostProtocol::Native
                                    && i.connected
                                    && i.annotations_supported
                                    && i.annotations_allowed
                            }),
                            |row, _info| {
                                let annot_active = wb.annotation_mode.is_some();
                                let tip: gpui::SharedString = if annot_active {
                                    "Exit On-Screen Laser / Annotations (Esc)".into()
                                } else {
                                    "On-Screen Laser Pointer & Annotations (click-through overlay on remote PC)"
                                        .into()
                                };
                                row.child(
                                    div()
                                        .id("tb-annotate-toggle")
                                        .flex_none()
                                        .h(px(CTRL_HEIGHT))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(if tight_bar { 3. } else { 5. }))
                                        .px(px(if ultra_tight_bar {
                                            5.
                                        } else if tight_bar {
                                            6.
                                        } else {
                                            7.
                                        }))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if annot_active {
                                            theme::amber_bg()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .border_1()
                                        .border_color(if annot_active {
                                            theme::amber_border()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if annot_active {
                                            theme::amber_200()
                                        } else {
                                            theme::text_secondary()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| {
                                            if annot_active {
                                                s
                                            } else {
                                                s.bg(theme::bg_hover())
                                                    .text_color(theme::text_white())
                                            }
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_annotation_mode(window, cx);
                                        }))
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(7.))
                                                .rounded_full()
                                                .bg(if annot_active {
                                                    theme::amber_400()
                                                } else {
                                                    rgba(0xef4444cc).into()
                                                }),
                                        )
                                        .when(!tight_bar || annot_active, |btn| {
                                            btn.child(if annot_active {
                                                "Annotating"
                                            } else {
                                                "Laser"
                                            })
                                        }),
                                )
                            },
                        )
                        // Attended Support: Ephemeral Host ↔ Client Support Chat
                        .when_some(
                            active_info.filter(|i| {
                                i.protocol == HostProtocol::Native
                                    && i.connected
                                    && i.support_chat_supported
                                    && i.support_chat_allowed
                            }),
                            |row, info| {
                                let chat_open = wb.support_chat_open;
                                let unread = wb
                                    .support_chat_unread
                                    .get(&info.id)
                                    .copied()
                                    .unwrap_or(0);
                                let tip: gpui::SharedString = if chat_open {
                                    "Close Host Support Chat".into()
                                } else if unread > 0 {
                                    format!("Open Host Support Chat ({unread} unread)").into()
                                } else {
                                    "Open Ephemeral Host ↔ Client Support Chat".into()
                                };
                                row.child(
                                    div()
                                        .id("tb-support-chat-toggle")
                                        .flex_none()
                                        .h(px(CTRL_HEIGHT))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(if tight_bar { 3. } else { 5. }))
                                        .px(px(if ultra_tight_bar {
                                            5.
                                        } else if tight_bar {
                                            6.
                                        } else {
                                            7.
                                        }))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if chat_open {
                                            theme::bg_selected()
                                        } else if unread > 0 {
                                            theme::amber_bg()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .border_1()
                                        .border_color(if chat_open {
                                            theme::border_strong()
                                        } else if unread > 0 {
                                            theme::amber_border()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if chat_open {
                                            theme::text_white()
                                        } else if unread > 0 {
                                            theme::amber_200()
                                        } else {
                                            theme::text_secondary()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| {
                                            if chat_open {
                                                s
                                            } else {
                                                s.bg(theme::bg_hover())
                                                    .text_color(theme::text_white())
                                            }
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_support_chat(window, cx);
                                        }))
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                        .child(Icon::new(VersyxIcon::MessageSquare).size(px(12.)))
                                        .when(!tight_bar || unread > 0 || chat_open, |btn| {
                                            btn.child("Chat")
                                        })
                                        .when(unread > 0, |btn| {
                                            btn.child(
                                                div()
                                                    .px(px(4.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::amber_400())
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(9.5))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(rgba(0x0b0b0bff))
                                                    .child(unread.min(99).to_string()),
                                            )
                                        }),
                                )
                            },
                        )
                        // Opt-In ConPTY Integrated Remote Shell toggle (Native v0.1.28+ Owner)
                        .when_some(
                            active_info.filter(|i| {
                                i.protocol == HostProtocol::Native
                                    && i.connected
                                    && i.remote_shell_supported
                                    && !matches!(
                                        i.token_role,
                                        Some(role)
                                            if role
                                                != versyxdesk_core::desktop::native_proto::TokenRole::Owner
                                    )
                            }),
                            |row, info| {
                                let shell_open = wb.shell_drawer_open;
                                let live_tabs = wb
                                    .remote_shells
                                    .get(&info.id)
                                    .map(|s| s.live_tab_count())
                                    .unwrap_or(0);
                                let allowed = info.remote_shell_allowed;
                                let tip: gpui::SharedString = if shell_open {
                                    "Hide Remote Shell Drawer (Ctrl+`)".into()
                                } else if !allowed {
                                    "Remote Shell (opt-in — enable in Host Card Settings)".into()
                                } else if live_tabs > 0 {
                                    format!("Show Remote Shell ({live_tabs} live tab(s)) (Ctrl+`)")
                                        .into()
                                } else {
                                    "Open Integrated Remote Shell (Ctrl+`)".into()
                                };
                                row.child(
                                    div()
                                        .id("tb-remote-shell-toggle")
                                        .flex_none()
                                        .h(px(CTRL_HEIGHT))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(if tight_bar { 3. } else { 5. }))
                                        .px(px(if ultra_tight_bar {
                                            5.
                                        } else if tight_bar {
                                            6.
                                        } else {
                                            7.
                                        }))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if shell_open {
                                            theme::bg_selected()
                                        } else if live_tabs > 0 {
                                            theme::signal_live_bg()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .border_1()
                                        .border_color(if shell_open {
                                            theme::border_strong()
                                        } else if live_tabs > 0 {
                                            theme::signal_live_border()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if shell_open {
                                            theme::text_white()
                                        } else if live_tabs > 0 {
                                            theme::signal_live_text()
                                        } else if allowed {
                                            theme::text_secondary()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| {
                                            if shell_open {
                                                s
                                            } else {
                                                s.bg(theme::bg_hover())
                                                    .text_color(theme::text_white())
                                            }
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_remote_shell_drawer(window, cx);
                                        }))
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                        .child(
                                            Icon::new(IconName::SquareTerminal).size(px(12.5)),
                                        )
                                        .when(!tight_bar || shell_open || live_tabs > 0, |btn| {
                                            btn.child("Shell")
                                        })
                                        .when(live_tabs > 0, |btn| {
                                            btn.child(
                                                div()
                                                    .px(px(4.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::signal_live())
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(9.5))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(rgba(0x0b0b0bff))
                                                    .child(live_tabs.to_string()),
                                            )
                                        }),
                                )
                            },
                        )
                        // Opt-In Remote File Browser button (Native v0.1.28+ Owner)
                        .when_some(
                            active_info.filter(|i| {
                                i.protocol == HostProtocol::Native
                                    && i.connected
                                    && i.file_browser_supported
                                    && !matches!(
                                        i.token_role,
                                        Some(role)
                                            if role
                                                != versyxdesk_core::desktop::native_proto::TokenRole::Owner
                                    )
                            }),
                            |row, info| {
                                let fb_open = wb.file_browser_open;
                                let allowed = info.file_browser_allowed;
                                let tip: gpui::SharedString = if allowed {
                                    "Open Remote File Browser".into()
                                } else {
                                    "Remote File Browser (opt-in — enable in Host Card Settings)"
                                        .into()
                                };
                                row.child(
                                    div()
                                        .id("tb-file-browser-toggle")
                                        .flex_none()
                                        .h(px(CTRL_HEIGHT))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(if tight_bar { 3. } else { 5. }))
                                        .px(px(if ultra_tight_bar {
                                            5.
                                        } else if tight_bar {
                                            6.
                                        } else {
                                            7.
                                        }))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if fb_open {
                                            theme::bg_selected()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .border_1()
                                        .border_color(if fb_open {
                                            theme::border_strong()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if fb_open {
                                            theme::text_white()
                                        } else if allowed {
                                            theme::text_secondary()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| {
                                            if fb_open {
                                                s
                                            } else {
                                                s.bg(theme::bg_hover())
                                                    .text_color(theme::text_white())
                                            }
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_remote_file_browser(window, cx);
                                        }))
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                        .child(Icon::new(VersyxIcon::Folder).size(px(12.5)))
                                        .when(!tight_bar || fb_open, |btn| btn.child("Files")),
                                )
                            },
                        )
                        .child(
                            div()
                                .id("tb-fullscreen")
                                .size(px(CTRL_HEIGHT))
                                .rounded(px(theme::RADIUS_SM))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                                .tooltip(|window, cx| {
                                    Tooltip::new("Fullscreen (F11)").build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_fullscreen_mode(window, cx);
                                }))
                                .child(Icon::new(IconName::Maximize).size(px(12.5))),
                        )
                        .child(toolbar_sep(ultra_tight_bar))
                })
                // Group 4b: Command Palette (Ctrl+K) shortcut pill
                .child(
                    div()
                        .id("tb-command-palette")
                        .h(px(CTRL_HEIGHT))
                        .px(px(if tight_bar { 6. } else { 7. }))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if wb.command_palette_open {
                            theme::bg_selected()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .border_1()
                        .border_color(if wb.command_palette_open {
                            theme::border_strong()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(5.))
                        .text_color(if wb.command_palette_open {
                            theme::text_white()
                        } else {
                            theme::text_muted()
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                        .tooltip(|window, cx| {
                            Tooltip::new("Command Palette (Ctrl+K)").build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_command_palette(window, cx);
                        }))
                        .child(Icon::new(IconName::Search).size(px(12.5)))
                        .when(!tight_bar, |btn| {
                            btn.child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_dim())
                                    .child("Ctrl+K"),
                            )
                        }),
                )
                // Group 5: AI Sidebar Toggle (icon-only, flat, transparent at rest)
                .child({
                    let show_sidebar = wb.show_sidebar;
                    div()
                        .id("tb-ai-sidebar")
                        .size(px(CTRL_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(theme::RADIUS_SM))
                        .text_color(if show_sidebar {
                            theme::text_white()
                        } else {
                            theme::text_muted()
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                        .tooltip(move |window, cx| {
                            Tooltip::new(if show_sidebar {
                                "Hide AI sidebar"
                            } else {
                                "Show AI sidebar"
                            })
                            .build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_sidebar = !this.show_sidebar;
                            if !this.show_sidebar {
                                this.hovered_overlay = None;
                            }
                            cx.notify();
                        }))
                        .child(Icon::new(IconName::Bot).size(px(13.5)))
                })
                // Quick Lock Vault button (shown when Windows Hello or Passphrase lock is active)
                .when(
                    wb.vault_status.mode != VaultLockMode::DpapiOnly && !wb.vault_status.locked,
                    |bar| {
                        bar.child(
                            div()
                                .id("tb-lock-vault")
                                .size(px(CTRL_HEIGHT))
                                .rounded(px(theme::RADIUS_SM))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_muted())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                                .tooltip(|window, cx| {
                                    Tooltip::new("Lock Security Vault").build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.lock_vault_now(window, cx);
                                }))
                                .child(Icon::new(VersyxIcon::Lock).size(px(13.))),
                        )
                    },
                )
                // Group 6: Help (? ▾) menu — transparent at rest, active fill ONLY when open
                .child({
                    let show_update_dot = wb.has_visible_update_indicator();
                    div()
                        .id("tb-help")
                        .h(px(CTRL_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(3.))
                        .px(px(7.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if wb.help_popover_open {
                            theme::bg_selected()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .text_color(if wb.help_popover_open {
                            theme::text_white()
                        } else {
                            theme::text_muted()
                        })
                        .cursor_pointer()
                        .hover(|s| {
                            if wb.help_popover_open {
                                s
                            } else {
                                s.bg(theme::bg_hover()).text_color(theme::text_white())
                            }
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            let next = !this.help_popover_open;
                            this.close_topbar_popovers();
                            this.help_popover_open = next;
                            if next {
                                this.release_held_modifiers(cx);
                            } else {
                                this.restore_viewport_focus_if_unblocked(window, cx);
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .relative()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(VersyxIcon::CircleHelp).size(px(13.5)))
                                .when(show_update_dot, |wrap| {
                                    wrap.child(
                                        div()
                                            .absolute()
                                            .top(px(-2.))
                                            .right(px(-2.5))
                                            .size(px(6.))
                                            .rounded_full()
                                            .bg(theme::signal_live())
                                            .border_1()
                                            .border_color(theme::bg_topbar()),
                                    )
                                }),
                        )
                        .child(
                            Icon::new(IconName::ChevronDown)
                                .size(px(10.5))
                                .text_color(if wb.help_popover_open {
                                    theme::text_secondary()
                                } else {
                                    theme::text_dim()
                                }),
                        )
                }),
        )
        // ---------------- NATIVE WINDOWS 11 CAPTION CONTROLS (Min / Max+Snap / Close) ----------------
        .when(!is_fullscreen, |bar| {
            bar.child(
                div()
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(toolbar_sep(ultra_tight_bar))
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
        .text_color(theme::text_secondary())
        .window_control_area(area)
        .hover(move |s| {
            if is_close {
                s.bg(theme::window_close_hover())
                    .text_color(rgba(0xffffffff))
            } else {
                s.bg(theme::bg_white_06()).text_color(theme::text_white())
            }
        })
        .active(move |s| {
            if is_close {
                s.bg(rgba(0xa82417ff)).text_color(rgba(0xffffffff))
            } else {
                s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
            }
        })
        .child(Icon::new(icon).size(px(14.)))
}

#[allow(clippy::too_many_arguments)]
fn control_mode_item(
    ix: usize,
    label: &'static str,
    mode: ControlMode,
    current: ControlMode,
    active_bg: gpui::Hsla,
    active_text: gpui::Hsla,
    ultra_tight: bool,
    tight: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = mode == current;
    div()
        .id(("tb-mode", ix))
        .h_full()
        .px(px(if ultra_tight {
            4.5
        } else if tight {
            6.
        } else {
            8.
        }))
        .rounded(px(theme::RADIUS_SM))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(theme::TEXT_XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .bg(if active {
            active_bg
        } else {
            rgba(0x00000000).into()
        })
        .text_color(if active {
            active_text
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.text_color(theme::text_white()).bg(theme::bg_hover())
            } else {
                s
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(s) = this.active_session.clone() {
                let info = s.get_info();
                if mode != ControlMode::Watch && !info.input_allowed {
                    this.show_toast(
                        "View-only access token: session is locked to Watch mode",
                        "warning",
                        cx,
                    );
                    return;
                }
                // Disarm & release held remote keys BEFORE flipping control mode so key-up frames
                // are still transmitted before `send_human_key` begins ignoring Watch/Auto input!
                if !VersyxDeskWorkbench::is_human_input_mode(mode) {
                    this.disarm_keyboard_grab_and_release(cx);
                }
                s.set_control_mode(mode);
                this.refresh_all_snapshots(cx);
            }
        }))
        .child(label)
}

fn format_remaining_token_ttl(expires_iso: &str) -> Option<String> {
    let exp = chrono::DateTime::parse_from_rfc3339(expires_iso).ok()?;
    let secs = (exp.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_seconds();
    if secs <= 0 {
        return Some("expiring".to_string());
    }
    if secs < 60 {
        return Some(format!("{secs}s"));
    }
    let mins = (secs + 59) / 60;
    if mins < 60 {
        return Some(format!("{mins}m"));
    }
    let hours = mins / 60;
    let rem_m = mins % 60;
    if hours < 24 {
        if rem_m == 0 {
            Some(format!("{hours}h"))
        } else {
            Some(format!("{hours}h {rem_m}m"))
        }
    } else {
        let days = hours / 24;
        Some(format!("{days}d"))
    }
}

fn scale_mode_item(
    ix: usize,
    label: &'static str,
    mode: ScaleMode,
    current: ScaleMode,
    ultra_tight: bool,
    tight: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = mode == current;
    div()
        .id(("tb-scale-opt", ix))
        .h_full()
        .px(px(if ultra_tight {
            4.5
        } else if tight {
            6.
        } else {
            8.
        }))
        .rounded(px(theme::RADIUS_SM))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(theme::TEXT_XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .bg(if active {
            theme::bg_selected()
        } else {
            rgba(0x00000000).into()
        })
        .text_color(if active {
            theme::text_white()
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.text_color(theme::text_white()).bg(theme::bg_hover())
            } else {
                s
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.scale_mode = mode;
            cx.notify();
        }))
        .child(label)
}

#[allow(clippy::too_many_arguments)]
fn hotkey_action(
    id: &'static str,
    label: &'static str,
    fg: gpui::Hsla,
    hover_fg: gpui::Hsla,
    hover_bg: gpui::Hsla,
    keys: &'static [&'static str],
    ultra_tight: bool,
    tight: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    div()
        .id(id)
        .h(px(CTRL_HEIGHT))
        .px(px(if ultra_tight {
            4.
        } else if tight {
            5.
        } else {
            7.
        }))
        .rounded(px(theme::RADIUS_SM))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(theme::TEXT_XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.send_human_hotkey(keys, cx);
        }))
        .child(label)
}

/// Floating popovers anchored directly under the TopBar with click-away backdrop (Left & Right click).
pub fn render_topbar_popovers(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    if !wb.host_switcher_open
        && !wb.telemetry_popover_open
        && !wb.clipboard_popover_open
        && !wb.display_popover_open
        && !wb.grid_popover_open
        && !wb.zones_popover_open
        && !wb.audio_popover_open
        && !wb.help_popover_open
    {
        return None;
    }

    let mut layer = div()
        .id("topbar-popover-backdrop")
        .absolute()
        .top(px(TOPBAR_HEIGHT))
        .left_0()
        .right_0()
        .bottom_0()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.close_topbar_popovers();
                this.restore_viewport_focus_if_unblocked(window, cx);
                cx.notify();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, _, window, cx| {
                this.close_topbar_popovers();
                this.restore_viewport_focus_if_unblocked(window, cx);
                cx.notify();
            }),
        )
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
        );

    // 1. Host / Session Switcher Dropdown
    if wb.host_switcher_open {
        let active_host_id = wb.active_session.as_ref().map(|s| s.host.id.clone());
        let active_sess_id = wb.active_session_id.clone();
        let show_sandbox = wb.is_sandbox_enabled();
        let visible_hosts: Vec<_> = wb
            .hosts
            .iter()
            .filter(|host| {
                host.protocol != HostProtocol::Sandbox
                    || show_sandbox
                    || active_host_id.as_deref() == Some(host.id.as_str())
                    || wb.sessions.iter().any(|s| s.host_id == host.id)
            })
            .collect();
        let no_visible_hosts = visible_hosts.is_empty();

        layer = layer.child(
            div()
                .id("popover-host-switcher")
                .absolute()
                .top(px(6.))
                .left(px(44.))
                .w(px(332.))
                .max_w_full()
                .rounded(px(theme::RADIUS_MD))
                .bg(theme::bg_topbar())
                .border_1()
                .border_color(theme::border_hairline())
                .shadow_lg()
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pb_2()
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .child("REMOTE TARGETS"),
                        )
                        .child(
                            div()
                                .id("sw-add-pc")
                                .px(px(7.))
                                .py(px(3.))
                                .rounded(px(theme::RADIUS_SM))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_new_host_modal(window, cx);
                                }))
                                .child("+ Add PC"),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .max_h(px(340.))
                        .min_h(px(0.))
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .child(
                            div()
                                .id("sw-hosts-scroll")
                                .size_full()
                                .overflow_y_scrollbar()
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .when(no_visible_hosts, |list| {
                                            list.child(
                                                div()
                                                    .px_2()
                                                    .py(px(10.))
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_dim())
                                                    .child(
                                                        "No saved targets yet. Click + Add PC to add one.",
                                                    ),
                                            )
                                        })
                                        .children(visible_hosts.into_iter().enumerate().map(|(ix, host)| {
                                            let hid = host.id.clone();
                                            let is_active =
                                                active_host_id.as_deref() == Some(host.id.as_str());
                                            let has_session =
                                                wb.sessions.iter().any(|s| s.host_id == host.id);
                                            let proto = match host.protocol {
                                                HostProtocol::Native => "NATIVE",
                                                HostProtocol::Sandbox => "SANDBOX",
                                                HostProtocol::Rdp => "RDP",
                                                HostProtocol::Vnc => "VNC",
                                            };
                                            let subtitle = if host.protocol == HostProtocol::Sandbox
                                            {
                                                "Built-in Windows 11 Simulator".to_string()
                                            } else {
                                                format!(
                                                    "{} · {proto}",
                                                    crate::state::format_host_port(
                                                        &host.hostname,
                                                        host.port
                                                    )
                                                )
                                            };
                                            div()
                                                .id(("sw-host", ix))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .px_2()
                                                .py(px(6.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if is_active {
                                                    theme::bg_selected()
                                                } else {
                                                    rgba(0x00000000).into()
                                                })
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    if is_active {
                                                        s
                                                    } else {
                                                        s.bg(theme::bg_hover())
                                                    }
                                                })
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.launch_host(&hid, window, cx);
                                                }))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .flex_none()
                                                                .size(px(7.))
                                                                .rounded_full()
                                                                .bg(if is_active || has_session {
                                                                    theme::signal_live()
                                                                } else {
                                                                    theme::text_dim()
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .flex()
                                                                .flex_col()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_size(px(theme::TEXT_SM))
                                                                        .font_weight(
                                                                            gpui::FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(
                                                                            theme::text_primary(),
                                                                        )
                                                                        .child(host.name.clone()),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_size(px(theme::TEXT_XS))
                                                                        .font_family(
                                                                            theme::MONO_FONT,
                                                                        )
                                                                        .text_color(
                                                                            theme::text_dim(),
                                                                        )
                                                                        .child(subtitle),
                                                                ),
                                                        ),
                                                )
                                                .when(has_session && !is_active, |row| {
                                                    row.child(
                                                        div()
                                                            .flex_none()
                                                            .px(px(5.))
                                                            .py(px(1.))
                                                            .rounded(px(theme::RADIUS_XS))
                                                            .bg(theme::signal_live_bg())
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(theme::signal_live_text())
                                                            .child("LIVE"),
                                                    )
                                                })
                                        })),
                                ),
                        ),
                )
                .when_some(active_sess_id, |card, sid| {
                    card.child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("sw-detach")
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .py(px(6.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_pill())
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_pill_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.detach_session(window, cx);
                                    }))
                                    .child("Detach (Keep Alive)"),
                            )
                            .child(
                                div()
                                    .id("sw-end")
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::rose_bg())
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::rose_300())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(rgba(0xef444438)).text_color(theme::rose_200())
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.end_session(&sid, window, cx);
                                    }))
                                    .child("End"),
                            ),
                    )
                }),
        );
    }

    // 1b. Live Telemetry & Host Resource Popover
    if wb.telemetry_popover_open
        && let Some(info) = active_info
    {
        let tel = info.telemetry.unwrap_or_default();
        let effective_transport = info.active_transport.or_else(|| {
            info.ssh_jump_via
                .as_ref()
                .map(|_| ActiveTransportKind::SshTcp)
        });
        let proto_label = telemetry_protocol_badge(info.protocol, effective_transport);
        let rtt_str = tel
            .rtt_ms
            .map(|ms| format!("{ms} ms"))
            .unwrap_or_else(|| "—".to_string());
        let rtt_col = match rtt_tone(tel.rtt_ms) {
            RttTone::Good => theme::signal_live_text(),
            RttTone::Warn => theme::amber_300(),
            RttTone::High => theme::rose_300(),
            RttTone::Muted => theme::text_muted(),
        };
        let fps_str = format_fps(tel.fps);
        let bw_str = if info.protocol == HostProtocol::Native {
            format_bandwidth(tel.rx_bytes_per_sec)
        } else {
            "—".to_string()
        };
        let video_bps = tel.rx_bytes_per_sec.saturating_sub(tel.audio_bytes_per_sec);
        let host_ver = info
            .host_version
            .as_deref()
            .map(|v| format!(" · Host v{v}"))
            .unwrap_or_default();
        let compact_left = if window.viewport_size().width < px(1460.) {
            148.
        } else {
            240.
        };

        layer = layer.child(
            div()
                .id("popover-telemetry")
                .absolute()
                .top(px(6.))
                .left(px(compact_left))
                .w(px(312.))
                .max_w_full()
                .rounded(px(theme::RADIUS_MD))
                .bg(theme::bg_topbar())
                .border_1()
                .border_color(theme::border_hairline())
                .shadow_lg()
                .p_3()
                .flex()
                .flex_col()
                .gap(px(10.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child("Stream Telemetry"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_pill())
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_muted())
                                        .child(proto_label),
                                )
                                .child(
                                    div()
                                        .id("tel-close")
                                        .p(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.telemetry_popover_open = false;
                                            this.restore_viewport_focus_if_unblocked(window, cx);
                                            cx.notify();
                                        }))
                                        .child(
                                            Icon::new(IconName::Close)
                                                .size(px(13.))
                                                .text_color(theme::text_muted()),
                                        ),
                                ),
                        ),
                )
                // 3-card metrics row (flex, never overflow_hidden CSS Grid)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .gap(px(6.))
                        .child(telemetry_metric_card("LATENCY", rtt_str, rtt_col))
                        .child(telemetry_metric_card("FPS", fps_str, theme::text_white()))
                        .child(telemetry_metric_card("BITRATE", bw_str, theme::text_primary())),
                )
                .when(
                    info.protocol == HostProtocol::Native && tel.audio_bytes_per_sec > 0,
                    |col| {
                        col.child(
                            div()
                                .w_full()
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_input())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_muted())
                                .child(format!(
                                    "Video {} · Audio {}",
                                    format_bandwidth(video_bps),
                                    format_bandwidth(tel.audio_bytes_per_sec)
                                )),
                        )
                    },
                )
                // QUIC UDP transport metrics (cumulative lost packets & congestion window)
                .when(
                    info.active_transport == Some(ActiveTransportKind::Quic)
                        || tel.quic_lost_packets.is_some()
                        || tel.quic_cwnd_bytes.is_some(),
                    |col| {
                        let lost_str = tel
                            .quic_lost_packets
                            .map(|n| format!("{n} pkt{}", if n == 1 { "" } else { "s" }))
                            .unwrap_or_else(|| "0 pkts".to_string());
                        let lost_col = match tel.quic_lost_packets {
                            Some(0) | None => theme::signal_live_text(),
                            Some(_) => theme::text_secondary(),
                        };
                        let cwnd_str = tel
                            .quic_cwnd_bytes
                            .map(format_cwnd_bytes)
                            .unwrap_or_else(|| "—".to_string());
                        col.child(
                            div()
                                .id("tel-quic-metrics")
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
                                .gap(px(8.))
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .tooltip(|window, cx| {
                                    Tooltip::new(
                                        "Cumulative QUIC lost packets & congestion window since connect",
                                    )
                                    .build(window, cx)
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .text_color(theme::text_dim())
                                                .child("QUIC LOST"),
                                        )
                                        .child(div().text_color(lost_col).child(lost_str)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .text_color(theme::text_dim())
                                                .child("CWND"),
                                        )
                                        .child(
                                            div()
                                                .text_color(theme::text_primary())
                                                .child(cwnd_str),
                                        ),
                                ),
                        )
                    },
                )
                // Remote Host CPU & Memory (Versyx Native v0.1.8+)
                .when(info.protocol == HostProtocol::Native, |col| {
                    col.child(
                        div()
                            .w_full()
                            .pt(px(8.))
                            .border_t_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_muted())
                                    .child("REMOTE HOST RESOURCES"),
                            )
                            .when_some(tel.host_cpu_percent, |sec, cpu| {
                                let clamped = if cpu.is_finite() {
                                    cpu.clamp(0.0, 100.0)
                                } else {
                                    0.0
                                };
                                let bar_col = if clamped >= 85.0 {
                                    theme::rose_400()
                                } else if clamped >= 65.0 {
                                    theme::amber_400()
                                } else {
                                    theme::text_primary()
                                };
                                sec.child(telemetry_resource_bar(
                                    "Host CPU",
                                    format!("{clamped:.1}%"),
                                    clamped / 100.0,
                                    bar_col,
                                ))
                            })
                            .when(
                                tel.host_ram_total_mb.is_some_and(|t| t > 0),
                                |sec| {
                                    let used = tel.host_ram_used_mb.unwrap_or(0);
                                    let total = tel.host_ram_total_mb.unwrap_or(1);
                                    let raw_pct = tel.host_ram_percent.unwrap_or(0.0);
                                    let pct = if raw_pct.is_finite() {
                                        raw_pct.clamp(0.0, 100.0)
                                    } else {
                                        0.0
                                    };
                                    let bar_col = if pct >= 90.0 {
                                        theme::rose_400()
                                    } else if pct >= 75.0 {
                                        theme::amber_400()
                                    } else {
                                        theme::text_primary()
                                    };
                                    sec.child(telemetry_resource_bar(
                                        "Host RAM",
                                        format!("{} ({pct:.0}%)", format_ram_gb(used, total)),
                                        pct / 100.0,
                                        bar_col,
                                    ))
                                },
                            )
                    .when_some(
                        info.video_codec.as_ref().filter(|_| info.video_codec_supported),
                        |sec, vc| {
                            let codec_lbl = vc.active_codec.badge_label(vc.hardware_accelerated);
                            let br_lbl = if vc.target_bitrate_kbps > 0 {
                                format!("{:.1} Mbps", vc.target_bitrate_kbps as f32 / 1000.0)
                            } else {
                                "Lossless".to_string()
                            };
                            let enc_sub = vc
                                .encoder_name
                                .clone()
                                .unwrap_or_else(|| "Windows Media Foundation".to_string());
                            sec.child(
                                div()
                                    .pt(px(4.))
                                    .border_t_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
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
                                                    .text_color(theme::text_muted())
                                                    .child("VIDEO CODEC"),
                                            )
                                            .child(
                                                div()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(if vc.hardware_accelerated {
                                                        theme::signal_live_text()
                                                    } else {
                                                        theme::text_primary()
                                                    })
                                                    .child(format!("{codec_lbl} · {br_lbl}")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_dim())
                                            .child(if vc.lossless_text_refinement
                                                && vc.active_codec
                                                    != versyxdesk_core::types::ActiveVideoCodec::Tiles
                                            {
                                                format!("{enc_sub} · Lossless text polish on")
                                            } else {
                                                enc_sub
                                            }),
                                    ),
                            )
                        },
                    )
                    .when(
                                info.connected
                                    && tel.host_cpu_percent.is_none()
                                    && info.telemetry_supported,
                                |sec| {
                                    sec.child(
                                        div()
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::text_dim())
                                            .child("Sampling host CPU & memory…"),
                                    )
                                },
                            )
                            .when(info.connected && !info.telemetry_supported, |sec| {
                                sec.child(
                                    div()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child(
                                            "Host CPU/RAM telemetry unavailable (disabled via --no-telemetry or host < v0.1.8).",
                                        ),
                                )
                            })
                            .when(!info.connected, |sec| {
                                sec.child(
                                    div()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::amber_300())
                                        .child(if info.reconnect.is_some() {
                                            "Reconnecting to host — live metrics will resume automatically."
                                        } else {
                                            "Waiting for host connection…"
                                        }),
                                )
                            }),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .pt(px(6.))
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .truncate()
                        .child(format!("{}×{}{host_ver}", info.width, info.height)),
                ),
        );
    }

    // 2. Grid Overlay & Colour Picker Popover
    if wb.grid_popover_open {
        layer = layer.child(color_picker::render_grid_popover(wb, window, cx));
    }

    // 2a. Saved Regions & Protected Zones Overlay Popover
    if wb.zones_popover_open {
        let region_count = wb.active_host_regions.len();
        let zone_count = wb.active_host_guardrails.protected_zones.len();
        let overlays_on = wb.show_overlays;
        let zones_right_offset = if window.is_fullscreen() { 264. } else { 400. };

        layer = layer.child(
            div()
                .id("popover-zones")
                .absolute()
                .top(px(6.))
                .right(px(zones_right_offset))
                .w(px(278.))
                .max_w_full()
                .rounded(px(theme::RADIUS_MD))
                .bg(theme::bg_topbar())
                .border_1()
                .border_color(theme::border_hairline())
                .shadow_lg()
                .p_3()
                .flex()
                .flex_col()
                .gap(px(10.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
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
                                    theme::border_subtle()
                                })
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .cursor_pointer()
                                .hover(|s| {
                                    if overlays_on {
                                        s.bg(theme::sky_bg_hover())
                                    } else {
                                        s.bg(theme::bg_pill_hover())
                                    }
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_overlays(cx);
                                }))
                                .child(
                                    Icon::new(if overlays_on {
                                        IconName::Eye
                                    } else {
                                        IconName::EyeOff
                                    })
                                    .size(px(11.5))
                                    .text_color(if overlays_on {
                                        theme::sky_300()
                                    } else {
                                        theme::text_muted()
                                    }),
                                )
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if overlays_on {
                                            theme::sky_200()
                                        } else {
                                            theme::text_muted()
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
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_input())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(6.))
                                                .rounded_full()
                                                .bg(theme::sky_400()),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_secondary())
                                                .child("Regions"),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::sky_300())
                                        .child(region_count.to_string()),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(8.))
                                .py(px(6.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_input())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(6.))
                                                .rounded_full()
                                                .bg(theme::amber_400()),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_secondary())
                                                .child("No-Click"),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::amber_300())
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
                                .gap(px(6.))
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
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            Icon::new(IconName::Plus)
                                                .size(px(12.))
                                                .text_color(theme::sky_300()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::sky_200())
                                                .child("Draw Saved Region"),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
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
                                .bg(theme::amber_bg())
                                .border_1()
                                .border_color(theme::amber_border())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xf59e0b36)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_viewport_draw(
                                        ViewportDrawTarget::new_protected_zone(),
                                        window,
                                        cx,
                                    );
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            Icon::new(IconName::Plus)
                                                .size(px(12.))
                                                .text_color(theme::amber_300()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::amber_200())
                                                .child("Draw Protected Zone"),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::amber_300())
                                        .child("No-Click"),
                                ),
                        ),
                )
                .child(
                    div()
                        .pt(px(6.))
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .child(
                            div()
                                .id("zones-pop-manage")
                                .w_full()
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .flex()
                                .items_center()
                                .justify_between()
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.zones_popover_open = false;
                                    this.show_sidebar = true;
                                    this.sidebar_tab = SidebarTab::Controls;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_secondary())
                                        .child("Manage in Controls"),
                                )
                                .child(
                                    Icon::new(IconName::ChevronRight)
                                        .size(px(12.))
                                        .text_color(theme::text_dim()),
                                ),
                        ),
                ),
        );
    }

    // 2b. Remote System Audio Volume & Status Popover
    if wb.audio_popover_open {
        let audio_ui = audio_ui_status(active_info, wb.audio_muted, wb.audio_volume_percent);
        let pct = wb.audio_volume_percent.min(100);
        let effective_muted = wb.audio_muted
            || active_info.is_some_and(|i| {
                matches!(i.protocol, HostProtocol::Native | HostProtocol::Rdp) && !i.audio_streaming
            });
        let fill_frac = if effective_muted {
            0.0f32
        } else {
            f32::from(pct) / 100.0
        };
        let slider_bounds = wb.audio_slider_bounds.clone();
        let audio_right_offset = if window.is_fullscreen() { 220. } else { 360. };
        let (badge_bg, badge_fg) = match audio_ui.tone {
            AudioUiTone::Live => (theme::signal_live_bg(), theme::signal_live_text()),
            AudioUiTone::Warn => (theme::amber_bg(), theme::amber_300()),
            AudioUiTone::Muted => (theme::bg_pill(), theme::text_muted()),
        };

        layer = layer.child(
            div()
                .id("popover-audio")
                .absolute()
                .top(px(6.))
                .right(px(audio_right_offset))
                .w(px(276.))
                .max_w_full()
                .rounded(px(theme::RADIUS_MD))
                .bg(theme::bg_topbar())
                .border_1()
                .border_color(theme::border_hairline())
                .shadow_lg()
                .p_3()
                .flex()
                .flex_col()
                .gap(px(10.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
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
                                .min_w_0()
                                .child(
                                    Icon::new(
                                        if audio_topbar_button_presentation(&audio_ui, pct).0 {
                                            VersyxIcon::Volume2
                                        } else {
                                            VersyxIcon::VolumeX
                                        },
                                    )
                                    .size(px(13.5))
                                    .text_color(theme::text_primary())
                                    .flex_none(),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .child("System Audio"),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(7.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(badge_bg)
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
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
                                    // Mute / Unmute toggle icon button
                                    .child(
                                        div()
                                            .id("audio-pop-mute")
                                            .flex_none()
                                            .size(px(26.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if effective_muted {
                                                theme::bg_selected()
                                            } else {
                                                theme::bg_pill()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::bg_pill_hover()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_audio_mute(cx);
                                            }))
                                            .child(
                                                Icon::new(if effective_muted || pct == 0 {
                                                    VersyxIcon::VolumeX
                                                } else {
                                                    VersyxIcon::Volume2
                                                })
                                                .size(px(13.))
                                                .text_color(if effective_muted {
                                                    theme::text_muted()
                                                } else {
                                                    theme::text_white()
                                                }),
                                            ),
                                    )
                                    // Interactive horizontal monochrome volume track
                                    // Drag moves are handled once on `topbar-popover-backdrop` to avoid double notifies.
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
                                                cx.listener(
                                                    |this, evt: &MouseDownEvent, _, cx| {
                                                        this.audio_volume_dragging = true;
                                                        this.update_audio_volume_from_point(
                                                            evt.position,
                                                            cx,
                                                        );
                                                        cx.stop_propagation();
                                                    },
                                                ),
                                            )
                                            .child(
                                                div()
                                                    .relative()
                                                    .w_full()
                                                    .h(px(4.))
                                                    .rounded_full()
                                                    .bg(theme::bg_selected())
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .h_full()
                                                            .w(relative(fill_frac))
                                                            .bg(if effective_muted {
                                                                theme::text_dim()
                                                            } else {
                                                                theme::text_white()
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .absolute()
                                                    .left(relative(fill_frac))
                                                    .ml(px(-5.5))
                                                    .size(px(11.))
                                                    .rounded_full()
                                                    .bg(if effective_muted {
                                                        theme::text_muted()
                                                    } else {
                                                        theme::text_white()
                                                    })
                                                    .border_1()
                                                    .border_color(theme::bg_app()),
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
                                    // Tabular monospace volume readout
                                    .child(
                                        div()
                                            .flex_none()
                                            .w(px(34.))
                                            .text_right()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(if effective_muted {
                                                theme::text_dim()
                                            } else {
                                                theme::text_primary()
                                            })
                                            .child(if effective_muted {
                                                "0%".to_string()
                                            } else {
                                                format!("{pct}%")
                                            }),
                                    ),
                            )
                            // Quick volume preset pills
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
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
                                        .map(|(ix, (lbl, preset_pct, is_mute_pill))| {
                                            let selected = if is_mute_pill {
                                                effective_muted
                                            } else {
                                                !effective_muted && pct == preset_pct
                                            };
                                            div()
                                                .id(("audio-preset", ix))
                                                .flex_1()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .py(px(4.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if selected {
                                                    theme::bg_selected()
                                                } else {
                                                    theme::bg_pill()
                                                })
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(if selected {
                                                    theme::text_white()
                                                } else {
                                                    theme::text_secondary()
                                                })
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    if selected {
                                                        s
                                                    } else {
                                                        s.bg(theme::bg_pill_hover())
                                                            .text_color(theme::text_white())
                                                    }
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if is_mute_pill {
                                                        this.set_audio_muted_state(true, cx);
                                                    } else {
                                                        this.set_audio_volume_live(
                                                            preset_pct, true, cx,
                                                        );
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
                            .px(px(9.))
                            .py(px(7.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_input())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .text_size(px(theme::TEXT_XS))
                            .text_color(if audio_ui.tone == AudioUiTone::Warn {
                                theme::amber_300()
                            } else {
                                theme::text_muted()
                            })
                            .child(msg),
                    )
                }),
        );
    }

    // 3. Clipboard Sync Popover
    if wb.clipboard_popover_open {
        let remote_img_meta = active_info.and_then(|i| i.clipboard_image.clone());
        let is_legacy_native_clip = active_info
            .is_some_and(|i| i.protocol == HostProtocol::Native && i.connected && !i.clipboard_image_supported);
        let auto_sync = wb.clipboard_auto_sync;
        layer = layer.child(
            div()
                .id("popover-clipboard")
                .absolute()
                .top(px(6.))
                .right(px(14.))
                .w(px(396.))
                .max_w_full()
                .rounded(px(theme::RADIUS_MD))
                .bg(theme::bg_topbar())
                .border_1()
                .border_color(theme::border_hairline())
                .shadow_lg()
                .p_3()
                .flex()
                .flex_col()
                .gap(px(10.))
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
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
                                            theme::signal_live_bg()
                                        } else {
                                            theme::bg_pill()
                                        })
                                        .border_1()
                                        .border_color(if auto_sync {
                                            theme::signal_live_border()
                                        } else {
                                            theme::border_subtle()
                                        })
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .cursor_pointer()
                                        .hover(|s| {
                                            if auto_sync {
                                                s
                                            } else {
                                                s.bg(theme::bg_pill_hover())
                                            }
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_clipboard_auto_sync(cx);
                                        }))
                                        .child(
                                            div().size(px(5.5)).rounded_full().bg(if auto_sync {
                                                theme::signal_live()
                                            } else {
                                                theme::text_dim()
                                            }),
                                        )
                                        .child(
                                            div()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(if auto_sync {
                                                    theme::signal_live_text()
                                                } else {
                                                    theme::text_muted()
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
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.clipboard_popover_open = false;
                                            this.restore_viewport_focus_if_unblocked(window, cx);
                                            cx.notify();
                                        }))
                                        .child(
                                            Icon::new(IconName::Close)
                                                .size(px(14.))
                                                .text_color(theme::text_muted()),
                                        ),
                                ),
                        ),
                )
                // Latest Remote Clipboard Image card (PNG screenshots / Copy Image)
                .when_some(remote_img_meta, |col, meta| {
                    col.child(
                        div()
                            .w_full()
                            .px(px(9.))
                            .py(px(7.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_input())
                            .border_1()
                            .border_color(theme::border_subtle())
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
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_primary())
                                            .child("Synced Clipboard Image"),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_muted())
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
                                    .px(px(9.))
                                    .py(px(4.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_pill())
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.copy_remote_image_to_local(cx);
                                    }))
                                    .child("Copy Image"),
                            ),
                    )
                })
                .when(is_legacy_native_clip, |col| {
                    col.child(
                        div()
                            .w_full()
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_input())
                            .text_size(px(theme::TEXT_2XS))
                            .text_color(theme::text_dim())
                            .child("Image clipboard sync requires VersyxDesk-Host v0.1.8+."),
                    )
                })
                .child(theme::styled_textarea(&wb.clipboard_input, 114., window, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(4.))
                        .child(
                            div()
                                .id("clip-local-to-pc")
                                .px(px(9.))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_hover()).text_color(theme::text_white())
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.paste_from_local_clipboard(window, cx);
                                }))
                                .child("Sync Local → PC"),
                        )
                        .child(
                            div()
                                .id("clip-copy-local")
                                .px(px(9.))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_hover()).text_color(theme::text_white())
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pull_remote_clipboard_to_local(window, cx);
                                }))
                                .child("Copy Text"),
                        )
                        .child(
                            div()
                                .id("clip-push-pc")
                                .px(px(11.))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::btn_elevated_bg())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::btn_elevated_hover()))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.sync_clipboard_to_remote(window, cx);
                                }))
                                .child("Push Text"),
                        ),
                ),
        );
    }

    // 3. Display Resolution & Multi-Monitor Popover
    if wb.display_popover_open {
        let presets: [(&str, u32, u32); 3] = [
            ("1280×720", 1280, 720),
            ("1600×900", 1600, 900),
            ("1920×1080", 1920, 1080),
        ];
        let is_native_sess = active_info
            .map(|i| i.protocol == HostProtocol::Native)
            .unwrap_or(false);
        let remote_monitors = active_info
            .map(|i| i.remote_monitors.clone())
            .unwrap_or_default();
        let active_mon_idx = active_info
            .map(|i| i.active_monitor_index)
            .unwrap_or(0);
        let win_h: f32 = window.viewport_size().height.into();
        let display_max_h = (win_h - TOPBAR_HEIGHT - 24.0).max(260.0);
        layer = layer.child(
            div()
                .id("popover-display")
                .absolute()
                .top(px(6.))
                .right(px(16.))
                .w(px(356.))
                .max_w_full()
                .max_h(px(display_max_h))
                .min_h(px(0.))
                .rounded(px(theme::RADIUS_MD))
                .bg(theme::bg_topbar())
                .border_1()
                .border_color(theme::border_hairline())
                .shadow_lg()
                .flex()
                .flex_col()
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("popover-display-scroll")
                        .size_full()
                        .overflow_y_scrollbar()
                        .child(
                            div()
                                .w_full()
                                .p_3()
                                .flex()
                                .flex_col()
                                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child("Display & Multi-Monitor"),
                        )
                        .child(
                            div()
                                .id("disp-close")
                                .p(px(3.))
                                .rounded(px(theme::RADIUS_SM))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.display_popover_open = false;
                                    this.restore_viewport_focus_if_unblocked(window, cx);
                                    cx.notify();
                                }))
                                .child(
                                    Icon::new(IconName::Close)
                                        .size(px(14.))
                                        .text_color(theme::text_muted()),
                                ),
                        ),
                )
                .when(is_native_sess && remote_monitors.is_empty(), |col| {
                    col.child(
                        div()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_input())
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::text_muted())
                            .child("Awaiting monitor list from VersyxDesk-Host…"),
                    )
                })
                .when(!remote_monitors.is_empty(), |col| {
                    let count = remote_monitors.len();
                    let mm_supported = active_info
                        .map(|i| i.multi_monitor_supported)
                        .unwrap_or(false);
                    let sbs_active = active_info.is_some_and(|i| wb.is_side_by_side_active(i));
                    let active_sid = active_info.map(|i| i.id.clone()).unwrap_or_default();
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
                                    .gap_2()
                                    .child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_muted())
                                            .child(format!("CONNECTED MONITORS ({count})")),
                                    )
                                    .when(count > 1 && mm_supported, |hdr| {
                                        hdr.child(
                                            div()
                                                .id("disp-side-by-side")
                                                .flex_none()
                                                .px(px(7.))
                                                .py(px(2.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if sbs_active {
                                                    theme::signal_live_bg()
                                                } else {
                                                    theme::bg_pill()
                                                })
                                                .border_1()
                                                .border_color(if sbs_active {
                                                    theme::signal_live_border()
                                                } else {
                                                    theme::border_subtle()
                                                })
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(if sbs_active {
                                                    theme::signal_live_text()
                                                } else {
                                                    theme::text_secondary()
                                                })
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    if sbs_active {
                                                        s
                                                    } else {
                                                        s.bg(theme::bg_pill_hover())
                                                            .text_color(theme::text_white())
                                                    }
                                                })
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
                                        let is_sbs_member =
                                            sbs_active && wb.side_by_side_monitors.contains(&idx);
                                        let is_popped = wb
                                            .open_monitor_windows
                                            .contains_key(&(active_sid.clone(), idx));
                                        div()
                                            .id(("disp-mon", idx as usize))
                                            .px(px(9.))
                                            .py(px(6.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if is_cur || is_sbs_member {
                                                theme::signal_live_bg()
                                            } else {
                                                theme::bg_input()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .cursor_pointer()
                                            .hover(|s| {
                                                if is_cur || is_sbs_member {
                                                    s
                                                } else {
                                                    s.bg(theme::bg_hover())
                                                }
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.focus_single_monitor(idx, window, cx);
                                            }))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .size(px(7.))
                                                            .rounded_full()
                                                            .bg(if is_cur || is_sbs_member {
                                                                theme::signal_live()
                                                            } else {
                                                                theme::text_dim()
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .text_size(px(theme::TEXT_XS))
                                                            .font_weight(if is_cur || is_sbs_member {
                                                                gpui::FontWeight::SEMIBOLD
                                                            } else {
                                                                gpui::FontWeight::MEDIUM
                                                            })
                                                            .text_color(if is_cur || is_sbs_member {
                                                                theme::signal_live_text()
                                                            } else {
                                                                theme::text_primary()
                                                            })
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
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(theme::text_muted())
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
                                                                    theme::bg_selected()
                                                                } else {
                                                                    theme::bg_pill()
                                                                })
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .text_color(if is_popped {
                                                                    theme::signal_live()
                                                                } else {
                                                                    theme::text_secondary()
                                                                })
                                                                .cursor_pointer()
                                                                .hover(|s| {
                                                                    s.bg(theme::bg_pill_hover())
                                                                        .text_color(
                                                                            theme::text_white(),
                                                                        )
                                                                })
                                                                .tooltip(move |window, cx| {
                                                                    Tooltip::new(if is_popped {
                                                                        "Focus pop-out monitor window"
                                                                    } else {
                                                                        "Pop out display into a separate window"
                                                                    })
                                                                    .build(window, cx)
                                                                })
                                                                .on_mouse_down(
                                                                    MouseButton::Left,
                                                                    |_, _, cx| {
                                                                        cx.stop_propagation();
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
                                                                    .size(px(10.5)),
                                                                ),
                                                        )
                                                    }),
                                            )
                                    })),
                            )
                            .when(is_native_sess && count > 1 && !mm_supported, |mon_col| {
                                mon_col.child(
                                    div()
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_dim())
                                        .child(
                                            "Side-by-side & pop-out windows require VersyxDesk-Host v0.1.14+",
                                        ),
                                )
                            }),
                    )
                })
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
                        let layout_presets: [(&str, RdpMonitorLayoutPreset); 4] = [
                            ("Single", RdpMonitorLayoutPreset::Single),
                            ("Match Local", RdpMonitorLayoutPreset::MatchLocal),
                            ("Dual 1080p", RdpMonitorLayoutPreset::Dual1080p),
                            ("Dual 1440p", RdpMonitorLayoutPreset::Dual1440p),
                        ];
                        col.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_muted())
                                        .child("RDP MULTI-MONITOR LAYOUT (LIVE)"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(6.))
                                        .children(layout_presets.into_iter().enumerate().map(
                                            |(ix, (lbl, preset))| {
                                                let is_active = active_preset == Some(preset);
                                                div()
                                                    .id(("disp-rdp-layout", ix))
                                                    .px(px(8.))
                                                    .py(px(5.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(if is_active {
                                                        theme::bg_selected()
                                                    } else {
                                                        theme::bg_pill()
                                                    })
                                                    .border_1()
                                                    .border_color(if is_active {
                                                        theme::border_strong()
                                                    } else {
                                                        rgba(0x00000000).into()
                                                    })
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(if is_active {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_secondary()
                                                    })
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        if is_active {
                                                            s
                                                        } else {
                                                            s.bg(theme::bg_pill_hover())
                                                                .text_color(theme::text_white())
                                                        }
                                                    })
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
                .when(!is_native_sess, |col| {
                    col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_muted())
                                    .child("RESOLUTION PRESETS"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .children(presets.into_iter().enumerate().map(|(ix, (lbl, w, h))| {
                                        div()
                                            .id(("disp-preset", ix))
                                            .px(px(9.))
                                            .py(px(5.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_pill())
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::text_secondary())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if let Some((nw, nh)) = this
                                                    .request_active_session_resize(w, h, window, cx)
                                                {
                                                    this.display_popover_open = false;
                                                    this.show_toast(
                                                        format!("Requested {nw}×{nh} display resize"),
                                                        "info",
                                                        cx,
                                                    );
                                                    this.refresh_all_snapshots(cx);
                                                }
                                            }))
                                            .child(lbl)
                                    }))
                                    .child(
                                        div()
                                            .id("disp-match-window")
                                            .px(px(9.))
                                            .py(px(5.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_selected())
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_white())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::btn_elevated_hover()))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.match_viewport_size(window, cx);
                                            }))
                                            .child("Match Window"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(theme::styled_input(&wb.resize_w_input)))
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_SM))
                                    .text_color(theme::text_dim())
                                    .child("×"),
                            )
                            .child(div().flex_1().min_w_0().child(theme::styled_input(&wb.resize_h_input)))
                            .child(
                                div()
                                    .id("disp-apply")
                                    .h(px(32.))
                                    .px(px(13.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::btn_elevated_bg())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::btn_elevated_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let w = this
                                            .resize_w_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .parse::<u32>()
                                            .unwrap_or(1280)
                                            .clamp(320, 3840);
                                        let h = this
                                            .resize_h_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .parse::<u32>()
                                            .unwrap_or(720)
                                            .clamp(240, 2160);
                                        if let Some((nw, nh)) =
                                            this.request_active_session_resize(w, h, window, cx)
                                        {
                                            this.display_popover_open = false;
                                            this.show_toast(
                                                format!("Requested {nw}×{nh} display resize"),
                                                "info",
                                                cx,
                                            );
                                            this.refresh_all_snapshots(cx);
                                        }
                                    }))
                                    .child("Apply"),
                            ),
                    )
                })
                .child(
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .child("MULTI-MONITOR SHORTCUTS"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id("disp-move-left")
                                        .flex_1()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .py(px(6.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_pill())
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_secondary())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_white())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send_human_hotkey(&["win", "shift", "left"], cx);
                                        }))
                                        .child("← Move App Left"),
                                )
                                .child(
                                    div()
                                        .id("disp-move-right")
                                        .flex_1()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .py(px(6.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_pill())
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_secondary())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_white())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send_human_hotkey(&["win", "shift", "right"], cx);
                                        }))
                                        .child("Move App Right →"),
                                ),
                        ),
                )
                .when(is_native_sess, |col| {
                    let cursor_sync_on = wb.remote_cursor_sync;
                    let cursor_supported = active_info
                        .map(|i| i.cursor_shape_supported)
                        .unwrap_or(false);
                    let is_connected_now = active_info.map(|i| i.connected).unwrap_or(false);
                    let status_text = if !cursor_sync_on {
                        "Off"
                    } else if is_connected_now && !cursor_supported {
                        "Host < v0.1.14"
                    } else {
                        "On"
                    };
                    col.child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(theme::border_subtle())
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
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_primary())
                                            .child("Remote Cursor Sync"),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_dim())
                                            .child(if is_connected_now && !cursor_supported {
                                                "Requires VersyxDesk-Host v0.1.14+"
                                            } else {
                                                "Match remote pointer shapes locally"
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .id("disp-cursor-sync")
                                    .flex_none()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if cursor_sync_on && (!is_connected_now || cursor_supported) {
                                        theme::signal_live_bg()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .border_1()
                                    .border_color(
                                        if cursor_sync_on && (!is_connected_now || cursor_supported)
                                        {
                                            theme::signal_live_border()
                                        } else {
                                            theme::border_subtle()
                                        },
                                    )
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(
                                        if cursor_sync_on && (!is_connected_now || cursor_supported)
                                        {
                                            theme::signal_live_text()
                                        } else {
                                            theme::text_muted()
                                        },
                                    )
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_pill_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_remote_cursor_sync(cx);
                                    }))
                                    .child(status_text),
                            ),
                    )
                })
                .when(is_native_sess, |col| {
                    let rel_locked = wb.relative_mouse_locked;
                    let rel_supported = active_info
                        .map(|i| i.relative_mouse_supported)
                        .unwrap_or(false);
                    let is_connected_now = active_info.map(|i| i.connected).unwrap_or(false);
                    let esc_lbl = wb.keyboard_grab_escape_chord.label();
                    let cur_sens = wb.relative_mouse_sensitivity_pct;
                    let status_text = if rel_locked {
                        "Locked"
                    } else if is_connected_now && !rel_supported {
                        "Host < v0.1.26"
                    } else {
                        "Off"
                    };
                    col.child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .flex_col()
                            .gap_2()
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
                                            .flex_col()
                                            .gap(px(1.))
                                            .child(
                                                div()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_primary())
                                                    .child("Relative Mouse Lock"),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::text_dim())
                                                    .child(if is_connected_now && !rel_supported {
                                                        "Requires VersyxDesk-Host v0.1.26+".to_string()
                                                    } else {
                                                        format!("Raw 3D/CAD deltas · Esc: {esc_lbl}")
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("disp-rel-mouse")
                                            .flex_none()
                                            .px(px(8.))
                                            .py(px(3.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if rel_locked {
                                                theme::signal_live_bg()
                                            } else {
                                                theme::bg_pill()
                                            })
                                            .border_1()
                                            .border_color(if rel_locked {
                                                theme::signal_live_border()
                                            } else {
                                                theme::border_subtle()
                                            })
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(if rel_locked {
                                                theme::signal_live_text()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::bg_pill_hover()))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_relative_mouse_lock(window, cx);
                                            }))
                                            .child(status_text),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(theme::TEXT_2XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_muted())
                                            .child(format!("Sensitivity ({cur_sens}%)")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .children(
                                                crate::relative_mouse::RELATIVE_MOUSE_SENSITIVITY_PRESETS
                                                    .into_iter()
                                                    .enumerate()
                                                    .map(|(idx, (pct, lbl))| {
                                                        let selected = cur_sens == pct;
                                                        div()
                                                            .id(("disp-rel-sens", idx))
                                                            .px(px(6.))
                                                            .py(px(2.))
                                                            .rounded(px(theme::RADIUS_SM))
                                                            .bg(if selected {
                                                                theme::bg_selected()
                                                            } else {
                                                                theme::bg_pill()
                                                            })
                                                            .border_1()
                                                            .border_color(if selected {
                                                                theme::border_strong()
                                                            } else {
                                                                theme::border_subtle()
                                                            })
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(if selected {
                                                                theme::text_white()
                                                            } else {
                                                                theme::text_secondary()
                                                            })
                                                            .cursor_pointer()
                                                            .hover(|s| {
                                                                if selected {
                                                                    s
                                                                } else {
                                                                    s.bg(theme::bg_pill_hover())
                                                                        .text_color(theme::text_white())
                                                                }
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.set_relative_mouse_sensitivity_pct(
                                                                        pct, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(lbl)
                                                    }),
                                            ),
                                    ),
                            )
                            .child({
                                let cur_pinch = wb.pinch_gesture_mode;
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(theme::TEXT_2XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_muted())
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
                                                    let selected = cur_pinch == mode;
                                                    div()
                                                        .id(("disp-pinch-mode", idx))
                                                        .px(px(6.))
                                                        .py(px(2.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(if selected {
                                                            theme::bg_selected()
                                                        } else {
                                                            theme::bg_pill()
                                                        })
                                                        .border_1()
                                                        .border_color(if selected {
                                                            theme::border_strong()
                                                        } else {
                                                            theme::border_subtle()
                                                        })
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(if selected {
                                                            theme::text_white()
                                                        } else {
                                                            theme::text_secondary()
                                                        })
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            if selected {
                                                                s
                                                            } else {
                                                                s.bg(theme::bg_pill_hover())
                                                                    .text_color(theme::text_white())
                                                            }
                                                        })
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
                                    )
                            }),
                    )
                })
                .child({
                    let auto_grab = wb.auto_grab_in_fullscreen;
                    let active_chord = wb.keyboard_grab_escape_chord;
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap_2()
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
                                        .flex_col()
                                        .gap(px(1.))
                                        .child(
                                            div()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_primary())
                                                .child("Auto-Grab in Fullscreen"),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_dim())
                                                .child("Forward Alt+Tab & Win shortcuts in F11"),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("disp-auto-grab")
                                        .flex_none()
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if auto_grab {
                                            theme::signal_live_bg()
                                        } else {
                                            theme::bg_pill()
                                        })
                                        .border_1()
                                        .border_color(if auto_grab {
                                            theme::signal_live_border()
                                        } else {
                                            theme::border_subtle()
                                        })
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if auto_grab {
                                            theme::signal_live_text()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_pill_hover()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_auto_grab_in_fullscreen(cx);
                                        }))
                                        .child(if auto_grab { "On" } else { "Off" }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_muted())
                                        .child("Grab Escape Chord"),
                                )
                                .child(
                                    div()
                                        .grid()
                                        .grid_cols(2)
                                        .gap(px(4.))
                                        .children(KeyboardGrabEscapeChord::ALL.into_iter().enumerate().map(
                                            |(idx, chord)| {
                                                let selected = chord == active_chord;
                                                div()
                                                    .id(("disp-esc-chord", idx))
                                                    .px(px(7.))
                                                    .py(px(4.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(if selected {
                                                        theme::bg_selected()
                                                    } else {
                                                        theme::bg_pill()
                                                    })
                                                    .border_1()
                                                    .border_color(if selected {
                                                        theme::border_strong()
                                                    } else {
                                                        theme::border_subtle()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(if selected {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_secondary()
                                                    })
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        if selected {
                                                            s
                                                        } else {
                                                            s.bg(theme::bg_pill_hover())
                                                                .text_color(theme::text_white())
                                                        }
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.set_keyboard_grab_escape_chord(
                                                            chord, cx,
                                                        );
                                                    }))
                                                    .child(chord.label())
                                            },
                                        )),
                                ),
                        )
                }),
                        ),
                ),
        );
    }

    // 4. Help & Updates Dropdown
    if wb.help_popover_open {
        let right_offset = if window.is_fullscreen() { 10. } else { 136. };
        let current_ver = versyxdesk_core::core_version();

        let (update_icon, update_label, update_label_color, badge_pill, is_emerald_pill): (
            AnyElement,
            &'static str,
            gpui::Hsla,
            Option<String>,
            bool,
        ) = match &wb.update_state {
            UpdateUiState::Checking => (
                Icon::new(IconName::LoaderCircle)
                    .size(px(13.5))
                    .text_color(theme::text_muted())
                    .flex_none()
                    .into_any_element(),
                "Checking for updates…",
                theme::text_secondary(),
                None,
                false,
            ),
            UpdateUiState::Available { release } if !wb.is_version_skipped(&release.version) => (
                Icon::new(VersyxIcon::Download)
                    .size(px(13.5))
                    .text_color(theme::signal_live())
                    .flex_none()
                    .into_any_element(),
                "Update available",
                theme::text_white(),
                Some(format!("v{}", release.version)),
                true,
            ),
            UpdateUiState::Downloading { release, .. } => (
                Icon::new(IconName::LoaderCircle)
                    .size(px(13.5))
                    .text_color(theme::text_secondary())
                    .flex_none()
                    .into_any_element(),
                "Downloading update…",
                theme::text_primary(),
                Some(format!("v{}", release.version)),
                false,
            ),
            UpdateUiState::ReadyToInstall { release, .. } => (
                Icon::new(IconName::CircleCheck)
                    .size(px(13.5))
                    .text_color(theme::signal_live())
                    .flex_none()
                    .into_any_element(),
                "Restart to update",
                theme::text_white(),
                Some(format!("v{}", release.version)),
                true,
            ),
            UpdateUiState::Installing { release } => (
                Icon::new(IconName::LoaderCircle)
                    .size(px(13.5))
                    .text_color(theme::text_secondary())
                    .flex_none()
                    .into_any_element(),
                "Installing update…",
                theme::text_primary(),
                Some(format!("v{}", release.version)),
                false,
            ),
            _ => (
                Icon::new(VersyxIcon::RefreshCw)
                    .size(px(13.5))
                    .text_color(theme::text_secondary())
                    .flex_none()
                    .into_any_element(),
                "Check for updates",
                theme::text_primary(),
                None,
                false,
            ),
        };

        let (footer_status, footer_status_color): (String, gpui::Hsla) = match &wb.update_state {
            UpdateUiState::Idle => ("Ready".to_string(), theme::text_dim()),
            UpdateUiState::Checking => ("Checking…".to_string(), theme::text_muted()),
            UpdateUiState::UpToDate { .. } => ("Up to date".to_string(), theme::text_dim()),
            UpdateUiState::Available { release } => {
                if wb.is_version_skipped(&release.version) {
                    (format!("v{} skipped", release.version), theme::text_dim())
                } else {
                    (
                        format!("v{} available", release.version),
                        theme::signal_live_text(),
                    )
                }
            }
            UpdateUiState::Downloading { progress, .. } => {
                let pct_str = match progress.total_bytes {
                    Some(total) if total > 0 => {
                        let pct = ((progress.downloaded_bytes as f64 / total as f64) * 100.0)
                            .clamp(0.0, 100.0);
                        format!("Downloading {pct:.0}%")
                    }
                    _ => "Downloading…".to_string(),
                };
                (pct_str, theme::text_secondary())
            }
            UpdateUiState::ReadyToInstall { release, .. } => (
                format!("v{} ready", release.version),
                theme::signal_live_text(),
            ),
            UpdateUiState::Installing { .. } => ("Restarting…".to_string(), theme::text_secondary()),
            UpdateUiState::Error {
                release: Some(_), ..
            } => ("Update failed".to_string(), theme::rose_300()),
            UpdateUiState::Error { release: None, .. } => {
                ("Check failed".to_string(), theme::rose_300())
            }
        };

        layer = layer.child(
            div()
                .id("popover-help")
                .absolute()
                .top(px(6.))
                .right(px(right_offset))
                .w(px(236.))
                .max_w_full()
                .rounded(px(theme::RADIUS_MD))
                .bg(theme::bg_topbar())
                .border_1()
                .border_color(theme::border_hairline())
                .shadow_lg()
                .p(px(6.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                // Row 1a: About & Diagnostics drawer
                .child(
                    div()
                        .id("help-about-diagnostics")
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_help_drawer(crate::state::HelpDrawerTab::About, window, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(
                                    Icon::new(IconName::Info)
                                        .size(px(13.5))
                                        .text_color(theme::text_secondary())
                                        .flex_none(),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .child("About & Diagnostics"),
                                ),
                        ),
                )
                // Row 1b: Keyboard Shortcuts tab
                .child(
                    div()
                        .id("help-keyboard-shortcuts")
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_help_drawer(
                                crate::state::HelpDrawerTab::Shortcuts,
                                window,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(
                                    Icon::new(VersyxIcon::Keyboard)
                                        .size(px(13.5))
                                        .text_color(theme::text_secondary())
                                        .flex_none(),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .child("Keyboard Shortcuts"),
                                ),
                        ),
                )
                // Row 1c: MCP Quick-Setup tab
                .child(
                    div()
                        .id("help-mcp-setup")
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_help_drawer(
                                crate::state::HelpDrawerTab::McpSetup,
                                window,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(
                                    Icon::new(IconName::SquareTerminal)
                                        .size(px(13.5))
                                        .text_color(theme::text_secondary())
                                        .flex_none(),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .child("MCP Quick-Setup"),
                                ),
                        ),
                )
                // Row 1d: Security Vault & Backup drawer
                .child({
                    let vault_badge = match wb.vault_status.mode {
                        VaultLockMode::DpapiOnly => "DPAPI",
                        VaultLockMode::WindowsHello => "Hello",
                        VaultLockMode::Passphrase => "Pass",
                    };
                    div()
                        .id("help-security-vault")
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_vault_modal(
                                crate::state::VaultModalTab::VaultLock,
                                window,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(
                                    Icon::new(VersyxIcon::ShieldCheck)
                                        .size(px(13.5))
                                        .text_color(theme::text_secondary())
                                        .flex_none(),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .child("Security Vault & Backup"),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_app())
                                .border_1()
                                .border_color(theme::border_hairline())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_muted())
                                .child(vault_badge),
                        )
                })
                // Subtle divider before Update action
                .child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(theme::border_subtle()),
                )
                // Row 2: Clickable update action
                .child(
                    div()
                        .id("help-check-updates")
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_update_modal_from_menu(window, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(update_icon)
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(update_label_color)
                                        .child(update_label),
                                ),
                        )
                        .when_some(badge_pill, |row, ver_pill| {
                            row.child(
                                div()
                                    .flex_none()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if is_emerald_pill {
                                        theme::signal_live_bg()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .border_1()
                                    .border_color(if is_emerald_pill {
                                        theme::signal_live_border()
                                    } else {
                                        theme::border_hairline()
                                    })
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(if is_emerald_pill {
                                        theme::signal_live_text()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .child(ver_pill),
                            )
                        }),
                )
                // Subtle 1px divider separating Help/Updates from workspace toggles
                .child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(theme::border_subtle()),
                )
                // Row 3: Windows Sandbox visibility toggle
                .child({
                    let sandbox_enabled = wb.is_sandbox_enabled();
                    let sandbox_icon = if sandbox_enabled {
                        IconName::EyeOff
                    } else {
                        IconName::Eye
                    };
                    let sandbox_label = if sandbox_enabled {
                        "Hide Windows Sandbox"
                    } else {
                        "Show Windows Sandbox"
                    };
                    div()
                        .id("help-toggle-sandbox")
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_sandbox_visibility(window, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(
                                    Icon::new(sandbox_icon)
                                        .size(px(13.5))
                                        .text_color(theme::text_secondary())
                                        .flex_none(),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .child(sandbox_label),
                                ),
                        )
                })
                // Subtle 1px divider
                .child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(theme::border_subtle()),
                )
                // Compact mono version & status footer
                .child(
                    div()
                        .w_full()
                        .px(px(8.))
                        .py(px(3.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .child(
                            div()
                                .flex_none()
                                .text_color(theme::text_dim())
                                .child(format!("v{current_ver}")),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(footer_status_color)
                                .child(footer_status),
                        ),
                ),
        );
    }

    Some(layer.into_any_element())
}

fn telemetry_protocol_badge(
    protocol: HostProtocol,
    active_transport: Option<ActiveTransportKind>,
) -> &'static str {
    match (protocol, active_transport) {
        (HostProtocol::Native, Some(ActiveTransportKind::Quic)) => "TLS 1.3 · QUIC",
        (HostProtocol::Native, Some(ActiveTransportKind::SshTcp)) => "TLS 1.3 · SSH",
        (HostProtocol::Native, Some(ActiveTransportKind::Tcp)) => "TLS 1.3 · TCP",
        (HostProtocol::Native, None) => "TLS 1.3 · Native",
        (HostProtocol::Rdp, Some(ActiveTransportKind::SshTcp)) => "Direct RDP · SSH",
        (HostProtocol::Rdp, _) => "Direct RDP",
        (HostProtocol::Vnc, Some(ActiveTransportKind::SshTcp)) => "Direct VNC · SSH",
        (HostProtocol::Vnc, _) => "Direct VNC",
        (HostProtocol::Sandbox, _) => "Sandbox",
    }
}

fn infer_active_rdp_layout_preset(
    tracked: Option<RdpMonitorLayoutPreset>,
    host_configured: Option<RdpMonitorLayoutPreset>,
    monitors: &[versyxdesk_core::types::MonitorInfo],
) -> Option<RdpMonitorLayoutPreset> {
    if monitors.len() == 1 {
        // Never highlight Dual1080p/Dual1440p when live topology is 1 monitor (e.g. server ignored
        // MS-RDPEDISP or session reconnected to Single); only honor MatchLocal if explicitly chosen.
        if tracked == Some(RdpMonitorLayoutPreset::MatchLocal)
            || (tracked.is_none() && host_configured == Some(RdpMonitorLayoutPreset::MatchLocal))
        {
            return Some(RdpMonitorLayoutPreset::MatchLocal);
        }
        return Some(RdpMonitorLayoutPreset::Single);
    }
    if monitors.len() == 2 {
        let all_1080 = monitors.iter().all(|m| m.width == 1920 && m.height == 1080);
        let all_1440 = monitors.iter().all(|m| m.width == 2560 && m.height == 1440);
        if let Some(p) = tracked {
            match p {
                RdpMonitorLayoutPreset::Dual1080p if all_1080 => return Some(p),
                RdpMonitorLayoutPreset::Dual1440p if all_1440 => return Some(p),
                RdpMonitorLayoutPreset::MatchLocal => return Some(p),
                _ => {}
            }
        }
        if all_1080 {
            return Some(if host_configured == Some(RdpMonitorLayoutPreset::MatchLocal) {
                RdpMonitorLayoutPreset::MatchLocal
            } else {
                RdpMonitorLayoutPreset::Dual1080p
            });
        }
        if all_1440 {
            return Some(if host_configured == Some(RdpMonitorLayoutPreset::MatchLocal) {
                RdpMonitorLayoutPreset::MatchLocal
            } else {
                RdpMonitorLayoutPreset::Dual1440p
            });
        }
        return Some(RdpMonitorLayoutPreset::MatchLocal);
    }
    if monitors.len() > 2 {
        return Some(RdpMonitorLayoutPreset::MatchLocal);
    }
    Some(
        tracked
            .or(host_configured)
            .unwrap_or(RdpMonitorLayoutPreset::Single),
    )
}

fn format_cwnd_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AudioUiTone, audio_popover_controls_enabled, audio_topbar_button_presentation,
        audio_ui_status, format_cwnd_bytes, infer_active_rdp_layout_preset,
        telemetry_protocol_badge,
    };
    use versyxdesk_core::types::{
        ActiveTransportKind, ControlMode, HostProtocol, McpApprovalMode, MonitorInfo,
        MonitorPreset, RdpMonitorLayoutPreset, SessionInfo,
    };

    fn make_native_session_info() -> SessionInfo {
        SessionInfo {
            id: "sess-1".into(),
            host_id: "host-1".into(),
            host_name: "DemoPC".into(),
            host_version: Some("0.1.7".into()),
            protocol: HostProtocol::Native,
            width: 1920,
            height: 1080,
            connected: true,
            browser_attached: false,
            headless_ready: true,
            control_mode: ControlMode::Human,
            mcp_approval_mode: McpApprovalMode::Auto,
            monitor_preset: MonitorPreset::Primary,
            created_at: String::new(),
            last_activity_at: String::new(),
            clipboard_text: String::new(),
            recorded_action_count: 0,
            timeline_count: 0,
            remote_monitors: Vec::new(),
            active_monitor_index: 0,
            audio_supported: true,
            audio_allowed: true,
            audio_active: true,
            audio_streaming: true,
            audio_status_message: None,
            clipboard_image_supported: false,
            clipboard_image: None,
            telemetry_supported: false,
            telemetry: None,
            ui_automation_supported: false,
            ui_automation_allowed: false,
            window_control_supported: false,
            relative_mouse_supported: false,
            pen_input_supported: false,
            precision_gesture_supported: false,
            remote_update_supported: false,
            remote_update_allowed: false,
            host_install_mode: None,
            cursor_shape_supported: false,
            multi_monitor_supported: false,
            subscribed_monitors: vec![0],
            file_transfer_v2_supported: false,
            max_chunked_file_bytes: 0,
            power_actions_supported: false,
            power_actions_allowed: false,
            host_mac_address: None,
            display_resize_supported: false,
            display_resize_allowed: false,
            headless_display: None,
            display_mode_modified: false,
            privacy_curtain_supported: false,
            privacy_curtain_allowed: false,
            privacy_curtain_active: false,
            privacy_curtain_local_input_locked: false,
            approval_pending: None,
            video_codec_supported: false,
            video_codec: None,
            video_decoder_diag: None,
            token_label: None,
            token_role: None,
            token_expires_at: None,
            input_allowed: true,
            clipboard_allowed: true,
            files_allowed: true,
            ssh_jump_via: None,
            video_recording: None,
            annotations_supported: false,
            annotations_allowed: false,
            annotations_active: false,
            annotations_captured_in_video: false,
            support_chat_supported: false,
            support_chat_allowed: false,
            support_chat_count: 0,
            support_chat_last_id: 0,
            remote_shell_supported: false,
            remote_shell_allowed: false,
            file_browser_supported: false,
            file_browser_allowed: false,
            active_transport: None,
            rdp_drive_enabled: false,
            rdp_drive_read_only: false,
            rdp_shared_dir: None,
            remote_update: None,
            reconnect: None,
        }
    }

    #[test]
    fn audio_ui_status_maps_all_connection_permission_and_mute_states() {
        let mut info = make_native_session_info();

        // Active streaming
        let live = audio_ui_status(Some(&info), false, 80);
        assert_eq!(live.tone, AudioUiTone::Live);
        assert!(live.is_audible);
        assert!(!live.legacy_host);

        // Volume 0% while unmuted (mid-drag vs. committed/paused)
        let zero_live = audio_ui_status(Some(&info), false, 0);
        assert_eq!(zero_live.badge, "Volume 0%");
        assert_eq!(zero_live.tone, AudioUiTone::Muted);
        assert!(!zero_live.is_audible);
        assert!(zero_live.detail.is_none());

        let mut zero_paused_info = make_native_session_info();
        zero_paused_info.audio_streaming = false;
        let zero_paused = audio_ui_status(Some(&zero_paused_info), false, 0);
        assert_eq!(zero_paused.badge, "Volume 0%");
        assert_eq!(zero_paused.tone, AudioUiTone::Muted);
        assert!(!zero_paused.is_audible);
        assert!(zero_paused.detail.as_deref().is_some_and(|d| d.contains("0%")));

        // Muted locally
        let muted = audio_ui_status(Some(&info), true, 80);
        assert_eq!(muted.tone, AudioUiTone::Muted);
        assert!(!muted.is_audible);

        // Blocked on host
        info.audio_allowed = false;
        info.audio_active = false;
        let blocked = audio_ui_status(Some(&info), false, 80);
        assert_eq!(blocked.tone, AudioUiTone::Warn);
        assert!(!blocked.is_audible);
        assert!(!blocked.legacy_host);

        // Legacy < v0.1.7 host
        info.audio_supported = false;
        let legacy = audio_ui_status(Some(&info), false, 80);
        assert_eq!(legacy.tone, AudioUiTone::Warn);
        assert!(legacy.legacy_host);
        assert!(!legacy.is_audible);

        // Headless host with no output device
        let mut no_dev = make_native_session_info();
        no_dev.audio_active = false;
        no_dev.audio_status_message = Some("No active audio output device on host".into());
        let unavail = audio_ui_status(Some(&no_dev), false, 80);
        assert_eq!(unavail.tone, AudioUiTone::Warn);
        assert_eq!(
            unavail.detail.as_deref(),
            Some("No active audio output device on host")
        );

        // Idle (no active session)
        let idle = audio_ui_status(None, false, 80);
        assert_eq!(idle.badge, "Idle");
        assert_eq!(idle.tone, AudioUiTone::Muted);
        assert!(!idle.is_audible);

        // Per-host audio disabled (`!audio_streaming` while global `muted == false`)
        let mut host_off = make_native_session_info();
        host_off.audio_streaming = false;
        let paused = audio_ui_status(Some(&host_off), false, 80);
        assert_eq!(paused.badge, "Muted");
        assert_eq!(paused.tone, AudioUiTone::Muted);
        assert!(!paused.is_audible);

        // Capture starting (`!audio_active` with no error message) must NOT claim Live 48 kHz Opus
        let mut starting = make_native_session_info();
        starting.audio_active = false;
        let start_ui = audio_ui_status(Some(&starting), false, 80);
        assert_eq!(start_ui.badge, "Starting…");
        assert_eq!(start_ui.tone, AudioUiTone::Muted);
        assert!(!start_ui.is_audible);

        // Direct RDP audio states: Live ("RDP Audio"), Standby, Muted, Disabled, Unavailable
        let mut rdp_info = make_native_session_info();
        rdp_info.protocol = HostProtocol::Rdp;
        let rdp_live = audio_ui_status(Some(&rdp_info), false, 80);
        assert_eq!(rdp_live.badge, "RDP Audio");
        assert_eq!(rdp_live.tone, AudioUiTone::Live);
        assert!(rdp_live.is_audible);
        assert!(audio_popover_controls_enabled(Some(&rdp_info), &rdp_live));

        let mut rdp_standby = rdp_info.clone();
        rdp_standby.audio_active = false;
        let standby_ui = audio_ui_status(Some(&rdp_standby), false, 80);
        assert_eq!(standby_ui.badge, "Standby");
        assert_eq!(standby_ui.tone, AudioUiTone::Muted);
        assert!(!standby_ui.is_audible);
        let (standby_speaker, standby_tip) = audio_topbar_button_presentation(&standby_ui, 80);
        assert!(standby_speaker, "unmuted Standby should show speaker icon, not muted X");
        assert!(standby_tip.contains("Standby") && standby_tip.contains("mute"));
        assert!(audio_popover_controls_enabled(Some(&rdp_standby), &standby_ui));

        let rdp_muted = audio_ui_status(Some(&rdp_info), true, 80);
        assert_eq!(rdp_muted.badge, "Muted");
        assert!(!rdp_muted.is_audible);
        let (muted_speaker, muted_tip) = audio_topbar_button_presentation(&rdp_muted, 80);
        assert!(!muted_speaker);
        assert!(muted_tip.contains("Unmute"));

        let mut rdp_disabled = rdp_info.clone();
        rdp_disabled.audio_allowed = false;
        rdp_disabled.audio_active = false;
        let dis_ui = audio_ui_status(Some(&rdp_disabled), false, 80);
        assert_eq!(dis_ui.badge, "Disabled");
        assert_eq!(dis_ui.tone, AudioUiTone::Warn);
        assert!(!dis_ui.legacy_host);
        assert!(!dis_ui.is_audible);
        assert!(!audio_popover_controls_enabled(Some(&rdp_disabled), &dis_ui));

        let mut rdp_unavail = rdp_info.clone();
        rdp_unavail.audio_supported = false;
        let unavail_rdp = audio_ui_status(Some(&rdp_unavail), false, 80);
        assert_eq!(unavail_rdp.badge, "Unavailable");
        assert_eq!(unavail_rdp.tone, AudioUiTone::Warn);
        assert!(!unavail_rdp.legacy_host);
        assert!(!unavail_rdp.is_audible);
        assert!(!audio_popover_controls_enabled(Some(&rdp_unavail), &unavail_rdp));

        // Connecting (controls remain available for pre-connect mute/volume adjustment)
        let mut connecting = make_native_session_info();
        connecting.connected = false;
        connecting.audio_supported = false;
        connecting.audio_allowed = false;
        let conn = audio_ui_status(Some(&connecting), false, 80);
        assert_eq!(conn.tone, AudioUiTone::Muted);
        assert!(!conn.is_audible);
        assert!(audio_popover_controls_enabled(Some(&connecting), &conn));
        assert!(audio_topbar_button_presentation(&conn, 80).0);
    }

    #[test]
    fn telemetry_formatting_tones_and_responsive_strip_breakpoints() {
        use super::{
            RttTone, TelemetryStripDensity, format_bandwidth, format_clipboard_bytes, format_fps,
            format_ram_gb, format_telemetry_strip, rtt_tone,
        };
        use versyxdesk_core::types::{ReconnectStatus, SessionTelemetry};

        assert_eq!(format_bandwidth(0), "0 B/s");
        assert_eq!(format_bandwidth(512), "512 B/s");
        assert_eq!(format_bandwidth(420 * 1024), "420 KB/s");
        assert_eq!(format_bandwidth(1_572_864), "1.5 MB/s");

        assert_eq!(format_fps(0.0), "0fps");
        assert_eq!(format_fps(f32::NAN), "0fps");
        assert_eq!(format_fps(6.4), "6.4fps");
        assert_eq!(format_fps(59.8), "60fps");

        assert_eq!(format_ram_gb(8192, 16384), "8.0 / 16.0 GB");
        assert_eq!(format_clipboard_bytes(512), "512 B PNG");
        assert_eq!(format_clipboard_bytes(312 * 1024), "312 KB PNG");
        assert_eq!(format_clipboard_bytes(2 * 1024 * 1024), "2.0 MB PNG");

        assert_eq!(rtt_tone(None), RttTone::Muted);
        assert_eq!(rtt_tone(Some(12)), RttTone::Good);
        assert_eq!(rtt_tone(Some(75)), RttTone::Warn);
        assert_eq!(rtt_tone(Some(180)), RttTone::High);

        let mut info = make_native_session_info();
        info.telemetry = Some(SessionTelemetry {
            rtt_ms: Some(12),
            fps: 60.0,
            rx_bytes_per_sec: 1_572_864,
            audio_bytes_per_sec: 12_288,
            host_cpu_percent: Some(24.5),
            host_ram_used_mb: Some(8192),
            host_ram_total_mb: Some(16384),
            host_ram_percent: Some(50.0),
            quic_lost_packets: None,
            quic_cwnd_bytes: None,
        });
        assert_eq!(
            format_telemetry_strip(&info, TelemetryStripDensity::Full).as_deref(),
            Some("12ms · 60fps · 1.5 MB/s")
        );
        assert_eq!(
            format_telemetry_strip(&info, TelemetryStripDensity::Compact).as_deref(),
            Some("12ms · 60fps")
        );
        assert_eq!(
            format_telemetry_strip(&info, TelemetryStripDensity::Minimal).as_deref(),
            Some("12ms")
        );

        // Reconnecting state displays compact Retry pill (and ultra-compact N/M at 1080px Minimal)
        info.connected = false;
        info.reconnect = Some(ReconnectStatus {
            attempt: 3,
            max_attempts: 22,
            next_retry_at_ms: 0,
            last_error: None,
        });
        assert_eq!(
            format_telemetry_strip(&info, TelemetryStripDensity::Full).as_deref(),
            Some("Retry 3/22")
        );
        assert_eq!(
            format_telemetry_strip(&info, TelemetryStripDensity::Compact).as_deref(),
            Some("Retry 3/22")
        );
        assert_eq!(
            format_telemetry_strip(&info, TelemetryStripDensity::Minimal).as_deref(),
            Some("3/22")
        );

        // VNC / RDP show FPS cleanly; Sandbox omits strip
        let mut rdp = make_native_session_info();
        rdp.protocol = HostProtocol::Rdp;
        rdp.telemetry = Some(SessionTelemetry {
            fps: 29.8,
            ..Default::default()
        });
        assert_eq!(
            format_telemetry_strip(&rdp, TelemetryStripDensity::Full).as_deref(),
            Some("30fps")
        );

        let mut sb = make_native_session_info();
        sb.protocol = HostProtocol::Sandbox;
        assert_eq!(format_telemetry_strip(&sb, TelemetryStripDensity::Full), None);

        assert_eq!(
            telemetry_protocol_badge(HostProtocol::Native, Some(ActiveTransportKind::Quic)),
            "TLS 1.3 · QUIC"
        );
        assert_eq!(
            telemetry_protocol_badge(HostProtocol::Native, Some(ActiveTransportKind::Tcp)),
            "TLS 1.3 · TCP"
        );
        assert_eq!(
            telemetry_protocol_badge(HostProtocol::Native, Some(ActiveTransportKind::SshTcp)),
            "TLS 1.3 · SSH"
        );
        assert_eq!(
            telemetry_protocol_badge(HostProtocol::Rdp, Some(ActiveTransportKind::SshTcp)),
            "Direct RDP · SSH"
        );
        assert_eq!(
            telemetry_protocol_badge(HostProtocol::Rdp, Some(ActiveTransportKind::Tcp)),
            "Direct RDP"
        );
        assert_eq!(
            telemetry_protocol_badge(HostProtocol::Vnc, Some(ActiveTransportKind::SshTcp)),
            "Direct VNC · SSH"
        );
        assert_eq!(
            telemetry_protocol_badge(HostProtocol::Vnc, None),
            "Direct VNC"
        );

        let mk_mon = |idx: u32, w: u32, h: u32| MonitorInfo {
            index: idx,
            name: format!("Display {}", idx + 1),
            x: (idx * w) as i32,
            y: 0,
            width: w,
            height: h,
            primary: idx == 0,
            hdr: false,
        };
        assert_eq!(
            infer_active_rdp_layout_preset(None, None, &[mk_mon(0, 1920, 1080)]),
            Some(RdpMonitorLayoutPreset::Single)
        );
        assert_eq!(
            infer_active_rdp_layout_preset(
                None,
                None,
                &[mk_mon(0, 1920, 1080), mk_mon(1, 1920, 1080)]
            ),
            Some(RdpMonitorLayoutPreset::Dual1080p)
        );
        assert_eq!(
            infer_active_rdp_layout_preset(
                None,
                None,
                &[mk_mon(0, 2560, 1440), mk_mon(1, 2560, 1440)]
            ),
            Some(RdpMonitorLayoutPreset::Dual1440p)
        );
        // Stale multi-monitor tracked preset must NOT contradict live single-monitor topology
        // (e.g. if server ignored MS-RDPEDISP or session reconnected to Single).
        assert_eq!(
            infer_active_rdp_layout_preset(
                Some(RdpMonitorLayoutPreset::Dual1440p),
                Some(RdpMonitorLayoutPreset::Single),
                &[mk_mon(0, 1920, 1080)]
            ),
            Some(RdpMonitorLayoutPreset::Single)
        );
        // Stale Single tracked preset must NOT contradict live dual-1080p topology.
        assert_eq!(
            infer_active_rdp_layout_preset(
                Some(RdpMonitorLayoutPreset::Single),
                Some(RdpMonitorLayoutPreset::Single),
                &[mk_mon(0, 1920, 1080), mk_mon(1, 1920, 1080)]
            ),
            Some(RdpMonitorLayoutPreset::Dual1080p)
        );
        // Tracked preset is honored when topology matches or before monitor list arrives.
        assert_eq!(
            infer_active_rdp_layout_preset(
                Some(RdpMonitorLayoutPreset::Dual1440p),
                Some(RdpMonitorLayoutPreset::Single),
                &[mk_mon(0, 2560, 1440), mk_mon(1, 2560, 1440)]
            ),
            Some(RdpMonitorLayoutPreset::Dual1440p)
        );
        assert_eq!(
            infer_active_rdp_layout_preset(
                Some(RdpMonitorLayoutPreset::MatchLocal),
                Some(RdpMonitorLayoutPreset::Single),
                &[mk_mon(0, 1920, 1080), mk_mon(1, 1920, 1080)]
            ),
            Some(RdpMonitorLayoutPreset::MatchLocal)
        );
        assert_eq!(
            infer_active_rdp_layout_preset(
                Some(RdpMonitorLayoutPreset::Dual1440p),
                Some(RdpMonitorLayoutPreset::Single),
                &[]
            ),
            Some(RdpMonitorLayoutPreset::Dual1440p)
        );

        assert_eq!(format_cwnd_bytes(512), "512 B");
        assert_eq!(format_cwnd_bytes(131_072), "128 KB");
        assert_eq!(format_cwnd_bytes(2 * 1024 * 1024), "2.0 MB");
    }
}
