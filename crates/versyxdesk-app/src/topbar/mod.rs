//! VersyxDesk v1.0 two-row 76 logical px window chrome:
//! - Row 1 (`36 px`): Title Bar (`titlebar.rs`)
//! - Row 2 (`40 px`): Session Tabs & Panel Bar (`session_row.rs`)
//! - Measured GPUI Layout Resolver with `12 px` hysteresis (`layout.rs`)
//! - Shared Command Registry with Command Palette parity (`commands.rs`)
//! - Anchored, edge-clamped popovers & menus (`popovers.rs`)

pub mod commands;
pub mod layout;
pub mod popovers;
pub mod session_row;
pub mod titlebar;

pub use layout::{
    ChromeLayoutInput, ChromeLayoutResolver, ChromeMeasureCache, PanelItemKind,
    RecordingDisplayStyle, ResolvedChromeLayout, SESSION_ROW_HEIGHT, TITLEBAR_HEIGHT,
    TOTAL_CHROME_HEIGHT, TabLayoutInput, TakeoverDisplayStyle, WINDOW_CAPTION_WIDTH,
    WindowTextMeasurer,
};
pub use popovers::render_topbar_popovers;
pub use session_row::render_session_row;
pub use titlebar::render_titlebar;

use crate::state::{RecordingUiPhase, TakeoverUiState, VersyxDeskWorkbench};
use crate::theme::ScaleMode;
use std::borrow::Cow;
use versyxdesk_core::i18n::{self, MsgKey, ResolvedLanguage};
use versyxdesk_core::types::{
    ActiveTransportKind, ControlMode, HostProtocol, RdpMonitorLayoutPreset, SessionInfo, TokenRole,
    VaultLockMode,
};

