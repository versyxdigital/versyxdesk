//! Shared Command Registry for VersyxDesk v1.0 Chrome & Command Palette parity.
//!
//! Every toolbar control, menu entry, and `Ctrl+K` Command Palette result evaluates availability
//! and disabled reasons through `evaluate_command(...)` against the same immutable session
//! snapshot, and dispatches through `dispatch_command(...)` which re-checks the active session ID
//! and capability flags at execution time (Spec v1.0 §§03, 05, 08, 10).

use crate::state::{AnnotationToolMode, HelpDrawerTab, VaultModalTab, VersyxDeskWorkbench};
use crate::theme::{ScaleMode, SidebarTab};
use std::borrow::Cow;
use versyxdesk_core::desktop::native_proto::TokenRole;
use versyxdesk_core::i18n::{self, MsgKey, ResolvedLanguage};
use versyxdesk_core::types::{ControlMode, HostProtocol, SessionInfo, VaultLockMode};

/// Official online Help Guides URL opened from the Title Bar `?` menu, `< 900 px` More overflow,
/// `Ctrl+K` Command Palette, and Help Drawer.
pub const HELP_GUIDES_URL: &str = "https://versyx.digital/versyxdesk/#guides";
/// Scheme-stripped display form of `HELP_GUIDES_URL` shared across tooltips and Command Palette copy.
pub const HELP_GUIDES_DISPLAY_URL: &str = "versyx.digital/versyxdesk/#guides";

/// Stable action identifiers shared across Title Bar, Session Row, Popovers, Focus Preservation,
/// Command Palette, and future toolbar customisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromeCommandId {
    // Input menu (exact spec order: Win, Run, CAD, Clip)
    SendWin,
    SendRun,
    SendCad,
    OpenClipboard,
    // Scaling & Display
    SetScaleFit,
    SetScaleFill,
    SetScaleNative,
    MatchViewportResolution,
    ToggleRelativeMouse,
    ToggleSideBySide,
    // More -> Capture
    SavePng,
    ToggleKeyboardGrab,
    ToggleVideoRecording,
    // More -> Overlays
    OpenGridSettings,
    OpenZonesSettings,
    ToggleLaserAnnotation,
    ClearAnnotations,
    // Session Row right-side panels
    ToggleAudioMute,
    OpenAudioOptions,
    ToggleSupportChat,
    ToggleRemoteShell,
    ToggleFileBrowser,
    ToggleAgentSidebar,
    ToggleFullscreen,
    // Control modes & Live actions
    SetControlMode(ControlMode),
    TakeOverSession,
    TogglePrivacyCurtain,
    ReconnectSession,
    // Global / Utility
    OpenCommandPalette,
    OpenHelpAbout,
    OpenHelpShortcuts,
    OpenHelpMcp,
    OpenHelpGuides,
    OpenSecurityVault,
    OpenMobileCompanion,
    OpenLanguagePicker,
    LockVaultNow,
    CheckUpdates,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandBadgeTone {
    Positive,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandAvailability {
    /// Whether this command is relevant in the current context (e.g. session attached).
    pub visible: bool,
    /// Whether invoking the command is currently permitted.
    pub enabled: bool,
    /// Visual active/selected state (e.g. Grid on, Grab armed, Sidebar open, Fit selected).
    pub active: bool,
    /// Human-readable reason surfaced on hover/focus/menu when `!enabled`.
    pub disabled_reason: Option<String>,
    /// Optional concise status/count badge (e.g. "REC", "3", "On").
    pub badge: Option<String>,
    /// Visual tone for `badge` (locale-independent so localized badges keep proper semantics).
    pub badge_tone: CommandBadgeTone,
}

impl CommandAvailability {
    fn enabled(active: bool) -> Self {
        Self {
            visible: true,
            enabled: true,
            active,
            disabled_reason: None,
            badge: None,
            badge_tone: CommandBadgeTone::Positive,
        }
    }

    fn disabled(reason: impl Into<String>) -> Self {
        Self {
            visible: true,
            enabled: false,
            active: false,
            disabled_reason: Some(reason.into()),
            badge: None,
            badge_tone: CommandBadgeTone::Positive,
        }
    }

    fn hidden() -> Self {
        Self {
            visible: false,
            enabled: false,
            active: false,
            disabled_reason: None,
            badge: None,
            badge_tone: CommandBadgeTone::Positive,
        }
    }

    fn with_badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = Some(badge.into());
        self
    }

    fn with_stop_badge(mut self, badge: impl Into<String>) -> Self {
        self.badge = Some(badge.into());
        self.badge_tone = CommandBadgeTone::Stop;
        self
    }
}

/// Immutable context snapshot needed to evaluate every chrome command's availability cleanly.
pub struct CommandEvalContext<'a> {
    pub lang: ResolvedLanguage,
    pub active_info: Option<&'a SessionInfo>,
    pub scale_mode: ScaleMode,
    pub show_grid: bool,
    pub show_overlays: bool,
    pub keyboard_grab_enabled: bool,
    pub relative_mouse_locked: bool,
    pub side_by_side_active: bool,
    pub annotation_active: bool,
    pub support_chat_open: bool,
    pub support_chat_unread: usize,
    pub shell_drawer_open: bool,
    pub shell_live_tabs: usize,
    pub file_browser_open: bool,
    pub show_sidebar: bool,
    pub is_fullscreen: bool,
    pub audio_muted: bool,
    pub recording_busy: bool,
    pub has_live_agent_or_lease: bool,
    pub vault_lock_mode: VaultLockMode,
    pub vault_locked: bool,
}

