use crate::assets::VersyxIcon;
use crate::state::{
    KeyDeckScope, OverlayHighlightTarget, RegionWatcherTriggerMode, VersyxDeskWorkbench,
    ViewportDrawTarget,
};
use crate::theme;
use versyxdesk_core::desktop::guardrails::normalize_hotkey_signature;
use versyxdesk_core::desktop::keysyms::{
    MAX_KEY_DECK_ENTRIES, format_key_deck_combo, parse_key_deck_chord,
};
use versyxdesk_core::desktop::native_proto::{
    DisplayModeEntry, FileTransferDirection, HostInstallMode, HostUpdatePhase,
    HostUpdateStatusPayload, PowerActionKind, SUPPORTED_DPI_SCALE_PRESETS,
};
use versyxdesk_core::desktop::watchers::{
    MAX_WATCHERS_PER_SESSION, WatcherToggleAction, playbook_eligible_for_watcher,
};
use versyxdesk_core::i18n::{self, MsgKey, ResolvedLanguage};
use versyxdesk_core::playbooks::localize_builtin_playbook_display;
use versyxdesk_core::types::{
    FileTransferProgressInfo, FileTransferState, HostProtocol, OcrMatchMode, PinchGestureMode,
    RegionWatcherStatus, RegionWatcherTrigger, SessionInfo, SessionRecordingFormat,
};
use versyxdesk_core::updater::SemVer;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    relative, rgba,
};
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Disableable as _, Icon, IconName, Sizable as _};