/// Legacy constant aliases kept for any sibling layout offsets.
#[allow(dead_code)]
pub const TOPBAR_HEIGHT: f32 = TITLEBAR_HEIGHT;
#[allow(dead_code)]
pub const TABBAR_HEIGHT: f32 = SESSION_ROW_HEIGHT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioUiTone {
    Live,
    Warn,
    Muted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioUiState {
    Idle,
    Connecting,
    NotApplicable,
    Unavailable,
    LegacyHost,
    Disabled,
    BlockedOnHost,
    VolumeZero,
    Muted,
    Standby,
    Starting,
    Live,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioUiSummary {
    pub state: AudioUiState,
    pub badge: String,
    pub tone: AudioUiTone,
    pub is_audible: bool,
    pub legacy_host: bool,
    pub detail: Option<String>,
}

/// Computes the presentation state for the Audio control & popover from live session telemetry.
pub fn audio_ui_status(
    info: Option<&SessionInfo>,
    muted: bool,
    volume_percent: u8,
    lang: ResolvedLanguage,
) -> AudioUiSummary {
    let Some(info) = info else {
        return AudioUiSummary {
            state: AudioUiState::Idle,
            badge: i18n::t(lang, MsgKey::CommonIdle).into_owned(),
            tone: AudioUiTone::Muted,
            is_audible: false,
            legacy_host: false,
            detail: None,
        };
    };
    if !info.connected {
        return AudioUiSummary {
            state: AudioUiState::Connecting,
            badge: i18n::t(lang, MsgKey::CommonConnecting).into_owned(),
            tone: AudioUiTone::Muted,
            is_audible: false,
            legacy_host: false,
            detail: None,
        };
    }
    if matches!(info.protocol, HostProtocol::Sandbox | HostProtocol::Vnc) {
        return AudioUiSummary {
            state: AudioUiState::NotApplicable,
            badge: i18n::t(lang, MsgKey::CommonNotApplicable).into_owned(),
            tone: AudioUiTone::Muted,
            is_audible: false,
            legacy_host: false,
            detail: Some(i18n::t(lang, MsgKey::ChromeAudioDetailSupported).into_owned()),
        };
    }
    let is_rdp = info.protocol == HostProtocol::Rdp;
    if !info.audio_supported {
        if is_rdp {
            return AudioUiSummary {
                state: AudioUiState::Unavailable,
                badge: i18n::t(lang, MsgKey::CommonUnavailable).into_owned(),
                tone: AudioUiTone::Warn,
                is_audible: false,
                legacy_host: false,
                detail: Some(
                    info.audio_status_message
                        .clone()
                        .unwrap_or_else(|| {
                            i18n::t(lang, MsgKey::ChromeAudioDetailRdpNoRedir).into_owned()
                        }),
                ),
            };
        }
        return AudioUiSummary {
            state: AudioUiState::LegacyHost,
            badge: i18n::t(lang, MsgKey::ChromeAudioBadgeHostLegacy).into_owned(),
            tone: AudioUiTone::Warn,
            is_audible: false,
            legacy_host: true,
            detail: Some(i18n::t(lang, MsgKey::ChromeAudioDetailUpdateHost).into_owned()),
        };
    }
    if !info.audio_allowed {
        return AudioUiSummary {
            state: if is_rdp {
                AudioUiState::Disabled
            } else {
                AudioUiState::BlockedOnHost
            },
            badge: i18n::t(
                lang,
                if is_rdp {
                    MsgKey::CommonDisabled
                } else {
                    MsgKey::ChromeAudioBadgeBlocked
                },
            )
            .into_owned(),
            tone: AudioUiTone::Warn,
            is_audible: false,
            legacy_host: false,
            detail: Some(info.audio_status_message.clone().unwrap_or_else(|| {
                i18n::t(
                    lang,
                    if is_rdp {
                        MsgKey::ChromeAudioDetailRdpEnable
                    } else {
                        MsgKey::ChromeAudioDetailHostEnable
                    },
                )
                .into_owned()
            })),
        };
    }
    if !muted && volume_percent == 0 {
        return AudioUiSummary {
            state: AudioUiState::VolumeZero,
            badge: i18n::t(lang, MsgKey::ChromeAudioBadgeVolumeZero).into_owned(),
            tone: AudioUiTone::Muted,
            is_audible: false,
            legacy_host: false,
            detail: (!info.audio_streaming).then(|| {
                i18n::t(
                    lang,
                    if is_rdp {
                        MsgKey::ChromeAudioDetailRdpZero
                    } else {
                        MsgKey::ChromeAudioDetailNativeZero
                    },
                )
                .into_owned()
            }),
        };
    }
    if muted || !info.audio_streaming {
        return AudioUiSummary {
            state: AudioUiState::Muted,
            badge: i18n::t(lang, MsgKey::CommonMuted).into_owned(),
            tone: AudioUiTone::Muted,
            is_audible: false,
            legacy_host: false,
            detail: Some(
                i18n::t(
                    lang,
                    if is_rdp {
                        MsgKey::ChromeAudioDetailRdpMuted
                    } else {
                        MsgKey::ChromeAudioDetailNativeMuted
                    },
                )
                .into_owned(),
            ),
        };
    }
    if !info.audio_active {
        if let Some(ref msg) = info.audio_status_message {
            return AudioUiSummary {
                state: AudioUiState::Unavailable,
                badge: i18n::t(lang, MsgKey::CommonUnavailable).into_owned(),
                tone: AudioUiTone::Warn,
                is_audible: false,
                legacy_host: false,
                detail: Some(msg.clone()),
            };
        }
        return AudioUiSummary {
            state: if is_rdp {
                AudioUiState::Standby
            } else {
                AudioUiState::Starting
            },
            badge: i18n::t(
                lang,
                if is_rdp {
                    MsgKey::CommonStandby
                } else {
                    MsgKey::CommonStarting
                },
            )
            .into_owned(),
            tone: AudioUiTone::Muted,
            is_audible: false,
            legacy_host: false,
            detail: Some(
                i18n::t(
                    lang,
                    if is_rdp {
                        MsgKey::ChromeAudioDetailRdpStandby
                    } else {
                        MsgKey::ChromeAudioDetailNativeStarting
                    },
                )
                .into_owned(),
            ),
        };
    }
    AudioUiSummary {
        state: AudioUiState::Live,
        badge: i18n::t(
            lang,
            if is_rdp {
                MsgKey::ChromeAudioBadgeRdp
            } else {
                MsgKey::ChromeAudioBadgeOpus
            },
        )
        .into_owned(),
        tone: AudioUiTone::Live,
        is_audible: true,
        legacy_host: false,
        detail: None,
    }
}

/// Returns whether the audio popover should show interactive mute/volume controls.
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

/// Computes the audio button icon state (`true` = speaker on, `false` = muted) and tooltip text.
pub fn audio_topbar_button_presentation(
    audio_ui: &AudioUiSummary,
    volume_percent: u8,
    lang: ResolvedLanguage,
) -> (bool, String) {
    let show_speaker_icon = audio_ui.is_audible
        || matches!(
            audio_ui.state,
            AudioUiState::Connecting | AudioUiState::Starting | AudioUiState::Standby
        );
    let tip_text = if audio_ui.legacy_host {
        i18n::t(lang, MsgKey::ChromeAudioTipLegacy).into_owned()
    } else if audio_ui.tone == AudioUiTone::Warn {
        i18n::t_fmt(
            lang,
            MsgKey::ChromeAudioTipWarn,
            &[("status", audio_ui.badge.as_str())],
        )
    } else if audio_ui.is_audible {
        let vol = volume_percent.to_string();
        i18n::t_fmt(lang, MsgKey::ChromeAudioTipMute, &[("volume", vol.as_str())])
    } else if audio_ui.state == AudioUiState::Standby {
        i18n::t(lang, MsgKey::ChromeAudioTipStandby).into_owned()
    } else if matches!(
        audio_ui.state,
        AudioUiState::Connecting | AudioUiState::Starting
    ) {
        i18n::t_fmt(
            lang,
            MsgKey::ChromeAudioTipStatus,
            &[("status", audio_ui.badge.as_str())],
        )
    } else {
        i18n::t_fmt(
            lang,
            MsgKey::ChromeAudioTipUnmute,
            &[("status", audio_ui.badge.as_str())],
        )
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DegradedReason {
    HighLatency,
    PacketLoss,
    VideoDegraded,
}

impl DegradedReason {
    pub fn localized_label(self, lang: ResolvedLanguage) -> Cow<'static, str> {
        let key = match self {
            Self::HighLatency => MsgKey::ChromeHealthHighLatency,
            Self::PacketLoss => MsgKey::ChromeHealthPacketLoss,
            Self::VideoDegraded => MsgKey::ChromeHealthVideoDegraded,
        };
        i18n::t(lang, key)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionHealthState {
    Connected,
    Degraded { reason: DegradedReason },
    Reconnecting { attempt: u32, max_attempts: u32 },
    Connecting,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionHealthSummary {
    pub state: ConnectionHealthState,
    pub status_badge: String,
    pub full_label: String,
    pub compact_label: String,
    pub is_alert: bool,
}

/// Evaluates transport connection health from live session telemetry using existing Native RTT
/// thresholds (`>= 120 ms` -> High latency) and recent QUIC packet-loss delta (`>= 5` packets in
/// the rolling window), without inventing synthetic RTT cutoffs for RDP/VNC.
pub fn evaluate_connection_health(
    info: &SessionInfo,
    is_connecting: bool,
    quic_loss_delta: u64,
    lang: ResolvedLanguage,
) -> ConnectionHealthSummary {
    if !info.connected {
        if let Some(ref rec) = info.reconnect {
            let att = rec.attempt.to_string();
            let max = rec.max_attempts.to_string();
            let badge = i18n::t(lang, MsgKey::CommonReconnecting).into_owned();
            return ConnectionHealthSummary {
                state: ConnectionHealthState::Reconnecting {
                    attempt: rec.attempt,
                    max_attempts: rec.max_attempts,
                },
                status_badge: badge.clone(),
                full_label: i18n::t_fmt(
                    lang,
                    MsgKey::ChromeHealthReconnectingProgress,
                    &[("attempt", att.as_str()), ("max", max.as_str())],
                ),
                compact_label: badge,
                is_alert: true,
            };
        }
        if is_connecting {
            let lbl = i18n::t(lang, MsgKey::CommonConnecting).into_owned();
            return ConnectionHealthSummary {
                state: ConnectionHealthState::Connecting,
                status_badge: lbl.clone(),
                full_label: lbl.clone(),
                compact_label: lbl,
                is_alert: true,
            };
        }
        let off = i18n::t(lang, MsgKey::CommonOffline).into_owned();
        return ConnectionHealthSummary {
            state: ConnectionHealthState::Offline,
            status_badge: off.clone(),
            full_label: off.clone(),
            compact_label: off,
            is_alert: true,
        };
    }

    // Connected: check Native transport degradation signals.
    if info.protocol == HostProtocol::Native {
        if let Some(tel) = info.telemetry {
            if tel.rtt_ms.is_some_and(|ms| ms >= 120) {
                let lbl = DegradedReason::HighLatency.localized_label(lang).into_owned();
                return ConnectionHealthSummary {
                    state: ConnectionHealthState::Degraded {
                        reason: DegradedReason::HighLatency,
                    },
                    status_badge: i18n::t(lang, MsgKey::CommonDegraded).into_owned(),
                    full_label: lbl.clone(),
                    compact_label: lbl,
                    is_alert: true,
                };
            }
            if quic_loss_delta >= 5 {
                let lbl = DegradedReason::PacketLoss.localized_label(lang).into_owned();
                return ConnectionHealthSummary {
                    state: ConnectionHealthState::Degraded {
                        reason: DegradedReason::PacketLoss,
                    },
                    status_badge: i18n::t(lang, MsgKey::CommonDegraded).into_owned(),
                    full_label: lbl.clone(),
                    compact_label: lbl,
                    is_alert: true,
                };
            }
        }
        if info
            .video_decoder_diag
            .as_deref()
            .is_some_and(|d| d.to_ascii_lowercase().contains("error") || d.to_ascii_lowercase().contains("fallback"))
        {
            let deg = i18n::t(lang, MsgKey::CommonDegraded).into_owned();
            return ConnectionHealthSummary {
                state: ConnectionHealthState::Degraded {
                    reason: DegradedReason::VideoDegraded,
                },
                status_badge: deg.clone(),
                full_label: DegradedReason::VideoDegraded.localized_label(lang).into_owned(),
                compact_label: deg,
                is_alert: true,
            };
        }
    }

    let transport_short: Cow<'static, str> = match (info.protocol, info.active_transport, info.ssh_jump_via.is_some()) {
        (HostProtocol::Sandbox, _, _) => i18n::t(lang, MsgKey::CommonProtoSandbox),
        (HostProtocol::Rdp, _, true) => Cow::Borrowed("RDP · SSH"),
        (HostProtocol::Rdp, _, false) => Cow::Borrowed("RDP"),
        (HostProtocol::Vnc, _, true) => Cow::Borrowed("VNC · SSH"),
        (HostProtocol::Vnc, _, false) => Cow::Borrowed("VNC"),
        (HostProtocol::Native, _, true) | (HostProtocol::Native, Some(ActiveTransportKind::SshTcp), _) => Cow::Borrowed("SSH"),
        (HostProtocol::Native, Some(ActiveTransportKind::Quic), false) => Cow::Borrowed("QUIC"),
        (HostProtocol::Native, Some(ActiveTransportKind::Tcp), false) => Cow::Borrowed("TCP"),
        (HostProtocol::Native, None, false) => i18n::t(lang, MsgKey::CommonProtoNative),
    };

    let (full_label, compact_label) = match info.protocol {
        HostProtocol::Native => {
            if let Some(ms) = info.telemetry.and_then(|t| t.rtt_ms) {
                (format!("{transport_short} {ms} ms"), format!("{ms} ms"))
            } else {
                (transport_short.into_owned(), "— ms".to_string())
            }
        }
        HostProtocol::Rdp | HostProtocol::Vnc => {
            if let Some(fps) = info.telemetry.map(|t| t.fps).filter(|f| *f > 0.0) {
                (
                    format!("{transport_short} {}", format_fps_for_locale(fps, lang.locale)),
                    transport_short.into_owned(),
                )
            } else {
                let s = transport_short.into_owned();
                (s.clone(), s)
            }
        }
        HostProtocol::Sandbox => {
            let s = transport_short.into_owned();
            (s.clone(), s)
        }
    };

    ConnectionHealthSummary {
        state: ConnectionHealthState::Connected,
        status_badge: i18n::t(lang, MsgKey::CommonConnected).into_owned(),
        full_label,
        compact_label,
        is_alert: false,
    }
}

/// Formats stream throughput cleanly (`B/s`, `KB/s`, `MB/s`).
#[allow(dead_code)]
pub fn format_bandwidth(bytes_per_sec: u64) -> String {
    format_bandwidth_for_locale(bytes_per_sec, i18n::Locale::En)
}

/// Locale-aware throughput formatter (`B/s`, `KB/s`, `MB/s`).
pub fn format_bandwidth_for_locale(bytes_per_sec: u64, locale: i18n::Locale) -> String {
    if bytes_per_sec < 1024 {
        format!("{bytes_per_sec} B/s")
    } else if bytes_per_sec < 1024 * 1024 {
        format!("{} KB/s", (bytes_per_sec + 512) / 1024)
    } else {
        format!(
            "{} MB/s",
            i18n::format_decimal(locale, bytes_per_sec as f64 / (1024.0 * 1024.0), 1)
        )
    }
}

/// Formats live FPS cleanly (`0 fps`, `8.5 fps`, `60 fps`).
#[allow(dead_code)]
pub fn format_fps(fps: f32) -> String {
    format_fps_for_locale(fps, i18n::Locale::En)
}

/// Locale-aware FPS formatter (`0 fps`, `8,5 fps`, `60 fps`).
pub fn format_fps_for_locale(fps: f32, locale: i18n::Locale) -> String {
    if !fps.is_finite() || fps <= 0.0 {
        "0 fps".to_string()
    } else if fps >= 10.0 {
        format!("{} fps", fps.round() as u32)
    } else {
        format!("{} fps", i18n::format_decimal(locale, f64::from(fps), 1))
    }
}

/// Formats recording duration as tabular `HH:MM:SS` (e.g. `00:12:38`) per Spec v1.0 §07.
pub fn format_recording_hms(duration_ms: u64) -> String {
    let total_secs = duration_ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    format!("{hours:02}:{mins:02}:{secs:02}")
}

/// Formats host physical RAM (`used_mb`, `total_mb`) in gigabytes (`8.0 / 16.0 GB`).
#[allow(dead_code)]
pub fn format_ram_gb(used_mb: u64, total_mb: u64) -> String {
    format_ram_gb_for_locale(used_mb, total_mb, i18n::Locale::En)
}

/// Locale-aware host physical RAM formatter (`8,0 / 16,0 GB`).
pub fn format_ram_gb_for_locale(used_mb: u64, total_mb: u64, locale: i18n::Locale) -> String {
    format!(
        "{} / {} GB",
        i18n::format_decimal(locale, used_mb as f64 / 1024.0, 1),
        i18n::format_decimal(locale, total_mb as f64 / 1024.0, 1)
    )
}

/// Formats clipboard PNG byte length (`312 KB PNG`, `1.8 MB PNG`).
#[allow(dead_code)]
pub fn format_clipboard_bytes(bytes_len: usize) -> String {
    format_clipboard_bytes_for_locale(bytes_len, i18n::Locale::En)
}

/// Locale-aware clipboard PNG byte length formatter (`312 KB PNG`, `1,8 MB PNG`).
pub fn format_clipboard_bytes_for_locale(bytes_len: usize, locale: i18n::Locale) -> String {
    if bytes_len < 1024 {
        format!("{bytes_len} B PNG")
    } else if bytes_len < 1024 * 1024 {
        format!("{} KB PNG", (bytes_len + 512) / 1024)
    } else {
        format!(
            "{} MB PNG",
            i18n::format_decimal(locale, bytes_len as f64 / (1024.0 * 1024.0), 1)
        )
    }
}

pub fn control_mode_label(mode: ControlMode, lang: ResolvedLanguage) -> Cow<'static, str> {
    let key = match mode {
        ControlMode::Human => MsgKey::ChromeModeHuman,
        ControlMode::Copilot => MsgKey::ChromeModeCopilot,
        ControlMode::Autonomous => MsgKey::ChromeModeAuto,
        ControlMode::Watch => MsgKey::ChromeModeWatch,
    };
    i18n::t(lang, key)
}

pub fn scale_mode_label(mode: ScaleMode, lang: ResolvedLanguage) -> Cow<'static, str> {
    let key = match mode {
        ScaleMode::Fit => MsgKey::ChromeScaleFit,
        ScaleMode::Fill => MsgKey::ChromeScaleFill,
        ScaleMode::Native => MsgKey::ChromeScaleNative,
    };
    i18n::t(lang, key)
}

pub fn localized_token_role(role: TokenRole, lang: ResolvedLanguage) -> Cow<'static, str> {
    let key = match role {
        TokenRole::Owner => MsgKey::CommonTokenRoleOwner,
        TokenRole::SupportGuest => MsgKey::CommonTokenRoleSupportGuest,
        TokenRole::AiAgent => MsgKey::CommonTokenRoleAiAgent,
        TokenRole::ViewOnly => MsgKey::CommonTokenRoleViewOnly,
        TokenRole::Custom => MsgKey::CommonTokenRoleCustom,
    };
    i18n::t(lang, key)
}

pub fn telemetry_protocol_badge(
    protocol: HostProtocol,
    active_transport: Option<ActiveTransportKind>,
    lang: ResolvedLanguage,
) -> Cow<'static, str> {
    let key = match (protocol, active_transport) {
        (HostProtocol::Native, Some(ActiveTransportKind::Quic)) => MsgKey::ChromeProtoBadgeNativeQuic,
        (HostProtocol::Native, Some(ActiveTransportKind::SshTcp)) => MsgKey::ChromeProtoBadgeNativeSsh,
        (HostProtocol::Native, Some(ActiveTransportKind::Tcp)) => MsgKey::ChromeProtoBadgeNativeTcp,
        (HostProtocol::Native, None) => MsgKey::ChromeProtoBadgeNativeTls,
        (HostProtocol::Rdp, Some(ActiveTransportKind::SshTcp)) => MsgKey::ChromeProtoBadgeRdpSsh,
        (HostProtocol::Rdp, _) => MsgKey::ChromeProtoBadgeRdp,
        (HostProtocol::Vnc, Some(ActiveTransportKind::SshTcp)) => MsgKey::ChromeProtoBadgeVncSsh,
        (HostProtocol::Vnc, _) => MsgKey::ChromeProtoBadgeVnc,
        (HostProtocol::Sandbox, _) => MsgKey::ChromeProtoBadgeSandbox,
    };
    i18n::t(lang, key)
}

pub fn format_remaining_token_ttl(expires_iso: &str, lang: ResolvedLanguage) -> Option<String> {
    let exp = chrono::DateTime::parse_from_rfc3339(expires_iso).ok()?;
    let secs = (exp.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_seconds();
    if secs <= 0 {
        return Some(i18n::t(lang, MsgKey::CommonExpiring).into_owned());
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

pub fn infer_active_rdp_layout_preset(
    tracked: Option<RdpMonitorLayoutPreset>,
    host_configured: Option<RdpMonitorLayoutPreset>,
    monitors: &[versyxdesk_core::types::MonitorInfo],
) -> Option<RdpMonitorLayoutPreset> {
    if monitors.len() == 1 {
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

#[allow(dead_code)]
pub fn format_cwnd_bytes(bytes: u64) -> String {
    format_cwnd_bytes_for_locale(bytes, i18n::Locale::En)
}

pub fn format_cwnd_bytes_for_locale(bytes: u64, locale: i18n::Locale) -> String {
    if bytes >= 1024 * 1024 {
        format!(
            "{} MB",
            i18n::format_decimal(locale, bytes as f64 / (1024.0 * 1024.0), 1)
        )
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

/// Identifies the current live input owner / active agent identity on `session_id` from
/// the live cooperative input lease and active agent runs (Spec v1.0 §06).
pub fn active_owner_label_for_session(
    wb: &VersyxDeskWorkbench,
    session_id: &str,
) -> Option<String> {
    if let Some(lease) = wb.all_session_leases.get(session_id) {
        return Some(lease.agent_label.clone());
    }
    let live_runs: Vec<_> = wb
        .active_runs
        .iter()
        .filter(|r| r.session_id == session_id && r.status.is_live())
        .collect();
    if live_runs.is_empty() {
        return None;
    }
    if live_runs.len() == 1 {
        return Some(
            live_runs[0]
                .agent_label
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    i18n::t(wb.resolved_language, MsgKey::ChromeOwnerDefaultAgent).into_owned()
                }),
        );
    }
    Some(i18n::t_plural(
        wb.resolved_language,
        MsgKey::ChromeOwnerAgentsCount,
        live_runs.len() as u64,
        &[],
    ))
}

/// Identifies the highest-priority background alert to surface in the Title Bar when viewing Home
/// (or when a background host has an active agent run, recording, or pending approval).
#[derive(Debug, Clone)]
pub struct BackgroundSessionAlert {
    pub session_id: String,
    pub host_name: String,
    pub summary: String,
    pub is_agent_takeover: bool,
    pub is_recording: bool,
    pub is_approval: bool,
}

pub fn highest_priority_background_alert(
    wb: &VersyxDeskWorkbench,
) -> Option<BackgroundSessionAlert> {
    let active_sid = wb.active_session_id.as_deref();

    // 1. Background (or Home-visible) active agent lease or live agent run -> direct takeover.
    for sess in &wb.sessions {
        if active_sid == Some(sess.id.as_str()) {
            continue;
        }
        if let Some(owner) = active_owner_label_for_session(wb, &sess.id) {
            return Some(BackgroundSessionAlert {
                session_id: sess.id.clone(),
                host_name: sess.host_name.clone(),
                summary: format!("{} · {owner}", sess.host_name),
                is_agent_takeover: true,
                is_recording: false,
                is_approval: false,
            });
        }
    }

    // 2. Background pending approvals.
    if let Some(pending) = wb
        .all_pending_approvals
        .iter()
        .find(|a| active_sid != Some(a.session_id.as_str()))
    {
        let count = wb
            .all_pending_approvals
            .iter()
            .filter(|a| a.session_id == pending.session_id)
            .count();
        return Some(BackgroundSessionAlert {
            session_id: pending.session_id.clone(),
            host_name: pending.host_name.clone(),
            summary: i18n::t_plural(
                wb.resolved_language,
                MsgKey::ChromeHomeBgPending,
                count as u64,
                &[("host", pending.host_name.as_str())],
            ),
            is_agent_takeover: false,
            is_recording: false,
            is_approval: true,
        });
    }

    // 3. Background active video recording (or playbook recording).
    for sess in &wb.sessions {
        if active_sid == Some(sess.id.as_str()) {
            continue;
        }
        if let Some(rec) = sess.video_recording.as_ref().filter(|r| r.recording) {
            let rec_short = i18n::t(wb.resolved_language, MsgKey::ChromeRecShort);
            let dur = format_recording_hms(rec.duration_ms);
            return Some(BackgroundSessionAlert {
                session_id: sess.id.clone(),
                host_name: sess.host_name.clone(),
                summary: i18n::t_fmt(
                    wb.resolved_language,
                    MsgKey::ChromeHomeBgRecording,
                    &[
                        ("host", sess.host_name.as_str()),
                        ("rec", rec_short.as_ref()),
                        ("duration", dur.as_str()),
                    ],
                ),
                is_agent_takeover: false,
                is_recording: true,
                is_approval: false,
            });
        }
    }

    None
}

/// Builds the immutable `ChromeLayoutInput` from the live workbench and active session snapshot.
pub fn build_chrome_layout_input(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    is_connecting: bool,
    client_width: f32,
    is_fullscreen: bool,
) -> ChromeLayoutInput {
    let lang = wb.resolved_language;
    let active_sid = wb.active_session_id.as_deref();
    let health = active_info.map(|info| {
        let delta = wb.active_session_quic_loss_delta(&info.id);
        evaluate_connection_health(info, is_connecting, delta, lang)
    });

    let live_owner_label = active_sid.and_then(|sid| active_owner_label_for_session(wb, sid));
    let takeover_state = active_sid.and_then(|sid| wb.taking_over_sessions.get(sid));
    let takeover_label = match takeover_state {
        Some(TakeoverUiState::Pending { .. }) => {
            Some(i18n::t(lang, MsgKey::ChromeTakeoverStopping).into_owned())
        }
        Some(TakeoverUiState::Failed { .. }) => {
            Some(i18n::t(lang, MsgKey::ChromeTakeoverRetry).into_owned())
        }
        None if live_owner_label.is_some() => {
            Some(i18n::t(lang, MsgKey::ChromeTakeoverEsc).into_owned())
        }
        None => None,
    };

    let (has_recording_pill, recording_full_text) = if let Some(info) = active_info {
        match wb.recording_ui_phase.get(&info.id) {
            Some(RecordingUiPhase::Starting) => {
                (true, i18n::t(lang, MsgKey::CommonStarting).into_owned())
            }
            Some(RecordingUiPhase::Finishing) => {
                (true, i18n::t(lang, MsgKey::CommonFinishing).into_owned())
            }
            Some(RecordingUiPhase::Failed { .. }) => {
                (true, i18n::t(lang, MsgKey::ChromeRecFailed).into_owned())
            }
            None => {
                if let Some(rec) = info.video_recording.as_ref().filter(|r| r.recording) {
                    let txt = if rec.awaiting_keyframe {
                        "00:00:00".to_string()
                    } else {
                        format_recording_hms(rec.duration_ms)
                    };
                    (true, txt)
                } else {
                    (false, "00:00:00".to_string())
                }
            }
        }
    } else {
        (false, "00:00:00".to_string())
    };

    let home_background_alert = if active_info.is_none() {
        highest_priority_background_alert(wb).map(|a| a.summary)
    } else {
        None
    };

    let chat_unread_count = active_sid
        .and_then(|sid| wb.support_chat_unread.get(sid).copied())
        .unwrap_or(0);
    let shell_live_tabs = active_sid
        .and_then(|sid| wb.remote_shells.get(sid))
        .map(|st| st.live_tab_count())
        .unwrap_or(0);

    let tabs: Vec<TabLayoutInput> = wb
        .sessions
        .iter()
        .map(|sess| {
            let endpoint_hint = wb
                .hosts
                .iter()
                .find(|h| h.id == sess.host_id)
                .map(|h| crate::state::format_host_port(&h.hostname, h.port))
                .unwrap_or_default();
            let last_focused_seq = wb
                .session_view_states
                .get(&sess.id)
                .map(|v| v.last_focused_seq)
                .unwrap_or(0);
            let has_recording = sess
                .video_recording
                .as_ref()
                .is_some_and(|r| r.recording)
                || wb.playbook_recording.as_ref().is_some_and(|r| {
                    r.mode == crate::state::RecorderUiMode::Recording && r.session_id == sess.id
                });
            let has_agent_activity = wb.all_session_leases.contains_key(&sess.id)
                || wb
                    .active_runs
                    .iter()
                    .any(|r| r.session_id == sess.id && r.status.is_live());
            let has_pending_approval = wb
                .all_pending_approvals
                .iter()
                .any(|a| a.session_id == sess.id);
            let unread_chat = wb.support_chat_unread.get(&sess.id).copied().unwrap_or(0);

            TabLayoutInput {
                session_id: sess.id.clone(),
                host_id: sess.host_id.clone(),
                host_name: sess.host_name.clone(),
                endpoint_hint,
                is_active: active_sid == Some(sess.id.as_str()),
                last_focused_seq,
                has_recording,
                has_agent_activity,
                has_pending_approval,
                unread_chat,
            }
        })
        .collect();

    let active_mode = active_info
        .map(|i| i.control_mode)
        .unwrap_or(ControlMode::Human);

    let active_pending_approvals = active_sid
        .map(|sid| {
            wb.all_pending_approvals
                .iter()
                .filter(|a| a.session_id == sid)
                .count()
        })
        .unwrap_or(0);

    ChromeLayoutInput {
        lang,
        client_width,
        caption_width: if is_fullscreen { 0.0 } else { WINDOW_CAPTION_WIDTH },
        on_session: active_info.is_some(),
        active_mode_label: control_mode_label(active_mode, lang).into_owned(),
        active_mode_is_watch: active_mode == ControlMode::Watch,
        active_scale_label: scale_mode_label(wb.scale_mode, lang).into_owned(),
        status_full_text: health
            .as_ref()
            .map(|h| h.full_label.clone())
            .unwrap_or_default(),
        status_compact_text: health
            .as_ref()
            .map(|h| h.compact_label.clone())
            .unwrap_or_default(),
        status_is_alert: health.as_ref().is_some_and(|h| h.is_alert),
        live_owner_label,
        takeover_label,
        has_recording_pill,
        recording_full_text,
        pending_approvals_count: active_pending_approvals,
        curtain_active: active_info.is_some_and(|i| i.connected && i.privacy_curtain_active),
        vault_lock_eligible: wb.vault_status.mode != VaultLockMode::DpapiOnly
            && !wb.vault_status.locked,
        home_background_alert,
        chat_unread_count,
        shell_live_tabs,
        tabs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use versyxdesk_core::types::{
        McpApprovalMode, MonitorInfo, MonitorPreset, ReconnectStatus, SessionTelemetry,
    };

    fn make_native_session_info() -> SessionInfo {
        SessionInfo {
            id: "sess-1".into(),
            host_id: "host-1".into(),
            host_name: "DemoPC".into(),
            host_version: Some("0.1.33".into()),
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
            active_transport: Some(ActiveTransportKind::Quic),
            rdp_drive_enabled: false,
            rdp_drive_read_only: false,
            rdp_shared_dir: None,
            remote_update: None,
            reconnect: None,
        }
    }

    #[test]
    fn audio_ui_status_maps_all_connection_permission_and_mute_states() {
        let en = ResolvedLanguage::ENGLISH;
        let mut info = make_native_session_info();
        let live = audio_ui_status(Some(&info), false, 80, en);
        assert_eq!(live.tone, AudioUiTone::Live);
        assert!(live.is_audible);

        let muted = audio_ui_status(Some(&info), true, 80, en);
        assert_eq!(muted.tone, AudioUiTone::Muted);
        assert!(!muted.is_audible);

        info.audio_allowed = false;
        info.audio_active = false;
        let blocked = audio_ui_status(Some(&info), false, 80, en);
        assert_eq!(blocked.tone, AudioUiTone::Warn);

        info.audio_supported = false;
        let legacy = audio_ui_status(Some(&info), false, 80, en);
        assert!(legacy.legacy_host);
        assert!(!audio_popover_controls_enabled(Some(&info), &legacy));

        let mut rdp = make_native_session_info();
        rdp.protocol = HostProtocol::Rdp;
        rdp.audio_active = false;
        let standby = audio_ui_status(Some(&rdp), false, 80, en);
        assert_eq!(standby.state, AudioUiState::Standby);
        assert_eq!(standby.badge, "Standby");
        assert!(audio_topbar_button_presentation(&standby, 80, en).0);
        // Verify speaker-icon logic remains locale-independent under pseudo-locale!
        let standby_pseudo = audio_ui_status(Some(&rdp), false, 80, ResolvedLanguage::pseudo());
        assert_eq!(standby_pseudo.state, AudioUiState::Standby);
        assert!(audio_topbar_button_presentation(&standby_pseudo, 80, ResolvedLanguage::pseudo()).0);
    }

    #[test]
    fn connection_health_and_formatting_helpers_cover_all_states() {
        let en = ResolvedLanguage::ENGLISH;
        assert_eq!(format_recording_hms(0), "00:00:00");
        assert_eq!(format_recording_hms(758_000), "00:12:38");
        assert_eq!(format_recording_hms(3_661_000), "01:01:01");
        assert_eq!(format_bandwidth(114 * 1024), "114 KB/s");
        assert_eq!(format_fps(59.4), "59 fps");
        assert_eq!(format_ram_gb(8192, 16384), "8.0 / 16.0 GB");
        assert_eq!(format_clipboard_bytes(312 * 1024), "312 KB PNG");
        assert_eq!(format_cwnd_bytes(131_072), "128 KB");

        let mut info = make_native_session_info();
        info.telemetry = Some(SessionTelemetry {
            rtt_ms: Some(3),
            fps: 59.0,
            rx_bytes_per_sec: 114 * 1024,
            ..Default::default()
        });
        let ok = evaluate_connection_health(&info, false, 0, en);
        assert_eq!(ok.state, ConnectionHealthState::Connected);
        assert_eq!(ok.full_label, "QUIC 3 ms");
        assert_eq!(ok.compact_label, "3 ms");
        assert!(!ok.is_alert);

        // High latency (>= 120 ms) -> Degraded
        info.telemetry.as_mut().unwrap().rtt_ms = Some(165);
        let hi = evaluate_connection_health(&info, false, 0, en);
        assert_eq!(
            hi.state,
            ConnectionHealthState::Degraded {
                reason: DegradedReason::HighLatency
            }
        );
        assert!(hi.is_alert);

        // Packet loss delta -> Degraded
        info.telemetry.as_mut().unwrap().rtt_ms = Some(12);
        let loss = evaluate_connection_health(&info, false, 6, en);
        assert_eq!(
            loss.state,
            ConnectionHealthState::Degraded {
                reason: DegradedReason::PacketLoss
            }
        );

        // Reconnecting -> alert
        info.connected = false;
        info.reconnect = Some(ReconnectStatus {
            attempt: 3,
            max_attempts: 22,
            next_retry_at_ms: 0,
            last_error: None,
        });
        let rec = evaluate_connection_health(&info, false, 0, en);
        assert_eq!(
            rec.state,
            ConnectionHealthState::Reconnecting {
                attempt: 3,
                max_attempts: 22
            }
        );
        assert!(rec.is_alert);

        // Offline
        info.reconnect = None;
        let off = evaluate_connection_health(&info, false, 0, en);
        assert_eq!(off.state, ConnectionHealthState::Offline);
        assert!(off.is_alert);

        // RDP layout inference sanity
        let mk = |idx: u32, w: u32, h: u32| MonitorInfo {
            index: idx,
            name: format!("Display {}", idx + 1),
            x: 0,
            y: 0,
            width: w,
            height: h,
            primary: idx == 0,
            hdr: false,
        };
        assert_eq!(
            infer_active_rdp_layout_preset(None, None, &[mk(0, 1920, 1080), mk(1, 1920, 1080)]),
            Some(RdpMonitorLayoutPreset::Dual1080p)
        );
        assert_eq!(
            telemetry_protocol_badge(HostProtocol::Native, Some(ActiveTransportKind::Quic), en),
            "Native / QUIC"
        );
    }
}