impl<'a> CommandEvalContext<'a> {
    pub fn from_workbench(
        wb: &'a VersyxDeskWorkbench,
        active_info: Option<&'a SessionInfo>,
        is_fullscreen: bool,
    ) -> Self {
        let sid = active_info.map(|i| i.id.as_str());
        let support_chat_unread = sid
            .and_then(|id| wb.support_chat_unread.get(id).copied())
            .unwrap_or(0);
        let shell_live_tabs = sid
            .and_then(|id| wb.remote_shells.get(id))
            .map(|st| st.live_tab_count())
            .unwrap_or(0);
        let recording_busy = sid.is_some_and(|id| wb.recording_busy.contains(id));
        let has_live_agent_or_lease = sid.is_some_and(|id| {
            wb.active_runs
                .iter()
                .any(|r| r.session_id == id && r.status.is_live())
                || wb.all_session_leases.contains_key(id)
        });
        let side_by_side_active = active_info.is_some_and(|i| wb.is_side_by_side_active(i));

        Self {
            lang: wb.resolved_language,
            active_info,
            scale_mode: wb.scale_mode,
            show_grid: wb.show_grid,
            show_overlays: wb.show_overlays,
            keyboard_grab_enabled: wb.keyboard_grab_enabled,
            relative_mouse_locked: wb.relative_mouse_locked,
            side_by_side_active,
            annotation_active: wb.annotation_mode.is_some(),
            support_chat_open: wb.support_chat_open,
            support_chat_unread,
            shell_drawer_open: wb.shell_drawer_open,
            shell_live_tabs,
            file_browser_open: wb.file_browser_open,
            show_sidebar: wb.show_sidebar,
            is_fullscreen,
            audio_muted: wb.is_active_audio_effectively_muted(),
            recording_busy,
            has_live_agent_or_lease,
            vault_lock_mode: wb.vault_status.mode,
            vault_locked: wb.vault_status.locked,
        }
    }
}

fn check_human_input_gate(info: &SessionInfo, lang: ResolvedLanguage) -> Result<(), String> {
    if !info.connected {
        return Err(i18n::t(lang, MsgKey::ChromeCmdReasonDisconnected).into_owned());
    }
    if !info.input_allowed {
        return Err(i18n::t(lang, MsgKey::ChromeCmdReasonViewOnlyInput).into_owned());
    }
    if info.control_mode == ControlMode::Watch {
        return Err(i18n::t(lang, MsgKey::ChromeCmdReasonWatchMode).into_owned());
    }
    if info.control_mode == ControlMode::Autonomous {
        return Err(i18n::t(lang, MsgKey::ChromeCmdReasonAutonomousMode).into_owned());
    }
    Ok(())
}