const GUARDRAIL_HOTKEY_PRESETS: [(&str, MsgKey); 3] = [
    ("win+l", MsgKey::SidebarCtrlHotkeyWinL),
    ("ctrl+alt+delete", MsgKey::SidebarCtrlHotkeyCad),
    ("alt+f4", MsgKey::SidebarCtrlHotkeyAltF4),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodecUiState {
    Disconnected,
    LegacyHost,
    Ready,
}

pub fn video_codec_ui_state(info: Option<&SessionInfo>) -> Option<VideoCodecUiState> {
    let info = info?;
    if info.protocol != HostProtocol::Native {
        return None;
    }
    if !info.connected {
        return Some(VideoCodecUiState::Disconnected);
    }
    if !info.video_codec_supported {
        return Some(VideoCodecUiState::LegacyHost);
    }
    Some(VideoCodecUiState::Ready)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyCurtainUiState {
    Disconnected,
    LegacyHost,
    DisabledOnHost,
    Ready,
}

pub fn privacy_curtain_ui_state(info: Option<&SessionInfo>) -> Option<PrivacyCurtainUiState> {
    let info = info?;
    if info.protocol != HostProtocol::Native {
        return None;
    }
    if !info.connected {
        return Some(PrivacyCurtainUiState::Disconnected);
    }
    if !info.privacy_curtain_supported {
        return Some(PrivacyCurtainUiState::LegacyHost);
    }
    if !info.privacy_curtain_allowed {
        return Some(PrivacyCurtainUiState::DisabledOnHost);
    }
    Some(PrivacyCurtainUiState::Ready)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayResizeUiState {
    Disconnected,
    LegacyHost,
    DisabledOnHost,
    Ready,
}

pub fn display_resize_ui_state(info: Option<&SessionInfo>) -> Option<DisplayResizeUiState> {
    let info = info?;
    if info.protocol != HostProtocol::Native {
        return None;
    }
    if !info.connected {
        return Some(DisplayResizeUiState::Disconnected);
    }
    if !info.display_resize_supported {
        return Some(DisplayResizeUiState::LegacyHost);
    }
    if !info.display_resize_allowed {
        return Some(DisplayResizeUiState::DisabledOnHost);
    }
    Some(DisplayResizeUiState::Ready)
}

/// Selects up to `max_presets` well-spaced resolution presets from `supported`, always keeping
/// `current` and common 16:9 / 16:10 targets (`4K`, `1440p`, `1080p`, `900p`, `720p`) visible even
/// when a monitor advertises 20+ intermediate modes.
pub fn select_display_mode_presets(
    supported: &[DisplayModeEntry],
    current: Option<DisplayModeEntry>,
    max_presets: usize,
) -> Vec<DisplayModeEntry> {
    if supported.len() <= max_presets {
        return supported.to_vec();
    }
    const COMMON: [(u32, u32); 8] = [
        (3840, 2160),
        (2560, 1440),
        (1920, 1200),
        (1920, 1080),
        (1600, 900),
        (1440, 900),
        (1366, 768),
        (1280, 720),
    ];
    let mut out: Vec<DisplayModeEntry> = Vec::with_capacity(max_presets);
    let mut push_unique = |m: DisplayModeEntry| {
        if out.len() < max_presets && !out.iter().any(|e| e.width == m.width && e.height == m.height)
        {
            out.push(m);
        }
    };
    if let Some(cur) = current
        && let Some(&found) = supported
            .iter()
            .find(|m| m.width == cur.width && m.height == cur.height)
    {
        push_unique(found);
    }
    for &(w, h) in &COMMON {
        if let Some(&found) = supported.iter().find(|m| m.width == w && m.height == h) {
            push_unique(found);
        }
    }
    for &m in supported {
        push_unique(m);
    }
    out.sort_by(|a, b| {
        let pa = u64::from(a.width) * u64::from(a.height);
        let pb = u64::from(b.width) * u64::from(b.height);
        pb.cmp(&pa).then_with(|| b.width.cmp(&a.width))
    });
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemotePowerUiState {
    Disconnected,
    LegacyHost,
    DisabledOnHost,
    Ready,
}

pub fn remote_power_ui_state(info: Option<&SessionInfo>) -> Option<RemotePowerUiState> {
    let info = info?;
    if info.protocol != HostProtocol::Native {
        return None;
    }
    if !info.connected {
        return Some(RemotePowerUiState::Disconnected);
    }
    if !info.power_actions_supported {
        return Some(RemotePowerUiState::LegacyHost);
    }
    if !info.power_actions_allowed {
        return Some(RemotePowerUiState::DisabledOnHost);
    }
    Some(RemotePowerUiState::Ready)
}

fn remote_power_confirm_copy(
    host_name: &str,
    action: PowerActionKind,
    lang: ResolvedLanguage,
) -> String {
    let key = match action {
        PowerActionKind::Lock => MsgKey::SidebarCtrlPowerConfirmLock,
        PowerActionKind::Sleep => MsgKey::SidebarCtrlPowerConfirmSleep,
        PowerActionKind::Restart => MsgKey::SidebarCtrlPowerConfirmRestart,
    };
    i18n::t_fmt(lang, key, &[("host", host_name)])
}

pub(crate) fn power_action_label_localized(action: PowerActionKind, lang: ResolvedLanguage) -> String {
    let key = match action {
        PowerActionKind::Lock => MsgKey::SidebarCtrlPowerLock,
        PowerActionKind::Sleep => MsgKey::SidebarCtrlPowerSleep,
        PowerActionKind::Restart => MsgKey::CommonRestart,
    };
    i18n::t(lang, key).into_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteHostUpdateNotice {
    pub title: String,
    pub host_badge: String,
    pub target_version: String,
    pub summary: String,
    pub legacy_host: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RemoteHostUpdateCardModel {
    InProgress {
        title: String,
        phase_badge: String,
        target_badge: Option<String>,
        install_mode_label: Option<String>,
        message: String,
        progress_fraction: Option<f32>,
        bytes_label: Option<String>,
        subline: String,
    },
    Failed {
        target_badge: Option<String>,
        error: String,
        can_retry: bool,
        retry_target: Option<String>,
    },
    UpToDate {
        host_badge: Option<String>,
        message: String,
    },
    Available {
        notice: RemoteHostUpdateNotice,
        can_trigger: bool,
        opt_in_blocked: bool,
        install_mode_label: Option<String>,
        target_semver: Option<String>,
    },
}

fn format_update_bytes_localized(bytes: u64, lang: ResolvedLanguage) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes as f64 >= GB {
        format!("{} GB", i18n::format_decimal(lang.locale, bytes as f64 / GB, 2))
    } else if bytes as f64 >= MB {
        format!("{} MB", i18n::format_decimal(lang.locale, bytes as f64 / MB, 1))
    } else if bytes as f64 >= KB {
        let kb = (bytes as f64 / KB).round() as u64;
        format!("{} KB", i18n::format_integer(lang.locale, kb))
    } else {
        format!("{} B", i18n::format_integer(lang.locale, bytes))
    }
}

fn format_transfer_speed_localized(bps: u64, lang: ResolvedLanguage) -> String {
    if bps == 0 {
        return String::new();
    }
    format!("{}/s", format_update_bytes_localized(bps, lang))
}

const MAX_VISIBLE_TRANSFER_CARDS: usize = 6;

/// Summary of the Controls sidebar's tracked chunked file transfers, keeping active and paused
/// rows prioritized ahead of terminal (`Completed`, `Cancelled`, `Failed`) rows.
#[derive(Debug)]
pub(crate) struct TransferCardsSummary<'a> {
    pub active_count: usize,
    pub paused_count: usize,
    pub finished_count: usize,
    pub visible: Vec<&'a FileTransferProgressInfo>,
}

impl<'a> TransferCardsSummary<'a> {
    pub fn summary_label_localized(&self, lang: ResolvedLanguage) -> Option<String> {
        if self.finished_count == 0 {
            return None;
        }
        let finished_part = i18n::t_plural(
            lang,
            MsgKey::SidebarCtrlXferFinishedCount,
            self.finished_count as u64,
            &[],
        );
        if self.active_count > 0 {
            let active_part = i18n::t_plural(
                lang,
                MsgKey::SidebarCtrlXferActiveCount,
                (self.active_count + self.paused_count) as u64,
                &[],
            );
            Some(i18n::t_fmt(
                lang,
                MsgKey::SidebarCtrlXferActiveSummary,
                &[("active", &active_part), ("finished", &finished_part)],
            ))
        } else if self.paused_count > 0 {
            let paused_part = i18n::t_plural(
                lang,
                MsgKey::SidebarCtrlXferPausedCount,
                self.paused_count as u64,
                &[],
            );
            Some(i18n::t_fmt(
                lang,
                MsgKey::SidebarCtrlXferPausedSummary,
                &[("paused", &paused_part), ("finished", &finished_part)],
            ))
        } else {
            Some(finished_part)
        }
    }

    #[cfg(test)]
    pub fn summary_label(&self) -> Option<String> {
        self.summary_label_localized(ResolvedLanguage::ENGLISH)
    }

    pub fn clear_button_label_localized(&self, lang: ResolvedLanguage) -> String {
        let key = if self.active_count + self.paused_count > 0 {
            MsgKey::SidebarCtrlXferClearFinished
        } else {
            MsgKey::CommonClear
        };
        i18n::t(lang, key).into_owned()
    }

    #[cfg(test)]
    pub fn clear_button_label(&self) -> String {
        self.clear_button_label_localized(ResolvedLanguage::ENGLISH)
    }
}

pub(crate) fn summarize_transfer_cards<'a>(
    transfers: &'a [FileTransferProgressInfo],
    max_visible: usize,
) -> TransferCardsSummary<'a> {
    let active_count = transfers.iter().filter(|t| t.status.is_active()).count();
    let paused_count = transfers.iter().filter(|t| t.status.is_paused()).count();
    let finished_count = transfers.iter().filter(|t| t.status.is_terminal()).count();
    let visible = transfers
        .iter()
        .filter(|t| t.status.is_active() || t.status.is_paused())
        .chain(
            transfers
                .iter()
                .filter(|t| !t.status.is_active() && !t.status.is_paused()),
        )
        .take(max_visible)
        .collect();
    TransferCardsSummary {
        active_count,
        paused_count,
        finished_count,
        visible,
    }
}

pub(crate) fn is_transfer_dismissible(status: FileTransferState) -> bool {
    status.is_terminal()
}

pub(crate) fn transfer_open_local_path(t: &FileTransferProgressInfo) -> Option<String> {
    (t.status == FileTransferState::Completed && t.direction == FileTransferDirection::Download)
        .then(|| t.local_path.clone())
        .flatten()
        .filter(|p| !p.trim().is_empty())
}

fn host_install_mode_label(
    mode: Option<HostInstallMode>,
    lang: ResolvedLanguage,
) -> Option<String> {
    let key = match mode {
        Some(HostInstallMode::Service) => MsgKey::SidebarCtrlInstallModeService,
        Some(HostInstallMode::Standalone) => MsgKey::SidebarCtrlInstallModeStandalone,
        None => return None,
    };
    Some(i18n::t(lang, key).into_owned())
}

fn normalize_version_badge(ver: Option<&str>) -> Option<String> {
    let stripped = ver
        .map(str::trim)
        .map(|s| s.trim_start_matches(['v', 'V']))
        .filter(|s| !s.is_empty())?;
    Some(format!("v{stripped}"))
}

/// Validates and canonicalizes a remote update target version into strict stable `MAJOR.MINOR.PATCH`
/// SemVer (matching `HostUpdateRequestPayload::validated()` so 1-click Update / Retry buttons can
/// never send an unsendable prerelease or malformed string).
fn validate_stable_target_semver(raw: &str) -> Option<String> {
    let sv = SemVer::parse(raw.trim())?;
    if sv.is_prerelease() {
        return None;
    }
    Some(sv.to_string())
}

/// Computes the render model for the Remote Host Update card in the Controls sidebar.
/// Supports live 1-click self-update progress (including across `Installing`/`Restarting`
/// auto-reconnects), failure retry + dismiss, up-to-date confirmation + dismiss (falling through
/// to `Available` if a newer release is discovered later), opt-in policy guidance, and legacy
/// `< v0.1.10` manual update guidance.
pub fn remote_host_update_card_model_localized(
    session: Option<&SessionInfo>,
    client_version: &str,
    known_latest_version: Option<&str>,
    dismissed_status: Option<&HostUpdateStatusPayload>,
    lang: ResolvedLanguage,
) -> Option<RemoteHostUpdateCardModel> {
    let info = session?;
    if info.protocol != HostProtocol::Native {
        return None;
    }

    let install_mode_label = host_install_mode_label(info.host_install_mode, lang);
    let notice = remote_host_update_notice_localized(
        info.protocol,
        info.connected,
        info.host_version.as_deref(),
        client_version,
        known_latest_version,
        lang,
    );

    if let Some(ref status) = info.remote_update {
        let is_dismissed = dismissed_status.is_some_and(|d| d == status.as_ref());
        let target_badge = normalize_version_badge(status.target_version.as_deref());
        match status.phase {
            HostUpdatePhase::Checking
            | HostUpdatePhase::Downloading
            | HostUpdatePhase::Verifying
            | HostUpdatePhase::Installing
            | HostUpdatePhase::Restarting => {
                // Keep Installing/Restarting visible during auto-reconnect even while disconnected.
                let restarting = matches!(
                    status.phase,
                    HostUpdatePhase::Installing | HostUpdatePhase::Restarting
                );
                if !info.connected && !restarting {
                    return None;
                }
                let (title_key, phase_key, default_msg_key, subline_key) = match status.phase {
                    HostUpdatePhase::Checking => (
                        MsgKey::SidebarCtrlUpdTitleUpdating,
                        MsgKey::SidebarCtrlUpdBadgeChecking,
                        MsgKey::SidebarCtrlUpdMsgChecking,
                        MsgKey::SidebarCtrlUpdSubChecking,
                    ),
                    HostUpdatePhase::Downloading => (
                        MsgKey::SidebarCtrlUpdTitleUpdating,
                        MsgKey::SidebarCtrlUpdBadgeDownloading,
                        MsgKey::SidebarCtrlUpdMsgDownloading,
                        MsgKey::SidebarCtrlUpdSubDownloading,
                    ),
                    HostUpdatePhase::Verifying => (
                        MsgKey::SidebarCtrlUpdTitleUpdating,
                        MsgKey::SidebarCtrlUpdBadgeVerifying,
                        MsgKey::SidebarCtrlUpdMsgVerifying,
                        MsgKey::SidebarCtrlUpdSubVerifying,
                    ),
                    HostUpdatePhase::Installing => (
                        MsgKey::SidebarCtrlUpdTitleInstalling,
                        MsgKey::SidebarCtrlUpdBadgeInstalling,
                        MsgKey::SidebarCtrlUpdMsgInstalling,
                        MsgKey::SidebarCtrlUpdSubInstalling,
                    ),
                    HostUpdatePhase::Restarting => (
                        MsgKey::SidebarCtrlUpdTitleRestarting,
                        MsgKey::SidebarCtrlUpdBadgeRestarting,
                        MsgKey::SidebarCtrlUpdMsgRestarting,
                        MsgKey::SidebarCtrlUpdSubRestarting,
                    ),
                    HostUpdatePhase::Idle | HostUpdatePhase::UpToDate | HostUpdatePhase::Failed => {
                        unreachable!()
                    }
                };
                let (progress_fraction, bytes_label) =
                    if status.phase == HostUpdatePhase::Downloading
                        && let Some(total) = status.total_bytes.filter(|&t| t > 0)
                    {
                        let frac = (status.downloaded_bytes as f64 / total as f64).clamp(0.0, 1.0);
                        let pct = (frac * 100.0).round() as u32;
                        (
                            Some(frac as f32),
                            Some(format!(
                                "{} / {} ({pct}%)",
                                format_update_bytes_localized(status.downloaded_bytes, lang),
                                format_update_bytes_localized(total, lang)
                            )),
                        )
                    } else {
                        (None, None)
                    };
                return Some(RemoteHostUpdateCardModel::InProgress {
                    title: i18n::t(lang, title_key).into_owned(),
                    phase_badge: i18n::t(lang, phase_key).into_owned(),
                    target_badge,
                    install_mode_label,
                    message: status
                        .message
                        .clone()
                        .filter(|m| !m.trim().is_empty())
                        .unwrap_or_else(|| i18n::t(lang, default_msg_key).into_owned()),
                    progress_fraction,
                    bytes_label,
                    subline: i18n::t(lang, subline_key).into_owned(),
                });
            }
            HostUpdatePhase::Failed => {
                if !info.connected {
                    return None;
                }
                if !is_dismissed {
                    // Prefer the canonical stable target from `notice` (if available) over a failed
                    // `status.target_version`, falling back to validated `status.target_version` or
                    // `None` (host queries latest official stable release) so Retry can never trap
                    // on a malformed/prerelease/unpublished target string.
                    let notice_target = notice
                        .as_ref()
                        .and_then(|n| validate_stable_target_semver(&n.target_version));
                    let status_target = status
                        .target_version
                        .as_deref()
                        .and_then(validate_stable_target_semver);
                    let retry_target = notice_target.or(status_target);
                    return Some(RemoteHostUpdateCardModel::Failed {
                        target_badge,
                        error: status
                            .error
                            .clone()
                            .or_else(|| status.message.clone())
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| {
                                i18n::t(lang, MsgKey::SidebarCtrlUpdDefaultFailed).into_owned()
                            }),
                        can_retry: info.connected
                            && info.remote_update_supported
                            && info.remote_update_allowed,
                        retry_target,
                    });
                }
            }
            HostUpdatePhase::UpToDate => {
                if !info.connected {
                    return None;
                }
                // If a newer release has since been discovered (`notice.is_some()`), fall through
                // to `Available` instead of letting a stale `UpToDate` shadow the new update.
                if notice.is_none() && !is_dismissed {
                    return Some(RemoteHostUpdateCardModel::UpToDate {
                        host_badge: normalize_version_badge(
                            status
                                .target_version
                                .as_deref()
                                .or(info.host_version.as_deref()),
                        ),
                        message: status
                            .message
                            .clone()
                            .filter(|m| !m.trim().is_empty())
                            .unwrap_or_else(|| {
                                i18n::t(lang, MsgKey::SidebarCtrlUpdDefaultUpToDate).into_owned()
                            }),
                    });
                }
            }
            HostUpdatePhase::Idle => {}
        }
    }

    let notice = notice?;
    let target_semver = validate_stable_target_semver(&notice.target_version);
    Some(RemoteHostUpdateCardModel::Available {
        notice,
        can_trigger: info.remote_update_supported
            && info.remote_update_allowed
            && target_semver.is_some(),
        opt_in_blocked: info.remote_update_supported && !info.remote_update_allowed,
        install_mode_label,
        target_semver,
    })
}

#[cfg(test)]
pub fn remote_host_update_card_model(
    session: Option<&SessionInfo>,
    client_version: &str,
    known_latest_version: Option<&str>,
    dismissed_status: Option<&HostUpdateStatusPayload>,
) -> Option<RemoteHostUpdateCardModel> {
    remote_host_update_card_model_localized(
        session,
        client_version,
        known_latest_version,
        dismissed_status,
        ResolvedLanguage::ENGLISH,
    )
}

/// Evaluates whether the active remote Native host is behind the current client or latest known
/// stable GitHub release. Returns `None` for non-Native sessions, disconnected sessions, up-to-date
/// or newer hosts, or unparseable non-empty host version strings.
pub fn remote_host_update_notice_localized(
    protocol: HostProtocol,
    connected: bool,
    host_version: Option<&str>,
    client_version: &str,
    known_latest_version: Option<&str>,
    lang: ResolvedLanguage,
) -> Option<RemoteHostUpdateNotice> {
    if protocol != HostProtocol::Native || !connected {
        return None;
    }

    let mut target_ver = SemVer::parse(client_version)?;
    if let Some(latest_ver) = known_latest_version
        .and_then(SemVer::parse)
        .filter(|v| !v.is_prerelease())
        && latest_ver > target_ver
    {
        target_ver = latest_ver;
    }

    let host_version_intro = SemVer {
        major: 0,
        minor: 1,
        patch: 5,
        pre: Vec::new(),
    };
    let target_label = format!("v{target_ver}");
    match host_version.map(str::trim).filter(|s| !s.is_empty()) {
        None => {
            // `hostVersion` was introduced in v0.1.5. If target is still < 0.1.5, a missing
            // `hostVersion` is indistinguishable from a current host, so avoid a false-positive
            // self-referential "Legacy host -> v0.1.4" notice.
            if target_ver < host_version_intro {
                return None;
            }
            Some(RemoteHostUpdateNotice {
                title: i18n::t(lang, MsgKey::SidebarCtrlUpdNoticeTitle).into_owned(),
                host_badge: "< v0.1.5".to_string(),
                target_version: target_label.clone(),
                summary: i18n::t_fmt(
                    lang,
                    MsgKey::SidebarCtrlUpdNoticeSummary,
                    &[("host", "< v0.1.5"), ("target", &target_label)],
                ),
                legacy_host: true,
            })
        }
        Some(raw_host_ver) => {
            let host_ver = SemVer::parse(raw_host_ver)?;
            if host_ver < target_ver {
                let host_label = format!("v{host_ver}");
                Some(RemoteHostUpdateNotice {
                    title: i18n::t(lang, MsgKey::SidebarCtrlUpdNoticeTitle).into_owned(),
                    host_badge: host_label.clone(),
                    target_version: target_label.clone(),
                    summary: i18n::t_fmt(
                        lang,
                        MsgKey::SidebarCtrlUpdNoticeSummary,
                        &[("host", &host_label), ("target", &target_label)],
                    ),
                    legacy_host: false,
                })
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
pub fn remote_host_update_notice(
    protocol: HostProtocol,
    connected: bool,
    host_version: Option<&str>,
    client_version: &str,
    known_latest_version: Option<&str>,
) -> Option<RemoteHostUpdateNotice> {
    remote_host_update_notice_localized(
        protocol,
        connected,
        host_version,
        client_version,
        known_latest_version,
        ResolvedLanguage::ENGLISH,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAutomationUiTone {
    Live,
    Amber,
    Neutral,
    Muted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiAutomationStatus {
    pub tone: UiAutomationUiTone,
    pub badge: String,
    pub detail: String,
}

/// Summarizes live Windows UI Automation + local offline Windows OCR capability for the active
/// session so operators can immediately see whether native UIA, host-blocked OCR fallback, or
/// protocol-level OCR fallback is active.
pub fn ui_automation_status_localized(
    session: Option<&SessionInfo>,
    lang: ResolvedLanguage,
) -> UiAutomationStatus {
    let make = |tone: UiAutomationUiTone, badge_key: MsgKey, detail_key: MsgKey| {
        UiAutomationStatus {
            tone,
            badge: i18n::t(lang, badge_key).into_owned(),
            detail: i18n::t(lang, detail_key).into_owned(),
        }
    };
    let Some(info) = session else {
        return make(
            UiAutomationUiTone::Muted,
            MsgKey::CommonIdle,
            MsgKey::SidebarCtrlUiaDetailIdle,
        );
    };
    match info.protocol {
        HostProtocol::Sandbox => make(
            UiAutomationUiTone::Live,
            MsgKey::SidebarCtrlUiaBadgeSandbox,
            MsgKey::SidebarCtrlUiaDetailSandbox,
        ),
        HostProtocol::Native => {
            if !info.connected {
                make(
                    UiAutomationUiTone::Muted,
                    MsgKey::CommonDisconnected,
                    MsgKey::SidebarCtrlUiaDetailDiscNative,
                )
            } else if info.ui_automation_supported && info.ui_automation_allowed {
                make(
                    UiAutomationUiTone::Live,
                    MsgKey::SidebarCtrlUiaBadgeNative,
                    MsgKey::SidebarCtrlUiaDetailNative,
                )
            } else if info.ui_automation_supported {
                make(
                    UiAutomationUiTone::Amber,
                    MsgKey::SidebarCtrlUiaBadgeBlocked,
                    MsgKey::SidebarCtrlUiaDetailBlocked,
                )
            } else {
                make(
                    UiAutomationUiTone::Amber,
                    MsgKey::SidebarCtrlUiaBadgeOcrFallback,
                    MsgKey::SidebarCtrlUiaDetailOcrFallback,
                )
            }
        }
        HostProtocol::Rdp | HostProtocol::Vnc => {
            if !info.connected {
                make(
                    UiAutomationUiTone::Muted,
                    MsgKey::CommonDisconnected,
                    MsgKey::SidebarCtrlUiaDetailDiscOcr,
                )
            } else {
                make(
                    UiAutomationUiTone::Neutral,
                    MsgKey::SidebarCtrlUiaBadgeLocalOcr,
                    MsgKey::SidebarCtrlUiaDetailLocalOcr,
                )
            }
        }
    }
}

#[cfg(test)]
pub fn ui_automation_status(session: Option<&SessionInfo>) -> UiAutomationStatus {
    ui_automation_status_localized(session, ResolvedLanguage::ENGLISH)
}

pub fn render_controls_tab(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let saved_regions = &wb.active_host_regions;
    let guardrails = &wb.active_host_guardrails;
    let has_session = wb.active_session.is_some();
    let is_native_session = wb
        .active_session
        .as_ref()
        .map(|s| s.host.protocol == HostProtocol::Native)
        .unwrap_or(false);
    let is_rdp_session = wb
        .active_session
        .as_ref()
        .map(|s| s.host.protocol == HostProtocol::Rdp)
        .unwrap_or(false);
    let rdp_drive_active =
        is_rdp_session && active_info.is_some_and(|i| i.connected && i.rdp_drive_enabled);
    let rdp_drive_ro = active_info.is_some_and(|i| i.rdp_drive_read_only);
    let rdp_shared_dir = active_info.and_then(|i| i.rdp_shared_dir.clone());
    let rdp_drive_activity: &[versyxdesk_core::types::RdpDriveActivityEntry] = if rdp_drive_active {
        &wb.rdp_drive_activity
    } else {
        &[]
    };
    let uia_status = ui_automation_status_localized(active_info, lang);
    let dismissed_remote_update = active_info
        .and_then(|info| wb.dismissed_remote_update_status.get(&info.id));
    let host_update_card = remote_host_update_card_model_localized(
        active_info,
        versyxdesk_core::core_version(),
        wb.update_state.known_latest_version(),
        dismissed_remote_update,
        lang,
    );
    let has_recorded = !wb.recorded_actions.is_empty();

    // Custom blocked hotkeys not covered by the 3 standard presets (now viewable & removable!)
    let preset_norms: Vec<String> = GUARDRAIL_HOTKEY_PRESETS
        .iter()
        .map(|(sig, _)| normalize_hotkey_signature(*sig))
        .collect();
    let custom_blocked_hotkeys: Vec<String> = guardrails
        .blocked_hotkeys
        .iter()
        .filter(|k| {
            let norm = normalize_hotkey_signature(k.as_str());
            !norm.is_empty() && !preset_norms.contains(&norm)
        })
        .cloned()
        .collect();

    let mcp_url = format!("http://127.0.0.1:{}/mcp", wb.server_port);
    let rest_cmd = format!(
        "curl -s http://127.0.0.1:{}/api/sessions",
        wb.server_port
    );

    div()
        .id("controls-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .child(
            div()
                .w_full()
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(14.))
                // ---------------- 0. REMOTE HOST SELF-UPDATE CARD ----------------
                .when_some(host_update_card, |col, model| {
                    col.child(render_remote_host_update_card(model, lang, cx))
                })
                // ---------------- 1. WINDOWS KEY DECK ----------------
                .child(render_key_deck_card(wb, has_session, window, cx))
                // ---------------- 2. TEXT & INSTANT PASTE INJECTOR ----------------
                .child(
                    section_card(
                        i18n::t(lang, MsgKey::SidebarCtrlTextTitle),
                        None,
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(theme::styled_textarea(&wb.control_inputs.type_text, 74., window, cx))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .child(
                                                Checkbox::new("ctrl-enter")
                                                    .checked(wb.control_submit_enter)
                                                    .label(
                                                        i18n::t(lang, MsgKey::SidebarCtrlTextEnter)
                                                            .into_owned(),
                                                    )
                                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                                        this.control_submit_enter = *v;
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                Checkbox::new("ctrl-restore-cb")
                                                    .checked(wb.control_restore_clipboard)
                                                    .label(
                                                        i18n::t(
                                                            lang,
                                                            MsgKey::SidebarCtrlTextRestoreCb,
                                                        )
                                                        .into_owned(),
                                                    )
                                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                                        this.control_restore_clipboard = *v;
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child({
                                                let paste_ok = has_session
                                                    && active_info.is_none_or(|i| {
                                                        i.input_allowed && i.clipboard_allowed
                                                    });
                                                div()
                                                    .id("ctrl-paste-btn")
                                                    .whitespace_nowrap()
                                                    .h(px(26.))
                                                    .px(px(9.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(if paste_ok {
                                                        theme::text_secondary()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .when(paste_ok, |el| {
                                                        el.cursor_pointer().hover(|s| {
                                                            s.bg(theme::bg_hover())
                                                                .text_color(theme::text_white())
                                                        })
                                                    })
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.inject_text(true, window, cx);
                                                    }))
                                                    .child(i18n::t(lang, MsgKey::CommonPaste))
                                            })
                                            .child({
                                                let type_ok = has_session
                                                    && active_info.is_none_or(|i| i.input_allowed);
                                                div()
                                                    .id("ctrl-type-btn")
                                                    .whitespace_nowrap()
                                                    .h(px(26.))
                                                    .px(px(10.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(if type_ok {
                                                        theme::btn_elevated_bg()
                                                    } else {
                                                        theme::bg_pill()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(if type_ok {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .when(type_ok, |el| {
                                                        el.cursor_pointer().hover(|s| {
                                                            s.bg(theme::btn_elevated_hover())
                                                        })
                                                    })
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.inject_text(false, window, cx);
                                                    }))
                                                    .child(i18n::t(
                                                        lang,
                                                        MsgKey::SidebarCtrlTextTypeKeys,
                                                    ))
                                            }),
                                    ),
                            ),
                    ),
                )
                // ---------------- 3. FILE TRANSFER ----------------
                .child({
                    let is_connected = active_info.is_some_and(|i| i.connected);
                    let v2_supported = is_native_session
                        && active_info.is_some_and(|i| i.file_transfer_v2_supported);
                    let folder_sync_supported = is_native_session
                        && active_info.is_some_and(|i| i.file_browser_supported);
                    let file_browser_allowed = is_native_session
                        && active_info.is_some_and(|i| i.file_browser_allowed);
                    let is_owner_token = active_info.is_none_or(|i| {
                        !matches!(
                            i.token_role,
                            Some(role)
                                if role != versyxdesk_core::desktop::native_proto::TokenRole::Owner
                        )
                    });
                    let max_file_label = if v2_supported {
                        let limit = active_info
                            .map(|i| i.max_chunked_file_bytes)
                            .filter(|&b| b > 0)
                            .unwrap_or(2 * 1024 * 1024 * 1024);
                        crate::state::format_transfer_byte_limit(limit, lang)
                    } else if rdp_drive_active {
                        crate::state::format_transfer_byte_limit(2 * 1024 * 1024 * 1024, lang)
                    } else {
                        crate::state::format_transfer_byte_limit(25 * 1024 * 1024, lang)
                    };
                    // Resolve the best known destination folder on the remote PC
                    let confirmed_remote_dir: Option<String> = wb
                        .remote_transfers_dir
                        .clone()
                        .or_else(|| {
                            wb.active_transfers
                                .iter()
                                .find_map(crate::state::infer_default_remote_transfers_dir)
                        })
                        .or_else(|| {
                            wb.transferred_files
                                .iter()
                                .find_map(|f| f.remote_path.as_deref())
                                .and_then(crate::state::extract_remote_parent_dir)
                        });
                    let remote_dest_display = confirmed_remote_dir
                        .unwrap_or_else(|| "Desktop\\VersyxDesk Transfers".to_string());
                    let copy_dest_path = remote_dest_display.clone();

                    div()
                        .w_full()
                        .min_w_0()
                        .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                            this.stage_dropped_files(paths.paths(), cx);
                        }))
                        .drag_over::<gpui::ExternalPaths>(|style, _, _, _| {
                            style
                                .rounded(px(theme::RADIUS_MD))
                                .border_1()
                                .border_color(theme::signal_live())
                        })
                        .child(section_card(
                            i18n::t(
                                lang,
                                if is_native_session {
                                    MsgKey::SidebarCtrlFtTitleDirect
                                } else if rdp_drive_active {
                                    MsgKey::SidebarCtrlFtTitleRdp
                                } else {
                                    MsgKey::SidebarCtrlFtTitleLocal
                                },
                            ),
                            Some(
                                div()
                                    .flex_none()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(4.))
                                    .when(rdp_drive_active, |row| {
                                        let rdp_tip =
                                            i18n::t(lang, MsgKey::SidebarCtrlFtOpenRdpTip)
                                                .into_owned();
                                        row.child(
                                            div()
                                                .id("ctrl-open-rdp-share")
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .px(px(6.))
                                                .py(px(3.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .text_size(px(theme::TEXT_2XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_muted())
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::bg_hover())
                                                        .text_color(theme::text_white())
                                                })
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(rdp_tip.clone()).build(window, cx)
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_active_rdp_shared_folder(cx);
                                                }))
                                                .child(i18n::t(
                                                    lang,
                                                    MsgKey::SidebarCtrlFtOpenFolder,
                                                )),
                                        )
                                    })
                                    .when(v2_supported, |row| {
                                        let dl_tip =
                                            i18n::t(lang, MsgKey::SidebarCtrlFtDownloadsTip)
                                                .into_owned();
                                        row.child(
                                            div()
                                                .id("ctrl-open-downloads")
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .px(px(6.))
                                                .py(px(3.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .text_size(px(theme::TEXT_2XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_muted())
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::bg_hover())
                                                        .text_color(theme::text_white())
                                                })
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(dl_tip.clone()).build(window, cx)
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_downloads_folder(cx);
                                                }))
                                                .child(i18n::t(
                                                    lang,
                                                    MsgKey::SidebarCtrlFtDownloads,
                                                )),
                                        )
                                    })
                                    .when(
                                        is_native_session
                                            && is_connected
                                            && v2_supported
                                            && folder_sync_supported
                                            && active_info.is_none_or(|i| i.files_allowed),
                                        |row| {
                                            let folder_tip =
                                                i18n::t(lang, MsgKey::SidebarCtrlFtAddFolderTip)
                                                    .into_owned();
                                            row.child(
                                                div()
                                                    .id("ctrl-upload-folder")
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .px(px(7.))
                                                    .py(px(3.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .text_size(px(theme::TEXT_XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_secondary())
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(theme::bg_hover())
                                                            .text_color(theme::text_white())
                                                    })
                                                    .tooltip(move |window, cx| {
                                                        Tooltip::new(folder_tip.clone())
                                                            .build(window, cx)
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.pick_and_upload_folder_to_dir(
                                                            None, cx,
                                                        );
                                                    }))
                                                    .child(i18n::t(
                                                        lang,
                                                        MsgKey::SidebarCtrlFtAddFolder,
                                                    )),
                                            )
                                        },
                                    )
                                    .child({
                                        let upload_ok = has_session
                                            && active_info.is_none_or(|i| i.files_allowed);
                                        div()
                                            .id("ctrl-upload")
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .px(px(7.))
                                            .py(px(3.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(if upload_ok {
                                                theme::text_secondary()
                                            } else {
                                                theme::text_dim()
                                            })
                                            .when(upload_ok, |el| {
                                                el.cursor_pointer().hover(|s| {
                                                    s.bg(theme::bg_hover())
                                                        .text_color(theme::text_white())
                                                })
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.pick_and_upload_file(cx);
                                            }))
                                            .child(i18n::t(
                                                lang,
                                                if rdp_drive_active {
                                                    MsgKey::SidebarCtrlFtCopyFile
                                                } else {
                                                    MsgKey::SidebarCtrlFtUpload
                                                },
                                            ))
                                    })
                                    .into_any_element(),
                            ),
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .when(has_session, |col| {
                                    let rdp_unc_path = r"\\tsclient\VersyxDesk".to_string();
                                    let rdp_unc_copy = rdp_unc_path.clone();
                                    col.child(
                                        div()
                                            .px(px(8.))
                                            .py(px(6.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_input())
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
                                                    .gap(px(2.))
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .flex()
                                                            .flex_wrap()
                                                            .items_center()
                                                            .gap(px(6.))
                                                            .child(
                                                                div()
                                                                    .text_size(px(theme::TEXT_2XS))
                                                                    .text_color(theme::text_dim())
                                                                    .child(i18n::t(
                                                                        lang,
                                                                        if is_native_session {
                                                                            MsgKey::SidebarCtrlFtDestDirect
                                                                        } else if rdp_drive_active {
                                                                            MsgKey::SidebarCtrlFtDestRdp
                                                                        } else {
                                                                            MsgKey::SidebarCtrlFtDestLocal
                                                                        },
                                                                    )),
                                                            )
                                                            .when(rdp_drive_active, |r| {
                                                                r.child(
                                                                    div()
                                                                        .flex_none()
                                                                        .whitespace_nowrap()
                                                                        .px(px(5.))
                                                                        .py(px(1.))
                                                                        .rounded(px(
                                                                            theme::RADIUS_XS,
                                                                        ))
                                                                        .bg(if rdp_drive_ro {
                                                                            theme::amber_bg()
                                                                        } else {
                                                                            theme::signal_live_bg()
                                                                        })
                                                                        .border_1()
                                                                        .border_color(
                                                                            if rdp_drive_ro {
                                                                                theme::amber_border()
                                                                            } else {
                                                                                theme::signal_live_border()
                                                                            },
                                                                        )
                                                                        .font_family(
                                                                            theme::MONO_FONT,
                                                                        )
                                                                        .text_size(px(9.0))
                                                                        .text_color(
                                                                            if rdp_drive_ro {
                                                                                theme::amber_300()
                                                                            } else {
                                                                                theme::signal_live_text()
                                                                            },
                                                                        )
                                                                        .child(i18n::t(
                                                                            lang,
                                                                            if rdp_drive_ro {
                                                                                MsgKey::SidebarCtrlFtRdpRo
                                                                            } else {
                                                                                MsgKey::SidebarCtrlFtRdpRw
                                                                            },
                                                                        )),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .truncate()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(
                                                                if is_native_session
                                                                    || rdp_drive_active
                                                                {
                                                                    theme::signal_live_text()
                                                                } else {
                                                                    theme::text_secondary()
                                                                },
                                                            )
                                                            .child(if is_native_session {
                                                                remote_dest_display.clone()
                                                            } else if rdp_drive_active {
                                                                rdp_unc_path
                                                            } else {
                                                                "%LOCALAPPDATA%\\VersyxDesk\\transfers"
                                                                    .to_string()
                                                            }),
                                                    )
                                                    .when_some(
                                                        rdp_drive_active
                                                            .then_some(rdp_shared_dir.clone())
                                                            .flatten(),
                                                        |inner, local_dir| {
                                                            inner.child(
                                                                div()
                                                                    .w_full()
                                                                    .truncate()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(9.5))
                                                                    .text_color(theme::text_dim())
                                                                    .child(i18n::t_fmt(
                                                                        lang,
                                                                        MsgKey::SidebarCtrlFtLocalPath,
                                                                        &[("path", &local_dir)],
                                                                    )),
                                                            )
                                                        },
                                                    ),
                                            )
                                            .when(is_native_session || rdp_drive_active, |row| {
                                                let clip_val = if rdp_drive_active {
                                                    rdp_unc_copy
                                                } else {
                                                    copy_dest_path.clone()
                                                };
                                                row.child(
                                                    div()
                                                        .id("ctrl-copy-remote-dir")
                                                        .flex_none()
                                                        .p(px(4.))
                                                        .rounded_sm()
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::bg_white_06()))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.write_to_clipboard(
                                                                gpui::ClipboardItem::new_string(
                                                                    clip_val.clone(),
                                                                ),
                                                            );
                                                            this.show_toast(
                                                                i18n::t_fmt(
                                                                    this.resolved_language,
                                                                    MsgKey::SidebarCtrlFtCopiedPathToast,
                                                                    &[("path", &clip_val)],
                                                                ),
                                                                "info",
                                                                cx,
                                                            );
                                                        }))
                                                        .child(
                                                            Icon::new(IconName::Copy)
                                                                .size(px(12.))
                                                                .text_color(theme::text_muted()),
                                                        ),
                                                )
                                            }),
                                    )
                                    .when(is_rdp_session && !rdp_drive_active && is_connected, |col| {
                                        col.child(
                                            div()
                                                .px(px(8.))
                                                .py(px(6.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::bg_elevated())
                                                .border_1()
                                                .border_color(theme::border_subtle())
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_dim())
                                                .child(i18n::t(
                                                    lang,
                                                    MsgKey::SidebarCtrlFtRdpOffHint,
                                                )),
                                        )
                                    })
                                    .when(!rdp_drive_activity.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .px(px(8.))
                                                .py(px(6.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::bg_elevated())
                                                .border_1()
                                                .border_color(theme::border_subtle())
                                                .flex()
                                                .flex_col()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(9.5))
                                                        .text_color(theme::text_muted())
                                                        .child(i18n::t(
                                                            lang,
                                                            MsgKey::SidebarCtrlFtRdpActivityHdr,
                                                        )),
                                                )
                                                .children(
                                                    rdp_drive_activity
                                                        .iter()
                                                        .rev()
                                                        .take(6)
                                                        .map(|entry| {
                                                            let badge =
                                                                format_rdp_drive_action_badge_localized(
                                                                    &entry.action,
                                                                    lang,
                                                                );
                                                            let size_str = if entry.bytes > 0 {
                                                                format_update_bytes_localized(
                                                                    entry.bytes,
                                                                    lang,
                                                                )
                                                            } else {
                                                                String::new()
                                                            };
                                                            div()
                                                                .w_full()
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(6.))
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(9.5))
                                                                .child(
                                                                    div()
                                                                        .flex_none()
                                                                        .whitespace_nowrap()
                                                                        .px(px(4.))
                                                                        .py(px(0.5))
                                                                        .rounded(px(
                                                                            theme::RADIUS_XS,
                                                                        ))
                                                                        .bg(theme::bg_card())
                                                                        .text_color(
                                                                            theme::text_secondary(),
                                                                        )
                                                                        .child(badge),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .text_color(
                                                                            theme::text_primary(),
                                                                        )
                                                                        .child(entry.path.clone()),
                                                                )
                                                                .when(!size_str.is_empty(), |r| {
                                                                    r.child(
                                                                        div()
                                                                            .flex_none()
                                                                            .text_color(
                                                                                theme::text_dim(),
                                                                            )
                                                                            .child(size_str),
                                                                    )
                                                                })
                                                        }),
                                                ),
                                        )
                                    })
                                })
                                // Opt-in Remote File Browser launcher (Native v0.1.28+ Owner)
                                .when(
                                    is_native_session
                                        && is_connected
                                        && folder_sync_supported
                                        && is_owner_token,
                                    |col| {
                                        col.child(
                                            div()
                                                .id("ctrl-open-file-browser")
                                                .w_full()
                                                .px(px(9.))
                                                .py(px(6.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::bg_elevated())
                                                .border_1()
                                                .border_color(theme::border_subtle())
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.))
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::bg_hover())
                                                        .border_color(theme::border_strong())
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_remote_file_browser(window, cx);
                                                }))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .child(
                                                            Icon::new(VersyxIcon::Folder)
                                                                .size(px(13.))
                                                                .flex_none()
                                                                .text_color(if file_browser_allowed {
                                                                    theme::text_white()
                                                                } else {
                                                                    theme::text_muted()
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(px(theme::TEXT_XS))
                                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                                .text_color(theme::text_primary())
                                                                .child(i18n::t(
                                                                    lang,
                                                                    MsgKey::SidebarCtrlFtBrowseBtn,
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .whitespace_nowrap()
                                                        .px(px(5.))
                                                        .py(px(1.5))
                                                        .rounded(px(theme::RADIUS_XS))
                                                        .bg(if file_browser_allowed {
                                                            theme::signal_live_bg()
                                                        } else {
                                                            theme::bg_card()
                                                        })
                                                        .border_1()
                                                        .border_color(if file_browser_allowed {
                                                            theme::signal_live_border()
                                                        } else {
                                                            theme::border_subtle()
                                                        })
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(9.5))
                                                        .text_color(if file_browser_allowed {
                                                            theme::signal_live_text()
                                                        } else {
                                                            theme::text_dim()
                                                        })
                                                        .child(i18n::t(
                                                            lang,
                                                            if file_browser_allowed {
                                                                MsgKey::SidebarCtrlFtBadgeOpen
                                                            } else {
                                                                MsgKey::SidebarCtrlFtBadgeOptIn
                                                            },
                                                        )),
                                                ),
                                        )
                                    },
                                )
                                // Active & Recent Chunked Bidirectional Transfers (always prioritize
                                // in-flight & paused resumable transfers ahead of terminal rows).
                                .when(!wb.active_transfers.is_empty(), |col| {
                                    // Summarize distinct active/paused folder batches so operators can
                                    // track recursive folder progress and cancel the whole batch in 1 click.
                                    let mut active_batches: Vec<(String, String, FileTransferDirection, u32, u32)> =
                                        Vec::new();
                                    for t in &wb.active_transfers {
                                        if !(t.status.is_active() || t.status.is_paused()) {
                                            continue;
                                        }
                                        let Some(ref bid) = t.batch_id else {
                                            continue;
                                        };
                                        if active_batches.iter().any(|(id, ..)| id == bid) {
                                            continue;
                                        }
                                        let label = t.batch_label.clone().unwrap_or_else(|| {
                                            i18n::t(
                                                lang,
                                                MsgKey::SidebarCtrlFtFolderTransferFallback,
                                            )
                                            .into_owned()
                                        });
                                        let done = wb
                                            .active_transfers
                                            .iter()
                                            .filter(|x| x.batch_id.as_deref() == Some(bid.as_str()))
                                            .map(|x| x.batch_files_done)
                                            .max()
                                            .unwrap_or(t.batch_files_done);
                                        let total = t.batch_files_total.max(done);
                                        active_batches.push((
                                            bid.clone(),
                                            label,
                                            t.direction,
                                            done,
                                            total,
                                        ));
                                    }

                                    let transfer_summary = summarize_transfer_cards(
                                        &wb.active_transfers,
                                        MAX_VISIBLE_TRANSFER_CARDS,
                                    );
                                    let transfer_summary_label =
                                        transfer_summary.summary_label_localized(lang);
                                    let clear_label =
                                        transfer_summary.clear_button_label_localized(lang);
                                    let clear_tip =
                                        i18n::t(lang, MsgKey::SidebarCtrlFtClearFinishedTip)
                                            .into_owned();
                                    let prioritized_transfers = transfer_summary.visible;
                                    col.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(5.))
                                            .when_some(transfer_summary_label, |list, summary_lbl| {
                                                list.child(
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
                                                                .truncate()
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .text_color(theme::text_dim())
                                                                .child(summary_lbl),
                                                        )
                                                        .child(
                                                            div()
                                                                .id("ctrl-clear-finished-transfers")
                                                                .flex_none()
                                                                .whitespace_nowrap()
                                                                .px(px(6.))
                                                                .py(px(2.))
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                                .text_color(theme::text_muted())
                                                                .cursor_pointer()
                                                                .hover(|s| {
                                                                    s.bg(theme::bg_hover())
                                                                        .text_color(theme::text_white())
                                                                })
                                                                .tooltip(move |window, cx| {
                                                                    Tooltip::new(clear_tip.clone())
                                                                        .build(window, cx)
                                                                })
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.clear_finished_file_transfers(
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(clear_label),
                                                        ),
                                                )
                                            })
                                            .children(active_batches.into_iter().enumerate().map(
                                                |(bix, (bid, label, dir, done, total))| {
                                                    let dir_glyph =
                                                        if dir == FileTransferDirection::Upload {
                                                            "↑"
                                                        } else {
                                                            "↓"
                                                        };
                                                    let cancel_bid = bid.clone();
                                                    let done_s = i18n::format_integer(
                                                        lang.locale,
                                                        done as u64,
                                                    );
                                                    div()
                                                        .px(px(8.))
                                                        .py(px(5.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::sky_bg_dark())
                                                        .border_1()
                                                        .border_color(theme::sky_border())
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
                                                                    Icon::new(VersyxIcon::Folder)
                                                                        .size(px(12.))
                                                                        .flex_none()
                                                                        .text_color(theme::sky_300()),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .font_family(theme::MONO_FONT)
                                                                        .text_size(px(theme::TEXT_2XS))
                                                                        .text_color(theme::sky_200())
                                                                        .child(i18n::t_plural(
                                                                            lang,
                                                                            MsgKey::SidebarCtrlFtBatchProgress,
                                                                            total as u64,
                                                                            &[
                                                                                ("glyph", dir_glyph),
                                                                                ("label", &label),
                                                                                ("done", &done_s),
                                                                            ],
                                                                        )),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(("xfer-cancel-batch", bix))
                                                                .flex_none()
                                                                .whitespace_nowrap()
                                                                .px(px(6.))
                                                                .py(px(2.))
                                                                .rounded(px(theme::RADIUS_XS))
                                                                .bg(theme::rose_bg())
                                                                .border_1()
                                                                .border_color(theme::rose_border())
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                                .text_color(theme::rose_200())
                                                                .cursor_pointer()
                                                                .hover(|s| s.bg(theme::rose_500()))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.cancel_transfer_batch(
                                                                            cancel_bid.clone(),
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(i18n::t(
                                                                    lang,
                                                                    MsgKey::SidebarCtrlFtCancelBatch,
                                                                )),
                                                        )
                                                },
                                            ))
                                            .children(prioritized_transfers.into_iter().map(|t| {
                                                let tid = t.transfer_id;
                                                let is_active = t.status.is_active();
                                                let is_paused = t.status.is_paused();
                                                let can_manual_resume =
                                                    is_paused && t.can_resume && is_connected;
                                                let is_upload = t.direction == FileTransferDirection::Upload;
                                                let dir_glyph = if is_upload { "↑" } else { "↓" };
                                                let display_name = t
                                                    .relative_path
                                                    .as_deref()
                                                    .filter(|s| !s.is_empty())
                                                    .unwrap_or(&t.filename)
                                                    .to_string();
                                                let frac = if t.total_bytes > 0 {
                                                    (t.bytes_transferred as f64 / t.total_bytes as f64)
                                                        .clamp(0.0, 1.0) as f32
                                                } else if t.status == FileTransferState::Completed {
                                                    1.0
                                                } else {
                                                    0.0
                                                };
                                                let pct = (frac * 100.0).round() as u32;
                                                let speed_str = format_transfer_speed_localized(
                                                    t.speed_bytes_per_sec,
                                                    lang,
                                                );
                                                let status_line = match t.status {
                                                    FileTransferState::Pending => i18n::t(
                                                        lang,
                                                        MsgKey::SidebarCtrlFtStatusStarting,
                                                    )
                                                    .into_owned(),
                                                    FileTransferState::InProgress => {
                                                        if is_upload
                                                            && t.total_bytes > 0
                                                            && t.bytes_transferred >= t.total_bytes
                                                        {
                                                            i18n::t(
                                                                lang,
                                                                MsgKey::SidebarCtrlFtStatusVerifying,
                                                            )
                                                            .into_owned()
                                                        } else if speed_str.is_empty() {
                                                            format!(
                                                                "{} / {} ({pct}%)",
                                                                format_update_bytes_localized(
                                                                    t.bytes_transferred,
                                                                    lang
                                                                ),
                                                                format_update_bytes_localized(
                                                                    t.total_bytes,
                                                                    lang
                                                                ),
                                                            )
                                                        } else {
                                                            format!(
                                                                "{} / {} · {speed_str} · {pct}%",
                                                                format_update_bytes_localized(
                                                                    t.bytes_transferred,
                                                                    lang
                                                                ),
                                                                format_update_bytes_localized(
                                                                    t.total_bytes,
                                                                    lang
                                                                ),
                                                            )
                                                        }
                                                    }
                                                    FileTransferState::Paused => {
                                                        let detail = t.error.clone().unwrap_or_else(|| {
                                                            i18n::t(
                                                                lang,
                                                                if is_connected {
                                                                    MsgKey::SidebarCtrlFtStatusPausedReady
                                                                } else {
                                                                    MsgKey::SidebarCtrlFtStatusPausedReconnect
                                                                },
                                                            )
                                                            .into_owned()
                                                        });
                                                        format!(
                                                            "{} / {} ({pct}%) · {detail}",
                                                            format_update_bytes_localized(
                                                                t.bytes_transferred,
                                                                lang
                                                            ),
                                                            format_update_bytes_localized(
                                                                t.total_bytes,
                                                                lang
                                                            ),
                                                        )
                                                    }
                                                    FileTransferState::Completed => {
                                                        let sz = format_update_bytes_localized(
                                                            t.total_bytes,
                                                            lang,
                                                        );
                                                        i18n::t_fmt(
                                                            lang,
                                                            if is_upload {
                                                                MsgKey::SidebarCtrlFtStatusUploaded
                                                            } else {
                                                                MsgKey::SidebarCtrlFtStatusSaved
                                                            },
                                                            &[("size", &sz)],
                                                        )
                                                    }
                                                    FileTransferState::Cancelled => {
                                                        t.error.clone().unwrap_or_else(|| {
                                                            i18n::t(
                                                                lang,
                                                                MsgKey::SidebarCtrlFtStatusCancelled,
                                                            )
                                                            .into_owned()
                                                        })
                                                    }
                                                    FileTransferState::Failed => {
                                                        t.error.clone().unwrap_or_else(|| {
                                                            i18n::t(
                                                                lang,
                                                                MsgKey::SidebarCtrlFtStatusFailed,
                                                            )
                                                            .into_owned()
                                                        })
                                                    }
                                                };
                                                let open_local = transfer_open_local_path(t);
                                                let can_dismiss = is_transfer_dismissible(t.status);
                                                let cancel_tip = i18n::t(
                                                    lang,
                                                    if is_paused {
                                                        MsgKey::SidebarCtrlFtCancelPausedTip
                                                    } else {
                                                        MsgKey::SidebarCtrlFtCancelTip
                                                    },
                                                )
                                                .into_owned();
                                                let dismiss_tip =
                                                    i18n::t(lang, MsgKey::SidebarCtrlFtDismissTip)
                                                        .into_owned();
                                                let bar_color = match t.status {
                                                    FileTransferState::Completed => theme::signal_live(),
                                                    FileTransferState::Paused => theme::amber_400(),
                                                    FileTransferState::Failed => theme::rose_300(),
                                                    FileTransferState::Cancelled => theme::text_muted(),
                                                    _ => theme::sky_200(),
                                                };
                                                let text_accent = match t.status {
                                                    FileTransferState::Completed => theme::signal_live_text(),
                                                    FileTransferState::Paused => theme::amber_200(),
                                                    FileTransferState::Failed => theme::rose_300(),
                                                    FileTransferState::Cancelled => theme::text_muted(),
                                                    _ => theme::text_secondary(),
                                                };
                                                let resumed_badge = (t.resumed_from_bytes > 0).then(|| {
                                                    let sz = format_update_bytes_localized(
                                                        t.resumed_from_bytes,
                                                        lang,
                                                    );
                                                    i18n::t_fmt(
                                                        lang,
                                                        MsgKey::SidebarCtrlFtResumedFrom,
                                                        &[("size", &sz)],
                                                    )
                                                });
                                                div()
                                                    .px(px(8.))
                                                    .py(px(6.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::bg_input())
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(4.))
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
                                                                    .gap(px(5.))
                                                                    .child(
                                                                        div()
                                                                            .flex_none()
                                                                            .font_family(theme::MONO_FONT)
                                                                            .text_size(px(theme::TEXT_XS))
                                                                            .font_weight(gpui::FontWeight::BOLD)
                                                                            .text_color(text_accent)
                                                                            .child(dir_glyph),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .flex_1()
                                                                            .min_w_0()
                                                                            .truncate()
                                                                            .font_family(theme::MONO_FONT)
                                                                            .text_size(px(theme::TEXT_XS))
                                                                            .text_color(theme::text_primary())
                                                                            .child(display_name),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_none()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(4.))
                                                                    .when(can_manual_resume, |row| {
                                                                        row.child(
                                                                            div()
                                                                                .id(("xfer-resume", tid as usize))
                                                                                .whitespace_nowrap()
                                                                                .px(px(6.))
                                                                                .py(px(2.))
                                                                                .rounded_sm()
                                                                                .bg(theme::amber_bg())
                                                                                .border_1()
                                                                                .border_color(theme::amber_border())
                                                                                .text_size(px(theme::TEXT_2XS))
                                                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                                                .text_color(theme::amber_200())
                                                                                .cursor_pointer()
                                                                                .hover(|s| s.bg(theme::amber_hover_bg()))
                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                    this.resume_file_transfer(tid, cx);
                                                                                }))
                                                                                .child(i18n::t(
                                                                                    lang,
                                                                                    MsgKey::SidebarCtrlFtResume,
                                                                                )),
                                                                        )
                                                                    })
                                                                    .when(is_active || is_paused, |row| {
                                                                        row.child(
                                                                            div()
                                                                                .id(("xfer-cancel", tid as usize))
                                                                                .p(px(3.))
                                                                                .rounded_sm()
                                                                                .cursor_pointer()
                                                                                .hover(|s| s.bg(theme::rose_bg()))
                                                                                .tooltip(move |window, cx| {
                                                                                    Tooltip::new(cancel_tip.clone())
                                                                                        .build(window, cx)
                                                                                })
                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                    this.cancel_file_transfer(tid, cx);
                                                                                }))
                                                                                .child(
                                                                                    Icon::new(IconName::Close)
                                                                                        .size(px(11.))
                                                                                        .text_color(theme::rose_300()),
                                                                                ),
                                                                        )
                                                                    })
                                                                    .when_some(open_local, |row, local_p| {
                                                                        row.child(
                                                                            div()
                                                                                .id(("xfer-open", tid as usize))
                                                                                .flex_none()
                                                                                .whitespace_nowrap()
                                                                                .px(px(6.))
                                                                                .py(px(2.))
                                                                                .rounded_sm()
                                                                                .bg(theme::bg_pill())
                                                                                .text_size(px(theme::TEXT_2XS))
                                                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                                                .text_color(theme::text_primary())
                                                                                .cursor_pointer()
                                                                                .hover(|s| s.bg(theme::bg_hover()))
                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                    this.open_local_path_in_explorer(
                                                                                        std::path::PathBuf::from(local_p.clone()),
                                                                                        true,
                                                                                        cx,
                                                                                    );
                                                                                }))
                                                                                .child(i18n::t(
                                                                                    lang,
                                                                                    MsgKey::SidebarCtrlFtOpenFolder,
                                                                                )),
                                                                        )
                                                                    })
                                                                    .when(can_dismiss, |row| {
                                                                        row.child(
                                                                            div()
                                                                                .id(("xfer-dismiss", tid as usize))
                                                                                .p(px(3.))
                                                                                .rounded_sm()
                                                                                .cursor_pointer()
                                                                                .hover(|s| s.bg(theme::bg_hover()))
                                                                                .tooltip(move |window, cx| {
                                                                                    Tooltip::new(dismiss_tip.clone())
                                                                                        .build(window, cx)
                                                                                })
                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                    this.dismiss_file_transfer(tid, cx);
                                                                                }))
                                                                                .child(
                                                                                    Icon::new(IconName::Close)
                                                                                        .size(px(11.))
                                                                                        .text_color(theme::text_muted()),
                                                                                ),
                                                                        )
                                                                    }),
                                                            ),
                                                    )
                                                    .when(
                                                        is_active
                                                            || is_paused
                                                            || t.status == FileTransferState::Completed,
                                                        |card| {
                                                            card.child(
                                                                div()
                                                                    .w_full()
                                                                    .h(px(3.))
                                                                    .rounded(px(2.))
                                                                    .bg(theme::bg_white_06())
                                                                    .overflow_hidden()
                                                                    .child(
                                                                        div()
                                                                            .h_full()
                                                                            .w(relative(frac))
                                                                            .rounded(px(2.))
                                                                            .bg(bar_color),
                                                                    ),
                                                            )
                                                        },
                                                    )
                                                    .when_some(resumed_badge, |card, badge| {
                                                        card.child(
                                                            div()
                                                                .w_full()
                                                                .truncate()
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(9.5))
                                                                .text_color(theme::sky_300())
                                                                .child(badge),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .truncate()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(text_accent)
                                                            .child(status_line),
                                                    )
                                            })),
                                    )
                                })
                                // Remote Transfers Browser (Host -> Client Pull, Native v2)
                                .when(is_native_session && is_connected && v2_supported, |col| {
                                    let rf_count_str = i18n::format_integer(
                                        lang.locale,
                                        wb.remote_files.len() as u64,
                                    );
                                    col.child(
                                        div()
                                            .pt(px(4.))
                                            .border_t_1()
                                            .border_color(theme::border_subtle())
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
                                                            .flex_1()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(theme::text_muted())
                                                            .child(if wb.remote_files.is_empty() {
                                                                i18n::t(
                                                                    lang,
                                                                    MsgKey::SidebarCtrlFtRemoteHdrEmpty,
                                                                )
                                                                .into_owned()
                                                            } else {
                                                                i18n::t_fmt(
                                                                    lang,
                                                                    MsgKey::SidebarCtrlFtRemoteHdrCount,
                                                                    &[("count", &rf_count_str)],
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("ctrl-refresh-remote-files")
                                                            .flex_none()
                                                            .whitespace_nowrap()
                                                            .px(px(6.))
                                                            .py(px(2.))
                                                            .rounded(px(theme::RADIUS_SM))
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(theme::text_secondary())
                                                            .cursor_pointer()
                                                            .hover(|s| {
                                                                s.bg(theme::bg_hover())
                                                                    .text_color(theme::text_white())
                                                            })
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.refresh_remote_files_async(cx);
                                                            }))
                                                            .child(i18n::t(
                                                                lang,
                                                                if wb.remote_files_loading {
                                                                    MsgKey::SidebarCtrlFtRefreshing
                                                                } else {
                                                                    MsgKey::CommonRefresh
                                                                },
                                                            )),
                                                    ),
                                            )
                                            .when_some(wb.remote_files_error.clone(), |inner, err| {
                                                inner.child(
                                                    div()
                                                        .w_full()
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .text_color(theme::amber_300())
                                                        .child(err),
                                                )
                                            })
                                            .when(
                                                wb.remote_files_error.is_none()
                                                    && wb.remote_files.is_empty(),
                                                |inner| {
                                                    inner.child(
                                                        div()
                                                            .w_full()
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(theme::text_dim())
                                                            .child(i18n::t(
                                                                lang,
                                                                if wb.remote_files_loading {
                                                                    MsgKey::SidebarCtrlFtRemoteLoading
                                                                } else {
                                                                    MsgKey::SidebarCtrlFtRemoteEmptyHint
                                                                },
                                                            )),
                                                    )
                                                },
                                            )
                                            .children(
                                                wb.remote_files
                                                    .iter()
                                                    .take(if wb.remote_files_expanded { 50 } else { 12 })
                                                    .enumerate()
                                                    .map(
                                                |(ix, rf)| {
                                                    let pull_name = rf.name.clone();
                                                    div()
                                                        .px(px(8.))
                                                        .py(px(5.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::bg_input())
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
                                                                        .text_size(px(theme::TEXT_XS))
                                                                        .text_color(theme::text_primary())
                                                                        .child(rf.name.clone()),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .font_family(theme::MONO_FONT)
                                                                        .text_size(px(theme::TEXT_2XS))
                                                                        .text_color(theme::text_dim())
                                                                        .child(
                                                                            format_update_bytes_localized(
                                                                                rf.size,
                                                                                lang,
                                                                            ),
                                                                        ),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(("remote-pull", ix))
                                                                .flex_none()
                                                                .whitespace_nowrap()
                                                                .px(px(7.))
                                                                .py(px(3.))
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(theme::btn_elevated_bg())
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                                .text_color(theme::text_white())
                                                                .cursor_pointer()
                                                                .hover(|s| {
                                                                    s.bg(theme::btn_elevated_hover())
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.pull_remote_file(
                                                                            pull_name.clone(),
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(i18n::t(
                                                                    lang,
                                                                    MsgKey::FilesPull,
                                                                )),
                                                        )
                                                },
                                            ))
                                            .when(wb.remote_files.len() > 12, |inner| {
                                                let expanded = wb.remote_files_expanded;
                                                let extra = wb.remote_files.len() - 12;
                                                let shown_cap = wb.remote_files.len().min(50);
                                                let more_lbl = if expanded {
                                                    if wb.remote_files.len() > 50 {
                                                        let shown_s = i18n::format_integer(
                                                            lang.locale,
                                                            shown_cap as u64,
                                                        );
                                                        let tot_s = i18n::format_integer(
                                                            lang.locale,
                                                            wb.remote_files.len() as u64,
                                                        );
                                                        i18n::t_fmt(
                                                            lang,
                                                            MsgKey::SidebarCtrlFtShowingCap,
                                                            &[
                                                                ("shown", &shown_s),
                                                                ("total", &tot_s),
                                                            ],
                                                        )
                                                    } else {
                                                        i18n::t(
                                                            lang,
                                                            MsgKey::SidebarCtrlFtShowFewer,
                                                        )
                                                        .into_owned()
                                                    }
                                                } else {
                                                    i18n::t_plural(
                                                        lang,
                                                        MsgKey::SidebarCtrlFtShowMore,
                                                        extra as u64,
                                                        &[],
                                                    )
                                                };
                                                inner.child(
                                                    div()
                                                        .id("ctrl-toggle-remote-files-more")
                                                        .w_full()
                                                        .py(px(2.))
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_muted())
                                                        .cursor_pointer()
                                                        .hover(|s| s.text_color(theme::text_primary()))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.remote_files_expanded =
                                                                !this.remote_files_expanded;
                                                            cx.notify();
                                                        }))
                                                        .child(more_lbl),
                                                )
                                            }),
                                    )
                                })
                                .when(is_native_session && is_connected && !v2_supported, |col| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_dim())
                                            .child(i18n::t(
                                                lang,
                                                MsgKey::SidebarCtrlFtUpgradeV2Hint,
                                            )),
                                    )
                                })
                                .when(
                                    wb.transferred_files.is_empty()
                                        && wb.active_transfers.is_empty()
                                        && !(rdp_drive_active && !rdp_drive_activity.is_empty()),
                                    |col| {
                                        col.child(
                                            div()
                                                .text_size(px(theme::TEXT_XS))
                                                .text_color(theme::text_dim())
                                                .child(if has_session {
                                                    let key = if rdp_drive_active {
                                                        MsgKey::SidebarCtrlFtDropRdp
                                                    } else if v2_supported && folder_sync_supported
                                                    {
                                                        MsgKey::SidebarCtrlFtDropFolder
                                                    } else {
                                                        MsgKey::SidebarCtrlFtDropFile
                                                    };
                                                    i18n::t_fmt(
                                                        lang,
                                                        key,
                                                        &[("max", &max_file_label)],
                                                    )
                                                } else {
                                                    i18n::t(
                                                        lang,
                                                        MsgKey::SidebarCtrlFtDropDisconnected,
                                                    )
                                                    .into_owned()
                                                }),
                                        )
                                    },
                                )
                                .children(wb.transferred_files.iter().enumerate().map(|(ix, f)| {
                                    let fname = f.name.clone();
                                    let remote_path_opt = f.remote_path.clone();
                                    let copy_file_path = remote_path_opt.clone().unwrap_or_else(|| {
                                        format!("{}\\{}", remote_dest_display, f.name)
                                    });
                                    div()
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_input())
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .min_w_0()
                                                .child(
                                                    Icon::new(if is_native_session && remote_path_opt.is_some() {
                                                        IconName::CircleCheck
                                                    } else {
                                                        IconName::File
                                                    })
                                                    .size(px(12.))
                                                    .flex_none()
                                                    .text_color(if is_native_session && remote_path_opt.is_some() {
                                                        theme::signal_live_text()
                                                    } else {
                                                        theme::text_muted()
                                                    }),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(1.))
                                                        .child(
                                                            div()
                                                                .truncate()
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(theme::TEXT_XS))
                                                                .text_color(theme::text_primary())
                                                                .child(f.name.clone()),
                                                        )
                                                        .when(is_native_session, |col| {
                                                            col.child(
                                                                div()
                                                                    .truncate()
                                                                    .text_size(px(theme::TEXT_2XS))
                                                                    .text_color(if remote_path_opt.is_some() {
                                                                        theme::signal_live_text()
                                                                    } else {
                                                                        theme::text_dim()
                                                                    })
                                                                    .child(match remote_path_opt.as_deref() {
                                                                        Some(rp) => i18n::t_fmt(
                                                                            lang,
                                                                            MsgKey::SidebarCtrlFtDelivered,
                                                                            &[("path", rp)],
                                                                        ),
                                                                        None => i18n::t(
                                                                            lang,
                                                                            MsgKey::SidebarCtrlFtInTransfersDir,
                                                                        )
                                                                        .into_owned(),
                                                                    }),
                                                            )
                                                        }),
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
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .text_color(theme::text_dim())
                                                        .child(format!(
                                                            "{} KB",
                                                            i18n::format_integer(
                                                                lang.locale,
                                                                f.size.div_ceil(1024),
                                                            )
                                                        )),
                                                )
                                                .when(is_native_session, |row| {
                                                    row.child(
                                                        div()
                                                            .id(("file-copy", ix))
                                                            .p(px(3.))
                                                            .rounded_sm()
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(theme::bg_white_06()))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                cx.write_to_clipboard(
                                                                    gpui::ClipboardItem::new_string(
                                                                        copy_file_path.clone(),
                                                                    ),
                                                                );
                                                                this.show_toast(
                                                                    i18n::t(
                                                                        this.resolved_language,
                                                                        MsgKey::SidebarCtrlFtCopiedRemotePathToast,
                                                                    )
                                                                    .into_owned(),
                                                                    "info",
                                                                    cx,
                                                                );
                                                            }))
                                                            .child(
                                                                Icon::new(IconName::Copy)
                                                                    .size(px(11.))
                                                                    .text_color(theme::text_muted()),
                                                            ),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .id(("file-del", ix))
                                                        .p(px(3.))
                                                        .rounded_sm()
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::rose_bg()))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.delete_transferred_file(
                                                                fname.clone(),
                                                                cx,
                                                            );
                                                        }))
                                                        .child(
                                                            Icon::new(IconName::Close)
                                                                .size(px(11.))
                                                                .text_color(theme::rose_300()),
                                                        ),
                                                ),
                                        )
                                })),
                        ))
                })
                // ---------------- 3a. DISPLAY & RESOLUTION (NATIVE ONLY) ----------------
                .when_some(display_resize_ui_state(active_info), |col, disp_state| {
                    let active_sid = active_info.as_ref().map(|i| i.id.clone());
                    let active_mon_idx = active_info
                        .as_ref()
                        .map(|i| i.active_monitor_index)
                        .unwrap_or(0);
                    let active_w = active_info.as_ref().map(|i| i.width).unwrap_or(0);
                    let active_h = active_info.as_ref().map(|i| i.height).unwrap_or(0);
                    let headless = active_info
                        .as_ref()
                        .and_then(|i| i.headless_display.clone());
                    let vdd_active = headless
                        .as_ref()
                        .is_some_and(|h| h.virtual_monitor_active);
                    let vdd_name = headless
                        .as_ref()
                        .and_then(|h| h.vdd_name.clone())
                        .unwrap_or_else(|| {
                            i18n::t(lang, MsgKey::SidebarCtrlDispVddFallback).into_owned()
                        });
                    let cached = active_sid
                        .as_ref()
                        .and_then(|sid| wb.display_modes_cache.get(&(sid.clone(), active_mon_idx)));
                    let loading_modes = active_sid
                        .as_ref()
                        .is_some_and(|sid| wb.display_modes_loading.contains(&(sid.clone(), active_mon_idx)));
                    let in_flight = active_sid
                        .as_deref()
                        .is_some_and(|sid| wb.is_display_mode_in_flight_for(sid));
                    let modified = active_info.as_ref().is_some_and(|i| i.display_mode_modified)
                        || cached.is_some_and(|c| c.modified);
                    let cur_mode = cached.and_then(|c| c.current_mode);
                    let cur_dpi = cached.and_then(|c| c.current_dpi_scale_pct);
                    let supported_modes = cached
                        .map(|c| c.supported_modes.clone())
                        .unwrap_or_default();

                    let (badge_key, badge_bg, badge_fg) = match disp_state {
                        DisplayResizeUiState::Ready => (
                            MsgKey::SidebarCtrlBadgeEnabled,
                            theme::signal_live_bg(),
                            theme::signal_live_text(),
                        ),
                        DisplayResizeUiState::DisabledOnHost => (
                            MsgKey::SidebarCtrlBadgeDisabledHost,
                            theme::amber_bg(),
                            theme::amber_300(),
                        ),
                        DisplayResizeUiState::LegacyHost => (
                            MsgKey::SidebarCtrlBadgeLegacyHost,
                            theme::bg_pill(),
                            theme::text_muted(),
                        ),
                        DisplayResizeUiState::Disconnected => (
                            MsgKey::CommonDisconnected,
                            theme::bg_pill(),
                            theme::text_dim(),
                        ),
                    };

                    let header_badges = div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .when(vdd_active, |row| {
                            let tip_text = i18n::t_fmt(
                                lang,
                                MsgKey::SidebarCtrlDispVddTip,
                                &[("name", &vdd_name)],
                            );
                            row.child(
                                div()
                                    .id("ctrl-vdd-badge")
                                    .whitespace_nowrap()
                                    .px(px(5.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::sky_bg())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::sky_300())
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tip_text.clone()).build(window, cx)
                                    })
                                    .child("VDD"),
                            )
                        })
                        .child(
                            div()
                                .whitespace_nowrap()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(badge_bg)
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(badge_fg)
                                .child(i18n::t(lang, badge_key)),
                        )
                        .into_any_element();

                    col.child(section_card(
                        i18n::t(lang, MsgKey::SidebarCtrlDispTitle),
                        Some(header_badges),
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .when(disp_state == DisplayResizeUiState::Disconnected, |inner| {
                                inner.child(
                                    div()
                                        .w_full()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlDispDiscHint)),
                                )
                            })
                            .when(disp_state == DisplayResizeUiState::LegacyHost, |inner| {
                                inner.child(
                                    div()
                                        .w_full()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlDispLegacyHint)),
                                )
                            })
                            .when(disp_state == DisplayResizeUiState::DisabledOnHost, |inner| {
                                inner
                                    .child(
                                        div()
                                            .w_full()
                                            .px(px(8.))
                                            .py(px(6.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::amber_bg())
                                            .border_1()
                                            .border_color(theme::amber_border())
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::amber_300())
                                            .child(i18n::t(
                                                lang,
                                                MsgKey::SidebarCtrlDisplayOptInGuidance,
                                            )),
                                    )
                                    .when(vdd_active, |box_col| {
                                        box_col.child(
                                            div()
                                                .w_full()
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::sky_300())
                                                .child(i18n::t_fmt(
                                                    lang,
                                                    MsgKey::SidebarCtrlDispVddDetected,
                                                    &[("name", &vdd_name)],
                                                )),
                                        )
                                    })
                            })
                            .when(disp_state == DisplayResizeUiState::Ready, |inner| {
                                let mode_summary = match (cur_mode, cur_dpi) {
                                    (Some(m), Some(dpi)) => {
                                        format!("{}×{} · {} Hz · {dpi}% DPI", m.width, m.height, m.refresh_hz)
                                    }
                                    (Some(m), None) => {
                                        format!("{}×{} · {} Hz", m.width, m.height, m.refresh_hz)
                                    }
                                    (None, Some(dpi)) if active_w > 0 && active_h > 0 => {
                                        format!("{active_w}×{active_h} · {dpi}% DPI")
                                    }
                                    (None, None) if active_w > 0 && active_h > 0 => {
                                        format!("{active_w}×{active_h}")
                                    }
                                    _ => i18n::t(lang, MsgKey::SidebarCtrlDispActiveFallback)
                                        .into_owned(),
                                };
                                let preset_modes =
                                    select_display_mode_presets(&supported_modes, cur_mode, 8);
                                inner
                                    // Status & refresh row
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
                                                    .truncate()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_secondary())
                                                    .child(mode_summary),
                                            )
                                            .child(
                                                div()
                                                    .id("ctrl-disp-refresh")
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .h(px(22.))
                                                    .px(px(6.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::bg_pill())
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(if loading_modes {
                                                        theme::text_dim()
                                                    } else {
                                                        theme::text_secondary()
                                                    })
                                                    .when(!loading_modes && !in_flight, |btn| {
                                                        btn.cursor_pointer()
                                                            .hover(|s| {
                                                                s.bg(theme::bg_pill_hover())
                                                                    .text_color(theme::text_white())
                                                            })
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.refresh_remote_display_modes(cx);
                                                            }))
                                                    })
                                                    .child(if loading_modes {
                                                        "…".to_string()
                                                    } else {
                                                        i18n::t(lang, MsgKey::CommonRefresh)
                                                            .into_owned()
                                                    }),
                                            ),
                                    )
                                    // Match Window + Restore Original buttons
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .id("ctrl-disp-match-window")
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(px(28.))
                                                    .px(px(8.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::btn_elevated_bg())
                                                    .border_1()
                                                    .border_color(theme::border_strong())
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(if in_flight {
                                                        theme::text_dim()
                                                    } else {
                                                        theme::text_white()
                                                    })
                                                    .when(!in_flight, |btn| {
                                                        btn.cursor_pointer()
                                                            .hover(|s| s.bg(theme::btn_elevated_hover()))
                                                            .on_click(cx.listener(|this, _, window, cx| {
                                                                this.match_viewport_display_resolution(
                                                                    window, cx,
                                                                );
                                                            }))
                                                    })
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .child(i18n::t(
                                                                lang,
                                                                if in_flight {
                                                                    MsgKey::SidebarCtrlDispApplying
                                                                } else {
                                                                    MsgKey::SidebarCtrlDispMatchWindow
                                                                },
                                                            )),
                                                    ),
                                            )
                                            .when(modified, |row| {
                                                row.child(
                                                    div()
                                                        .id("ctrl-disp-restore")
                                                        .flex_none()
                                                        .whitespace_nowrap()
                                                        .h(px(28.))
                                                        .px(px(9.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::amber_bg())
                                                        .border_1()
                                                        .border_color(theme::amber_border())
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(theme::TEXT_XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(if in_flight {
                                                            theme::text_dim()
                                                        } else {
                                                            theme::amber_300()
                                                        })
                                                        .when(!in_flight, |btn| {
                                                            btn.cursor_pointer()
                                                                .hover(|s| {
                                                                    s.bg(rgba(0xf59e0b36))
                                                                        .text_color(theme::amber_200())
                                                                })
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.restore_remote_display_mode(cx);
                                                                }))
                                                        })
                                                        .child(i18n::t(
                                                            lang,
                                                            MsgKey::SidebarCtrlDispRestore,
                                                        )),
                                                )
                                            }),
                                    )
                                    // Resolution presets strip
                                    .when(!preset_modes.is_empty(), |box_col| {
                                        box_col.child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(4.))
                                                .children(preset_modes.into_iter().enumerate().map(
                                                    |(ix, mode)| {
                                                        let is_cur = cur_mode
                                                            .map(|c| {
                                                                c.width == mode.width
                                                                    && c.height == mode.height
                                                            })
                                                            .unwrap_or(
                                                                active_w == mode.width
                                                                    && active_h == mode.height,
                                                            );
                                                        div()
                                                            .id(("ctrl-disp-mode", ix))
                                                            .px(px(7.))
                                                            .py(px(3.))
                                                            .rounded(px(theme::RADIUS_SM))
                                                            .bg(if is_cur {
                                                                theme::bg_tab_active()
                                                            } else {
                                                                theme::bg_input()
                                                            })
                                                            .border_1()
                                                            .border_color(if is_cur {
                                                                theme::border_strong()
                                                            } else {
                                                                theme::border_hairline()
                                                            })
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(if is_cur {
                                                                theme::text_white()
                                                            } else if in_flight {
                                                                theme::text_dim()
                                                            } else {
                                                                theme::text_secondary()
                                                            })
                                                            .when(!in_flight && !is_cur, |pill| {
                                                                pill.cursor_pointer()
                                                                    .hover(|s| {
                                                                        s.bg(theme::bg_pill_hover())
                                                                            .text_color(
                                                                                theme::text_white(),
                                                                            )
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.apply_remote_display_mode(
                                                                                mode.width,
                                                                                mode.height,
                                                                                Some(mode.refresh_hz),
                                                                                None,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                            })
                                                            .child(format!(
                                                                "{}×{}",
                                                                mode.width, mode.height
                                                            ))
                                                    },
                                                )),
                                        )
                                    })
                                    // DPI scale preset buttons (100% - 200%)
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::text_dim())
                                                    .child("DPI"),
                                            )
                                            .children(
                                                SUPPORTED_DPI_SCALE_PRESETS
                                                    .into_iter()
                                                    .enumerate()
                                                    .map(|(ix, dpi)| {
                                                        let is_cur = cur_dpi == Some(dpi);
                                                        div()
                                                            .id(("ctrl-disp-dpi", ix))
                                                            .flex_1()
                                                            .min_w_0()
                                                            .h(px(22.))
                                                            .rounded(px(theme::RADIUS_XS))
                                                            .bg(if is_cur {
                                                                theme::bg_tab_active()
                                                            } else {
                                                                theme::bg_input()
                                                            })
                                                            .border_1()
                                                            .border_color(if is_cur {
                                                                theme::border_strong()
                                                            } else {
                                                                theme::border_hairline()
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(if is_cur {
                                                                theme::text_white()
                                                            } else if in_flight {
                                                                theme::text_dim()
                                                            } else {
                                                                theme::text_secondary()
                                                            })
                                                            .when(!in_flight && !is_cur, |btn| {
                                                                btn.cursor_pointer()
                                                                    .hover(|s| {
                                                                        s.bg(theme::bg_pill_hover())
                                                                            .text_color(
                                                                                theme::text_white(),
                                                                            )
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.apply_remote_dpi_scale(
                                                                                dpi, cx,
                                                                            );
                                                                        },
                                                                    ))
                                                            })
                                                            .child(format!("{dpi}%"))
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_dim())
                                            .child(i18n::t(lang, MsgKey::SidebarCtrlDispFoot)),
                                    )
                            }),
                    ))
                })
                // ---------------- 3a2. PRIVACY CURTAIN (NATIVE ONLY) ----------------
                .when_some(privacy_curtain_ui_state(active_info), |col, curtain_state| {
                    let is_active = active_info.is_some_and(|i| i.privacy_curtain_active);
                    let local_locked =
                        active_info.is_some_and(|i| i.privacy_curtain_local_input_locked);
                    let lock_checked = if is_active {
                        local_locked
                    } else {
                        wb.active_privacy_curtain_lock_local_input()
                    };
                    let (badge_key, badge_bg, badge_fg) = match curtain_state {
                        PrivacyCurtainUiState::Ready if is_active => (
                            MsgKey::SidebarCtrlCurtainBadgeActive,
                            theme::amber_bg(),
                            theme::amber_300(),
                        ),
                        PrivacyCurtainUiState::Ready => (
                            MsgKey::SidebarCtrlBadgeEnabled,
                            theme::signal_live_bg(),
                            theme::signal_live_text(),
                        ),
                        PrivacyCurtainUiState::DisabledOnHost => (
                            MsgKey::SidebarCtrlBadgeDisabledHost,
                            theme::amber_bg(),
                            theme::amber_300(),
                        ),
                        PrivacyCurtainUiState::LegacyHost => (
                            MsgKey::SidebarCtrlBadgeLegacyHost,
                            theme::bg_pill(),
                            theme::text_muted(),
                        ),
                        PrivacyCurtainUiState::Disconnected => (
                            MsgKey::CommonDisconnected,
                            theme::bg_pill(),
                            theme::text_dim(),
                        ),
                    };
                    col.child(section_card(
                        i18n::t(lang, MsgKey::SidebarCtrlCurtainTitle),
                        Some(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(badge_bg)
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(badge_fg)
                                .child(i18n::t(lang, badge_key))
                                .into_any_element(),
                        ),
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .when(curtain_state == PrivacyCurtainUiState::Disconnected, |inner| {
                                inner.child(
                                    div()
                                        .w_full()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlCurtainDiscHint)),
                                )
                            })
                            .when(curtain_state == PrivacyCurtainUiState::LegacyHost, |inner| {
                                inner.child(
                                    div()
                                        .w_full()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlCurtainLegacyHint)),
                                )
                            })
                            .when(curtain_state == PrivacyCurtainUiState::DisabledOnHost, |inner| {
                                inner.child(
                                    div()
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::amber_bg())
                                        .border_1()
                                        .border_color(theme::amber_border())
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::amber_300())
                                        .child(i18n::t(
                                            lang,
                                            MsgKey::SidebarCtrlCurtainOptInGuidance,
                                        )),
                                )
                            })
                            .when(curtain_state == PrivacyCurtainUiState::Ready, |inner| {
                                inner
                                    .child(
                                        div()
                                            .id("ctrl-curtain-toggle")
                                            .w_full()
                                            .h(px(28.))
                                            .px(px(10.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if is_active {
                                                theme::amber_bg()
                                            } else {
                                                theme::btn_elevated_bg()
                                            })
                                            .border_1()
                                            .border_color(if is_active {
                                                theme::amber_border()
                                            } else {
                                                theme::border_strong()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(if is_active {
                                                theme::amber_300()
                                            } else {
                                                theme::text_white()
                                            })
                                            .cursor_pointer()
                                            .hover(|s| {
                                                if is_active {
                                                    s.bg(rgba(0xf59e0b36))
                                                        .text_color(theme::amber_200())
                                                } else {
                                                    s.bg(theme::btn_elevated_hover())
                                                }
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_privacy_curtain(cx);
                                            }))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .child(i18n::t(
                                                        lang,
                                                        if is_active {
                                                            MsgKey::SidebarCtrlCurtainDisable
                                                        } else {
                                                            MsgKey::SidebarCtrlCurtainEnable
                                                        },
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .child(
                                                Checkbox::new("ctrl-curtain-lock-input")
                                                    .label(
                                                        i18n::t(
                                                            lang,
                                                            MsgKey::SidebarCtrlCurtainLockInput,
                                                        )
                                                        .into_owned(),
                                                    )
                                                    .checked(lock_checked)
                                                    .on_click(cx.listener(
                                                        |this, checked: &bool, _, cx| {
                                                            this.set_privacy_curtain_lock_local_input(
                                                                *checked, cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_dim())
                                            .child(i18n::t(lang, MsgKey::SidebarCtrlCurtainFoot)),
                                    )
                            }),
                    ))
                })
                // ---------------- 3a3. ADAPTIVE VIDEO CODEC (NATIVE ONLY) ----------------
                .when_some(video_codec_ui_state(active_info), |col, codec_state| {
                    use versyxdesk_core::types::{
                        ActiveVideoCodec, HdrToneMapOperator, VideoCodecMode,
                    };

                    let vstat = active_info.and_then(|i| i.video_codec.as_ref());
                    let active_codec = vstat
                        .map(|v| v.active_codec)
                        .unwrap_or(ActiveVideoCodec::Tiles);
                    let hw_accel = vstat.is_some_and(|v| v.hardware_accelerated);
                    let h264_avail = vstat.is_some_and(|v| v.h264_supported);
                    let hevc_avail = vstat.is_some_and(|v| v.hevc_supported);
                    let hdr_active = vstat.is_some_and(|v| v.hdr_active)
                        || active_info.is_some_and(|i| {
                            i.remote_monitors.iter().any(|m| {
                                m.hdr
                                    && (m.index == i.active_monitor_index
                                        || i.subscribed_monitors.contains(&m.index))
                            })
                        });
                    let zero_copy_gpu = vstat.is_some_and(|v| v.zero_copy_gpu);
                    let active_video_monitors =
                        vstat.map(|v| v.active_video_monitors).unwrap_or(0);
                    let target_kbps = vstat.map(|v| v.target_bitrate_kbps).unwrap_or(0);
                    let encoder_name = vstat.and_then(|v| v.encoder_name.clone());
                    let decoder_diag = active_info.and_then(|i| i.video_decoder_diag.clone());
                    let dec_diag_open = wb.show_video_decoder_diag;
                    let vcfg = wb.active_video_codec_config();
                    let cur_mode = vcfg.mode;
                    let cur_ceil = vcfg.max_bitrate_kbps;
                    let cur_hdr_op = vstat.map(|v| v.hdr_tone_map).unwrap_or(vcfg.hdr_tone_map);
                    let polish_checked = vstat
                        .map(|v| v.lossless_text_refinement)
                        .unwrap_or(vcfg.lossless_text_refinement);

                    let (badge_label, badge_bg, badge_fg) = match codec_state {
                        VideoCodecUiState::Ready => {
                            let lbl = active_codec.badge_label(hw_accel).to_string();
                            if hw_accel {
                                (lbl, theme::signal_live_bg(), theme::signal_live_text())
                            } else {
                                (lbl, theme::bg_pill(), theme::text_primary())
                            }
                        }
                        VideoCodecUiState::LegacyHost => (
                            i18n::t(lang, MsgKey::SidebarCtrlCodecLegacyBadge).into_owned(),
                            theme::bg_pill(),
                            theme::text_muted(),
                        ),
                        VideoCodecUiState::Disconnected => (
                            i18n::t(lang, MsgKey::CommonDisconnected).into_owned(),
                            theme::bg_pill(),
                            theme::text_dim(),
                        ),
                    };

                    col.child(section_card(
                        i18n::t(lang, MsgKey::SidebarCtrlCodecTitle),
                        Some(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .when(
                                    codec_state == VideoCodecUiState::Ready && hdr_active,
                                    |row| {
                                        row.child(
                                            div()
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .px(px(5.))
                                                .py(px(2.))
                                                .rounded(px(theme::RADIUS_XS))
                                                .bg(theme::amber_bg())
                                                .border_1()
                                                .border_color(theme::amber_border())
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::amber_200())
                                                .child("HDR→SDR"),
                                        )
                                    },
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(badge_bg)
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(badge_fg)
                                        .child(badge_label),
                                )
                                .into_any_element(),
                        ),
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .when(codec_state == VideoCodecUiState::Disconnected, |inner| {
                                inner.child(
                                    div()
                                        .w_full()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlCodecDiscHint)),
                                )
                            })
                            .when(codec_state == VideoCodecUiState::LegacyHost, |inner| {
                                inner.child(
                                    div()
                                        .w_full()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlCodecLegacyHint)),
                                )
                            })
                            .when(codec_state == VideoCodecUiState::Ready, |inner| {
                                let mode_options: [(String, VideoCodecMode, bool, Option<String>); 4] = [
                                    (
                                        i18n::t(lang, MsgKey::SidebarCtrlCodecModeAuto).into_owned(),
                                        VideoCodecMode::Auto,
                                        true,
                                        None,
                                    ),
                                    (
                                        i18n::t(lang, MsgKey::SidebarCtrlCodecModeTiles)
                                            .into_owned(),
                                        VideoCodecMode::Tiles,
                                        true,
                                        None,
                                    ),
                                    (
                                        "H.264".to_string(),
                                        VideoCodecMode::H264,
                                        h264_avail,
                                        Some(
                                            i18n::t(lang, MsgKey::SidebarCtrlCodecH264Tip)
                                                .into_owned(),
                                        ),
                                    ),
                                    (
                                        "HEVC HW".to_string(),
                                        VideoCodecMode::Hevc,
                                        hevc_avail,
                                        Some(
                                            i18n::t(lang, MsgKey::SidebarCtrlCodecHevcTip)
                                                .into_owned(),
                                        ),
                                    ),
                                ];
                                let bitrate_options: [(String, u32); 4] = [
                                    (
                                        i18n::t(lang, MsgKey::SidebarCtrlCodecModeAuto).into_owned(),
                                        0,
                                    ),
                                    ("3M".to_string(), 3_000),
                                    ("10M".to_string(), 10_000),
                                    ("25M".to_string(), 25_000),
                                ];
                                inner
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .children(mode_options.into_iter().enumerate().map(
                                                |(idx, (lbl, mode_val, enabled, disabled_tip))| {
                                                    let selected = cur_mode == mode_val;
                                                    div()
                                                        .id(("ctrl-vcodec-mode", idx))
                                                        .flex_1()
                                                        .min_w_0()
                                                        .h(px(26.))
                                                        .px(px(4.))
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
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .font_weight(if selected {
                                                            gpui::FontWeight::SEMIBOLD
                                                        } else {
                                                            gpui::FontWeight::MEDIUM
                                                        })
                                                        .text_color(if !enabled {
                                                            theme::text_dim()
                                                        } else if selected {
                                                            theme::text_white()
                                                        } else {
                                                            theme::text_secondary()
                                                        })
                                                        .when(enabled, |btn| {
                                                            btn.cursor_pointer()
                                                                .hover(|s| {
                                                                    s.bg(theme::bg_pill_hover())
                                                                        .text_color(theme::text_white())
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.set_video_codec_mode(
                                                                            mode_val, cx,
                                                                        );
                                                                    },
                                                                ))
                                                        })
                                                        .when(!enabled, |btn| {
                                                            btn.when_some(disabled_tip, |b, tip| {
                                                                b.tooltip(move |window, cx| {
                                                                    Tooltip::new(tip.clone())
                                                                        .build(window, cx)
                                                                })
                                                            })
                                                        })
                                                        .child(
                                                            div().min_w_0().truncate().child(lbl),
                                                        )
                                                },
                                            )),
                                    )
                                    .when(cur_mode != VideoCodecMode::Tiles, |inner2| {
                                        inner2
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(theme::text_muted())
                                                            .child(i18n::t(
                                                                lang,
                                                                MsgKey::SidebarCtrlCodecMaxBitrate,
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .children(bitrate_options.into_iter().map(
                                                                |(lbl, kbps)| {
                                                                    let selected = cur_ceil == kbps;
                                                                    div()
                                                                        .id(("ctrl-vcodec-br", kbps as usize))
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .h(px(22.))
                                                                        .rounded(px(theme::RADIUS_XS))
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
                                                                        .text_color(if selected {
                                                                            theme::text_white()
                                                                        } else {
                                                                            theme::text_muted()
                                                                        })
                                                                        .cursor_pointer()
                                                                        .hover(|s| {
                                                                            s.bg(theme::bg_pill_hover())
                                                                                .text_color(theme::text_white())
                                                                        })
                                                                        .on_click(cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                this.set_video_max_bitrate_kbps(
                                                                                    kbps, cx,
                                                                                );
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            div()
                                                                                .min_w_0()
                                                                                .truncate()
                                                                                .child(lbl),
                                                                        )
                                                                },
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .items_center()
                                                    .child(
                                                        Checkbox::new("ctrl-vcodec-lossless-polish")
                                                            .label(
                                                                i18n::t(
                                                                    lang,
                                                                    MsgKey::SidebarCtrlCodecLosslessPolish,
                                                                )
                                                                .into_owned(),
                                                            )
                                                            .checked(polish_checked)
                                                            .on_click(cx.listener(
                                                                |this, checked: &bool, _, cx| {
                                                                    this.set_video_lossless_polish(
                                                                        *checked, cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            )
                                    })
                                    .when(hdr_active, |inner_hdr| {
                                        let hdr_ops = [
                                            ("ACES Filmic", HdrToneMapOperator::Aces),
                                            ("Reinhard", HdrToneMapOperator::Reinhard),
                                        ];
                                        inner_hdr.child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .text_color(theme::text_muted())
                                                        .child(i18n::t(
                                                            lang,
                                                            MsgKey::SidebarCtrlCodecHdrToneMap,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(4.))
                                                        .children(hdr_ops.into_iter().enumerate().map(
                                                            |(idx, (lbl, op))| {
                                                                let selected = cur_hdr_op == op;
                                                                div()
                                                                    .id(("ctrl-vcodec-hdr-op", idx))
                                                                    .flex_1()
                                                                    .h(px(22.))
                                                                    .rounded(px(theme::RADIUS_XS))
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
                                                                    .whitespace_nowrap()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(theme::TEXT_2XS))
                                                                    .text_color(if selected {
                                                                        theme::text_white()
                                                                    } else {
                                                                        theme::text_muted()
                                                                    })
                                                                    .cursor_pointer()
                                                                    .hover(|s| {
                                                                        s.bg(theme::bg_pill_hover())
                                                                            .text_color(theme::text_white())
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.set_video_hdr_tone_map(
                                                                                op, cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .child(lbl)
                                                            },
                                                        )),
                                                ),
                                        )
                                    })
                                    .when(
                                        active_codec != ActiveVideoCodec::Tiles
                                            && (zero_copy_gpu || active_video_monitors > 1),
                                        |inner_meta| {
                                            inner_meta.child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .when(zero_copy_gpu, |row| {
                                                        row.child(
                                                            div()
                                                                .flex_none()
                                                                .whitespace_nowrap()
                                                                .px(px(5.))
                                                                .py(px(1.))
                                                                .rounded(px(theme::RADIUS_XS))
                                                                .bg(theme::signal_live_bg())
                                                                .border_1()
                                                                .border_color(theme::signal_live_border())
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .text_color(theme::signal_live_text())
                                                                .child(i18n::t(
                                                                    lang,
                                                                    MsgKey::SidebarCtrlCodecZeroCopy,
                                                                )),
                                                        )
                                                    })
                                                    .when(active_video_monitors > 1, |row| {
                                                        row.child(
                                                            div()
                                                                .flex_none()
                                                                .whitespace_nowrap()
                                                                .px(px(5.))
                                                                .py(px(1.))
                                                                .rounded(px(theme::RADIUS_XS))
                                                                .bg(theme::bg_pill())
                                                                .border_1()
                                                                .border_color(theme::border_subtle())
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .text_color(theme::text_secondary())
                                                                .child(i18n::t_plural(
                                                                    lang,
                                                                    MsgKey::SidebarCtrlCodecDisplays,
                                                                    active_video_monitors as u64,
                                                                    &[],
                                                                )),
                                                        )
                                                    }),
                                            )
                                        },
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_dim())
                                            .child(match (active_codec, encoder_name, target_kbps) {
                                                (ActiveVideoCodec::Tiles, _, _) => i18n::t(
                                                    lang,
                                                    MsgKey::SidebarCtrlCodecTilesActive,
                                                )
                                                .into_owned(),
                                                (_, Some(name), kbps) if kbps > 0 => {
                                                    let mbps = i18n::format_decimal(
                                                        lang.locale,
                                                        kbps as f64 / 1000.0,
                                                        1,
                                                    );
                                                    i18n::t_fmt(
                                                        lang,
                                                        MsgKey::SidebarCtrlCodecTargetMbps,
                                                        &[("name", &name), ("mbps", &mbps)],
                                                    )
                                                }
                                                (_, Some(name), _) => name,
                                                (_, None, kbps) if kbps > 0 => {
                                                    let mbps = i18n::format_decimal(
                                                        lang.locale,
                                                        kbps as f64 / 1000.0,
                                                        1,
                                                    );
                                                    i18n::t_fmt(
                                                        lang,
                                                        MsgKey::SidebarCtrlCodecAdaptiveMbps,
                                                        &[("mbps", &mbps)],
                                                    )
                                                }
                                                _ => i18n::t(
                                                    lang,
                                                    MsgKey::SidebarCtrlCodecMfActive,
                                                )
                                                .into_owned(),
                                            }),
                                    )
                                    .when_some(
                                        decoder_diag.filter(|_| active_codec != ActiveVideoCodec::Tiles),
                                        |inner, diag| {
                                            inner.child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .id("ctrl-vcodec-dec-toggle")
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(theme::text_dim())
                                                            .cursor_pointer()
                                                            .hover(|s| s.text_color(theme::text_muted()))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.show_video_decoder_diag =
                                                                    !this.show_video_decoder_diag;
                                                                cx.notify();
                                                            }))
                                                            .child(
                                                                Icon::new(if dec_diag_open {
                                                                    IconName::ChevronDown
                                                                } else {
                                                                    IconName::ChevronRight
                                                                })
                                                                .with_size(px(11.)),
                                                            )
                                                            .child(i18n::t(
                                                                lang,
                                                                MsgKey::SidebarCtrlCodecDecDetails,
                                                            )),
                                                    )
                                                    .when(dec_diag_open, |box_el| {
                                                        box_el.child(
                                                            div()
                                                                .w_full()
                                                                .pl(px(15.))
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .text_color(theme::text_dim())
                                                                .child(i18n::t_fmt(
                                                                    lang,
                                                                    MsgKey::SidebarCtrlCodecDecLine,
                                                                    &[("diag", &diag)],
                                                                )),
                                                        )
                                                    }),
                                            )
                                        },
                                    )
                            }),
                    ))
                })
                // ---------------- 3a3b. SESSION VIDEO RECORDING (MP4 / MKV, NATIVE ONLY) ----------------
                .when_some(
                    active_info.filter(|i| i.protocol == HostProtocol::Native),
                    |col, info| {
                        let rec = info.video_recording.as_ref();
                        let is_rec = rec.is_some_and(|r| r.recording);
                        let awaiting_idr = rec.is_some_and(|r| r.recording && r.awaiting_keyframe);
                        let can_record = info.connected && info.video_codec_supported;
                        let busy = wb.recording_busy.contains(&info.id);
                        let active_fmt = rec
                            .filter(|r| r.recording)
                            .map(|r| r.format)
                            .unwrap_or(wb.recording_format);
                        let active_audio = rec
                            .filter(|r| r.recording)
                            .map(|r| r.include_audio)
                            .unwrap_or(wb.recording_include_audio);

                        let (badge_key, badge_bg, badge_fg) = if is_rec && awaiting_idr {
                            (
                                MsgKey::SidebarCtrlRecAwaitingIdr,
                                theme::amber_bg(),
                                theme::amber_200(),
                            )
                        } else if is_rec {
                            (MsgKey::ChromeRecShort, theme::rose_bg(), theme::rose_200())
                        } else if !info.connected {
                            (
                                MsgKey::CommonDisconnected,
                                theme::bg_pill(),
                                theme::text_dim(),
                            )
                        } else if !info.video_codec_supported {
                            (
                                MsgKey::SidebarCtrlRecHostLegacy,
                                theme::bg_pill(),
                                theme::text_muted(),
                            )
                        } else {
                            (
                                MsgKey::CommonReady,
                                theme::bg_pill(),
                                theme::text_secondary(),
                            )
                        };

                        let last_saved_path = rec.and_then(|r| r.last_completed_path.clone());
                        let rec_notice = rec.and_then(|r| r.notice.clone());
                        let rec_error = rec.and_then(|r| r.last_error.clone());

                        col.child(section_card(
                            i18n::t(lang, MsgKey::SidebarCtrlRecTitle),
                            Some(
                                div()
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(badge_bg)
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(badge_fg)
                                    .child(i18n::t(lang, badge_key))
                                    .into_any_element(),
                            ),
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_muted())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlRecDesc)),
                                )
                                // Format selector (MP4 / MKV) + Include Opus Audio
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .children(
                                                    [
                                                        SessionRecordingFormat::Mp4,
                                                        SessionRecordingFormat::Mkv,
                                                    ]
                                                    .into_iter()
                                                    .enumerate()
                                                    .map(|(ix, fmt)| {
                                                        let selected = active_fmt == fmt;
                                                        let disabled = is_rec || busy;
                                                        div()
                                                            .id(("ctrl-rec-fmt", ix))
                                                            .h(px(24.))
                                                            .px(px(9.))
                                                            .rounded(px(theme::RADIUS_XS))
                                                            .bg(if selected {
                                                                theme::bg_selected()
                                                            } else {
                                                                theme::bg_input()
                                                            })
                                                            .border_1()
                                                            .border_color(if selected {
                                                                theme::border_strong()
                                                            } else {
                                                                theme::border_subtle()
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(if selected {
                                                                theme::text_white()
                                                            } else if disabled {
                                                                theme::text_dim()
                                                            } else {
                                                                theme::text_muted()
                                                            })
                                                            .when(!disabled, |el| {
                                                                el.cursor_pointer()
                                                                    .hover(|s| {
                                                                        s.bg(theme::bg_pill_hover())
                                                                            .text_color(
                                                                                theme::text_white(),
                                                                            )
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.recording_format =
                                                                                fmt;
                                                                            cx.notify();
                                                                        },
                                                                    ))
                                                            })
                                                            .child(fmt.label())
                                                    }),
                                                ),
                                        )
                                        .child(
                                            Checkbox::new("ctrl-rec-audio")
                                                .checked(active_audio)
                                                .disabled(is_rec || busy)
                                                .label(
                                                    i18n::t(lang, MsgKey::SidebarCtrlRecOpusAudio)
                                                        .into_owned(),
                                                )
                                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                                    if !this.is_active_session_video_recording() {
                                                        this.recording_include_audio = *v;
                                                        cx.notify();
                                                    }
                                                })),
                                        ),
                                )
                                // Primary Record / Stop CTA
                                .child({
                                    let btn_enabled = !busy && (is_rec || can_record);
                                    div()
                                        .id("ctrl-rec-toggle-btn")
                                        .w_full()
                                        .h(px(28.))
                                        .px(px(8.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if is_rec {
                                            theme::rose_bg()
                                        } else if btn_enabled {
                                            theme::btn_elevated_bg()
                                        } else {
                                            theme::bg_pill()
                                        })
                                        .border_1()
                                        .border_color(if is_rec {
                                            theme::rose_border()
                                        } else {
                                            theme::border_subtle()
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(6.))
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if is_rec {
                                            theme::rose_200()
                                        } else if btn_enabled {
                                            theme::text_white()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .when(btn_enabled, |el| {
                                            el.cursor_pointer()
                                                .hover(|s| {
                                                    if is_rec {
                                                        s.bg(rgba(0xf43f5e35))
                                                    } else {
                                                        s.bg(theme::btn_elevated_hover())
                                                    }
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_session_video_recording(cx);
                                                }))
                                        })
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(7.))
                                                .rounded(px(if is_rec { 1.5 } else { 99. }))
                                                .bg(if is_rec {
                                                    theme::rose_400()
                                                } else if btn_enabled {
                                                    theme::rose_300()
                                                } else {
                                                    theme::text_dim()
                                                }),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .child(i18n::t(
                                                    lang,
                                                    if busy {
                                                        if is_rec {
                                                            MsgKey::SidebarCtrlRecFinalizing
                                                        } else {
                                                            MsgKey::SidebarCtrlRecStarting
                                                        }
                                                    } else if is_rec {
                                                        MsgKey::SidebarCtrlRecStop
                                                    } else {
                                                        MsgKey::SidebarCtrlRecStart
                                                    },
                                                )),
                                        )
                                })
                                // Live telemetry strip while recording
                                .when_some(rec.filter(|r| r.recording), |inner, r| {
                                    let secs = r.duration_ms / 1000;
                                    let dur = format!("{:02}:{:02}", secs / 60, secs % 60);
                                    let codec_str = r
                                        .codec
                                        .map(|c| c.badge_label(false).to_string())
                                        .unwrap_or_else(|| {
                                            i18n::t(lang, MsgKey::SidebarCtrlRecAwaitingKf)
                                                .into_owned()
                                        });
                                    let dims = if r.width > 0 && r.height > 0 {
                                        format!("{}×{}", r.width, r.height)
                                    } else {
                                        "—".into()
                                    };
                                    let size_str =
                                        format_update_bytes_localized(r.bytes_written, lang);
                                    let vf_s = i18n::format_integer(lang.locale, r.video_frames);
                                    let af_s = i18n::format_integer(lang.locale, r.audio_frames);
                                    let dp_s = i18n::format_integer(lang.locale, r.dropped_packets);
                                    inner.child(
                                        div()
                                            .w_full()
                                            .p(px(8.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_input())
                                            .border_1()
                                            .border_color(theme::border_subtle())
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.))
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.))
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_color(theme::text_primary())
                                                            .child(format!(
                                                                "{dur} · {codec_str} · {dims}"
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .text_color(theme::text_secondary())
                                                            .child(size_str),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.))
                                                    .text_color(theme::text_dim())
                                                    .child(i18n::t_fmt(
                                                        lang,
                                                        MsgKey::SidebarCtrlRecTelemetry,
                                                        &[
                                                            ("video", &vf_s),
                                                            ("audio", &af_s),
                                                            ("dropped", &dp_s),
                                                        ],
                                                    )),
                                            ),
                                    )
                                })
                                // Last saved file row with Open Folder
                                .when_some(last_saved_path.filter(|_| !is_rec), |inner, saved| {
                                    let fname = std::path::Path::new(&saved)
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or(&saved)
                                        .to_string();
                                    inner.child(
                                        div()
                                            .w_full()
                                            .px(px(8.))
                                            .py(px(6.))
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
                                                    .truncate()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::signal_live_text())
                                                    .child(fname),
                                            )
                                            .child(
                                                div()
                                                    .id("ctrl-rec-open-folder")
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::bg_pill())
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::text_primary())
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(theme::bg_pill_hover())
                                                            .text_color(theme::text_white())
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.open_local_path_in_explorer(
                                                            std::path::PathBuf::from(saved.clone()),
                                                            true,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(i18n::t(
                                                        lang,
                                                        MsgKey::SidebarCtrlFtOpenFolder,
                                                    )),
                                            ),
                                    )
                                })
                                .when_some(rec_notice, |inner, note| {
                                    inner.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_muted())
                                            .child(note),
                                    )
                                })
                                .when_some(rec_error, |inner, err| {
                                    inner.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::rose_200())
                                            .child(err),
                                    )
                                }),
                        ))
                    },
                )
                // ---------------- 3a4. PRECISION INPUT (NATIVE ONLY) ----------------
                .when_some(
                    active_info.filter(|i| i.protocol == HostProtocol::Native),
                    |col, info| {
                        let rel_locked = wb.relative_mouse_locked;
                        let rel_supported = info.relative_mouse_supported;
                        let pen_supported = info.pen_input_supported;
                        let gesture_supported = info.precision_gesture_supported;
                        let stylus_active = wb.stylus_detected();
                        let cur_pinch = wb.pinch_gesture_mode;
                        let is_connected_now = info.connected;
                        let esc_lbl = wb.keyboard_grab_escape_chord.label();
                        let cur_sens = wb.relative_mouse_sensitivity_pct;
                        let (badge_key, badge_bg, badge_fg) = if rel_locked {
                            (
                                MsgKey::CommonLocked,
                                theme::signal_live_bg(),
                                theme::signal_live_text(),
                            )
                        } else if !is_connected_now {
                            (
                                MsgKey::CommonDisconnected,
                                theme::bg_pill(),
                                theme::text_dim(),
                            )
                        } else if !rel_supported {
                            (
                                MsgKey::SidebarCtrlInputHostLegacy,
                                theme::bg_pill(),
                                theme::text_muted(),
                            )
                        } else {
                            (
                                MsgKey::CommonReady,
                                theme::bg_pill(),
                                theme::text_secondary(),
                            )
                        };
                        let cur_sens_str = i18n::format_integer(lang.locale, cur_sens as u64);

                        col.child(section_card(
                            i18n::t(lang, MsgKey::SidebarCtrlInputTitle),
                            Some(
                                div()
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(badge_bg)
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(badge_fg)
                                    .child(i18n::t(lang, badge_key))
                                    .into_any_element(),
                            ),
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.))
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
                                                .flex_col()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .text_size(px(theme::TEXT_XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_primary())
                                                        .child(i18n::t(
                                                            lang,
                                                            MsgKey::SidebarCtrlInputRelMouse,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .truncate()
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .text_color(theme::text_dim())
                                                        .child(i18n::t_fmt(
                                                            lang,
                                                            MsgKey::SidebarCtrlInputRelDesc,
                                                            &[("chord", esc_lbl)],
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("ctrl-rel-mouse-toggle")
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .h(px(24.))
                                                .px(px(9.))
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
                                                .flex()
                                                .items_center()
                                                .gap(px(5.))
                                                .text_size(px(theme::TEXT_2XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(if rel_locked {
                                                    theme::signal_live_text()
                                                } else if is_connected_now && rel_supported {
                                                    theme::text_primary()
                                                } else {
                                                    theme::text_dim()
                                                })
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    if rel_locked {
                                                        s
                                                    } else {
                                                        s.bg(theme::bg_pill_hover())
                                                    }
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.toggle_relative_mouse_lock(window, cx);
                                                }))
                                                .child(i18n::t(
                                                    lang,
                                                    if rel_locked {
                                                        MsgKey::SidebarCtrlInputRelease
                                                    } else {
                                                        MsgKey::SidebarCtrlInputLock
                                                    },
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_muted())
                                                .child(i18n::t_fmt(
                                                    lang,
                                                    MsgKey::SidebarCtrlInputRelSens,
                                                    &[("pct", &cur_sens_str)],
                                                )),
                                        )
                                        .child(
                                            div()
                                                .grid()
                                                .grid_cols(4)
                                                .gap(px(4.))
                                                .children(
                                                    crate::relative_mouse::RELATIVE_MOUSE_SENSITIVITY_PRESETS
                                                        .into_iter()
                                                        .enumerate()
                                                        .map(|(idx, (pct, lbl))| {
                                                            let selected = cur_sens == pct;
                                                            div()
                                                                .id(("ctrl-rel-sens", idx))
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
                                                                .font_weight(
                                                                    gpui::FontWeight::MEDIUM,
                                                                )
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
                                                                            .text_color(
                                                                                theme::text_white(),
                                                                            )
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
                                .child(
                                    div()
                                        .w_full()
                                        .pt(px(6.))
                                        .border_t_1()
                                        .border_color(theme::border_hairline())
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .text_color(theme::text_muted())
                                                        .child(i18n::t(
                                                            lang,
                                                            MsgKey::SidebarCtrlInputPinchMode,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .text_color(theme::text_dim())
                                                        .child(i18n::t(
                                                            lang,
                                                            if !is_connected_now {
                                                                MsgKey::CommonOffline
                                                            } else if gesture_supported {
                                                                MsgKey::SidebarCtrlInputPrecision
                                                            } else {
                                                                MsgKey::SidebarCtrlInputCompat
                                                            },
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .grid()
                                                .grid_cols(2)
                                                .gap(px(4.))
                                                .children(
                                                    [
                                                        (
                                                            PinchGestureMode::CtrlWheel,
                                                            MsgKey::SidebarCtrlInputCtrlWheel,
                                                        ),
                                                        (
                                                            PinchGestureMode::TouchPinch,
                                                            MsgKey::SidebarCtrlInputTouchPinch,
                                                        ),
                                                    ]
                                                    .into_iter()
                                                    .enumerate()
                                                    .map(|(idx, (mode, lbl_key))| {
                                                        let selected = cur_pinch == mode;
                                                        div()
                                                            .id(("ctrl-pinch-mode", idx))
                                                            .min_w_0()
                                                            .px(px(4.))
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
                                                                        .text_color(
                                                                            theme::text_white(),
                                                                        )
                                                                }
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.set_pinch_gesture_mode(
                                                                        mode, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .child(i18n::t(lang, lbl_key)),
                                                            )
                                                    }),
                                                ),
                                        ),
                                )
                                .child({
                                    let (pen_key, pen_bg, pen_fg) = if !is_connected_now {
                                        (MsgKey::CommonOffline, theme::bg_pill(), theme::text_dim())
                                    } else if !pen_supported {
                                        (
                                            MsgKey::SidebarCtrlInputHostLegacy,
                                            theme::bg_pill(),
                                            theme::text_muted(),
                                        )
                                    } else if stylus_active {
                                        (
                                            MsgKey::SidebarCtrlInputStylusActive,
                                            theme::signal_live_bg(),
                                            theme::signal_live_text(),
                                        )
                                    } else {
                                        (
                                            MsgKey::SidebarCtrlInputPenReady,
                                            theme::bg_pill(),
                                            theme::text_secondary(),
                                        )
                                    };
                                    div()
                                        .w_full()
                                        .pt(px(6.))
                                        .border_t_1()
                                        .border_color(theme::border_hairline())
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
                                                        .text_size(px(theme::TEXT_XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_primary())
                                                        .child(i18n::t(
                                                            lang,
                                                            MsgKey::SidebarCtrlInputStylusTitle,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .truncate()
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .text_color(theme::text_dim())
                                                        .child(i18n::t(
                                                            lang,
                                                            MsgKey::SidebarCtrlInputStylusDesc,
                                                        )),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded(px(theme::RADIUS_XS))
                                                .bg(pen_bg)
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(pen_fg)
                                                .child(i18n::t(lang, pen_key)),
                                        )
                                }),
                        ))
                    },
                )
                // ---------------- 3b. REMOTE POWER (NATIVE ONLY) ----------------
                .when_some(remote_power_ui_state(active_info), |col, power_state| {
                    let host_name = active_info
                        .as_ref()
                        .map(|i| i.host_name.clone())
                        .unwrap_or_else(|| {
                            i18n::t(lang, MsgKey::SidebarCtrlPowerHostFallback).into_owned()
                        });
                    let active_sid = active_info.as_ref().map(|i| i.id.clone());
                    let armed_action = wb.pending_power_action.as_ref().and_then(|(sid, act, exp)| {
                        if active_sid.as_deref() == Some(sid.as_str())
                            && std::time::Instant::now() < *exp
                        {
                            Some(*act)
                        } else {
                            None
                        }
                    });
                    let (badge_key, badge_bg, badge_fg) = match power_state {
                        RemotePowerUiState::Ready => (
                            MsgKey::SidebarCtrlBadgeEnabled,
                            theme::signal_live_bg(),
                            theme::signal_live_text(),
                        ),
                        RemotePowerUiState::DisabledOnHost => (
                            MsgKey::SidebarCtrlBadgeDisabledHost,
                            theme::amber_bg(),
                            theme::amber_300(),
                        ),
                        RemotePowerUiState::LegacyHost => (
                            MsgKey::SidebarCtrlBadgeLegacyHost,
                            theme::bg_pill(),
                            theme::text_muted(),
                        ),
                        RemotePowerUiState::Disconnected => (
                            MsgKey::CommonDisconnected,
                            theme::bg_pill(),
                            theme::text_dim(),
                        ),
                    };
                    let in_flight = active_sid
                        .as_deref()
                        .is_some_and(|sid| wb.is_power_action_in_flight_for(sid));

                    col.child(section_card(
                        i18n::t(lang, MsgKey::SidebarCtrlPowerTitle),
                        Some(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(badge_bg)
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(badge_fg)
                                .child(i18n::t(lang, badge_key))
                                .into_any_element(),
                        ),
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .when(power_state == RemotePowerUiState::Disconnected, |inner| {
                                inner.child(
                                    div()
                                        .w_full()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlPowerDiscHint)),
                                )
                            })
                            .when(power_state == RemotePowerUiState::LegacyHost, |inner| {
                                inner.child(
                                    div()
                                        .w_full()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlPowerLegacyHint)),
                                )
                            })
                            .when(power_state == RemotePowerUiState::DisabledOnHost, |inner| {
                                inner.child(
                                    div()
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::amber_bg())
                                        .border_1()
                                        .border_color(theme::amber_border())
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::amber_300())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlPowerOptInGuidance)),
                                )
                            })
                            .when(power_state == RemotePowerUiState::Ready, |inner| {
                                let buttons: [(MsgKey, PowerActionKind, bool); 3] = [
                                    (MsgKey::SidebarCtrlPowerLock, PowerActionKind::Lock, false),
                                    (MsgKey::SidebarCtrlPowerSleep, PowerActionKind::Sleep, false),
                                    (MsgKey::CommonRestart, PowerActionKind::Restart, true),
                                ];
                                inner
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .children(buttons.into_iter().enumerate().map(
                                                |(ix, (lbl_key, kind, is_destructive))| {
                                                    let is_armed = armed_action == Some(kind);
                                                    div()
                                                        .id(("ctrl-power-btn", ix))
                                                        .flex_1()
                                                        .min_w_0()
                                                        .h(px(28.))
                                                        .px(px(8.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(if is_armed {
                                                            if is_destructive {
                                                                theme::rose_bg()
                                                            } else {
                                                                theme::amber_bg()
                                                            }
                                                        } else {
                                                            theme::bg_input()
                                                        })
                                                        .border_1()
                                                        .border_color(if is_armed {
                                                            if is_destructive {
                                                                theme::rose_border()
                                                            } else {
                                                                theme::amber_border()
                                                            }
                                                        } else {
                                                            theme::border_hairline()
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(theme::TEXT_XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(if in_flight {
                                                            theme::text_dim()
                                                        } else if is_armed {
                                                            if is_destructive {
                                                                theme::rose_200()
                                                            } else {
                                                                theme::amber_300()
                                                            }
                                                        } else if is_destructive {
                                                            theme::rose_300()
                                                        } else {
                                                            theme::text_primary()
                                                        })
                                                        .when(!in_flight, |btn| {
                                                            btn.cursor_pointer()
                                                                .hover(move |s| {
                                                                    if is_destructive {
                                                                        s.bg(theme::rose_bg())
                                                                            .border_color(
                                                                                theme::rose_border(),
                                                                            )
                                                                            .text_color(
                                                                                theme::rose_200(),
                                                                            )
                                                                    } else {
                                                                        s.bg(theme::bg_pill_hover())
                                                                            .border_color(
                                                                                theme::border_strong(),
                                                                            )
                                                                            .text_color(
                                                                                theme::text_white(),
                                                                            )
                                                                    }
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.arm_remote_power_action(
                                                                            kind, cx,
                                                                        );
                                                                    },
                                                                ))
                                                        })
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .truncate()
                                                                .child(i18n::t(lang, lbl_key)),
                                                        )
                                                },
                                            )),
                                    )
                                    .when_some(armed_action, |box_col, kind| {
                                        let is_restart = kind == PowerActionKind::Restart;
                                        let act_lbl = power_action_label_localized(kind, lang);
                                        box_col.child(
                                            div()
                                                .w_full()
                                                .px(px(9.))
                                                .py(px(8.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if is_restart {
                                                    theme::rose_bg()
                                                } else {
                                                    theme::amber_bg()
                                                })
                                                .border_1()
                                                .border_color(if is_restart {
                                                    theme::rose_border()
                                                } else {
                                                    theme::amber_border()
                                                })
                                                .flex()
                                                .flex_col()
                                                .gap(px(7.))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .text_size(px(theme::TEXT_XS))
                                                        .text_color(if is_restart {
                                                            theme::rose_200()
                                                        } else {
                                                            theme::amber_300()
                                                        })
                                                        .child(remote_power_confirm_copy(
                                                            &host_name, kind, lang,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .items_center()
                                                        .justify_end()
                                                        .gap(px(6.))
                                                        .child(
                                                            div()
                                                                .id("ctrl-power-cancel")
                                                                .whitespace_nowrap()
                                                                .h(px(24.))
                                                                .px(px(8.))
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(theme::bg_pill())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .font_weight(
                                                                    gpui::FontWeight::MEDIUM,
                                                                )
                                                                .text_color(theme::text_secondary())
                                                                .cursor_pointer()
                                                                .hover(|s| {
                                                                    s.bg(theme::bg_pill_hover())
                                                                        .text_color(
                                                                            theme::text_white(),
                                                                        )
                                                                })
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.cancel_pending_power_action(cx);
                                                                    },
                                                                ))
                                                                .child(i18n::t(
                                                                    lang,
                                                                    MsgKey::CommonCancel,
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .id("ctrl-power-confirm")
                                                                .whitespace_nowrap()
                                                                .h(px(24.))
                                                                .px(px(10.))
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(if is_restart {
                                                                    theme::rose_500()
                                                                } else {
                                                                    theme::btn_elevated_bg()
                                                                })
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .font_weight(
                                                                    gpui::FontWeight::SEMIBOLD,
                                                                )
                                                                .text_color(theme::text_white())
                                                                .cursor_pointer()
                                                                .hover(move |s| {
                                                                    if is_restart {
                                                                        s.bg(theme::rose_400())
                                                                    } else {
                                                                        s.bg(theme::btn_elevated_hover())
                                                                    }
                                                                })
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.confirm_remote_power_action(cx);
                                                                    },
                                                                ))
                                                                .child(i18n::t_fmt(
                                                                    lang,
                                                                    MsgKey::SidebarCtrlPowerConfirmBtn,
                                                                    &[("action", &act_lbl)],
                                                                )),
                                                        ),
                                                ),
                                        )
                                    })
                                    .when(in_flight, |box_col| {
                                        box_col.child(
                                            div()
                                                .w_full()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_muted())
                                                .child(i18n::t(
                                                    lang,
                                                    MsgKey::SidebarCtrlPowerSending,
                                                )),
                                        )
                                    })
                                    .when(armed_action.is_none() && !in_flight, |box_col| {
                                        box_col.child(
                                            div()
                                                .w_full()
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_dim())
                                                .child(i18n::t(lang, MsgKey::SidebarCtrlPowerFoot)),
                                        )
                                    })
                            }),
                    ))
                })
                // ---------------- 4. NAMED REGIONS ----------------
                .child({
                    let overlays_tip =
                        i18n::t(lang, MsgKey::SidebarCtrlRegionsOverlaysTip).into_owned();
                    let draw_region_tip =
                        i18n::t(lang, MsgKey::SidebarCtrlRegionsDrawTip).into_owned();
                    section_card(
                        i18n::t(lang, MsgKey::SidebarCtrlRegionsTitle),
                        Some(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .id("ctrl-toggle-overlays")
                                        .whitespace_nowrap()
                                        .px(px(6.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if wb.show_overlays {
                                            theme::sky_bg()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if wb.show_overlays {
                                            theme::sky_200()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| {
                                            if wb.show_overlays {
                                                s.bg(theme::sky_bg_hover())
                                            } else {
                                                s.bg(theme::bg_hover())
                                                    .text_color(theme::text_white())
                                            }
                                        })
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(overlays_tip.clone()).build(window, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_overlays(cx);
                                        }))
                                        .child(
                                            Icon::new(if wb.show_overlays {
                                                IconName::Eye
                                            } else {
                                                IconName::EyeOff
                                            })
                                            .size(px(11.))
                                            .text_color(if wb.show_overlays {
                                                theme::sky_300()
                                            } else {
                                                theme::text_muted()
                                            }),
                                        )
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlRegionsOverlays)),
                                )
                                .child(
                                    div()
                                        .id("ctrl-draw-region")
                                        .whitespace_nowrap()
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if has_session {
                                            theme::sky_bg()
                                        } else {
                                            theme::bg_pill()
                                        })
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if has_session {
                                            theme::sky_200()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| {
                                            if has_session {
                                                s.bg(theme::sky_bg_hover())
                                            } else {
                                                s
                                            }
                                        })
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(draw_region_tip.clone()).build(window, cx)
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_viewport_draw(
                                                ViewportDrawTarget::SavedRegion {
                                                    editing_name: None,
                                                },
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(
                                            Icon::new(IconName::Frame)
                                                .size(px(11.))
                                                .text_color(if has_session {
                                                    theme::sky_300()
                                                } else {
                                                    theme::text_dim()
                                                }),
                                        )
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlRegionsDraw)),
                                )
                                .into_any_element(),
                        ),
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(theme::styled_input(&wb.control_inputs.region_name))
                            .child(
                                div()
                                    .flex()
                                    .items_end()
                                    .gap(px(5.))
                                    .child(coord_input("X", &wb.control_inputs.region_x))
                                    .child(coord_input("Y", &wb.control_inputs.region_y))
                                    .child(coord_input("W", &wb.control_inputs.region_w))
                                    .child(coord_input("H", &wb.control_inputs.region_h))
                                    .child(
                                        div()
                                            .id("ctrl-add-region")
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .h(px(30.))
                                            .px(px(10.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::btn_elevated_bg())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(if has_session {
                                                theme::text_white()
                                            } else {
                                                theme::text_dim()
                                            })
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::btn_elevated_hover()))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_saved_region(window, cx);
                                            }))
                                            .child(i18n::t(lang, MsgKey::CommonSave)),
                                    ),
                            )
                            .children(saved_regions.iter().enumerate().map(|(ix, reg)| {
                                let rname = reg.name.clone();
                                let rname_edit = reg.name.clone();
                                let rname_hover = reg.name.clone();
                                let rname_del = reg.name.clone();
                                let reg_for_watch = reg.clone();
                                let watch_tip =
                                    i18n::t(lang, MsgKey::SidebarCtrlRegionsWatchTip).into_owned();
                                let edit_tip =
                                    i18n::t(lang, MsgKey::SidebarCtrlRegionsEditTip).into_owned();
                                let copy_tag = format!("reg:{ix}");
                                let is_copied = wb.is_copied(&copy_tag);
                                let reg_lower = reg.name.to_lowercase();
                                let is_highlighted = wb.hovered_overlay.as_ref().is_some_and(|h| {
                                    matches!(h, OverlayHighlightTarget::Region(n) if n.to_lowercase() == reg_lower)
                                }) || wb.viewport_draw.as_ref().is_some_and(|d| {
                                    matches!(
                                        &d.target,
                                        ViewportDrawTarget::SavedRegion {
                                            editing_name: Some(n)
                                        } if n.to_lowercase() == reg_lower
                                    )
                                });
                                let coords = format!("{}×{} @ ({}, {})", reg.width, reg.height, reg.x, reg.y);
                                div()
                                    .id(("reg-row", ix))
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_input())
                                    .border_1()
                                    .border_color(if is_highlighted {
                                        theme::sky_border()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                        if *hovered {
                                            this.set_hovered_overlay(
                                                Some(OverlayHighlightTarget::Region(
                                                    rname_hover.clone(),
                                                )),
                                                cx,
                                            );
                                        } else if this.hovered_overlay.as_ref().is_some_and(|h| {
                                            matches!(h, OverlayHighlightTarget::Region(n) if n.to_lowercase() == rname_hover.to_lowercase())
                                        }) {
                                            this.set_hovered_overlay(None, cx);
                                        }
                                    }))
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
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(if is_highlighted {
                                                        theme::sky_200()
                                                    } else {
                                                        theme::text_primary()
                                                    })
                                                    .child(reg.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::text_dim())
                                                    .child(coords),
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
                                                    .id(("reg-watch", ix))
                                                    .whitespace_nowrap()
                                                    .px(px(5.))
                                                    .py(px(2.))
                                                    .rounded_sm()
                                                    .bg(theme::signal_live_bg())
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(9.5))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::signal_live_text())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(rgba(0x22c55e33)))
                                                    .tooltip(move |window, cx| {
                                                        Tooltip::new(watch_tip.clone())
                                                            .build(window, cx)
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.open_watcher_creator_from_saved_region(
                                                                &reg_for_watch,
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(i18n::t(
                                                        lang,
                                                        MsgKey::SidebarCtrlRegionsWatch,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id(("reg-edit", ix))
                                                    .p(px(4.))
                                                    .rounded_sm()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::sky_bg()))
                                                    .tooltip(move |window, cx| {
                                                        Tooltip::new(edit_tip.clone())
                                                            .build(window, cx)
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.start_viewport_draw(
                                                                ViewportDrawTarget::SavedRegion {
                                                                    editing_name: Some(
                                                                        rname_edit.clone(),
                                                                    ),
                                                                },
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        Icon::new(IconName::Frame)
                                                            .size(px(11.))
                                                            .text_color(theme::sky_300()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(("reg-copy", ix))
                                                    .p(px(4.))
                                                    .rounded_sm()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::bg_white_06()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.copy_to_local(&copy_tag, &rname, cx);
                                                    }))
                                                    .child(
                                                        Icon::new(if is_copied {
                                                            IconName::Check
                                                        } else {
                                                            IconName::Copy
                                                        })
                                                        .size(px(11.))
                                                        .text_color(if is_copied {
                                                            theme::signal_live_text()
                                                        } else {
                                                            theme::text_muted()
                                                        }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(("reg-del", ix))
                                                    .p(px(4.))
                                                    .rounded_sm()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::rose_bg()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.delete_saved_region(&rname_del, cx);
                                                    }))
                                                    .child(
                                                        Icon::new(IconName::Close)
                                                            .size(px(11.))
                                                            .text_color(theme::rose_300()),
                                                    ),
                                            ),
                                    )
                            })),
                    )
                })
                // ---------------- 4B. REGION WATCHERS & SMART ALERTS ----------------
                .child(render_region_watchers_card(wb, active_info, has_session, cx))
                // ---------------- 5. AGENT GUARDRAILS ----------------
                .child({
                    let draw_zone_tip =
                        i18n::t(lang, MsgKey::SidebarCtrlGrDrawZoneTip).into_owned();
                    let edit_zone_tip =
                        i18n::t(lang, MsgKey::SidebarCtrlRegionsEditTip).into_owned();
                    div()
                        .rounded(px(theme::RADIUS_MD))
                        .bg(theme::bg_guardrail_card())
                        .border_1()
                        .border_color(theme::amber_border())
                        .p(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Icon::new(IconName::TriangleAlert)
                                        .size(px(13.))
                                        .flex_none()
                                        .text_color(theme::amber_400()),
                                )
                                .child(
                                    div()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::amber_200())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlGrTitle)),
                                ),
                        )
                        // Quick Toggle Blocked Hotkey Presets (normalized comparison!)
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.))
                                .children(GUARDRAIL_HOTKEY_PRESETS.into_iter().enumerate().map(
                                    |(ix, (sig, label_key))| {
                                        let norm_sig = normalize_hotkey_signature(sig);
                                        let active = guardrails
                                            .blocked_hotkeys
                                            .iter()
                                            .any(|k| {
                                                normalize_hotkey_signature(k.as_str()) == norm_sig
                                            });
                                        let label = i18n::t(lang, label_key);
                                        div()
                                            .id(("gr-preset", ix))
                                            .whitespace_nowrap()
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if active {
                                                theme::amber_bg()
                                            } else {
                                                theme::bg_input()
                                            })
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(if active {
                                                theme::amber_300()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .cursor_pointer()
                                            .hover(|s| {
                                                if active {
                                                    s.bg(gpui::rgba(0xf59e0b33))
                                                } else {
                                                    s.bg(theme::bg_card_hover())
                                                        .text_color(theme::text_primary())
                                                }
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_blocked_hotkey(sig, cx);
                                            }))
                                            .child(if active {
                                                format!("✓ {label}")
                                            } else {
                                                label.into_owned()
                                            })
                                    },
                                ))
                                // Render custom user-added blocked hotkeys so they can be viewed & removed!
                                .children(custom_blocked_hotkeys.into_iter().enumerate().map(
                                    |(ix, hk)| {
                                        let hk_remove = hk.clone();
                                        div()
                                            .id(("gr-custom-hk", ix))
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::amber_bg())
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::amber_300())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(gpui::rgba(0xf59e0b33)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_blocked_hotkey(&hk_remove, cx);
                                            }))
                                            .child(hk)
                                            .child(
                                                Icon::new(IconName::Close)
                                                    .size(px(10.))
                                                    .text_color(theme::amber_300()),
                                            )
                                    },
                                )),
                        )
                        // Custom blocked hotkey input
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(theme::styled_input(&wb.control_inputs.blocked_hotkey)),
                                )
                                .child(
                                    div()
                                        .id("gr-add-hk")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .h(px(32.))
                                        .px(px(11.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::amber_bg())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::amber_300())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(gpui::rgba(0xf59e0b36)))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.add_blocked_hotkey(window, cx);
                                        }))
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlGrBlock)),
                                ),
                        )
                        // Protected No-Click Zones (deleted by exact index!)
                        .child(
                            div()
                                .pt(px(8.))
                                .border_t_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .flex_col()
                                .gap(px(8.))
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
                                                .text_color(theme::amber_300())
                                                .child(i18n::t(
                                                    lang,
                                                    MsgKey::SidebarCtrlGrZonesTitle,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("ctrl-draw-zone")
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .px(px(7.))
                                                .py(px(3.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if has_session {
                                                    theme::amber_bg()
                                                } else {
                                                    theme::bg_pill()
                                                })
                                                .flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(if has_session {
                                                    theme::amber_200()
                                                } else {
                                                    theme::text_dim()
                                                })
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    if has_session {
                                                        s.bg(rgba(0xf59e0b36))
                                                    } else {
                                                        s
                                                    }
                                                })
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(draw_zone_tip.clone())
                                                        .build(window, cx)
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.start_viewport_draw(
                                                        ViewportDrawTarget::new_protected_zone(),
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    Icon::new(IconName::Frame)
                                                        .size(px(11.))
                                                        .text_color(if has_session {
                                                            theme::amber_300()
                                                        } else {
                                                            theme::text_dim()
                                                        }),
                                                )
                                                .child(i18n::t(
                                                    lang,
                                                    MsgKey::SidebarCtrlRegionsDraw,
                                                )),
                                        ),
                                )
                                .child(theme::styled_input(&wb.control_inputs.zone_name))
                                .child(
                                    div()
                                        .flex()
                                        .items_end()
                                        .gap(px(5.))
                                        .child(coord_input("X", &wb.control_inputs.zone_x))
                                        .child(coord_input("Y", &wb.control_inputs.zone_y))
                                        .child(coord_input("W", &wb.control_inputs.zone_w))
                                        .child(coord_input("H", &wb.control_inputs.zone_h))
                                        .child(
                                            div()
                                                .id("gr-add-zone")
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .h(px(30.))
                                                .px(px(10.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::amber_bg())
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::amber_300())
                                                .cursor_pointer()
                                                .hover(|s| s.bg(gpui::rgba(0xf59e0b36)))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.add_protected_zone(window, cx);
                                                }))
                                                .child(i18n::t(lang, MsgKey::SidebarCtrlGrAdd)),
                                        ),
                                )
                                .children(guardrails.protected_zones.iter().enumerate().map(
                                    |(ix, z)| {
                                        let edit_tip = edit_zone_tip.clone();
                                        let is_highlighted = wb.hovered_overlay
                                            == Some(OverlayHighlightTarget::ProtectedZone(ix))
                                            || wb.viewport_draw.as_ref().is_some_and(|d| {
                                                matches!(
                                                    d.target,
                                                    ViewportDrawTarget::ProtectedZone {
                                                        editing_index: Some(edit_ix),
                                                        ..
                                                    } if edit_ix == ix
                                                )
                                            });
                                        div()
                                            .id(("zone-row", ix))
                                            .px(px(8.))
                                            .py(px(5.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_input())
                                            .border_1()
                                            .border_color(if is_highlighted {
                                                theme::amber_border_strong()
                                            } else {
                                                rgba(0x00000000).into()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .on_hover(cx.listener(
                                                move |this, hovered: &bool, _, cx| {
                                                    if *hovered {
                                                        this.set_hovered_overlay(
                                                            Some(OverlayHighlightTarget::ProtectedZone(
                                                                ix,
                                                            )),
                                                            cx,
                                                        );
                                                    } else if this.hovered_overlay
                                                        == Some(
                                                            OverlayHighlightTarget::ProtectedZone(
                                                                ix,
                                                            ),
                                                        )
                                                    {
                                                        this.set_hovered_overlay(None, cx);
                                                    }
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::amber_200())
                                                    .child(format!(
                                                        "{} ({},{} {}×{})",
                                                        z.name, z.x, z.y, z.width, z.height
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .id(("zone-edit", ix))
                                                            .p(px(3.))
                                                            .rounded_sm()
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(theme::amber_bg()))
                                                            .tooltip(move |window, cx| {
                                                                Tooltip::new(edit_tip.clone())
                                                                    .build(window, cx)
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.start_viewport_draw(
                                                                        ViewportDrawTarget::edit_protected_zone(ix),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                Icon::new(IconName::Frame)
                                                                    .size(px(11.))
                                                                    .text_color(theme::amber_300()),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(("zone-del", ix))
                                                            .p(px(3.))
                                                            .rounded_sm()
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(theme::rose_bg()))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.remove_protected_zone(
                                                                        ix, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                Icon::new(IconName::Close)
                                                                    .size(px(11.))
                                                                    .text_color(theme::rose_300()),
                                                            ),
                                                    ),
                                            )
                                    },
                                )),
                        )
                })
                // ---------------- 6. MCP & REST SNIPPETS ----------------
                .child(
                    section_card(
                        i18n::t(lang, MsgKey::SidebarCtrlEndpointsTitle),
                        None,
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(render_ui_automation_status_row(&uia_status, lang))
                            .child(copy_snippet_row(
                                wb,
                                0,
                                "mcp-url",
                                i18n::t(lang, MsgKey::SidebarCtrlEndpointsMcp).into_owned(),
                                mcp_url,
                                cx,
                            ))
                            .child(copy_snippet_row(
                                wb,
                                1,
                                "rest-url",
                                i18n::t(lang, MsgKey::SidebarCtrlEndpointsRest).into_owned(),
                                rest_cmd,
                                cx,
                            )),
                    ),
                )
                // ---------------- 7. RECORDED ACTIONS ----------------
                .child(
                    section_card(
                        i18n::t(lang, MsgKey::SidebarCtrlRecActTitle),
                        Some(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .id("ctrl-replay")
                                        .whitespace_nowrap()
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if has_session && has_recorded && !wb.replaying_actions {
                                            theme::text_secondary()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .when(has_session && has_recorded && !wb.replaying_actions, |b| {
                                            b.cursor_pointer().hover(|s| {
                                                s.bg(theme::bg_hover()).text_color(theme::text_white())
                                            })
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.replay_recorded_actions(cx);
                                        }))
                                        .child(i18n::t(
                                            lang,
                                            if wb.replaying_actions {
                                                MsgKey::SidebarCtrlRecActReplaying
                                            } else {
                                                MsgKey::SidebarCtrlRecActReplay
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .id("ctrl-rec-clear")
                                        .whitespace_nowrap()
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if has_recorded {
                                            theme::text_muted()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .when(has_recorded, |b| {
                                            b.cursor_pointer().hover(|s| {
                                                s.bg(theme::bg_hover()).text_color(theme::text_white())
                                            })
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(ref s) = this.active_session {
                                                s.clear_recorded_actions();
                                                this.refresh_all_snapshots(cx);
                                            }
                                        }))
                                        .child(i18n::t(lang, MsgKey::CommonClear)),
                                )
                                .into_any_element(),
                        ),
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .when(wb.recorded_actions.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlRecActEmpty)),
                                )
                            })
                            .children(wb.recorded_actions.iter().rev().take(12).map(|rec| {
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_input())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_secondary())
                                    .child(rec.label.clone())
                            })),
                    ),
                ),
        )
}

