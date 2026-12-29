use crate::assets::HostIcon;
use crate::service;
use crate::tray;
use crate::ui::{
    self, CARD_HEIGHT, HostCardView, MONO_FONT, RADIUS_MD, RADIUS_SM, RADIUS_XS, amber_bg,
    amber_border, amber_text, bg_card, bg_card_hover, bg_elevated, bg_field, bg_hover,
    border_hairline, border_subtle, live_bg, live_border, live_dot, live_text, rose_bg,
    rose_border, rose_text, text_dim, text_muted, text_primary, text_secondary, text_white,
    toggle_switch, ui_font_for_locale,
};
use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, relative, rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use versyxdesk_core::i18n::{self, MsgKey, ResolvedLanguage};
use versyxdesk_core::store::config::{atomic_write_bytes, restrict_path_to_owner};
use versyxdesk_core::updater::{
    self, DEFAULT_RELEASES_PAGE_URL, DownloadProgress, DownloadStage, InstallEligibility, SemVer,
    StagedUpdate, UpdateReleaseInfo,
};

pub const UI_PREFS_FILENAME: &str = "ui-prefs.json";

fn default_true() -> bool {
    true
}

/// User-private Host Card update preferences stored under `<user_data_dir>/ui-prefs.json`
/// (never written into `%ProgramData%\VersyxDesk-Host\host.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostUpdatePreferences {
    #[serde(default = "default_true")]
    pub check_on_launch: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_version: Option<String>,
}

impl Default for HostUpdatePreferences {
    fn default() -> Self {
        Self {
            check_on_launch: true,
            skipped_version: None,
        }
    }
}

impl HostUpdatePreferences {
    pub fn is_version_skipped(&self, version: &str) -> bool {
        let Some(ref skipped) = self.skipped_version else {
            return false;
        };
        let norm_skipped = skipped.trim().trim_start_matches(['v', 'V']);
        let norm_ver = version.trim().trim_start_matches(['v', 'V']);
        !norm_skipped.is_empty() && norm_skipped.eq_ignore_ascii_case(norm_ver)
    }

    pub fn set_skipped_version(&mut self, version: Option<String>) {
        self.skipped_version = version
            .map(|v| v.trim().trim_start_matches(['v', 'V']).to_string())
            .filter(|v| !v.is_empty());
    }
}

/// Resolves a user-private writable directory for Host Card UI preferences and staged updates.
///
/// Prefers `launch_data_dir` unless it is empty or points inside the SYSTEM service directory
/// (`%ProgramData%\VersyxDesk-Host`), falling back to `%LOCALAPPDATA%\VersyxDesk-Host`.
pub fn resolve_user_data_dir(launch_data_dir: &Path) -> PathBuf {
    resolve_user_data_dir_with_service_dir(launch_data_dir, &service::service_data_dir())
}

fn resolve_user_data_dir_with_service_dir(launch_data_dir: &Path, service_dir: &Path) -> PathBuf {
    if !launch_data_dir.as_os_str().is_empty()
        && !is_path_inside_or_equal(launch_data_dir, service_dir)
    {
        return launch_data_dir.to_path_buf();
    }
    #[cfg(target_os = "windows")]
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let trimmed = local_app_data.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("VersyxDesk-Host");
        }
    }
    dirs::home_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(".versyxdesk-host")
}

pub fn ui_prefs_path_for(launch_data_dir: &Path) -> PathBuf {
    resolve_user_data_dir(launch_data_dir).join(UI_PREFS_FILENAME)
}

pub fn load_update_prefs(launch_data_dir: &Path) -> HostUpdatePreferences {
    load_update_prefs_from(&ui_prefs_path_for(launch_data_dir))
}

pub fn load_update_prefs_from(path: &Path) -> HostUpdatePreferences {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return HostUpdatePreferences::default();
    };
    let mut prefs = serde_json::from_str::<HostUpdatePreferences>(&raw).unwrap_or_default();
    prefs.skipped_version = prefs
        .skipped_version
        .map(|v| v.trim().trim_start_matches(['v', 'V']).to_string())
        .filter(|v| !v.is_empty());
    prefs
}

pub fn save_update_prefs_to(path: &Path, prefs: &HostUpdatePreferences) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(prefs)
        .map_err(|e| format!("Failed serializing Host UI preferences: {e}"))?;
    atomic_write_bytes(path, &json)
        .map_err(|e| format!("Failed writing {}: {e}", path.display()))?;
    let _ = restrict_path_to_owner(path);
    Ok(())
}