/// Pure deterministic command availability evaluation (shared by toolbar, menus, and Command Palette).
pub fn evaluate_command(cmd: ChromeCommandId, ctx: &CommandEvalContext<'_>) -> CommandAvailability {
    let lang = ctx.lang;
    match cmd {
        ChromeCommandId::SendWin | ChromeCommandId::SendRun => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            match check_human_input_gate(info, lang) {
                Ok(()) => CommandAvailability::enabled(false),
                Err(reason) => CommandAvailability::disabled(reason),
            }
        }
        ChromeCommandId::SendCad => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if let Err(reason) = check_human_input_gate(info, lang) {
                return CommandAvailability::disabled(reason);
            }
            if info.protocol == HostProtocol::Native {
                return CommandAvailability::disabled(i18n::t(lang, MsgKey::ChromeCmdReasonCadRdpOnly));
            }
            CommandAvailability::enabled(false)
        }
        ChromeCommandId::OpenClipboard => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if !info.connected {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonDisconnected,
                ));
            }
            if !info.clipboard_allowed {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonClipboardDisabled,
                ));
            }
            CommandAvailability::enabled(false)
        }
        ChromeCommandId::SetScaleFit => {
            if ctx.active_info.is_none() {
                return CommandAvailability::hidden();
            }
            CommandAvailability::enabled(ctx.scale_mode == ScaleMode::Fit)
        }
        ChromeCommandId::SetScaleFill => {
            if ctx.active_info.is_none() {
                return CommandAvailability::hidden();
            }
            CommandAvailability::enabled(ctx.scale_mode == ScaleMode::Fill)
        }
        ChromeCommandId::SetScaleNative => {
            if ctx.active_info.is_none() {
                return CommandAvailability::hidden();
            }
            CommandAvailability::enabled(ctx.scale_mode == ScaleMode::Native)
        }
        ChromeCommandId::MatchViewportResolution => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if !info.connected {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonDisconnected,
                ));
            }
            if info.protocol == HostProtocol::Native {
                if !info.display_resize_supported {
                    return CommandAvailability::disabled(i18n::t(
                        lang,
                        MsgKey::ChromeCmdReasonHostV017,
                    ));
                }
                if !info.display_resize_allowed {
                    return CommandAvailability::disabled(i18n::t(
                        lang,
                        MsgKey::ChromeCmdReasonDisplayResizeDisabled,
                    ));
                }
            }
            CommandAvailability::enabled(false)
        }
        ChromeCommandId::ToggleRelativeMouse => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if info.protocol != HostProtocol::Native {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonRelMouseNativeOnly,
                ));
            }
            if !info.connected {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonDisconnected,
                ));
            }
            if !info.relative_mouse_supported {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonHostV026,
                ));
            }
            if !ctx.relative_mouse_locked
                && let Err(reason) = check_human_input_gate(info, lang)
            {
                return CommandAvailability::disabled(reason);
            }
            let mut av = CommandAvailability::enabled(ctx.relative_mouse_locked);
            if ctx.relative_mouse_locked {
                av = av.with_badge(i18n::t(lang, MsgKey::CommonLocked));
            }
            av
        }
        ChromeCommandId::ToggleSideBySide => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if !info.connected {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonDisconnected,
                ));
            }
            if !info.multi_monitor_supported || info.remote_monitors.len() < 2 {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonMultiMonitorMin,
                ));
            }
            CommandAvailability::enabled(ctx.side_by_side_active)
        }
        ChromeCommandId::SavePng => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if !info.connected && info.protocol != HostProtocol::Sandbox {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonWaitConnectionPng,
                ));
            }
            CommandAvailability::enabled(false)
        }
        ChromeCommandId::ToggleKeyboardGrab => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if !ctx.keyboard_grab_enabled
                && let Err(reason) = check_human_input_gate(info, lang)
            {
                return CommandAvailability::disabled(reason);
            }
            let mut av = CommandAvailability::enabled(ctx.keyboard_grab_enabled);
            if ctx.keyboard_grab_enabled {
                av = av.with_badge(i18n::t(lang, MsgKey::CommonOn));
            }
            av
        }
        ChromeCommandId::ToggleVideoRecording => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            let is_rec = info.video_recording.as_ref().is_some_and(|r| r.recording);
            if ctx.recording_busy {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    if is_rec {
                        MsgKey::ChromeCmdReasonRecFinishing
                    } else {
                        MsgKey::ChromeCmdReasonRecStarting
                    },
                ));
            }
            if is_rec {
                return CommandAvailability::enabled(true)
                    .with_stop_badge(i18n::t(lang, MsgKey::ChromeRecShort));
            }
            if info.protocol != HostProtocol::Native {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonRecNativeOnly,
                ));
            }
            if !info.connected {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonDisconnected,
                ));
            }
            if !info.video_codec_supported {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonHostV017,
                ));
            }
            CommandAvailability::enabled(false)
        }
        ChromeCommandId::OpenGridSettings => {
            if ctx.active_info.is_none() {
                return CommandAvailability::hidden();
            }
            let mut av = CommandAvailability::enabled(ctx.show_grid);
            if ctx.show_grid {
                av = av.with_badge(i18n::t(lang, MsgKey::CommonOn));
            }
            av
        }
        ChromeCommandId::OpenZonesSettings => {
            if ctx.active_info.is_none() {
                return CommandAvailability::hidden();
            }
            let mut av = CommandAvailability::enabled(ctx.show_overlays);
            if ctx.show_overlays {
                av = av.with_badge(i18n::t(lang, MsgKey::CommonOn));
            }
            av
        }
        ChromeCommandId::ToggleLaserAnnotation => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if info.protocol != HostProtocol::Native {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonLaserNativeOnly,
                ));
            }
            if !info.connected {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonDisconnected,
                ));
            }
            if !info.annotations_supported {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonHostV027,
                ));
            }
            if !info.annotations_allowed && !ctx.annotation_active {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonAnnotationsDisabled,
                ));
            }
            let mut av = CommandAvailability::enabled(ctx.annotation_active);
            if ctx.annotation_active {
                av = av.with_badge(i18n::t(lang, MsgKey::CommonOn));
            }
            av
        }
        ChromeCommandId::ClearAnnotations => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if info.protocol != HostProtocol::Native
                || !info.connected
                || !info.annotations_supported
                || !info.annotations_allowed
            {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonAnnotationsUnavailable,
                ));
            }
            CommandAvailability::enabled(false)
        }
        ChromeCommandId::ToggleAudioMute | ChromeCommandId::OpenAudioOptions => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if !matches!(info.protocol, HostProtocol::Native | HostProtocol::Rdp) {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonAudioNativeRdp,
                ));
            }
            if !info.connected {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonDisconnected,
                ));
            }
            if !info.audio_supported {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    if info.protocol == HostProtocol::Rdp {
                        MsgKey::ChromeCmdReasonAudioRdpNoRedir
                    } else {
                        MsgKey::ChromeCmdReasonHostV007
                    },
                ));
            }
            if !info.audio_allowed {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    if info.protocol == HostProtocol::Rdp {
                        MsgKey::ChromeCmdReasonAudioRdpEnable
                    } else {
                        MsgKey::ChromeCmdReasonAudioHostDisabled
                    },
                ));
            }
            CommandAvailability::enabled(!ctx.audio_muted && info.audio_active)
        }
        ChromeCommandId::ToggleSupportChat => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if info.protocol != HostProtocol::Native {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonChatNativeOnly,
                ));
            }
            if !info.connected {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonDisconnected,
                ));
            }
            if !info.support_chat_supported {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonHostV027,
                ));
            }
            if !info.support_chat_allowed && !ctx.support_chat_open {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonChatHostDisabled,
                ));
            }
            let mut av = CommandAvailability::enabled(ctx.support_chat_open);
            if ctx.support_chat_unread > 0 {
                av = av.with_badge(ctx.support_chat_unread.min(99).to_string());
            }
            av
        }
        ChromeCommandId::ToggleRemoteShell => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if info.protocol != HostProtocol::Native {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonShellNativeOnly,
                ));
            }
            if !info.connected {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonDisconnected,
                ));
            }
            if !info.remote_shell_supported {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonHostV028,
                ));
            }
            let is_owner = !matches!(info.token_role, Some(role) if role != TokenRole::Owner);
            if !is_owner {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonShellOwnerOnly,
                ));
            }
            if !info.remote_shell_allowed && !ctx.shell_drawer_open {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonShellOptIn,
                ));
            }
            let mut av = CommandAvailability::enabled(ctx.shell_drawer_open);
            if ctx.shell_live_tabs > 0 {
                av = av.with_badge(ctx.shell_live_tabs.to_string());
            }
            av
        }
        ChromeCommandId::ToggleFileBrowser => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if info.protocol != HostProtocol::Native {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonFilesNativeOnly,
                ));
            }
            if !info.connected {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonDisconnected,
                ));
            }
            if !info.file_browser_supported {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonHostV028,
                ));
            }
            let is_owner = !matches!(info.token_role, Some(role) if role != TokenRole::Owner);
            if !is_owner {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonFilesOwnerOnly,
                ));
            }
            if !info.file_browser_allowed && !ctx.file_browser_open {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonFilesOptIn,
                ));
            }
            CommandAvailability::enabled(ctx.file_browser_open)
        }
        ChromeCommandId::ToggleAgentSidebar => CommandAvailability::enabled(ctx.show_sidebar),
        ChromeCommandId::ToggleFullscreen => CommandAvailability::enabled(ctx.is_fullscreen),
        ChromeCommandId::SetControlMode(mode) => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if mode != ControlMode::Watch && !info.input_allowed {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonViewOnlyWatchLock,
                ));
            }
            CommandAvailability::enabled(info.control_mode == mode)
        }
        ChromeCommandId::TakeOverSession => {
            if ctx.active_info.is_none() || !ctx.has_live_agent_or_lease {
                return CommandAvailability::hidden();
            }
            CommandAvailability::enabled(true)
        }
        ChromeCommandId::TogglePrivacyCurtain => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if info.protocol != HostProtocol::Native {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonCurtainNativeOnly,
                ));
            }
            if !info.connected {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonDisconnected,
                ));
            }
            if !info.privacy_curtain_supported {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonHostV017,
                ));
            }
            if !info.privacy_curtain_allowed && !info.privacy_curtain_active {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonCurtainHostDisabled,
                ));
            }
            let mut av = CommandAvailability::enabled(info.privacy_curtain_active);
            if info.privacy_curtain_active {
                av = av.with_badge(i18n::t(lang, MsgKey::CommonOn));
            }
            av
        }
        ChromeCommandId::ReconnectSession => {
            let Some(info) = ctx.active_info else {
                return CommandAvailability::hidden();
            };
            if info.protocol == HostProtocol::Sandbox {
                return CommandAvailability::disabled(i18n::t(
                    lang,
                    MsgKey::ChromeCmdReasonSandboxNoReconnect,
                ));
            }
            CommandAvailability::enabled(false)
        }
        ChromeCommandId::OpenCommandPalette
        | ChromeCommandId::OpenHelpAbout
        | ChromeCommandId::OpenHelpShortcuts
        | ChromeCommandId::OpenHelpMcp
        | ChromeCommandId::OpenHelpGuides
        | ChromeCommandId::OpenSecurityVault
        | ChromeCommandId::OpenMobileCompanion
        | ChromeCommandId::OpenLanguagePicker
        | ChromeCommandId::CheckUpdates => CommandAvailability::enabled(false),
        ChromeCommandId::LockVaultNow => {
            if ctx.vault_lock_mode == VaultLockMode::DpapiOnly || ctx.vault_locked {
                CommandAvailability::hidden()
            } else {
                CommandAvailability::enabled(false)
            }
        }
    }
}