fn coord_input(
    label: &'static str,
    state: &gpui::Entity<gpui_component::input::InputState>,
) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_2XS))
                .text_color(theme::text_dim())
                .child(label),
        )
        .child(theme::styled_compact_input(state))
}

const KEY_DECK_QUICK_SUGGESTIONS: [(MsgKey, &str, MsgKey); 4] = [
    (
        MsgKey::SidebarCtrlKdSugClipLabel,
        "Win+V",
        MsgKey::SidebarCtrlKdSugClipDesc,
    ),
    (
        MsgKey::SidebarCtrlKdSugPaletteLabel,
        "Ctrl+Shift+P",
        MsgKey::SidebarCtrlKdSugPaletteDesc,
    ),
    (
        MsgKey::SidebarCtrlKdSugSnipLabel,
        "Win+Shift+S",
        MsgKey::SidebarCtrlKdSugSnipDesc,
    ),
    (
        MsgKey::SidebarCtrlKdSugTermLabel,
        "Ctrl+Alt+T",
        MsgKey::SidebarCtrlKdSugTermDesc,
    ),
];

fn render_key_deck_card(
    wb: &VersyxDeskWorkbench,
    has_session: bool,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let active_host_name = wb.active_host().map(|h| h.name.clone());
    let has_active_host = active_host_name.is_some();
    let effective_scope = if wb.key_deck_scope == KeyDeckScope::ThisHost && !has_active_host {
        KeyDeckScope::Global
    } else {
        wb.key_deck_scope
    };
    let editing = wb.key_deck_edit_open;

    let header_right = div()
        .flex()
        .items_center()
        .gap(px(5.))
        .child(
            div()
                .id("ctrl-kd-toggle-edit")
                .whitespace_nowrap()
                .h(px(22.))
                .px(px(7.))
                .rounded(px(theme::RADIUS_XS))
                .bg(if editing {
                    theme::bg_selected()
                } else {
                    theme::bg_pill()
                })
                .border_1()
                .border_color(if editing {
                    theme::border_strong()
                } else {
                    theme::border_subtle()
                })
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(theme::TEXT_2XS))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if editing {
                    theme::text_white()
                } else {
                    theme::text_secondary()
                })
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_pill_hover()).text_color(theme::text_white()))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.key_deck_edit_open = !this.key_deck_edit_open;
                    if !this.key_deck_edit_open {
                        this.cancel_edit_key_deck_entry(window, cx);
                    } else {
                        cx.notify();
                    }
                }))
                .child(i18n::t(
                    lang,
                    if editing {
                        MsgKey::CommonDone
                    } else {
                        MsgKey::SidebarCtrlKdCustomize
                    },
                )),
        )
        .into_any_element();

    let body = if !editing {
        let entries = wb.effective_key_deck_entries();
        if entries.is_empty() {
            div()
                .w_full()
                .py(px(10.))
                .px(px(8.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_input())
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_muted())
                        .child(i18n::t(lang, MsgKey::SidebarCtrlKdEmpty)),
                )
                .child(
                    div()
                        .id("ctrl-kd-empty-add")
                        .whitespace_nowrap()
                        .px(px(9.))
                        .py(px(4.))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(theme::bg_pill())
                        .border_1()
                        .border_color(theme::border_hairline())
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_primary())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_pill_hover()).text_color(theme::text_white()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.key_deck_edit_open = true;
                            cx.notify();
                        }))
                        .child(i18n::t(lang, MsgKey::SidebarCtrlKdAddBtn)),
                )
                .into_any_element()
        } else {
            div()
                .w_full()
                .grid()
                .grid_cols(2)
                .gap(px(6.))
                .children(entries.into_iter().enumerate().map(|(ix, (sc, is_host))| {
                    let keys = sc.keys.clone();
                    let combo = format_key_deck_combo(&sc.keys);
                    let desc_tip = sc.description.clone();
                    let label = sc.label.clone();
                    div()
                        .id(("ctrl-sc", ix))
                        .w_full()
                        .min_w_0()
                        .px(px(9.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_input())
                        .border_1()
                        .border_color(if is_host {
                            theme::border_strong()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_card_hover()))
                        .when_some(desc_tip, |el, tip| {
                            el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.active_session.is_none() {
                                this.show_toast(
                                    i18n::t(
                                        this.resolved_language,
                                        MsgKey::SidebarChatToastConnectFirst,
                                    )
                                    .into_owned(),
                                    "warning",
                                    cx,
                                );
                                return;
                            }
                            this.send_human_hotkey_strings(&keys, cx);
                        }))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if has_session {
                                            theme::text_primary()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child(label),
                                )
                                .when(is_host, |row| {
                                    row.child(
                                        div()
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .px(px(4.))
                                            .py(px(0.5))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(theme::bg_selected())
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(9.))
                                            .text_color(theme::text_secondary())
                                            .child(i18n::t(lang, MsgKey::SidebarPbScopeHostUpper)),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_muted())
                                .child(combo),
                        )
                }))
                .into_any_element()
        }
    } else {
        let scoped_entries = match effective_scope {
            KeyDeckScope::Global => wb.sanitized_config.key_deck.clone(),
            KeyDeckScope::ThisHost => wb.active_host_key_deck(),
        };
        let entry_count = scoped_entries.len();
        let chord_draft = wb.control_inputs.key_deck_chord.read(cx).value().to_string();
        let chord_preview: Option<Result<String, String>> = if chord_draft.trim().is_empty() {
            None
        } else {
            Some(parse_key_deck_chord(&chord_draft).map(|k| format_key_deck_combo(&k)))
        };
        let visible_key_deck_error = wb.key_deck_error.as_ref().and_then(|err| {
            let duplicate = matches!(&chord_preview, Some(Err(pe)) if pe == err);
            (!duplicate).then(|| err.clone())
        });
        let is_updating = wb.key_deck_editing_id.is_some();
        let global_cnt_str = i18n::format_integer(lang.locale, wb.sanitized_config.key_deck.len() as u64);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            // Scope toggle bar (Global vs This Host) + Reset Defaults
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
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .id("ctrl-kd-scope-global")
                                    .whitespace_nowrap()
                                    .h(px(22.))
                                    .px(px(8.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if effective_scope == KeyDeckScope::Global {
                                        theme::bg_selected()
                                    } else {
                                        theme::bg_input()
                                    })
                                    .border_1()
                                    .border_color(if effective_scope == KeyDeckScope::Global {
                                        theme::border_strong()
                                    } else {
                                        theme::border_subtle()
                                    })
                                    .flex()
                                    .items_center()
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(if effective_scope == KeyDeckScope::Global {
                                        theme::text_white()
                                    } else {
                                        theme::text_muted()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(theme::text_white()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.set_key_deck_scope(KeyDeckScope::Global, window, cx);
                                    }))
                                    .child(i18n::t_fmt(
                                        lang,
                                        MsgKey::SidebarCtrlKdScopeGlobal,
                                        &[("count", &global_cnt_str)],
                                    )),
                            )
                            .when(has_active_host, |row| {
                                let host_count_str = i18n::format_integer(
                                    lang.locale,
                                    wb.active_host_key_deck().len() as u64,
                                );
                                row.child(
                                    div()
                                        .id("ctrl-kd-scope-host")
                                        .whitespace_nowrap()
                                        .h(px(22.))
                                        .px(px(8.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(if effective_scope == KeyDeckScope::ThisHost {
                                            theme::bg_selected()
                                        } else {
                                            theme::bg_input()
                                        })
                                        .border_1()
                                        .border_color(if effective_scope == KeyDeckScope::ThisHost {
                                            theme::border_strong()
                                        } else {
                                            theme::border_subtle()
                                        })
                                        .flex()
                                        .items_center()
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(if effective_scope == KeyDeckScope::ThisHost {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(theme::text_white()))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.set_key_deck_scope(
                                                KeyDeckScope::ThisHost,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(i18n::t_fmt(
                                            lang,
                                            MsgKey::SidebarCtrlKdScopeHost,
                                            &[("count", &host_count_str)],
                                        )),
                                )
                            }),
                    )
                    .when(effective_scope == KeyDeckScope::Global, |row| {
                        row.child(
                            div()
                                .id("ctrl-kd-reset-defaults")
                                .whitespace_nowrap()
                                .h(px(22.))
                                .px(px(7.))
                                .rounded(px(theme::RADIUS_XS))
                                .flex()
                                .items_center()
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_muted())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_hover()).text_color(theme::text_white())
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reset_global_key_deck(window, cx);
                                }))
                                .child(i18n::t(lang, MsgKey::SidebarCtrlKdReset)),
                        )
                    }),
            )
            // Scope hint for per-host shortcuts
            .when(effective_scope == KeyDeckScope::ThisHost, |col| {
                let hname = active_host_name.clone().unwrap_or_default();
                col.child(
                    div()
                        .w_full()
                        .truncate()
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(i18n::t_fmt(
                            lang,
                            MsgKey::SidebarCtrlKdPinnedHint,
                            &[("host", &hname)],
                        )),
                )
            })
            // Inline Add / Edit form
            .child(
                div()
                    .w_full()
                    .p(px(8.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::bg_input())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_secondary())
                                    .child(i18n::t(
                                        lang,
                                        if is_updating {
                                            MsgKey::SidebarCtrlKdEditHdr
                                        } else {
                                            MsgKey::SidebarCtrlKdAddHdr
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_dim())
                                    .child(format!(
                                        "{}/{}",
                                        i18n::format_integer(lang.locale, entry_count as u64),
                                        i18n::format_integer(
                                            lang.locale,
                                            MAX_KEY_DECK_ENTRIES as u64
                                        ),
                                    )),
                            ),
                    )
                    .child(theme::styled_compact_input(&wb.control_inputs.key_deck_label))
                    .child(theme::styled_compact_input(&wb.control_inputs.key_deck_chord))
                    .when_some(chord_preview, |col, res| match res {
                        Ok(pretty) => col.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(5.))
                                        .rounded_full()
                                        .bg(theme::signal_live()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::signal_live_text())
                                        .child(i18n::t_fmt(
                                            lang,
                                            MsgKey::SidebarCtrlKdParsed,
                                            &[("combo", &pretty)],
                                        )),
                                ),
                        ),
                        Err(err) => col.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::rose_300())
                                .child(err),
                        ),
                    })
                    .child(theme::styled_compact_input(&wb.control_inputs.key_deck_desc))
                    // Quick suggestion chips (only shown when adding a new shortcut)
                    .when(!is_updating, |col| {
                        col.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .children(KEY_DECK_QUICK_SUGGESTIONS.iter().enumerate().map(
                                    |(idx, (lbl_key, chord, desc_key))| {
                                        let lbl = i18n::t(lang, *lbl_key).into_owned();
                                        let chord = *chord;
                                        let desc = i18n::t(lang, *desc_key).into_owned();
                                        div()
                                            .id(("ctrl-kd-preset", idx))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(theme::bg_pill())
                                            .border_1()
                                            .border_color(theme::border_subtle())
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(10.))
                                            .text_color(theme::text_muted())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.apply_key_deck_chord_preset(
                                                    &lbl, chord, &desc, window, cx,
                                                );
                                            }))
                                            .child(format!("+ {chord}"))
                                    },
                                )),
                        )
                    })
                    .when_some(visible_key_deck_error, |col, err| {
                        col.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(theme::TEXT_2XS))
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
                            .when(is_updating, |row| {
                                row.child(
                                    div()
                                        .id("ctrl-kd-cancel-edit")
                                        .whitespace_nowrap()
                                        .h(px(24.))
                                        .px(px(8.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .flex()
                                        .items_center()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_muted())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_hover())
                                                .text_color(theme::text_white())
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.cancel_edit_key_deck_entry(window, cx);
                                        }))
                                        .child(i18n::t(lang, MsgKey::CommonCancel)),
                                )
                            })
                            .child(
                                div()
                                    .id("ctrl-kd-save")
                                    .whitespace_nowrap()
                                    .h(px(24.))
                                    .px(px(10.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::btn_elevated_bg())
                                    .flex()
                                    .items_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::btn_elevated_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_key_deck_entry(window, cx);
                                    }))
                                    .child(i18n::t(
                                        lang,
                                        if is_updating {
                                            MsgKey::SidebarCtrlKdUpdate
                                        } else {
                                            MsgKey::SidebarCtrlKdAddSubmit
                                        },
                                    )),
                            ),
                    ),
            )
            // Reorderable / editable list
            .child(if scoped_entries.is_empty() {
                div()
                    .w_full()
                    .py(px(6.))
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::text_dim())
                    .child(i18n::t(
                        lang,
                        if effective_scope == KeyDeckScope::ThisHost {
                            MsgKey::SidebarCtrlKdEmptyHost
                        } else {
                            MsgKey::SidebarCtrlKdEmptyGlobal
                        },
                    ))
                    .into_any_element()
            } else {
                let total = scoped_entries.len();
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(scoped_entries.into_iter().enumerate().map(|(ix, entry)| {
                        let id_up = entry.id.clone();
                        let id_dn = entry.id.clone();
                        let id_del = entry.id.clone();
                        let entry_edit = entry.clone();
                        let is_selected = wb.key_deck_editing_id.as_deref() == Some(entry.id.as_str());
                        let combo = format_key_deck_combo(&entry.keys);
                        let can_up = ix > 0;
                        let can_dn = ix + 1 < total;
                        div()
                            .w_full()
                            .min_w_0()
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(if is_selected {
                                theme::bg_selected()
                            } else {
                                theme::bg_input()
                            })
                            .border_1()
                            .border_color(if is_selected {
                                theme::border_strong()
                            } else {
                                theme::border_subtle()
                            })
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
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_primary())
                                            .child(entry.label),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_muted())
                                            .child(combo),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .id(("ctrl-kd-up", ix))
                                            .size(px(20.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(11.))
                                            .text_color(if can_up {
                                                theme::text_secondary()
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
                                                            this.move_key_deck_entry(
                                                                effective_scope,
                                                                &id_up,
                                                                -1,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                            })
                                            .child("↑"),
                                    )
                                    .child(
                                        div()
                                            .id(("ctrl-kd-dn", ix))
                                            .size(px(20.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(11.))
                                            .text_color(if can_dn {
                                                theme::text_secondary()
                                            } else {
                                                theme::text_dim()
                                            })
                                            .when(can_dn, |el| {
                                                el.cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(theme::bg_hover())
                                                            .text_color(theme::text_white())
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.move_key_deck_entry(
                                                                effective_scope,
                                                                &id_dn,
                                                                1,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                            })
                                            .child("↓"),
                                    )
                                    .child(
                                        div()
                                            .id(("ctrl-kd-edit", ix))
                                            .whitespace_nowrap()
                                            .px(px(5.))
                                            .h(px(20.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .flex()
                                            .items_center()
                                            .text_size(px(10.))
                                            .text_color(theme::text_secondary())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.start_edit_key_deck_entry(
                                                    effective_scope,
                                                    &entry_edit,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(i18n::t(lang, MsgKey::SidebarCtrlKdEdit)),
                                    )
                                    .child(
                                        div()
                                            .id(("ctrl-kd-del", ix))
                                            .size(px(20.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(theme::text_dim())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::rose_bg()).text_color(theme::rose_300())
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.delete_key_deck_entry(
                                                    effective_scope,
                                                    &id_del,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(Icon::new(IconName::Close).size(px(10.))),
                                    ),
                            )
                    }))
                    .into_any_element()
            })
            .into_any_element()
    };

    section_card(i18n::t(lang, MsgKey::SidebarCtrlKdTitle), Some(header_right), body)
}

fn section_card(
    title: impl Into<gpui::SharedString>,
    header_right: Option<gpui::AnyElement>,
    body: impl IntoElement,
) -> impl IntoElement {
    div()
        .w_full()
        .min_w_0()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::TEXT_SM))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .child(title.into()),
                )
                .when_some(header_right, |h, r| h.child(r)),
        )
        .child(body)
}