#[derive(Debug, Clone)]
pub enum HostUpdateState {
    Idle,
    Checking,
    UpToDate {
        latest_version: Option<String>,
    },
    Available {
        release: UpdateReleaseInfo,
    },
    Downloading {
        release: UpdateReleaseInfo,
        progress: DownloadProgress,
        save_only: bool,
    },
    ReadyToInstall {
        release: UpdateReleaseInfo,
        staged: StagedUpdate,
    },
    Installing {
        release: UpdateReleaseInfo,
        stage_label: String,
    },
    Error {
        message: String,
        release: Option<UpdateReleaseInfo>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceVersionMismatch {
    /// Service is reachable via IPC but returned an empty `host_version` (legacy pre-0.1.5 worker).
    LegacyService { card_version: String },
    /// Service is reachable via IPC and reports a SemVer strictly older than the Host Card.
    ServiceOlder {
        service_version: String,
        card_version: String,
    },
}

impl ServiceVersionMismatch {
    #[cfg(test)]
    pub fn banner_label(&self) -> String {
        self.banner_label_localized(ResolvedLanguage::ENGLISH)
    }

    pub fn banner_label_localized(&self, lang: ResolvedLanguage) -> String {
        match self {
            Self::LegacyService { card_version } => i18n::t_fmt(
                lang,
                MsgKey::HostUpdateMismatchLegacy,
                &[("card", card_version.as_str())],
            ),
            Self::ServiceOlder {
                service_version,
                card_version,
            } => i18n::t_fmt(
                lang,
                MsgKey::HostUpdateMismatchOlder,
                &[
                    ("service", service_version.as_str()),
                    ("card", card_version.as_str()),
                ],
            ),
        }
    }
}

/// Detects when an attached reachable `SYSTEM` service is running an older or legacy (pre-0.1.5)
/// binary compared to the currently running Host Card executable.
pub fn detect_service_version_mismatch(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> Option<ServiceVersionMismatch> {
    if !is_remote || !service_reachable {
        return None;
    }
    let card_clean = SemVer::parse(card_version)
        .map(|v| v.to_string())
        .unwrap_or_else(|| card_version.trim().trim_start_matches(['v', 'V']).to_string());

    let trimmed_svc = snapshot_host_version.trim();
    if trimmed_svc.is_empty() {
        return Some(ServiceVersionMismatch::LegacyService {
            card_version: card_clean,
        });
    }

    let svc_ver = SemVer::parse(trimmed_svc)?;
    let card_ver = SemVer::parse(card_version)?;
    if svc_ver < card_ver {
        Some(ServiceVersionMismatch::ServiceOlder {
            service_version: svc_ver.to_string(),
            card_version: card_ver.to_string(),
        })
    } else {
        None
    }
}

/// Minimum `SYSTEM` service version that supports `PermissionKind::Audio` IPC (`v0.1.7`).
pub fn service_lacks_audio_ipc(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> bool {
    if detect_service_version_mismatch(
        is_remote,
        service_reachable,
        snapshot_host_version,
        card_version,
    )
    .is_none()
    {
        return false;
    }
    let min_audio_ver = SemVer {
        major: 0,
        minor: 1,
        patch: 7,
        pre: Vec::new(),
    };
    SemVer::parse(snapshot_host_version).is_none_or(|v| v < min_audio_ver)
}

/// Minimum `SYSTEM` service version that supports `PermissionKind::UiAutomation` IPC (`v0.1.9`).
pub fn service_lacks_ui_automation_ipc(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> bool {
    if detect_service_version_mismatch(
        is_remote,
        service_reachable,
        snapshot_host_version,
        card_version,
    )
    .is_none()
    {
        return false;
    }
    let min_uia_ver = SemVer {
        major: 0,
        minor: 1,
        patch: 9,
        pre: Vec::new(),
    };
    SemVer::parse(snapshot_host_version).is_none_or(|v| v < min_uia_ver)
}

/// Minimum `SYSTEM` service version that supports `PermissionKind::RemoteUpdate` and
/// `PermissionKind::Discovery` IPC (`v0.1.10`).
pub fn service_lacks_m4_ipc(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> bool {
    if detect_service_version_mismatch(
        is_remote,
        service_reachable,
        snapshot_host_version,
        card_version,
    )
    .is_none()
    {
        return false;
    }
    let min_m4_ver = SemVer {
        major: 0,
        minor: 1,
        patch: 10,
        pre: Vec::new(),
    };
    SemVer::parse(snapshot_host_version).is_none_or(|v| v < min_m4_ver)
}

/// Minimum `SYSTEM` service version that supports Milestone 8 IPC features
/// (`PermissionKind::PowerActions`, `HostSnapshot.recent_sessions`, `IpcRequest::ClearAuditHistory` — `v0.1.16`).
pub fn service_lacks_m8_power_ipc(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> bool {
    if detect_service_version_mismatch(
        is_remote,
        service_reachable,
        snapshot_host_version,
        card_version,
    )
    .is_none()
    {
        return false;
    }
    let min_m8_ver = SemVer {
        major: 0,
        minor: 1,
        patch: 16,
        pre: Vec::new(),
    };
    SemVer::parse(snapshot_host_version).is_none_or(|v| v < min_m8_ver)
}

/// Alias documenting the same `v0.1.16` minimum `SYSTEM` service gate for session audit log IPC.
pub fn service_lacks_m8_audit_ipc(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> bool {
    service_lacks_m8_power_ipc(
        is_remote,
        service_reachable,
        snapshot_host_version,
        card_version,
    )
}

/// Minimum `SYSTEM` service version that supports Milestone 9 IPC features
/// (`PermissionKind::DisplayResize`, `HostSnapshot.headless_display`, Privacy Curtain, Knock to Connect — `v0.1.17`).
pub fn service_lacks_m9_ipc(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> bool {
    if detect_service_version_mismatch(
        is_remote,
        service_reachable,
        snapshot_host_version,
        card_version,
    )
    .is_none()
    {
        return false;
    }
    let min_m9_ver = SemVer {
        major: 0,
        minor: 1,
        patch: 17,
        pre: Vec::new(),
    };
    SemVer::parse(snapshot_host_version).is_none_or(|v| v < min_m9_ver)
}

/// Minimum `SYSTEM` service version that supports Milestone 10 Multi-Token Scoped Access IPC
/// (`CreateScopedToken`, `RevokeScopedToken`, `CopyScopedTokenLink`, `DisconnectClient` — `v0.1.22`).
pub fn service_lacks_m10_access_ipc(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> bool {
    if detect_service_version_mismatch(
        is_remote,
        service_reachable,
        snapshot_host_version,
        card_version,
    )
    .is_none()
    {
        return false;
    }
    let min_m10_ver = SemVer {
        major: 0,
        minor: 1,
        patch: 22,
        pre: Vec::new(),
    };
    SemVer::parse(snapshot_host_version).is_none_or(|v| v < min_m10_ver)
}

/// Minimum `SYSTEM` service version that supports Milestone 14 Attended Support IPC
/// (`PermissionKind::AttendedSupport`, `ClearAnnotations`, `SendSupportChat`, `ClearSupportChat`,
/// `MarkSupportChatRead` — `v0.1.27`).
pub fn service_lacks_attended_support_ipc(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> bool {
    if detect_service_version_mismatch(
        is_remote,
        service_reachable,
        snapshot_host_version,
        card_version,
    )
    .is_none()
    {
        return false;
    }
    let min_ver = SemVer {
        major: 0,
        minor: 1,
        patch: 27,
        pre: Vec::new(),
    };
    SemVer::parse(snapshot_host_version).is_none_or(|v| v < min_ver)
}

/// Minimum `SYSTEM` service version that supports Milestone 15 IPC features
/// (`PermissionKind::RemoteShell`, `PermissionKind::FileBrowser` — `v0.1.28`).
pub fn service_lacks_m15_ipc(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> bool {
    if detect_service_version_mismatch(
        is_remote,
        service_reachable,
        snapshot_host_version,
        card_version,
    )
    .is_none()
    {
        return false;
    }
    let min_ver = SemVer {
        major: 0,
        minor: 1,
        patch: 28,
        pre: Vec::new(),
    };
    SemVer::parse(snapshot_host_version).is_none_or(|v| v < min_ver)
}

/// Minimum `SYSTEM` service version that supports Milestone 16 IPC features
/// (`PermissionKind::Quic`, `HostSnapshot.{allow_quic, quic_active}` — `v0.1.29`).
pub fn service_lacks_m16_ipc(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> bool {
    if detect_service_version_mismatch(
        is_remote,
        service_reachable,
        snapshot_host_version,
        card_version,
    )
    .is_none()
    {
        return false;
    }
    let min_ver = SemVer {
        major: 0,
        minor: 1,
        patch: 29,
        pre: Vec::new(),
    };
    SemVer::parse(snapshot_host_version).is_none_or(|v| v < min_ver)
}

/// Returns `true` when the Host Card is talking to an older `SYSTEM` service (`< 0.2.0`) that
/// does not yet support Milestone 21 `SetLanguage` Named Pipe IPC.
pub fn service_lacks_m21_ipc(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> bool {
    if detect_service_version_mismatch(
        is_remote,
        service_reachable,
        snapshot_host_version,
        card_version,
    )
    .is_none()
    {
        return false;
    }
    let min_ver = SemVer {
        major: 0,
        minor: 2,
        patch: 0,
        pre: Vec::new(),
    };
    SemVer::parse(snapshot_host_version).is_none_or(|v| v < min_ver)
}

/// Returns `true` when the Host Card is talking to an older `SYSTEM` service (`< 0.2.1`) that
/// does not yet support Milestone 25 `PermissionKind::Gamepad` / `pairingAddresses` Named Pipe IPC.
pub fn service_lacks_m25_ipc(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> bool {
    if detect_service_version_mismatch(
        is_remote,
        service_reachable,
        snapshot_host_version,
        card_version,
    )
    .is_none()
    {
        return false;
    }
    let min_ver = SemVer {
        major: 0,
        minor: 2,
        patch: 1,
        pre: Vec::new(),
    };
    SemVer::parse(snapshot_host_version).is_none_or(|v| v < min_ver)
}

/// Computes the effective current version to compare against GitHub Releases.
///
/// In reachable `RemoteIpc` mode, compares against `min(card_ver, service_ver)` when both parse
/// as valid SemVer so a stale service or stale portable card always discovers newer releases.
pub fn effective_current_version(
    is_remote: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    card_version: &str,
) -> String {
    let card_parsed = SemVer::parse(card_version);
    if is_remote
        && service_reachable
        && let (Some(svc_ver), Some(card_ver)) =
            (SemVer::parse(snapshot_host_version), card_parsed.as_ref())
    {
        return std::cmp::min(svc_ver, card_ver.clone()).to_string();
    }
    card_parsed
        .map(|v| v.to_string())
        .unwrap_or_else(|| card_version.trim().trim_start_matches(['v', 'V']).to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostInstallMode {
    /// SYSTEM service mode: elevated `--update-service` via UAC (works even from `%ProgramFiles%` or Cargo checkout).
    SystemService,
    /// SYSTEM service is already at/above the target release AND the Host Card was launched from
    /// `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe` (already replaced on disk): relaunch
    /// directly without re-downloading.
    ServiceCardRelaunchOnly,
    /// SYSTEM service is already at/above the target release and the Host Card is running from a
    /// separate writable portable EXE: download & swap only the Host Card unelevated.
    ServiceCardOnly,
    /// Standalone writable non-Cargo executable: atomic swap + relaunch.
    StandaloneInPlace,
    /// Cargo checkout, read-only directory (standalone or card-only), or non-Windows: download & save verified EXE.
    SaveOnly,
    /// Off-thread eligibility check is still running.
    Probing,
}

/// Returns `true` when attached to a reachable `SYSTEM` service whose reported SemVer is already
/// `>= release_version`, meaning `--update-service` would be rejected by anti-downgrade policy and
/// only the Host Card binary should be updated.
pub fn service_already_at_or_above(
    is_service: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    release_version: &str,
) -> bool {
    if !is_service || !service_reachable {
        return false;
    }
    let (Some(svc_ver), Some(rel_ver)) = (
        SemVer::parse(snapshot_host_version),
        SemVer::parse(release_version),
    ) else {
        return false;
    };
    svc_ver >= rel_ver
}

pub fn resolve_install_mode(
    is_service: bool,
    service_reachable: bool,
    snapshot_host_version: &str,
    release_version: Option<&str>,
    running_from_install_exe: Option<bool>,
    eligibility: Option<&InstallEligibility>,
) -> HostInstallMode {
    if is_service {
        let service_already_updated = release_version.is_some_and(|rv| {
            service_already_at_or_above(is_service, service_reachable, snapshot_host_version, rv)
        });
        if !service_already_updated {
            return HostInstallMode::SystemService;
        }
        return match (running_from_install_exe, eligibility) {
            (Some(true), _) => HostInstallMode::ServiceCardRelaunchOnly,
            (Some(false), Some(InstallEligibility::Supported { .. })) => {
                HostInstallMode::ServiceCardOnly
            }
            (None, _) | (_, None) => HostInstallMode::Probing,
            (
                Some(false),
                Some(
                    InstallEligibility::CargoCheckout { .. }
                    | InstallEligibility::ReadOnlyDirectory { .. }
                    | InstallEligibility::UnsupportedPlatform,
                ),
            ) => HostInstallMode::SaveOnly,
        };
    }
    match eligibility {
        None => HostInstallMode::Probing,
        Some(InstallEligibility::Supported { .. }) => HostInstallMode::StandaloneInPlace,
        Some(
            InstallEligibility::CargoCheckout { .. }
            | InstallEligibility::ReadOnlyDirectory { .. }
            | InstallEligibility::UnsupportedPlatform,
        ) => HostInstallMode::SaveOnly,
    }
}

/// Selects the executable to elevate for `--update-service`.
///
/// Prefers `service_install_exe_path()` when it exists AND the running service reported a non-empty
/// `host_version` (proving the installed binary supports `--update-service`); otherwise falls back
/// to `current_exe` so upgrading from a legacy v0.1.4 service still succeeds.
pub fn select_elevated_service_updater_exe(
    install_exe: &Path,
    install_exe_exists: bool,
    snapshot_host_version: &str,
    current_exe: &Path,
) -> PathBuf {
    if install_exe_exists && !snapshot_host_version.trim().is_empty() {
        install_exe.to_path_buf()
    } else {
        current_exe.to_path_buf()
    }
}

/// Builds relaunch arguments from sanitized launch args, synchronizing `--minimized` with whether
/// the Host Card is currently hidden in the system tray.
pub fn build_relaunch_args(base_args: &[OsString], hidden_in_tray: bool) -> Vec<OsString> {
    let mut out: Vec<OsString> = base_args
        .iter()
        .filter(|arg| {
            let s = arg.to_string_lossy();
            s != "--minimized" && s != "--tray"
        })
        .cloned()
        .collect();
    if hidden_in_tray {
        out.push(OsString::from("--minimized"));
    }
    out
}

pub fn paths_refer_to_same_file(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        return ca == cb;
    }
    let na = tray::normalize_shell_path(a);
    let nb = tray::normalize_shell_path(b);
    #[cfg(target_os = "windows")]
    {
        na.to_string_lossy()
            .eq_ignore_ascii_case(&nb.to_string_lossy())
    }
    #[cfg(not(target_os = "windows"))]
    {
        na == nb
    }
}

fn is_path_inside_or_equal(candidate: &Path, root: &Path) -> bool {
    if root.as_os_str().is_empty() {
        return false;
    }
    if let (Ok(cc), Ok(cr)) = (std::fs::canonicalize(candidate), std::fs::canonicalize(root)) {
        return cc == cr || cc.starts_with(&cr);
    }
    let nc = tray::normalize_shell_path(candidate);
    let nr = tray::normalize_shell_path(root);
    #[cfg(target_os = "windows")]
    {
        let cs = nc.to_string_lossy().to_ascii_lowercase();
        let rs = nr
            .to_string_lossy()
            .trim_end_matches('\\')
            .to_ascii_lowercase();
        cs == rs || cs.starts_with(&format!("{rs}\\"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        nc == nr || nc.starts_with(&nr)
    }
}

/// Renders the compact 1-row inline update or Service/Card version mismatch banner inside the
/// Host Card body. Returns `None` when nothing actionable needs to be surfaced.
pub fn render_inline_banner(
    view: &HostCardView,
    cx: &mut Context<HostCardView>,
) -> Option<AnyElement> {
    let lang = view.resolved_language;
    if let Some(mismatch) = view.service_version_mismatch() {
        let busy = view.service_busy;
        let disabled = busy.is_some() || view.is_installing_update();
        let btn_label = busy
            .map(|op| op.localized_label(lang))
            .unwrap_or_else(|| i18n::t(lang, MsgKey::HostUpdateBannerUpgradeService));
        return Some(
            div()
                .w_full()
                .h(px(30.))
                .flex_none()
                .px(px(10.))
                .rounded(px(RADIUS_SM))
                .bg(amber_bg())
                .border_1()
                .border_color(amber_border())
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
                        .gap(px(6.))
                        .child(div().size(px(6.)).flex_none().rounded_full().bg(amber_text()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(MONO_FONT)
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(amber_text())
                                .child(mismatch.banner_label_localized(lang)),
                        ),
                )
                .child(
                    div()
                        .id("banner-upgrade-svc-btn")
                        .flex_none()
                        .whitespace_nowrap()
                        .h(px(20.))
                        .px(px(7.))
                        .rounded(px(RADIUS_XS))
                        .bg(rgba(0xf59e0b24))
                        .border_1()
                        .border_color(amber_border())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(amber_text())
                        .when(!disabled, |btn| {
                            btn.cursor_pointer()
                                .hover(|s| s.bg(rgba(0xf59e0b38)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_install_service(cx);
                                }))
                        })
                        .child(btn_label),
                )
                .into_any_element(),
        );
    }

    match &view.update_state {
        HostUpdateState::Available { release }
            if !view.update_prefs.is_version_skipped(&release.version) =>
        {
            let label = i18n::t_fmt(
                lang,
                MsgKey::HostUpdateBannerAvailable,
                &[("version", release.version.as_str())],
            );
            Some(
                div()
                    .id("banner-update-available")
                    .w_full()
                    .h(px(30.))
                    .flex_none()
                    .px(px(10.))
                    .rounded(px(RADIUS_SM))
                    .bg(live_bg())
                    .border_1()
                    .border_color(live_border())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0x102116ff)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_update_overlay(cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().size(px(6.)).flex_none().rounded_full().bg(live_dot()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(live_text())
                                    .child(label),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .h(px(20.))
                            .px(px(7.))
                            .rounded(px(RADIUS_XS))
                            .bg(rgba(0x16a34a2b))
                            .border_1()
                            .border_color(live_border())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(live_text())
                            .child(i18n::t(lang, MsgKey::HostUpdateBannerReview)),
                    )
                    .into_any_element(),
            )
        }
        HostUpdateState::ReadyToInstall { release, .. } => {
            let label = i18n::t_fmt(
                lang,
                MsgKey::HostUpdateBannerReady,
                &[("version", release.version.as_str())],
            );
            Some(
                div()
                    .id("banner-update-ready")
                    .w_full()
                    .h(px(30.))
                    .flex_none()
                    .px(px(10.))
                    .rounded(px(RADIUS_SM))
                    .bg(live_bg())
                    .border_1()
                    .border_color(live_border())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0x102116ff)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_update_overlay(cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Icon::new(IconName::CircleCheck)
                                    .size(px(12.))
                                    .text_color(live_dot())
                                    .flex_none(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(live_text())
                                    .child(label),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .h(px(20.))
                            .px(px(7.))
                            .rounded(px(RADIUS_XS))
                            .bg(rgba(0x16a34a2b))
                            .border_1()
                            .border_color(live_border())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(live_text())
                            .child(i18n::t(lang, MsgKey::HostUpdateBannerInstall)),
                    )
                    .into_any_element(),
            )
        }
        HostUpdateState::Downloading {
            release, progress, ..
        } if !view.update_overlay_open => {
            let dl_label = match progress.total_bytes.filter(|&t| t > 0) {
                Some(t) => {
                    let pct = ((progress.downloaded_bytes as f64 / t as f64) * 100.0)
                        .clamp(0.0, 100.0)
                        .round() as u64;
                    let pct_s = i18n::format_integer(lang.locale, pct);
                    i18n::t_fmt(
                        lang,
                        MsgKey::HostUpdateBannerDownloadingPct,
                        &[("version", release.version.as_str()), ("pct", &pct_s)],
                    )
                }
                None => i18n::t_fmt(
                    lang,
                    MsgKey::HostUpdateBannerDownloading,
                    &[("version", release.version.as_str())],
                ),
            };
            Some(
                div()
                    .id("banner-update-downloading")
                    .w_full()
                    .h(px(30.))
                    .flex_none()
                    .px(px(10.))
                    .rounded(px(RADIUS_SM))
                    .bg(bg_card())
                    .border_1()
                    .border_color(border_hairline())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(bg_card_hover()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_update_overlay(cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Icon::new(IconName::LoaderCircle)
                                    .size(px(12.))
                                    .text_color(text_secondary())
                                    .flex_none(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(text_secondary())
                                    .child(dl_label),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_primary())
                            .child(i18n::t(lang, MsgKey::HostUpdateBannerView)),
                    )
                    .into_any_element(),
            )
        }
        _ => None,
    }
}

/// Renders the centered inline Update Overlay over a dark backdrop covering the Host Card.
pub fn render_update_overlay(
    view: &HostCardView,
    _window: &mut Window,
    cx: &mut Context<HostCardView>,
) -> Option<AnyElement> {
    if !view.update_overlay_open {
        return None;
    }

    let lang = view.resolved_language;
    let is_service = view.is_service_mode();
    let is_installing = view.is_installing_update();
    let effective_ver = view.effective_version();
    let active_release_ver = match &view.update_state {
        HostUpdateState::Available { release }
        | HostUpdateState::Downloading { release, .. }
        | HostUpdateState::ReadyToInstall { release, .. }
        | HostUpdateState::Installing { release, .. } => Some(release.version.as_str()),
        HostUpdateState::Error { release, .. } => release.as_ref().map(|r| r.version.as_str()),
        HostUpdateState::Idle | HostUpdateState::Checking | HostUpdateState::UpToDate { .. } => {
            None
        }
    };
    let install_mode = resolve_install_mode(
        is_service,
        view.is_service_reachable(),
        &view.snapshot.host_version,
        active_release_ver,
        view.running_from_install_exe,
        view.install_eligibility.as_ref(),
    );

    let header_title = i18n::t(
        lang,
        match &view.update_state {
            HostUpdateState::Idle | HostUpdateState::Checking => MsgKey::HostUpdateTitleChecking,
            HostUpdateState::UpToDate { .. } => MsgKey::HostUpdateTitleUpToDate,
            HostUpdateState::Available { .. } => MsgKey::HostUpdateTitleAvailable,
            HostUpdateState::Downloading { .. } => MsgKey::HostUpdateTitleDownloading,
            HostUpdateState::ReadyToInstall { .. } => MsgKey::HostUpdateTitleReady,
            HostUpdateState::Installing { .. } => MsgKey::HostUpdateTitleInstalling,
            HostUpdateState::Error { .. } => MsgKey::HostUpdateTitleError,
        },
    );

    let (body_el, footer_el) = match &view.update_state {
        HostUpdateState::Idle | HostUpdateState::Checking => {
            render_checking_content(view.update_prefs.check_on_launch, lang, cx)
        }
        HostUpdateState::UpToDate { latest_version } => render_up_to_date_content(
            view,
            &effective_ver,
            latest_version.as_deref(),
            lang,
            cx,
        ),
        HostUpdateState::Available { release } => {
            render_available_content(view, &effective_ver, release, install_mode, lang, cx)
        }
        HostUpdateState::Downloading {
            release,
            progress,
            save_only,
        } => render_downloading_content(release, *progress, *save_only, lang, cx),
        HostUpdateState::ReadyToInstall { release, staged } => {
            render_ready_content(view, release, staged, install_mode, lang, cx)
        }
        HostUpdateState::Installing {
            release,
            stage_label,
        } => render_installing_content(release, stage_label, is_service, lang),
        HostUpdateState::Error { message, release } => render_error_content(
            message,
            release.as_ref(),
            view.update_prefs.check_on_launch,
            lang,
            cx,
        ),
    };

    Some(
        div()
            .id("host-update-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x000000cc))
            .p(px(14.))
            .flex()
            .items_center()
            .justify_center()
            .font(ui_font_for_locale(lang.locale))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_update_overlay(cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.close_update_overlay(cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .id("host-update-modal-card")
                    .w_full()
                    .max_h(px(CARD_HEIGHT - 56.))
                    .rounded(px(RADIUS_MD))
                    .bg(bg_elevated())
                    .border_1()
                    .border_color(border_hairline())
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    // Header
                    .child(
                        div()
                            .flex_none()
                            .px(px(14.))
                            .py(px(11.))
                            .border_b_1()
                            .border_color(border_subtle())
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
                                    .gap(px(9.))
                                    .child(
                                        div()
                                            .size(px(28.))
                                            .flex_none()
                                            .rounded(px(RADIUS_SM))
                                            .bg(bg_field())
                                            .border_1()
                                            .border_color(border_hairline())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(ui::render_versyx_mark(18.)),
                                    )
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
                                                    .truncate()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(text_white())
                                                    .child(header_title),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .whitespace_nowrap()
                                                            .px(px(5.))
                                                            .py(px(1.))
                                                            .rounded(px(RADIUS_XS))
                                                            .bg(if is_service {
                                                                live_bg()
                                                            } else {
                                                                bg_field()
                                                            })
                                                            .border_1()
                                                            .border_color(if is_service {
                                                                live_border()
                                                            } else {
                                                                border_subtle()
                                                            })
                                                            .text_size(px(10.))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if is_service {
                                                                live_text()
                                                            } else {
                                                                text_secondary()
                                                            })
                                                            .child(i18n::t(
                                                                lang,
                                                                if is_service {
                                                                    MsgKey::HostUpdateModeService
                                                                } else {
                                                                    MsgKey::HostUpdateModeStandalone
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(MONO_FONT)
                                                            .text_size(px(10.5))
                                                            .text_color(text_dim())
                                                            .child(format!("v{effective_ver}")),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("host-upd-close")
                                    .flex_none()
                                    .size(px(24.))
                                    .rounded(px(RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(!is_installing, |btn| {
                                        btn.cursor_pointer()
                                            .hover(|s| s.bg(bg_hover()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.close_update_overlay(cx);
                                            }))
                                    })
                                    .child(
                                        Icon::new(IconName::Close)
                                            .size(px(13.))
                                            .text_color(if is_installing {
                                                text_dim()
                                            } else {
                                                text_muted()
                                            }),
                                    ),
                            ),
                    )
                    // Body
                    .child(body_el)
                    // Footer
                    .child(footer_el),
            )
            .into_any_element(),
    )
}

fn render_checking_content(
    check_on_launch: bool,
    lang: ResolvedLanguage,
    cx: &mut Context<HostCardView>,
) -> (AnyElement, AnyElement) {
    let body = div()
        .w_full()
        .p(px(16.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            div()
                .w_full()
                .py(px(22.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(
                    Icon::new(IconName::LoaderCircle)
                        .size(px(20.))
                        .text_color(text_primary()),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_primary())
                        .child(i18n::t(lang, MsgKey::HostUpdateCheckingReleases)),
                )
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(text_dim())
                        .child("versyxdigital/versyxdesk"),
                ),
        )
        .child(render_auto_check_toggle(check_on_launch, lang, cx))
        .into_any_element();

    let footer = overlay_footer()
        .justify_end()
        .child(ghost_button(
            "host-upd-checking-close",
            i18n::t(lang, MsgKey::CommonClose),
            cx.listener(|this, _, _, cx| {
                this.close_update_overlay(cx);
            }),
        ))
        .into_any_element();

    (body, footer)
}

fn render_up_to_date_content(
    view: &HostCardView,
    effective_ver: &str,
    latest_version: Option<&str>,
    lang: ResolvedLanguage,
    cx: &mut Context<HostCardView>,
) -> (AnyElement, AnyElement) {
    let publishing_note = latest_version.and_then(|lv| {
        let cur = SemVer::parse(effective_ver)?;
        let lat = SemVer::parse(lv)?;
        (lat > cur).then(|| {
            i18n::t_fmt(lang, MsgKey::HostUpdatePublishingNote, &[("version", lv)])
        })
    });
    let mismatch = view.service_version_mismatch();

    let body = div()
        .w_full()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .w_full()
                .py(px(14.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(
                    div()
                        .size(px(34.))
                        .rounded_full()
                        .bg(live_bg())
                        .border_1()
                        .border_color(live_border())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(IconName::CircleCheck)
                                .size(px(18.))
                                .text_color(live_dot()),
                        ),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(text_white())
                        .text_center()
                        .child(i18n::t(lang, MsgKey::HostUpdateUpToDateTitle)),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(text_muted())
                        .text_center()
                        .child(i18n::t_fmt(
                            lang,
                            MsgKey::HostUpdateUpToDateSub,
                            &[("version", effective_ver)],
                        )),
                ),
        )
        .when_some(mismatch, |col, mm| {
            let busy = view.service_busy;
            let disabled = busy.is_some() || view.is_installing_update();
            let btn_label = busy
                .map(|op| op.localized_label(lang))
                .unwrap_or_else(|| i18n::t(lang, MsgKey::HostUpdateBannerUpgradeService));
            col.child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(RADIUS_SM))
                    .bg(amber_bg())
                    .border_1()
                    .border_color(amber_border())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(MONO_FONT)
                            .text_size(px(11.))
                            .text_color(amber_text())
                            .child(mm.banner_label_localized(lang)),
                    )
                    .child(
                        div()
                            .id("host-upd-mismatch-upgrade")
                            .flex_none()
                            .whitespace_nowrap()
                            .h(px(24.))
                            .px(px(8.))
                            .rounded(px(RADIUS_SM))
                            .bg(rgba(0xf59e0b24))
                            .border_1()
                            .border_color(amber_border())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(amber_text())
                            .when(!disabled, |btn| {
                                btn.cursor_pointer()
                                    .hover(|s| s.bg(rgba(0xf59e0b38)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_update_overlay(cx);
                                        this.trigger_install_service(cx);
                                    }))
                            })
                            .child(btn_label),
                    ),
            )
        })
        .when_some(publishing_note, |col, note| {
            col.child(info_notice(note))
        })
        .child(render_auto_check_toggle(
            view.update_prefs.check_on_launch,
            lang,
            cx,
        ))
        .into_any_element();

    let footer = overlay_footer()
        .flex_wrap()
        .gap(px(6.))
        .justify_between()
        .child(ghost_button(
            "host-upd-releases",
            i18n::t(lang, MsgKey::HostUpdateGithubLink),
            cx.listener(|_this, _, _, cx| {
                open_safe_url(DEFAULT_RELEASES_PAGE_URL, cx);
            }),
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .id("host-upd-check-again")
                        .flex_none()
                        .whitespace_nowrap()
                        .h(px(28.))
                        .px(px(9.))
                        .rounded(px(RADIUS_SM))
                        .bg(bg_field())
                        .border_1()
                        .border_color(border_hairline())
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(text_primary())
                        .cursor_pointer()
                        .hover(|s| s.bg(bg_card_hover()).text_color(text_white()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.check_for_updates(true, cx);
                        }))
                        .child(
                            Icon::new(HostIcon::RefreshCw)
                                .size(px(11.5))
                                .flex_none()
                                .text_color(text_secondary()),
                        )
                        .child(i18n::t(lang, MsgKey::HostUpdateCheckAgain)),
                )
                .child(ghost_button(
                    "host-upd-uptodate-close",
                    i18n::t(lang, MsgKey::CommonClose),
                    cx.listener(|this, _, _, cx| {
                        this.close_update_overlay(cx);
                    }),
                )),
        )
        .into_any_element();

    (body, footer)
}

fn render_available_content(
    view: &HostCardView,
    effective_ver: &str,
    release: &UpdateReleaseInfo,
    install_mode: HostInstallMode,
    lang: ResolvedLanguage,
    cx: &mut Context<HostCardView>,
) -> (AnyElement, AnyElement) {
    let release_date = format_release_date_localized(release.published_at.as_deref(), lang);
    let size_label =
        (release.asset_size > 0).then(|| format_bytes_localized(release.asset_size, lang));
    let meta_parts: Vec<String> = release_date.into_iter().chain(size_label).collect();
    let meta_text = meta_parts.join(" · ");

    let show_release_title = {
        let name = release.name.trim();
        !name.is_empty()
            && !name.eq_ignore_ascii_case(&release.tag_name)
            && !name.eq_ignore_ascii_case(&release.version)
            && !name.eq_ignore_ascii_case(&format!("v{}", release.version))
    };

    let active_clients_warning = active_clients_warning_text(view.snapshot.clients.len(), lang);
    let eligibility_notice = match install_mode {
        HostInstallMode::SaveOnly => view
            .install_eligibility
            .as_ref()
            .and_then(|e| render_eligibility_notice(e, lang)),
        _ => None,
    };

    let github_url = release.html_url.clone();
    let skip_label = i18n::t_fmt(
        lang,
        MsgKey::HostUpdateSkipVersion,
        &[("version", release.version.as_str())],
    );
    let can_start_download = install_mode != HostInstallMode::Probing;
    let relaunch_only = install_mode == HostInstallMode::ServiceCardRelaunchOnly;
    let save_only = install_mode == HostInstallMode::SaveOnly;
    let cta_label = i18n::t(
        lang,
        match install_mode {
            HostInstallMode::Probing => MsgKey::HostUpdateCtaProbing,
            HostInstallMode::SystemService | HostInstallMode::StandaloneInPlace => {
                MsgKey::HostUpdateCtaDownloadUpdate
            }
            HostInstallMode::ServiceCardRelaunchOnly => MsgKey::HostUpdateCtaRestartCard,
            HostInstallMode::ServiceCardOnly => MsgKey::HostUpdateCtaDownloadUpdateCard,
            HostInstallMode::SaveOnly => MsgKey::HostUpdateCtaDownloadSaveExe,
        },
    );

    let body = div()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .overflow_hidden()
        // Version transition row
        .child(
            div()
                .flex_none()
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
                                .font_family(MONO_FONT)
                                .text_size(px(11.5))
                                .text_color(text_muted())
                                .child(format!("v{effective_ver}")),
                        )
                        .child(div().text_size(px(11.)).text_color(text_dim()).child("→"))
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(1.5))
                                .rounded(px(RADIUS_XS))
                                .bg(live_bg())
                                .border_1()
                                .border_color(live_border())
                                .font_family(MONO_FONT)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(live_text())
                                .child(format!("v{}", release.version)),
                        ),
                )
                .when(!meta_text.is_empty(), |row| {
                    row.child(
                        div()
                            .flex_none()
                            .font_family(MONO_FONT)
                            .text_size(px(10.5))
                            .text_color(text_dim())
                            .child(meta_text),
                    )
                }),
        )
        .when(show_release_title, |col| {
            col.child(
                div()
                    .flex_none()
                    .w_full()
                    .truncate()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(text_primary())
                    .child(release.name.clone()),
            )
        })
        // Scrollable release notes box
        // CRITICAL GPUI/Taffy invariant: `.flex().flex_col().overflow_hidden()` around `.overflow_y_scrollbar()`.
        .child(
            div()
                .flex_1()
                .min_h(px(92.))
                .max_h(px(164.))
                .w_full()
                .rounded(px(RADIUS_SM))
                .bg(bg_field())
                .border_1()
                .border_color(border_subtle())
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .id("host-update-notes-scroll")
                        .size_full()
                        .overflow_y_scrollbar()
                        .child(
                            div()
                                .w_full()
                                .p(px(10.))
                                .flex()
                                .flex_col()
                                .gap(px(5.))
                                .children(render_release_notes_elements(&release.body, lang)),
                        ),
                ),
        )
        // Active client warning (only when restarting the streaming host/service)
        .when(
            matches!(
                install_mode,
                HostInstallMode::SystemService | HostInstallMode::StandaloneInPlace
            ),
            |col| col.when_some(active_clients_warning, |c, msg| c.child(amber_notice(msg))),
        )
        // UAC note in SYSTEM Service mode
        .when(install_mode == HostInstallMode::SystemService, |col| {
            col.child(info_notice(
                i18n::t(lang, MsgKey::HostUpdateNoticeServiceUac).into_owned(),
            ))
        })
        // Service already updated and card runs from `%ProgramFiles%`: restart directly without re-downloading
        .when(install_mode == HostInstallMode::ServiceCardRelaunchOnly, |col| {
            col.child(info_notice(i18n::t_fmt(
                lang,
                MsgKey::HostUpdateNoticeServiceRelaunchCard,
                &[("version", view.snapshot.host_version.as_str())],
            )))
        })
        // Service already updated: only portable Host Card needs update
        .when(install_mode == HostInstallMode::ServiceCardOnly, |col| {
            col.child(info_notice(i18n::t_fmt(
                lang,
                MsgKey::HostUpdateNoticeServiceCardOnly,
                &[("version", view.snapshot.host_version.as_str())],
            )))
        })
        // Service already updated, card cannot self-replace (e.g., Cargo dev / read-only dir)
        .when(
            install_mode == HostInstallMode::SaveOnly && view.is_service_mode(),
            |col| {
                col.child(info_notice(i18n::t_fmt(
                    lang,
                    MsgKey::HostUpdateNoticeServiceSaveOnly,
                    &[("version", view.snapshot.host_version.as_str())],
                )))
            },
        )
        // Standalone non-eligible notice (Cargo checkout / read-only dir)
        .when_some(eligibility_notice, |col, notice| col.child(notice))
        // Auto-check toggle
        .child(render_auto_check_toggle(
            view.update_prefs.check_on_launch,
            lang,
            cx,
        ))
        .into_any_element();

    // Two-row compact footer tailored for the 408px-wide Host Card
    let footer = div()
        .flex_none()
        .px(px(14.))
        .py(px(10.))
        .border_t_1()
        .border_color(border_subtle())
        .bg(bg_field())
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(ghost_button(
                    "host-upd-skip",
                    skip_label,
                    cx.listener(|this, _, _, cx| {
                        this.skip_available_update(cx);
                    }),
                ))
                .child(ghost_button(
                    "host-upd-github",
                    i18n::t(lang, MsgKey::HostUpdateViewGithub),
                    cx.listener(move |_this, _, _, cx| {
                        open_safe_url(&github_url, cx);
                    }),
                )),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.))
                .child(ghost_button(
                    "host-upd-not-now",
                    i18n::t(lang, MsgKey::HostUpdateNotNow),
                    cx.listener(|this, _, _, cx| {
                        this.close_update_overlay(cx);
                    }),
                ))
                .child(
                    div()
                        .id("host-upd-download-cta")
                        .flex_none()
                        .whitespace_nowrap()
                        .h(px(28.))
                        .px(px(12.))
                        .rounded(px(RADIUS_SM))
                        .bg(if can_start_download {
                            live_bg()
                        } else {
                            bg_card()
                        })
                        .border_1()
                        .border_color(if can_start_download {
                            live_border()
                        } else {
                            border_subtle()
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(5.))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if can_start_download {
                            live_text()
                        } else {
                            text_dim()
                        })
                        .when(can_start_download, |btn| {
                            btn.cursor_pointer()
                                .hover(|s| s.bg(rgba(0x16a34a2e)).text_color(text_white()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if relaunch_only {
                                        this.relaunch_installed_card(cx);
                                    } else {
                                        this.start_update_download(save_only, cx);
                                    }
                                }))
                        })
                        .when(!can_start_download, |btn| {
                            btn.child(
                                Icon::new(IconName::LoaderCircle)
                                    .size(px(12.))
                                    .flex_none()
                                    .text_color(text_dim()),
                            )
                        })
                        .child(cta_label),
                ),
        )
        .into_any_element();

    (body, footer)
}

fn render_downloading_content(
    release: &UpdateReleaseInfo,
    progress: DownloadProgress,
    save_only: bool,
    lang: ResolvedLanguage,
    cx: &mut Context<HostCardView>,
) -> (AnyElement, AnyElement) {
    let stage_label = match progress.stage {
        DownloadStage::DownloadingBinary => i18n::t(
            lang,
            if save_only {
                MsgKey::HostUpdateDlBinarySaveOnly
            } else {
                MsgKey::HostUpdateDlBinaryHost
            },
        ),
        other => other.localized_label(lang),
    };

    let ratio = match progress.stage {
        DownloadStage::VerifyingChecksum | DownloadStage::ReadyToInstall => 1.0_f32,
        DownloadStage::FetchingChecksums => 0.06_f32,
        DownloadStage::DownloadingBinary => match progress.total_bytes {
            Some(total) if total > 0 => {
                (progress.downloaded_bytes as f64 / total as f64).clamp(0.0, 1.0) as f32
            }
            _ => 0.25_f32,
        },
    };

    let bytes_label = match progress.total_bytes {
        Some(total) if total > 0 => {
            let pct = ((progress.downloaded_bytes as f64 / total as f64) * 100.0)
                .clamp(0.0, 100.0)
                .round() as u64;
            let dl_s = format_bytes_localized(progress.downloaded_bytes, lang);
            let tot_s = format_bytes_localized(total, lang);
            let pct_s = i18n::format_integer(lang.locale, pct);
            i18n::t_fmt(
                lang,
                MsgKey::HostUpdateDlBytesProgress,
                &[("downloaded", &dl_s), ("total", &tot_s), ("pct", &pct_s)],
            )
        }
        _ if progress.downloaded_bytes > 0 => {
            let dl_s = format_bytes_localized(progress.downloaded_bytes, lang);
            i18n::t_fmt(lang, MsgKey::HostUpdateDlBytesOnly, &[("downloaded", &dl_s)])
        }
        _ => i18n::t(lang, MsgKey::HostUpdateDlPreparing).into_owned(),
    };

    let body = div()
        .w_full()
        .p(px(16.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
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
                        .gap(px(7.))
                        .child(
                            Icon::new(IconName::LoaderCircle)
                                .size(px(14.))
                                .text_color(text_primary())
                                .flex_none(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(text_primary())
                                .child(stage_label),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(RADIUS_XS))
                        .bg(bg_field())
                        .border_1()
                        .border_color(border_hairline())
                        .font_family(MONO_FONT)
                        .text_size(px(10.))
                        .text_color(text_secondary())
                        .child(format!("v{}", release.version)),
                ),
        )
        // Progress bar
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .w_full()
                        .h(px(6.))
                        .rounded_full()
                        .bg(bg_field())
                        .border_1()
                        .border_color(border_subtle())
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(ratio))
                                .rounded_full()
                                .bg(live_dot()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .font_family(MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(text_muted())
                        .child(div().min_w_0().truncate().child(release.asset_name.clone()))
                        .child(div().flex_none().whitespace_nowrap().child(bytes_label)),
                ),
        )
        .child(
            div()
                .text_size(px(11.))
                .text_color(text_dim())
                .child(i18n::t(
                    lang,
                    if save_only {
                        MsgKey::HostUpdateDlHintSaveOnly
                    } else {
                        MsgKey::HostUpdateDlHintConfirm
                    },
                )),
        )
        .into_any_element();

    let footer = overlay_footer()
        .justify_end()
        .child(ghost_button(
            "host-upd-cancel-dl",
            i18n::t(lang, MsgKey::CommonCancel),
            cx.listener(|this, _, _, cx| {
                this.cancel_update_download(cx);
            }),
        ))
        .into_any_element();

    (body, footer)
}

fn render_ready_content(
    view: &HostCardView,
    release: &UpdateReleaseInfo,
    staged: &StagedUpdate,
    install_mode: HostInstallMode,
    lang: ResolvedLanguage,
    cx: &mut Context<HostCardView>,
) -> (AnyElement, AnyElement) {
    let short_hash = short_sha256_preview(&staged.sha256_hex);
    let active_clients_warning = active_clients_warning_text(view.snapshot.clients.len(), lang);
    let save_only = install_mode == HostInstallMode::SaveOnly;
    let eligibility_notice = if save_only {
        view.install_eligibility
            .as_ref()
            .and_then(|e| render_eligibility_notice(e, lang))
    } else {
        None
    };

    let body = div()
        .w_full()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .px(px(10.))
                .py(px(9.))
                .rounded(px(RADIUS_SM))
                .bg(live_bg())
                .border_1()
                .border_color(live_border())
                .flex()
                .items_start()
                .gap(px(8.))
                .child(
                    Icon::new(IconName::CircleCheck)
                        .size(px(16.))
                        .text_color(live_dot())
                        .flex_none(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(live_text())
                                .child(i18n::t(lang, MsgKey::HostUpdateReadyVerified)),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .font_family(MONO_FONT)
                                .text_size(px(10.5))
                                .text_color(text_secondary())
                                .child(format!(
                                    "v{} · {} · {}",
                                    release.version,
                                    format_bytes_localized(staged.size_bytes, lang),
                                    short_hash
                                )),
                        ),
                ),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(text_muted())
                .child(i18n::t(
                    lang,
                    match install_mode {
                        HostInstallMode::SystemService => MsgKey::HostUpdateReadyDescService,
                        HostInstallMode::ServiceCardRelaunchOnly => {
                            MsgKey::HostUpdateReadyDescRelaunch
                        }
                        HostInstallMode::ServiceCardOnly => MsgKey::HostUpdateReadyDescCardOnly,
                        HostInstallMode::StandaloneInPlace => MsgKey::HostUpdateReadyDescStandalone,
                        HostInstallMode::SaveOnly => MsgKey::HostUpdateReadyDescSaveOnly,
                        HostInstallMode::Probing => MsgKey::HostUpdateReadyDescProbing,
                    },
                )),
        )
        .when(
            matches!(
                install_mode,
                HostInstallMode::SystemService | HostInstallMode::StandaloneInPlace
            ),
            |col| col.when_some(active_clients_warning, |c, msg| c.child(amber_notice(msg))),
        )
        .when(install_mode == HostInstallMode::SystemService, |col| {
            col.child(info_notice(
                i18n::t(lang, MsgKey::HostUpdateReadyUacRollback).into_owned(),
            ))
        })
        .when_some(eligibility_notice, |col, notice| col.child(notice))
        .into_any_element();

    let footer = match install_mode {
        HostInstallMode::SystemService => overlay_footer()
            .flex_wrap()
            .justify_end()
            .gap(px(6.))
            .child(ghost_button(
                "host-upd-ready-later",
                i18n::t(lang, MsgKey::HostUpdateLater),
                cx.listener(|this, _, _, cx| {
                    this.close_update_overlay(cx);
                }),
            ))
            .child(primary_button(
                "host-upd-install-svc",
                i18n::t(lang, MsgKey::HostUpdateBtnUpdateServiceNow),
                cx.listener(|this, _, _, cx| {
                    this.install_staged_update(cx);
                }),
            ))
            .into_any_element(),
        HostInstallMode::ServiceCardRelaunchOnly => overlay_footer()
            .flex_wrap()
            .justify_end()
            .gap(px(6.))
            .child(ghost_button(
                "host-upd-ready-later",
                i18n::t(lang, MsgKey::HostUpdateLater),
                cx.listener(|this, _, _, cx| {
                    this.close_update_overlay(cx);
                }),
            ))
            .child(primary_button(
                "host-upd-relaunch-card",
                i18n::t(lang, MsgKey::HostUpdateBtnRestartCardNow),
                cx.listener(|this, _, _, cx| {
                    this.relaunch_installed_card(cx);
                }),
            ))
            .into_any_element(),
        HostInstallMode::ServiceCardOnly => overlay_footer()
            .flex_wrap()
            .justify_end()
            .gap(px(6.))
            .child(ghost_button(
                "host-upd-ready-later",
                i18n::t(lang, MsgKey::HostUpdateLater),
                cx.listener(|this, _, _, cx| {
                    this.close_update_overlay(cx);
                }),
            ))
            .child(primary_button(
                "host-upd-install-card",
                i18n::t(lang, MsgKey::HostUpdateBtnUpdateRestartCard),
                cx.listener(|this, _, _, cx| {
                    this.install_staged_update(cx);
                }),
            ))
            .into_any_element(),
        HostInstallMode::StandaloneInPlace => overlay_footer()
            .flex_wrap()
            .justify_end()
            .gap(px(6.))
            .child(ghost_button(
                "host-upd-ready-later",
                i18n::t(lang, MsgKey::HostUpdateLater),
                cx.listener(|this, _, _, cx| {
                    this.close_update_overlay(cx);
                }),
            ))
            .child(primary_button(
                "host-upd-install-standalone",
                i18n::t(lang, MsgKey::HostUpdateBtnInstallRestartNow),
                cx.listener(|this, _, _, cx| {
                    this.install_staged_update(cx);
                }),
            ))
            .into_any_element(),
        HostInstallMode::SaveOnly => overlay_footer()
            .flex_wrap()
            .justify_end()
            .gap(px(6.))
            .child(ghost_button(
                "host-upd-ready-close",
                i18n::t(lang, MsgKey::CommonClose),
                cx.listener(|this, _, _, cx| {
                    this.close_update_overlay(cx);
                }),
            ))
            .child(primary_button(
                "host-upd-save-exe",
                i18n::t(lang, MsgKey::HostUpdateBtnSaveVerifiedExe),
                cx.listener(|this, _, _, cx| {
                    this.save_verified_update_as(cx);
                }),
            ))
            .into_any_element(),
        HostInstallMode::Probing => overlay_footer()
            .flex_wrap()
            .justify_end()
            .gap(px(6.))
            .child(ghost_button(
                "host-upd-ready-close",
                i18n::t(lang, MsgKey::CommonClose),
                cx.listener(|this, _, _, cx| {
                    this.close_update_overlay(cx);
                }),
            ))
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .h(px(28.))
                    .px(px(11.))
                    .rounded(px(RADIUS_SM))
                    .bg(bg_card())
                    .border_1()
                    .border_color(border_subtle())
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(5.))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(text_dim())
                    .child(
                        Icon::new(IconName::LoaderCircle)
                            .size(px(12.))
                            .flex_none()
                            .text_color(text_dim()),
                    )
                    .child(i18n::t(lang, MsgKey::HostUpdateCtaProbing)),
            )
            .into_any_element(),
    };

    (body, footer)
}

fn render_installing_content(
    release: &UpdateReleaseInfo,
    stage_label: &str,
    is_service: bool,
    lang: ResolvedLanguage,
) -> (AnyElement, AnyElement) {
    let applying_line = i18n::t_fmt(
        lang,
        if is_service {
            MsgKey::HostUpdateApplyingService
        } else {
            MsgKey::HostUpdateApplyingStandalone
        },
        &[("version", release.version.as_str())],
    );
    let body = div()
        .w_full()
        .p(px(18.))
        .py(px(28.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(9.))
        .child(
            Icon::new(IconName::LoaderCircle)
                .size(px(22.))
                .text_color(text_primary()),
        )
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_white())
                .text_center()
                .child(stage_label.to_string()),
        )
        .child(
            div()
                .font_family(MONO_FONT)
                .text_size(px(11.))
                .text_color(text_dim())
                .text_center()
                .child(applying_line),
        )
        .into_any_element();

    let footer = overlay_footer()
        .justify_end()
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .h(px(28.))
                .px(px(12.))
                .rounded(px(RADIUS_SM))
                .bg(bg_card())
                .border_1()
                .border_color(border_subtle())
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_dim())
                .child(i18n::t(lang, MsgKey::HostUpdateInstallingBtn)),
        )
        .into_any_element();

    (body, footer)
}

fn render_error_content(
    message: &str,
    release: Option<&UpdateReleaseInfo>,
    check_on_launch: bool,
    lang: ResolvedLanguage,
    cx: &mut Context<HostCardView>,
) -> (AnyElement, AnyElement) {
    let releases_url = release
        .map(|r| r.html_url.clone())
        .unwrap_or_else(|| DEFAULT_RELEASES_PAGE_URL.to_string());

    let body = div()
        .w_full()
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .px(px(10.))
                .py(px(9.))
                .rounded(px(RADIUS_SM))
                .bg(rose_bg())
                .border_1()
                .border_color(rose_border())
                .flex()
                .items_start()
                .gap(px(8.))
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .size(px(14.))
                        .text_color(rose_text())
                        .flex_none(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(11.5))
                        .text_color(rose_text())
                        .child(message.to_string()),
                ),
        )
        .child(
            div()
                .text_size(px(11.))
                .text_color(text_muted())
                .child(i18n::t(lang, MsgKey::HostUpdateErrorHint)),
        )
        .child(render_auto_check_toggle(check_on_launch, lang, cx))
        .into_any_element();

    let footer = overlay_footer()
        .flex_wrap()
        .gap(px(6.))
        .justify_between()
        .child(ghost_button(
            "host-upd-err-github",
            i18n::t(lang, MsgKey::HostUpdateGithubLink),
            cx.listener(move |_this, _, _, cx| {
                open_safe_url(&releases_url, cx);
            }),
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(ghost_button(
                    "host-upd-err-close",
                    i18n::t(lang, MsgKey::CommonClose),
                    cx.listener(|this, _, _, cx| {
                        this.close_update_overlay(cx);
                    }),
                ))
                .child(primary_button(
                    "host-upd-err-retry",
                    i18n::t(lang, MsgKey::CommonRetry),
                    cx.listener(|this, _, _, cx| {
                        this.retry_from_update_error(cx);
                    }),
                )),
        )
        .into_any_element();

    (body, footer)
}

fn render_auto_check_toggle(
    enabled: bool,
    lang: ResolvedLanguage,
    cx: &mut Context<HostCardView>,
) -> impl IntoElement {
    div()
        .id("host-upd-autocheck-toggle")
        .flex_none()
        .w_full()
        .px(px(9.))
        .py(px(7.))
        .rounded(px(RADIUS_SM))
        .bg(bg_field())
        .border_1()
        .border_color(border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(bg_card_hover()).border_color(border_hairline()))
        .on_click(cx.listener(|this, _, _, cx| {
            this.toggle_check_on_launch(cx);
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(11.5))
                .text_color(text_secondary())
                .child(i18n::t(lang, MsgKey::HostUpdateAutoCheck)),
        )
        .child(toggle_switch(enabled, false, false))
}

fn render_eligibility_notice(
    eligibility: &InstallEligibility,
    lang: ResolvedLanguage,
) -> Option<AnyElement> {
    match eligibility {
        InstallEligibility::Supported { .. } => None,
        InstallEligibility::CargoCheckout { .. } => Some(info_notice(
            i18n::t(lang, MsgKey::HostUpdateEligCargo).into_owned(),
        )),
        InstallEligibility::ReadOnlyDirectory { exe_path } => {
            let folder = exe_path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| exe_path.display().to_string());
            Some(amber_notice(i18n::t_fmt(
                lang,
                MsgKey::HostUpdateEligReadOnly,
                &[("folder", folder.as_str())],
            )))
        }
        InstallEligibility::UnsupportedPlatform => Some(info_notice(
            i18n::t(lang, MsgKey::HostUpdateEligUnsupported).into_owned(),
        )),
    }
}

fn active_clients_warning_text(client_count: usize, lang: ResolvedLanguage) -> Option<String> {
    if client_count == 0 {
        None
    } else {
        Some(i18n::t_plural(
            lang,
            MsgKey::HostUpdateActiveClientsWarn,
            client_count as u64,
            &[],
        ))
    }
}

fn render_release_notes_elements(body: &str, lang: ResolvedLanguage) -> Vec<AnyElement> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return vec![
            div()
                .text_size(px(11.))
                .text_color(text_dim())
                .child(i18n::t(lang, MsgKey::HostUpdateNotesEmpty))
                .into_any_element(),
        ];
    }