/// Dispatches a `ChromeCommandId` against `wb`, re-verifying `expected_session_id` and live
/// capability eligibility at execution time so stale clicks can never act on a different session.
pub fn dispatch_command(
    wb: &mut VersyxDeskWorkbench,
    cmd: ChromeCommandId,
    expected_session_id: Option<&str>,
    window: &mut gpui::Window,
    cx: &mut gpui::Context<VersyxDeskWorkbench>,
) {
    // Guard against cross-session action leakage if the selected host changed before click release.
    if let Some(expected_sid) = expected_session_id
        && wb.active_session_id.as_deref() != Some(expected_sid)
    {
        return;
    }

    let active_info = wb.active_session.as_ref().map(|s| s.get_info());
    let eval_ctx = CommandEvalContext::from_workbench(wb, active_info.as_ref(), window.is_fullscreen());
    let av = evaluate_command(cmd, &eval_ctx);
    if !av.enabled {
        // Allow Remote Shell / File Browser disabled-opt-in guidance drawer/modal if explicitly clicked
        // only when it's an opt-in disabled Native Owner host; otherwise show the clear reason toast!
        if let Some(reason) = av.disabled_reason {
            wb.show_toast(reason, "warning", cx);
        }
        return;
    }

    match cmd {
        ChromeCommandId::SendWin => {
            wb.close_topbar_popovers();
            wb.send_human_hotkey(&["win"], cx);
            wb.restore_viewport_focus_if_unblocked(window, cx);
        }
        ChromeCommandId::SendRun => {
            wb.close_topbar_popovers();
            wb.send_human_hotkey(&["win", "r"], cx);
            wb.restore_viewport_focus_if_unblocked(window, cx);
        }
        ChromeCommandId::SendCad => {
            wb.close_topbar_popovers();
            wb.send_human_hotkey(&["ctrl", "alt", "delete"], cx);
            wb.restore_viewport_focus_if_unblocked(window, cx);
        }
        ChromeCommandId::OpenClipboard => {
            wb.open_chrome_popover(
                crate::state::ActiveChromePopover::Clipboard,
                None,
                None,
                window,
                cx,
            );
            if let Some(ref s) = wb.active_session {
                let clip = s.clipboard_text();
                wb.clipboard_input.update(cx, |st, cx| {
                    st.set_value(clip, window, cx);
                    st.focus(window, cx);
                });
            }
        }
        ChromeCommandId::SetScaleFit => {
            wb.scale_mode = ScaleMode::Fit;
            wb.close_topbar_popovers();
            wb.restore_viewport_focus_if_unblocked(window, cx);
            cx.notify();
        }
        ChromeCommandId::SetScaleFill => {
            wb.scale_mode = ScaleMode::Fill;
            wb.close_topbar_popovers();
            wb.restore_viewport_focus_if_unblocked(window, cx);
            cx.notify();
        }
        ChromeCommandId::SetScaleNative => {
            wb.scale_mode = ScaleMode::Native;
            wb.close_topbar_popovers();
            wb.restore_viewport_focus_if_unblocked(window, cx);
            cx.notify();
        }
        ChromeCommandId::MatchViewportResolution => {
            wb.close_topbar_popovers();
            if active_info.is_some_and(|i| i.protocol == HostProtocol::Native) {
                wb.match_viewport_display_resolution(window, cx);
            } else {
                wb.match_viewport_size(window, cx);
            }
        }
        ChromeCommandId::ToggleRelativeMouse => {
            wb.close_topbar_popovers();
            wb.toggle_relative_mouse_lock(window, cx);
        }
        ChromeCommandId::ToggleSideBySide => {
            wb.toggle_side_by_side_monitors(window, cx);
        }
        ChromeCommandId::SavePng => {
            wb.close_topbar_popovers();
            wb.save_png_snapshot(cx);
            wb.restore_viewport_focus_if_unblocked(window, cx);
        }
        ChromeCommandId::ToggleKeyboardGrab => {
            wb.close_topbar_popovers();
            wb.toggle_keyboard_grab(window, cx);
        }
        ChromeCommandId::ToggleVideoRecording => {
            wb.close_topbar_popovers();
            wb.toggle_session_video_recording(cx);
        }
        ChromeCommandId::OpenGridSettings => {
            wb.open_chrome_popover(
                crate::state::ActiveChromePopover::Grid,
                None,
                None,
                window,
                cx,
            );
            wb.sync_grid_color_inputs(true, true, window, cx);
        }
        ChromeCommandId::OpenZonesSettings => {
            wb.open_chrome_popover(
                crate::state::ActiveChromePopover::Zones,
                None,
                None,
                window,
                cx,
            );
            wb.refresh_active_host_cache();
        }
        ChromeCommandId::ToggleLaserAnnotation => {
            wb.close_topbar_popovers();
            wb.toggle_annotation_mode(window, cx);
        }
        ChromeCommandId::ClearAnnotations => {
            wb.close_topbar_popovers();
            wb.clear_annotations(cx);
            wb.restore_viewport_focus_if_unblocked(window, cx);
        }
        ChromeCommandId::ToggleAudioMute => {
            wb.toggle_audio_mute(cx);
        }
        ChromeCommandId::OpenAudioOptions => {
            wb.open_chrome_popover(
                crate::state::ActiveChromePopover::Audio,
                None,
                None,
                window,
                cx,
            );
        }
        ChromeCommandId::ToggleSupportChat => {
            wb.toggle_support_chat(window, cx);
        }
        ChromeCommandId::ToggleRemoteShell => {
            wb.toggle_remote_shell_drawer(window, cx);
        }
        ChromeCommandId::ToggleFileBrowser => {
            if wb.file_browser_open {
                wb.close_remote_file_browser(window, cx);
            } else {
                wb.open_remote_file_browser(window, cx);
            }
        }
        ChromeCommandId::ToggleAgentSidebar => {
            wb.show_sidebar = !wb.show_sidebar;
            if !wb.show_sidebar {
                wb.hovered_overlay = None;
                wb.restore_viewport_focus_if_unblocked(window, cx);
            } else {
                wb.sidebar_tab = SidebarTab::Agent;
            }
            cx.notify();
        }
        ChromeCommandId::ToggleFullscreen => {
            wb.toggle_fullscreen_mode(window, cx);
        }
        ChromeCommandId::SetControlMode(mode) => {
            wb.close_topbar_popovers();
            if let Some(s) = wb.active_session.clone() {
                if !VersyxDeskWorkbench::is_human_input_mode(mode) {
                    wb.disarm_keyboard_grab_and_release(cx);
                }
                s.set_control_mode(mode);
                wb.refresh_all_snapshots(cx);
            }
        }
        ChromeCommandId::TakeOverSession => {
            if let Some(sid) = wb.active_session_id.clone() {
                wb.take_over_session(&sid, cx);
            }
        }
        ChromeCommandId::TogglePrivacyCurtain => {
            wb.close_topbar_popovers();
            wb.toggle_privacy_curtain(cx);
        }
        ChromeCommandId::ReconnectSession => {
            wb.close_topbar_popovers();
            wb.reconnect_active_session(window, cx);
        }
        ChromeCommandId::OpenCommandPalette => {
            wb.toggle_command_palette(window, cx);
        }
        ChromeCommandId::OpenHelpAbout => {
            wb.open_help_drawer(HelpDrawerTab::About, window, cx);
        }
        ChromeCommandId::OpenHelpShortcuts => {
            wb.open_help_drawer(HelpDrawerTab::Shortcuts, window, cx);
        }
        ChromeCommandId::OpenHelpMcp => {
            wb.open_help_drawer(HelpDrawerTab::McpSetup, window, cx);
        }
        ChromeCommandId::OpenHelpGuides => {
            wb.disarm_keyboard_grab_and_release(cx);
            wb.close_topbar_popovers();
            wb.open_system_url(HELP_GUIDES_URL, cx);
            wb.sync_keyboard_grab_arming(window);
            cx.notify();
        }
        ChromeCommandId::OpenSecurityVault => {
            wb.open_vault_modal(VaultModalTab::VaultLock, window, cx);
        }
        ChromeCommandId::OpenMobileCompanion => {
            wb.open_vault_modal(VaultModalTab::MobileCompanion, window, cx);
        }
        ChromeCommandId::OpenLanguagePicker => {
            let (anchor_x, opener) = if wb.active_chrome_popover.is_some() {
                (wb.popover_anchor_x, wb.popover_opener_focus.clone())
            } else {
                (None, None)
            };
            wb.open_chrome_popover(
                crate::state::ActiveChromePopover::LanguagePicker,
                anchor_x,
                opener,
                window,
                cx,
            );
        }
        ChromeCommandId::LockVaultNow => {
            wb.lock_vault_now(window, cx);
        }
        ChromeCommandId::CheckUpdates => {
            wb.open_update_modal_from_menu(window, cx);
        }
    }
}