fn copy_snippet_row(
    wb: &VersyxDeskWorkbench,
    ix: usize,
    tag: &'static str,
    label: String,
    value: String,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let lang = wb.resolved_language;
    let copied = wb.is_copied(tag);
    let val_copy = value.clone();
    div()
        .px(px(9.))
        .py(px(6.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_input())
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(label),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_primary())
                        .child(value),
                ),
        )
        .child(
            div()
                .id(("copy-snip", ix))
                .flex_none()
                .whitespace_nowrap()
                .px(px(7.))
                .py(px(3.))
                .rounded(px(theme::RADIUS_SM))
                .text_size(px(theme::TEXT_XS))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if copied {
                    theme::signal_live_text()
                } else {
                    theme::text_muted()
                })
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_to_local(tag, &val_copy, cx);
                }))
                .child(i18n::t(
                    lang,
                    if copied {
                        MsgKey::CommonCopied
                    } else {
                        MsgKey::CommonCopy
                    },
                )),
        )
}

fn render_ui_automation_status_row(
    status: &UiAutomationStatus,
    lang: ResolvedLanguage,
) -> impl IntoElement {
    let (badge_bg, badge_border, badge_text, icon_col) = match status.tone {
        UiAutomationUiTone::Live => (
            theme::signal_live_bg(),
            theme::signal_live_border(),
            theme::signal_live_text(),
            theme::signal_live_text(),
        ),
        UiAutomationUiTone::Amber => (
            theme::amber_bg(),
            theme::amber_border(),
            theme::amber_200(),
            theme::amber_400(),
        ),
        UiAutomationUiTone::Neutral => (
            theme::bg_elevated(),
            theme::border_hairline(),
            theme::text_primary(),
            theme::text_secondary(),
        ),
        UiAutomationUiTone::Muted => (
            theme::bg_elevated(),
            theme::border_subtle(),
            theme::text_muted(),
            theme::text_dim(),
        ),
    };
    div()
        .w_full()
        .min_w_0()
        .px(px(9.))
        .py(px(7.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_input())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(4.))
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
                            Icon::new(VersyxIcon::ScanSearch)
                                .size(px(12.))
                                .flex_none()
                                .text_color(icon_col),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(i18n::t(lang, MsgKey::SidebarCtrlUiaTitle)),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .px(px(6.))
                        .py(px(1.5))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(badge_bg)
                        .border_1()
                        .border_color(badge_border)
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(badge_text)
                        .child(status.badge.clone()),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_size(px(theme::TEXT_2XS))
                .text_color(if status.tone == UiAutomationUiTone::Amber {
                    theme::text_secondary()
                } else {
                    theme::text_dim()
                })
                .child(status.detail.clone()),
        )
}