    let mut elements = Vec::new();
    for raw_line in trimmed.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(heading) = line
            .strip_prefix("### ")
            .or_else(|| line.strip_prefix("## "))
            .or_else(|| line.strip_prefix("# "))
        {
            elements.push(
                div()
                    .w_full()
                    .pt(px(3.))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(text_white())
                    .child(strip_basic_inline_markdown(heading.trim()))
                    .into_any_element(),
            );
        } else if let Some(item) = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .or_else(|| line.strip_prefix("• "))
        {
            elements.push(
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(text_dim())
                            .child("•"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.))
                            .text_color(text_secondary())
                            .child(strip_basic_inline_markdown(item.trim())),
                    )
                    .into_any_element(),
            );
        } else {
            elements.push(
                div()
                    .w_full()
                    .text_size(px(11.))
                    .text_color(text_secondary())
                    .child(strip_basic_inline_markdown(line))
                    .into_any_element(),
            );
        }
    }

    if elements.is_empty() {
        elements.push(
            div()
                .text_size(px(11.))
                .text_color(text_dim())
                .child(i18n::t(lang, MsgKey::HostUpdateNotesEmpty))
                .into_any_element(),
        );
    }
    elements
}

fn strip_basic_inline_markdown(input: &str) -> String {
    input.replace("**", "").replace('`', "")
}