/// Helper to keep unused import clean until Phase 2/3 wires annotation enter directly.
#[allow(dead_code)]
pub fn annotation_mode_label(mode: AnnotationToolMode, lang: ResolvedLanguage) -> Cow<'static, str> {
    match mode {
        AnnotationToolMode::Laser => i18n::t(lang, MsgKey::ChromeAnnotationLaser),
        AnnotationToolMode::Draw => i18n::t(lang, MsgKey::ChromeAnnotationDraw),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use versyxdesk_core::types::{McpApprovalMode, MonitorPreset};

    fn sample_session(protocol: HostProtocol) -> SessionInfo {
        SessionInfo {
            id: "sess-1".into(),
            host_id: "host-1".into(),
            host_name: "HOMESERVER".into(),
            host_version: Some("0.1.33".into()),
            protocol,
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
            clipboard_image_supported: true,
            clipboard_image: None,
            telemetry_supported: true,
            telemetry: None,
            ui_automation_supported: true,
            ui_automation_allowed: true,
            window_control_supported: true,
            relative_mouse_supported: true,
            pen_input_supported: true,
            precision_gesture_supported: true,
            remote_update_supported: true,
            remote_update_allowed: false,
            host_install_mode: None,
            cursor_shape_supported: true,
            multi_monitor_supported: true,
            subscribed_monitors: vec![0],
            file_transfer_v2_supported: true,
            max_chunked_file_bytes: 0,
            power_actions_supported: false,
            power_actions_allowed: false,
            host_mac_address: None,
            display_resize_supported: true,
            display_resize_allowed: true,
            headless_display: None,
            display_mode_modified: false,
            privacy_curtain_supported: true,
            privacy_curtain_allowed: true,
            privacy_curtain_active: false,
            privacy_curtain_local_input_locked: false,
            approval_pending: None,
            video_codec_supported: true,
            video_codec: None,
            video_decoder_diag: None,
            token_label: None,
            token_role: Some(TokenRole::Owner),
            token_expires_at: None,
            input_allowed: true,
            clipboard_allowed: true,
            files_allowed: true,
            ssh_jump_via: None,
            video_recording: None,
            annotations_supported: true,
            annotations_allowed: true,
            annotations_active: false,
            annotations_captured_in_video: false,
            support_chat_supported: true,
            support_chat_allowed: true,
            support_chat_count: 0,
            support_chat_last_id: 0,
            remote_shell_supported: true,
            remote_shell_allowed: true,
            file_browser_supported: true,
            file_browser_allowed: true,
            active_transport: None,
            rdp_drive_enabled: false,
            rdp_drive_read_only: false,
            rdp_shared_dir: None,
            remote_update: None,
            reconnect: None,
        }
    }

    fn eval_ctx<'a>(info: Option<&'a SessionInfo>) -> CommandEvalContext<'a> {
        CommandEvalContext {
            lang: ResolvedLanguage::ENGLISH,
            active_info: info,
            scale_mode: ScaleMode::Fit,
            show_grid: false,
            show_overlays: false,
            keyboard_grab_enabled: false,
            relative_mouse_locked: false,
            side_by_side_active: false,
            annotation_active: false,
            support_chat_open: false,
            support_chat_unread: 0,
            shell_drawer_open: false,
            shell_live_tabs: 0,
            file_browser_open: false,
            show_sidebar: true,
            is_fullscreen: false,
            audio_muted: false,
            recording_busy: false,
            has_live_agent_or_lease: false,
            vault_lock_mode: VaultLockMode::DpapiOnly,
            vault_locked: false,
        }
    }

    #[test]
    fn watch_mode_and_view_only_token_disable_remote_input_with_reasons() {
        let mut info = sample_session(HostProtocol::Native);
        info.control_mode = ControlMode::Watch;
        let ctx = eval_ctx(Some(&info));

        let win = evaluate_command(ChromeCommandId::SendWin, &ctx);
        assert!(!win.enabled);
        assert!(win.disabled_reason.as_deref().unwrap().contains("Watch"));

        let grab = evaluate_command(ChromeCommandId::ToggleKeyboardGrab, &ctx);
        assert!(!grab.enabled);

        // View-only token prevents switching to Human/Co-Pilot/Auto
        info.input_allowed = false;
        let ctx2 = eval_ctx(Some(&info));
        assert!(!evaluate_command(ChromeCommandId::SetControlMode(ControlMode::Human), &ctx2).enabled);
        assert!(evaluate_command(ChromeCommandId::SetControlMode(ControlMode::Watch), &ctx2).enabled);
    }

    #[test]
    fn cad_requires_rdp_and_shell_files_enforce_owner_and_opt_in() {
        let mut native = sample_session(HostProtocol::Native);
        let ctx = eval_ctx(Some(&native));
        let cad = evaluate_command(ChromeCommandId::SendCad, &ctx);
        assert!(!cad.enabled);
        assert!(cad.disabled_reason.as_deref().unwrap().contains("RDP"));
        assert!(evaluate_command(ChromeCommandId::ToggleRemoteShell, &ctx).enabled);
        assert!(evaluate_command(ChromeCommandId::ToggleFileBrowser, &ctx).enabled);

        // Opt-in disabled on host surfaces explicit reason
        native.remote_shell_allowed = false;
        native.file_browser_allowed = false;
        let ctx_off = eval_ctx(Some(&native));
        let shell = evaluate_command(ChromeCommandId::ToggleRemoteShell, &ctx_off);
        assert!(!shell.enabled);
        assert!(shell.disabled_reason.as_deref().unwrap().contains("Host Card"));

        // Non-Owner token blocks shell & file browser
        native.remote_shell_allowed = true;
        native.token_role = Some(TokenRole::SupportGuest);
        let ctx_guest = eval_ctx(Some(&native));
        assert!(!evaluate_command(ChromeCommandId::ToggleRemoteShell, &ctx_guest).enabled);

        // Direct RDP enables CAD and disables Native-only recording/shell
        let rdp = sample_session(HostProtocol::Rdp);
        let ctx_rdp = eval_ctx(Some(&rdp));
        assert!(evaluate_command(ChromeCommandId::SendCad, &ctx_rdp).enabled);
        assert!(!evaluate_command(ChromeCommandId::ToggleVideoRecording, &ctx_rdp).enabled);
        assert!(!evaluate_command(ChromeCommandId::ToggleRemoteShell, &ctx_rdp).enabled);
    }

    #[test]
    fn offline_session_disables_remote_actions_and_home_hides_session_commands() {
        let mut offline = sample_session(HostProtocol::Native);
        offline.connected = false;
        let ctx_off = eval_ctx(Some(&offline));
        assert!(!evaluate_command(ChromeCommandId::SendWin, &ctx_off).enabled);
        assert!(!evaluate_command(ChromeCommandId::ToggleVideoRecording, &ctx_off).enabled);
        assert!(!evaluate_command(ChromeCommandId::ToggleSupportChat, &ctx_off).enabled);
        assert!(evaluate_command(ChromeCommandId::ReconnectSession, &ctx_off).enabled);

        // On Home (active_info == None): ordinary remote commands are hidden; Agent & Fullscreen stay enabled
        let ctx_home = eval_ctx(None);
        assert!(!evaluate_command(ChromeCommandId::SendWin, &ctx_home).visible);
        assert!(!evaluate_command(ChromeCommandId::ToggleRemoteShell, &ctx_home).visible);
        assert!(evaluate_command(ChromeCommandId::ToggleAgentSidebar, &ctx_home).enabled);
        assert!(evaluate_command(ChromeCommandId::ToggleFullscreen, &ctx_home).enabled);
    }

    #[test]
    fn help_guides_command_is_always_available_and_url_passes_sanitizer() {
        assert_eq!(
            HELP_GUIDES_URL.strip_prefix("https://"),
            Some(HELP_GUIDES_DISPLAY_URL)
        );
        assert_eq!(
            versyxdesk_core::updater::sanitize_external_url(HELP_GUIDES_URL).as_deref(),
            Some("https://versyx.digital/versyxdesk/#guides")
        );

        let ctx_home = eval_ctx(None);
        let home_av = evaluate_command(ChromeCommandId::OpenHelpGuides, &ctx_home);
        assert!(home_av.visible && home_av.enabled && !home_av.active);
        assert!(home_av.disabled_reason.is_none());

        let mut watch_offline = sample_session(HostProtocol::Native);
        watch_offline.control_mode = ControlMode::Watch;
        watch_offline.input_allowed = false;
        watch_offline.connected = false;
        let ctx_watch = eval_ctx(Some(&watch_offline));
        let watch_av = evaluate_command(ChromeCommandId::OpenHelpGuides, &ctx_watch);
        assert!(watch_av.visible && watch_av.enabled && watch_av.disabled_reason.is_none());

        let rdp = sample_session(HostProtocol::Rdp);
        let ctx_rdp = eval_ctx(Some(&rdp));
        assert!(evaluate_command(ChromeCommandId::OpenHelpGuides, &ctx_rdp).enabled);
    }

    #[test]
    fn language_picker_command_is_always_available_on_home_and_sessions() {
        let ctx_home = eval_ctx(None);
        let home_av = evaluate_command(ChromeCommandId::OpenLanguagePicker, &ctx_home);
        assert!(home_av.visible && home_av.enabled && home_av.disabled_reason.is_none());

        let mut watch_offline = sample_session(HostProtocol::Native);
        watch_offline.control_mode = ControlMode::Watch;
        watch_offline.input_allowed = false;
        watch_offline.connected = false;
        let ctx_watch = eval_ctx(Some(&watch_offline));
        let watch_av = evaluate_command(ChromeCommandId::OpenLanguagePicker, &ctx_watch);
        assert!(watch_av.visible && watch_av.enabled && watch_av.disabled_reason.is_none());

        let rdp = sample_session(HostProtocol::Rdp);
        let ctx_rdp = eval_ctx(Some(&rdp));
        assert!(evaluate_command(ChromeCommandId::OpenLanguagePicker, &ctx_rdp).enabled);
        assert!(evaluate_command(ChromeCommandId::OpenMobileCompanion, &ctx_home).enabled);
        assert!(evaluate_command(ChromeCommandId::OpenMobileCompanion, &ctx_rdp).enabled);
    }

    #[test]
    fn pseudo_locale_command_eval_localizes_reasons_and_preserves_stop_badge_tone() {
        let mut native = sample_session(HostProtocol::Native);
        native.control_mode = ControlMode::Watch;
        {
            let ctx_en = eval_ctx(Some(&native));
            let mut ctx_pseudo = eval_ctx(Some(&native));
            ctx_pseudo.lang = ResolvedLanguage::pseudo();

            let en_win = evaluate_command(ChromeCommandId::SendWin, &ctx_en);
            let pseudo_win = evaluate_command(ChromeCommandId::SendWin, &ctx_pseudo);
            assert!(!en_win.enabled && !pseudo_win.enabled);
            assert_ne!(en_win.disabled_reason, pseudo_win.disabled_reason);
        }

        // Active recording badge preserves `CommandBadgeTone::Stop` even when badge text is localized!
        native.control_mode = ControlMode::Human;
        native.video_recording = Some(versyxdesk_core::types::SessionRecordingStatus {
            recording: true,
            ..Default::default()
        });
        let mut ctx_pseudo = eval_ctx(Some(&native));
        ctx_pseudo.lang = ResolvedLanguage::pseudo();
        let rec_pseudo = evaluate_command(ChromeCommandId::ToggleVideoRecording, &ctx_pseudo);
        assert!(rec_pseudo.enabled && rec_pseudo.active);
        assert_eq!(rec_pseudo.badge_tone, CommandBadgeTone::Stop);
        assert_ne!(rec_pseudo.badge.as_deref(), Some("REC"));
    }
}