fn render_remote_host_update_card(
    model: RemoteHostUpdateCardModel,
    lang: ResolvedLanguage,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    match model {
        RemoteHostUpdateCardModel::InProgress {
            title,
            phase_badge,
            target_badge,
            install_mode_label,
            message,
            progress_fraction,
            bytes_label,
            subline,
        } => div()
            .w_full()
            .min_w_0()
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::bg_card())
            .border_1()
            .border_color(theme::border_strong())
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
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
                            .gap(px(6.))
                            .child(
                                Icon::new(VersyxIcon::Download)
                                    .size(px(13.))
                                    .flex_none()
                                    .text_color(theme::signal_live_text()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::TEXT_SM))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .px(px(6.))
                            .py(px(1.5))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(theme::signal_live_bg())
                            .border_1()
                            .border_color(theme::signal_live_border())
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_2XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::signal_live_text())
                            .child(phase_badge),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::text_primary())
                    .child(message),
            )
            .when_some(progress_fraction, |card, frac| {
                card.child(
                    div()
                        .w_full()
                        .h(px(4.))
                        .rounded_full()
                        .bg(theme::bg_input())
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(frac.clamp(0.02, 1.0)))
                                .rounded_full()
                                .bg(theme::signal_live()),
                        ),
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
                            .font_family(if bytes_label.is_some() {
                                theme::MONO_FONT
                            } else {
                                theme::UI_FONT
                            })
                            .text_size(px(theme::TEXT_2XS))
                            .text_color(theme::text_dim())
                            .child(bytes_label.unwrap_or(subline)),
                    )
                    .when_some(target_badge.or(install_mode_label), |row, meta| {
                        row.child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_muted())
                                .child(meta),
                        )
                    }),
            ),
        RemoteHostUpdateCardModel::Failed {
            target_badge,
            error,
            can_retry,
            retry_target,
        } => div()
            .w_full()
            .min_w_0()
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::rose_bg())
            .border_1()
            .border_color(theme::rose_border())
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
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
                            .gap(px(6.))
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(13.))
                                    .flex_none()
                                    .text_color(theme::rose_400()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::TEXT_SM))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::rose_200())
                                    .child(i18n::t(lang, MsgKey::SidebarCtrlUpdFailedTitle)),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when_some(target_badge, |row, badge| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .px(px(6.))
                                        .py(px(1.5))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(theme::bg_input())
                                        .border_1()
                                        .border_color(theme::rose_border())
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::rose_200())
                                        .child(badge),
                                )
                            })
                            .child(
                                div()
                                    .id("ctrl-remote-update-dismiss-failed")
                                    .flex_none()
                                    .p(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dismiss_remote_host_update_status(cx);
                                    }))
                                    .child(
                                        Icon::new(IconName::Close)
                                            .size(px(11.))
                                            .text_color(theme::rose_300()),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::rose_200())
                    .child(error),
            )
            .when(can_retry, |card| {
                let target_clone = retry_target.clone();
                card.child(
                    div()
                        .id("ctrl-remote-host-update-retry")
                        .w_full()
                        .h(px(28.))
                        .mt(px(2.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::btn_primary_bg())
                        .border_1()
                        .border_color(theme::btn_primary_border())
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme::btn_primary_hover())
                                .border_color(theme::btn_primary_border_hover())
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.trigger_remote_host_update(target_clone.clone(), cx);
                        }))
                        .child(
                            Icon::new(VersyxIcon::RefreshCw)
                                .size(px(12.))
                                .text_color(theme::text_white()),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .child(i18n::t(lang, MsgKey::SidebarCtrlUpdRetryBtn)),
                        ),
                )
            }),
        RemoteHostUpdateCardModel::UpToDate {
            host_badge,
            message,
        } => div()
            .w_full()
            .min_w_0()
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::signal_live_bg())
            .border_1()
            .border_color(theme::signal_live_border())
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(4.))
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
                            .gap(px(6.))
                            .child(
                                Icon::new(IconName::CircleCheck)
                                    .size(px(13.))
                                    .flex_none()
                                    .text_color(theme::signal_live_text()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::TEXT_SM))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::signal_live_text())
                                    .child(i18n::t(lang, MsgKey::SidebarCtrlUpdUpToDateTitle)),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when_some(host_badge, |row, badge| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .px(px(6.))
                                        .py(px(1.5))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(theme::bg_input())
                                        .border_1()
                                        .border_color(theme::signal_live_border())
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::signal_live_text())
                                        .child(badge),
                                )
                            })
                            .child(
                                div()
                                    .id("ctrl-remote-update-dismiss-uptodate")
                                    .flex_none()
                                    .p(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.dismiss_remote_host_update_status(cx);
                                    }))
                                    .child(
                                        Icon::new(IconName::Close)
                                            .size(px(11.))
                                            .text_color(theme::text_muted()),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::text_secondary())
                    .child(message),
            ),
        RemoteHostUpdateCardModel::Available {
            notice,
            can_trigger,
            opt_in_blocked,
            install_mode_label,
            target_semver,
        } => div()
            .w_full()
            .min_w_0()
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::amber_bg())
            .border_1()
            .border_color(theme::amber_border())
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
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
                            .gap(px(6.))
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(13.))
                                    .flex_none()
                                    .text_color(theme::amber_400()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::TEXT_SM))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::amber_200())
                                    .child(notice.title),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .px(px(6.))
                            .py(px(1.5))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(theme::bg_input())
                            .border_1()
                            .border_color(theme::amber_border())
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_2XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::amber_200())
                            .child(notice.host_badge),
                    ),
            )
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
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::amber_400())
                            .child(notice.summary),
                    )
                    .when_some(install_mode_label, |row, mode_lbl| {
                        row.child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_muted())
                                .child(mode_lbl),
                        )
                    }),
            )
            .when(can_trigger, |card| {
                let target_arg = target_semver.clone();
                let btn_label = i18n::t_fmt(
                    lang,
                    MsgKey::SidebarCtrlUpdUpdateBtn,
                    &[("version", &notice.target_version)],
                );
                card.child(
                    div()
                        .id("ctrl-remote-host-update-btn")
                        .w_full()
                        .h(px(28.))
                        .mt(px(2.))
                        .px(px(8.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::btn_primary_bg())
                        .border_1()
                        .border_color(theme::btn_primary_border())
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme::btn_primary_hover())
                                .border_color(theme::btn_primary_border_hover())
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.trigger_remote_host_update(target_arg.clone(), cx);
                        }))
                        .child(
                            Icon::new(VersyxIcon::Download)
                                .size(px(12.))
                                .flex_none()
                                .text_color(theme::text_white()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .child(btn_label),
                        ),
                )
            })
            .when(!can_trigger, |card| {
                card.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_secondary())
                        .child(i18n::t(
                            lang,
                            if opt_in_blocked {
                                MsgKey::SidebarCtrlHostUpdateOptInGuidance
                            } else {
                                MsgKey::SidebarCtrlHostUpdateManualGuidance
                            },
                        )),
                )
            }),
    }
}