fn info_notice(text: String) -> AnyElement {
    div()
        .flex_none()
        .w_full()
        .px(px(9.))
        .py(px(7.))
        .rounded(px(RADIUS_SM))
        .bg(bg_field())
        .border_1()
        .border_color(border_hairline())
        .flex()
        .items_start()
        .gap(px(7.))
        .child(
            Icon::new(IconName::Info)
                .size(px(13.))
                .text_color(text_secondary())
                .flex_none(),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(11.))
                .text_color(text_secondary())
                .child(text),
        )
        .into_any_element()
}

fn amber_notice(text: String) -> AnyElement {
    div()
        .flex_none()
        .w_full()
        .px(px(9.))
        .py(px(7.))
        .rounded(px(RADIUS_SM))
        .bg(amber_bg())
        .border_1()
        .border_color(amber_border())
        .flex()
        .items_start()
        .gap(px(7.))
        .child(
            Icon::new(IconName::TriangleAlert)
                .size(px(13.))
                .text_color(amber_text())
                .flex_none(),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(11.))
                .text_color(amber_text())
                .child(text),
        )
        .into_any_element()
}

fn overlay_footer() -> gpui::Div {
    div()
        .flex_none()
        .px(px(14.))
        .py(px(10.))
        .border_t_1()
        .border_color(border_subtle())
        .bg(bg_field())
        .flex()
        .items_center()
}