fn render_region_watchers_card(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    has_session: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let lang = wb.resolved_language;
    let active_sid = active_info.map(|i| i.id.as_str());
    let active_host_id = active_info.map(|i| i.host_id.as_str()).unwrap_or("");
    let session_watchers: Vec<_> = wb
        .all_watchers
        .iter()
        .filter(|w| active_sid == Some(w.session_id.as_str()))
        .cloned()
        .collect();
    let count = session_watchers.len();
    let eligible_playbooks: Vec<_> = wb
        .playbooks
        .iter()
        .filter(|pb| playbook_eligible_for_watcher(pb, active_host_id))
        .cloned()
        .collect();
    let draft_mode = wb.watcher_draft_mode;
    let draft_ocr_mode = wb.watcher_draft_ocr_mode;
    let draw_tip = i18n::t(lang, MsgKey::SidebarCtrlRwDrawTip).into_owned();

    div()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(10.))
        // Header row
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
                                .text_color(theme::text_secondary())
                                .child(i18n::t(lang, MsgKey::SidebarCtrlRwTitle)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(0.5))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if count > 0 {
                                    theme::signal_live_bg()
                                } else {
                                    theme::bg_pill()
                                })
                                .font_family(theme::MONO_FONT)
                                .text_size(px(9.5))
                                .text_color(if count > 0 {
                                    theme::signal_live_text()
                                } else {
                                    theme::text_muted()
                                })
                                .child(format!(
                                    "{}/{}",
                                    i18n::format_integer(lang.locale, count as u64),
                                    i18n::format_integer(
                                        lang.locale,
                                        MAX_WATCHERS_PER_SESSION as u64
                                    ),
                                )),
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
                                .id("rw-draw-btn")
                                .whitespace_nowrap()
                                .px(px(7.))
                                .py(px(2.5))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if has_session {
                                    theme::signal_live_bg()
                                } else {
                                    theme::bg_pill()
                                })
                                .border_1()
                                .border_color(if has_session {
                                    theme::signal_live_border()
                                } else {
                                    theme::border_subtle()
                                })
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if has_session {
                                    theme::signal_live_text()
                                } else {
                                    theme::text_dim()
                                })
                                .when(has_session, |b| {
                                    b.cursor_pointer().hover(|s| s.bg(rgba(0x22c55e33)))
                                })
                                .tooltip(move |window, cx| {
                                    Tooltip::new(draw_tip.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_viewport_draw(
                                        ViewportDrawTarget::RegionWatcher,
                                        window,
                                        cx,
                                    );
                                }))
                                .child(Icon::new(IconName::Frame).size(px(10.5)))
                                .child(i18n::t(lang, MsgKey::SidebarCtrlRwDrawBtn)),
                        ),
                ),
        )
        // Subtitle hint when empty & form closed
        .when(session_watchers.is_empty() && !wb.watcher_form_open, |card| {
            card.child(
                div()
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::text_muted())
                    .child(i18n::t(lang, MsgKey::SidebarCtrlRwEmptyHint)),
            )
        })
        // Inline Region Watcher Creator
        .when(wb.watcher_form_open, |card| {
            let region_summary = match (wb.watcher_draft_region, wb.watcher_draft_region_name.as_deref()) {
                (Some(r), Some(rn)) => {
                    format!("{rn} · {}×{} @ ({}, {})", r.width, r.height, r.x, r.y)
                }
                (Some(r), None) => format!("{}×{} @ ({}, {})", r.width, r.height, r.x, r.y),
                (None, _) => i18n::t(lang, MsgKey::SidebarCtrlRwNoRegion).into_owned(),
            };
            let has_region = wb.watcher_draft_region.is_some();

            card.child(
                div()
                    .w_full()
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(theme::signal_live_border())
                    .p(px(9.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    // Name input
                    .child(theme::styled_input(&wb.control_inputs.watcher_name))
                    // Selected region badge + redraw
                    .child(
                        div()
                            .w_full()
                            .px(px(7.))
                            .py(px(5.))
                            .rounded(px(theme::RADIUS_XS))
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
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.))
                                    .text_color(if has_region {
                                        theme::signal_live_text()
                                    } else {
                                        theme::text_muted()
                                    })
                                    .child(region_summary),
                            )
                            .child(
                                div()
                                    .id("rw-redraw-btn")
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .px(px(6.))
                                    .py(px(1.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_pill())
                                    .text_size(px(10.))
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.start_viewport_draw(
                                            ViewportDrawTarget::RegionWatcher,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(i18n::t(lang, MsgKey::SidebarCtrlRegionsDraw)),
                            ),
                    )
                    // Trigger Mode segmented pills
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(3.))
                            .children([
                                (
                                    0usize,
                                    MsgKey::SidebarCtrlRwModeSettle,
                                    RegionWatcherTriggerMode::VisualSettle,
                                ),
                                (
                                    1usize,
                                    MsgKey::SidebarCtrlRwModeChange,
                                    RegionWatcherTriggerMode::VisualChange,
                                ),
                                (
                                    2usize,
                                    MsgKey::SidebarCtrlRwModeOcr,
                                    RegionWatcherTriggerMode::OcrMatch,
                                ),
                            ]
                            .into_iter()
                            .map(|(ix, lbl_key, mode)| {
                                let active = draft_mode == mode;
                                div()
                                    .id(("rw-mode", ix))
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(4.))
                                    .py(px(3.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if active {
                                        theme::bg_selected()
                                    } else {
                                        theme::bg_input()
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        theme::border_strong()
                                    } else {
                                        theme::border_subtle()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if active {
                                        theme::text_white()
                                    } else {
                                        theme::text_muted()
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.watcher_draft_mode = mode;
                                        this.watcher_form_error = None;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .child(i18n::t(lang, lbl_key)),
                                    )
                            })),
                    )
                    // VisualSettle quiet duration presets
                    .when(draft_mode == RegionWatcherTriggerMode::VisualSettle, |form| {
                        form.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(10.))
                                        .text_color(theme::text_muted())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlRwQuietFor)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .children([1_000u64, 3_000, 5_000, 10_000].into_iter().enumerate().map(|(ix, ms)| {
                                            let active = wb.watcher_draft_quiet_ms == ms;
                                            let sec_str = i18n::format_integer(lang.locale, ms / 1000);
                                            let lbl = i18n::t_fmt(
                                                lang,
                                                MsgKey::SidebarAgentDurSec,
                                                &[("sec", &sec_str)],
                                            );
                                            div()
                                                .id(("rw-quiet", ix))
                                                .whitespace_nowrap()
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded(px(theme::RADIUS_XS))
                                                .bg(if active {
                                                    theme::bg_selected()
                                                } else {
                                                    theme::bg_input()
                                                })
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(10.))
                                                .text_color(if active {
                                                    theme::text_white()
                                                } else {
                                                    theme::text_muted()
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.watcher_draft_quiet_ms = ms;
                                                    cx.notify();
                                                }))
                                                .child(lbl)
                                        })),
                                ),
                        )
                    })
                    // OCR Text match options
                    .when(draft_mode == RegionWatcherTriggerMode::OcrMatch, |form| {
                        form.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(theme::styled_input(&wb.control_inputs.watcher_ocr_pattern))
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
                                                .flex()
                                                .items_center()
                                                .gap(px(3.))
                                                .children([
                                                    (
                                                        0usize,
                                                        MsgKey::SidebarCtrlRwOcrContains,
                                                        OcrMatchMode::Contains,
                                                    ),
                                                    (
                                                        1usize,
                                                        MsgKey::SidebarCtrlRwOcrExact,
                                                        OcrMatchMode::Exact,
                                                    ),
                                                    (
                                                        2usize,
                                                        MsgKey::SidebarCtrlRwOcrWildcard,
                                                        OcrMatchMode::Wildcard,
                                                    ),
                                                ]
                                                .into_iter()
                                                .map(|(ix, lbl_key, om)| {
                                                    let active = draft_ocr_mode == om;
                                                    div()
                                                        .id(("rw-om", ix))
                                                        .whitespace_nowrap()
                                                        .px(px(5.5))
                                                        .py(px(1.5))
                                                        .rounded(px(theme::RADIUS_XS))
                                                        .bg(if active {
                                                            theme::bg_selected()
                                                        } else {
                                                            theme::bg_input()
                                                        })
                                                        .text_size(px(10.))
                                                        .text_color(if active {
                                                            theme::text_white()
                                                        } else {
                                                            theme::text_muted()
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.watcher_draft_ocr_mode = om;
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(i18n::t(lang, lbl_key))
                                                })),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .id("rw-ocr-case")
                                                        .px(px(5.))
                                                        .py(px(1.5))
                                                        .rounded(px(theme::RADIUS_XS))
                                                        .bg(if wb.watcher_draft_case_sensitive {
                                                            theme::bg_selected()
                                                        } else {
                                                            theme::bg_input()
                                                        })
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(10.))
                                                        .text_color(
                                                            if wb.watcher_draft_case_sensitive {
                                                                theme::text_white()
                                                            } else {
                                                                theme::text_dim()
                                                            },
                                                        )
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.watcher_draft_case_sensitive =
                                                                !this.watcher_draft_case_sensitive;
                                                            cx.notify();
                                                        }))
                                                        .child("Aa"),
                                                )
                                                .child(
                                                    div()
                                                        .id("rw-ocr-inv")
                                                        .whitespace_nowrap()
                                                        .px(px(5.))
                                                        .py(px(1.5))
                                                        .rounded(px(theme::RADIUS_XS))
                                                        .bg(if wb.watcher_draft_invert {
                                                            theme::amber_bg()
                                                        } else {
                                                            theme::bg_input()
                                                        })
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(10.))
                                                        .text_color(if wb.watcher_draft_invert {
                                                            theme::amber_200()
                                                        } else {
                                                            theme::text_dim()
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.watcher_draft_invert =
                                                                !this.watcher_draft_invert;
                                                            cx.notify();
                                                        }))
                                                        .child(i18n::t(
                                                            lang,
                                                            MsgKey::SidebarCtrlRwOcrInvert,
                                                        )),
                                                ),
                                        ),
                                ),
                        )
                    })
                    // Poll interval selector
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
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.))
                                    .text_color(theme::text_muted())
                                    .child(i18n::t(lang, MsgKey::SidebarCtrlRwPollEvery)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(3.))
                                    .children(
                                        [500u64, 1_500, 3_000, 5_000]
                                            .into_iter()
                                            .enumerate()
                                            .map(|(ix, ms)| {
                                                let active = wb.watcher_draft_poll_ms == ms;
                                                let sec_str = if ms.is_multiple_of(1000) {
                                                    i18n::format_integer(lang.locale, ms / 1000)
                                                } else {
                                                    i18n::format_decimal(
                                                        lang.locale,
                                                        ms as f64 / 1000.0,
                                                        1,
                                                    )
                                                };
                                                let lbl = i18n::t_fmt(
                                                    lang,
                                                    MsgKey::SidebarAgentDurSec,
                                                    &[("sec", &sec_str)],
                                                );
                                                div()
                                                    .id(("rw-poll", ix))
                                                    .whitespace_nowrap()
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(if active {
                                                        theme::bg_selected()
                                                    } else {
                                                        theme::bg_input()
                                                    })
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.))
                                                    .text_color(if active {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_muted()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.watcher_draft_poll_ms = ms;
                                                        cx.notify();
                                                    }))
                                                    .child(lbl)
                                            }),
                                    ),
                            ),
                    )
                    // Toast & Repeating toggles
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                Checkbox::new("rw-toast-chk")
                                    .xsmall()
                                    .checked(wb.watcher_draft_notify_toast)
                                    .label(
                                        i18n::t(lang, MsgKey::SidebarCtrlRwWinToast).into_owned(),
                                    )
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.watcher_draft_notify_toast = *checked;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Checkbox::new("rw-repeat-chk")
                                    .xsmall()
                                    .checked(wb.watcher_draft_repeating)
                                    .label(
                                        i18n::t(lang, MsgKey::SidebarCtrlRwRepeating).into_owned(),
                                    )
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.watcher_draft_repeating = *checked;
                                        cx.notify();
                                    })),
                            ),
                    )
                    // Optional Playbook auto-trigger selector (non-secret playbooks only)
                    .when(!eligible_playbooks.is_empty(), |form| {
                        form.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(9.5))
                                        .text_color(theme::text_dim())
                                        .child(i18n::t(lang, MsgKey::SidebarCtrlRwAutoPb)),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(3.))
                                        .child(
                                            div()
                                                .id("rw-pb-none")
                                                .whitespace_nowrap()
                                                .px(px(6.))
                                                .py(px(2.))
                                                .rounded(px(theme::RADIUS_XS))
                                                .bg(if wb.watcher_draft_playbook_id.is_none() {
                                                    theme::bg_selected()
                                                } else {
                                                    theme::bg_input()
                                                })
                                                .text_size(px(10.))
                                                .text_color(
                                                    if wb.watcher_draft_playbook_id.is_none() {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_muted()
                                                    },
                                                )
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.watcher_draft_playbook_id = None;
                                                    cx.notify();
                                                }))
                                                .child(i18n::t(lang, MsgKey::SidebarCtrlRwNone)),
                                        )
                                        .children(eligible_playbooks.iter().enumerate().map(
                                            |(ix, pb)| {
                                                let active = wb
                                                    .watcher_draft_playbook_id
                                                    .as_deref()
                                                    == Some(pb.id.as_str());
                                                let pid = pb.id.clone();
                                                let disp_pb =
                                                    localize_builtin_playbook_display(pb, lang);
                                                div()
                                                    .id(("rw-pb", ix))
                                                    .max_w(px(200.))
                                                    .truncate()
                                                    .px(px(6.))
                                                    .py(px(2.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(if active {
                                                        theme::bg_selected()
                                                    } else {
                                                        theme::bg_input()
                                                    })
                                                    .text_size(px(10.))
                                                    .text_color(if active {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_muted()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.watcher_draft_playbook_id =
                                                            Some(pid.clone());
                                                        cx.notify();
                                                    }))
                                                    .child(disp_pb.name)
                                            },
                                        )),
                                ),
                        )
                    })
                    // Error banner
                    .when_some(wb.watcher_form_error.clone(), |form, err| {
                        form.child(
                            div()
                                .w_full()
                                .px(px(7.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::rose_bg())
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::rose_200())
                                .child(err),
                        )
                    })
                    // Footer buttons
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
                                    .id("rw-cancel-btn")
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
                                        this.watcher_form_open = false;
                                        this.watcher_form_error = None;
                                        cx.notify();
                                    }))
                                    .child(i18n::t(lang, MsgKey::CommonCancel)),
                            )
                            .child(
                                div()
                                    .id("rw-arm-btn")
                                    .whitespace_nowrap()
                                    .px(px(10.))
                                    .py(px(3.5))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::signal_live_bg())
                                    .border_1()
                                    .border_color(theme::signal_live_border())
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::signal_live_text())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgba(0x22c55e33)))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.submit_create_region_watcher(window, cx);
                                    }))
                                    .child(i18n::t(lang, MsgKey::SidebarCtrlRwArmBtn)),
                            ),
                    ),
            )
        })
        // Active session watchers list
        .when(!session_watchers.is_empty(), |card| {
            card.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(session_watchers.into_iter().enumerate().map(|(ix, w)| {
                        let wid_hover = w.id.clone();
                        let wid_toggle = w.id.clone();
                        let wid_del = w.id.clone();
                        let sid_toggle = w.session_id.clone();
                        let sid_del = w.session_id.clone();
                        let is_highlighted = wb.hovered_overlay.as_ref().is_some_and(|h| {
                            matches!(h, OverlayHighlightTarget::RegionWatcher(id) if id == &w.id)
                        });
                        let (st_key, st_bg, st_col, toggle_key, toggle_act) = match w.status {
                            RegionWatcherStatus::Armed => (
                                MsgKey::SidebarCtrlRwStatusArmed,
                                theme::signal_live_bg(),
                                theme::signal_live_text(),
                                MsgKey::SidebarCtrlRwPause,
                                WatcherToggleAction::Pause,
                            ),
                            RegionWatcherStatus::Paused => (
                                MsgKey::SidebarAgentStatusPaused,
                                theme::bg_white_06(),
                                theme::text_muted(),
                                MsgKey::SidebarCtrlFtResume,
                                WatcherToggleAction::Resume,
                            ),
                            RegionWatcherStatus::Triggered => (
                                MsgKey::SidebarCtrlRwStatusTriggered,
                                theme::amber_bg(),
                                theme::amber_200(),
                                MsgKey::SidebarCtrlRwRearm,
                                WatcherToggleAction::Rearm,
                            ),
                            RegionWatcherStatus::Error => (
                                MsgKey::SidebarCtrlRwStatusError,
                                theme::rose_bg(),
                                theme::rose_300(),
                                MsgKey::SidebarCtrlRwRearm,
                                WatcherToggleAction::Rearm,
                            ),
                        };
                        let trig_desc = match &w.trigger {
                            RegionWatcherTrigger::VisualSettle { quiet_ms, .. } => {
                                let sec = i18n::format_decimal(
                                    lang.locale,
                                    *quiet_ms as f64 / 1000.0,
                                    1,
                                );
                                i18n::t_fmt(
                                    lang,
                                    MsgKey::SidebarCtrlRwTrigSettle,
                                    &[("sec", &sec)],
                                )
                            }
                            RegionWatcherTrigger::VisualChange { .. } => {
                                i18n::t(lang, MsgKey::SidebarCtrlRwModeChange).into_owned()
                            }
                            RegionWatcherTrigger::OcrMatch {
                                pattern, invert, ..
                            } => {
                                if *invert {
                                    format!("OCR !\"{pattern}\"")
                                } else {
                                    format!("OCR \"{pattern}\"")
                                }
                            }
                        };
                        let sub = format!(
                            "{trig_desc} · {}×{} ({}x)",
                            w.region.width, w.region.height, w.trigger_count
                        );
                        let snippet = w
                            .last_error
                            .clone()
                            .or_else(|| w.last_ocr_snippet.clone().filter(|s| !s.is_empty()));

                        div()
                            .id(("rw-row", ix))
                            .w_full()
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_input())
                            .border_1()
                            .border_color(if is_highlighted {
                                theme::signal_live_border()
                            } else {
                                theme::border_subtle()
                            })
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                if *hovered {
                                    this.set_hovered_overlay(
                                        Some(OverlayHighlightTarget::RegionWatcher(
                                            wid_hover.clone(),
                                        )),
                                        cx,
                                    );
                                } else if this.hovered_overlay.as_ref().is_some_and(|h| {
                                    matches!(h, OverlayHighlightTarget::RegionWatcher(id) if id == &wid_hover)
                                }) {
                                    this.set_hovered_overlay(None, cx);
                                }
                            }))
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
                                            .truncate()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_primary())
                                            .child(w.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .whitespace_nowrap()
                                                    .px(px(4.5))
                                                    .py(px(0.5))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(st_bg)
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(9.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(st_col)
                                                    .child(i18n::t(lang, st_key)),
                                            )
                                            .child(
                                                div()
                                                    .id(("rw-toggle", ix))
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
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_region_watcher(
                                                            &sid_toggle,
                                                            &wid_toggle,
                                                            toggle_act,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(i18n::t(lang, toggle_key)),
                                            )
                                            .child(
                                                div()
                                                    .id(("rw-del", ix))
                                                    .size(px(18.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_color(theme::rose_300())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::rose_bg()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.delete_region_watcher(
                                                            &sid_del, &wid_del, cx,
                                                        );
                                                    }))
                                                    .child(Icon::new(IconName::Close).size(px(10.))),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.))
                                    .text_color(theme::text_dim())
                                    .child(sub),
                            )
                            .when_some(snippet, |row, snip| {
                                row.child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(10.))
                                        .text_color(if w.last_error.is_some() {
                                            theme::rose_300()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child(snip),
                                )
                            })
                    })),
            )
        })
}