fn ghost_button(
    id: &'static str,
    label: impl Into<SharedString>,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .whitespace_nowrap()
        .h(px(28.))
        .px(px(8.))
        .rounded(px(RADIUS_SM))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(text_secondary())
        .cursor_pointer()
        .hover(|s| s.bg(bg_hover()).text_color(text_white()))
        .on_click(on_click)
        .child(label.into())
}

fn primary_button(
    id: &'static str,
    label: impl Into<SharedString>,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .whitespace_nowrap()
        .h(px(28.))
        .px(px(11.))
        .rounded(px(RADIUS_SM))
        .bg(live_bg())
        .border_1()
        .border_color(live_border())
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(live_text())
        .cursor_pointer()
        .hover(|s| s.bg(rgba(0x16a34a2e)).text_color(text_white()))
        .on_click(on_click)
        .child(label.into())
}

pub fn open_safe_url(raw: &str, cx: &mut App) {
    if let Some(safe_url) = updater::sanitize_external_url(raw) {
        cx.open_url(&safe_url);
    } else {
        tracing::warn!(url = %raw.trim(), "Blocked unsafe external update URL");
    }
}

fn format_bytes_localized(bytes: u64, lang: ResolvedLanguage) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{} MB", i18n::format_decimal(lang.locale, bytes as f64 / MB, 1))
    } else if bytes as f64 >= KB {
        format!("{} KB", i18n::format_decimal(lang.locale, bytes as f64 / KB, 1))
    } else {
        format!("{} B", i18n::format_integer(lang.locale, bytes))
    }
}

fn format_release_date_localized(
    published_at: Option<&str>,
    lang: ResolvedLanguage,
) -> Option<String> {
    let raw = published_at?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        if lang.locale == i18n::Locale::En && !lang.pseudo {
            return Some(dt.format("%b %d, %Y").to_string());
        }
        return Some(i18n::format_date_short(lang.locale, dt.date_naive()));
    }
    let date_prefix = raw.split('T').next().unwrap_or(raw).trim();
    (!date_prefix.is_empty()).then(|| date_prefix.to_string())
}

fn short_sha256_preview(hex: &str) -> String {
    let trimmed = hex.trim();
    if trimmed.len() >= 16 && trimmed.is_ascii() {
        format!("{}…{}", &trimmed[..8], &trimmed[trimmed.len() - 8..])
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_roundtrip_atomic_writes_and_skipped_version() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-host-ui-prefs-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let prefs_path = tmp_dir.join(UI_PREFS_FILENAME);

        // Missing file loads defaults (`check_on_launch: true, skipped_version: None`).
        let initial = load_update_prefs_from(&prefs_path);
        assert_eq!(initial, HostUpdatePreferences::default());
        assert!(initial.check_on_launch);
        assert_eq!(initial.skipped_version, None);
        assert!(!initial.is_version_skipped("0.1.5"));

        // Save custom preferences atomically and verify round-trip.
        let mut prefs = HostUpdatePreferences {
            check_on_launch: false,
            skipped_version: None,
        };
        prefs.set_skipped_version(Some(" v0.1.5 ".to_string()));
        assert_eq!(prefs.skipped_version.as_deref(), Some("0.1.5"));
        assert!(prefs.is_version_skipped("0.1.5"));
        assert!(prefs.is_version_skipped("v0.1.5"));
        assert!(prefs.is_version_skipped("V0.1.5"));
        assert!(!prefs.is_version_skipped("0.1.6"));

        save_update_prefs_to(&prefs_path, &prefs).expect("save first prefs");
        let loaded = load_update_prefs_from(&prefs_path);
        assert_eq!(loaded, prefs);

        // Overwrite atomically and confirm no leftover temp files remain.
        let updated = HostUpdatePreferences {
            check_on_launch: true,
            skipped_version: Some("0.2.0".to_string()),
        };
        save_update_prefs_to(&prefs_path, &updated).expect("overwrite prefs");
        let loaded2 = load_update_prefs_from(&prefs_path);
        assert_eq!(loaded2, updated);

        let entries: Vec<String> = std::fs::read_dir(&tmp_dir)
            .expect("read tmp dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec![UI_PREFS_FILENAME.to_string()]);

        // Corrupted JSON falls back cleanly to defaults without panicking.
        std::fs::write(&prefs_path, "{ not valid json").expect("write corrupt prefs");
        assert_eq!(
            load_update_prefs_from(&prefs_path),
            HostUpdatePreferences::default()
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn user_data_dir_never_writes_into_programdata_service_dir() {
        let fake_service_dir = Path::new(r"C:\ProgramData\VersyxDesk-Host");
        let resolved_same = resolve_user_data_dir_with_service_dir(fake_service_dir, fake_service_dir);
        assert!(!is_path_inside_or_equal(&resolved_same, fake_service_dir));

        let nested = Path::new(r"C:\ProgramData\VersyxDesk-Host\sub");
        let resolved_nested = resolve_user_data_dir_with_service_dir(nested, fake_service_dir);
        assert!(!is_path_inside_or_equal(&resolved_nested, fake_service_dir));

        let user_dir = Path::new(r"C:\Users\Alice\AppData\Local\VersyxDesk-Host");
        assert_eq!(
            resolve_user_data_dir_with_service_dir(user_dir, fake_service_dir),
            user_dir
        );
    }

    #[test]
    fn effective_version_and_service_mismatch_detection() {
        // Standalone mode never reports a service mismatch and uses card version.
        assert_eq!(
            detect_service_version_mismatch(false, true, "", "0.1.5"),
            None
        );
        assert_eq!(
            effective_current_version(false, true, "0.1.3", "0.1.5"),
            "0.1.5"
        );

        // Unreachable RemoteIpc does not claim legacy service mismatch.
        assert_eq!(
            detect_service_version_mismatch(true, false, "", "0.1.5"),
            None
        );
        assert_eq!(
            effective_current_version(true, false, "0.1.3", "0.1.5"),
            "0.1.5"
        );

        // Reachable RemoteIpc with empty host_version -> LegacyService banner, card version fallback.
        let legacy = detect_service_version_mismatch(true, true, "", "0.1.5")
            .expect("legacy mismatch expected");
        assert_eq!(
            legacy,
            ServiceVersionMismatch::LegacyService {
                card_version: "0.1.5".to_string(),
            }
        );
        assert_eq!(legacy.banner_label(), "Legacy service · Card v0.1.5");
        assert_eq!(effective_current_version(true, true, "", "0.1.5"), "0.1.5");

        // Reachable RemoteIpc with service < card -> ServiceOlder banner + min(card, service).
        let older = detect_service_version_mismatch(true, true, "0.1.4", "0.1.5")
            .expect("service older mismatch expected");
        assert_eq!(
            older,
            ServiceVersionMismatch::ServiceOlder {
                service_version: "0.1.4".to_string(),
                card_version: "0.1.5".to_string(),
            }
        );
        assert_eq!(older.banner_label(), "Service v0.1.4 · Card v0.1.5");
        assert_eq!(
            effective_current_version(true, true, "0.1.4", "0.1.5"),
            "0.1.4"
        );

        // Matching versions -> no mismatch.
        assert_eq!(
            detect_service_version_mismatch(true, true, "0.1.5", "0.1.5"),
            None
        );
        assert_eq!(
            effective_current_version(true, true, "0.1.5", "0.1.5"),
            "0.1.5"
        );

        // Service newer than portable card -> no "Upgrade Service" mismatch, but effective version is min (card).
        assert_eq!(
            detect_service_version_mismatch(true, true, "0.1.6", "0.1.5"),
            None
        );
        assert_eq!(
            effective_current_version(true, true, "0.1.6", "0.1.5"),
            "0.1.5"
        );
    }

    #[test]
    fn install_mode_eligibility_and_service_updater_selection() {
        let supported = InstallEligibility::Supported {
            exe_path: PathBuf::from(r"C:\Tools\VersyxDesk-Host.exe"),
        };
        let cargo = InstallEligibility::CargoCheckout {
            exe_path: PathBuf::from(r"C:\repo\target\debug\versyxdesk-host.exe"),
        };
        let readonly = InstallEligibility::ReadOnlyDirectory {
            exe_path: PathBuf::from(r"C:\Program Files\VersyxDesk\VersyxDesk-Host.exe"),
        };

        // SYSTEM service mode uses elevated service update whenever the service itself is behind
        // (regardless of unelevated dir eligibility).
        assert_eq!(
            resolve_install_mode(true, true, "0.1.4", Some("0.1.5"), Some(true), None),
            HostInstallMode::SystemService
        );
        assert_eq!(
            resolve_install_mode(
                true,
                true,
                "0.1.4",
                Some("0.1.5"),
                Some(true),
                Some(&readonly)
            ),
            HostInstallMode::SystemService
        );
        assert_eq!(
            resolve_install_mode(
                true,
                true,
                "0.1.4",
                Some("0.1.5"),
                Some(false),
                Some(&cargo)
            ),
            HostInstallMode::SystemService
        );
        // Legacy pre-0.1.5 service (empty host_version) still uses SystemService.
        assert_eq!(
            resolve_install_mode(true, true, "", Some("0.1.5"), Some(false), Some(&cargo)),
            HostInstallMode::SystemService
        );

        // Standalone mode respects eligibility probe.
        assert_eq!(
            resolve_install_mode(false, false, "", Some("0.1.5"), Some(false), None),
            HostInstallMode::Probing
        );
        assert_eq!(
            resolve_install_mode(
                false,
                false,
                "",
                Some("0.1.5"),
                Some(false),
                Some(&supported)
            ),
            HostInstallMode::StandaloneInPlace
        );
        assert_eq!(
            resolve_install_mode(false, false, "", Some("0.1.5"), Some(false), Some(&cargo)),
            HostInstallMode::SaveOnly
        );
        assert_eq!(
            resolve_install_mode(
                false,
                false,
                "",
                Some("0.1.5"),
                Some(false),
                Some(&readonly)
            ),
            HostInstallMode::SaveOnly
        );
        assert_eq!(
            resolve_install_mode(
                false,
                false,
                "",
                Some("0.1.5"),
                Some(false),
                Some(&InstallEligibility::UnsupportedPlatform)
            ),
            HostInstallMode::SaveOnly
        );

        // Elevated service updater binary selection:
        // Prefer installed service binary ONLY when it exists AND reported a non-empty host_version.
        let install_exe = Path::new(r"C:\Program Files\VersyxDesk\VersyxDesk-Host.exe");
        let portable_exe = Path::new(r"C:\Users\Alice\Downloads\VersyxDesk-Host.exe");
        assert_eq!(
            select_elevated_service_updater_exe(install_exe, true, "0.1.5", portable_exe),
            install_exe
        );
        // Legacy pre-0.1.5 service (empty host_version) falls back to current_exe.
        assert_eq!(
            select_elevated_service_updater_exe(install_exe, true, "", portable_exe),
            portable_exe
        );
        // Missing install_exe falls back to current_exe.
        assert_eq!(
            select_elevated_service_updater_exe(install_exe, false, "0.1.5", portable_exe),
            portable_exe
        );
    }

    #[test]
    fn service_already_updated_skips_service_update_for_stale_card() {
        let supported = InstallEligibility::Supported {
            exe_path: PathBuf::from(r"C:\Tools\VersyxDesk-Host.exe"),
        };
        let cargo = InstallEligibility::CargoCheckout {
            exe_path: PathBuf::from(r"C:\repo\target\debug\versyxdesk-host.exe"),
        };
        let readonly = InstallEligibility::ReadOnlyDirectory {
            exe_path: PathBuf::from(r"C:\Program Files\VersyxDesk\VersyxDesk-Host.exe"),
        };

        // service_ver (0.1.6) >= release_ver (0.1.6) > card_ver (0.1.5)
        assert_eq!(
            effective_current_version(true, true, "0.1.6", "0.1.5"),
            "0.1.5"
        );
        assert!(service_already_at_or_above(true, true, "0.1.6", "0.1.6"));
        assert!(service_already_at_or_above(true, true, "0.1.7", "0.1.6"));
        assert!(!service_already_at_or_above(true, true, "0.1.5", "0.1.6"));
        assert!(!service_already_at_or_above(true, false, "0.1.6", "0.1.6"));
        assert!(!service_already_at_or_above(false, true, "0.1.6", "0.1.6"));

        // Running directly from %ProgramFiles% install exe -> card-only direct relaunch (no download, no UAC).
        assert_eq!(
            resolve_install_mode(
                true,
                true,
                "0.1.6",
                Some("0.1.6"),
                Some(true),
                Some(&readonly)
            ),
            HostInstallMode::ServiceCardRelaunchOnly
        );
        // Writable portable Host Card EXE -> card-only in-place swap (no UAC).
        assert_eq!(
            resolve_install_mode(
                true,
                true,
                "0.1.6",
                Some("0.1.6"),
                Some(false),
                Some(&supported)
            ),
            HostInstallMode::ServiceCardOnly
        );
        // Cargo dev checkout or non-install read-only dir -> SaveOnly (never loops into INVALID_REQUEST).
        assert_eq!(
            resolve_install_mode(
                true,
                true,
                "0.1.6",
                Some("0.1.6"),
                Some(false),
                Some(&cargo)
            ),
            HostInstallMode::SaveOnly
        );
        assert_eq!(
            resolve_install_mode(
                true,
                true,
                "0.1.6",
                Some("0.1.6"),
                Some(false),
                Some(&readonly)
            ),
            HostInstallMode::SaveOnly
        );
        // While probing path/eligibility -> Probing.
        assert_eq!(
            resolve_install_mode(true, true, "0.1.6", Some("0.1.6"), None, None),
            HostInstallMode::Probing
        );
    }

    #[test]
    fn service_lacks_audio_ipc_gates_only_pre_0_1_7_mismatched_services() {
        // Standalone or unreachable never reports unsupported audio IPC
        assert!(!service_lacks_audio_ipc(false, true, "0.1.6", "0.1.7"));
        assert!(!service_lacks_audio_ipc(true, false, "0.1.6", "0.1.7"));
        // Matching dev/current version (e.g. local 0.1.6 dev service + 0.1.6 dev card) is allowed
        assert!(!service_lacks_audio_ipc(true, true, "0.1.6", "0.1.6"));
        // Legacy pre-0.1.5 (empty version) and 0.1.6 services behind a 0.1.7+ card lack audio IPC
        assert!(service_lacks_audio_ipc(true, true, "", "0.1.7"));
        assert!(service_lacks_audio_ipc(true, true, "0.1.6", "0.1.7"));
        assert!(service_lacks_audio_ipc(true, true, "0.1.6", "0.1.8"));
        // Forward compatibility: a 0.1.7 service behind a future 0.1.8+ card DOES support audio IPC
        assert!(!service_lacks_audio_ipc(true, true, "0.1.7", "0.1.8"));
        assert!(!service_lacks_audio_ipc(true, true, "0.1.7", "0.1.7"));
    }

    #[test]
    fn service_lacks_ui_automation_ipc_gates_only_pre_0_1_9_mismatched_services() {
        assert!(!service_lacks_ui_automation_ipc(false, true, "0.1.8", "0.1.9"));
        assert!(!service_lacks_ui_automation_ipc(true, false, "0.1.8", "0.1.9"));
        assert!(!service_lacks_ui_automation_ipc(true, true, "0.1.8", "0.1.8"));
        assert!(service_lacks_ui_automation_ipc(true, true, "", "0.1.9"));
        assert!(service_lacks_ui_automation_ipc(true, true, "0.1.8", "0.1.9"));
        assert!(service_lacks_ui_automation_ipc(true, true, "0.1.8", "0.2.0"));
        assert!(!service_lacks_ui_automation_ipc(true, true, "0.1.9", "0.2.0"));
        assert!(!service_lacks_ui_automation_ipc(true, true, "0.1.9", "0.1.9"));
    }

    #[test]
    fn service_lacks_m4_ipc_gates_only_pre_0_1_10_mismatched_services() {
        assert!(!service_lacks_m4_ipc(false, true, "0.1.9", "0.1.10"));
        assert!(!service_lacks_m4_ipc(true, false, "0.1.9", "0.1.10"));
        assert!(!service_lacks_m4_ipc(true, true, "0.1.9", "0.1.9"));
        assert!(service_lacks_m4_ipc(true, true, "", "0.1.10"));
        assert!(service_lacks_m4_ipc(true, true, "0.1.9", "0.1.10"));
        assert!(service_lacks_m4_ipc(true, true, "0.1.9", "0.2.0"));
        assert!(!service_lacks_m4_ipc(true, true, "0.1.10", "0.2.0"));
        assert!(!service_lacks_m4_ipc(true, true, "0.1.10", "0.1.10"));
    }

    #[test]
    fn service_lacks_m8_power_ipc_gates_only_pre_0_1_16_mismatched_services() {
        assert!(!service_lacks_m8_power_ipc(false, true, "0.1.15", "0.1.16"));
        assert!(!service_lacks_m8_power_ipc(true, false, "0.1.15", "0.1.16"));
        assert!(!service_lacks_m8_power_ipc(true, true, "0.1.15", "0.1.15"));
        assert!(service_lacks_m8_power_ipc(true, true, "", "0.1.16"));
        assert!(service_lacks_m8_power_ipc(true, true, "0.1.15", "0.1.16"));
        assert!(service_lacks_m8_power_ipc(true, true, "0.1.15", "0.2.0"));
        assert!(!service_lacks_m8_power_ipc(true, true, "0.1.16", "0.2.0"));
        assert!(!service_lacks_m8_power_ipc(true, true, "0.1.16", "0.1.16"));
    }

    #[test]
    fn service_lacks_m8_audit_ipc_gates_only_pre_0_1_16_mismatched_services() {
        assert!(!service_lacks_m8_audit_ipc(false, true, "0.1.15", "0.1.16"));
        assert!(!service_lacks_m8_audit_ipc(true, false, "0.1.15", "0.1.16"));
        assert!(!service_lacks_m8_audit_ipc(true, true, "0.1.15", "0.1.15"));
        assert!(service_lacks_m8_audit_ipc(true, true, "", "0.1.16"));
        assert!(service_lacks_m8_audit_ipc(true, true, "0.1.15", "0.1.16"));
        assert!(service_lacks_m8_audit_ipc(true, true, "0.1.15", "0.2.0"));
        assert!(!service_lacks_m8_audit_ipc(true, true, "0.1.16", "0.2.0"));
        assert!(!service_lacks_m8_audit_ipc(true, true, "0.1.16", "0.1.16"));
    }

    #[test]
    fn build_relaunch_args_syncs_minimized_flag_with_tray_visibility() {
        let base = vec![
            OsString::from("--port"),
            OsString::from("14685"),
            OsString::from("--minimized"),
        ];
        assert_eq!(
            build_relaunch_args(&base, false),
            vec![OsString::from("--port"), OsString::from("14685")]
        );
        assert_eq!(
            build_relaunch_args(&base, true),
            vec![
                OsString::from("--port"),
                OsString::from("14685"),
                OsString::from("--minimized"),
            ]
        );
        assert_eq!(
            build_relaunch_args(&[], true),
            vec![OsString::from("--minimized")]
        );
    }

    #[test]
    fn service_lacks_m9_ipc_gates_only_pre_0_1_17_mismatched_services() {
        assert!(!service_lacks_m9_ipc(false, true, "0.1.16", "0.1.17"));
        assert!(!service_lacks_m9_ipc(true, false, "0.1.16", "0.1.17"));
        assert!(!service_lacks_m9_ipc(true, true, "0.1.16", "0.1.16"));
        assert!(service_lacks_m9_ipc(true, true, "", "0.1.17"));
        assert!(service_lacks_m9_ipc(true, true, "0.1.16", "0.1.17"));
        assert!(service_lacks_m9_ipc(true, true, "0.1.16", "0.2.0"));
        assert!(!service_lacks_m9_ipc(true, true, "0.1.17", "0.2.0"));
        assert!(!service_lacks_m9_ipc(true, true, "0.1.17", "0.1.17"));
    }

    #[test]
    fn service_lacks_attended_support_ipc_gates_only_pre_0_1_27_mismatched_services() {
        assert!(!service_lacks_attended_support_ipc(false, true, "0.1.26", "0.1.27"));
        assert!(!service_lacks_attended_support_ipc(true, false, "0.1.26", "0.1.27"));
        assert!(!service_lacks_attended_support_ipc(true, true, "0.1.26", "0.1.26"));
        assert!(service_lacks_attended_support_ipc(true, true, "", "0.1.27"));
        assert!(service_lacks_attended_support_ipc(true, true, "0.1.26", "0.1.27"));
        assert!(service_lacks_attended_support_ipc(true, true, "0.1.26", "0.2.0"));
        assert!(!service_lacks_attended_support_ipc(true, true, "0.1.27", "0.2.0"));
        assert!(!service_lacks_attended_support_ipc(true, true, "0.1.27", "0.1.27"));
    }

    #[test]
    fn service_lacks_m15_ipc_gates_only_pre_0_1_28_mismatched_services() {
        assert!(!service_lacks_m15_ipc(false, true, "0.1.27", "0.1.28"));
        assert!(!service_lacks_m15_ipc(true, false, "0.1.27", "0.1.28"));
        assert!(!service_lacks_m15_ipc(true, true, "0.1.27", "0.1.27"));
        assert!(service_lacks_m15_ipc(true, true, "", "0.1.28"));
        assert!(service_lacks_m15_ipc(true, true, "0.1.27", "0.1.28"));
        assert!(service_lacks_m15_ipc(true, true, "0.1.27", "0.2.0"));
        assert!(!service_lacks_m15_ipc(true, true, "0.1.28", "0.2.0"));
        assert!(!service_lacks_m15_ipc(true, true, "0.1.28", "0.1.28"));
    }

    #[test]
    fn service_lacks_m16_ipc_gates_only_pre_0_1_29_mismatched_services() {
        assert!(!service_lacks_m16_ipc(false, true, "0.1.28", "0.1.29"));
        assert!(!service_lacks_m16_ipc(true, false, "0.1.28", "0.1.29"));
        assert!(!service_lacks_m16_ipc(true, true, "0.1.28", "0.1.28"));
        assert!(service_lacks_m16_ipc(true, true, "", "0.1.29"));
        assert!(service_lacks_m16_ipc(true, true, "0.1.28", "0.1.29"));
        assert!(service_lacks_m16_ipc(true, true, "0.1.28", "0.2.0"));
        assert!(!service_lacks_m16_ipc(true, true, "0.1.29", "0.2.0"));
        assert!(!service_lacks_m16_ipc(true, true, "0.1.29", "0.1.29"));
    }

    #[test]
    fn service_lacks_m21_ipc_gates_only_pre_0_2_0_mismatched_services() {
        assert!(!service_lacks_m21_ipc(false, true, "0.1.37", "0.2.0"));
        assert!(!service_lacks_m21_ipc(true, false, "0.1.37", "0.2.0"));
        assert!(!service_lacks_m21_ipc(true, true, "0.1.37", "0.1.37"));
        assert!(service_lacks_m21_ipc(true, true, "", "0.2.0"));
        assert!(service_lacks_m21_ipc(true, true, "0.1.37", "0.2.0"));
        assert!(service_lacks_m21_ipc(true, true, "0.1.38", "0.2.0"));
        assert!(service_lacks_m21_ipc(true, true, "0.1.37", "0.2.1"));
        assert!(!service_lacks_m21_ipc(true, true, "0.2.0", "0.2.1"));
        assert!(!service_lacks_m21_ipc(true, true, "0.2.0", "0.2.0"));
    }

    #[test]
    fn service_lacks_m25_ipc_gates_only_pre_0_2_1_mismatched_services() {
        assert!(!service_lacks_m25_ipc(false, true, "0.2.0", "0.2.1"));
        assert!(!service_lacks_m25_ipc(true, false, "0.2.0", "0.2.1"));
        assert!(!service_lacks_m25_ipc(true, true, "0.2.0", "0.2.0"));
        assert!(service_lacks_m25_ipc(true, true, "", "0.2.1"));
        assert!(service_lacks_m25_ipc(true, true, "0.2.0", "0.2.1"));
        assert!(service_lacks_m25_ipc(true, true, "0.2.0", "0.3.0"));
        assert!(!service_lacks_m25_ipc(true, true, "0.2.1", "0.3.0"));
        assert!(!service_lacks_m25_ipc(true, true, "0.2.1", "0.2.1"));
    }

    #[test]
    fn host_update_ui_localized_helpers_cover_plurals_and_pseudo_locale() {
        let en = ResolvedLanguage::ENGLISH;
        let pseudo = ResolvedLanguage::pseudo();

        assert_eq!(active_clients_warning_text(0, en), None);
        assert_eq!(
            active_clients_warning_text(1, en).as_deref(),
            Some("1 remote client is currently connected. Installing an update will disconnect the active session.")
        );
        assert_eq!(
            active_clients_warning_text(3, en).as_deref(),
            Some("3 remote clients are currently connected. Installing an update will disconnect active sessions.")
        );
        let ps_warn = active_clients_warning_text(2, pseudo).expect("pseudo warning");
        assert!(ps_warn.contains('2') && ps_warn.starts_with('[') && !ps_warn.contains('{'));

        let older = ServiceVersionMismatch::ServiceOlder {
            service_version: "0.1.36".into(),
            card_version: "0.1.37".into(),
        };
        let ps_mm = older.banner_label_localized(pseudo);
        assert!(ps_mm.contains("0.1.36") && ps_mm.contains("0.1.37") && ps_mm.starts_with('['));

        let de = ResolvedLanguage::new(i18n::Locale::De);
        assert_eq!(format_bytes_localized(1536, de), "1,5 KB");
        assert_eq!(
            format_release_date_localized(Some("2026-12-28T12:00:00Z"), en).as_deref(),
            Some("Dec 28, 2026")
        );
        assert!(format_release_date_localized(Some("2026-12-28T12:00:00Z"), de).is_some());
    }
}