fn format_rdp_drive_action_badge_localized(action: &str, lang: ResolvedLanguage) -> String {
    let key = match action {
        "read" => MsgKey::SidebarCtrlRdpActRead,
        "write" => MsgKey::SidebarCtrlRdpActWrite,
        "create" => MsgKey::SidebarCtrlRdpActCreate,
        "mkdir" => MsgKey::SidebarCtrlRdpActMkdir,
        "rename" => MsgKey::SidebarCtrlRdpActRename,
        "delete" => MsgKey::SidebarCtrlRdpActDel,
        "local_copy" => MsgKey::SidebarCtrlRdpActCopy,
        _ => MsgKey::SidebarCtrlRdpActIo,
    };
    i18n::t(lang, key).into_owned()
}

#[cfg(test)]
fn format_rdp_drive_action_badge(action: &str) -> String {
    format_rdp_drive_action_badge_localized(action, ResolvedLanguage::ENGLISH)
}

#[cfg(test)]
mod tests {
    use super::{
        RemoteHostUpdateCardModel, RemoteHostUpdateNotice, UiAutomationUiTone,
        format_rdp_drive_action_badge, remote_host_update_card_model, remote_host_update_notice,
        ui_automation_status,
    };
    use crate::state::UpdateUiState;
    use std::path::PathBuf;
    use versyxdesk_core::desktop::native_proto::{
        HostInstallMode, HostUpdatePhase, HostUpdateStatusPayload,
    };
    use versyxdesk_core::types::{
        ControlMode, HostProtocol, McpApprovalMode, MonitorPreset, SessionInfo,
    };
    use versyxdesk_core::updater::{
        DownloadProgress, DownloadStage, StagedUpdate, UpdateReleaseInfo,
    };

    fn sample_release(version: &str) -> UpdateReleaseInfo {
        UpdateReleaseInfo {
            version: version.to_string(),
            tag_name: format!("v{version}"),
            name: format!("VersyxDesk v{version}"),
            body: String::new(),
            html_url: "https://github.com/versyxdigital/versyxdesk/releases".to_string(),
            published_at: None,
            asset_name: "VersyxDesk.exe".to_string(),
            asset_size: 1024,
            asset_download_url: "https://example.invalid/VersyxDesk.exe".to_string(),
            checksums_download_url: "https://example.invalid/SHA256SUMS.txt".to_string(),
        }
    }

    #[test]
    fn ui_automation_status_covers_all_protocol_and_host_permission_states() {
        let make_info = |protocol: HostProtocol,
                         connected: bool,
                         supported: bool,
                         allowed: bool| SessionInfo {
            id: "sess-1".into(),
            host_id: "host-1".into(),
            host_name: "DemoPC".into(),
            host_version: Some("0.1.9".into()),
            protocol,
            width: 1920,
            height: 1080,
            connected,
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
            audio_supported: false,
            audio_allowed: false,
            audio_active: false,
            audio_streaming: false,
            audio_status_message: None,
            clipboard_image_supported: false,
            clipboard_image: None,
            telemetry_supported: false,
            telemetry: None,
            ui_automation_supported: supported,
            ui_automation_allowed: allowed,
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
        };

        let idle = ui_automation_status(None);
        assert_eq!(idle.tone, UiAutomationUiTone::Muted);
        assert_eq!(idle.badge, "Idle");

        let sb = ui_automation_status(Some(&make_info(HostProtocol::Sandbox, true, true, true)));
        assert_eq!(sb.tone, UiAutomationUiTone::Live);
        assert_eq!(sb.badge, "Sandbox UIA");

        let disc = ui_automation_status(Some(&make_info(HostProtocol::Native, false, false, false)));
        assert_eq!(disc.tone, UiAutomationUiTone::Muted);
        assert_eq!(disc.badge, "Disconnected");

        let native_live =
            ui_automation_status(Some(&make_info(HostProtocol::Native, true, true, true)));
        assert_eq!(native_live.tone, UiAutomationUiTone::Live);
        assert_eq!(native_live.badge, "Native UIA");

        let blocked =
            ui_automation_status(Some(&make_info(HostProtocol::Native, true, true, false)));
        assert_eq!(blocked.tone, UiAutomationUiTone::Amber);
        assert_eq!(blocked.badge, "Blocked on Host");

        let legacy =
            ui_automation_status(Some(&make_info(HostProtocol::Native, true, false, false)));
        assert_eq!(legacy.tone, UiAutomationUiTone::Amber);
        assert_eq!(legacy.badge, "OCR Fallback");

        for proto in [HostProtocol::Rdp, HostProtocol::Vnc] {
            let ocr = ui_automation_status(Some(&make_info(proto, true, false, false)));
            assert_eq!(ocr.tone, UiAutomationUiTone::Neutral);
            assert_eq!(ocr.badge, "Local OCR");

            let disc_proto = ui_automation_status(Some(&make_info(proto, false, false, false)));
            assert_eq!(disc_proto.tone, UiAutomationUiTone::Muted);
            assert_eq!(disc_proto.badge, "Disconnected");
        }

        // Remote power card state mapping (Native-only, opt-in host policy)
        use super::{RemotePowerUiState, remote_power_ui_state};
        assert_eq!(remote_power_ui_state(None), None);
        assert_eq!(
            remote_power_ui_state(Some(&make_info(HostProtocol::Sandbox, true, true, true))),
            None
        );
        assert_eq!(
            remote_power_ui_state(Some(&make_info(HostProtocol::Rdp, true, true, true))),
            None
        );
        let mut nat = make_info(HostProtocol::Native, false, false, false);
        assert_eq!(
            remote_power_ui_state(Some(&nat)),
            Some(RemotePowerUiState::Disconnected)
        );
        nat.connected = true;
        assert_eq!(
            remote_power_ui_state(Some(&nat)),
            Some(RemotePowerUiState::LegacyHost)
        );
        nat.power_actions_supported = true;
        assert_eq!(
            remote_power_ui_state(Some(&nat)),
            Some(RemotePowerUiState::DisabledOnHost)
        );
        nat.power_actions_allowed = true;
        assert_eq!(
            remote_power_ui_state(Some(&nat)),
            Some(RemotePowerUiState::Ready)
        );
    }

    #[test]
    fn non_native_protocols_return_none() {
        for proto in [HostProtocol::Rdp, HostProtocol::Vnc, HostProtocol::Sandbox] {
            assert_eq!(
                remote_host_update_notice(proto, true, None, "0.1.5", Some("0.1.6")),
                None
            );
            assert_eq!(
                remote_host_update_notice(proto, true, Some("0.1.4"), "0.1.5", None),
                None
            );
        }
    }

    #[test]
    fn disconnected_native_returns_none() {
        assert_eq!(
            remote_host_update_notice(HostProtocol::Native, false, None, "0.1.5", Some("0.1.6")),
            None
        );
        assert_eq!(
            remote_host_update_notice(HostProtocol::Native, false, Some("0.1.4"), "0.1.5", None),
            None
        );
    }

    #[test]
    fn legacy_missing_host_version_returns_notice() {
        let notice = remote_host_update_notice(HostProtocol::Native, true, None, "0.1.5", None)
            .expect("legacy pre-0.1.5 host should trigger notice");
        assert_eq!(
            notice,
            RemoteHostUpdateNotice {
                title: "Remote host update available".to_string(),
                host_badge: "< v0.1.5".to_string(),
                target_version: "v0.1.5".to_string(),
                summary: "Host < v0.1.5 -> v0.1.5".to_string(),
                legacy_host: true,
            }
        );

        let with_release = remote_host_update_notice(
            HostProtocol::Native,
            true,
            Some("   "),
            "0.1.5",
            Some("0.1.6"),
        )
        .expect("blank host version should behave like legacy host");
        assert_eq!(with_release.target_version, "v0.1.6");
        assert_eq!(with_release.summary, "Host < v0.1.5 -> v0.1.6");
        assert!(with_release.legacy_host);

        // Pre-0.1.5 target (e.g. develop v0.1.4 with no newer known release) suppresses the notice
        // instead of emitting a misleading self-referential "Legacy host -> v0.1.4" alert.
        assert_eq!(
            remote_host_update_notice(HostProtocol::Native, true, None, "0.1.4", None),
            None
        );

        // If a >=0.1.5 stable release is known on a 0.1.4 client, "< v0.1.5" is accurate again
        let pre_intro_with_release =
            remote_host_update_notice(HostProtocol::Native, true, None, "0.1.4", Some("0.1.5"))
                .expect("legacy host with 0.1.5 target should show < v0.1.5 badge");
        assert_eq!(pre_intro_with_release.host_badge, "< v0.1.5");
        assert_eq!(pre_intro_with_release.summary, "Host < v0.1.5 -> v0.1.5");
    }

    #[test]
    fn older_host_vs_client_returns_notice() {
        let notice =
            remote_host_update_notice(HostProtocol::Native, true, Some("0.1.4"), "0.1.5", None)
                .expect("older host should trigger notice");
        assert_eq!(
            notice,
            RemoteHostUpdateNotice {
                title: "Remote host update available".to_string(),
                host_badge: "v0.1.4".to_string(),
                target_version: "v0.1.5".to_string(),
                summary: "Host v0.1.4 -> v0.1.5".to_string(),
                legacy_host: false,
            }
        );

        let v_prefixed =
            remote_host_update_notice(HostProtocol::Native, true, Some("v0.1.4"), "0.1.5", None)
                .expect("leading v prefix should normalize cleanly");
        assert_eq!(v_prefixed.host_badge, "v0.1.4");
        assert_eq!(v_prefixed.summary, "Host v0.1.4 -> v0.1.5");
    }

    #[test]
    fn host_matching_client_but_behind_github_release_returns_notice() {
        let notice = remote_host_update_notice(
            HostProtocol::Native,
            true,
            Some("0.1.5"),
            "0.1.5",
            Some("0.1.6"),
        )
        .expect("host behind latest stable GitHub release should trigger notice");
        assert_eq!(notice.host_badge, "v0.1.5");
        assert_eq!(notice.target_version, "v0.1.6");
        assert_eq!(notice.summary, "Host v0.1.5 -> v0.1.6");
        assert!(!notice.legacy_host);
    }

    #[test]
    fn up_to_date_and_newer_hosts_return_none() {
        assert_eq!(
            remote_host_update_notice(HostProtocol::Native, true, Some("0.1.5"), "0.1.5", None),
            None
        );
        assert_eq!(
            remote_host_update_notice(
                HostProtocol::Native,
                true,
                Some("0.1.5"),
                "0.1.5",
                Some("0.1.5")
            ),
            None
        );
        assert_eq!(
            remote_host_update_notice(HostProtocol::Native, true, Some("0.2.0"), "0.1.5", None),
            None
        );
        assert_eq!(
            remote_host_update_notice(
                HostProtocol::Native,
                true,
                Some("0.2.0"),
                "0.1.5",
                Some("0.1.6")
            ),
            None
        );
    }

    #[test]
    fn prerelease_latest_and_unparseable_host_versions_are_ignored() {
        assert_eq!(
            remote_host_update_notice(
                HostProtocol::Native,
                true,
                Some("0.1.5"),
                "0.1.5",
                Some("0.2.0-rc.1")
            ),
            None
        );

        let notice = remote_host_update_notice(
            HostProtocol::Native,
            true,
            Some("0.1.4"),
            "0.1.5",
            Some("0.2.0-beta.1"),
        )
        .expect("host behind client still targets client version, ignoring prerelease");
        assert_eq!(notice.target_version, "v0.1.5");
        assert_eq!(notice.summary, "Host v0.1.4 -> v0.1.5");

        assert_eq!(
            remote_host_update_notice(
                HostProtocol::Native,
                true,
                Some("dev-custom-build"),
                "0.1.5",
                Some("0.1.6")
            ),
            None
        );
    }

    #[test]
    fn update_ui_state_known_latest_version_tracks_active_release_states() {
        let rel = sample_release("0.1.6");
        assert_eq!(UpdateUiState::Idle.known_latest_version(), None);
        assert_eq!(UpdateUiState::Checking.known_latest_version(), None);
        assert_eq!(
            UpdateUiState::UpToDate {
                latest_version: Some("0.1.5".to_string())
            }
            .known_latest_version(),
            None
        );
        assert_eq!(
            UpdateUiState::Error {
                message: "network".to_string(),
                release: Some(rel.clone()),
            }
            .known_latest_version(),
            None
        );

        assert_eq!(
            UpdateUiState::Available {
                release: rel.clone()
            }
            .known_latest_version(),
            Some("0.1.6")
        );
        assert_eq!(
            UpdateUiState::Downloading {
                release: rel.clone(),
                progress: DownloadProgress {
                    downloaded_bytes: 0,
                    total_bytes: Some(1024),
                    stage: DownloadStage::DownloadingBinary,
                },
                save_only: false,
            }
            .known_latest_version(),
            Some("0.1.6")
        );
        assert_eq!(
            UpdateUiState::ReadyToInstall {
                release: rel.clone(),
                staged: StagedUpdate {
                    version: "0.1.6".to_string(),
                    staged_path: PathBuf::from("VersyxDesk.exe"),
                    sha256_hex: "0".repeat(64),
                    size_bytes: 1024,
                },
            }
            .known_latest_version(),
            Some("0.1.6")
        );
        assert_eq!(
            UpdateUiState::Installing { release: rel }.known_latest_version(),
            Some("0.1.6")
        );
    }

    #[test]
    fn remote_host_update_card_model_covers_all_capability_and_progress_states() {
        let mut info = SessionInfo {
            id: "sess-m4".into(),
            host_id: "host-m4".into(),
            host_name: "STUDIO-PC".into(),
            host_version: Some("0.1.10".into()),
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
            audio_active: false,
            audio_streaming: false,
            audio_status_message: None,
            clipboard_image_supported: true,
            clipboard_image: None,
            telemetry_supported: true,
            telemetry: None,
            ui_automation_supported: true,
            ui_automation_allowed: true,
            window_control_supported: false,
            relative_mouse_supported: false,
            pen_input_supported: false,
            precision_gesture_supported: false,
            remote_update_supported: true,
            remote_update_allowed: true,
            host_install_mode: Some(HostInstallMode::Service),
            cursor_shape_supported: true,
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
        };

        // 1. Up-to-date host with no active update shows nothing
        assert_eq!(
            remote_host_update_card_model(Some(&info), "0.1.10", None, None),
            None
        );

        // 2. Behind latest release + supported & allowed -> 1-click Available button
        match remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), None) {
            Some(RemoteHostUpdateCardModel::Available {
                can_trigger,
                opt_in_blocked,
                install_mode_label,
                target_semver,
                ..
            }) => {
                assert!(can_trigger);
                assert!(!opt_in_blocked);
                assert_eq!(install_mode_label.as_deref(), Some("SYSTEM service"));
                assert_eq!(target_semver.as_deref(), Some("0.1.11"));
            }
            other => panic!("expected 1-click Available card, got {other:?}"),
        }

        // 2b. Standalone install mode + legacy host + prerelease client target
        info.host_install_mode = Some(HostInstallMode::Standalone);
        match remote_host_update_card_model(Some(&info), "0.1.11-rc.1", None, None) {
            Some(RemoteHostUpdateCardModel::Available {
                can_trigger,
                install_mode_label,
                target_semver,
                ..
            }) => {
                assert!(
                    !can_trigger,
                    "prerelease client target must not offer unsendable 1-click trigger"
                );
                assert_eq!(install_mode_label.as_deref(), Some("Standalone EXE"));
                assert_eq!(target_semver, None);
            }
            other => panic!("expected non-triggerable prerelease Available card, got {other:?}"),
        }

        info.host_install_mode = Some(HostInstallMode::Service);
        info.remote_update_supported = false;
        info.remote_update_allowed = false;
        match remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), None) {
            Some(RemoteHostUpdateCardModel::Available {
                can_trigger,
                opt_in_blocked,
                ..
            }) => {
                assert!(!can_trigger);
                assert!(!opt_in_blocked);
            }
            other => panic!("expected legacy manual-guidance Available card, got {other:?}"),
        }

        // 3. Supported but opt-in disabled on host -> opt_in_blocked guidance
        info.remote_update_supported = true;
        info.remote_update_allowed = false;
        match remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), None) {
            Some(RemoteHostUpdateCardModel::Available {
                can_trigger,
                opt_in_blocked,
                ..
            }) => {
                assert!(!can_trigger);
                assert!(opt_in_blocked);
            }
            other => panic!("expected opt-in blocked Available card, got {other:?}"),
        }

        // 4. Active download progress computes fraction & formatted MBs; None/0 total omits bar
        info.remote_update_allowed = true;
        info.remote_update = Some(Box::new(HostUpdateStatusPayload {
            phase: HostUpdatePhase::Downloading,
            target_version: Some("0.1.11".into()),
            downloaded_bytes: 5 * 1024 * 1024,
            total_bytes: Some(10 * 1024 * 1024),
            message: Some("Downloading VersyxDesk-Host v0.1.11…".into()),
            error: None,
        }));
        match remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), None) {
            Some(RemoteHostUpdateCardModel::InProgress {
                phase_badge,
                progress_fraction,
                bytes_label,
                ..
            }) => {
                assert_eq!(phase_badge, "DOWNLOADING");
                assert!((progress_fraction.unwrap() - 0.5).abs() < 0.01);
                assert_eq!(bytes_label.as_deref(), Some("5.0 MB / 10.0 MB (50%)"));
            }
            other => panic!("expected InProgress Downloading card, got {other:?}"),
        }
        info.remote_update = Some(Box::new(HostUpdateStatusPayload {
            phase: HostUpdatePhase::Downloading,
            target_version: Some("V0.1.11".into()),
            downloaded_bytes: 1024,
            total_bytes: Some(0),
            message: None,
            error: None,
        }));
        match remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), None) {
            Some(RemoteHostUpdateCardModel::InProgress {
                target_badge,
                progress_fraction,
                bytes_label,
                ..
            }) => {
                assert_eq!(target_badge.as_deref(), Some("v0.1.11"));
                assert_eq!(progress_fraction, None);
                assert_eq!(bytes_label, None);
            }
            other => panic!("expected Downloading without progress bar when total==0, got {other:?}"),
        }

        // 4b. Checking/Verifying hidden when disconnected, Installing/Restarting preserved
        info.connected = false;
        for hidden_phase in [
            HostUpdatePhase::Checking,
            HostUpdatePhase::Downloading,
            HostUpdatePhase::Verifying,
        ] {
            info.remote_update = Some(Box::new(HostUpdateStatusPayload {
                phase: hidden_phase,
                target_version: Some("0.1.11".into()),
                downloaded_bytes: 0,
                total_bytes: None,
                message: None,
                error: None,
            }));
            assert_eq!(
                remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), None),
                None
            );
        }
        for preserved_phase in [HostUpdatePhase::Installing, HostUpdatePhase::Restarting] {
            info.remote_update = Some(Box::new(HostUpdateStatusPayload {
                phase: preserved_phase,
                target_version: Some("0.1.11".into()),
                downloaded_bytes: 0,
                total_bytes: None,
                message: None,
                error: None,
            }));
            assert!(matches!(
                remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), None),
                Some(RemoteHostUpdateCardModel::InProgress { .. })
            ));
        }

        // 5. Failed state validates retry_target, suppresses when disconnected, and respects dismiss
        let failed_status = HostUpdateStatusPayload {
            phase: HostUpdatePhase::Failed,
            target_version: Some("0.2.0-rc.1+build".into()),
            downloaded_bytes: 0,
            total_bytes: None,
            message: None,
            error: Some("GitHub API rate limit exceeded".into()),
        };
        info.remote_update = Some(Box::new(failed_status.clone()));
        assert_eq!(
            remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), None),
            None,
            "Failed status must be suppressed when disconnected"
        );
        info.connected = true;
        match remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), None) {
            Some(RemoteHostUpdateCardModel::Failed {
                can_retry,
                retry_target,
                error,
                ..
            }) => {
                assert!(can_retry);
                // Notice canonical target overrides unsendable prerelease/build target!
                assert_eq!(retry_target.as_deref(), Some("0.1.11"));
                assert!(error.contains("rate limit"));
            }
            other => panic!("expected Failed card with canonical retry_target, got {other:?}"),
        }
        // Without a notice, invalid/prerelease status target falls back to None (latest stable)
        match remote_host_update_card_model(Some(&info), "0.1.10", None, None) {
            Some(RemoteHostUpdateCardModel::Failed { retry_target, .. }) => {
                assert_eq!(retry_target, None);
            }
            other => panic!("expected Failed card with None retry_target, got {other:?}"),
        }
        // Dismissing the Failed card hides it (or falls through to Available when outdated)
        assert!(matches!(
            remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), Some(&failed_status)),
            Some(RemoteHostUpdateCardModel::Available { .. })
        ));
        assert_eq!(
            remote_host_update_card_model(Some(&info), "0.1.10", None, Some(&failed_status)),
            None
        );

        // 6. UpToDate shows when up to date, respects dismiss, and falls through to Available if a newer release appears
        let up_to_date = HostUpdateStatusPayload {
            phase: HostUpdatePhase::UpToDate,
            target_version: Some("v".into()),
            downloaded_bytes: 0,
            total_bytes: None,
            message: Some("Up to date.".into()),
            error: None,
        };
        info.remote_update = Some(Box::new(up_to_date.clone()));
        match remote_host_update_card_model(Some(&info), "0.1.10", None, None) {
            Some(RemoteHostUpdateCardModel::UpToDate { host_badge, .. }) => {
                // Bare "v" is treated as invalid/empty so it does not render a broken "v" pill
                assert_eq!(host_badge, None);
            }
            other => panic!("expected UpToDate card, got {other:?}"),
        }
        assert_eq!(
            remote_host_update_card_model(Some(&info), "0.1.10", None, Some(&up_to_date)),
            None
        );
        assert!(matches!(
            remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), None),
            Some(RemoteHostUpdateCardModel::Available { .. })
        ));

        // 7. Idle falls through to Available, and non-Native protocols always return None
        info.remote_update = Some(Box::new(HostUpdateStatusPayload {
            phase: HostUpdatePhase::Idle,
            target_version: None,
            downloaded_bytes: 0,
            total_bytes: None,
            message: None,
            error: None,
        }));
        assert!(matches!(
            remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), None),
            Some(RemoteHostUpdateCardModel::Available { .. })
        ));

        info.protocol = HostProtocol::Rdp;
        info.remote_update = Some(Box::new(failed_status));
        assert_eq!(
            remote_host_update_card_model(Some(&info), "0.1.10", Some("0.1.11"), None),
            None
        );
    }

    #[test]
    fn display_resize_ui_state_maps_native_states_and_hides_non_native_protocols() {
        use super::{DisplayResizeUiState, display_resize_ui_state};
        let mut info = SessionInfo {
            id: "sess-disp".into(),
            host_id: "host-disp".into(),
            host_name: "Dev-Box".into(),
            host_version: Some("0.1.17".into()),
            protocol: HostProtocol::Native,
            width: 1920,
            height: 1080,
            connected: false,
            browser_attached: false,
            headless_ready: false,
            control_mode: versyxdesk_core::types::ControlMode::Human,
            mcp_approval_mode: versyxdesk_core::types::McpApprovalMode::Auto,
            monitor_preset: versyxdesk_core::types::MonitorPreset::Primary,
            created_at: String::new(),
            last_activity_at: String::new(),
            clipboard_text: String::new(),
            recorded_action_count: 0,
            timeline_count: 0,
            remote_monitors: Vec::new(),
            active_monitor_index: 0,
            audio_supported: true,
            audio_allowed: true,
            audio_active: false,
            audio_streaming: false,
            audio_status_message: None,
            clipboard_image_supported: true,
            clipboard_image: None,
            telemetry_supported: true,
            telemetry: None,
            ui_automation_supported: true,
            ui_automation_allowed: true,
            window_control_supported: false,
            relative_mouse_supported: false,
            pen_input_supported: false,
            precision_gesture_supported: false,
            remote_update_supported: true,
            remote_update_allowed: false,
            host_install_mode: None,
            cursor_shape_supported: true,
            multi_monitor_supported: true,
            subscribed_monitors: vec![0],
            file_transfer_v2_supported: true,
            max_chunked_file_bytes: 0,
            power_actions_supported: true,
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
        };

        assert_eq!(display_resize_ui_state(None), None);
        assert_eq!(
            display_resize_ui_state(Some(&info)),
            Some(DisplayResizeUiState::Disconnected)
        );
        info.connected = true;
        assert_eq!(
            display_resize_ui_state(Some(&info)),
            Some(DisplayResizeUiState::LegacyHost)
        );
        info.display_resize_supported = true;
        assert_eq!(
            display_resize_ui_state(Some(&info)),
            Some(DisplayResizeUiState::DisabledOnHost)
        );
        info.display_resize_allowed = true;
        assert_eq!(
            display_resize_ui_state(Some(&info)),
            Some(DisplayResizeUiState::Ready)
        );

        for proto in [HostProtocol::Rdp, HostProtocol::Vnc, HostProtocol::Sandbox] {
            info.protocol = proto;
            assert_eq!(display_resize_ui_state(Some(&info)), None);
        }
    }

    #[test]
    fn select_display_mode_presets_and_match_window_target_handle_hidpi_and_4k_lists() {
        use super::select_display_mode_presets;
        use crate::state::compute_match_window_target;
        use versyxdesk_core::desktop::native_proto::DisplayModeEntry;

        // 1. HiDPI vs standard Match Window target calculation
        assert_eq!(compute_match_window_target(1600.0, 900.0, 1.0), (1600, 900, None));
        assert_eq!(
            compute_match_window_target(1280.0, 720.0, 1.5),
            (1920, 1080, Some(150))
        );
        assert_eq!(
            compute_match_window_target(1920.0, 1080.0, 2.0),
            (3840, 2160, Some(200))
        );
        assert_eq!(compute_match_window_target(400.0, 300.0, 1.0), (800, 600, None));

        // 2. Preset selector preserves current + popular 1080p/720p modes on a 4K monitor with 16+ modes
        let mut modes = vec![
            DisplayModeEntry { width: 3840, height: 2160, refresh_hz: 60 },
            DisplayModeEntry { width: 3200, height: 1800, refresh_hz: 60 },
            DisplayModeEntry { width: 2880, height: 1620, refresh_hz: 60 },
            DisplayModeEntry { width: 2560, height: 1600, refresh_hz: 60 },
            DisplayModeEntry { width: 2560, height: 1440, refresh_hz: 144 },
            DisplayModeEntry { width: 2048, height: 1536, refresh_hz: 60 },
            DisplayModeEntry { width: 1920, height: 1440, refresh_hz: 60 },
            DisplayModeEntry { width: 1920, height: 1080, refresh_hz: 144 },
            DisplayModeEntry { width: 1600, height: 900, refresh_hz: 60 },
            DisplayModeEntry { width: 1280, height: 720, refresh_hz: 60 },
        ];
        let cur = Some(DisplayModeEntry { width: 2048, height: 1536, refresh_hz: 60 });
        let selected = select_display_mode_presets(&modes, cur, 8);
        assert_eq!(selected.len(), 8);
        assert!(selected.iter().any(|m| m.width == 2048 && m.height == 1536));
        assert!(selected.iter().any(|m| m.width == 1920 && m.height == 1080));
        assert!(selected.iter().any(|m| m.width == 1280 && m.height == 720));
        modes.truncate(4);
        assert_eq!(select_display_mode_presets(&modes, None, 8).len(), 4);
    }

    #[test]
    fn privacy_curtain_ui_state_maps_native_states_and_hides_non_native_protocols() {
        use super::{PrivacyCurtainUiState, privacy_curtain_ui_state};

        let mut info = SessionInfo {
            id: "sess-curtain".into(),
            host_id: "host-curtain".into(),
            host_name: "Office-PC".into(),
            host_version: Some("0.1.17".into()),
            protocol: HostProtocol::Native,
            width: 1920,
            height: 1080,
            connected: false,
            browser_attached: false,
            headless_ready: false,
            control_mode: versyxdesk_core::types::ControlMode::Human,
            mcp_approval_mode: versyxdesk_core::types::McpApprovalMode::Auto,
            monitor_preset: versyxdesk_core::types::MonitorPreset::Primary,
            created_at: String::new(),
            last_activity_at: String::new(),
            clipboard_text: String::new(),
            recorded_action_count: 0,
            timeline_count: 0,
            remote_monitors: Vec::new(),
            active_monitor_index: 0,
            audio_supported: true,
            audio_allowed: true,
            audio_active: false,
            audio_streaming: false,
            audio_status_message: None,
            clipboard_image_supported: true,
            clipboard_image: None,
            telemetry_supported: true,
            telemetry: None,
            ui_automation_supported: true,
            ui_automation_allowed: true,
            window_control_supported: false,
            relative_mouse_supported: false,
            pen_input_supported: false,
            precision_gesture_supported: false,
            remote_update_supported: true,
            remote_update_allowed: false,
            host_install_mode: None,
            cursor_shape_supported: true,
            multi_monitor_supported: true,
            subscribed_monitors: vec![0],
            file_transfer_v2_supported: true,
            max_chunked_file_bytes: 0,
            power_actions_supported: true,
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
        };

        assert_eq!(privacy_curtain_ui_state(None), None);
        assert_eq!(
            privacy_curtain_ui_state(Some(&info)),
            Some(PrivacyCurtainUiState::Disconnected)
        );
        info.connected = true;
        assert_eq!(
            privacy_curtain_ui_state(Some(&info)),
            Some(PrivacyCurtainUiState::LegacyHost)
        );
        info.privacy_curtain_supported = true;
        assert_eq!(
            privacy_curtain_ui_state(Some(&info)),
            Some(PrivacyCurtainUiState::DisabledOnHost)
        );
        info.privacy_curtain_allowed = true;
        assert_eq!(
            privacy_curtain_ui_state(Some(&info)),
            Some(PrivacyCurtainUiState::Ready)
        );
        for proto in [HostProtocol::Rdp, HostProtocol::Vnc, HostProtocol::Sandbox] {
            info.protocol = proto;
            assert_eq!(privacy_curtain_ui_state(Some(&info)), None);
        }
    }

    #[test]
    fn video_codec_ui_state_maps_native_states_and_hides_non_native_protocols() {
        use super::{VideoCodecUiState, video_codec_ui_state};

        let mut info = SessionInfo {
            id: "sess-vc".into(),
            host_id: "host-vc".into(),
            host_name: "GPU-Rig".into(),
            host_version: Some("0.1.17".into()),
            protocol: HostProtocol::Native,
            width: 2560,
            height: 1440,
            connected: false,
            browser_attached: false,
            headless_ready: false,
            control_mode: versyxdesk_core::types::ControlMode::Human,
            mcp_approval_mode: versyxdesk_core::types::McpApprovalMode::Auto,
            monitor_preset: versyxdesk_core::types::MonitorPreset::Primary,
            created_at: String::new(),
            last_activity_at: String::new(),
            clipboard_text: String::new(),
            recorded_action_count: 0,
            timeline_count: 0,
            remote_monitors: Vec::new(),
            active_monitor_index: 0,
            audio_supported: true,
            audio_allowed: true,
            audio_active: false,
            audio_streaming: false,
            audio_status_message: None,
            clipboard_image_supported: true,
            clipboard_image: None,
            telemetry_supported: true,
            telemetry: None,
            ui_automation_supported: true,
            ui_automation_allowed: true,
            window_control_supported: false,
            relative_mouse_supported: false,
            pen_input_supported: false,
            precision_gesture_supported: false,
            remote_update_supported: true,
            remote_update_allowed: false,
            host_install_mode: None,
            cursor_shape_supported: true,
            multi_monitor_supported: true,
            subscribed_monitors: vec![0],
            file_transfer_v2_supported: true,
            max_chunked_file_bytes: 0,
            power_actions_supported: true,
            power_actions_allowed: false,
            host_mac_address: None,
            display_resize_supported: true,
            display_resize_allowed: false,
            headless_display: None,
            display_mode_modified: false,
            privacy_curtain_supported: true,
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
        };

        assert_eq!(video_codec_ui_state(None), None);
        assert_eq!(
            video_codec_ui_state(Some(&info)),
            Some(VideoCodecUiState::Disconnected)
        );
        info.connected = true;
        assert_eq!(
            video_codec_ui_state(Some(&info)),
            Some(VideoCodecUiState::LegacyHost)
        );
        info.video_codec_supported = true;
        assert_eq!(
            video_codec_ui_state(Some(&info)),
            Some(VideoCodecUiState::Ready)
        );
        for proto in [HostProtocol::Rdp, HostProtocol::Vnc, HostProtocol::Sandbox] {
            info.protocol = proto;
            assert_eq!(video_codec_ui_state(Some(&info)), None);
        }

        assert_eq!(format_rdp_drive_action_badge("read"), "READ");
        assert_eq!(format_rdp_drive_action_badge("write"), "WRITE");
        assert_eq!(format_rdp_drive_action_badge("local_copy"), "COPY");
        assert_eq!(format_rdp_drive_action_badge("delete"), "DEL");
        assert_eq!(format_rdp_drive_action_badge("unknown"), "IO");
    }

    #[test]
    fn summarize_transfer_cards_prioritizes_active_and_exposes_clear_and_dismiss_controls() {
        use super::{
            FileTransferDirection, FileTransferProgressInfo, FileTransferState,
            is_transfer_dismissible, summarize_transfer_cards, transfer_open_local_path,
        };

        let mk = |id: u64,
                  dir: FileTransferDirection,
                  status: FileTransferState,
                  local: Option<&str>| FileTransferProgressInfo {
            transfer_id: id,
            direction: dir,
            filename: format!("file-{id}.bin"),
            bytes_transferred: 512,
            total_bytes: 1024,
            speed_bytes_per_sec: 0,
            status,
            local_path: local.map(str::to_string),
            remote_path: None,
            sha256: None,
            error: None,
            relative_path: None,
            remote_dir: None,
            batch_id: None,
            batch_label: None,
            batch_files_done: 0,
            batch_files_total: 0,
            resumed_from_bytes: 0,
            can_resume: status == FileTransferState::Paused,
            updated_at_ms: id as i64,
        };

        // Dismissibility rules: terminal states only; active/paused never dismissible.
        assert!(!is_transfer_dismissible(FileTransferState::Pending));
        assert!(!is_transfer_dismissible(FileTransferState::InProgress));
        assert!(!is_transfer_dismissible(FileTransferState::Paused));
        assert!(is_transfer_dismissible(FileTransferState::Completed));
        assert!(is_transfer_dismissible(FileTransferState::Cancelled));
        assert!(is_transfer_dismissible(FileTransferState::Failed));

        // Open Folder appears ONLY on completed downloads with a non-empty local path.
        let dl_done = mk(
            1,
            FileTransferDirection::Download,
            FileTransferState::Completed,
            Some(r"C:\Downloads\VersyxDesk\a.bin"),
        );
        let up_done = mk(
            2,
            FileTransferDirection::Upload,
            FileTransferState::Completed,
            Some(r"C:\Local\a.bin"),
        );
        let dl_failed = mk(
            3,
            FileTransferDirection::Download,
            FileTransferState::Failed,
            Some(r"C:\Downloads\VersyxDesk\a.bin"),
        );
        let dl_blank_path = mk(
            4,
            FileTransferDirection::Download,
            FileTransferState::Completed,
            Some("   "),
        );
        assert_eq!(
            transfer_open_local_path(&dl_done).as_deref(),
            Some(r"C:\Downloads\VersyxDesk\a.bin")
        );
        assert_eq!(transfer_open_local_path(&up_done), None);
        assert_eq!(transfer_open_local_path(&dl_failed), None);
        assert_eq!(transfer_open_local_path(&dl_blank_path), None);

        // Active-only list hides the finished summary/clear row.
        let active_only = vec![
            mk(10, FileTransferDirection::Upload, FileTransferState::InProgress, None),
            mk(11, FileTransferDirection::Download, FileTransferState::Paused, None),
        ];
        let s_active = summarize_transfer_cards(&active_only, 6);
        assert_eq!(s_active.active_count, 1);
        assert_eq!(s_active.paused_count, 1);
        assert_eq!(s_active.finished_count, 0);
        assert_eq!(s_active.summary_label(), None);

        // Finished-only list shows singular/plural label and "Clear".
        let one_done = vec![up_done.clone()];
        let s_one = summarize_transfer_cards(&one_done, 6);
        assert_eq!(s_one.summary_label().as_deref(), Some("1 finished"));
        assert_eq!(s_one.clear_button_label(), "Clear");

        let two_done = vec![up_done.clone(), dl_failed.clone()];
        let s_two = summarize_transfer_cards(&two_done, 6);
        assert_eq!(s_two.summary_label().as_deref(), Some("2 finished"));
        assert_eq!(s_two.clear_button_label(), "Clear");

        // Paused + finished distinguishes paused rows cleanly.
        let paused_and_done = vec![
            mk(15, FileTransferDirection::Download, FileTransferState::Paused, None),
            up_done.clone(),
            dl_failed,
        ];
        let s_paused = summarize_transfer_cards(&paused_and_done, 6);
        assert_eq!(s_paused.summary_label().as_deref(), Some("1 paused · 2 finished"));
        assert_eq!(s_paused.clear_button_label(), "Clear finished");

        // Mixed list prioritizes active/paused ahead of terminal rows and uses "Clear finished".
        let mixed = vec![
            mk(20, FileTransferDirection::Upload, FileTransferState::Completed, None),
            mk(21, FileTransferDirection::Upload, FileTransferState::Failed, None),
            mk(22, FileTransferDirection::Download, FileTransferState::Cancelled, None),
            mk(23, FileTransferDirection::Upload, FileTransferState::InProgress, None),
            mk(24, FileTransferDirection::Download, FileTransferState::Paused, None),
            dl_done,
            mk(25, FileTransferDirection::Upload, FileTransferState::Completed, None),
        ];
        let s_mixed = summarize_transfer_cards(&mixed, 6);
        assert_eq!(s_mixed.active_count, 1);
        assert_eq!(s_mixed.paused_count, 1);
        assert_eq!(s_mixed.finished_count, 5);
        assert_eq!(
            s_mixed.summary_label().as_deref(),
            Some("2 active · 5 finished")
        );
        assert_eq!(s_mixed.clear_button_label(), "Clear finished");
        assert_eq!(s_mixed.visible.len(), 6);
        assert_eq!(s_mixed.visible[0].transfer_id, 23);
        assert_eq!(s_mixed.visible[1].transfer_id, 24);

        let pseudo = versyxdesk_core::i18n::ResolvedLanguage::pseudo();
        let pseudo_summary = s_mixed
            .summary_label_localized(pseudo)
            .expect("pseudo transfer summary");
        assert!(pseudo_summary.contains('2'));
        assert!(pseudo_summary.contains('5'));
        assert!(pseudo_summary.contains('[') && pseudo_summary.contains(']'));
        assert_ne!(
            pseudo_summary,
            s_mixed.summary_label().expect("en transfer summary")
        );

        let batch_one = versyxdesk_core::i18n::t_plural(
            versyxdesk_core::i18n::ResolvedLanguage::ENGLISH,
            versyxdesk_core::i18n::MsgKey::SidebarCtrlFtBatchProgress,
            1,
            &[("glyph", "↑"), ("label", "Docs"), ("done", "1")],
        );
        assert_eq!(batch_one, "↑ Docs · 1/1 file");
        let batch_many = versyxdesk_core::i18n::t_plural(
            versyxdesk_core::i18n::ResolvedLanguage::ENGLISH,
            versyxdesk_core::i18n::MsgKey::SidebarCtrlFtBatchProgress,
            3,
            &[("glyph", "↑"), ("label", "Docs"), ("done", "2")],
        );
        assert_eq!(batch_many, "↑ Docs · 2/3 files");
        let batch_pseudo = versyxdesk_core::i18n::t_plural(
            pseudo,
            versyxdesk_core::i18n::MsgKey::SidebarCtrlFtBatchProgress,
            3,
            &[("glyph", "↑"), ("label", "Docs"), ("done", "2")],
        );
        assert!(batch_pseudo.contains("Docs") && !batch_pseudo.contains('{'));

        let pseudo_clear = s_mixed.clear_button_label_localized(pseudo);
        assert!(pseudo_clear.starts_with('[') && pseudo_clear.ends_with(']'));

        for action in [
            versyxdesk_core::desktop::native_proto::PowerActionKind::Lock,
            versyxdesk_core::desktop::native_proto::PowerActionKind::Sleep,
            versyxdesk_core::desktop::native_proto::PowerActionKind::Restart,
        ] {
            let en_lbl = super::power_action_label_localized(
                action,
                versyxdesk_core::i18n::ResolvedLanguage::ENGLISH,
            );
            let ps_lbl = super::power_action_label_localized(action, pseudo);
            assert!(!en_lbl.is_empty());
            assert!(ps_lbl.starts_with('[') && ps_lbl.ends_with(']'));
            assert_ne!(en_lbl, ps_lbl);
        }
    }

    #[test]
    fn remote_host_update_card_model_localized_pseudolocalizes_copy_and_preserves_versions() {
        let mut info = SessionInfo {
            id: "sess-loc".into(),
            host_id: "host-loc".into(),
            host_name: "STUDIO-PC".into(),
            host_version: Some("0.1.35".into()),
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
            audio_active: false,
            audio_streaming: false,
            audio_status_message: None,
            clipboard_image_supported: true,
            clipboard_image: None,
            telemetry_supported: true,
            telemetry: None,
            ui_automation_supported: true,
            ui_automation_allowed: true,
            window_control_supported: false,
            relative_mouse_supported: false,
            pen_input_supported: false,
            precision_gesture_supported: false,
            remote_update_supported: true,
            remote_update_allowed: true,
            host_install_mode: Some(HostInstallMode::Service),
            cursor_shape_supported: true,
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
        };
        let pseudo = versyxdesk_core::i18n::ResolvedLanguage::pseudo();
        match super::remote_host_update_card_model_localized(
            Some(&info),
            "0.1.37",
            Some("0.1.37"),
            None,
            pseudo,
        ) {
            Some(RemoteHostUpdateCardModel::Available {
                notice,
                can_trigger,
                opt_in_blocked,
                install_mode_label,
                target_semver,
            }) => {
                assert!(can_trigger);
                assert!(!opt_in_blocked);
                assert_eq!(target_semver.as_deref(), Some("0.1.37"));
                assert!(notice.title.starts_with('[') && notice.title.ends_with(']'));
                assert!(notice.summary.contains("0.1.35") && notice.summary.contains("0.1.37"));
                let mode = install_mode_label.expect("install mode");
                assert!(mode.starts_with('[') && mode.ends_with(']'));
            }
            other => panic!("expected Available model, got {other:?}"),
        }

        info.remote_update_allowed = false;
        match super::remote_host_update_card_model_localized(
            Some(&info),
            "0.1.37",
            Some("0.1.37"),
            None,
            pseudo,
        ) {
            Some(RemoteHostUpdateCardModel::Available {
                notice,
                can_trigger,
                opt_in_blocked,
                ..
            }) => {
                assert!(!can_trigger);
                assert!(opt_in_blocked);
                assert!(notice.title.starts_with('[') && notice.title.ends_with(']'));
            }
            other => panic!("expected opt-in blocked Available model, got {other:?}"),
        }
    }
}
