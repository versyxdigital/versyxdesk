use crate::assets::{HostAssets, HostIcon};
use crate::audit::{self, SessionAuditEntry, SessionAuditOutcome};
use crate::ipc::{
    self, ConnectedClientDto, HostSnapshot, IpcRequest, IpcResponse, PendingKnockDto,
    PermissionKind, ScopedTokenDto,
};
use crate::service::{self, ServiceState};
use crate::tray::{self, TrayAction, TrayHandle};
use crate::update_ui::{
    self, HostInstallMode, HostUpdatePreferences, HostUpdateState, ServiceVersionMismatch,
};
use crate::{HostLaunchContext, MAX_SCOPED_TOKENS, SharedHostState};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Corners, Entity, Font,
    FontFallbacks, FontFeatures, FontStyle, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, PathBuilder, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TitlebarOptions, Window,
    WindowBounds, WindowControlArea, WindowOptions, canvas, div, fill, point,
    prelude::FluentBuilder as _, px, rgba, size,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName, IconNamed, Root, Theme, ThemeMode};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use versyxdesk_core::desktop::native_proto::{SupportChatSender, TokenPermissions, TokenRole};
use versyxdesk_core::i18n::{
    self, LanguagePreference, Locale, MsgKey, ResolvedLanguage, format_language_picker_label,
    format_system_default_label,
};
use versyxdesk_core::types::ActiveTransportKind;
use versyxdesk_core::updater::{
    self, DEFAULT_RELEASES_PAGE_URL, DownloadProgress, DownloadStage, InstallEligibility, SemVer,
    UpdateCheckOutcome, UpdateReleaseInfo, UpdateTarget,
};

pub(crate) const UI_FONT: &str = "Geist";
pub(crate) const MONO_FONT: &str = "Geist Mono";

fn font_fallbacks_for_locale(locale: Locale) -> FontFallbacks {
    let families: Vec<String> = locale
        .directwrite_fallback_families()
        .iter()
        .map(|&family| family.to_string())
        .collect();
    FontFallbacks::from_fonts(families)
}

fn ui_font_for_locale(locale: Locale) -> Font {
    Font {
        family: UI_FONT.into(),
        features: FontFeatures::default(),
        fallbacks: Some(font_fallbacks_for_locale(locale)),
        weight: FontWeight::default(),
        style: FontStyle::Normal,
    }
}

fn sync_gpui_locale(resolved: ResolvedLanguage) {
    gpui_component::set_locale(resolved.locale.gpui_component_tag());
}

fn host_language_options(allow_preview: bool, allow_pseudo: bool) -> Vec<LanguagePreference> {
    let locales = Locale::selectable_locales(allow_preview);
    let mut options = Vec::with_capacity(1 + locales.len() + usize::from(allow_pseudo));
    options.push(LanguagePreference::System);
    for loc in locales {
        options.push(LanguagePreference::Locale(loc));
    }
    if allow_pseudo {
        options.push(LanguagePreference::Pseudo);
    }
    options
}

fn host_language_display_label(
    pref: LanguagePreference,
    os_locale: Locale,
    active: ResolvedLanguage,
) -> String {
    match pref {
        LanguagePreference::System => format_system_default_label(os_locale, active),
        LanguagePreference::Locale(loc) => format_language_picker_label(loc, active.locale),
        LanguagePreference::Pseudo => i18n::t(active, MsgKey::LangPickerPseudoLabel).into_owned(),
    }
}

fn host_language_badge(resolved: ResolvedLanguage) -> &'static str {
    if resolved.pseudo {
        "QA"
    } else {
        resolved.locale.bcp47()
    }
}

pub(crate) const CARD_WIDTH: f32 = 408.0;
pub(crate) const CARD_HEIGHT: f32 = 712.0;
const TITLEBAR_HEIGHT: f32 = 38.0;

pub(crate) const RADIUS_XS: f32 = 3.0;
pub(crate) const RADIUS_SM: f32 = 4.0;
pub(crate) const RADIUS_MD: f32 = 6.0;

// Official Versyx Digital Monochrome + Signal Palette (aligned with versyxdesk-app/src/theme.rs)
fn bg_app() -> Hsla {
    rgba(0x0b0b0bff).into()
}
fn bg_topbar() -> Hsla {
    rgba(0x0e0e0eff).into()
}
pub(crate) fn bg_card() -> Hsla {
    rgba(0x111111ff).into()
}
pub(crate) fn bg_elevated() -> Hsla {
    rgba(0x141414ff).into()
}
pub(crate) fn bg_card_hover() -> Hsla {
    rgba(0x171717ff).into()
}
pub(crate) fn bg_field() -> Hsla {
    rgba(0x080808ff).into()
}
pub(crate) fn bg_hover() -> Hsla {
    rgba(0xffffff10).into()
}
pub(crate) fn bg_selected() -> Hsla {
    rgba(0x282828ff).into()
}
pub(crate) fn bg_white_06() -> Hsla {
    rgba(0xffffff14).into()
}
pub(crate) fn border_strong() -> Hsla {
    rgba(0x454545ff).into()
}
pub(crate) fn border_hairline() -> Hsla {
    rgba(0x2f2f2fff).into()
}
pub(crate) fn border_subtle() -> Hsla {
    rgba(0x1f1f1fff).into()
}
pub(crate) fn text_white() -> Hsla {
    rgba(0xf2f2f2ff).into()
}
pub(crate) fn text_primary() -> Hsla {
    rgba(0xecececff).into()
}
pub(crate) fn text_secondary() -> Hsla {
    rgba(0xbdbdbdff).into()
}
pub(crate) fn text_muted() -> Hsla {
    rgba(0x9a9a9aff).into()
}
pub(crate) fn text_dim() -> Hsla {
    rgba(0x737373ff).into()
}
pub(crate) fn live_dot() -> Hsla {
    rgba(0x22c55eff).into()
}
pub(crate) fn live_text() -> Hsla {
    rgba(0x4ade80ff).into()
}
pub(crate) fn live_bg() -> Hsla {
    rgba(0x0b160fff).into()
}
pub(crate) fn live_border() -> Hsla {
    rgba(0x16a34a59).into()
}
pub(crate) fn amber_text() -> Hsla {
    rgba(0xfcd34dff).into()
}
pub(crate) fn amber_bg() -> Hsla {
    rgba(0x1c1507ff).into()
}
pub(crate) fn amber_border() -> Hsla {
    rgba(0xf59e0b55).into()
}
pub(crate) fn rose_text() -> Hsla {
    rgba(0xfda4afff).into()
}
pub(crate) fn rose_bg() -> Hsla {
    rgba(0x220c10ff).into()
}
fn rose_bg_hover() -> Hsla {
    rgba(0x321117ff).into()
}
pub(crate) fn rose_border() -> Hsla {
    rgba(0xf43f5e59).into()
}

fn register_versyx_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/Geist-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/Geist-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/Geist-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/Geist-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/GeistMono-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/GeistMono-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/GeistMono-SemiBold.ttf")),
    ];
    let _ = cx.text_system().add_fonts(fonts);
}

fn apply_versyx_theme(window: &mut Window, cx: &mut App) {
    Theme::change(ThemeMode::Dark, Some(window), cx);
    let theme = Theme::global_mut(cx);
    theme.font_family = UI_FONT.into();
    theme.font_size = px(13.);
    theme.mono_font_family = MONO_FONT.into();
    theme.mono_font_size = px(12.);
    theme.radius = px(RADIUS_SM);
    theme.radius_lg = px(RADIUS_MD);
    theme.colors.scrollbar = rgba(0x00000000).into();
    theme.colors.scrollbar_thumb = rgba(0xffffff26).into();
    theme.colors.scrollbar_thumb_hover = rgba(0xffffff48).into();
    window.refresh();
}

/// Official Versyx Digital isometric cube mark rendered with crisp vector geometry.
pub(crate) fn render_versyx_mark(size_px: f32) -> impl IntoElement {
    canvas(
        |bounds, _window, _cx| bounds,
        move |bounds, _, window, _cx| {
            let ox: f32 = bounds.origin.x.into();
            let oy: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            let dim = w.min(h).max(1.0);
            let s = dim / 28.0;
            let dx = ox + (w - dim) * 0.5;
            let dy = oy + (h - dim) * 0.5;
            let pt = |vx: f32, vy: f32| point(px(dx + vx * s), px(dy + vy * s));

            let mut hex = PathBuilder::stroke(px((1.0 * s).max(1.0)));
            hex.move_to(pt(14.0, 3.5));
            hex.line_to(pt(23.0, 8.6));
            hex.line_to(pt(23.0, 18.9));
            hex.line_to(pt(14.0, 24.0));
            hex.line_to(pt(5.0, 18.9));
            hex.line_to(pt(5.0, 8.6));
            hex.close();
            if let Ok(path) = hex.build() {
                window.paint_path(path, rgba(0xececec73));
            }

            let mut top_fill = PathBuilder::fill();
            top_fill.move_to(pt(14.0, 3.5));
            top_fill.line_to(pt(23.0, 8.6));
            top_fill.line_to(pt(14.0, 13.7));
            top_fill.line_to(pt(5.0, 8.6));
            top_fill.close();
            if let Ok(path) = top_fill.build() {
                window.paint_path(path, rgba(0x0e0e0eff));
            }

            let mut top_stroke = PathBuilder::stroke(px((1.1 * s).max(1.1)));
            top_stroke.move_to(pt(14.0, 3.5));
            top_stroke.line_to(pt(23.0, 8.6));
            top_stroke.line_to(pt(14.0, 13.7));
            top_stroke.line_to(pt(5.0, 8.6));
            top_stroke.close();
            if let Ok(path) = top_stroke.build() {
                window.paint_path(path, rgba(0xecececff));
            }

            let mut seam = PathBuilder::stroke(px((1.0 * s).max(1.0)));
            seam.move_to(pt(14.0, 13.7));
            seam.line_to(pt(14.0, 24.0));
            if let Ok(path) = seam.build() {
                window.paint_path(path, rgba(0xecececff));
            }

            let r = (1.45 * s).max(1.3);
            let cx_p = dx + 14.0 * s;
            let cy_p = dy + 13.7 * s;
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(px(cx_p - r), px(cy_p - r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    ),
                    rgba(0xecececff),
                )
                .corner_radii(Corners::all(px(r))),
            );
        },
    )
    .size(px(size_px))
    .flex_none()
}

fn format_elapsed_secs(total: u64) -> String {
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn peer_ip_display(peer: &str) -> &str {
    peer.rsplit_once(':').map(|(ip, _)| ip).unwrap_or(peer)
}

fn mask_token(token: &str) -> String {
    if let Some(rest) = token.strip_prefix("VXD-") {
        let masked_parts: Vec<&str> = rest.split('-').map(|_| "••••").collect();
        format!("VXD-{}", masked_parts.join("-"))
    } else {
        "••••••••••••••••".to_string()
    }
}

fn short_fingerprint(fp: &str) -> String {
    let bytes: Vec<&str> = fp.split(':').collect();
    if bytes.len() > 8 {
        format!(
            "{} … {}",
            bytes[..4].join(":"),
            bytes[bytes.len() - 4..].join(":")
        )
    } else {
        fp.to_string()
    }
}

const IPC_SNAPSHOT_SOURCE_NOTE: &str =
    "Fetched via SYSTEM service IPC — click \"Host log\" again to refresh.";
const DIRECT_SNAPSHOT_SOURCE_NOTE: &str =
    "Read from SYSTEM host log — click \"Host log\" again to refresh.";

fn format_service_log_snapshot_with_note(
    source_path: &str,
    source_note: &str,
    content: &str,
    truncated: bool,
) -> String {
    let mut out = String::with_capacity(content.len() + 256);
    out.push_str(&format!(
        "# VersyxDesk Host Log Snapshot ({source_path})\r\n# {source_note}\r\n\r\n"
    ));
    if truncated {
        out.push_str("[... earlier log entries omitted (showing latest 256 KB) ...]\r\n");
    }
    if content.is_empty() {
        out.push_str("(Host log is currently empty)\r\n");
    } else {
        out.push_str(content);
    }
    out
}

#[cfg(test)]
fn format_service_log_snapshot(source_path: &str, content: &str, truncated: bool) -> String {
    format_service_log_snapshot_with_note(source_path, IPC_SNAPSHOT_SOURCE_NOTE, content, truncated)
}

fn resolve_service_log_snapshot_dir() -> PathBuf {
    ["VERSYXDESK_HOST_DATA_DIR", "VERSYXDESK_DATA_DIR"]
        .into_iter()
        .find_map(|key| {
            std::env::var(key)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            std::env::var("LOCALAPPDATA")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(|s| PathBuf::from(s).join("VersyxDesk-Host"))
        })
        .unwrap_or_else(|| std::env::temp_dir().join("VersyxDesk-Host"))
}

fn write_service_log_snapshot_in_dir_with_note(
    base_dir: &Path,
    source_path: &str,
    source_note: &str,
    content: &str,
    truncated: bool,
) -> Result<PathBuf, String> {
    let normalized_dir = tray::normalize_shell_path(base_dir);
    let snap_path = normalized_dir.join("service-host.log");
    let body = format_service_log_snapshot_with_note(source_path, source_note, content, truncated);
    versyxdesk_core::store::config::atomic_write_bytes(&snap_path, body.as_bytes())
        .map_err(|e| format!("Failed writing log snapshot: {e}"))?;
    Ok(snap_path)
}

fn write_service_log_snapshot(
    source_path: &str,
    content: &str,
    truncated: bool,
) -> Result<PathBuf, String> {
    let base_dir = resolve_service_log_snapshot_dir();
    write_service_log_snapshot_in_dir_with_note(
        &base_dir,
        source_path,
        IPC_SNAPSHOT_SOURCE_NOTE,
        content,
        truncated,
    )
}

fn snapshot_direct_service_log_in_dir(log_path: &Path, base_dir: &Path) -> Result<PathBuf, String> {
    let (content, truncated) = ipc::read_log_tail(log_path, ipc::DEFAULT_LOG_IPC_READ_BYTES)?;
    let source_path = log_path.to_string_lossy();
    write_service_log_snapshot_in_dir_with_note(
        base_dir,
        &source_path,
        DIRECT_SNAPSHOT_SOURCE_NOTE,
        &content,
        truncated,
    )
}

fn snapshot_direct_service_log(log_path: &Path) -> Result<PathBuf, String> {
    let base_dir = resolve_service_log_snapshot_dir();
    snapshot_direct_service_log_in_dir(log_path, &base_dir)
}

/// Removes any stale user-local `service-host.log` snapshot (refusing symlinks/reparse points)
/// after the host log is cleared so opening the folder doesn't show old entries.
fn remove_stale_service_log_snapshot_in_dir(base_dir: &Path) {
    let normalized_dir = tray::normalize_shell_path(base_dir);
    let snap_path = normalized_dir.join("service-host.log");
    if versyxdesk_core::updater::reject_ancestors_reparse_points(&normalized_dir).is_ok()
        && versyxdesk_core::updater::reject_symlink_or_reparse_point(&snap_path).is_ok()
        && std::fs::symlink_metadata(&snap_path).is_ok_and(|m| m.is_file())
    {
        let _ = std::fs::remove_file(&snap_path);
    }
}

fn remove_stale_service_log_snapshot() {
    let base_dir = resolve_service_log_snapshot_dir();
    remove_stale_service_log_snapshot_in_dir(&base_dir);
}

fn format_install_service_args(migrate_from: Option<&Path>) -> String {
    let Some(dir) = migrate_from.filter(|p| !p.as_os_str().is_empty()) else {
        return "--install-service".to_string();
    };
    format!(
        "--install-service --migrate-from {}",
        service::quote_windows_shell_path(dir)
    )
}

fn classify_remote_log_open_error(svc_state: ServiceState, open_err: &std::io::Error) -> String {
    if matches!(
        svc_state,
        ServiceState::Stopped | ServiceState::StopPending | ServiceState::NotInstalled
    ) {
        "Host service stopped — log requires Administrator access".to_string()
    } else if svc_state == ServiceState::StartPending {
        "Host service is starting — try again shortly".to_string()
    } else if open_err.kind() == std::io::ErrorKind::PermissionDenied {
        "Log locked to SYSTEM/Admin — reinstall service or run as Admin".to_string()
    } else {
        format!("Could not open host log: {open_err}")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CopiedField {
    Address,
    Token,
    Fingerprint,
    PairingLink,
    AuditSummary,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HostCardTab {
    Overview,
    Chat,
    Access,
    Activity,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FooterMenu {
    Settings,
    Help,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServiceBusyOp {
    Installing,
    Upgrading,
    Starting,
    Uninstalling,
}

impl ServiceBusyOp {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Installing => "Installing service...",
            Self::Upgrading => "Upgrading service...",
            Self::Starting => "Starting service...",
            Self::Uninstalling => "Uninstalling...",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrivilegeInlineAction {
    None,
    Busy(&'static str),
    Install,
    Start,
}

fn resolve_privilege_inline_action(
    is_service: bool,
    unreachable: bool,
    service_state: ServiceState,
    busy: Option<ServiceBusyOp>,
) -> PrivilegeInlineAction {
    if is_service && !unreachable {
        return PrivilegeInlineAction::None;
    }
    if let Some(op) = busy {
        return PrivilegeInlineAction::Busy(op.label());
    }
    if unreachable
        && matches!(
            service_state,
            ServiceState::Stopped | ServiceState::StopPending
        )
    {
        PrivilegeInlineAction::Start
    } else if !is_service || service_state == ServiceState::NotInstalled {
        PrivilegeInlineAction::Install
    } else {
        PrivilegeInlineAction::None
    }
}

struct ToastMsg {
    text: String,
    is_warn: bool,
    expires_at: Instant,
}

enum HostBackend {
    Local(Arc<SharedHostState>),
    RemoteIpc { unreachable: bool },
}

impl HostBackend {
    fn is_remote(&self) -> bool {
        matches!(self, Self::RemoteIpc { .. })
    }

    fn is_unreachable(&self) -> bool {
        matches!(self, Self::RemoteIpc { unreachable: true })
    }
}

enum ServicePostUpdateOutcome {
    QuitAfterRelaunch,
    StayOpenUpdated,
    StayOpenSaveOnly(InstallEligibility),
}

pub(crate) struct HostCardView {
    backend: HostBackend,
    pub(crate) snapshot: HostSnapshot,
    snapshot_at: Instant,
    service_state: ServiceState,
    pub(crate) service_busy: Option<ServiceBusyOp>,
    log_opening: bool,
    log_clearing: bool,
    licenses_opening: bool,
    ipc_poller_started: bool,
    fast_ipc_poll: Arc<AtomicBool>,
    seen_knock_ids: std::collections::HashSet<u64>,
    last_knock_attention_at: Option<Instant>,
    tick_wake: Arc<tokio::sync::Notify>,

    tray: TrayHandle,
    hwnd: Arc<AtomicIsize>,
    quitting: Arc<AtomicBool>,
    hidden_in_tray: Arc<AtomicBool>,
    tokio_rt: Arc<tokio::runtime::Runtime>,
    launch_ctx: HostLaunchContext,

    pub(crate) update_prefs: HostUpdatePreferences,
    pub(crate) update_state: HostUpdateState,
    pub(crate) update_overlay_open: bool,
    pub(crate) install_eligibility: Option<InstallEligibility>,
    pub(crate) running_from_install_exe: Option<bool>,
    update_etag: Option<String>,
    update_cached_release: Option<UpdateReleaseInfo>,
    update_check_generation: u64,
    update_download_generation: u64,
    update_download_abort: Option<tokio::task::AbortHandle>,
    prefs_save_gen: u64,
    prefs_save_lock: Arc<Mutex<u64>>,

    show_token: bool,
    active_tab: HostCardTab,
    clear_audit_armed_until: Option<Instant>,
    clear_log_armed_until: Option<Instant>,
    token_label_input: Entity<InputState>,
    chat_input: Entity<InputState>,
    chat_scroll: ScrollHandle,
    chat_sending: bool,
    pending_clear_chat_input: bool,
    chat_last_id: u64,
    _subscriptions: Vec<Subscription>,
    new_token_open: bool,
    new_token_role: TokenRole,
    new_token_perms: TokenPermissions,
    new_token_ttl_minutes: Option<u64>,
    new_token_single_use: bool,
    new_token_busy: bool,
    revoke_armed: Option<(String, Instant)>,
    copied_scoped_token: Option<(String, Instant)>,
    open_menu: Option<FooterMenu>,
    vdd_guide_expanded: bool,
    os_detected_locale: Locale,
    resolved_language: ResolvedLanguage,
    language_dropdown_open: bool,
    language_saving: bool,
    copied: Option<(CopiedField, Instant)>,
    toast: Option<ToastMsg>,
}

impl HostCardView {
    #[allow(clippy::too_many_arguments)]
    fn new(
        backend: HostBackend,
        initial_snapshot: HostSnapshot,
        tray: TrayHandle,
        mut tray_rx: mpsc::UnboundedReceiver<TrayAction>,
        hwnd: Arc<AtomicIsize>,
        quitting: Arc<AtomicBool>,
        hidden_in_tray: Arc<AtomicBool>,
        tokio_rt: Arc<tokio::runtime::Runtime>,
        launch_ctx: HostLaunchContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let is_remote = backend.is_remote();
        let os_detected_locale = i18n::detect_system_locale();
        let resolved_language =
            i18n::resolve_runtime_language(initial_snapshot.language, os_detected_locale);
        sync_gpui_locale(resolved_language);
        tray.set_language(resolved_language);
        let service_state = if is_remote {
            ServiceState::Running
        } else {
            service::query_service_state()
        };

        // Task 1: Purely event-driven tray action handler (0 wakeups/sec when idle)
        let weak_tray = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            while let Some(act) = tray_rx.recv().await {
                if weak_tray
                    .update(cx, |this, cx| this.handle_tray_action(act, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // Task 2 (Local Mode): Event-driven in-process host state watcher.
        // Pin & `.enable()` `ui_notify.notified()` BEFORE checking `restart_exit_requested` so a
        // standalone remote self-update signaling shutdown while `sync_local_state` runs can NEVER
        // be missed as a lost wakeup.
        if let HostBackend::Local(ref shared) = backend {
            let weak_ev = cx.entity().downgrade();
            let ui_notify = shared.ui_notify.clone();
            let shared_ev = shared.clone();
            cx.spawn(async move |_, cx| {
                // Run one initial sync AFTER `notified.as_mut().enable()` is armed so any startup
                // state transition (e.g. async QUIC UDP listener binding before GPUI mounted this
                // task) is never lost as a pre-subscription `notify_waiters()` wakeup.
                let mut initial_sync = true;
                loop {
                    let notified = ui_notify.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();
                    if initial_sync {
                        initial_sync = false;
                    } else if !shared_ev.restart_exit_requested.load(Ordering::Acquire) {
                        notified.await;
                    }
                    if weak_ev
                        .update(cx, |this, cx| this.sync_local_state(cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }

        // Task 3: Event-parked 1Hz tick — sleeps indefinitely (0 wakeups/sec) when idle, waking
        // immediately via `tick_wake` whenever a toast, copied badge, active client, pending
        // knock, or live activity row needs a 1Hz clock/expiry update.
        let tick_wake = Arc::new(tokio::sync::Notify::new());
        let tick_wake_loop = tick_wake.clone();
        let weak_tick = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                let Ok(needs_tick) = weak_tick.update(cx, |this, _cx| this.needs_1hz_tick()) else {
                    break;
                };
                if !needs_tick {
                    let notified = tick_wake_loop.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();
                    let Ok(still_idle) =
                        weak_tick.update(cx, |this, _cx| !this.needs_1hz_tick())
                    else {
                        break;
                    };
                    if still_idle {
                        notified.await;
                    }
                    continue;
                }
                cx.background_executor()
                    .timer(Duration::from_secs(1))
                    .await;
                if weak_tick
                    .update(cx, |this, cx| this.tick_timers(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // Task 4: Quiet startup update check (~2s) + 24-hour periodic re-check reusing cached ETag
        let weak_upd = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            loop {
                let keep_going = weak_upd.update(cx, |this, cx| {
                    if this.update_prefs.check_on_launch
                        && !updater::startup_update_check_disabled()
                    {
                        this.check_for_updates(false, cx);
                    }
                });
                if keep_going.is_err() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_secs(24 * 60 * 60))
                    .await;
            }
        })
        .detach();

        // Global Escape dismissal for active Update Overlay or footer popovers.
        let weak_keys = cx.entity().downgrade();
        cx.intercept_keystrokes(move |evt, _window, cx| {
            if evt.keystroke.key.eq_ignore_ascii_case("escape")
                && let Ok(handled) = weak_keys.update(cx, |this, cx| this.handle_escape(cx))
                && handled
            {
                cx.stop_propagation();
            }
        })
        .detach();

        let is_post_update = launch_ctx.is_post_update;
        let update_prefs = update_ui::load_update_prefs(&launch_ctx.data_dir);
        let initial_fast_poll = initial_snapshot.require_approval_to_connect
            || !initial_snapshot.pending_knocks.is_empty();
        let token_label_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Label (e.g. Alice · Support)"));
        let chat_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Message connected support tech…"));
        let chat_sub = cx.subscribe_in(&chat_input, window, |this, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { secondary: false, .. }) {
                this.send_support_chat(window, cx);
            }
        });
        let initial_chat_last_id = initial_snapshot
            .support_chat_messages
            .iter()
            .rev()
            .find(|m| m.id != 0)
            .map(|m| m.id)
            .unwrap_or(0);
        let mut view = Self {
            backend,
            snapshot: initial_snapshot,
            snapshot_at: Instant::now(),
            service_state,
            service_busy: None,
            log_opening: false,
            log_clearing: false,
            licenses_opening: false,
            ipc_poller_started: false,
            fast_ipc_poll: Arc::new(AtomicBool::new(initial_fast_poll)),
            seen_knock_ids: std::collections::HashSet::new(),
            last_knock_attention_at: None,
            tick_wake,
            tray,
            hwnd,
            quitting,
            hidden_in_tray,
            tokio_rt,
            launch_ctx,
            update_prefs,
            update_state: HostUpdateState::Idle,
            update_overlay_open: false,
            install_eligibility: None,
            running_from_install_exe: None,
            update_etag: None,
            update_cached_release: None,
            update_check_generation: 0,
            update_download_generation: 0,
            update_download_abort: None,
            prefs_save_gen: 0,
            prefs_save_lock: Arc::new(Mutex::new(0)),
            show_token: false,
            active_tab: HostCardTab::Overview,
            clear_audit_armed_until: None,
            clear_log_armed_until: None,
            token_label_input,
            chat_input,
            chat_scroll: ScrollHandle::new(),
            chat_sending: false,
            pending_clear_chat_input: false,
            chat_last_id: initial_chat_last_id,
            _subscriptions: vec![chat_sub],
            new_token_open: false,
            new_token_role: TokenRole::ViewOnly,
            new_token_perms: TokenPermissions::view_only(),
            new_token_ttl_minutes: Some(60),
            new_token_single_use: false,
            new_token_busy: false,
            revoke_armed: None,
            copied_scoped_token: None,
            open_menu: None,
            vdd_guide_expanded: false,
            os_detected_locale,
            resolved_language,
            language_dropdown_open: false,
            language_saving: false,
            copied: None,
            toast: if is_post_update {
                Some(ToastMsg {
                    text: format!(
                        "Updated VersyxDesk Host to v{}",
                        env!("CARGO_PKG_VERSION")
                    ),
                    is_warn: false,
                    expires_at: Instant::now() + Duration::from_secs(4),
                })
            } else {
                None
            },
        };

        if is_remote {
            view.ensure_ipc_poller(cx);
        }
        view.refresh_install_eligibility_async(cx);
        view.update_tray_tooltip();
        view.sync_tray_update_status();
        view
    }

    fn ensure_ipc_poller(&mut self, cx: &mut Context<Self>) {
        if self.ipc_poller_started {
            return;
        }
        self.ipc_poller_started = true;
        let weak = cx.entity().downgrade();
        let hidden = self.hidden_in_tray.clone();
        let fast_poll = self.fast_ipc_poll.clone();
        cx.spawn(async move |_, cx| {
            loop {
                let sleep_ms = if hidden.load(Ordering::Relaxed)
                    && !fast_poll.load(Ordering::Relaxed)
                {
                    3500
                } else {
                    1200
                };
                cx.background_executor()
                    .timer(Duration::from_millis(sleep_ms))
                    .await;

                let poll_res = cx
                    .background_executor()
                    .spawn(async move {
                        let ipc_res = ipc::send_ipc_request(&IpcRequest::GetState);
                        let svc_state = if ipc_res.is_ok() {
                            ServiceState::Running
                        } else {
                            service::query_service_state()
                        };
                        (ipc_res, svc_state)
                    })
                    .await;

                let keep_going = weak.update(cx, |this, cx| {
                    if !this.backend.is_remote() {
                        return false;
                    }
                    this.service_state = poll_res.1;
                    match poll_res.0 {
                        Ok(IpcResponse::State { snapshot, .. }) => {
                            this.backend = HostBackend::RemoteIpc { unreachable: false };
                            this.apply_snapshot(*snapshot, cx);
                        }
                        Ok(IpcResponse::Error { .. }
                        | IpcResponse::Log { .. }
                        | IpcResponse::PairingLink { .. })
                        | Err(_) => {
                            if !this.backend.is_unreachable() {
                                this.backend = HostBackend::RemoteIpc { unreachable: true };
                                this.snapshot.clients.clear();
                                this.update_tray_tooltip();
                            }
                            if !this.hidden_in_tray.load(Ordering::Relaxed) {
                                cx.notify();
                            }
                        }
                    }
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn needs_1hz_tick(&self) -> bool {
        if let HostBackend::Local(ref shared) = self.backend
            && shared.restart_exit_requested.load(Ordering::Acquire)
        {
            return true;
        }
        if self.copied.is_some()
            || self.toast.is_some()
            || self.clear_audit_armed_until.is_some()
            || self.clear_log_armed_until.is_some()
            || self.revoke_armed.is_some()
            || self.copied_scoped_token.is_some()
        {
            return true;
        }
        if self.hidden_in_tray.load(Ordering::Relaxed) {
            return false;
        }
        if !self.snapshot.clients.is_empty() || !self.snapshot.pending_knocks.is_empty() {
            return true;
        }
        if self.active_tab == HostCardTab::Access
            && !self.backend.is_unreachable()
            && self
                .snapshot
                .scoped_tokens
                .iter()
                .any(|t| t.expires_at.is_some())
        {
            return true;
        }
        self.active_tab == HostCardTab::Activity
            && !self.backend.is_unreachable()
            && self
                .snapshot
                .recent_sessions
                .iter()
                .any(|e| e.outcome == SessionAuditOutcome::Active)
    }

    fn show_toast(&mut self, text: impl Into<String>, is_warn: bool, cx: &mut Context<Self>) {
        self.toast = Some(ToastMsg {
            text: text.into(),
            is_warn,
            expires_at: Instant::now() + Duration::from_millis(2600),
        });
        self.tick_wake.notify_one();
        cx.notify();
    }

    fn copy_field(
        &mut self,
        field: CopiedField,
        value: String,
        label: &str,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        self.copied = Some((field, Instant::now() + Duration::from_millis(1600)));
        self.show_toast(format!("Copied {label}"), false, cx);
    }

    fn copy_pairing_link(&mut self, cx: &mut Context<Self>) {
        match self.snapshot.pairing_uri() {
            Ok(uri) => {
                self.copy_field(
                    CopiedField::PairingLink,
                    uri,
                    "pairing link (includes token & TLS pin)",
                    cx,
                );
            }
            Err(err) => {
                self.show_toast(format!("Could not build pairing link: {err}"), true, cx);
            }
        }
    }

    fn set_active_tab(&mut self, tab: HostCardTab, cx: &mut Context<Self>) {
        if self.active_tab != tab {
            self.active_tab = tab;
            self.clear_audit_armed_until = None;
            self.clear_log_armed_until = None;
            self.revoke_armed = None;
            self.dismiss_footer_menu();
            if tab == HostCardTab::Chat {
                if self.snapshot.support_chat_unread > 0 {
                    self.mark_support_chat_read(cx);
                }
                self.chat_scroll.set_offset(point(px(0.), px(-1_000_000.)));
            }
            self.tick_wake.notify_one();
            cx.notify();
        }
    }

    fn set_new_token_role(&mut self, role: TokenRole, cx: &mut Context<Self>) {
        self.new_token_role = role;
        if role != TokenRole::Custom {
            self.new_token_perms = TokenPermissions::for_role(role);
        }
        cx.notify();
    }

    fn create_scoped_token_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_token_busy {
            return;
        }
        if self.backend.is_unreachable() {
            self.show_toast("Host service unavailable", true, cx);
            return;
        }
        if self.service_lacks_m10_access_ipc() {
            self.show_toast("Upgrade the SYSTEM service to create scoped tokens", true, cx);
            return;
        }
        let label = self.token_label_input.read(cx).value().trim().to_string();
        let role = self.new_token_role;
        let perms = self.new_token_perms;
        let ttl_minutes = self.new_token_ttl_minutes;
        let max_uses = self.new_token_single_use.then_some(1);
        self.new_token_busy = true;
        cx.notify();

        let win_handle = gpui::Window::window_handle(window);
        match &self.backend {
            HostBackend::Local(shared) => {
                let shared_bg = shared.clone();
                let weak = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            shared_bg.create_scoped_token(label, role, perms, ttl_minutes, max_uses)
                        })
                        .await;
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.new_token_busy = false;
                            match res {
                                Ok((created, uri)) => {
                                    cx.write_to_clipboard(ClipboardItem::new_string(uri));
                                    this.copied_scoped_token = Some((
                                        created.id.clone(),
                                        Instant::now() + Duration::from_millis(2000),
                                    ));
                                    this.token_label_input.update(cx, |s, cx| {
                                        s.set_value(String::new(), window, cx);
                                    });
                                    this.new_token_open = false;
                                    this.sync_local_state(cx);
                                    this.show_toast(
                                        format!("Created \"{}\" & copied pairing link", created.label),
                                        false,
                                        cx,
                                    );
                                }
                                Err(err) => {
                                    this.show_toast(err, true, cx);
                                }
                            }
                        });
                    });
                })
                .detach();
            }
            HostBackend::RemoteIpc { .. } => {
                let weak = cx.entity().downgrade();
                let req = IpcRequest::CreateScopedToken {
                    label,
                    role,
                    permissions: perms,
                    ttl_minutes,
                    max_uses,
                };
                cx.spawn(async move |_, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move { ipc::send_ipc_request(&req) })
                        .await;
                    let _ = cx.update_window(win_handle, |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.new_token_busy = false;
                            match res {
                                Ok(IpcResponse::PairingLink {
                                    snapshot,
                                    token_id,
                                    uri,
                                    message,
                                    ..
                                }) => {
                                    this.backend = HostBackend::RemoteIpc { unreachable: false };
                                    cx.write_to_clipboard(ClipboardItem::new_string(uri));
                                    this.copied_scoped_token = Some((
                                        token_id,
                                        Instant::now() + Duration::from_millis(2000),
                                    ));
                                    this.token_label_input.update(cx, |s, cx| {
                                        s.set_value(String::new(), window, cx);
                                    });
                                    this.new_token_open = false;
                                    this.apply_snapshot(*snapshot, cx);
                                    this.show_toast(
                                        message.unwrap_or_else(|| {
                                            "Created scoped token & copied pairing link".into()
                                        }),
                                        false,
                                        cx,
                                    );
                                }
                                Ok(IpcResponse::Error { message }) => {
                                    this.show_toast(message, true, cx);
                                }
                                Ok(_) => {
                                    this.show_toast("Unexpected service response", true, cx);
                                }
                                Err(err) => {
                                    this.backend = HostBackend::RemoteIpc { unreachable: true };
                                    this.show_toast(err, true, cx);
                                }
                            }
                        });
                    });
                })
                .detach();
            }
        }
    }

    fn copy_scoped_token_link(&mut self, token_id: String, cx: &mut Context<Self>) {
        if self.backend.is_unreachable() {
            self.show_toast("Host service unavailable", true, cx);
            return;
        }
        match &self.backend {
            HostBackend::Local(shared) => {
                let shared_bg = shared.clone();
                let tid = token_id.clone();
                let weak = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move { shared_bg.scoped_token_pairing_uri(&tid) })
                        .await;
                    let _ = weak.update(cx, |this, cx| match res {
                        Ok((uri, _)) => {
                            cx.write_to_clipboard(ClipboardItem::new_string(uri));
                            this.copied_scoped_token = Some((
                                token_id,
                                Instant::now() + Duration::from_millis(1800),
                            ));
                            this.show_toast("Copied scoped pairing link", false, cx);
                        }
                        Err(err) => this.show_toast(err, true, cx),
                    });
                })
                .detach();
            }
            HostBackend::RemoteIpc { .. } => {
                let tid = token_id.clone();
                let weak = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            ipc::send_ipc_request(&IpcRequest::CopyScopedTokenLink {
                                token_id: tid,
                            })
                        })
                        .await;
                    let _ = weak.update(cx, |this, cx| match res {
                        Ok(IpcResponse::PairingLink {
                            snapshot,
                            token_id,
                            uri,
                            ..
                        }) => {
                            this.backend = HostBackend::RemoteIpc { unreachable: false };
                            cx.write_to_clipboard(ClipboardItem::new_string(uri));
                            this.copied_scoped_token = Some((
                                token_id,
                                Instant::now() + Duration::from_millis(1800),
                            ));
                            this.apply_snapshot(*snapshot, cx);
                            this.show_toast("Copied scoped pairing link", false, cx);
                        }
                        Ok(IpcResponse::Error { message }) => this.show_toast(message, true, cx),
                        Ok(_) => this.show_toast("Unexpected service response", true, cx),
                        Err(err) => {
                            this.backend = HostBackend::RemoteIpc { unreachable: true };
                            this.show_toast(err, true, cx);
                        }
                    });
                })
                .detach();
            }
        }
    }

    fn handle_revoke_scoped_token(
        &mut self,
        token_id: String,
        active_clients: u32,
        cx: &mut Context<Self>,
    ) {
        if self.backend.is_unreachable() {
            self.revoke_armed = None;
            self.show_toast("Host service unavailable", true, cx);
            return;
        }
        let now = Instant::now();
        let needs_confirm = active_clients > 0;
        let is_armed = self
            .revoke_armed
            .as_ref()
            .is_some_and(|(id, exp)| id == &token_id && now < *exp);
        if needs_confirm && !is_armed {
            self.revoke_armed = Some((token_id, now + Duration::from_secs(4)));
            self.tick_wake.notify_one();
            cx.notify();
            return;
        }
        self.revoke_armed = None;
        match &self.backend {
            HostBackend::Local(shared) => {
                let shared_bg = shared.clone();
                let weak = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move { shared_bg.revoke_scoped_token(&token_id) })
                        .await;
                    let _ = weak.update(cx, |this, cx| match res {
                        Ok(revoked) => {
                            this.sync_local_state(cx);
                            this.show_toast(
                                if revoked {
                                    "Revoked scoped access token"
                                } else {
                                    "Token already revoked"
                                },
                                false,
                                cx,
                            );
                        }
                        Err(err) => this.show_toast(err, true, cx),
                    });
                })
                .detach();
            }
            HostBackend::RemoteIpc { .. } => {
                self.dispatch_remote_mutation(
                    IpcRequest::RevokeScopedToken { token_id },
                    None,
                    false,
                    cx,
                );
            }
        }
    }

    fn disconnect_single_client(&mut self, client_id: u64, cx: &mut Context<Self>) {
        if self.backend.is_unreachable() {
            self.show_toast("Host service unavailable", true, cx);
            return;
        }
        match &self.backend {
            HostBackend::Local(shared) => {
                let disconnected = shared.disconnect_client(client_id);
                self.sync_local_state(cx);
                self.show_toast(
                    if disconnected {
                        "Disconnected client"
                    } else {
                        "Client already disconnected"
                    },
                    false,
                    cx,
                );
            }
            HostBackend::RemoteIpc { .. } => {
                self.dispatch_remote_mutation(
                    IpcRequest::DisconnectClient { client_id },
                    None,
                    false,
                    cx,
                );
            }
        }
    }

    fn has_clearable_audit_entries(&self) -> bool {
        self.snapshot
            .recent_sessions
            .iter()
            .any(|e| e.outcome != SessionAuditOutcome::Active)
    }

    fn copy_audit_summary(&mut self, cx: &mut Context<Self>) {
        let entries = match &self.backend {
            HostBackend::Local(shared) => {
                shared.recent_audit_sessions_snapshot(crate::audit::MAX_SNAPSHOT_AUDIT_ENTRIES)
            }
            HostBackend::RemoteIpc { unreachable } => {
                let delta_secs = if *unreachable {
                    0
                } else {
                    self.snapshot_at.elapsed().as_secs()
                };
                self.snapshot
                    .recent_sessions
                    .iter()
                    .cloned()
                    .map(|mut entry| {
                        if entry.outcome == SessionAuditOutcome::Active {
                            entry.duration_secs = entry.duration_secs.saturating_add(delta_secs);
                        }
                        entry
                    })
                    .collect()
            }
        };
        let summary = audit::format_plain_audit_summary(&self.snapshot.host_name, &entries);
        self.copy_field(CopiedField::AuditSummary, summary, "audit summary", cx);
    }

    fn handle_clear_audit_click(&mut self, cx: &mut Context<Self>) {
        if self.backend.is_unreachable() {
            self.clear_audit_armed_until = None;
            self.show_toast("Host service unavailable", true, cx);
            return;
        }
        if self.service_lacks_m8_audit_ipc() {
            self.clear_audit_armed_until = None;
            self.show_toast(
                "Update the SYSTEM service to manage connection history",
                true,
                cx,
            );
            return;
        }
        if !self.has_clearable_audit_entries() {
            self.clear_audit_armed_until = None;
            self.show_toast("No completed history to clear", false, cx);
            return;
        }
        let now = Instant::now();
        if self
            .clear_audit_armed_until
            .is_some_and(|expires_at| now < expires_at)
        {
            self.clear_audit_armed_until = None;
            match &self.backend {
                HostBackend::Local(shared) => {
                    let shared_bg = shared.clone();
                    let weak = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        let res = cx
                            .background_executor()
                            .spawn(async move { shared_bg.clear_audit_history() })
                            .await;
                        let _ = weak.update(cx, |this, cx| match res {
                            Ok(cleared) => {
                                this.sync_local_state(cx);
                                this.show_toast(
                                    if cleared {
                                        "Cleared connection history"
                                    } else {
                                        "No completed history to clear"
                                    },
                                    false,
                                    cx,
                                );
                            }
                            Err(err) => {
                                tracing::warn!("Failed clearing audit history: {err}");
                                this.sync_local_state(cx);
                                this.show_toast(
                                    format!("Failed clearing history: {err}"),
                                    true,
                                    cx,
                                );
                            }
                        });
                    })
                    .detach();
                }
                HostBackend::RemoteIpc { .. } => {
                    self.dispatch_remote_mutation(
                        IpcRequest::ClearAuditHistory,
                        None,
                        false,
                        cx,
                    );
                }
            }
        } else {
            self.clear_audit_armed_until = Some(now + Duration::from_secs(4));
            self.tick_wake.notify_one();
            cx.notify();
        }
    }

    fn hide_to_tray(&mut self, cx: &mut Context<Self>) {
        self.dismiss_footer_menu();
        self.hidden_in_tray.store(true, Ordering::SeqCst);
        let h = self.hwnd.load(Ordering::Acquire);
        tray::hide_window_async(h);
        cx.notify();
    }

    fn on_restored_from_tray(&mut self, cx: &mut Context<Self>) {
        self.dismiss_footer_menu();
        self.hidden_in_tray.store(false, Ordering::SeqCst);
        if self.active_tab == HostCardTab::Chat && self.snapshot.support_chat_unread > 0 {
            self.mark_support_chat_read(cx);
        }
        self.tick_wake.notify_one();
        match &self.backend {
            HostBackend::Local(_) => self.sync_local_state(cx),
            HostBackend::RemoteIpc { .. } => self.refresh_remote_now(cx),
        }
        cx.notify();
    }

    fn dismiss_footer_menu(&mut self) -> bool {
        let was_open = self.open_menu.take().is_some();
        self.vdd_guide_expanded = false;
        self.language_dropdown_open = false;
        was_open
    }

    fn toggle_footer_menu(&mut self, menu: FooterMenu, cx: &mut Context<Self>) {
        self.vdd_guide_expanded = false;
        self.language_dropdown_open = false;
        self.open_menu = if self.open_menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        cx.notify();
    }

    fn close_footer_menu(&mut self, cx: &mut Context<Self>) {
        if self.dismiss_footer_menu() {
            cx.notify();
        }
    }

    fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.update_overlay_open {
            if !self.is_installing_update() {
                self.update_overlay_open = false;
                cx.notify();
            }
            return true;
        }
        if self.dismiss_footer_menu() {
            cx.notify();
            return true;
        }
        if self.clear_audit_armed_until.take().is_some()
            || self.clear_log_armed_until.take().is_some()
            || self.revoke_armed.take().is_some()
        {
            cx.notify();
            return true;
        }
        false
    }

    fn quit_or_close_card(&mut self, cx: &mut Context<Self>) {
        if self.is_installing_update() {
            self.show_toast(
                "Update in progress — please wait until installation finishes",
                true,
                cx,
            );
            return;
        }
        self.quitting.store(true, Ordering::SeqCst);
        if let HostBackend::Local(ref shared) = self.backend {
            shared.request_shutdown();
        }
        self.tray.shutdown();
        cx.quit();
    }

    fn update_tray_tooltip(&self) {
        let has_clients = !self.snapshot.clients.is_empty();
        let has_knocks = !self.snapshot.pending_knocks.is_empty();
        let tip = if self.backend.is_unreachable() {
            format!("VersyxDesk Host · {}", self.service_state.label())
        } else if has_knocks {
            format!(
                "VersyxDesk Host · {} incoming connection request{} awaiting approval",
                self.snapshot.pending_knocks.len(),
                if self.snapshot.pending_knocks.len() == 1 {
                    ""
                } else {
                    "s"
                }
            )
        } else if has_clients {
            if self.snapshot.clients.len() == 1 {
                let c = &self.snapshot.clients[0];
                format!(
                    "VersyxDesk Host · Connected: {} ({})",
                    c.client_name,
                    peer_ip_display(&c.peer)
                )
            } else {
                format!(
                    "VersyxDesk Host · {} clients connected",
                    self.snapshot.clients.len()
                )
            }
        } else if self.snapshot.running_as_service {
            format!(
                "VersyxDesk Host (SYSTEM) · Ready ({})",
                self.snapshot.connect_address()
            )
        } else {
            format!("VersyxDesk Host · Ready ({})", self.snapshot.connect_address())
        };
        self.tray.update_status(&tip, has_clients);
    }

    fn sync_language_from_snapshot(&mut self, cx: &mut Context<Self>) -> bool {
        let next = i18n::resolve_runtime_language(self.snapshot.language, self.os_detected_locale);
        if next != self.resolved_language {
            self.resolved_language = next;
            sync_gpui_locale(next);
            self.tray.set_language(next);
            cx.refresh_windows();
            true
        } else {
            false
        }
    }

    fn apply_snapshot(&mut self, snapshot: HostSnapshot, cx: &mut Context<Self>) {
        let has_new_knock = snapshot
            .pending_knocks
            .iter()
            .any(|k| !self.seen_knock_ids.contains(&k.knock_id));
        let unchanged = !has_new_knock && snapshot == self.snapshot;
        self.seen_knock_ids = snapshot
            .pending_knocks
            .iter()
            .map(|k| k.knock_id)
            .collect();
        self.fast_ipc_poll.store(
            snapshot.require_approval_to_connect
                || !snapshot.pending_knocks.is_empty()
                || snapshot.annotations_active,
            Ordering::Relaxed,
        );
        let new_chat_last_id = snapshot
            .support_chat_messages
            .iter()
            .rev()
            .find(|m| m.id != 0)
            .map(|m| m.id)
            .unwrap_or(0);
        let chat_grew = new_chat_last_id > self.chat_last_id;
        self.chat_last_id = new_chat_last_id;
        let auto_mark_read = self.active_tab == HostCardTab::Chat
            && !self.hidden_in_tray.load(Ordering::Relaxed)
            && snapshot.support_chat_unread > 0;
        self.snapshot = snapshot;
        self.snapshot_at = Instant::now();
        let lang_changed = self.sync_language_from_snapshot(cx);
        if chat_grew {
            self.chat_scroll.set_offset(point(px(0.), px(-1_000_000.)));
        }
        if auto_mark_read {
            self.mark_support_chat_read(cx);
        }
        // If an update was previously advertised or staged and the running service/card now
        // satisfies it (e.g., upgraded via CLI or the mismatch banner), clear the stale state.
        let satisfied_version = match &self.update_state {
            HostUpdateState::Available { release }
            | HostUpdateState::ReadyToInstall { release, .. } => {
                if let (Some(rel_ver), Some(eff_ver)) = (
                    SemVer::parse(&release.version),
                    SemVer::parse(&self.effective_version()),
                ) && rel_ver <= eff_ver
                {
                    Some(release.version.clone())
                } else {
                    None
                }
            }
            _ => None,
        };
        let cleared_update_banner = if let Some(latest) = satisfied_version {
            self.update_cached_release = None;
            self.update_state = HostUpdateState::UpToDate {
                latest_version: Some(latest),
            };
            self.sync_tray_update_status();
            true
        } else {
            false
        };
        if !self.snapshot.clients.is_empty() || !self.snapshot.pending_knocks.is_empty() {
            self.tick_wake.notify_one();
        }
        if !unchanged {
            self.update_tray_tooltip();
        }
        if has_new_knock {
            let now = Instant::now();
            let should_draw_attention = self
                .last_knock_attention_at
                .is_none_or(|prev| now.duration_since(prev) >= Duration::from_secs(5));
            if should_draw_attention {
                self.last_knock_attention_at = Some(now);
                self.active_tab = HostCardTab::Overview;
                if self.hidden_in_tray.load(Ordering::Relaxed) {
                    self.dismiss_footer_menu();
                }
                self.hidden_in_tray.store(false, Ordering::SeqCst);
                let hwnd = self.hwnd.load(Ordering::Acquire);
                // Dispatch Win32 ShowWindowAsync + FlashWindowEx off the GPUI UI borrow so
                // `AppCell`/`RefCell` can never be re-entered synchronously.
                cx.background_executor()
                    .spawn(async move {
                        tray::restore_and_flash_window_async(hwnd);
                    })
                    .detach();
            }
            cx.notify();
        } else if (!unchanged || cleared_update_banner || lang_changed)
            && !self.hidden_in_tray.load(Ordering::Relaxed)
        {
            cx.notify();
        }
    }

    fn sync_local_state(&mut self, cx: &mut Context<Self>) {
        if let HostBackend::Local(ref shared) = self.backend {
            if shared.restart_exit_requested.load(Ordering::Acquire) {
                self.quitting.store(true, Ordering::SeqCst);
                self.tray.shutdown();
                cx.quit();
                return;
            }
            let snap = HostSnapshot::from_shared(shared);
            self.apply_snapshot(snap, cx);
        }
    }

    fn refresh_remote_now(&mut self, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let ipc_res = ipc::send_ipc_request(&IpcRequest::GetState);
                    let svc_state = if ipc_res.is_ok() {
                        ServiceState::Running
                    } else {
                        service::query_service_state()
                    };
                    (ipc_res, svc_state)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.service_state = res.1;
                if let Ok(IpcResponse::State { snapshot, .. }) = res.0 {
                    this.backend = HostBackend::RemoteIpc { unreachable: false };
                    this.apply_snapshot(*snapshot, cx);
                }
            });
        })
        .detach();
    }

    fn dispatch_remote_mutation(
        &mut self,
        req: IpcRequest,
        fallback_toast: Option<(String, bool)>,
        reveal_token: bool,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { ipc::send_ipc_request(&req) })
                .await;
            let _ = weak.update(cx, |this, cx| match res {
                Ok(IpcResponse::State { snapshot, message }) => {
                    this.backend = HostBackend::RemoteIpc { unreachable: false };
                    if reveal_token {
                        this.show_token = true;
                    }
                    this.apply_snapshot(*snapshot, cx);
                    if let Some((txt, is_warn)) = fallback_toast {
                        this.show_toast(txt, is_warn, cx);
                    } else if let Some(msg) = message {
                        this.show_toast(msg, false, cx);
                    }
                }
                Ok(IpcResponse::Error { message }) => {
                    this.dismiss_footer_menu();
                    this.show_toast(message, true, cx);
                }
                Ok(IpcResponse::Log { .. } | IpcResponse::PairingLink { .. }) => {
                    this.dismiss_footer_menu();
                    this.show_toast("Unexpected service response", true, cx);
                }
                Err(err) => {
                    this.backend = HostBackend::RemoteIpc { unreachable: true };
                    this.dismiss_footer_menu();
                    this.show_toast(err, true, cx);
                }
            });
        })
        .detach();
    }

    fn toggle_permission(&mut self, kind: PermissionKind, cx: &mut Context<Self>) {
        let (next, toast_text, is_warn) = match kind {
            PermissionKind::Input => {
                let next = !self.snapshot.allow_input;
                (
                    next,
                    if next {
                        "Remote input enabled"
                    } else {
                        "Switched to view-only mode"
                    },
                    false,
                )
            }
            PermissionKind::Clipboard => {
                let next = !self.snapshot.allow_clipboard;
                (
                    next,
                    if next {
                        "Clipboard sync enabled"
                    } else {
                        "Clipboard sync disabled"
                    },
                    false,
                )
            }
            PermissionKind::Files => {
                let next = !self.snapshot.allow_files;
                (
                    next,
                    if next {
                        "Incoming file transfers enabled"
                    } else {
                        "Incoming file transfers blocked"
                    },
                    false,
                )
            }
            PermissionKind::Audio => {
                let next = !self.snapshot.allow_audio;
                (
                    next,
                    if next {
                        "System audio streaming allowed"
                    } else {
                        "System audio streaming blocked"
                    },
                    false,
                )
            }
            PermissionKind::UiAutomation => {
                let next = !self.snapshot.allow_ui_automation;
                (
                    next,
                    if next {
                        "UI inspection enabled"
                    } else {
                        "UI inspection blocked"
                    },
                    false,
                )
            }
            PermissionKind::RemoteUpdate => {
                let next = !self.snapshot.allow_remote_update;
                (
                    next,
                    if next {
                        "Remote host updates enabled"
                    } else {
                        "Remote host updates disabled"
                    },
                    false,
                )
            }
            PermissionKind::Discovery => {
                let next = !self.snapshot.allow_discovery;
                (
                    next,
                    if next {
                        "LAN discovery (mDNS) enabled"
                    } else {
                        "LAN discovery (mDNS) disabled"
                    },
                    false,
                )
            }
            PermissionKind::PowerActions => {
                let next = !self.snapshot.allow_power_actions;
                (
                    next,
                    if next {
                        "Remote power actions enabled"
                    } else {
                        "Remote power actions disabled"
                    },
                    false,
                )
            }
            PermissionKind::DisplayResize => {
                let next = !self.snapshot.allow_display_resize;
                (
                    next,
                    if next {
                        "Dynamic display resize enabled"
                    } else {
                        "Dynamic display resize disabled"
                    },
                    false,
                )
            }
            PermissionKind::PrivacyCurtain => {
                let next = !self.snapshot.allow_privacy_curtain;
                (
                    next,
                    if next {
                        "Privacy Curtain Mode allowed"
                    } else {
                        "Privacy Curtain Mode disabled"
                    },
                    false,
                )
            }
            PermissionKind::RequireApproval => {
                let next = !self.snapshot.require_approval_to_connect;
                (
                    next,
                    if next {
                        "Knock to Connect approval enabled"
                    } else {
                        "Knock to Connect approval disabled"
                    },
                    false,
                )
            }
            PermissionKind::AttendedSupport => {
                let next = !self.snapshot.allow_attended_support;
                (
                    next,
                    if next {
                        "Attended Support (laser & chat) enabled"
                    } else {
                        "Attended Support (laser & chat) disabled"
                    },
                    false,
                )
            }
            PermissionKind::RemoteShell => {
                let next = !self.snapshot.allow_remote_shell;
                (
                    next,
                    if next {
                        "Integrated Remote Shell (ConPTY) enabled"
                    } else {
                        "Integrated Remote Shell disabled (active shells terminated)"
                    },
                    !next,
                )
            }
            PermissionKind::FileBrowser => {
                let next = !self.snapshot.allow_file_browser;
                (
                    next,
                    if next {
                        "Remote File Browser enabled"
                    } else {
                        "Remote File Browser disabled (Transfers folder only)"
                    },
                    false,
                )
            }
            PermissionKind::Quic => {
                let next = !self.snapshot.allow_quic;
                (
                    next,
                    if next {
                        "QUIC UDP transport enabled"
                    } else {
                        "QUIC UDP transport disabled (TCP only)"
                    },
                    false,
                )
            }
            PermissionKind::PauseScreen => {
                let next = !self.snapshot.pause_screen;
                (
                    next,
                    if next {
                        "Screen streaming paused"
                    } else {
                        "Screen streaming resumed"
                    },
                    next,
                )
            }
        };

        match &self.backend {
            HostBackend::Local(shared) => {
                match kind {
                    PermissionKind::Input => shared.set_allow_input(next),
                    PermissionKind::Clipboard => shared.set_allow_clipboard(next),
                    PermissionKind::Files => shared.set_allow_files(next),
                    PermissionKind::Audio => shared.set_allow_audio(next),
                    PermissionKind::UiAutomation => shared.set_allow_ui_automation(next),
                    PermissionKind::RemoteUpdate => {
                        shared.allow_remote_update.store(next, Ordering::SeqCst);
                        let shared_bg = shared.clone();
                        let weak = cx.entity().downgrade();
                        cx.spawn(async move |_, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move { shared_bg.persist_policy_from_atomics() })
                                .await;
                            if let Err(err) = res {
                                tracing::warn!("Failed persisting allowRemoteUpdate={next}: {err}");
                                let _ = weak.update(cx, |this, cx| {
                                    this.dismiss_footer_menu();
                                    this.show_toast(format!("Failed saving setting: {err}"), true, cx);
                                });
                            }
                        })
                        .detach();
                    }
                    PermissionKind::Discovery => {
                        shared.allow_discovery.store(next, Ordering::SeqCst);
                        shared.discovery_notify.notify_waiters();
                        let shared_bg = shared.clone();
                        let weak = cx.entity().downgrade();
                        cx.spawn(async move |_, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move { shared_bg.persist_policy_from_atomics() })
                                .await;
                            if let Err(err) = res {
                                tracing::warn!("Failed persisting allowDiscovery={next}: {err}");
                                let _ = weak.update(cx, |this, cx| {
                                    this.dismiss_footer_menu();
                                    this.show_toast(format!("Failed saving setting: {err}"), true, cx);
                                });
                            }
                        })
                        .detach();
                    }
                    PermissionKind::PowerActions => {
                        shared.allow_power_actions.store(next, Ordering::SeqCst);
                        shared.broadcast_power_action_policy(next);
                        let shared_bg = shared.clone();
                        let weak = cx.entity().downgrade();
                        cx.spawn(async move |_, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move { shared_bg.persist_policy_from_atomics() })
                                .await;
                            if let Err(err) = res {
                                tracing::warn!("Failed persisting allowPowerActions={next}: {err}");
                                let _ = weak.update(cx, |this, cx| {
                                    this.dismiss_footer_menu();
                                    this.show_toast(format!("Failed saving setting: {err}"), true, cx);
                                });
                            }
                        })
                        .detach();
                    }
                    PermissionKind::DisplayResize => {
                        shared.allow_display_resize.store(next, Ordering::SeqCst);
                        let notice = shared.display_manager.build_policy_update_notice(next);
                        let _ = shared.display_mode_event_tx.send(notice);
                        let shared_bg = shared.clone();
                        let weak = cx.entity().downgrade();
                        cx.spawn(async move |_, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move { shared_bg.persist_policy_from_atomics() })
                                .await;
                            if let Err(err) = res {
                                tracing::warn!("Failed persisting allowDisplayResize={next}: {err}");
                                let _ = weak.update(cx, |this, cx| {
                                    this.dismiss_footer_menu();
                                    this.show_toast(format!("Failed saving setting: {err}"), true, cx);
                                });
                            }
                        })
                        .detach();
                    }
                    PermissionKind::PrivacyCurtain => {
                        shared.allow_privacy_curtain.store(next, Ordering::SeqCst);
                        let shared_bg = shared.clone();
                        let weak = cx.entity().downgrade();
                        cx.spawn(async move |_, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move {
                                    shared_bg.sync_privacy_curtain_policy_from_atomic()
                                })
                                .await;
                            let _ = weak.update(cx, |this, cx| {
                                this.sync_local_state(cx);
                                if let Err(err) = res {
                                    tracing::warn!(
                                        "Failed persisting allowPrivacyCurtain={next}: {err}"
                                    );
                                    this.dismiss_footer_menu();
                                    this.show_toast(
                                        format!("Failed saving setting: {err}"),
                                        true,
                                        cx,
                                    );
                                }
                            });
                        })
                        .detach();
                    }
                    PermissionKind::RequireApproval => {
                        shared
                            .require_approval_to_connect
                            .store(next, Ordering::SeqCst);
                        let shared_bg = shared.clone();
                        let weak = cx.entity().downgrade();
                        cx.spawn(async move |_, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move { shared_bg.persist_policy_from_atomics() })
                                .await;
                            if let Err(err) = res {
                                tracing::warn!(
                                    "Failed persisting requireApprovalToConnect={next}: {err}"
                                );
                                let _ = weak.update(cx, |this, cx| {
                                    this.dismiss_footer_menu();
                                    this.show_toast(format!("Failed saving setting: {err}"), true, cx);
                                });
                            }
                        })
                        .detach();
                    }
                    PermissionKind::AttendedSupport => {
                        let shared_bg = shared.clone();
                        let weak = cx.entity().downgrade();
                        cx.spawn(async move |_, cx| {
                            cx.background_executor()
                                .spawn(async move { shared_bg.set_allow_attended_support(next) })
                                .await;
                            let _ = weak.update(cx, |this, cx| {
                                this.sync_local_state(cx);
                            });
                        })
                        .detach();
                    }
                    PermissionKind::RemoteShell => {
                        shared.allow_remote_shell.store(next, Ordering::SeqCst);
                        let shared_bg = shared.clone();
                        let weak = cx.entity().downgrade();
                        cx.spawn(async move |_, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move {
                                    shared_bg.sync_remote_shell_policy_from_atomic()
                                })
                                .await;
                            let _ = weak.update(cx, |this, cx| {
                                this.sync_local_state(cx);
                                if let Err(err) = res {
                                    tracing::warn!(
                                        "Failed persisting allowRemoteShell={next}: {err}"
                                    );
                                    this.dismiss_footer_menu();
                                    this.show_toast(
                                        format!("Failed saving setting: {err}"),
                                        true,
                                        cx,
                                    );
                                }
                            });
                        })
                        .detach();
                    }
                    PermissionKind::FileBrowser => {
                        shared.allow_file_browser.store(next, Ordering::SeqCst);
                        let shared_bg = shared.clone();
                        let weak = cx.entity().downgrade();
                        cx.spawn(async move |_, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move {
                                    shared_bg.sync_file_browser_policy_from_atomic()
                                })
                                .await;
                            let _ = weak.update(cx, |this, cx| {
                                this.sync_local_state(cx);
                                if let Err(err) = res {
                                    tracing::warn!(
                                        "Failed persisting allowFileBrowser={next}: {err}"
                                    );
                                    this.dismiss_footer_menu();
                                    this.show_toast(
                                        format!("Failed saving setting: {err}"),
                                        true,
                                        cx,
                                    );
                                }
                            });
                        })
                        .detach();
                    }
                    PermissionKind::Quic => {
                        shared.allow_quic.store(next, Ordering::SeqCst);
                        shared.quic_notify.notify_waiters();
                        let shared_bg = shared.clone();
                        let weak = cx.entity().downgrade();
                        cx.spawn(async move |_, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move { shared_bg.persist_policy_from_atomics() })
                                .await;
                            let _ = weak.update(cx, |this, cx| {
                                this.sync_local_state(cx);
                                if let Err(err) = res {
                                    tracing::warn!("Failed persisting allowQuic={next}: {err}");
                                    this.dismiss_footer_menu();
                                    this.show_toast(
                                        format!("Failed saving setting: {err}"),
                                        true,
                                        cx,
                                    );
                                }
                            });
                        })
                        .detach();
                    }
                    PermissionKind::PauseScreen => shared.set_pause_screen(next),
                }
                self.sync_local_state(cx);
                self.show_toast(toast_text, is_warn, cx);
            }
            HostBackend::RemoteIpc { .. } => {
                if kind == PermissionKind::Audio && self.service_lacks_audio_ipc() {
                    self.dismiss_footer_menu();
                    self.show_toast(
                        "Update the SYSTEM service to toggle System audio",
                        true,
                        cx,
                    );
                    return;
                }
                if kind == PermissionKind::UiAutomation && self.service_lacks_ui_automation_ipc() {
                    self.dismiss_footer_menu();
                    self.show_toast(
                        "Update the SYSTEM service to toggle UI inspection",
                        true,
                        cx,
                    );
                    return;
                }
                if matches!(kind, PermissionKind::RemoteUpdate | PermissionKind::Discovery)
                    && self.service_lacks_m4_ipc()
                {
                    self.dismiss_footer_menu();
                    self.show_toast(
                        "Update the SYSTEM service to change this setting",
                        true,
                        cx,
                    );
                    return;
                }
                if kind == PermissionKind::PowerActions && self.service_lacks_m8_power_ipc() {
                    self.dismiss_footer_menu();
                    self.show_toast(
                        "Update the SYSTEM service to toggle Remote power actions",
                        true,
                        cx,
                    );
                    return;
                }
                if matches!(
                    kind,
                    PermissionKind::DisplayResize
                        | PermissionKind::PrivacyCurtain
                        | PermissionKind::RequireApproval
                ) && self.service_lacks_m9_ipc()
                {
                    self.dismiss_footer_menu();
                    self.show_toast(
                        "Update the SYSTEM service to change this setting",
                        true,
                        cx,
                    );
                    return;
                }
                if kind == PermissionKind::AttendedSupport
                    && self.service_lacks_attended_support_ipc()
                {
                    self.dismiss_footer_menu();
                    self.show_toast(
                        "Update the SYSTEM service to toggle Attended Support",
                        true,
                        cx,
                    );
                    return;
                }
                if matches!(kind, PermissionKind::RemoteShell | PermissionKind::FileBrowser)
                    && self.service_lacks_m15_ipc()
                {
                    self.dismiss_footer_menu();
                    self.show_toast(
                        "Update the SYSTEM service to change this setting",
                        true,
                        cx,
                    );
                    return;
                }
                if kind == PermissionKind::Quic && self.service_lacks_m16_ipc() {
                    self.dismiss_footer_menu();
                    self.show_toast(
                        "Update the SYSTEM service to change this setting",
                        true,
                        cx,
                    );
                    return;
                }
                self.dispatch_remote_mutation(
                    IpcRequest::SetPermission { kind, value: next },
                    Some((toast_text.to_string(), is_warn)),
                    false,
                    cx,
                );
            }
        }
    }

    fn set_language_action(&mut self, pref: LanguagePreference, cx: &mut Context<Self>) {
        if self.language_saving {
            return;
        }
        let allow_pseudo = i18n::is_pseudo_locale_allowed();
        if let Err(err) = pref.validate_for_write(allow_pseudo) {
            self.dismiss_footer_menu();
            let msg = i18n::t_fmt(
                self.resolved_language,
                MsgKey::LangPickerToastSaveFailed,
                &[("error", err)],
            );
            self.show_toast(msg, true, cx);
            return;
        }
        match &self.backend {
            HostBackend::Local(shared) => {
                self.language_saving = true;
                self.language_dropdown_open = false;
                cx.notify();
                let shared_bg = shared.clone();
                let weak = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move { shared_bg.set_language(pref) })
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        this.language_saving = false;
                        this.dismiss_footer_menu();
                        match res {
                            Ok(_saved) => {
                                this.sync_local_state(cx);
                                let saved_pref = this
                                    .snapshot
                                    .language
                                    .normalize_for_runtime(i18n::is_pseudo_locale_allowed());
                                let label = host_language_display_label(
                                    saved_pref,
                                    this.os_detected_locale,
                                    this.resolved_language,
                                );
                                let msg = i18n::t_fmt(
                                    this.resolved_language,
                                    MsgKey::LangPickerToastUpdated,
                                    &[("language", label.as_str())],
                                );
                                this.show_toast(msg, false, cx);
                            }
                            Err(err) => {
                                let msg = i18n::t_fmt(
                                    this.resolved_language,
                                    MsgKey::LangPickerToastSaveFailed,
                                    &[("error", err.as_str())],
                                );
                                this.show_toast(msg, true, cx);
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            HostBackend::RemoteIpc { .. } => {
                if self.service_lacks_m21_ipc() {
                    self.dismiss_footer_menu();
                    let hint = i18n::t(
                        self.resolved_language,
                        MsgKey::LangPickerHostServiceUpgradeHint,
                    )
                    .into_owned();
                    self.show_toast(hint, true, cx);
                    cx.notify();
                    return;
                }
                self.language_saving = true;
                self.language_dropdown_open = false;
                cx.notify();
                let weak = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            ipc::send_ipc_request(&IpcRequest::SetLanguage { language: pref })
                        })
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        this.language_saving = false;
                        this.dismiss_footer_menu();
                        match res {
                            Ok(IpcResponse::State { snapshot: snap, .. }) => {
                                this.apply_snapshot(*snap, cx);
                                let saved_pref = this
                                    .snapshot
                                    .language
                                    .normalize_for_runtime(i18n::is_pseudo_locale_allowed());
                                let label = host_language_display_label(
                                    saved_pref,
                                    this.os_detected_locale,
                                    this.resolved_language,
                                );
                                let msg = i18n::t_fmt(
                                    this.resolved_language,
                                    MsgKey::LangPickerToastUpdated,
                                    &[("language", label.as_str())],
                                );
                                this.show_toast(msg, false, cx);
                            }
                            Ok(IpcResponse::Error { message: err }) => {
                                let msg = i18n::t_fmt(
                                    this.resolved_language,
                                    MsgKey::LangPickerToastSaveFailed,
                                    &[("error", err.as_str())],
                                );
                                this.show_toast(msg, true, cx);
                            }
                            Ok(_) => {
                                this.refresh_remote_now(cx);
                            }
                            Err(err) => {
                                this.backend = HostBackend::RemoteIpc { unreachable: true };
                                this.update_tray_tooltip();
                                let msg = i18n::t_fmt(
                                    this.resolved_language,
                                    MsgKey::LangPickerToastSaveFailed,
                                    &[("error", err.as_str())],
                                );
                                this.show_toast(msg, true, cx);
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    fn rotate_token(&mut self, cx: &mut Context<Self>) {
        match &self.backend {
            HostBackend::Local(shared) => {
                let shared_bg = shared.clone();
                let weak = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move { shared_bg.regenerate_token() })
                        .await;
                    let _ = weak.update(cx, |this, cx| match res {
                        Ok(_) => {
                            this.show_token = true;
                            this.sync_local_state(cx);
                            this.show_toast("Generated new access token", false, cx);
                        }
                        Err(err) => {
                            this.show_toast(err, true, cx);
                        }
                    });
                })
                .detach();
            }
            HostBackend::RemoteIpc { .. } => {
                self.dispatch_remote_mutation(
                    IpcRequest::RotateToken,
                    Some(("Generated new access token".to_string(), false)),
                    true,
                    cx,
                );
            }
        }
    }

    fn disconnect_all(&mut self, cx: &mut Context<Self>) {
        match &self.backend {
            HostBackend::Local(shared) => {
                let shared_bg = shared.clone();
                let weak = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    cx.background_executor()
                        .spawn(async move { shared_bg.disconnect_all_clients() })
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        this.show_toast("Disconnected remote client(s)", false, cx);
                        this.sync_local_state(cx);
                    });
                })
                .detach();
            }
            HostBackend::RemoteIpc { .. } => {
                self.dispatch_remote_mutation(
                    IpcRequest::DisconnectAll,
                    Some(("Disconnected remote client(s)".to_string(), false)),
                    false,
                    cx,
                );
            }
        }
    }

    fn respond_knock(&mut self, knock_id: u64, approve: bool, cx: &mut Context<Self>) {
        // Owner just interacted with a knock, so a genuine follow-up knock can draw attention again.
        self.last_knock_attention_at = None;
        let label = if approve {
            "Approved incoming connection"
        } else {
            "Denied incoming connection"
        };
        match &self.backend {
            HostBackend::Local(shared) => {
                let handled = shared.respond_to_pending_knock(knock_id, approve);
                self.sync_local_state(cx);
                if handled {
                    self.show_toast(label, !approve, cx);
                } else {
                    self.show_toast("Connection request already expired", true, cx);
                }
            }
            HostBackend::RemoteIpc { .. } => {
                self.dispatch_remote_mutation(
                    IpcRequest::RespondKnock { knock_id, approve },
                    None,
                    false,
                    cx,
                );
            }
        }
    }

    fn clear_annotations(&mut self, cx: &mut Context<Self>) {
        if self.service_lacks_attended_support_ipc() {
            self.show_toast(
                "Update the SYSTEM service to clear annotations",
                true,
                cx,
            );
            return;
        }
        match &self.backend {
            HostBackend::Local(shared) => {
                let cleared = shared
                    .clear_annotations_now(Some("Annotations cleared by host owner.".into()));
                self.sync_local_state(cx);
                if cleared {
                    self.show_toast("Cleared on-screen annotations", false, cx);
                }
            }
            HostBackend::RemoteIpc { .. } => {
                self.dispatch_remote_mutation(
                    IpcRequest::ClearAnnotations,
                    Some(("Cleared on-screen annotations".to_string(), false)),
                    false,
                    cx,
                );
            }
        }
    }

    fn mark_support_chat_read(&mut self, cx: &mut Context<Self>) {
        self.snapshot.support_chat_unread = 0;
        if self.service_lacks_attended_support_ipc() {
            return;
        }
        match &self.backend {
            HostBackend::Local(shared) => {
                shared.mark_support_chat_read();
            }
            HostBackend::RemoteIpc { unreachable: false } => {
                let weak = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move { ipc::send_ipc_request(&IpcRequest::MarkSupportChatRead) })
                        .await;
                    if let Ok(IpcResponse::State { snapshot, .. }) = res {
                        let _ = weak.update(cx, |this, cx| {
                            this.apply_snapshot(*snapshot, cx);
                        });
                    }
                })
                .detach();
            }
            HostBackend::RemoteIpc { unreachable: true } => {}
        }
    }

    fn clear_support_chat(&mut self, cx: &mut Context<Self>) {
        if self.service_lacks_attended_support_ipc() {
            self.show_toast("Update the SYSTEM service to clear support chat", true, cx);
            return;
        }
        match &self.backend {
            HostBackend::Local(shared) => {
                if shared.clear_support_chat() {
                    self.sync_local_state(cx);
                    self.show_toast("Cleared support chat", false, cx);
                }
            }
            HostBackend::RemoteIpc { .. } => {
                self.dispatch_remote_mutation(
                    IpcRequest::ClearSupportChat,
                    Some(("Cleared support chat".to_string(), false)),
                    false,
                    cx,
                );
            }
        }
    }

    fn has_human_client(&self) -> bool {
        self.snapshot
            .clients
            .iter()
            .any(|c| c.token_role != TokenRole::AiAgent)
    }

    fn send_support_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_sending {
            return;
        }
        if self.backend.is_unreachable() {
            self.show_toast("Host service unavailable", true, cx);
            return;
        }
        if self.service_lacks_attended_support_ipc() {
            self.show_toast(
                "Update the SYSTEM service to v0.1.27+ to use Attended Support chat",
                true,
                cx,
            );
            return;
        }
        if !self.snapshot.allow_attended_support {
            self.show_toast("Enable Attended Support in Settings to chat", true, cx);
            return;
        }
        if !self.has_human_client() {
            self.show_toast("Connect a human client before sending chat messages", true, cx);
            return;
        }
        let raw = self.chat_input.read(cx).value().trim().to_string();
        if raw.is_empty() {
            return;
        }
        match &self.backend {
            HostBackend::Local(shared) => match shared.send_host_support_chat(raw) {
                Ok(_) => {
                    self.chat_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    self.chat_scroll.set_offset(point(px(0.), px(-1_000_000.)));
                    self.sync_local_state(cx);
                }
                Err(err) => self.show_toast(err, true, cx),
            },
            HostBackend::RemoteIpc { .. } => {
                self.chat_sending = true;
                cx.notify();
                let weak = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            ipc::send_ipc_request(&IpcRequest::SendSupportChat { text: raw })
                        })
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        this.chat_sending = false;
                        match res {
                            Ok(IpcResponse::State { snapshot, .. }) => {
                                this.backend = HostBackend::RemoteIpc { unreachable: false };
                                this.pending_clear_chat_input = true;
                                this.chat_scroll
                                    .set_offset(point(px(0.), px(-1_000_000.)));
                                this.apply_snapshot(*snapshot, cx);
                            }
                            Ok(IpcResponse::Error { message }) => {
                                this.show_toast(message, true, cx);
                            }
                            Ok(IpcResponse::Log { .. } | IpcResponse::PairingLink { .. }) => {
                                this.show_toast("Unexpected service response", true, cx);
                            }
                            Err(err) => {
                                this.backend = HostBackend::RemoteIpc { unreachable: true };
                                this.show_toast(err, true, cx);
                            }
                        }
                    });
                })
                .detach();
            }
        }
    }

    fn disable_privacy_curtain(&mut self, cx: &mut Context<Self>) {
        match &self.backend {
            HostBackend::Local(shared) => {
                let shared_bg = shared.clone();
                let weak = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    let disabled = cx
                        .background_executor()
                        .spawn(async move {
                            shared_bg.disable_privacy_curtain_now(
                                "Privacy Curtain disabled by host owner.",
                            )
                        })
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        this.sync_local_state(cx);
                        if disabled {
                            this.show_toast("Disabled Privacy Curtain", false, cx);
                        }
                    });
                })
                .detach();
            }
            HostBackend::RemoteIpc { .. } => {
                self.dispatch_remote_mutation(
                    IpcRequest::DisablePrivacyCurtain,
                    Some(("Disabled Privacy Curtain".to_string(), false)),
                    false,
                    cx,
                );
            }
        }
    }

    /// Launches the elevated `--install-service` UAC flow and seamlessly transitions this open
    /// Host Card from Standalone User Mode into `SYSTEM` Service Controller Mode once started
    /// (or upgrades an out-of-date `SYSTEM` service in place to match this Host Card binary).
    pub(crate) fn trigger_install_service(&mut self, cx: &mut Context<Self>) {
        if self.service_busy.is_some() || self.is_installing_update() {
            if self.is_installing_update() {
                self.show_toast("Wait for the active update to finish", true, cx);
            }
            return;
        }
        let local_shared = match &self.backend {
            HostBackend::Local(shared) => Some(shared.clone()),
            HostBackend::RemoteIpc { .. } => None,
        };
        let expect_card_version = self.backend.is_remote()
            && !self.backend.is_unreachable()
            && self.snapshot.host_version != env!("CARGO_PKG_VERSION");
        let args = format_install_service_args(local_shared.as_ref().map(|s| s.data_dir.as_path()));

        self.service_busy = Some(if expect_card_version {
            ServiceBusyOp::Upgrading
        } else {
            ServiceBusyOp::Installing
        });
        self.show_toast(
            if expect_card_version {
                "Approve UAC prompt to upgrade SYSTEM service"
            } else {
                "Approve UAC prompt to install SYSTEM service"
            },
            false,
            cx,
        );

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let launch_res = cx
                .background_executor()
                .spawn(async move { service::launch_elevated_self_sync(args) })
                .await;
            if let Err(err) = launch_res {
                let msg = match err {
                    service::ElevatedLaunchError::Cancelled => {
                        if expect_card_version {
                            "Service upgrade cancelled (UAC declined)".to_string()
                        } else {
                            "Service install cancelled (UAC declined)".to_string()
                        }
                    }
                    service::ElevatedLaunchError::TimedOut => {
                        "Elevated service installer timed out".to_string()
                    }
                    service::ElevatedLaunchError::Failed(detail) => {
                        format!("Could not launch elevated installer: {detail}")
                    }
                };
                let _ = weak.update(cx, |this, cx| {
                    this.service_busy = None;
                    this.show_toast(msg, true, cx);
                });
                return;
            }

            let deadline = Instant::now() + Duration::from_secs(35);
            let mut handed_off = false;

            while Instant::now() < deadline {
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;

                let st = cx
                    .background_executor()
                    .spawn(async { service::query_service_state() })
                    .await;

                if matches!(st, ServiceState::StartPending | ServiceState::Running) {
                    // Release our standalone port 4685 listener so the SYSTEM worker binds cleanly.
                    if let Some(ref shared) = local_shared
                        && !handed_off
                    {
                        shared.request_shutdown();
                        handed_off = true;
                    }

                    if let Some(snap) = cx
                        .background_executor()
                        .spawn(async { ipc::probe_service_ipc() })
                        .await
                    {
                        if expect_card_version
                            && snap.host_version != env!("CARGO_PKG_VERSION")
                        {
                            continue;
                        }
                        let _ = weak.update(cx, |this, cx| {
                            this.service_busy = None;
                            this.service_state = ServiceState::Running;
                            this.backend = HostBackend::RemoteIpc { unreachable: false };
                            this.tray.set_service_mode(true);
                            this.apply_snapshot(snap, cx);
                            this.ensure_ipc_poller(cx);
                            if expect_card_version {
                                this.show_toast(
                                    format!(
                                        "SYSTEM service upgraded to v{}",
                                        env!("CARGO_PKG_VERSION")
                                    ),
                                    false,
                                    cx,
                                );
                            } else {
                                this.show_toast(
                                    "SYSTEM service active — UAC & Lock Screen enabled",
                                    false,
                                    cx,
                                );
                            }
                        });
                        return;
                    }
                }
            }

            let final_st = cx
                .background_executor()
                .spawn(async { service::query_service_state() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.service_busy = None;
                this.service_state = final_st;
                if handed_off {
                    this.backend = HostBackend::RemoteIpc { unreachable: true };
                    this.tray.set_service_mode(true);
                    this.ensure_ipc_poller(cx);
                    this.show_toast("Service installed — waiting for worker...", true, cx);
                } else if expect_card_version {
                    this.refresh_remote_now(cx);
                    this.show_toast("Service upgrade timed out waiting for worker", true, cx);
                } else {
                    this.show_toast("Service install cancelled or timed out", true, cx);
                }
            });
        })
        .detach();
    }

    fn trigger_start_service(&mut self, cx: &mut Context<Self>) {
        if self.service_busy.is_some() || self.is_installing_update() {
            if self.is_installing_update() {
                self.show_toast("Wait for the active update to finish", true, cx);
            }
            return;
        }
        self.service_busy = Some(ServiceBusyOp::Starting);
        self.show_toast("Approve UAC prompt to start SYSTEM service", false, cx);

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let launch_res = cx
                .background_executor()
                .spawn(async { service::launch_elevated_self_sync("--start-service".to_string()) })
                .await;
            if let Err(err) = launch_res {
                let msg = match err {
                    service::ElevatedLaunchError::Cancelled => {
                        "Service start cancelled (UAC declined)".to_string()
                    }
                    service::ElevatedLaunchError::TimedOut => {
                        "Elevated service starter timed out".to_string()
                    }
                    service::ElevatedLaunchError::Failed(detail) => {
                        format!("Could not launch elevated service starter: {detail}")
                    }
                };
                let _ = weak.update(cx, |this, cx| {
                    this.service_busy = None;
                    this.show_toast(msg, true, cx);
                });
                return;
            }

            let deadline = Instant::now() + Duration::from_secs(25);
            while Instant::now() < deadline {
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;
                if let Some(snap) = cx
                    .background_executor()
                    .spawn(async { ipc::probe_service_ipc() })
                    .await
                {
                    let _ = weak.update(cx, |this, cx| {
                        this.service_busy = None;
                        this.service_state = ServiceState::Running;
                        this.backend = HostBackend::RemoteIpc { unreachable: false };
                        this.apply_snapshot(snap, cx);
                        this.show_toast("SYSTEM service running", false, cx);
                    });
                    return;
                }
            }
            let st = cx
                .background_executor()
                .spawn(async { service::query_service_state() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.service_busy = None;
                this.service_state = st;
                cx.notify();
            });
        })
        .detach();
    }

    fn trigger_uninstall_service(&mut self, cx: &mut Context<Self>) {
        if self.service_busy.is_some() || self.is_installing_update() {
            if self.is_installing_update() {
                self.show_toast("Wait for the active update to finish", true, cx);
            }
            return;
        }
        self.service_busy = Some(ServiceBusyOp::Uninstalling);
        self.show_toast("Approve UAC prompt to uninstall SYSTEM service", true, cx);

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let launch_res = cx
                .background_executor()
                .spawn(async {
                    service::launch_elevated_self_sync("--uninstall-service".to_string())
                })
                .await;
            if let Err(err) = launch_res {
                let msg = match err {
                    service::ElevatedLaunchError::Cancelled => {
                        "Service uninstall cancelled (UAC declined)".to_string()
                    }
                    service::ElevatedLaunchError::TimedOut => {
                        "Elevated service uninstaller timed out".to_string()
                    }
                    service::ElevatedLaunchError::Failed(detail) => {
                        format!("Could not launch elevated uninstaller: {detail}")
                    }
                };
                let _ = weak.update(cx, |this, cx| {
                    this.service_busy = None;
                    this.show_toast(msg, true, cx);
                });
                return;
            }

            let deadline = Instant::now() + Duration::from_secs(25);
            while Instant::now() < deadline {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let st = cx
                    .background_executor()
                    .spawn(async { service::query_service_state() })
                    .await;
                if st == ServiceState::NotInstalled {
                    let _ = weak.update(cx, |this, cx| {
                        this.service_busy = None;
                        this.service_state = ServiceState::NotInstalled;
                        this.backend = HostBackend::RemoteIpc { unreachable: true };
                        this.snapshot.clients.clear();
                        this.update_tray_tooltip();
                        this.show_toast("SYSTEM service uninstalled", false, cx);
                    });
                    return;
                }
            }
            let st = cx
                .background_executor()
                .spawn(async { service::query_service_state() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.service_busy = None;
                this.service_state = st;
                cx.notify();
            });
        })
        .detach();
    }

    fn open_transfers_folder(&mut self, cx: &mut Context<Self>) {
        let dir = PathBuf::from(&self.snapshot.transfers_dir);
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    if let Err(err) = std::fs::create_dir_all(&dir) {
                        return Err(format!("Could not create transfers folder: {err}"));
                    }
                    tray::open_directory_sync(&dir)
                })
                .await;
            if let Err(err) = res {
                let _ = weak.update(cx, |this, cx| {
                    this.show_toast(err, true, cx);
                });
            }
        })
        .detach();
    }

    fn open_host_log(&mut self, cx: &mut Context<Self>) {
        if self.log_opening || self.log_clearing {
            return;
        }
        self.log_opening = true;

        let log_path = PathBuf::from(&self.snapshot.log_path);
        let is_remote = self.backend.is_remote();
        let weak = cx.entity().downgrade();

        cx.spawn(async move |_, cx| {
            let (res, observed_svc_state): (Result<Option<String>, String>, Option<ServiceState>) =
                cx.background_executor()
                    .spawn(async move {
                        if is_remote {
                            // In SYSTEM service mode, always prefer local IPC `ReadLog` -> user-private
                            // atomic snapshot first (even if the Host Card itself is elevated), because
                            // Windows 11 Packaged Notepad and unelevated editors run outside the elevated
                            // token and hit Access Denied on ACL-locked `%ProgramData%\VersyxDesk-Host`.
                            match ipc::send_ipc_request(&IpcRequest::ReadLog {
                                max_bytes: ipc::DEFAULT_LOG_IPC_READ_BYTES,
                            }) {
                                Ok(IpcResponse::Log {
                                    content,
                                    path,
                                    truncated,
                                }) => {
                                    let res = write_service_log_snapshot(&path, &content, truncated)
                                        .and_then(|snap_path| {
                                            tray::open_log_file_sync(&snap_path)?;
                                            Ok(Some("Opened SYSTEM host log snapshot".to_string()))
                                        });
                                    return (res, Some(ServiceState::Running));
                                }
                                Ok(IpcResponse::Error { message }) => {
                                    return (Err(message), Some(ServiceState::Running));
                                }
                                Ok(IpcResponse::State { .. }
                                | IpcResponse::PairingLink { .. }) => {
                                    return (
                                        Err("Unexpected service response reading host log"
                                            .to_string()),
                                        Some(ServiceState::Running),
                                    );
                                }
                                Err(_) => {
                                    // IPC failed (e.g., service stopped or older service binary without
                                    // `ReadLog`): query live SCM state and fall back to reading the log
                                    // directly if permitted (copying to an owner-readable atomic snapshot
                                    // so Windows 11 Packaged Notepad still succeeds when the Host Card is
                                    // elevated and the service is stopped).
                                    let svc_state = service::query_service_state();
                                    if !log_path.as_os_str().is_empty() {
                                        match std::fs::File::open(&log_path) {
                                            Ok(f) => {
                                                drop(f);
                                                let res = snapshot_direct_service_log(&log_path)
                                                    .and_then(|snap_path| {
                                                        tray::open_log_file_sync(&snap_path)?;
                                                        Ok(Some(
                                                            "Opened SYSTEM host log snapshot"
                                                                .to_string(),
                                                        ))
                                                    })
                                                    .or_else(|_| {
                                                        tray::open_log_file_sync(&log_path)
                                                            .map(|()| None)
                                                    });
                                                return (res, Some(svc_state));
                                            }
                                            Err(open_err) => {
                                                return (
                                                    Err(classify_remote_log_open_error(
                                                        svc_state, &open_err,
                                                    )),
                                                    Some(svc_state),
                                                );
                                            }
                                        }
                                    }
                                    let msg = if matches!(
                                        svc_state,
                                        ServiceState::Stopped
                                            | ServiceState::StopPending
                                            | ServiceState::NotInstalled
                                    ) {
                                        "Host service stopped — log requires Administrator access"
                                            .to_string()
                                    } else if svc_state == ServiceState::StartPending {
                                        "Host service is starting — try again shortly".to_string()
                                    } else {
                                        "Host log path is unavailable".to_string()
                                    };
                                    return (Err(msg), Some(svc_state));
                                }
                            }
                        }

                        if log_path.as_os_str().is_empty() {
                            return (Err("Host log path is unavailable".to_string()), None);
                        }

                        let res = match std::fs::File::open(&log_path) {
                            Ok(f) => {
                                drop(f);
                                tray::open_log_file_sync(&log_path).map(|()| None)
                            }
                            Err(open_err) if open_err.kind() == std::io::ErrorKind::NotFound => {
                                if let Some(parent) = log_path.parent()
                                    && !parent.as_os_str().is_empty()
                                {
                                    let _ = std::fs::create_dir_all(parent);
                                }
                                std::fs::OpenOptions::new()
                                    .create(true)
                                    .append(true)
                                    .open(&log_path)
                                    .map_err(|e| format!("Could not create host log: {e}"))
                                    .and_then(|f| {
                                        drop(f);
                                        tray::open_log_file_sync(&log_path).map(|()| None)
                                    })
                            }
                            Err(open_err) => Err(format!("Could not open host log: {open_err}")),
                        };
                        (res, None)
                    })
                    .await;

            let _ = weak.update(cx, |this, cx| {
                this.log_opening = false;
                let mut state_updated = false;
                if let Some(st) = observed_svc_state {
                    if this.service_state != st {
                        this.service_state = st;
                        state_updated = true;
                    }
                    if this.backend.is_remote() {
                        if st != ServiceState::Running && !this.backend.is_unreachable() {
                            this.backend = HostBackend::RemoteIpc { unreachable: true };
                            this.snapshot.clients.clear();
                            this.update_tray_tooltip();
                            state_updated = true;
                        } else if st == ServiceState::Running && this.backend.is_unreachable() {
                            this.refresh_remote_now(cx);
                        }
                    }
                }
                match res {
                    Ok(Some(msg)) => this.show_toast(msg, false, cx),
                    Ok(None) => {
                        if state_updated {
                            cx.notify();
                        }
                    }
                    Err(err) => this.show_toast(err, true, cx),
                }
            });
        })
        .detach();
    }

    fn open_licenses_file(&mut self, cx: &mut Context<Self>) {
        if self.licenses_opening {
            return;
        }
        self.licenses_opening = true;
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res: Result<String, String> = cx
                .background_executor()
                .spawn(async move {
                    let base_dir = tray::normalize_shell_path(&resolve_service_log_snapshot_dir());
                    let path = versyxdesk_core::licenses::export_licenses_bundle_atomic(Some(
                        &base_dir,
                    ))?;
                    tray::open_log_file_sync(&path)?;
                    Ok("Opened VersyxDesk open-source licenses".to_string())
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.licenses_opening = false;
                match res {
                    Ok(msg) => this.show_toast(msg, false, cx),
                    Err(err) => this.show_toast(err, true, cx),
                }
            });
        })
        .detach();
    }

    fn handle_clear_host_log_click(&mut self, cx: &mut Context<Self>) {
        if self.log_clearing || self.log_opening {
            return;
        }
        if self.backend.is_unreachable() {
            self.clear_log_armed_until = None;
            self.show_toast("Host service unavailable", true, cx);
            return;
        }
        let now = Instant::now();
        if !self
            .clear_log_armed_until
            .is_some_and(|expires_at| now < expires_at)
        {
            self.clear_log_armed_until = Some(now + Duration::from_secs(4));
            self.tick_wake.notify_one();
            cx.notify();
            return;
        }

        self.clear_log_armed_until = None;
        self.log_clearing = true;
        cx.notify();

        let weak = cx.entity().downgrade();
        match &self.backend {
            HostBackend::Local(shared) => {
                let shared_bg = shared.clone();
                cx.spawn(async move |_, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            shared_bg.clear_host_log()?;
                            remove_stale_service_log_snapshot();
                            Ok::<(), String>(())
                        })
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        this.log_clearing = false;
                        match res {
                            Ok(()) => this.show_toast("Cleared host log", false, cx),
                            Err(err) => {
                                tracing::warn!("Failed clearing host log: {err}");
                                this.show_toast(format!("Failed clearing host log: {err}"), true, cx);
                            }
                        }
                    });
                })
                .detach();
            }
            HostBackend::RemoteIpc { .. } => {
                cx.spawn(async move |_, cx| {
                    let (res, observed_svc_state): (
                        Result<(HostSnapshot, String), String>,
                        Option<ServiceState>,
                    ) = cx
                        .background_executor()
                        .spawn(async move {
                            let outcome = match ipc::send_ipc_request(&IpcRequest::ClearLog) {
                                Ok(IpcResponse::State { snapshot, message }) => {
                                    remove_stale_service_log_snapshot();
                                    Ok((*snapshot, message.unwrap_or_else(|| "Cleared host log".into())))
                                }
                                Ok(IpcResponse::Error { message }) => {
                                    if message.contains("unknown variant") {
                                        Err("Update the SYSTEM service to clear the host log".into())
                                    } else {
                                        Err(message)
                                    }
                                }
                                Ok(IpcResponse::Log { .. } | IpcResponse::PairingLink { .. }) => {
                                    Err("Unexpected service response clearing host log".into())
                                }
                                Err(err) => {
                                    let svc_state = service::query_service_state();
                                    let msg = if matches!(
                                        svc_state,
                                        ServiceState::Stopped
                                            | ServiceState::StopPending
                                            | ServiceState::NotInstalled
                                    ) {
                                        "Host service stopped — start service to clear host log".into()
                                    } else if err.contains("unknown variant") {
                                        "Update the SYSTEM service to clear the host log".into()
                                    } else {
                                        format!("Could not clear host log: {err}")
                                    };
                                    return (Err(msg), Some(svc_state));
                                }
                            };
                            (outcome, Some(ServiceState::Running))
                        })
                        .await;

                    let _ = weak.update(cx, |this, cx| {
                        this.log_clearing = false;
                        if let Some(st) = observed_svc_state {
                            this.service_state = st;
                            if st != ServiceState::Running && !this.backend.is_unreachable() {
                                this.backend = HostBackend::RemoteIpc { unreachable: true };
                                this.snapshot.clients.clear();
                                this.update_tray_tooltip();
                            }
                        }
                        match res {
                            Ok((snap, msg)) => {
                                this.snapshot = snap;
                                this.snapshot_at = Instant::now();
                                this.show_toast(msg, false, cx);
                            }
                            Err(err) => this.show_toast(err, true, cx),
                        }
                    });
                })
                .detach();
            }
        }
    }

    // ==================== Host Update Lifecycle ====================

    pub(crate) fn is_service_mode(&self) -> bool {
        self.snapshot.running_as_service || self.backend.is_remote()
    }

    pub(crate) fn is_service_reachable(&self) -> bool {
        self.is_service_mode() && !self.backend.is_unreachable()
    }

    pub(crate) fn is_installing_update(&self) -> bool {
        matches!(self.update_state, HostUpdateState::Installing { .. })
    }

    pub(crate) fn service_version_mismatch(&self) -> Option<ServiceVersionMismatch> {
        update_ui::detect_service_version_mismatch(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn service_lacks_audio_ipc(&self) -> bool {
        update_ui::service_lacks_audio_ipc(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn service_lacks_ui_automation_ipc(&self) -> bool {
        update_ui::service_lacks_ui_automation_ipc(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn service_lacks_m4_ipc(&self) -> bool {
        update_ui::service_lacks_m4_ipc(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn service_lacks_m8_power_ipc(&self) -> bool {
        update_ui::service_lacks_m8_power_ipc(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn service_lacks_m8_audit_ipc(&self) -> bool {
        update_ui::service_lacks_m8_audit_ipc(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn service_lacks_m9_ipc(&self) -> bool {
        update_ui::service_lacks_m9_ipc(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn service_lacks_m10_access_ipc(&self) -> bool {
        update_ui::service_lacks_m10_access_ipc(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn service_lacks_attended_support_ipc(&self) -> bool {
        update_ui::service_lacks_attended_support_ipc(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn service_lacks_m15_ipc(&self) -> bool {
        update_ui::service_lacks_m15_ipc(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn service_lacks_m16_ipc(&self) -> bool {
        update_ui::service_lacks_m16_ipc(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn service_lacks_m21_ipc(&self) -> bool {
        update_ui::service_lacks_m21_ipc(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn effective_version(&self) -> String {
        update_ui::effective_current_version(
            self.backend.is_remote(),
            !self.backend.is_unreachable(),
            &self.snapshot.host_version,
            env!("CARGO_PKG_VERSION"),
        )
    }

    pub(crate) fn has_visible_update_indicator(&self) -> bool {
        match &self.update_state {
            HostUpdateState::Available { release } => {
                !self.update_prefs.is_version_skipped(&release.version)
            }
            HostUpdateState::ReadyToInstall { .. } => true,
            _ => false,
        }
    }

    fn sync_tray_update_status(&self) {
        let ver = match &self.update_state {
            HostUpdateState::Available { release }
                if !self.update_prefs.is_version_skipped(&release.version) =>
            {
                Some(release.version.clone())
            }
            HostUpdateState::ReadyToInstall { release, .. } => Some(release.version.clone()),
            _ => None,
        };
        self.tray.set_available_update_version(ver);
    }

    fn persist_update_prefs_async(&mut self, cx: &mut Context<Self>) {
        self.prefs_save_gen = self.prefs_save_gen.wrapping_add(1);
        let save_gen = self.prefs_save_gen;
        let prefs = self.update_prefs.clone();
        let path = update_ui::ui_prefs_path_for(&self.launch_ctx.data_dir);
        let lock = self.prefs_save_lock.clone();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .spawn(async move {
                    let Ok(mut last_gen) = lock.lock() else {
                        return;
                    };
                    if save_gen < *last_gen {
                        return;
                    }
                    if let Err(err) = update_ui::save_update_prefs_to(&path, &prefs) {
                        tracing::warn!("Failed saving Host Card UI preferences: {err}");
                    } else {
                        *last_gen = save_gen;
                    }
                })
                .await;
        })
        .detach();
    }

    fn refresh_install_eligibility_async(&self, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (eligibility, running_from_install_exe) = cx
                .background_executor()
                .spawn(async move {
                    let elig = updater::current_install_eligibility();
                    let install_exe = service::service_install_exe_path();
                    let from_install = std::env::current_exe()
                        .ok()
                        .is_some_and(|cur| update_ui::paths_refer_to_same_file(&cur, &install_exe));
                    (elig, from_install)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                let mut changed = false;
                if this.install_eligibility.as_ref() != Some(&eligibility) {
                    this.install_eligibility = Some(eligibility);
                    changed = true;
                }
                if this.running_from_install_exe != Some(running_from_install_exe) {
                    this.running_from_install_exe = Some(running_from_install_exe);
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn open_update_overlay(&mut self, cx: &mut Context<Self>) {
        self.dismiss_footer_menu();
        self.update_overlay_open = true;
        self.refresh_install_eligibility_async(cx);

        let should_check = match &self.update_state {
            HostUpdateState::Checking
            | HostUpdateState::Downloading { .. }
            | HostUpdateState::ReadyToInstall { .. }
            | HostUpdateState::Installing { .. } => false,
            HostUpdateState::Available { release } => {
                self.update_prefs.is_version_skipped(&release.version)
            }
            HostUpdateState::Idle
            | HostUpdateState::UpToDate { .. }
            | HostUpdateState::Error { .. } => true,
        };

        if should_check {
            self.check_for_updates(true, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn close_update_overlay(&mut self, cx: &mut Context<Self>) {
        if matches!(self.update_state, HostUpdateState::Installing { .. }) {
            return;
        }
        self.update_overlay_open = false;
        cx.notify();
    }

    pub(crate) fn check_for_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        if matches!(
            self.update_state,
            HostUpdateState::Downloading { .. } | HostUpdateState::Installing { .. }
        ) {
            if manual {
                self.update_overlay_open = true;
                cx.notify();
            }
            return;
        }
        if !manual
            && matches!(
                self.update_state,
                HostUpdateState::Checking | HostUpdateState::ReadyToInstall { .. }
            )
        {
            return;
        }

        self.update_check_generation = self.update_check_generation.wrapping_add(1);
        let check_gen = self.update_check_generation;
        if manual {
            self.update_overlay_open = true;
            self.update_state = HostUpdateState::Checking;
            cx.notify();
        } else if matches!(self.update_state, HostUpdateState::Idle) {
            self.update_state = HostUpdateState::Checking;
        }

        let rt = self.tokio_rt.clone();
        let effective_ver = self.effective_version();
        let cached_etag = self.update_etag.clone();
        let cached_release = self.update_cached_release.clone();
        let weak = cx.entity().downgrade();

        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move {
                    updater::check_for_update(
                        UpdateTarget::Host,
                        &effective_ver,
                        cached_etag.as_deref(),
                        cached_release.as_ref(),
                    )
                    .await
                })
                .await
                .unwrap_or_else(|e| Err(format!("Update check task failed: {e}")));

            let _ = weak.update(cx, |this, cx| {
                if this.update_check_generation != check_gen {
                    return;
                }
                if matches!(
                    this.update_state,
                    HostUpdateState::Downloading { .. }
                        | HostUpdateState::ReadyToInstall { .. }
                        | HostUpdateState::Installing { .. }
                ) {
                    return;
                }
                match res {
                    Ok(check_res) => {
                        this.update_etag = check_res.etag;
                        match check_res.outcome {
                            UpdateCheckOutcome::UpToDate { latest_version, .. } => {
                                this.update_cached_release = None;
                                this.update_state = HostUpdateState::UpToDate { latest_version };
                            }
                            UpdateCheckOutcome::UpdateAvailable(release) => {
                                this.update_cached_release = Some(release.clone());
                                this.update_state = HostUpdateState::Available { release };
                            }
                        }
                        this.sync_tray_update_status();
                        cx.notify();
                    }
                    Err(err) => {
                        if manual || this.update_overlay_open {
                            this.update_state = HostUpdateState::Error {
                                message: err,
                                release: None,
                            };
                        } else {
                            tracing::debug!("Silent Host update check failed: {err}");
                            if matches!(this.update_state, HostUpdateState::Checking) {
                                this.update_state = HostUpdateState::Idle;
                            }
                        }
                        this.sync_tray_update_status();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn start_update_download(&mut self, save_only: bool, cx: &mut Context<Self>) {
        let release = match &self.update_state {
            HostUpdateState::Available { release } => release.clone(),
            HostUpdateState::Error {
                release: Some(release),
                ..
            } => release.clone(),
            _ => match self.update_cached_release.clone() {
                Some(r) => r,
                None => return,
            },
        };

        if self.update_prefs.is_version_skipped(&release.version) {
            self.update_prefs.set_skipped_version(None);
            self.persist_update_prefs_async(cx);
        }

        if let HostBackend::Local(ref shared) = self.backend
            && shared.remote_update_in_progress.load(Ordering::Acquire)
        {
            self.show_toast("A remote host update is already in progress", true, cx);
            return;
        }

        if let Some(prev_abort) = self.update_download_abort.take() {
            prev_abort.abort();
        }
        // Invalidate any in-flight background check so it cannot overwrite state after Cancel/Error.
        self.update_check_generation = self.update_check_generation.wrapping_add(1);
        self.update_download_generation = self.update_download_generation.wrapping_add(1);
        let dl_gen = self.update_download_generation;

        let initial_progress = DownloadProgress {
            downloaded_bytes: 0,
            total_bytes: (release.asset_size > 0).then_some(release.asset_size),
            stage: DownloadStage::FetchingChecksums,
        };
        self.update_state = HostUpdateState::Downloading {
            release: release.clone(),
            progress: initial_progress,
            save_only,
        };
        self.sync_tray_update_status();
        cx.notify();

        let (progress_tx, mut progress_rx) = tokio::sync::watch::channel(initial_progress);
        let rt = self.tokio_rt.clone();
        let release_for_dl = release.clone();
        let staging_data_dir = update_ui::resolve_user_data_dir(&self.launch_ctx.data_dir);
        let join_handle = rt.spawn(async move {
            updater::download_and_verify_update_in_dir(
                &release_for_dl,
                UpdateTarget::Host,
                &staging_data_dir,
                move |p| {
                    progress_tx.send_replace(p);
                },
            )
            .await
        });
        self.update_download_abort = Some(join_handle.abort_handle());

        let weak_prog = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            while progress_rx.changed().await.is_ok() {
                let next = *progress_rx.borrow_and_update();
                let keep_going = weak_prog
                    .update(cx, |this, cx| {
                        if this.update_download_generation != dl_gen {
                            return false;
                        }
                        if let HostUpdateState::Downloading { progress, .. } =
                            &mut this.update_state
                        {
                            *progress = next;
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();

        let weak_done = cx.entity().downgrade();
        let release_for_done = release;
        cx.spawn(async move |_, cx| {
            let res = join_handle.await;
            let _ = weak_done.update(cx, |this, cx| {
                if this.update_download_generation != dl_gen {
                    return;
                }
                this.update_download_abort = None;
                match res {
                    Ok(Ok(staged)) => {
                        this.update_state = HostUpdateState::ReadyToInstall {
                            release: release_for_done,
                            staged,
                        };
                    }
                    Ok(Err(err)) => {
                        this.update_state = HostUpdateState::Error {
                            message: err,
                            release: Some(release_for_done),
                        };
                    }
                    Err(join_err) if join_err.is_cancelled() => {}
                    Err(join_err) => {
                        this.update_state = HostUpdateState::Error {
                            message: format!("Update download task failed: {join_err}"),
                            release: Some(release_for_done),
                        };
                    }
                }
                this.sync_tray_update_status();
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn cancel_update_download(&mut self, cx: &mut Context<Self>) {
        self.update_download_generation = self.update_download_generation.wrapping_add(1);
        if let Some(abort) = self.update_download_abort.take() {
            abort.abort();
        }
        let release = match &self.update_state {
            HostUpdateState::Downloading { release, .. } => Some(release.clone()),
            _ => self.update_cached_release.clone(),
        };
        if let Some(release) = release {
            self.update_state = HostUpdateState::Available { release };
        } else {
            self.update_state = HostUpdateState::Idle;
        }
        self.sync_tray_update_status();
        cx.notify();
    }

    pub(crate) fn retry_from_update_error(&mut self, cx: &mut Context<Self>) {
        let failed_release = match &self.update_state {
            HostUpdateState::Error { release, .. } => release.clone(),
            _ => None,
        };
        if let Some(ref rel) = failed_release {
            let mode = update_ui::resolve_install_mode(
                self.is_service_mode(),
                self.is_service_reachable(),
                &self.snapshot.host_version,
                Some(rel.version.as_str()),
                self.running_from_install_exe,
                self.install_eligibility.as_ref(),
            );
            if mode == HostInstallMode::ServiceCardRelaunchOnly {
                self.relaunch_installed_card(cx);
                return;
            }
            let save_only = mode == HostInstallMode::SaveOnly;
            self.start_update_download(save_only, cx);
        } else {
            self.check_for_updates(true, cx);
        }
    }

    /// Relaunches the already-updated `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe` binary
    /// directly without re-downloading when the `SYSTEM` service was updated externally while this
    /// Host Card remained open.
    pub(crate) fn relaunch_installed_card(&mut self, cx: &mut Context<Self>) {
        if self.service_busy.is_some() || self.is_installing_update() {
            return;
        }
        let release = match &self.update_state {
            HostUpdateState::Available { release }
            | HostUpdateState::ReadyToInstall { release, .. } => release.clone(),
            HostUpdateState::Error {
                release: Some(release),
                ..
            } => release.clone(),
            _ => match self.update_cached_release.clone() {
                Some(r) => r,
                None => return,
            },
        };

        self.update_state = HostUpdateState::Installing {
            release: release.clone(),
            stage_label: "Restarting Host Card…".to_string(),
        };
        self.sync_tray_update_status();
        cx.notify();

        let relaunch_args = update_ui::build_relaunch_args(
            &self.launch_ctx.relaunch_args,
            self.hidden_in_tray.load(Ordering::Relaxed),
        );
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let install_exe = service::service_install_exe_path();
                    updater::relaunch_executable_after_update(&install_exe, &relaunch_args)
                })
                .await;

            let _ = weak.update(cx, |this, cx| match res {
                Ok(()) => {
                    this.quitting.store(true, Ordering::SeqCst);
                    this.tray.shutdown();
                    cx.quit();
                }
                Err(err) => {
                    this.update_state = HostUpdateState::Error {
                        message: format!("Failed restarting Host Card: {err}"),
                        release: Some(release),
                    };
                    this.sync_tray_update_status();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn skip_available_update(&mut self, cx: &mut Context<Self>) {
        let version = match &self.update_state {
            HostUpdateState::Available { release }
            | HostUpdateState::ReadyToInstall { release, .. } => release.version.clone(),
            _ => return,
        };
        self.update_prefs.set_skipped_version(Some(version.clone()));
        self.persist_update_prefs_async(cx);
        self.update_overlay_open = false;
        self.sync_tray_update_status();
        self.show_toast(
            format!("Skipped v{version} — check again anytime from Help or version"),
            false,
            cx,
        );
    }

    pub(crate) fn toggle_check_on_launch(&mut self, cx: &mut Context<Self>) {
        self.update_prefs.check_on_launch = !self.update_prefs.check_on_launch;
        self.persist_update_prefs_async(cx);
        cx.notify();
    }

    pub(crate) fn save_verified_update_as(&mut self, cx: &mut Context<Self>) {
        let HostUpdateState::ReadyToInstall { release, staged } = &self.update_state else {
            return;
        };
        let staged = staged.clone();
        let default_name = format!("VersyxDesk-Host-v{}.exe", release.version);
        let default_dir = std::env::var_os("USERPROFILE")
            .map(|p| {
                let base = PathBuf::from(p);
                let downloads = base.join("Downloads");
                if downloads.is_dir() {
                    downloads
                } else {
                    base.join("Desktop")
                }
            })
            .filter(|p| p.is_dir())
            .unwrap_or_default();

        let prompt_rx = cx.prompt_for_new_path(&default_dir, Some(&default_name));
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(dest_path))) = prompt_rx.await else {
                return;
            };
            let copy_dest = dest_path.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    updater::copy_verified_update_to_destination(&staged, &copy_dest)
                })
                .await;
            let _ = weak.update(cx, |this, cx| match res {
                Ok(()) => this.show_toast(
                    format!("Saved verified EXE to {}", dest_path.display()),
                    false,
                    cx,
                ),
                Err(err) => this.show_toast(err, true, cx),
            });
        })
        .detach();
    }

    pub(crate) fn install_staged_update(&mut self, cx: &mut Context<Self>) {
        if self.service_busy.is_some() {
            self.show_toast("Wait for the active service operation to finish", true, cx);
            return;
        }
        let HostUpdateState::ReadyToInstall { release, staged } = &self.update_state else {
            return;
        };
        let release = release.clone();
        let staged = staged.clone();

        if self.is_service_mode() {
            // If the SYSTEM service is already at or above `release.version` (only the Host Card
            // binary is behind), skip `--update-service` to avoid anti-downgrade `INVALID_REQUEST`
            // and update only the Host Card cleanly without UAC.
            if update_ui::service_already_at_or_above(
                true,
                self.is_service_reachable(),
                &self.snapshot.host_version,
                &release.version,
            ) {
                self.update_state = HostUpdateState::Installing {
                    release: release.clone(),
                    stage_label: "Updating Host Card…".to_string(),
                };
                self.sync_tray_update_status();
                cx.notify();

                let relaunch_args = update_ui::build_relaunch_args(
                    &self.launch_ctx.relaunch_args,
                    self.hidden_in_tray.load(Ordering::Relaxed),
                );
                let staged_for_swap = staged.clone();
                let weak = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    let card_res: Result<ServicePostUpdateOutcome, String> = cx
                        .background_executor()
                        .spawn(async move {
                            let install_exe = service::service_install_exe_path();
                            let current_exe = std::env::current_exe().map_err(|e| {
                                format!("Failed resolving current executable path: {e}")
                            })?;
                            if update_ui::paths_refer_to_same_file(&current_exe, &install_exe) {
                                updater::relaunch_executable_after_update(
                                    &install_exe,
                                    &relaunch_args,
                                )?;
                                return Ok(ServicePostUpdateOutcome::QuitAfterRelaunch);
                            }
                            let elig = updater::check_install_eligibility(&current_exe);
                            if elig.is_supported() {
                                updater::apply_staged_update_and_relaunch_with_args(
                                    &staged_for_swap,
                                    &relaunch_args,
                                )?;
                                Ok(ServicePostUpdateOutcome::QuitAfterRelaunch)
                            } else {
                                Ok(ServicePostUpdateOutcome::StayOpenSaveOnly(elig))
                            }
                        })
                        .await;

                    let _ = weak.update(cx, |this, cx| match card_res {
                        Ok(ServicePostUpdateOutcome::QuitAfterRelaunch) => {
                            this.quitting.store(true, Ordering::SeqCst);
                            this.tray.shutdown();
                            cx.quit();
                        }
                        Ok(ServicePostUpdateOutcome::StayOpenSaveOnly(elig)) => {
                            this.install_eligibility = Some(elig);
                            this.running_from_install_exe = Some(false);
                            this.update_state = HostUpdateState::ReadyToInstall { release, staged };
                            this.sync_tray_update_status();
                            this.show_toast(
                                "In-place Host Card swap unavailable here — save the verified EXE instead",
                                true,
                                cx,
                            );
                        }
                        Ok(ServicePostUpdateOutcome::StayOpenUpdated) => {
                            this.update_cached_release = None;
                            this.update_state = HostUpdateState::UpToDate {
                                latest_version: Some(release.version.clone()),
                            };
                            this.update_overlay_open = false;
                            this.sync_tray_update_status();
                            this.refresh_remote_now(cx);
                        }
                        Err(err) => {
                            this.update_state = HostUpdateState::Error {
                                message: format!("Host Card update failed: {err}"),
                                release: Some(release),
                            };
                            this.sync_tray_update_status();
                            cx.notify();
                        }
                    });
                })
                .detach();
                return;
            }

            let args = match service::format_update_service_args(
                &release.version,
                &staged.staged_path,
                &staged.sha256_hex,
            ) {
                Ok(a) => a,
                Err(err) => {
                    self.update_state = HostUpdateState::Error {
                        message: err,
                        release: Some(release),
                    };
                    self.sync_tray_update_status();
                    cx.notify();
                    return;
                }
            };

            let snapshot_host_version = self.snapshot.host_version.clone();
            self.update_state = HostUpdateState::Installing {
                release: release.clone(),
                stage_label: "Approve UAC prompt to update SYSTEM service…".to_string(),
            };
            self.sync_tray_update_status();
            cx.notify();

            let weak = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                let elevated_res = cx
                    .background_executor()
                    .spawn(async move {
                        let install_exe = service::service_install_exe_path();
                        let current_exe = std::env::current_exe().map_err(|e| {
                            service::ElevatedLaunchError::Failed(format!(
                                "Failed resolving current executable path: {e}"
                            ))
                        })?;
                        let running_from_install_exe =
                            update_ui::paths_refer_to_same_file(&current_exe, &install_exe);
                        let elevated_exe = update_ui::select_elevated_service_updater_exe(
                            &install_exe,
                            install_exe.is_file(),
                            &snapshot_host_version,
                            &current_exe,
                        );
                        let code = service::launch_elevated_exe_and_wait_sync(
                            &elevated_exe,
                            args,
                            Duration::from_secs(90),
                        )?;
                        Ok::<_, service::ElevatedLaunchError>((
                            code,
                            install_exe,
                            current_exe,
                            running_from_install_exe,
                        ))
                    })
                    .await;

                match elevated_res {
                    Err(service::ElevatedLaunchError::Cancelled) => {
                        let _ = weak.update(cx, |this, cx| {
                            this.update_state = HostUpdateState::ReadyToInstall { release, staged };
                            this.sync_tray_update_status();
                            this.show_toast(
                                "Service update cancelled (UAC declined)",
                                true,
                                cx,
                            );
                        });
                    }
                    Err(service::ElevatedLaunchError::TimedOut) => {
                        let _ = weak.update(cx, |this, cx| {
                            this.update_state = HostUpdateState::Error {
                                message: "Elevated service updater timed out waiting for completion"
                                    .to_string(),
                                release: Some(release),
                            };
                            this.sync_tray_update_status();
                            cx.notify();
                        });
                    }
                    Err(service::ElevatedLaunchError::Failed(detail)) => {
                        let _ = weak.update(cx, |this, cx| {
                            this.update_state = HostUpdateState::Error {
                                message: detail,
                                release: Some(release),
                            };
                            this.sync_tray_update_status();
                            cx.notify();
                        });
                    }
                    Ok((
                        service::update_exit::SUCCESS,
                        install_exe,
                        current_exe,
                        running_from_install_exe,
                    )) => {
                        let Ok(relaunch_args) = weak.update(cx, |this, cx| {
                            this.update_state = HostUpdateState::Installing {
                                release: release.clone(),
                                stage_label: "Finalizing updated Host Card…".to_string(),
                            };
                            cx.notify();
                            update_ui::build_relaunch_args(
                                &this.launch_ctx.relaunch_args,
                                this.hidden_in_tray.load(Ordering::Relaxed),
                            )
                        }) else {
                            return;
                        };

                        let post_res: Result<ServicePostUpdateOutcome, String> = cx
                            .background_executor()
                            .spawn(async move {
                                if running_from_install_exe {
                                    updater::relaunch_executable_after_update(
                                        &install_exe,
                                        &relaunch_args,
                                    )?;
                                    Ok(ServicePostUpdateOutcome::QuitAfterRelaunch)
                                } else if updater::check_install_eligibility(&current_exe)
                                    .is_supported()
                                {
                                    updater::apply_staged_update_and_relaunch_with_args(
                                        &staged,
                                        &relaunch_args,
                                    )?;
                                    Ok(ServicePostUpdateOutcome::QuitAfterRelaunch)
                                } else {
                                    Ok(ServicePostUpdateOutcome::StayOpenUpdated)
                                }
                            })
                            .await;

                        let _ = weak.update(cx, |this, cx| match post_res {
                            Ok(ServicePostUpdateOutcome::QuitAfterRelaunch) => {
                                this.quitting.store(true, Ordering::SeqCst);
                                this.tray.shutdown();
                                cx.quit();
                            }
                            Ok(
                                ServicePostUpdateOutcome::StayOpenUpdated
                                | ServicePostUpdateOutcome::StayOpenSaveOnly(_),
                            ) => {
                                this.update_cached_release = None;
                                this.update_state = HostUpdateState::UpToDate {
                                    latest_version: Some(release.version.clone()),
                                };
                                this.update_overlay_open = false;
                                this.sync_tray_update_status();
                                this.refresh_remote_now(cx);
                                this.show_toast(
                                    format!("SYSTEM service updated to v{}", release.version),
                                    false,
                                    cx,
                                );
                            }
                            Err(err) => {
                                this.update_cached_release = None;
                                this.refresh_remote_now(cx);
                                this.update_state = HostUpdateState::Error {
                                    message: format!(
                                        "SYSTEM service updated to v{}, but Host Card restart failed: {err}",
                                        release.version
                                    ),
                                    release: None,
                                };
                                this.sync_tray_update_status();
                                cx.notify();
                            }
                        });
                    }
                    Ok((code, ..)) => {
                        let _ = weak.update(cx, |this, cx| {
                            this.update_state = HostUpdateState::Error {
                                message: service::update_exit::describe(code).to_string(),
                                release: Some(release),
                            };
                            this.sync_tray_update_status();
                            cx.notify();
                        });
                    }
                }
            })
            .detach();
            return;
        }

        // Standalone Mode (`HostBackend::Local`)
        let HostBackend::Local(shared) = &self.backend else {
            return;
        };
        let shared = shared.clone();
        let Some(mut update_guard) =
            crate::RemoteUpdateInFlightGuard::try_acquire(shared.remote_update_in_progress.clone())
        else {
            self.show_toast("A remote host update is already in progress", true, cx);
            return;
        };

        self.update_state = HostUpdateState::Installing {
            release: release.clone(),
            stage_label: "Verifying staged package…".to_string(),
        };
        self.sync_tray_update_status();
        cx.notify();

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let preflight_staged = staged.clone();
            let preflight_res = cx
                .background_executor()
                .spawn(async move { updater::preflight_staged_update(&preflight_staged) })
                .await;
            if let Err(err) = preflight_res {
                let _ = weak.update(cx, |this, cx| {
                    this.update_state = HostUpdateState::Error {
                        message: err,
                        release: Some(release),
                    };
                    this.sync_tray_update_status();
                    cx.notify();
                });
                return;
            }

            let Ok(relaunch_args) = weak.update(cx, |this, cx| {
                this.update_state = HostUpdateState::Installing {
                    release: release.clone(),
                    stage_label: "Replacing executable and restarting…".to_string(),
                };
                cx.notify();
                update_ui::build_relaunch_args(
                    &this.launch_ctx.relaunch_args,
                    this.hidden_in_tray.load(Ordering::Relaxed),
                )
            }) else {
                return;
            };

            let swap_res = cx
                .background_executor()
                .spawn(async move {
                    updater::apply_staged_update_and_relaunch_with_args(&staged, &relaunch_args)
                })
                .await;

            let _ = weak.update(cx, |this, cx| match swap_res {
                Ok(()) => {
                    // Only shut down the live TCP server & clipboard thread once the replacement
                    // EXE has already been swapped and spawned (the new process waits for our PID
                    // via `--post-update-wait-pid` before binding the port).
                    update_guard.disarm();
                    shared.request_shutdown();
                    this.quitting.store(true, Ordering::SeqCst);
                    this.tray.shutdown();
                    cx.quit();
                }
                Err(err) => {
                    this.update_state = HostUpdateState::Error {
                        message: err,
                        release: Some(release),
                    };
                    this.sync_tray_update_status();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn handle_tray_action(&mut self, action: TrayAction, cx: &mut Context<Self>) {
        match action {
            TrayAction::WindowRestored => self.on_restored_from_tray(cx),
            TrayAction::OpenUpdates => self.open_update_overlay(cx),
            TrayAction::CopyPairingLink => self.copy_pairing_link(cx),
            TrayAction::CopyAddress => {
                let addr = self.snapshot.connect_address();
                self.copy_field(CopiedField::Address, addr, "host address", cx);
            }
            TrayAction::CopyToken => {
                let tok = self.snapshot.access_token.clone();
                self.copy_field(CopiedField::Token, tok, "access token", cx);
            }
            TrayAction::OpenTransfers => self.open_transfers_folder(cx),
            TrayAction::DisconnectAll => self.disconnect_all(cx),
            TrayAction::Quit => self.quit_or_close_card(cx),
        }
    }

    fn tick_timers(&mut self, cx: &mut Context<Self>) {
        if let HostBackend::Local(ref shared) = self.backend
            && shared.restart_exit_requested.load(Ordering::Acquire)
        {
            self.quitting.store(true, Ordering::SeqCst);
            self.tray.shutdown();
            cx.quit();
            return;
        }
        let now = Instant::now();
        let mut need_repaint = false;
        if let Some((_, exp)) = self.copied
            && now >= exp
        {
            self.copied = None;
            need_repaint = true;
        }
        if let Some(ref t) = self.toast
            && now >= t.expires_at
        {
            self.toast = None;
            need_repaint = true;
        }
        if let Some(exp) = self.clear_audit_armed_until
            && now >= exp
        {
            self.clear_audit_armed_until = None;
            need_repaint = true;
        }
        if let Some(exp) = self.clear_log_armed_until
            && now >= exp
        {
            self.clear_log_armed_until = None;
            need_repaint = true;
        }
        if let Some((_, exp)) = &self.revoke_armed
            && now >= *exp
        {
            self.revoke_armed = None;
            need_repaint = true;
        }
        if let Some((_, exp)) = &self.copied_scoped_token
            && now >= *exp
        {
            self.copied_scoped_token = None;
            need_repaint = true;
        }
        let has_live_activity = self.active_tab == HostCardTab::Activity
            && !self.backend.is_unreachable()
            && self
                .snapshot
                .recent_sessions
                .iter()
                .any(|e| e.outcome == SessionAuditOutcome::Active);
        let has_live_access_ttl = self.active_tab == HostCardTab::Access
            && !self.backend.is_unreachable()
            && self
                .snapshot
                .scoped_tokens
                .iter()
                .any(|t| t.expires_at.is_some());
        if !self.hidden_in_tray.load(Ordering::Relaxed)
            && (need_repaint
                || !self.snapshot.clients.is_empty()
                || !self.snapshot.pending_knocks.is_empty()
                || has_live_activity
                || has_live_access_ttl)
        {
            cx.notify();
        }
    }
}

impl Render for HostCardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unreachable = self.backend.is_unreachable();
        let is_service = self.is_service_mode();
        let has_update_dot = self.has_visible_update_indicator();
        let on_secure_desktop = self
            .snapshot
            .active_desktop
            .eq_ignore_ascii_case("Winlogon");
        let is_connected = !unreachable && !self.snapshot.clients.is_empty();
        let primary_client: Option<ConnectedClientDto> = if unreachable {
            None
        } else {
            self.snapshot.clients.first().cloned()
        };
        let delta_secs = self.snapshot_at.elapsed().as_secs();

        let connect_addr = self.snapshot.connect_address();
        let token_display = if self.show_token {
            self.snapshot.access_token.clone()
        } else {
            mask_token(&self.snapshot.access_token)
        };
        let short_fp = short_fingerprint(&self.snapshot.cert_fp);

        if self.pending_clear_chat_input {
            self.pending_clear_chat_input = false;
            self.chat_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }

        let allow_input = self.snapshot.allow_input;
        let allow_clipboard = self.snapshot.allow_clipboard;
        let allow_files = self.snapshot.allow_files;
        let allow_audio = self.snapshot.allow_audio;
        let allow_ui_automation = self.snapshot.allow_ui_automation;
        let pause_screen = self.snapshot.pause_screen;

        let copied_addr = matches!(self.copied, Some((CopiedField::Address, _)));
        let copied_tok = matches!(self.copied, Some((CopiedField::Token, _)));
        let copied_fp = matches!(self.copied, Some((CopiedField::Fingerprint, _)));
        let copied_link = matches!(self.copied, Some((CopiedField::PairingLink, _)));

        let display_summary = format_display_summary(&self.snapshot.monitors);
        let inline_banner = update_ui::render_inline_banner(self, cx);
        let compact_y = inline_banner.is_some();
        let sec_py = if compact_y { px(5.) } else { px(6.5) };
        let settings_open = self.open_menu == Some(FooterMenu::Settings);
        let help_open = self.open_menu == Some(FooterMenu::Help);
        let activity_count = self.snapshot.recent_sessions.len();
        let clear_log_armed = self
            .clear_log_armed_until
            .is_some_and(|exp| Instant::now() < exp);
        let clear_log_enabled = !self.backend.is_unreachable() && !self.log_clearing;
        let has_active_audit = self
            .snapshot
            .recent_sessions
            .iter()
            .any(|e| e.outcome == SessionAuditOutcome::Active);

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg_app())
            .font(ui_font_for_locale(self.resolved_language.locale))
            .text_color(text_primary())
            // ==================== 1. CUSTOM DARK NATIVE TITLEBAR ====================
            .child(
                div()
                    .h(px(TITLEBAR_HEIGHT))
                    .w_full()
                    .flex_none()
                    .bg(bg_topbar())
                    .border_b_1()
                    .border_color(border_subtle())
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex_none()
                            .h_full()
                            .pl(px(14.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .window_control_area(WindowControlArea::Drag)
                            .child(render_versyx_mark(18.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(text_white())
                                    .child("VersyxDesk Host"),
                            ),
                    )
                    // Flexible empty drag spacer (WindowControlArea::Drag NEVER wraps interactive buttons)
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .min_w(px(8.))
                            .window_control_area(WindowControlArea::Drag),
                    )
                    // Borderless version shortcut outside WindowControlArea::Drag
                    .child(
                        div()
                            .id("host-version-pill")
                            .flex_none()
                            .mr(px(4.))
                            .h(px(22.))
                            .px(px(6.))
                            .rounded(px(RADIUS_SM))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_update_overlay(cx);
                            }))
                            .when(has_update_dot, |btn| {
                                btn.child(div().size(px(5.5)).rounded_full().bg(live_dot()))
                            })
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if has_update_dot {
                                        live_text()
                                    } else {
                                        text_muted()
                                    })
                                    .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .h_full()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id("host-win-min")
                                    .w(px(36.))
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .window_control_area(WindowControlArea::Min)
                                    .hover(|s| s.bg(bg_white_06()))
                                    .child(
                                        Icon::new(IconName::WindowMinimize)
                                            .size(px(12.))
                                            .text_color(text_secondary()),
                                    ),
                            )
                            .child(
                                div()
                                    .id("host-win-close")
                                    .w(px(40.))
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .window_control_area(WindowControlArea::Close)
                                    .hover(|s| s.bg(rgba(0xc42b1cff)))
                                    .child(
                                        Icon::new(IconName::WindowClose)
                                            .size(px(12.))
                                            .text_color(text_secondary()),
                                    ),
                            ),
                    ),
            )
            // ==================== 1B. COMPACT OVERVIEW / ACCESS / ACTIVITY TAB STRIP ====================
            .child({
                let scoped_count = self.snapshot.scoped_tokens.len();
                div()
                    .flex_none()
                    .w_full()
                    .bg(bg_topbar())
                    .border_b_1()
                    .border_color(border_subtle())
                    .px(px(16.))
                    .py(px(5.))
                    .child(
                        div()
                            .w_full()
                            .h(px(24.))
                            .p(px(2.))
                            .rounded(px(RADIUS_SM))
                            .bg(bg_field())
                            .border_1()
                            .border_color(border_subtle())
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .child({
                                let active = self.active_tab == HostCardTab::Overview;
                                div()
                                    .id("host-tab-overview")
                                    .flex_1()
                                    .h_full()
                                    .rounded(px(RADIUS_XS))
                                    .bg(if active {
                                        bg_elevated()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .when(active, |el| el.border_1().border_color(border_hairline()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active {
                                        text_white()
                                    } else {
                                        text_muted()
                                    })
                                    .hover(|s| {
                                        if active {
                                            s
                                        } else {
                                            s.bg(bg_hover()).text_color(text_primary())
                                        }
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_active_tab(HostCardTab::Overview, cx);
                                    }))
                                    .child("Overview")
                            })
                            .child({
                                let active = self.active_tab == HostCardTab::Chat;
                                let unread = self.snapshot.support_chat_unread;
                                let chat_count = self.snapshot.support_chat_messages.len();
                                div()
                                    .id("host-tab-chat")
                                    .flex_1()
                                    .h_full()
                                    .rounded(px(RADIUS_XS))
                                    .bg(if active {
                                        bg_elevated()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .when(active, |el| el.border_1().border_color(border_hairline()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(4.))
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active {
                                        text_white()
                                    } else {
                                        text_muted()
                                    })
                                    .hover(|s| {
                                        if active {
                                            s
                                        } else {
                                            s.bg(bg_hover()).text_color(text_primary())
                                        }
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_active_tab(HostCardTab::Chat, cx);
                                    }))
                                    .child("Chat")
                                    .when(unread > 0 && !unreachable, |el| {
                                        el.child(
                                            div()
                                                .px(px(4.))
                                                .rounded(px(RADIUS_XS))
                                                .bg(amber_bg())
                                                .border_1()
                                                .border_color(amber_border())
                                                .font_family(MONO_FONT)
                                                .text_size(px(10.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(amber_text())
                                                .child(unread.min(99).to_string()),
                                        )
                                    })
                                    .when(unread == 0 && chat_count > 0, |el| {
                                        el.child(
                                            div()
                                                .px(px(4.))
                                                .rounded(px(RADIUS_XS))
                                                .bg(if active { bg_card() } else { bg_elevated() })
                                                .font_family(MONO_FONT)
                                                .text_size(px(10.))
                                                .text_color(if active {
                                                    text_secondary()
                                                } else {
                                                    text_dim()
                                                })
                                                .child(chat_count.to_string()),
                                        )
                                    })
                            })
                            .child({
                                let active = self.active_tab == HostCardTab::Access;
                                div()
                                    .id("host-tab-access")
                                    .flex_1()
                                    .h_full()
                                    .rounded(px(RADIUS_XS))
                                    .bg(if active {
                                        bg_elevated()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .when(active, |el| el.border_1().border_color(border_hairline()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(5.))
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active {
                                        text_white()
                                    } else {
                                        text_muted()
                                    })
                                    .hover(|s| {
                                        if active {
                                            s
                                        } else {
                                            s.bg(bg_hover()).text_color(text_primary())
                                        }
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_active_tab(HostCardTab::Access, cx);
                                    }))
                                    .child("Access")
                                    .when(scoped_count > 0, |el| {
                                        el.child(
                                            div()
                                                .px(px(4.))
                                                .rounded(px(RADIUS_XS))
                                                .bg(if active { bg_card() } else { bg_elevated() })
                                                .font_family(MONO_FONT)
                                                .text_size(px(10.))
                                                .text_color(if active {
                                                    text_secondary()
                                                } else {
                                                    text_dim()
                                                })
                                                .child(scoped_count.to_string()),
                                        )
                                    })
                            })
                            .child({
                                let active = self.active_tab == HostCardTab::Activity;
                                div()
                                    .id("host-tab-activity")
                                    .flex_1()
                                    .h_full()
                                    .rounded(px(RADIUS_XS))
                                    .bg(if active {
                                        bg_elevated()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .when(active, |el| el.border_1().border_color(border_hairline()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(5.))
                                    .cursor_pointer()
                                    .text_size(px(11.5))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active {
                                        text_white()
                                    } else {
                                        text_muted()
                                    })
                                    .hover(|s| {
                                        if active {
                                            s
                                        } else {
                                            s.bg(bg_hover()).text_color(text_primary())
                                        }
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_active_tab(HostCardTab::Activity, cx);
                                    }))
                                    .when(has_active_audit && !unreachable, |el| {
                                        el.child(div().size(px(5.)).rounded_full().bg(live_dot()))
                                    })
                                    .child("Activity")
                                    .when(activity_count > 0, |el| {
                                        el.child(
                                            div()
                                                .px(px(4.))
                                                .rounded(px(RADIUS_XS))
                                                .bg(if active { bg_card() } else { bg_elevated() })
                                                .font_family(MONO_FONT)
                                                .text_size(px(10.))
                                                .text_color(if active {
                                                    text_secondary()
                                                } else {
                                                    text_dim()
                                                })
                                                .child(activity_count.to_string()),
                                        )
                                    })
                            }),
                    )
            })
            // ==================== 2. SCROLL-SAFE FLAT BODY ====================
            // CRITICAL GPUI/Taffy invariant: `.flex().flex_col().overflow_hidden()` around `.overflow_y_scrollbar()`.
            .child(match self.active_tab {
                HostCardTab::Chat => self
                    .render_chat_view(unreachable, cx)
                    .into_any_element(),
                HostCardTab::Activity => self
                    .render_activity_view(delta_secs, unreachable, cx)
                    .into_any_element(),
                HostCardTab::Access => self
                    .render_access_view(delta_secs, unreachable, cx)
                    .into_any_element(),
                HostCardTab::Overview => div()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("host-card-body-scroll")
                            .size_full()
                            .overflow_y_scrollbar()
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    // ---- HERO STATUS HEADER (FLAT, NO TINTED CONTAINER) ----
                                    .child(self.render_hero_section(
                                        primary_client.as_ref(),
                                        delta_secs,
                                        is_service,
                                        unreachable,
                                        on_secure_desktop,
                                        compact_y,
                                    ))
                                    .child(section_divider())
                                    // ---- OPTIONAL INLINE UPDATE / SERVICE MISMATCH BANNER ----
                                    .when_some(inline_banner, |col, banner| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .px(px(16.))
                                                .pt(px(8.))
                                                .child(banner),
                                        )
                                    })
                                    // ---- ACTIVE ON-SCREEN ANNOTATIONS STATUS STRIP ----
                                    .when(
                                        !unreachable
                                            && !self.service_lacks_attended_support_ipc()
                                            && self.snapshot.annotations_active,
                                        |col| {
                                            col.child(
                                                div()
                                                    .w_full()
                                                    .px(px(16.))
                                                    .pt(px(8.))
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .px(px(10.))
                                                            .py(px(7.))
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
                                                                    .flex_col()
                                                                    .gap(px(1.))
                                                                    .child(
                                                                        div()
                                                                            .w_full()
                                                                            .truncate()
                                                                            .text_size(px(11.5))
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(amber_text())
                                                                            .child(
                                                                                "Annotations Active",
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .w_full()
                                                                            .truncate()
                                                                            .text_size(px(10.5))
                                                                            .text_color(
                                                                                text_secondary(),
                                                                            )
                                                                            .child(
                                                                                "Click-through support overlay shown on screen",
                                                                            ),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("host-clear-annotations-btn")
                                                                    .flex_none()
                                                                    .h(px(24.))
                                                                    .px(px(8.))
                                                                    .rounded(px(RADIUS_XS))
                                                                    .bg(bg_card())
                                                                    .border_1()
                                                                    .border_color(border_hairline())
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .cursor_pointer()
                                                                    .hover(|s| {
                                                                        s.bg(bg_card_hover())
                                                                            .border_color(
                                                                                border_strong(),
                                                                            )
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.clear_annotations(
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .text_size(px(11.))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(text_white())
                                                                    .child("Clear"),
                                                            ),
                                                    ),
                                            )
                                        },
                                    )
                                    // ---- ACTIVE PRIVACY CURTAIN STATUS STRIP ----
                                    .when(
                                        !unreachable && self.snapshot.privacy_curtain_active,
                                        |col| {
                                            let locked =
                                                self.snapshot.privacy_curtain_local_input_locked;
                                            col.child(
                                                div()
                                                    .w_full()
                                                    .px(px(16.))
                                                    .pt(px(8.))
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .px(px(10.))
                                                            .py(px(7.))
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
                                                                    .flex_col()
                                                                    .gap(px(1.))
                                                                    .child(
                                                                        div()
                                                                            .w_full()
                                                                            .truncate()
                                                                            .text_size(px(11.5))
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(amber_text())
                                                                            .child(if locked {
                                                                                "Privacy Curtain Active · Input Locked"
                                                                            } else {
                                                                                "Privacy Curtain Active"
                                                                            }),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .w_full()
                                                                            .truncate()
                                                                            .text_size(px(10.5))
                                                                            .text_color(
                                                                                text_secondary(),
                                                                            )
                                                                            .child(
                                                                                "Ctrl+Alt+Del or Ctrl+Alt+Esc unlocks locally",
                                                                            ),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("host-disable-curtain-btn")
                                                                    .flex_none()
                                                                    .h(px(24.))
                                                                    .px(px(8.))
                                                                    .rounded(px(RADIUS_XS))
                                                                    .bg(bg_card())
                                                                    .border_1()
                                                                    .border_color(border_hairline())
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .cursor_pointer()
                                                                    .hover(|s| {
                                                                        s.bg(bg_card_hover())
                                                                            .border_color(
                                                                                border_strong(),
                                                                            )
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.disable_privacy_curtain(
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .text_size(px(11.))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(text_white())
                                                                    .child("Disable"),
                                                            ),
                                                    ),
                                            )
                                        },
                                    )
                                    // ---- ATTENDED "KNOCK TO CONNECT" APPROVAL CARD(S) ----
                                    .when(
                                        !unreachable && !self.snapshot.pending_knocks.is_empty(),
                                        |col| {
                                            let knocks: Vec<PendingKnockDto> =
                                                self.snapshot.pending_knocks.clone();
                                            col.child(
                                                div()
                                                    .w_full()
                                                    .px(px(16.))
                                                    .pt(px(8.))
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(6.))
                                                    .children(knocks.into_iter().map(|k| {
                                                        let kid = k.knock_id;
                                                        let rem = k
                                                            .remaining_secs
                                                            .saturating_sub(delta_secs)
                                                            .max(1);
                                                        div()
                                                            .w_full()
                                                            .p(px(10.))
                                                            .rounded(px(RADIUS_MD))
                                                            .bg(amber_bg())
                                                            .border_1()
                                                            .border_color(amber_border())
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(7.))
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_between()
                                                                    .gap(px(8.))
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(10.))
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(amber_text())
                                                                            .child(
                                                                                "INCOMING CONNECTION",
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .font_family(MONO_FONT)
                                                                            .text_size(px(10.5))
                                                                            .text_color(amber_text())
                                                                            .child(format!("{rem}s")),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .gap(px(1.))
                                                                    .child(
                                                                        div()
                                                                            .w_full()
                                                                            .truncate()
                                                                            .text_size(px(12.5))
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(text_white())
                                                                            .child(k.client_name),
                                                                    )
                                                                    .child({
                                                                        let role_note = match (
                                                                            k.token_role,
                                                                            k.token_label.as_deref(),
                                                                        ) {
                                                                            (Some(r), Some(lbl))
                                                                                if r != TokenRole::Owner =>
                                                                            {
                                                                                format!(
                                                                                    "{} · {}: {}",
                                                                                    peer_ip_display(&k.peer),
                                                                                    r.short_badge(),
                                                                                    lbl
                                                                                )
                                                                            }
                                                                            (Some(r), _)
                                                                                if r != TokenRole::Owner =>
                                                                            {
                                                                                format!(
                                                                                    "{} · {}",
                                                                                    peer_ip_display(&k.peer),
                                                                                    r.label()
                                                                                )
                                                                            }
                                                                            _ => peer_ip_display(&k.peer)
                                                                                .to_string(),
                                                                        };
                                                                        div()
                                                                            .w_full()
                                                                            .truncate()
                                                                            .font_family(MONO_FONT)
                                                                            .text_size(px(11.))
                                                                            .text_color(
                                                                                text_secondary(),
                                                                            )
                                                                            .child(role_note)
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(6.))
                                                                    .child(
                                                                        div()
                                                                            .id((
                                                                                "knock-approve-btn",
                                                                                kid,
                                                                            ))
                                                                            .flex_1()
                                                                            .h(px(26.))
                                                                            .rounded(px(RADIUS_SM))
                                                                            .bg(live_bg())
                                                                            .border_1()
                                                                            .border_color(
                                                                                live_border(),
                                                                            )
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .cursor_pointer()
                                                                            .hover(|s| {
                                                                                s.bg(rgba(
                                                                                    0x16a34a38,
                                                                                ))
                                                                            })
                                                                            .on_click(cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      _,
                                                                                      cx| {
                                                                                    this.respond_knock(
                                                                                        kid,
                                                                                        true,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            ))
                                                                            .text_size(px(11.5))
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(live_text())
                                                                            .child("Approve"),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .id((
                                                                                "knock-deny-btn",
                                                                                kid,
                                                                            ))
                                                                            .flex_1()
                                                                            .h(px(26.))
                                                                            .rounded(px(RADIUS_SM))
                                                                            .bg(rose_bg())
                                                                            .border_1()
                                                                            .border_color(
                                                                                rose_border(),
                                                                            )
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .cursor_pointer()
                                                                            .hover(|s| {
                                                                                s.bg(rose_bg_hover())
                                                                            })
                                                                            .on_click(cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      _,
                                                                                      cx| {
                                                                                    this.respond_knock(
                                                                                        kid,
                                                                                        false,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            ))
                                                                            .text_size(px(11.5))
                                                                            .font_weight(
                                                                                FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(rose_text())
                                                                            .child("Deny"),
                                                                    ),
                                                            )
                                                    })),
                                            )
                                        },
                                    )
                                    // ---- CONNECTION SECTION ----
                                    .child(
                                        div()
                                            .w_full()
                                            .px(px(16.))
                                            .py(sec_py)
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.))
                                                    .child(section_eyebrow("CONNECTION"))
                                                    .child(
                                                        div()
                                                            .id("copy-pairing-link-btn")
                                                            .flex_none()
                                                            .h(px(22.))
                                                            .px(px(7.))
                                                            .rounded(px(RADIUS_SM))
                                                            .bg(if copied_link {
                                                                live_bg()
                                                            } else {
                                                                bg_card()
                                                            })
                                                            .border_1()
                                                            .border_color(if copied_link {
                                                                live_border()
                                                            } else {
                                                                border_hairline()
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(5.))
                                                            .cursor_pointer()
                                                            .hover(|s| {
                                                                if copied_link {
                                                                    s
                                                                } else {
                                                                    s.bg(bg_card_hover())
                                                                        .border_color(border_strong())
                                                                }
                                                            })
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.copy_pairing_link(cx);
                                                                },
                                                            ))
                                                            .child(if copied_link {
                                                                Icon::new(IconName::Check)
                                                                    .size(px(11.5))
                                                                    .text_color(live_text())
                                                                    .into_any_element()
                                                            } else {
                                                                Icon::new(HostIcon::Link2)
                                                                    .size(px(11.5))
                                                                    .text_color(text_secondary())
                                                                    .into_any_element()
                                                            })
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(if copied_link {
                                                                        live_text()
                                                                    } else {
                                                                        text_primary()
                                                                    })
                                                                    .child(if copied_link {
                                                                        "Copied link"
                                                                    } else {
                                                                        "Copy pairing link"
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                            // Host address
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(3.))
                                                    .child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(text_secondary())
                                                            .child("Host address"),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .h(px(31.))
                                                            .px(px(10.))
                                                            .rounded(px(RADIUS_SM))
                                                            .bg(bg_field())
                                                            .border_1()
                                                            .border_color(border_subtle())
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(6.))
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .font_family(MONO_FONT)
                                                                    .text_size(px(12.5))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(text_white())
                                                                    .child(connect_addr),
                                                            )
                                                            .child(icon_action_btn(
                                                                "copy-addr-btn",
                                                                if copied_addr {
                                                                    IconName::Check
                                                                } else {
                                                                    IconName::Copy
                                                                },
                                                                copied_addr,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    let a = this
                                                                        .snapshot
                                                                        .connect_address();
                                                                    this.copy_field(
                                                                        CopiedField::Address,
                                                                        a,
                                                                        "host address",
                                                                        cx,
                                                                    );
                                                                }),
                                                            )),
                                                    ),
                                            )
                                            // Access token
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(3.))
                                                    .child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(text_secondary())
                                                            .child("Access token"),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .h(px(31.))
                                                            .px(px(10.))
                                                            .rounded(px(RADIUS_SM))
                                                            .bg(bg_field())
                                                            .border_1()
                                                            .border_color(border_subtle())
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(4.))
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .font_family(MONO_FONT)
                                                                    .text_size(px(12.))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(if self.show_token {
                                                                        text_white()
                                                                    } else {
                                                                        text_muted()
                                                                    })
                                                                    .child(token_display),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_none()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(2.))
                                                                    .child(icon_action_btn(
                                                                        "toggle-tok-btn",
                                                                        if self.show_token {
                                                                            IconName::EyeOff
                                                                        } else {
                                                                            IconName::Eye
                                                                        },
                                                                        false,
                                                                        cx.listener(
                                                                            |this, _, _, cx| {
                                                                                this.show_token =
                                                                                    !this
                                                                                        .show_token;
                                                                                cx.notify();
                                                                            },
                                                                        ),
                                                                    ))
                                                                    .child(icon_action_btn(
                                                                        "copy-tok-btn",
                                                                        if copied_tok {
                                                                            IconName::Check
                                                                        } else {
                                                                            IconName::Copy
                                                                        },
                                                                        copied_tok,
                                                                        cx.listener(
                                                                            |this, _, _, cx| {
                                                                                let t = this
                                                                                    .snapshot
                                                                                    .access_token
                                                                                    .clone();
                                                                                this.copy_field(
                                                                                    CopiedField::Token,
                                                                                    t,
                                                                                    "access token",
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        ),
                                                                    ))
                                                                    .child(icon_action_btn(
                                                                        "reset-tok-btn",
                                                                        HostIcon::RefreshCw,
                                                                        false,
                                                                        cx.listener(
                                                                            |this, _, _, cx| {
                                                                                this.rotate_token(
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        ),
                                                                    )),
                                                            ),
                                                    ),
                                            ),
                                    )
                                    .child(section_divider())
                                    // ---- SESSION PERMISSIONS (COMPACT TOGGLE ROWS) ----
                                    .child(
                                        div()
                                            .w_full()
                                            .px(px(16.))
                                            .py(sec_py)
                                            .flex()
                                            .flex_col()
                                            .gap(px(1.))
                                            .child(
                                                div()
                                                    .w_full()
                                                    .pb(px(3.))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(section_eyebrow("SESSION PERMISSIONS"))
                                                    .child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(if unreachable {
                                                                amber_text()
                                                            } else {
                                                                text_muted()
                                                            })
                                                            .child(if unreachable {
                                                                "Service offline"
                                                            } else {
                                                                "Live controls"
                                                            }),
                                                    ),
                                            )
                                            .child(perm_row(
                                                "perm-input",
                                                IconName::SquareTerminal,
                                                "Remote input",
                                                if allow_input {
                                                    "Allowed"
                                                } else {
                                                    "View-only"
                                                },
                                                allow_input,
                                                false,
                                                unreachable,
                                                cx.listener(|this, _, _, cx| {
                                                    this.toggle_permission(
                                                        PermissionKind::Input,
                                                        cx,
                                                    );
                                                }),
                                            ))
                                            .child(perm_row(
                                                "perm-clip",
                                                HostIcon::Clipboard,
                                                "Clipboard",
                                                if allow_clipboard {
                                                    "Synced"
                                                } else {
                                                    "Blocked"
                                                },
                                                allow_clipboard,
                                                false,
                                                unreachable,
                                                cx.listener(|this, _, _, cx| {
                                                    this.toggle_permission(
                                                        PermissionKind::Clipboard,
                                                        cx,
                                                    );
                                                }),
                                            ))
                                            .child(perm_row(
                                                "perm-files",
                                                HostIcon::FileUp,
                                                "File transfer",
                                                if allow_files {
                                                    "Allowed"
                                                } else {
                                                    "Blocked"
                                                },
                                                allow_files,
                                                false,
                                                unreachable,
                                                cx.listener(|this, _, _, cx| {
                                                    this.toggle_permission(
                                                        PermissionKind::Files,
                                                        cx,
                                                    );
                                                }),
                                            ))
                                            .child({
                                                let audio_ipc_unsupported =
                                                    self.service_lacks_audio_ipc();
                                                let (audio_status, audio_active, audio_warn) =
                                                    if audio_ipc_unsupported {
                                                        ("Update service", false, true)
                                                    } else if allow_audio {
                                                        ("Allowed", true, false)
                                                    } else {
                                                        ("Blocked", false, false)
                                                    };
                                                perm_row(
                                                    "perm-audio",
                                                    HostIcon::Volume2,
                                                    "System audio",
                                                    audio_status,
                                                    audio_active,
                                                    audio_warn,
                                                    unreachable,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.toggle_permission(
                                                            PermissionKind::Audio,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                            })
                                            .child({
                                                let uia_ipc_unsupported =
                                                    self.service_lacks_ui_automation_ipc();
                                                let (uia_status, uia_active, uia_warn) =
                                                    if uia_ipc_unsupported {
                                                        ("Update service", false, true)
                                                    } else if allow_ui_automation {
                                                        ("Allowed", true, false)
                                                    } else {
                                                        ("Blocked", false, false)
                                                    };
                                                perm_row(
                                                    "perm-uia",
                                                    HostIcon::ScanSearch,
                                                    "UI inspection",
                                                    uia_status,
                                                    uia_active,
                                                    uia_warn,
                                                    unreachable,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.toggle_permission(
                                                            PermissionKind::UiAutomation,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                            })
                                            .child(perm_row(
                                                "perm-screen",
                                                HostIcon::Monitor,
                                                "Screen capture",
                                                if pause_screen {
                                                    "Paused"
                                                } else {
                                                    "Streaming"
                                                },
                                                !pause_screen,
                                                pause_screen,
                                                unreachable,
                                                cx.listener(|this, _, _, cx| {
                                                    this.toggle_permission(
                                                        PermissionKind::PauseScreen,
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    )
                                    .child(section_divider())
                                    // ---- HOST DETAILS & QUICK LINKS ----
                                    .child(
                                        div()
                                            .w_full()
                                            .px(px(16.))
                                            .py(sec_py)
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .pb(px(1.))
                                                    .child(section_eyebrow("HOST DETAILS")),
                                            )
                                            // Privilege row (with inline Install/Start link when standalone or stopped)
                                            .child(self.render_privilege_row(
                                                is_service,
                                                unreachable,
                                                cx,
                                            ))
                                            // Display row (sans-serif, not monospace)
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .text_size(px(12.))
                                                            .text_color(text_muted())
                                                            .child("Display"),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(px(12.))
                                                            .text_color(text_secondary())
                                                            .child(display_summary),
                                                    ),
                                            )
                                            // TLS SHA-256 row (selective monospace + inline copy)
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
                                                            .text_size(px(12.))
                                                            .text_color(text_muted())
                                                            .child("TLS SHA-256"),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(3.))
                                                            .child(
                                                                div()
                                                                    .truncate()
                                                                    .font_family(MONO_FONT)
                                                                    .text_size(px(11.5))
                                                                    .text_color(text_secondary())
                                                                    .child(short_fp),
                                                            )
                                                            .child(icon_action_btn(
                                                                "copy-fp-btn",
                                                                if copied_fp {
                                                                    IconName::Check
                                                                } else {
                                                                    IconName::Copy
                                                                },
                                                                copied_fp,
                                                                cx.listener(|this, _, _, cx| {
                                                                    let fp = this
                                                                        .snapshot
                                                                        .cert_fp
                                                                        .clone();
                                                                    this.copy_field(
                                                                        CopiedField::Fingerprint,
                                                                        fp,
                                                                        "TLS fingerprint",
                                                                        cx,
                                                                    );
                                                                }),
                                                            )),
                                                    ),
                                            )
                                            // Quick action buttons
                                            .child(
                                                div()
                                                    .pt(px(4.))
                                                    .w_full()
                                                    .flex()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .id("open-transfers-btn")
                                                            .flex_1()
                                                            .h(px(30.))
                                                            .px(px(10.))
                                                            .rounded(px(RADIUS_SM))
                                                            .bg(bg_card())
                                                            .border_1()
                                                            .border_color(border_hairline())
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .gap(px(6.))
                                                            .cursor_pointer()
                                                            .hover(|s| {
                                                                s.bg(bg_card_hover())
                                                                    .border_color(border_strong())
                                                            })
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.open_transfers_folder(cx);
                                                                },
                                                            ))
                                                            .child(
                                                                Icon::new(IconName::FolderOpen)
                                                                    .size(px(13.))
                                                                    .text_color(text_secondary()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .whitespace_nowrap()
                                                                    .text_size(px(12.))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(text_primary())
                                                                    .child("Transfers folder"),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("open-log-btn")
                                                            .flex_1()
                                                            .h(px(30.))
                                                            .px(px(10.))
                                                            .rounded(px(RADIUS_SM))
                                                            .bg(bg_card())
                                                            .border_1()
                                                            .border_color(border_hairline())
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .gap(px(6.))
                                                            .cursor_pointer()
                                                            .hover(|s| {
                                                                s.bg(bg_card_hover())
                                                                    .border_color(border_strong())
                                                            })
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.open_host_log(cx);
                                                                },
                                                            ))
                                                            .child(
                                                                Icon::new(HostIcon::FileText)
                                                                    .size(px(13.))
                                                                    .text_color(text_secondary()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .whitespace_nowrap()
                                                                    .text_size(px(12.))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(text_primary())
                                                                    .child("Host log"),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("clear-log-btn")
                                                            .flex_none()
                                                            .h(px(30.))
                                                            .when(clear_log_armed, |d| d.px(px(8.)))
                                                            .when(!clear_log_armed, |d| d.w(px(30.)))
                                                            .rounded(px(RADIUS_SM))
                                                            .bg(if clear_log_armed {
                                                                rose_bg()
                                                            } else {
                                                                bg_card()
                                                            })
                                                            .border_1()
                                                            .border_color(if clear_log_armed {
                                                                rose_border()
                                                            } else {
                                                                border_hairline()
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .gap(px(4.))
                                                            .when(clear_log_enabled, |d| {
                                                                d.cursor_pointer()
                                                                    .hover(|s| {
                                                                        if clear_log_armed {
                                                                            s.bg(rose_bg_hover())
                                                                        } else {
                                                                            s.bg(bg_card_hover())
                                                                                .border_color(
                                                                                    border_strong(),
                                                                                )
                                                                        }
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.handle_clear_host_log_click(
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                            })
                                                            .child(
                                                                Icon::new(HostIcon::Trash2)
                                                                    .size(px(12.5))
                                                                    .text_color(if clear_log_armed {
                                                                        rose_text()
                                                                    } else if clear_log_enabled {
                                                                        text_secondary()
                                                                    } else {
                                                                        text_dim()
                                                                    }),
                                                            )
                                                            .when(clear_log_armed, |d| {
                                                                d.child(
                                                                    div()
                                                                        .whitespace_nowrap()
                                                                        .text_size(px(11.5))
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(rose_text())
                                                                        .child("Clear?"),
                                                                )
                                                            }),
                                                    ),
                                            ),
                                    ),
                            ),
                    )
                    .into_any_element()
            })
            // ==================== 3. FULL-WIDTH BOTTOM ACTION & FOOTER DOCK ====================
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .border_t_1()
                    .border_color(border_subtle())
                    .px(px(16.))
                    .pt(px(8.))
                    .pb(px(7.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    // Disconnect button (only when a remote client is connected)
                    .when(is_connected, |col| {
                        col.child(
                            div()
                                .id("disconnect-all-btn")
                                .w_full()
                                .h(px(32.))
                                .rounded(px(RADIUS_SM))
                                .bg(rose_bg())
                                .border_1()
                                .border_color(rose_border())
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(7.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rose_bg_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.disconnect_all(cx);
                                }))
                                .child(
                                    Icon::new(HostIcon::Unplug)
                                        .size(px(13.5))
                                        .text_color(rose_text()),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rose_text())
                                        .child(if self.snapshot.clients.len() > 1 {
                                            format!(
                                                "Disconnect all ({})",
                                                self.snapshot.clients.len()
                                            )
                                        } else {
                                            "Disconnect client".to_string()
                                        }),
                                ),
                        )
                    })
                    // Footer strip (Hide to tray + Settings & Help menu triggers)
                    .child(
                        div()
                            .w_full()
                            .h(px(26.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .id("hide-tray-btn")
                                    .h(px(26.))
                                    .ml(px(-6.))
                                    .px(px(6.))
                                    .rounded(px(RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .cursor_pointer()
                                    .text_color(text_muted())
                                    .hover(|s| s.bg(bg_hover()).text_color(text_primary()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.hide_to_tray(cx);
                                    }))
                                    .child(
                                        Icon::new(IconName::ChevronDown)
                                            .size(px(12.))
                                            .text_color(text_dim()),
                                    )
                                    .child(div().text_size(px(12.)).child("Hide to tray")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .id("footer-settings-btn")
                                            .size(px(26.))
                                            .rounded(px(RADIUS_SM))
                                            .bg(if settings_open {
                                                bg_selected()
                                            } else {
                                                rgba(0x00000000).into()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| {
                                                if settings_open {
                                                    s
                                                } else {
                                                    s.bg(bg_hover())
                                                }
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_footer_menu(FooterMenu::Settings, cx);
                                            }))
                                            .child(
                                                Icon::new(IconName::Settings)
                                                    .size(px(14.))
                                                    .text_color(if settings_open {
                                                        text_white()
                                                    } else {
                                                        text_muted()
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("footer-help-btn")
                                            .relative()
                                            .size(px(26.))
                                            .rounded(px(RADIUS_SM))
                                            .bg(if help_open {
                                                bg_selected()
                                            } else {
                                                rgba(0x00000000).into()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| {
                                                if help_open {
                                                    s
                                                } else {
                                                    s.bg(bg_hover())
                                                }
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_footer_menu(FooterMenu::Help, cx);
                                            }))
                                            .child(
                                                Icon::new(HostIcon::CircleHelp)
                                                    .size(px(14.))
                                                    .text_color(if help_open {
                                                        text_white()
                                                    } else {
                                                        text_muted()
                                                    }),
                                            )
                                            .when(has_update_dot, |btn| {
                                                btn.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(4.))
                                                        .right(px(4.))
                                                        .size(px(5.5))
                                                        .rounded_full()
                                                        .bg(live_dot()),
                                                )
                                            }),
                                    ),
                            ),
                    ),
            )
            // ---- FLOATING MICRO TOAST (HIDDEN WHEN A POPOVER OR MODAL IS OPEN) ----
            .when(self.open_menu.is_none() && !self.update_overlay_open, |root| {
                root.when_some(self.toast.as_ref(), |root, t| {
                    root.child(
                        div()
                            .absolute()
                            .bottom(px(if is_connected { 84. } else { 44. }))
                            .left_0()
                            .right_0()
                            .px(px(16.))
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(RADIUS_SM))
                                    .bg(if t.is_warn {
                                        amber_bg()
                                    } else {
                                        rgba(0x141414f5).into()
                                    })
                                    .border_1()
                                    .border_color(if t.is_warn {
                                        amber_border()
                                    } else {
                                        border_hairline()
                                    })
                                    .shadow_md()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if t.is_warn {
                                        amber_text()
                                    } else {
                                        text_white()
                                    })
                                    .child(t.text.clone()),
                            ),
                    )
                })
            })
            // ---- ANCHORED FOOTER POPOVER (SETTINGS / HELP) ----
            .when_some(self.open_menu, |root, menu| {
                root.child(self.render_footer_popover(menu, is_service, unreachable, cx))
            })
            // ---- CENTERED UPDATE OVERLAY ----
            .when_some(
                update_ui::render_update_overlay(self, window, cx),
                |root, overlay| root.child(overlay),
            )
    }
}

impl HostCardView {
    fn render_chat_view(
        &self,
        unreachable: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let attended_ipc_unsupported = self.service_lacks_attended_support_ipc();
        let allowed = !attended_ipc_unsupported && self.snapshot.allow_attended_support;
        let has_client = self.has_human_client();
        let messages = self.snapshot.support_chat_messages.clone();
        let has_messages = !messages.is_empty();
        let can_send =
            !unreachable && !attended_ipc_unsupported && allowed && has_client && !self.chat_sending;

        div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            // Compact header bar
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .px(px(16.))
                    .py(px(10.))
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
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(text_white())
                                    .child("Attended Support Chat"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .text_color(if attended_ipc_unsupported {
                                        amber_text()
                                    } else {
                                        text_dim()
                                    })
                                    .child(if attended_ipc_unsupported {
                                        "Update SYSTEM service to v0.1.27+ to enable Host Chat"
                                    } else if !allowed {
                                        "Disabled in Settings · ephemeral, never written to disk"
                                    } else if has_client {
                                        "Live session · messages stay in RAM only"
                                    } else {
                                        "Waiting for a connected human client · RAM only"
                                    }),
                            ),
                    )
                    .when(has_messages && !unreachable && !attended_ipc_unsupported, |row| {
                        row.child(
                            div()
                                .id("host-chat-clear-btn")
                                .flex_none()
                                .h(px(24.))
                                .px(px(8.))
                                .rounded(px(RADIUS_XS))
                                .bg(bg_card())
                                .border_1()
                                .border_color(border_hairline())
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(bg_card_hover())
                                        .border_color(border_strong())
                                        .text_color(text_white())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_support_chat(cx);
                                }))
                                .text_size(px(11.))
                                .text_color(text_secondary())
                                .child("Clear"),
                        )
                    }),
            )
            // Scrollable message feed (flex_1 + min_h(0) + flex_col + overflow_hidden!)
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
                            .id("host-chat-messages-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.chat_scroll)
                            .child(if attended_ipc_unsupported {
                                div()
                                    .w_full()
                                    .px(px(20.))
                                    .py(px(36.))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(amber_text())
                                            .child("SYSTEM service update required"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(text_dim())
                                            .child(
                                                "Update VersyxDeskHost to v0.1.27+ for Attended Support chat & annotations.",
                                            ),
                                    )
                                    .into_any_element()
                            } else if messages.is_empty() {
                                div()
                                    .w_full()
                                    .px(px(20.))
                                    .py(px(36.))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(text_secondary())
                                            .child("No chat messages yet"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(text_dim())
                                            .child(
                                                "Chat with the connected VersyxDesk operator here.",
                                            ),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .w_full()
                                    .p(px(12.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.))
                                    .children(messages.into_iter().map(|m| {
                                        let is_host = m.sender == SupportChatSender::Host;
                                        let time_str = chrono::DateTime::from_timestamp_millis(
                                            m.timestamp_ms,
                                        )
                                        .map(|dt| {
                                            dt.with_timezone(&chrono::Local)
                                                .format("%H:%M")
                                                .to_string()
                                        })
                                        .unwrap_or_default();
                                        div()
                                            .w_full()
                                            .flex()
                                            .flex_col()
                                            .when(is_host, |d| d.items_end())
                                            .when(!is_host, |d| d.items_start())
                                            .child(
                                                div()
                                                    .max_w(px(310.))
                                                    .px(px(10.))
                                                    .py(px(7.))
                                                    .rounded(px(RADIUS_MD))
                                                    .bg(if is_host {
                                                        bg_selected()
                                                    } else {
                                                        bg_elevated()
                                                    })
                                                    .border_1()
                                                    .border_color(if is_host {
                                                        border_strong()
                                                    } else {
                                                        border_subtle()
                                                    })
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(3.))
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
                                                                    .truncate()
                                                                    .text_size(px(10.))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(if is_host {
                                                                        live_text()
                                                                    } else {
                                                                        amber_text()
                                                                    })
                                                                    .child(if is_host {
                                                                        "You (Host)".to_string()
                                                                    } else {
                                                                        m.sender_name
                                                                    }),
                                                            )
                                                            .when(!time_str.is_empty(), |r| {
                                                                r.child(
                                                                    div()
                                                                        .flex_none()
                                                                        .font_family(MONO_FONT)
                                                                        .text_size(px(9.5))
                                                                        .text_color(text_dim())
                                                                        .child(time_str),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .text_size(px(12.))
                                                            .text_color(text_primary())
                                                            .child(m.text),
                                                    ),
                                            )
                                    }))
                                    .into_any_element()
                            }),
                    )
                    .vertical_scrollbar(&self.chat_scroll),
            )
            // Composer footer
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .px(px(12.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(border_subtle())
                    .bg(bg_topbar())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                <Input as gpui::Styled>::h(
                                    Input::new(&self.chat_input).disabled(!can_send),
                                    px(30.),
                                )
                                .bg(bg_field())
                                .text_size(px(12.))
                                .text_color(text_primary()),
                            ),
                    )
                    .child(
                        div()
                            .id("host-chat-send-btn")
                            .flex_none()
                            .h(px(30.))
                            .px(px(11.))
                            .rounded(px(RADIUS_SM))
                            .bg(if can_send { bg_selected() } else { bg_card() })
                            .border_1()
                            .border_color(if can_send {
                                border_strong()
                            } else {
                                border_subtle()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if can_send { text_white() } else { text_dim() })
                            .when(can_send, |btn| {
                                btn.cursor_pointer()
                                    .hover(|s| s.bg(bg_white_06()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.send_support_chat(window, cx);
                                    }))
                            })
                            .child("Send"),
                    ),
            )
    }

    fn render_activity_view(
        &self,
        delta_secs: u64,
        unreachable: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let entries = &self.snapshot.recent_sessions;
        let lacks_audit_ipc = self.service_lacks_m8_audit_ipc();
        let can_copy = !lacks_audit_ipc && !entries.is_empty();
        let can_clear = !unreachable && !lacks_audit_ipc && self.has_clearable_audit_entries();
        let clear_armed = can_clear
            && self
                .clear_audit_armed_until
                .is_some_and(|exp| Instant::now() < exp);
        let copied_audit = matches!(self.copied, Some((CopiedField::AuditSummary, _)));

        let subtitle = if lacks_audit_ipc {
            "Requires SYSTEM service v0.1.16+".to_string()
        } else if unreachable {
            "Service offline · last snapshot".to_string()
        } else if entries.is_empty() {
            "Persisted locally · latest 50 sessions".to_string()
        } else {
            let n = entries.len();
            format!(
                "Showing {n} recent {} · persisted locally",
                if n == 1 { "event" } else { "events" }
            )
        };

        div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            // Fixed Activity header + Copy / Clear controls
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .px(px(16.))
                    .py(px(8.))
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
                            .flex_col()
                            .gap(px(1.))
                            .child(section_eyebrow("SESSION ACTIVITY"))
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(if lacks_audit_ipc || unreachable {
                                        amber_text()
                                    } else {
                                        text_dim()
                                    })
                                    .child(subtitle),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            // Copy sanitized plain-text audit summary
                            .child(
                                div()
                                    .id("host-audit-copy-btn")
                                    .h(px(24.))
                                    .px(px(8.))
                                    .rounded(px(RADIUS_SM))
                                    .bg(if copied_audit { live_bg() } else { bg_card() })
                                    .border_1()
                                    .border_color(if copied_audit {
                                        live_border()
                                    } else {
                                        border_hairline()
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when(can_copy, |btn| {
                                        btn.cursor_pointer()
                                            .hover(|s| {
                                                if copied_audit {
                                                    s
                                                } else {
                                                    s.bg(bg_card_hover())
                                                        .border_color(border_strong())
                                                }
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.copy_audit_summary(cx);
                                            }))
                                    })
                                    .child(
                                        Icon::new(if copied_audit {
                                            IconName::Check
                                        } else {
                                            IconName::Copy
                                        })
                                        .size(px(11.5))
                                        .text_color(if copied_audit {
                                            live_text()
                                        } else if can_copy {
                                            text_secondary()
                                        } else {
                                            text_dim()
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if copied_audit {
                                                live_text()
                                            } else if can_copy {
                                                text_primary()
                                            } else {
                                                text_dim()
                                            })
                                            .child(if copied_audit { "Copied" } else { "Copy" }),
                                    ),
                            )
                            // Two-click Clear History button
                            .child(
                                div()
                                    .id("host-audit-clear-btn")
                                    .h(px(24.))
                                    .px(px(8.))
                                    .rounded(px(RADIUS_SM))
                                    .bg(if clear_armed { rose_bg() } else { bg_card() })
                                    .border_1()
                                    .border_color(if clear_armed {
                                        rose_border()
                                    } else {
                                        border_hairline()
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when(can_clear, |btn| {
                                        btn.cursor_pointer()
                                            .hover(|s| {
                                                if clear_armed {
                                                    s.bg(rose_bg_hover())
                                                } else {
                                                    s.bg(bg_card_hover())
                                                        .border_color(border_strong())
                                                }
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.handle_clear_audit_click(cx);
                                            }))
                                    })
                                    .child(
                                        Icon::new(HostIcon::Trash2)
                                            .size(px(11.5))
                                            .text_color(if clear_armed {
                                                rose_text()
                                            } else if can_clear {
                                                text_secondary()
                                            } else {
                                                text_dim()
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if clear_armed {
                                                rose_text()
                                            } else if can_clear {
                                                text_primary()
                                            } else {
                                                text_dim()
                                            })
                                            .child(if clear_armed {
                                                "Confirm?"
                                            } else {
                                                "Clear"
                                            }),
                                    ),
                            ),
                    ),
            )
            // Scrollable session audit list (Flex wrapper + padding on inner child)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("host-activity-scroll")
                            .size_full()
                            .overflow_y_scrollbar()
                            .child(
                                div()
                                    .w_full()
                                    .px(px(16.))
                                    .py(px(10.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.))
                                    .when(lacks_audit_ipc, |col| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .p(px(12.))
                                                .rounded(px(RADIUS_MD))
                                                .bg(amber_bg())
                                                .border_1()
                                                .border_color(amber_border())
                                                .flex()
                                                .flex_col()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(amber_text())
                                                        .child("Service update required"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(text_secondary())
                                                        .child("The running SYSTEM service predates v0.1.16 and does not expose session history yet."),
                                                )
                                                .child({
                                                    let has_mismatch =
                                                        self.service_version_mismatch().is_some();
                                                    let busy_disabled = has_mismatch
                                                        && (self.service_busy.is_some()
                                                            || self.is_installing_update());
                                                    let cta_label = if has_mismatch {
                                                        if self.service_busy
                                                            == Some(ServiceBusyOp::Upgrading)
                                                        {
                                                            "Upgrading…"
                                                        } else {
                                                            "Upgrade service"
                                                        }
                                                    } else {
                                                        "Open updates"
                                                    };
                                                    div()
                                                        .mt(px(2.))
                                                        .w_full()
                                                        .flex()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .id("host-audit-open-updates")
                                                                .h(px(24.))
                                                                .px(px(9.))
                                                                .rounded(px(RADIUS_SM))
                                                                .bg(bg_card())
                                                                .border_1()
                                                                .border_color(border_hairline())
                                                                .flex()
                                                                .items_center()
                                                                .when(!busy_disabled, |btn| {
                                                                    btn.cursor_pointer()
                                                                        .hover(|s| {
                                                                            s.bg(bg_card_hover())
                                                                                .border_color(
                                                                                    border_strong(),
                                                                                )
                                                                        })
                                                                        .on_click(cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                if has_mismatch {
                                                                                    this.trigger_install_service(cx);
                                                                                } else {
                                                                                    this.open_update_overlay(cx);
                                                                                }
                                                                            },
                                                                        ))
                                                                })
                                                                .text_size(px(11.))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(if busy_disabled {
                                                                    text_dim()
                                                                } else {
                                                                    text_white()
                                                                })
                                                                .child(cta_label),
                                                        )
                                                }),
                                        )
                                    })
                                    .when(!lacks_audit_ipc && entries.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .px(px(14.))
                                                .py(px(22.))
                                                .rounded(px(RADIUS_MD))
                                                .bg(bg_card())
                                                .border_1()
                                                .border_color(border_subtle())
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    Icon::new(HostIcon::FileText)
                                                        .size(px(18.))
                                                        .text_color(text_dim()),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(text_primary())
                                                        .child("No recent remote sessions yet"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(text_muted())
                                                        .text_center()
                                                        .child("Connections, file transfers, remote power actions, and failed login attempts will appear here."),
                                                ),
                                        )
                                    })
                                    .when(!lacks_audit_ipc && !entries.is_empty(), |col| {
                                        col.children(entries.iter().map(|entry| {
                                            render_audit_entry_card(entry, delta_secs, unreachable)
                                        }))
                                    }),
                            ),
                    ),
            )
    }

    fn render_access_view(
        &self,
        delta_secs: u64,
        unreachable: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lacks_access_ipc = self.service_lacks_m10_access_ipc();
        let tokens: Vec<ScopedTokenDto> = if unreachable {
            Vec::new()
        } else {
            self.snapshot.scoped_tokens.clone()
        };
        let clients: Vec<ConnectedClientDto> = if unreachable {
            Vec::new()
        } else {
            self.snapshot.clients.clone()
        };
        let can_create = !unreachable && !lacks_access_ipc && !self.new_token_busy;
        let copied_link = self
            .copied
            .is_some_and(|(f, _)| f == CopiedField::PairingLink);
        let subtitle = if unreachable {
            "Host service unavailable".to_string()
        } else if lacks_access_ipc {
            "Upgrade SYSTEM service to v0.1.22+ for scoped tokens".to_string()
        } else {
            format!(
                "{} / {} scoped token{} · DPAPI protected",
                tokens.len(),
                MAX_SCOPED_TOKENS,
                if tokens.len() == 1 { "" } else { "s" }
            )
        };

        div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            // Fixed Access header + New Token button
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .px(px(16.))
                    .py(px(8.))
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
                            .flex_col()
                            .gap(px(1.))
                            .child(section_eyebrow("SCOPED ACCESS & GUEST LINKS"))
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(if lacks_access_ipc || unreachable {
                                        amber_text()
                                    } else {
                                        text_dim()
                                    })
                                    .child(subtitle),
                            ),
                    )
                    .child(
                        div()
                            .id("host-access-new-btn")
                            .flex_none()
                            .h(px(24.))
                            .px(px(9.))
                            .rounded(px(RADIUS_SM))
                            .bg(if self.new_token_open {
                                bg_selected()
                            } else {
                                bg_card()
                            })
                            .border_1()
                            .border_color(if self.new_token_open {
                                border_strong()
                            } else {
                                border_hairline()
                            })
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when(can_create, |btn| {
                                btn.cursor_pointer()
                                    .hover(|s| {
                                        s.bg(bg_card_hover()).border_color(border_strong())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.new_token_open = !this.new_token_open;
                                        cx.notify();
                                    }))
                            })
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if can_create {
                                text_white()
                            } else {
                                text_dim()
                            })
                            .child(if self.new_token_open {
                                "Cancel"
                            } else {
                                "+ New Link"
                            }),
                    ),
            )
            // Scrollable Access body (strict GPUI Flex wrapper around overflow_y_scrollbar)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("host-access-scroll")
                            .size_full()
                            .overflow_y_scrollbar()
                            .child(
                                div()
                                    .w_full()
                                    .px(px(16.))
                                    .py(px(10.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .when(lacks_access_ipc, |col| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .p(px(12.))
                                                .rounded(px(RADIUS_MD))
                                                .bg(amber_bg())
                                                .border_1()
                                                .border_color(amber_border())
                                                .flex()
                                                .flex_col()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(amber_text())
                                                        .child("Service upgrade required"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(text_secondary())
                                                        .child("Upgrade the SYSTEM service to v0.1.22+ to manage scoped tokens and expiring guest links."),
                                                ),
                                        )
                                    })
                                    // ---- INLINE CREATOR FORM ----
                                    .when(self.new_token_open && !lacks_access_ipc && !unreachable, |col| {
                                        let role = self.new_token_role;
                                        let perms = self.new_token_perms;
                                        let ttl = self.new_token_ttl_minutes;
                                        let single_use = self.new_token_single_use;
                                        let busy = self.new_token_busy;
                                        col.child(
                                            div()
                                                .w_full()
                                                .p(px(10.))
                                                .rounded(px(RADIUS_MD))
                                                .bg(bg_card())
                                                .border_1()
                                                .border_color(border_hairline())
                                                .flex()
                                                .flex_col()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(text_white())
                                                        .child("Create Scoped Token / Guest Link"),
                                                )
                                                .child(
                                                    <Input as gpui::Styled>::h(
                                                        Input::new(&self.token_label_input),
                                                        px(28.),
                                                    )
                                                    .w_full(),
                                                )
                                                // Role preset pills
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(4.))
                                                        .child(
                                                            div()
                                                                .text_size(px(10.5))
                                                                .text_color(text_muted())
                                                                .child("Access preset"),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(4.))
                                                                .children([
                                                                    (TokenRole::ViewOnly, "View-Only"),
                                                                    (TokenRole::SupportGuest, "Support"),
                                                                    (TokenRole::AiAgent, "AI Agent"),
                                                                    (TokenRole::Custom, "Custom"),
                                                                ].into_iter().enumerate().map(|(ix, (r, lbl))| {
                                                                    let sel = role == r;
                                                                    div()
                                                                        .id(("tok-role-pill", ix))
                                                                        .flex_1()
                                                                        .h(px(23.))
                                                                        .rounded(px(RADIUS_XS))
                                                                        .bg(if sel { bg_selected() } else { bg_field() })
                                                                        .border_1()
                                                                        .border_color(if sel { border_strong() } else { border_subtle() })
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .text_size(px(10.5))
                                                                        .font_weight(if sel { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                                        .text_color(if sel { text_white() } else { text_muted() })
                                                                        .hover(|s| if sel { s } else { s.bg(bg_hover()).text_color(text_primary()) })
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            this.set_new_token_role(r, cx);
                                                                        }))
                                                                        .child(lbl)
                                                                })),
                                                        ),
                                                )
                                                // Expiry pills
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(4.))
                                                        .child(
                                                            div()
                                                                .text_size(px(10.5))
                                                                .text_color(text_muted())
                                                                .child("Expires after"),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(4.))
                                                                .children([
                                                                    (Some(15u64), "15m"),
                                                                    (Some(60), "1h"),
                                                                    (Some(240), "4h"),
                                                                    (Some(1440), "24h"),
                                                                    (None, "Never"),
                                                                ].into_iter().enumerate().map(|(ix, (mins, lbl))| {
                                                                    let sel = ttl == mins;
                                                                    div()
                                                                        .id(("tok-ttl-pill", ix))
                                                                        .flex_1()
                                                                        .h(px(23.))
                                                                        .rounded(px(RADIUS_XS))
                                                                        .bg(if sel { bg_selected() } else { bg_field() })
                                                                        .border_1()
                                                                        .border_color(if sel { border_strong() } else { border_subtle() })
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .font_family(MONO_FONT)
                                                                        .text_size(px(10.5))
                                                                        .text_color(if sel { text_white() } else { text_muted() })
                                                                        .hover(|s| if sel { s } else { s.bg(bg_hover()).text_color(text_primary()) })
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            this.new_token_ttl_minutes = mins;
                                                                            cx.notify();
                                                                        }))
                                                                        .child(lbl)
                                                                })),
                                                        ),
                                                )
                                                // Quick options: Single-use + Require Knock approval
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .child(access_mini_toggle(
                                                            "tok-single-use",
                                                            "Single-use",
                                                            single_use,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.new_token_single_use = !this.new_token_single_use;
                                                                cx.notify();
                                                            }),
                                                        ))
                                                        .child(access_mini_toggle(
                                                            "tok-req-knock",
                                                            "Require Knock",
                                                            perms.require_approval,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.new_token_perms.require_approval = !this.new_token_perms.require_approval;
                                                                cx.notify();
                                                            }),
                                                        )),
                                                )
                                                // Custom capability matrix when Custom role is chosen
                                                .when(role == TokenRole::Custom, |form| {
                                                    form.child(
                                                        div()
                                                            .w_full()
                                                            .p(px(6.))
                                                            .rounded(px(RADIUS_SM))
                                                            .bg(bg_field())
                                                            .border_1()
                                                            .border_color(border_subtle())
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(4.))
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(4.))
                                                                    .child(access_mini_toggle("cp-in", "Input", perms.allow_input, cx.listener(|this, _, _, cx| { this.new_token_perms.allow_input = !this.new_token_perms.allow_input; cx.notify(); })))
                                                                    .child(access_mini_toggle("cp-cb", "Clipboard", perms.allow_clipboard, cx.listener(|this, _, _, cx| { this.new_token_perms.allow_clipboard = !this.new_token_perms.allow_clipboard; cx.notify(); })))
                                                                    .child(access_mini_toggle("cp-fl", "Files", perms.allow_files, cx.listener(|this, _, _, cx| { this.new_token_perms.allow_files = !this.new_token_perms.allow_files; cx.notify(); }))),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(4.))
                                                                    .child(access_mini_toggle("cp-au", "Audio", perms.allow_audio, cx.listener(|this, _, _, cx| { this.new_token_perms.allow_audio = !this.new_token_perms.allow_audio; cx.notify(); })))
                                                                    .child(access_mini_toggle("cp-ui", "UI Auto", perms.allow_ui_automation, cx.listener(|this, _, _, cx| { this.new_token_perms.allow_ui_automation = !this.new_token_perms.allow_ui_automation; cx.notify(); })))
                                                                    .child(access_mini_toggle("cp-dr", "Display", perms.allow_display_resize, cx.listener(|this, _, _, cx| { this.new_token_perms.allow_display_resize = !this.new_token_perms.allow_display_resize; cx.notify(); }))),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(4.))
                                                                    .child(access_mini_toggle("cp-pc", "Curtain", perms.allow_privacy_curtain, cx.listener(|this, _, _, cx| { this.new_token_perms.allow_privacy_curtain = !this.new_token_perms.allow_privacy_curtain; cx.notify(); })))
                                                                    .child(access_mini_toggle("cp-pw", "Power", perms.allow_power_actions, cx.listener(|this, _, _, cx| { this.new_token_perms.allow_power_actions = !this.new_token_perms.allow_power_actions; cx.notify(); }))),
                                                            ),
                                                    )
                                                })
                                                // Create & Copy CTA
                                                .child(
                                                    div()
                                                        .id("tok-create-submit")
                                                        .w_full()
                                                        .h(px(28.))
                                                        .rounded(px(RADIUS_SM))
                                                        .bg(if busy { bg_elevated() } else { live_bg() })
                                                        .border_1()
                                                        .border_color(if busy {
                                                            border_subtle()
                                                        } else {
                                                            live_border()
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .gap(px(6.))
                                                        .when(!busy, |btn| {
                                                            btn.cursor_pointer()
                                                                .hover(|s| s.bg(rgba(0x16a34a38)))
                                                                .on_click(cx.listener(|this, _, window, cx| {
                                                                    this.create_scoped_token_action(window, cx);
                                                                }))
                                                        })
                                                        .text_size(px(11.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(if busy { text_dim() } else { live_text() })
                                                        .child(if busy {
                                                            "Creating…"
                                                        } else {
                                                            "Create & Copy Pairing Link"
                                                        }),
                                                ),
                                        )
                                    })
                                    // ---- CONNECTED CLIENTS WITH PER-CLIENT KICK ----
                                    .when(!clients.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .flex_col()
                                                .gap(px(5.))
                                                .child(section_eyebrow("CONNECTED CLIENTS"))
                                                .children(clients.into_iter().map(|c| {
                                                    let cid = c.id;
                                                    let role_badge = match (&c.token_role, c.token_label.as_deref()) {
                                                        (TokenRole::Owner, _) => "Owner".to_string(),
                                                        (r, Some(lbl)) => format!("{} · {lbl}", r.short_badge()),
                                                        (r, None) => r.label().to_string(),
                                                    };
                                                    let elapsed = format_elapsed_secs(
                                                        c.connected_secs.saturating_add(delta_secs),
                                                    );
                                                    div()
                                                        .w_full()
                                                        .px(px(9.))
                                                        .py(px(7.))
                                                        .rounded(px(RADIUS_SM))
                                                        .bg(bg_card())
                                                        .border_1()
                                                        .border_color(live_border())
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
                                                                        .w_full()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(5.))
                                                                        .child(
                                                                            div()
                                                                                .flex_1()
                                                                                .min_w_0()
                                                                                .truncate()
                                                                                .text_size(px(12.))
                                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                                .text_color(text_white())
                                                                                .child(c.client_name),
                                                                        )
                                                                        .when_some(c.transport, |row, tr| {
                                                                            row.child(render_transport_pill(tr))
                                                                        }),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .font_family(MONO_FONT)
                                                                        .text_size(px(10.5))
                                                                        .text_color(text_muted())
                                                                        .child(format!(
                                                                            "{} · {role_badge} · {elapsed}",
                                                                            peer_ip_display(&c.peer)
                                                                        )),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(("access-kick-client", cid))
                                                                .flex_none()
                                                                .h(px(22.))
                                                                .px(px(7.))
                                                                .rounded(px(RADIUS_XS))
                                                                .bg(rose_bg())
                                                                .border_1()
                                                                .border_color(rose_border())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .hover(|s| s.bg(rose_bg_hover()))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.disconnect_single_client(cid, cx);
                                                                }))
                                                                .text_size(px(10.5))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(rose_text())
                                                                .child("Kick"),
                                                        )
                                                })),
                                        )
                                    })
                                    // ---- ACTIVE SCOPED TOKENS ----
                                    .when(!lacks_access_ipc, |col| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .flex_col()
                                                .gap(px(6.))
                                                .child(section_eyebrow("ACTIVE SCOPED TOKENS"))
                                                .when(tokens.is_empty(), |list| {
                                                    list.child(
                                                        div()
                                                            .w_full()
                                                            .px(px(12.))
                                                            .py(px(14.))
                                                            .rounded(px(RADIUS_MD))
                                                            .bg(bg_card())
                                                            .border_1()
                                                            .border_color(border_subtle())
                                                            .flex()
                                                            .flex_col()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(text_primary())
                                                                    .child("No guest or scoped tokens yet"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.))
                                                                    .text_color(text_muted())
                                                                    .text_center()
                                                                    .child("Create View-Only, Support Guest, or AI Agent tokens with optional expiration and single-use limits."),
                                                            ),
                                                    )
                                                })
                                                .children(tokens.into_iter().enumerate().map(|(ix, tok)| {
                                                    let tid_copy = tok.id.clone();
                                                    let tid_rev = tok.id.clone();
                                                    let active_c = tok.active_clients;
                                                    let is_copied = self
                                                        .copied_scoped_token
                                                        .as_ref()
                                                        .is_some_and(|(id, _)| id == &tok.id);
                                                    let is_armed = self
                                                        .revoke_armed
                                                        .as_ref()
                                                        .is_some_and(|(id, _)| id == &tok.id);
                                                    let ttl_label = match tok.expires_at.as_deref() {
                                                        Some(iso) => format_scoped_token_expiry(iso),
                                                        None => "Never expires".to_string(),
                                                    };
                                                    let uses_label = match tok.max_uses {
                                                        Some(max) => format!("{}/{} uses", tok.use_count, max),
                                                        None if tok.use_count > 0 => format!("{} uses", tok.use_count),
                                                        None => "Reusable".to_string(),
                                                    };
                                                    let is_exhausted = tok
                                                        .max_uses
                                                        .is_some_and(|m| tok.use_count >= m);
                                                    let cap_summary = summarize_token_caps(&tok.permissions);
                                                    div()
                                                        .w_full()
                                                        .p(px(9.))
                                                        .rounded(px(RADIUS_MD))
                                                        .bg(bg_card())
                                                        .border_1()
                                                        .border_color(if active_c > 0 {
                                                            live_border()
                                                        } else {
                                                            border_subtle()
                                                        })
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(5.))
                                                        // Row 1: Label + role badge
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
                                                                        .text_size(px(12.))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(text_white())
                                                                        .child(tok.label),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_none()
                                                                        .px(px(5.))
                                                                        .py(px(1.))
                                                                        .rounded(px(RADIUS_XS))
                                                                        .bg(bg_elevated())
                                                                        .border_1()
                                                                        .border_color(border_hairline())
                                                                        .text_size(px(10.))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(text_secondary())
                                                                        .child(tok.role.label()),
                                                                ),
                                                        )
                                                        // Row 2: Masked preview + expiry + uses
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .truncate()
                                                                .font_family(MONO_FONT)
                                                                .text_size(px(10.5))
                                                                .text_color(text_muted())
                                                                .child(format!(
                                                                    "{} · {ttl_label} · {uses_label}",
                                                                    tok.token_preview
                                                                )),
                                                        )
                                                        // Row 3: Capabilities + Copy Link / Revoke buttons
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
                                                                        .text_size(px(10.5))
                                                                        .text_color(if active_c > 0 {
                                                                            live_text()
                                                                        } else {
                                                                            text_dim()
                                                                        })
                                                                        .child(if active_c > 0 {
                                                                            format!("{active_c} live · {cap_summary}")
                                                                        } else {
                                                                            cap_summary
                                                                        }),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_none()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap(px(4.))
                                                                        .child(if is_exhausted {
                                                                            div()
                                                                                .h(px(22.))
                                                                                .px(px(7.))
                                                                                .rounded(px(RADIUS_XS))
                                                                                .bg(bg_field())
                                                                                .border_1()
                                                                                .border_color(border_subtle())
                                                                                .flex()
                                                                                .items_center()
                                                                                .text_size(px(10.5))
                                                                                .font_weight(FontWeight::MEDIUM)
                                                                                .text_color(text_dim())
                                                                                .child("Used")
                                                                                .into_any_element()
                                                                        } else {
                                                                            div()
                                                                                .id(("scoped-copy-link", ix))
                                                                                .h(px(22.))
                                                                                .px(px(7.))
                                                                                .rounded(px(RADIUS_XS))
                                                                                .bg(if is_copied { live_bg() } else { bg_elevated() })
                                                                                .border_1()
                                                                                .border_color(if is_copied { live_border() } else { border_hairline() })
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap(px(4.))
                                                                                .cursor_pointer()
                                                                                .hover(|s| if is_copied { s } else { s.bg(bg_card_hover()).border_color(border_strong()) })
                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                    this.copy_scoped_token_link(tid_copy.clone(), cx);
                                                                                }))
                                                                                .text_size(px(10.5))
                                                                                .font_weight(FontWeight::MEDIUM)
                                                                                .text_color(if is_copied { live_text() } else { text_primary() })
                                                                                .child(if is_copied { "Copied" } else { "Copy Link" })
                                                                                .into_any_element()
                                                                        })
                                                                        .child(
                                                                            div()
                                                                                .id(("scoped-revoke-btn", ix))
                                                                                .h(px(22.))
                                                                                .px(px(7.))
                                                                                .rounded(px(RADIUS_XS))
                                                                                .bg(if is_armed { rose_bg() } else { bg_elevated() })
                                                                                .border_1()
                                                                                .border_color(if is_armed { rose_border() } else { border_hairline() })
                                                                                .flex()
                                                                                .items_center()
                                                                                .cursor_pointer()
                                                                                .hover(|s| s.bg(rose_bg()).border_color(rose_border()).text_color(rose_text()))
                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                    this.handle_revoke_scoped_token(tid_rev.clone(), active_c, cx);
                                                                                }))
                                                                                .text_size(px(10.5))
                                                                                .font_weight(FontWeight::MEDIUM)
                                                                                .text_color(if is_armed { rose_text() } else { text_secondary() })
                                                                                .child(if is_armed { "Confirm?" } else { "Revoke" }),
                                                                        ),
                                                                ),
                                                        )
                                                })),
                                        )
                                    })
                                    // ---- PRIMARY OWNER TOKEN QUICK CARD ----
                                    .child(
                                        div()
                                            .w_full()
                                            .p(px(9.))
                                            .rounded(px(RADIUS_MD))
                                            .bg(bg_field())
                                            .border_1()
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
                                                    .flex_col()
                                                    .gap(px(2.))
                                                    .child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(text_primary())
                                                            .child("Primary Owner Token"),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .truncate()
                                                            .font_family(MONO_FONT)
                                                            .text_size(px(10.5))
                                                            .text_color(text_dim())
                                                            .child(mask_token(&self.snapshot.access_token)),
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
                                                            .id("access-owner-copy-link")
                                                            .h(px(22.))
                                                            .px(px(7.))
                                                            .rounded(px(RADIUS_XS))
                                                            .bg(if copied_link { live_bg() } else { bg_card() })
                                                            .border_1()
                                                            .border_color(if copied_link { live_border() } else { border_hairline() })
                                                            .flex()
                                                            .items_center()
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(bg_card_hover()))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.copy_pairing_link(cx);
                                                            }))
                                                            .text_size(px(10.5))
                                                            .text_color(if copied_link { live_text() } else { text_secondary() })
                                                            .child(if copied_link { "Copied" } else { "Copy Link" }),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("access-owner-rotate")
                                                            .h(px(22.))
                                                            .px(px(7.))
                                                            .rounded(px(RADIUS_XS))
                                                            .bg(bg_card())
                                                            .border_1()
                                                            .border_color(border_hairline())
                                                            .flex()
                                                            .items_center()
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(bg_card_hover()).text_color(text_white()))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.rotate_token(cx);
                                                            }))
                                                            .text_size(px(10.5))
                                                            .text_color(text_secondary())
                                                            .child("Rotate"),
                                                    ),
                                            ),
                                    ),
                            ),
                    ),
            )
    }

    fn render_hero_section(
        &self,
        primary_client: Option<&ConnectedClientDto>,
        delta_secs: u64,
        is_service: bool,
        unreachable: bool,
        on_secure_desktop: bool,
        compact_y: bool,
    ) -> impl IntoElement {
        let hero_py = if compact_y { px(6.) } else { px(8.) };

        if let Some(client) = primary_client {
            let initial = client
                .client_name
                .chars()
                .next()
                .unwrap_or('V')
                .to_ascii_uppercase()
                .to_string();
            let elapsed = format_elapsed_secs(client.connected_secs.saturating_add(delta_secs));
            let extra = if self.snapshot.clients.len() > 1 {
                format!("  +{} more", self.snapshot.clients.len() - 1)
            } else {
                String::new()
            };
            let (status_dot, status_color, status_label) = if on_secure_desktop {
                (amber_text(), amber_text(), "Secure Desktop")
            } else {
                (live_dot(), live_text(), "Connected")
            };

            div()
                .w_full()
                .px(px(16.))
                .py(hero_py)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(11.))
                        .child(
                            div()
                                .size(px(36.))
                                .flex_none()
                                .rounded(px(RADIUS_SM))
                                .bg(rgba(0x16a34a24))
                                .border_1()
                                .border_color(rgba(0x16a34a38))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(live_text())
                                .child(initial),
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
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(text_white())
                                        .child(format!("{}{}", client.client_name, extra)),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(MONO_FONT)
                                                .text_size(px(11.5))
                                                .text_color(text_muted())
                                                .child(peer_ip_display(&client.peer).to_string()),
                                        )
                                        .when_some(client.transport, |row, tr| {
                                            row.child(render_transport_pill(tr))
                                        }),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(px(3.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(div().size(px(6.)).rounded_full().bg(status_dot))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(status_color)
                                        .child(status_label),
                                ),
                        )
                        .child(
                            div()
                                .font_family(MONO_FONT)
                                .text_size(px(11.5))
                                .text_color(text_muted())
                                .child(elapsed),
                        ),
                )
        } else {
            let subtitle = format_idle_subtitle(is_service, unreachable, self.snapshot.fps);
            let (status_dot, status_color, status_label) = if unreachable {
                if self.service_state == ServiceState::NotInstalled {
                    (rose_text(), rose_text(), self.service_state.label())
                } else {
                    (amber_text(), amber_text(), self.service_state.label())
                }
            } else {
                (live_dot(), live_text(), "Ready")
            };

            div()
                .w_full()
                .px(px(16.))
                .py(hero_py)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(11.))
                        .child(
                            div()
                                .size(px(36.))
                                .flex_none()
                                .rounded(px(RADIUS_SM))
                                .bg(bg_card())
                                .border_1()
                                .border_color(border_subtle())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(render_versyx_mark(20.)),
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
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(text_white())
                                        .child(self.snapshot.host_name.clone()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(px(11.5))
                                        .text_color(text_muted())
                                        .child(subtitle),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(px(3.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(div().size(px(6.)).rounded_full().bg(status_dot))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(status_color)
                                        .child(status_label),
                                ),
                        )
                        .when(!unreachable, |col| {
                            let m16_supported = !self.service_lacks_m16_ipc();
                            col.child(
                                div()
                                    .font_family(MONO_FONT)
                                    .text_size(px(11.))
                                    .text_color(if self.snapshot.quic_active && m16_supported {
                                        text_secondary()
                                    } else {
                                        text_dim()
                                    })
                                    .child(format_transport_security_label(
                                        self.snapshot.allow_quic,
                                        self.snapshot.quic_active,
                                        m16_supported,
                                    )),
                            )
                        }),
                )
        }
    }

    fn render_privilege_row(
        &self,
        is_service: bool,
        unreachable: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let action = resolve_privilege_inline_action(
            is_service,
            unreachable,
            self.service_state,
            self.service_busy,
        );
        let installing_update = self.is_installing_update();

        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(text_muted())
                    .child("Privilege"),
            )
            .child(if is_service && !unreachable {
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(live_text())
                    .child("SYSTEM · UAC & Lock Screen")
                    .into_any_element()
            } else {
                let state_text = if unreachable {
                    self.service_state.label()
                } else {
                    "User session"
                };
                let state_color = if unreachable {
                    amber_text()
                } else {
                    text_secondary()
                };

                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(state_color)
                            .child(state_text),
                    )
                    .when(action != PrivilegeInlineAction::None, |row| {
                        let (action_label, action_color, clickable, is_start) = match action {
                            PrivilegeInlineAction::Busy(label) => {
                                (label, amber_text(), false, false)
                            }
                            PrivilegeInlineAction::Start => (
                                "Start service →",
                                if installing_update {
                                    text_dim()
                                } else {
                                    live_text()
                                },
                                !installing_update,
                                true,
                            ),
                            PrivilegeInlineAction::Install => (
                                "Install service →",
                                if installing_update {
                                    text_dim()
                                } else {
                                    live_text()
                                },
                                !installing_update,
                                false,
                            ),
                            PrivilegeInlineAction::None => ("", text_dim(), false, false),
                        };
                        row.child(div().text_size(px(11.)).text_color(text_dim()).child("·"))
                            .child(
                                div()
                                    .id("inline-install-or-start-svc-btn")
                                    .flex_none()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(RADIUS_SM))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(action_color)
                                    .when(clickable, |btn| {
                                        btn.cursor_pointer()
                                            .hover(|s| s.bg(bg_hover()).text_color(text_white()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if is_start {
                                                    this.trigger_start_service(cx);
                                                } else {
                                                    this.trigger_install_service(cx);
                                                }
                                            }))
                                    })
                                    .child(action_label),
                            )
                    })
                    .into_any_element()
            })
    }

    fn render_footer_popover(
        &self,
        menu: FooterMenu,
        is_service: bool,
        unreachable: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let panel = match menu {
            FooterMenu::Settings => self
                .render_settings_popover(is_service, unreachable, cx)
                .into_any_element(),
            FooterMenu::Help => self.render_help_popover(is_service, unreachable, cx).into_any_element(),
        };

        div()
            .id("footer-popover-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_footer_menu(cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.close_footer_menu(cx);
                    cx.stop_propagation();
                }),
            )
            .child(panel)
    }

    fn render_settings_popover(
        &self,
        is_service: bool,
        unreachable: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let auto_check = self.update_prefs.check_on_launch;
        let allow_remote_update = self.snapshot.allow_remote_update;
        let allow_discovery = self.snapshot.allow_discovery;
        let allow_power_actions = self.snapshot.allow_power_actions;
        let allow_display_resize = self.snapshot.allow_display_resize;
        let allow_privacy_curtain = self.snapshot.allow_privacy_curtain;
        let require_approval = self.snapshot.require_approval_to_connect;
        let m4_ipc_unsupported = self.service_lacks_m4_ipc();
        let m8_power_ipc_unsupported = self.service_lacks_m8_power_ipc();
        let m9_ipc_unsupported = self.service_lacks_m9_ipc();
        let m21_ipc_unsupported = self.service_lacks_m21_ipc();
        let host_policy_disabled = unreachable || m4_ipc_unsupported;
        let power_policy_disabled = unreachable || m8_power_ipc_unsupported;
        let m9_policy_disabled = unreachable || m9_ipc_unsupported;
        let lang_policy_disabled = unreachable || m21_ipc_unsupported || self.language_saving;
        let resolved_lang = self.resolved_language;
        let allow_preview = i18n::is_dev_locale_preview_enabled();
        let allow_pseudo = i18n::is_pseudo_locale_allowed();
        let active_lang_pref = self.snapshot.language.normalize_for_runtime(allow_pseudo);
        let lang_dropdown_open = self.language_dropdown_open && !lang_policy_disabled;
        let lang_options = host_language_options(allow_preview, allow_pseudo);
        let lang_current_label =
            host_language_display_label(active_lang_pref, self.os_detected_locale, resolved_lang);
        let subtitle_font_locale = if m21_ipc_unsupported {
            resolved_lang.locale
        } else {
            match active_lang_pref {
                LanguagePreference::Locale(loc) => loc,
                _ => resolved_lang.locale,
            }
        };
        let lang_title = i18n::t(resolved_lang, MsgKey::LangPickerMenuRow).into_owned();
        let lang_live_hint = i18n::t(resolved_lang, MsgKey::LangPickerLiveReloadHint).into_owned();
        let lang_preview_hint = if allow_preview {
            Some(i18n::t(resolved_lang, MsgKey::LangPickerPreviewHint).into_owned())
        } else {
            None
        };
        let lang_upgrade_hint =
            i18n::t(resolved_lang, MsgKey::LangPickerHostServiceUpgradeHint).into_owned();
        let headless_info = self.snapshot.headless_display.as_ref();
        let vdd_badge: (&str, Hsla, Hsla) = if m9_ipc_unsupported || unreachable {
            ("—", bg_field(), text_dim())
        } else if let Some(h) = headless_info {
            if h.virtual_monitor_active {
                ("VDD Active", live_bg(), live_text())
            } else if h.vdd_detected {
                ("VDD Ready", bg_field(), text_secondary())
            } else if h.has_physical_monitor {
                ("Physical", bg_field(), text_dim())
            } else {
                ("Headless", amber_bg(), amber_text())
            }
        } else {
            ("Physical", bg_field(), text_dim())
        };
        let vdd_subtitle = if let Some(h) = headless_info {
            if let Some(ref name) = h.vdd_name {
                if h.virtual_monitor_active {
                    format!("{name} · active")
                } else {
                    format!("{name} · installed")
                }
            } else if !h.has_physical_monitor {
                "No physical monitor · Click for VDD guide".to_string()
            } else {
                "Physical GPU · Click for headless VDD setup".to_string()
            }
        } else {
            "Click for headless Virtual Display guide".to_string()
        };
        let vdd_guide_expanded = self.vdd_guide_expanded;
        let busy = self.service_busy;
        let any_disabled = busy.is_some() || self.is_installing_update();
        let can_start = unreachable
            && matches!(
                self.service_state,
                ServiceState::Stopped | ServiceState::StopPending
            );
        let can_uninstall = is_service && self.service_state != ServiceState::NotInstalled;

        div()
            .id("popover-host-settings")
            .absolute()
            .bottom(px(36.))
            .right(px(16.))
            .w(px(268.))
            .max_h(px(CARD_HEIGHT - 84.))
            .min_h(px(0.))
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
            .child(
                div()
                    .id("popover-host-settings-scroll")
                    .size_full()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .w_full()
                            .p(px(5.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
            // Row 0: Display Language picker trigger + inline expandable dropdown
            .child(
                div()
                    .id("settings-display-language")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .bg(if lang_dropdown_open {
                        bg_selected()
                    } else {
                        rgba(0x00000000).into()
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .when(!unreachable && !self.language_saving, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.service_lacks_m21_ipc() {
                                    this.dismiss_footer_menu();
                                    let hint = i18n::t(
                                        this.resolved_language,
                                        MsgKey::LangPickerHostServiceUpgradeHint,
                                    )
                                    .into_owned();
                                    this.show_toast(hint, true, cx);
                                    return;
                                }
                                this.language_dropdown_open = !this.language_dropdown_open;
                                cx.notify();
                            }))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(
                                Icon::new(IconName::Globe)
                                    .size(px(13.))
                                    .text_color(if lang_policy_disabled {
                                        text_dim()
                                    } else {
                                        text_secondary()
                                    }),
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
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if lang_policy_disabled {
                                                text_dim()
                                            } else {
                                                text_primary()
                                            })
                                            .child(lang_title),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .font(ui_font_for_locale(subtitle_font_locale))
                                            .text_size(px(10.5))
                                            .text_color(if m21_ipc_unsupported {
                                                amber_text()
                                            } else {
                                                text_dim()
                                            })
                                            .child(if m21_ipc_unsupported {
                                                lang_upgrade_hint
                                            } else {
                                                lang_current_label
                                            }),
                                    ),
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
                                    .px(px(5.))
                                    .py(px(1.5))
                                    .rounded(px(RADIUS_XS))
                                    .bg(if resolved_lang.pseudo {
                                        amber_bg()
                                    } else {
                                        bg_field()
                                    })
                                    .font_family(MONO_FONT)
                                    .text_size(px(9.5))
                                    .text_color(if resolved_lang.pseudo {
                                        amber_text()
                                    } else {
                                        text_secondary()
                                    })
                                    .child(host_language_badge(resolved_lang)),
                            )
                            .child(
                                Icon::new(if lang_dropdown_open {
                                    IconName::ChevronUp
                                } else {
                                    IconName::ChevronDown
                                })
                                .size(px(12.))
                                .text_color(text_dim()),
                            ),
                    ),
            )
            .when(lang_dropdown_open, |col| {
                let mut rows: Vec<AnyElement> = Vec::with_capacity(lang_options.len() + 2);
                for (ix, opt) in lang_options.into_iter().enumerate() {
                    if ix == 1 || matches!(opt, LanguagePreference::Pseudo) {
                        rows.push(
                            div()
                                .w_full()
                                .h(px(1.))
                                .my(px(2.))
                                .bg(border_subtle())
                                .into_any_element(),
                        );
                    }
                    let is_active = opt == active_lang_pref;
                    let is_pseudo = matches!(opt, LanguagePreference::Pseudo);
                    let (label, row_font_locale, code_badge) = match opt {
                        LanguagePreference::System => (
                            format_system_default_label(self.os_detected_locale, resolved_lang),
                            resolved_lang.locale,
                            None,
                        ),
                        LanguagePreference::Locale(loc) => (
                            format_language_picker_label(loc, resolved_lang.locale),
                            loc,
                            Some(loc.bcp47().to_string()),
                        ),
                        LanguagePreference::Pseudo => (
                            i18n::t(resolved_lang, MsgKey::LangPickerPseudoLabel).into_owned(),
                            resolved_lang.locale,
                            Some(i18n::t(resolved_lang, MsgKey::LangPickerPseudoBadge).into_owned()),
                        ),
                    };
                    rows.push(
                        div()
                            .id(SharedString::from(format!("host-lang-opt-{}", opt.as_tag())))
                            .w_full()
                            .px(px(7.))
                            .py(px(5.))
                            .rounded(px(RADIUS_XS))
                            .bg(if is_active {
                                bg_selected()
                            } else {
                                rgba(0x00000000).into()
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_language_action(opt, cx);
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font(ui_font_for_locale(row_font_locale))
                                    .text_size(px(11.5))
                                    .font_weight(if is_active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if is_active {
                                        text_white()
                                    } else {
                                        text_primary()
                                    })
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when_some(code_badge, |trail, code| {
                                        trail.child(
                                            div()
                                                .px(px(4.))
                                                .py(px(1.))
                                                .rounded(px(RADIUS_XS))
                                                .bg(if is_pseudo {
                                                    amber_bg()
                                                } else {
                                                    bg_card()
                                                })
                                                .font_family(MONO_FONT)
                                                .text_size(px(9.))
                                                .text_color(if is_pseudo {
                                                    amber_text()
                                                } else {
                                                    text_dim()
                                                })
                                                .child(code),
                                        )
                                    })
                                    .when(is_active, |trail| {
                                        trail.child(
                                            Icon::new(IconName::Check)
                                                .size(px(11.))
                                                .text_color(live_text()),
                                        )
                                    }),
                            )
                            .into_any_element(),
                    );
                }
                col.child(
                    div()
                        .mx(px(4.))
                        .mb(px(4.))
                        .p(px(4.))
                        .rounded(px(RADIUS_SM))
                        .bg(bg_field())
                        .border_1()
                        .border_color(border_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .children(rows)
                        .child(
                            div()
                                .w_full()
                                .mt(px(2.))
                                .pt(px(4.))
                                .px(px(4.))
                                .border_t_1()
                                .border_color(border_subtle())
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(px(10.))
                                        .text_color(text_dim())
                                        .child(lang_live_hint),
                                )
                                .when_some(lang_preview_hint, |f, hint| {
                                    f.child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .font_family(MONO_FONT)
                                            .text_size(px(9.5))
                                            .text_color(amber_text())
                                            .child(hint),
                                    )
                                }),
                        ),
                )
            })
            .child(div().w_full().h(px(1.)).my(px(2.)).bg(border_subtle()))
            // Row 1: Auto-check updates toggle
            .child(
                div()
                    .id("settings-auto-check-updates")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(bg_hover()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_check_on_launch(cx);
                    }))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_primary())
                            .child("Auto-check updates"),
                    )
                    .child(toggle_switch(auto_check, false, false)),
            )
            // Row 2: Opt-in 1-click remote host self-update policy (default Off)
            .child(
                div()
                    .id("settings-allow-remote-update")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .when(!unreachable, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_permission(PermissionKind::RemoteUpdate, cx);
                            }))
                    })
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if host_policy_disabled {
                                        text_dim()
                                    } else {
                                        text_primary()
                                    })
                                    .child("Allow remote updates"),
                            )
                            .when(m4_ipc_unsupported, |c| {
                                c.child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(amber_text())
                                        .child("Update SYSTEM service"),
                                )
                            })
                            .when(
                                !m4_ipc_unsupported
                                    && !unreachable
                                    && !self.snapshot.remote_update_eligible,
                                |c| {
                                    c.child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(text_dim())
                                            .child("Requires service or portable EXE"),
                                    )
                                },
                            ),
                    )
                    .child(toggle_switch(
                        allow_remote_update && !m4_ipc_unsupported,
                        m4_ipc_unsupported,
                        unreachable,
                    )),
            )
            // Row 2b: Opt-in remote power actions policy (Lock / Sleep / Restart; default Off)
            .child(
                div()
                    .id("settings-allow-power-actions")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .when(!unreachable, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_permission(PermissionKind::PowerActions, cx);
                            }))
                    })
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if power_policy_disabled {
                                        text_dim()
                                    } else {
                                        text_primary()
                                    })
                                    .child("Remote power actions"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .text_color(if m8_power_ipc_unsupported {
                                        amber_text()
                                    } else {
                                        text_dim()
                                    })
                                    .child(if m8_power_ipc_unsupported {
                                        "Update SYSTEM service"
                                    } else if !is_service
                                        && !self.snapshot.shutdown_privilege_available
                                    {
                                        "Lock only · install service for Sleep/Restart"
                                    } else {
                                        "Lock, Sleep & Restart (opt-in)"
                                    }),
                            ),
                    )
                    .child(toggle_switch(
                        allow_power_actions && !m8_power_ipc_unsupported,
                        m8_power_ipc_unsupported,
                        unreachable,
                    )),
            )
            // Row 2c: Opt-in dynamic display resolution & DPI matching policy (default Off)
            .child(
                div()
                    .id("settings-allow-display-resize")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .when(!unreachable, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_permission(PermissionKind::DisplayResize, cx);
                            }))
                    })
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if m9_policy_disabled {
                                        text_dim()
                                    } else {
                                        text_primary()
                                    })
                                    .child("Dynamic display resize"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .text_color(if m9_ipc_unsupported {
                                        amber_text()
                                    } else {
                                        text_dim()
                                    })
                                    .child(if m9_ipc_unsupported {
                                        "Update SYSTEM service"
                                    } else {
                                        "Resolution & DPI matching (opt-in)"
                                    }),
                            ),
                    )
                    .child(toggle_switch(
                        allow_display_resize && !m9_ipc_unsupported,
                        m9_ipc_unsupported,
                        unreachable,
                    )),
            )
            // Row 2c2: Opt-in Privacy Curtain Mode policy (default Off)
            .child(
                div()
                    .id("settings-allow-privacy-curtain")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .when(!unreachable, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_permission(PermissionKind::PrivacyCurtain, cx);
                            }))
                    })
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if m9_policy_disabled {
                                        text_dim()
                                    } else {
                                        text_primary()
                                    })
                                    .child("Privacy Curtain"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .text_color(if m9_ipc_unsupported {
                                        amber_text()
                                    } else {
                                        text_dim()
                                    })
                                    .child(if m9_ipc_unsupported {
                                        "Update SYSTEM service"
                                    } else {
                                        "Blank screen + local input lock (opt-in)"
                                    }),
                            ),
                    )
                    .child(toggle_switch(
                        allow_privacy_curtain && !m9_ipc_unsupported,
                        m9_ipc_unsupported,
                        unreachable,
                    )),
            )
            // Row 2c3: Opt-in Attended "Knock to Connect" policy (default Off)
            .child(
                div()
                    .id("settings-require-approval")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .when(!unreachable, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_permission(PermissionKind::RequireApproval, cx);
                            }))
                    })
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if m9_policy_disabled {
                                        text_dim()
                                    } else {
                                        text_primary()
                                    })
                                    .child("Knock to Connect"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .text_color(if m9_ipc_unsupported {
                                        amber_text()
                                    } else {
                                        text_dim()
                                    })
                                    .child(if m9_ipc_unsupported {
                                        "Update SYSTEM service"
                                    } else {
                                        "Require Approve/Deny to connect (opt-in)"
                                    }),
                            ),
                    )
                    .child(toggle_switch(
                        require_approval && !m9_ipc_unsupported,
                        m9_ipc_unsupported,
                        unreachable,
                    )),
            )
            // Row 2c4: Attended Support Tools (click-through laser pointer, annotations & chat)
            .child({
                let attended_ipc_unsupported = self.service_lacks_attended_support_ipc();
                let allow_attended = self.snapshot.allow_attended_support;
                div()
                    .id("settings-allow-attended-support")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .when(!unreachable && !attended_ipc_unsupported, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_permission(PermissionKind::AttendedSupport, cx);
                            }))
                    })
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_primary())
                                    .child("Attended Support"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .text_color(if attended_ipc_unsupported {
                                        amber_text()
                                    } else {
                                        text_dim()
                                    })
                                    .child(if attended_ipc_unsupported {
                                        "Update SYSTEM service"
                                    } else {
                                        "Laser pointer, annotations & host chat"
                                    }),
                            ),
                    )
                    .child(toggle_switch(
                        allow_attended && !attended_ipc_unsupported,
                        attended_ipc_unsupported,
                        unreachable,
                    ))
            })
            // Row 2c5: Opt-in Integrated Remote Shell (ConPTY over TLS 1.3; default Off)
            .child({
                let m15_ipc_unsupported = self.service_lacks_m15_ipc();
                let allow_shell = self.snapshot.allow_remote_shell;
                let active_shells = self.snapshot.active_shells;
                let disabled = unreachable || m15_ipc_unsupported;
                div()
                    .id("settings-allow-remote-shell")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .when(!unreachable, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_permission(PermissionKind::RemoteShell, cx);
                            }))
                    })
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if disabled { text_dim() } else { text_primary() })
                                    .child("Remote shell (ConPTY)"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .text_color(if m15_ipc_unsupported {
                                        amber_text()
                                    } else if active_shells > 0 {
                                        live_text()
                                    } else {
                                        text_dim()
                                    })
                                    .child(if m15_ipc_unsupported {
                                        "Update SYSTEM service".to_string()
                                    } else if active_shells > 0 {
                                        format!("{active_shells} active · Owner only (opt-in)")
                                    } else {
                                        "PowerShell & CMD · Owner only (opt-in)".to_string()
                                    }),
                            ),
                    )
                    .child(toggle_switch(
                        allow_shell && !m15_ipc_unsupported,
                        m15_ipc_unsupported,
                        unreachable,
                    ))
            })
            // Row 2c6: Opt-in Remote File Browser (navigate host directories; default Off)
            .child({
                let m15_ipc_unsupported = self.service_lacks_m15_ipc();
                let allow_browser = self.snapshot.allow_file_browser;
                let disabled = unreachable || m15_ipc_unsupported;
                div()
                    .id("settings-allow-file-browser")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .when(!unreachable, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_permission(PermissionKind::FileBrowser, cx);
                            }))
                    })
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if disabled { text_dim() } else { text_primary() })
                                    .child("Remote file browser"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .text_color(if m15_ipc_unsupported {
                                        amber_text()
                                    } else {
                                        text_dim()
                                    })
                                    .child(if m15_ipc_unsupported {
                                        "Update SYSTEM service"
                                    } else {
                                        "Browse host folders · Owner only (opt-in)"
                                    }),
                            ),
                    )
                    .child(toggle_switch(
                        allow_browser && !m15_ipc_unsupported,
                        m15_ipc_unsupported,
                        unreachable,
                    ))
            })
            // Row 2c7: QUIC UDP + TLS 1.3 transport (default On; falls back to TCP)
            .child({
                let m16_ipc_unsupported = self.service_lacks_m16_ipc();
                let allow_quic = self.snapshot.allow_quic;
                let quic_active = self.snapshot.quic_active;
                let disabled = unreachable || m16_ipc_unsupported;
                let (subtitle, sub_color) = if m16_ipc_unsupported {
                    ("Update SYSTEM service".to_string(), amber_text())
                } else if allow_quic && quic_active && !unreachable {
                    (
                        format!(
                            "Active on UDP {} · automatic TCP fallback",
                            self.snapshot.listen_port
                        ),
                        live_text(),
                    )
                } else if allow_quic && !unreachable {
                    (
                        "Enabled · UDP port unavailable (TCP only)".to_string(),
                        amber_text(),
                    )
                } else if allow_quic {
                    ("Enabled · service offline".to_string(), text_dim())
                } else {
                    ("Disabled · TCP TLS 1.3 only".to_string(), text_dim())
                };
                div()
                    .id("settings-allow-quic")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .when(!unreachable, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_permission(PermissionKind::Quic, cx);
                            }))
                    })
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if disabled { text_dim() } else { text_primary() })
                                    .child("QUIC UDP transport"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .text_color(sub_color)
                                    .child(subtitle),
                            ),
                    )
                    .child(toggle_switch(
                        allow_quic && !m16_ipc_unsupported,
                        m16_ipc_unsupported,
                        unreachable,
                    ))
            })
            // Row 2d: Headless / Windows Virtual Display Driver (VDD) status & quick-setup hint
            .child(
                div()
                    .id("settings-headless-vdd")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(bg_hover()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.vdd_guide_expanded = !this.vdd_guide_expanded;
                        cx.notify();
                    }))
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_primary())
                                    .child("Headless / Virtual Display"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .text_color(text_dim())
                                    .child(vdd_subtitle),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(RADIUS_XS))
                            .bg(vdd_badge.1)
                            .font_family(MONO_FONT)
                            .text_size(px(9.5))
                            .text_color(vdd_badge.2)
                            .child(vdd_badge.0),
                    ),
            )
            .when(vdd_guide_expanded, |col| {
                const VDD_GUIDE_TEXT: &str = "Headless Windows Virtual Display Setup:\n1. Install a signed Windows Indirect Display Driver (e.g. Virtual Display Driver / MikeTheTech VDD or Parsec VDD).\n2. Enable 1 virtual monitor in Windows Display Settings (or the VDD companion tool).\n3. Enable \"Dynamic display resize\" above so VersyxDesk can match your client window resolution on demand and restore on disconnect.";
                col.child(
                    div()
                        .mx(px(4.))
                        .mb(px(4.))
                        .p(px(8.))
                        .rounded(px(RADIUS_SM))
                        .bg(bg_field())
                        .border_1()
                        .border_color(border_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .w_full()
                                .text_size(px(10.5))
                                .text_color(text_secondary())
                                .child("For monitorless PCs, install a Windows Virtual Display Driver (MikeTheTech VDD or Parsec VDD). VersyxDesk detects active virtual monitors automatically and matches resolution when Dynamic display resize is enabled."),
                        )
                        .child(
                            div()
                                .id("settings-copy-vdd-guide")
                                .w_full()
                                .h(px(24.))
                                .px(px(8.))
                                .rounded(px(RADIUS_XS))
                                .bg(bg_card())
                                .border_1()
                                .border_color(border_hairline())
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(text_primary())
                                .cursor_pointer()
                                .hover(|s| s.bg(bg_hover()).text_color(text_white()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        VDD_GUIDE_TEXT.to_string(),
                                    ));
                                    this.show_toast("Copied Virtual Display setup guide", false, cx);
                                }))
                                .child("Copy setup guide"),
                        ),
                )
            })
            // Row 3: Zero-idle-CPU LAN mDNS discovery policy (default On)
            .child(
                div()
                    .id("settings-allow-discovery")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .when(!unreachable, |row| {
                        row.cursor_pointer()
                            .hover(|s| s.bg(bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_permission(PermissionKind::Discovery, cx);
                            }))
                    })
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if host_policy_disabled {
                                        text_dim()
                                    } else {
                                        text_primary()
                                    })
                                    .child("LAN discovery (mDNS)"),
                            )
                            .when(m4_ipc_unsupported, |c| {
                                c.child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(amber_text())
                                        .child("Update SYSTEM service"),
                                )
                            })
                            .when(
                                !m4_ipc_unsupported
                                    && !unreachable
                                    && self.snapshot.listen_is_loopback,
                                |c| {
                                    c.child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(text_dim())
                                            .child("Inactive on loopback bind"),
                                    )
                                },
                            ),
                    )
                    .child(toggle_switch(
                        allow_discovery && !m4_ipc_unsupported,
                        m4_ipc_unsupported,
                        unreachable,
                    )),
            )
            .child(popover_divider())
            // Service lifecycle actions
            .when(!is_service || self.service_state == ServiceState::NotInstalled, |col| {
                let row_busy = matches!(
                    busy,
                    Some(ServiceBusyOp::Installing | ServiceBusyOp::Upgrading)
                );
                let label = match busy {
                    Some(op @ (ServiceBusyOp::Installing | ServiceBusyOp::Upgrading)) => op.label(),
                    _ => "Install SYSTEM service…",
                };
                col.child(
                    div()
                        .id("settings-install-service")
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(!any_disabled, |row| {
                            row.cursor_pointer()
                                .hover(|s| s.bg(bg_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_footer_menu(cx);
                                    this.trigger_install_service(cx);
                                }))
                        })
                        .child(
                            Icon::new(HostIcon::Shield)
                                .size(px(13.5))
                                .text_color(if row_busy {
                                    amber_text()
                                } else if any_disabled {
                                    text_dim()
                                } else {
                                    live_text()
                                })
                                .flex_none(),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if row_busy {
                                    amber_text()
                                } else if any_disabled {
                                    text_dim()
                                } else {
                                    text_primary()
                                })
                                .child(label),
                        ),
                )
            })
            .when(can_start, |col| {
                let row_busy = busy == Some(ServiceBusyOp::Starting);
                let label = if row_busy {
                    ServiceBusyOp::Starting.label()
                } else {
                    "Start SYSTEM service"
                };
                col.child(
                    div()
                        .id("settings-start-service")
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(!any_disabled, |row| {
                            row.cursor_pointer()
                                .hover(|s| s.bg(bg_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_footer_menu(cx);
                                    this.trigger_start_service(cx);
                                }))
                        })
                        .child(
                            Icon::new(HostIcon::Shield)
                                .size(px(13.5))
                                .text_color(if row_busy {
                                    amber_text()
                                } else if any_disabled {
                                    text_dim()
                                } else {
                                    live_text()
                                })
                                .flex_none(),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if row_busy {
                                    amber_text()
                                } else if any_disabled {
                                    text_dim()
                                } else {
                                    text_primary()
                                })
                                .child(label),
                        ),
                )
            })
            .when(can_uninstall, |col| {
                let row_busy = busy == Some(ServiceBusyOp::Uninstalling);
                let label = if row_busy {
                    ServiceBusyOp::Uninstalling.label()
                } else {
                    "Uninstall SYSTEM service…"
                };
                col.child(
                    div()
                        .id("uninstall-svc-btn")
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_color(if row_busy {
                            amber_text()
                        } else if any_disabled {
                            text_dim()
                        } else {
                            text_secondary()
                        })
                        .when(!any_disabled, |row| {
                            row.cursor_pointer()
                                .hover(|s| s.bg(rose_bg()).text_color(rose_text()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.close_footer_menu(cx);
                                    this.trigger_uninstall_service(cx);
                                }))
                        })
                        .child(
                            Icon::new(HostIcon::Trash2)
                                .size(px(13.5))
                                .text_color(if row_busy {
                                    amber_text()
                                } else if any_disabled {
                                    text_dim()
                                } else {
                                    rose_text()
                                })
                                .flex_none(),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(label),
                        ),
                )
            })
            .child(popover_divider())
            // Lifecycle close / quit row
            .child(
                div()
                    .id("quit-host-btn")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .text_color(text_secondary())
                    .hover(|s| {
                        if is_service {
                            s.bg(bg_hover()).text_color(text_white())
                        } else {
                            s.bg(rose_bg()).text_color(rose_text())
                        }
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_footer_menu(cx);
                        this.quit_or_close_card(cx);
                    }))
                    .child(
                        Icon::new(HostIcon::Power)
                            .size(px(13.5))
                            .text_color(if is_service {
                                text_muted()
                            } else {
                                rose_text()
                            })
                            .flex_none(),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(if is_service {
                                "Close Host Card"
                            } else {
                                "Quit VersyxDesk Host"
                            }),
                    ),
            ),
            ),
            )
    }

    fn render_help_popover(
        &self,
        is_service: bool,
        unreachable: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (update_icon, update_label, update_label_color, badge_pill, is_emerald_pill): (
            AnyElement,
            &'static str,
            Hsla,
            Option<String>,
            bool,
        ) = match &self.update_state {
            HostUpdateState::Checking => (
                Icon::new(IconName::LoaderCircle)
                    .size(px(13.5))
                    .text_color(text_muted())
                    .flex_none()
                    .into_any_element(),
                "Checking for updates…",
                text_secondary(),
                None,
                false,
            ),
            HostUpdateState::Available { release }
                if !self.update_prefs.is_version_skipped(&release.version) =>
            {
                (
                    Icon::new(HostIcon::Download)
                        .size(px(13.5))
                        .text_color(live_text())
                        .flex_none()
                        .into_any_element(),
                    "Update available",
                    text_white(),
                    Some(format!("v{}", release.version)),
                    true,
                )
            }
            HostUpdateState::Downloading { release, .. } => (
                Icon::new(IconName::LoaderCircle)
                    .size(px(13.5))
                    .text_color(text_secondary())
                    .flex_none()
                    .into_any_element(),
                "Downloading update…",
                text_primary(),
                Some(format!("v{}", release.version)),
                false,
            ),
            HostUpdateState::ReadyToInstall { release, .. } => (
                Icon::new(IconName::CircleCheck)
                    .size(px(13.5))
                    .text_color(live_text())
                    .flex_none()
                    .into_any_element(),
                "Install update",
                text_white(),
                Some(format!("v{}", release.version)),
                true,
            ),
            HostUpdateState::Installing { release, .. } => (
                Icon::new(IconName::LoaderCircle)
                    .size(px(13.5))
                    .text_color(text_secondary())
                    .flex_none()
                    .into_any_element(),
                "Installing update…",
                text_primary(),
                Some(format!("v{}", release.version)),
                false,
            ),
            _ => (
                Icon::new(HostIcon::RefreshCw)
                    .size(px(13.5))
                    .text_color(text_secondary())
                    .flex_none()
                    .into_any_element(),
                "Check for updates",
                text_primary(),
                None,
                false,
            ),
        };

        let (footer_status, footer_status_color): (String, Hsla) =
            if let Some(mismatch) = self.service_version_mismatch() {
                (mismatch.banner_label(), amber_text())
            } else {
                match &self.update_state {
                    HostUpdateState::Idle => (
                        if is_service && !unreachable {
                            "SYSTEM service".to_string()
                        } else if unreachable {
                            self.service_state.label().to_string()
                        } else {
                            "Standalone".to_string()
                        },
                        text_dim(),
                    ),
                    HostUpdateState::Checking => ("Checking…".to_string(), text_muted()),
                    HostUpdateState::UpToDate { .. } => ("Up to date".to_string(), text_dim()),
                    HostUpdateState::Available { release } => {
                        if self.update_prefs.is_version_skipped(&release.version) {
                            (format!("v{} skipped", release.version), text_dim())
                        } else {
                            (format!("v{} available", release.version), live_text())
                        }
                    }
                    HostUpdateState::Downloading { progress, .. } => {
                        let pct_str = match progress.total_bytes {
                            Some(total) if total > 0 => {
                                let pct = ((progress.downloaded_bytes as f64 / total as f64)
                                    * 100.0)
                                    .clamp(0.0, 100.0);
                                format!("Downloading {pct:.0}%")
                            }
                            _ => "Downloading…".to_string(),
                        };
                        (pct_str, text_secondary())
                    }
                    HostUpdateState::ReadyToInstall { release, .. } => {
                        (format!("v{} ready", release.version), live_text())
                    }
                    HostUpdateState::Installing { .. } => {
                        ("Installing…".to_string(), text_secondary())
                    }
                    HostUpdateState::Error {
                        release: Some(_), ..
                    } => ("Update failed".to_string(), rose_text()),
                    HostUpdateState::Error { release: None, .. } => {
                        ("Check failed".to_string(), rose_text())
                    }
                }
            };

        div()
            .id("popover-host-help")
            .absolute()
            .bottom(px(36.))
            .right(px(16.))
            .w(px(236.))
            .rounded(px(RADIUS_MD))
            .bg(bg_elevated())
            .border_1()
            .border_color(border_hairline())
            .shadow_lg()
            .p(px(5.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            // Row 1: Check for updates / active update action
            .child(
                div()
                    .id("help-check-updates")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(bg_hover()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_update_overlay(cx);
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
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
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
                                .rounded(px(RADIUS_XS))
                                .bg(if is_emerald_pill {
                                    live_bg()
                                } else {
                                    bg_card()
                                })
                                .border_1()
                                .border_color(if is_emerald_pill {
                                    live_border()
                                } else {
                                    border_hairline()
                                })
                                .font_family(MONO_FONT)
                                .text_size(px(10.5))
                                .text_color(if is_emerald_pill {
                                    live_text()
                                } else {
                                    text_secondary()
                                })
                                .child(ver_pill),
                        )
                    }),
            )
            // Row 2: GitHub Releases link
            .child(
                div()
                    .id("help-github-releases")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(bg_hover()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_footer_menu(cx);
                        update_ui::open_safe_url(DEFAULT_RELEASES_PAGE_URL, cx);
                    }))
                    .child(
                        Icon::new(HostIcon::ExternalLink)
                            .size(px(13.5))
                            .text_color(text_secondary())
                            .flex_none(),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_primary())
                            .child("GitHub Releases"),
                    ),
            )
            // Row 3: Open Source Licenses (embedded Apache-2.0, NOTICE & third-party notices)
            .child(
                div()
                    .id("help-open-licenses")
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(RADIUS_SM))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(bg_hover()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_footer_menu(cx);
                        this.open_licenses_file(cx);
                    }))
                    .child(
                        Icon::new(HostIcon::FileText)
                            .size(px(13.5))
                            .text_color(text_secondary())
                            .flex_none(),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(text_primary())
                            .child("Open Source Licenses"),
                    ),
            )
            .child(popover_divider())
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
                    .font_family(MONO_FONT)
                    .text_size(px(10.5))
                    .child(
                        div()
                            .flex_none()
                            .text_color(text_dim())
                            .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(footer_status_color)
                            .child(footer_status),
                    ),
            )
    }
}

fn audit_tag_pill(
    text: String,
    bg: Hsla,
    border: Hsla,
    fg: Hsla,
) -> impl IntoElement {
    div()
        .min_w_0()
        .max_w(px(164.))
        .truncate()
        .px(px(5.5))
        .py(px(1.5))
        .rounded(px(RADIUS_XS))
        .bg(bg)
        .border_1()
        .border_color(border)
        .font_family(MONO_FONT)
        .text_size(px(10.))
        .text_color(fg)
        .child(text)
}

fn render_audit_entry_card(
    entry: &SessionAuditEntry,
    delta_secs: u64,
    unreachable: bool,
) -> impl IntoElement {
    let is_live = entry.outcome == SessionAuditOutcome::Active && !unreachable;
    let (dot_color, card_border, badge_bg, badge_border, badge_fg) = match entry.outcome {
        SessionAuditOutcome::Active if !unreachable => (
            live_dot(),
            live_border(),
            live_bg(),
            live_border(),
            live_text(),
        ),
        SessionAuditOutcome::Active => (
            text_dim(),
            border_subtle(),
            bg_elevated(),
            border_hairline(),
            text_muted(),
        ),
        SessionAuditOutcome::HostDisconnected
        | SessionAuditOutcome::ApprovalTimedOut
        | SessionAuditOutcome::TokenExpired
        | SessionAuditOutcome::TokenRevoked => (
            amber_text(),
            border_subtle(),
            amber_bg(),
            amber_border(),
            amber_text(),
        ),
        SessionAuditOutcome::AuthRejected
        | SessionAuditOutcome::ApprovalDenied
        | SessionAuditOutcome::Error => (
            rose_text(),
            if matches!(
                entry.outcome,
                SessionAuditOutcome::AuthRejected | SessionAuditOutcome::ApprovalDenied
            ) {
                rose_border()
            } else {
                border_subtle()
            },
            rose_bg(),
            rose_border(),
            rose_text(),
        ),
        SessionAuditOutcome::Closed
        | SessionAuditOutcome::HostShutdown
        | SessionAuditOutcome::HostPowerSleep => (
            text_dim(),
            border_subtle(),
            bg_elevated(),
            border_hairline(),
            text_secondary(),
        ),
    };

    let outcome_label = if entry.outcome == SessionAuditOutcome::Active && unreachable {
        "Offline"
    } else {
        entry.outcome.label(entry.locked_out)
    };

    let right_metric = if entry.outcome == SessionAuditOutcome::AuthRejected {
        let attempts = entry.attempt_count.max(1);
        format!("{attempts} attempt{}", if attempts == 1 { "" } else { "s" })
    } else if matches!(
        entry.outcome,
        SessionAuditOutcome::ApprovalDenied | SessionAuditOutcome::ApprovalTimedOut
    ) {
        "Knock".to_string()
    } else if is_live {
        format_elapsed_secs(entry.duration_secs.saturating_add(delta_secs))
    } else {
        format_elapsed_secs(entry.duration_secs)
    };

    let right_metric_color = if matches!(
        entry.outcome,
        SessionAuditOutcome::AuthRejected | SessionAuditOutcome::ApprovalDenied
    ) {
        rose_text()
    } else if entry.outcome == SessionAuditOutcome::ApprovalTimedOut {
        amber_text()
    } else if is_live {
        live_text()
    } else {
        text_secondary()
    };

    let ts_label = audit::format_audit_timestamp(entry.display_timestamp_iso());
    let has_token_tag = entry
        .token_role
        .is_some_and(|r| r != TokenRole::Owner)
        || entry.token_label.is_some();
    let has_tags = has_token_tag
        || !entry.files_received.is_empty()
        || entry.extra_files_received > 0
        || !entry.files_sent.is_empty()
        || entry.extra_files_sent > 0
        || !entry.power_actions.is_empty()
        || entry.extra_power_actions > 0
        || !entry.shell_sessions.is_empty()
        || entry.extra_shell_sessions > 0;

    let mut tags: Vec<AnyElement> = Vec::new();
    if has_tags {
        if has_token_tag {
            let token_tag_text = match (entry.token_role, entry.token_label.as_deref()) {
                (Some(r), Some(lbl)) if !lbl.is_empty() => format!("{}: {lbl}", r.short_badge()),
                (Some(r), _) => r.label().to_string(),
                (None, Some(lbl)) => lbl.to_string(),
                (None, None) => String::new(),
            };
            if !token_tag_text.is_empty() {
                tags.push(
                    audit_tag_pill(
                        token_tag_text,
                        bg_elevated(),
                        border_hairline(),
                        text_secondary(),
                    )
                    .into_any_element(),
                );
            }
        }
        const MAX_INLINE_FILES: usize = 3;
        const MAX_INLINE_POWER: usize = 4;

        for name in entry.files_received.iter().take(MAX_INLINE_FILES) {
            tags.push(
                audit_tag_pill(
                    format!("↓ {name}"),
                    bg_field(),
                    border_subtle(),
                    text_secondary(),
                )
                .into_any_element(),
            );
        }
        let hidden_recv = entry
            .files_received
            .len()
            .saturating_sub(MAX_INLINE_FILES)
            .saturating_add(entry.extra_files_received as usize);
        if hidden_recv > 0 {
            tags.push(
                audit_tag_pill(
                    format!("↓ +{hidden_recv} more"),
                    bg_field(),
                    border_subtle(),
                    text_muted(),
                )
                .into_any_element(),
            );
        }
        if entry.bytes_received > 0 {
            tags.push(
                audit_tag_pill(
                    format!("↓ {}", audit::format_audit_bytes(entry.bytes_received)),
                    bg_elevated(),
                    border_subtle(),
                    text_dim(),
                )
                .into_any_element(),
            );
        }

        for name in entry.files_sent.iter().take(MAX_INLINE_FILES) {
            tags.push(
                audit_tag_pill(
                    format!("↑ {name}"),
                    bg_field(),
                    border_subtle(),
                    text_secondary(),
                )
                .into_any_element(),
            );
        }
        let hidden_sent = entry
            .files_sent
            .len()
            .saturating_sub(MAX_INLINE_FILES)
            .saturating_add(entry.extra_files_sent as usize);
        if hidden_sent > 0 {
            tags.push(
                audit_tag_pill(
                    format!("↑ +{hidden_sent} more"),
                    bg_field(),
                    border_subtle(),
                    text_muted(),
                )
                .into_any_element(),
            );
        }
        if entry.bytes_sent > 0 {
            tags.push(
                audit_tag_pill(
                    format!("↑ {}", audit::format_audit_bytes(entry.bytes_sent)),
                    bg_elevated(),
                    border_subtle(),
                    text_dim(),
                )
                .into_any_element(),
            );
        }

        for act in entry.power_actions.iter().take(MAX_INLINE_POWER) {
            tags.push(
                audit_tag_pill(
                    format!("⚡ {act}"),
                    amber_bg(),
                    amber_border(),
                    amber_text(),
                )
                .into_any_element(),
            );
        }
        let hidden_power = entry
            .power_actions
            .len()
            .saturating_sub(MAX_INLINE_POWER)
            .saturating_add(entry.extra_power_actions as usize);
        if hidden_power > 0 {
            tags.push(
                audit_tag_pill(
                    format!("⚡ +{hidden_power} more"),
                    amber_bg(),
                    amber_border(),
                    amber_text(),
                )
                .into_any_element(),
            );
        }

        const MAX_INLINE_SHELLS: usize = 3;
        for sh in entry.shell_sessions.iter().take(MAX_INLINE_SHELLS) {
            tags.push(
                audit_tag_pill(
                    format!(">_ {sh}"),
                    bg_elevated(),
                    border_subtle(),
                    text_secondary(),
                )
                .into_any_element(),
            );
        }
        let hidden_shells = entry
            .shell_sessions
            .len()
            .saturating_sub(MAX_INLINE_SHELLS)
            .saturating_add(entry.extra_shell_sessions as usize);
        if hidden_shells > 0 {
            tags.push(
                audit_tag_pill(
                    format!(">_ +{hidden_shells} more"),
                    bg_elevated(),
                    border_subtle(),
                    text_muted(),
                )
                .into_any_element(),
            );
        }
    }

    div()
        .w_full()
        .p(px(10.))
        .rounded(px(RADIUS_MD))
        .bg(bg_card())
        .border_1()
        .border_color(card_border)
        .flex()
        .flex_col()
        .gap(px(5.))
        // Row 1: Status dot + client name + outcome badge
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
                        .gap(px(7.))
                        .child(div().size(px(6.5)).flex_none().rounded_full().bg(dot_color))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_white())
                                .child(entry.client_name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .when_some(entry.transport, |row, tr| {
                            row.child(render_transport_pill(tr))
                        })
                        .child(
                            div()
                                .flex_none()
                                .px(px(6.))
                                .py(px(1.5))
                                .rounded(px(RADIUS_XS))
                                .bg(badge_bg)
                                .border_1()
                                .border_color(badge_border)
                                .text_size(px(10.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(badge_fg)
                                .child(outcome_label),
                        ),
                ),
        )
        // Row 2: Peer IP · timestamp + elapsed duration / attempts
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .font_family(MONO_FONT)
                .text_size(px(11.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(text_muted())
                        .child(format!("{} · {ts_label}", entry.peer_ip)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(right_metric_color)
                        .child(right_metric),
                ),
        )
        // Row 3 (optional): File transfer & power action tags
        .when(!tags.is_empty(), |card| {
            card.child(
                div()
                    .w_full()
                    .pt(px(5.))
                    .border_t_1()
                    .border_color(border_subtle())
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(tags),
            )
        })
}

fn access_mini_toggle(
    id: &'static str,
    label: &'static str,
    checked: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_1()
        .h(px(23.))
        .px(px(6.))
        .rounded(px(RADIUS_XS))
        .bg(if checked { live_bg() } else { bg_field() })
        .border_1()
        .border_color(if checked {
            live_border()
        } else {
            border_subtle()
        })
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .cursor_pointer()
        .hover(|s| {
            if checked {
                s
            } else {
                s.bg(bg_hover()).text_color(text_primary())
            }
        })
        .on_click(on_click)
        .child(
            div()
                .size(px(5.))
                .flex_none()
                .rounded_full()
                .bg(if checked { live_dot() } else { text_dim() }),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(10.5))
                .font_weight(if checked {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if checked { live_text() } else { text_muted() })
                .child(label),
        )
}

fn format_scoped_token_expiry(iso: &str) -> String {
    let Ok(exp) = chrono::DateTime::parse_from_rfc3339(iso) else {
        return "Timed".into();
    };
    let secs = (exp.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_seconds();
    if secs <= 0 {
        return "Expired".into();
    }
    if secs < 60 {
        return format!("{secs}s left");
    }
    let mins = (secs + 59) / 60;
    if mins < 60 {
        return format!("{mins}m left");
    }
    let hours = mins / 60;
    let rem_m = mins % 60;
    if hours < 24 {
        if rem_m == 0 {
            format!("{hours}h left")
        } else {
            format!("{hours}h {rem_m}m left")
        }
    } else {
        let days = hours / 24;
        format!("{days}d left")
    }
}

fn summarize_token_caps(p: &TokenPermissions) -> String {
    let mut caps = Vec::new();
    if p.allow_input {
        caps.push("Input");
    }
    if p.allow_clipboard {
        caps.push("Clipboard");
    }
    if p.allow_files {
        caps.push("Files");
    }
    if p.allow_audio {
        caps.push("Audio");
    }
    if p.allow_ui_automation {
        caps.push("UIA");
    }
    if p.allow_display_resize {
        caps.push("Display");
    }
    if p.allow_privacy_curtain {
        caps.push("Curtain");
    }
    if p.allow_power_actions {
        caps.push("Power");
    }
    if p.require_approval {
        caps.push("Knock");
    }
    if caps.is_empty() {
        "View only".into()
    } else {
        caps.join(" · ")
    }
}

fn format_display_summary(monitors: &[versyxdesk_core::types::MonitorInfo]) -> String {
    match monitors {
        [] => "Default display".to_string(),
        [m] => format!("{} · {} × {}", m.name, m.width, m.height),
        list => {
            let p = list.iter().find(|m| m.primary).unwrap_or(&list[0]);
            format!("{} displays · {} × {}", list.len(), p.width, p.height)
        }
    }
}

fn format_idle_subtitle(is_service: bool, unreachable: bool, fps: u32) -> String {
    if unreachable {
        "Windows service unavailable".to_string()
    } else if is_service {
        format!("SYSTEM service · {fps} FPS")
    } else {
        format!("Standalone · {fps} FPS")
    }
}

fn section_divider() -> impl IntoElement {
    div()
        .w_full()
        .px(px(16.))
        .child(div().w_full().h(px(1.)).bg(border_subtle()))
}

fn popover_divider() -> impl IntoElement {
    div()
        .w_full()
        .h(px(1.))
        .my(px(3.))
        .bg(border_subtle())
}

fn section_eyebrow(label: &'static str) -> impl IntoElement {
    div()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text_muted())
        .child(label)
}

pub(crate) fn toggle_switch(checked: bool, warn_off: bool, disabled: bool) -> impl IntoElement {
    let (track_bg, thumb_bg) = if disabled {
        (rgba(0x1f1f1fff), text_dim())
    } else if checked {
        (rgba(0x22c55ecc), text_white())
    } else if warn_off {
        (rgba(0x3a2a0cff), amber_text())
    } else {
        (rgba(0x2a2a2aff), text_muted())
    };

    div()
        .flex_none()
        .w(px(28.))
        .h(px(16.))
        .p(px(2.))
        .rounded_full()
        .bg(track_bg)
        .flex()
        .items_center()
        .when(checked, |sw| sw.justify_end())
        .when(!checked, |sw| sw.justify_start())
        .child(div().size(px(12.)).rounded_full().bg(thumb_bg))
}

fn icon_action_btn(
    id: &'static str,
    icon: impl IconNamed,
    accent: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(22.))
        .flex_none()
        .rounded(px(RADIUS_SM))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(bg_hover()))
        .on_click(on_click)
        .child(
            Icon::new(icon)
                .size(px(13.))
                .text_color(if accent { live_text() } else { text_muted() }),
        )
}

#[allow(clippy::too_many_arguments)]
fn perm_row(
    id: &'static str,
    icon: impl IconNamed,
    label: impl Into<SharedString>,
    status: &'static str,
    active: bool,
    warn_off: bool,
    disabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let icon_color = if disabled {
        text_dim()
    } else if warn_off {
        amber_text()
    } else if active {
        text_muted()
    } else {
        text_dim()
    };
    let label_color = if disabled {
        text_dim()
    } else if active || warn_off {
        text_primary()
    } else {
        text_muted()
    };
    let status_color = if disabled {
        text_dim()
    } else if warn_off {
        amber_text()
    } else if active {
        live_text()
    } else {
        text_dim()
    };

    div()
        .id(id)
        .mx(px(-6.))
        .px(px(6.))
        .h(px(26.))
        .rounded(px(RADIUS_SM))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .when(!disabled, |row| {
            row.cursor_pointer()
                .hover(|s| s.bg(bg_hover()))
                .on_click(on_click)
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(9.))
                .child(
                    Icon::new(icon)
                        .size(px(13.5))
                        .text_color(icon_color)
                        .flex_none(),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(label_color)
                        .child(label.into()),
                ),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(9.))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(status_color)
                        .child(status),
                )
                .child(toggle_switch(active, warn_off, disabled)),
        )
}

pub fn run_host_gui_local(
    shared: Arc<SharedHostState>,
    start_minimized: bool,
    tokio_rt: Arc<tokio::runtime::Runtime>,
    launch_ctx: HostLaunchContext,
) {
    let initial = HostSnapshot::from_shared(&shared);
    run_host_gui_inner(
        HostBackend::Local(shared),
        initial,
        start_minimized,
        tokio_rt,
        launch_ctx,
    );
}

pub fn run_host_gui_service(
    initial: HostSnapshot,
    start_minimized: bool,
    tokio_rt: Arc<tokio::runtime::Runtime>,
    launch_ctx: HostLaunchContext,
) {
    run_host_gui_inner(
        HostBackend::RemoteIpc { unreachable: false },
        initial,
        start_minimized,
        tokio_rt,
        launch_ctx,
    );
}

fn run_host_gui_inner(
    backend: HostBackend,
    initial: HostSnapshot,
    start_minimized: bool,
    tokio_rt: Arc<tokio::runtime::Runtime>,
    launch_ctx: HostLaunchContext,
) {
    let hwnd_slot = Arc::new(AtomicIsize::new(0));
    let (tray_tx, tray_rx) = mpsc::unbounded_channel::<TrayAction>();
    let is_service = backend.is_remote() || initial.running_as_service;
    let initial_tip = if is_service {
        format!(
            "VersyxDesk Host (SYSTEM) · Ready ({})",
            initial.connect_address()
        )
    } else {
        format!("VersyxDesk Host · Ready ({})", initial.connect_address())
    };
    let tray_handle = TrayHandle::spawn(tray_tx, hwnd_slot.clone(), initial_tip, is_service);
    let tray_for_cleanup = tray_handle.clone();

    let quitting = Arc::new(AtomicBool::new(false));
    let hidden_in_tray = match &backend {
        HostBackend::Local(shared) => {
            shared.hidden_in_tray.store(start_minimized, Ordering::SeqCst);
            shared.hidden_in_tray.clone()
        }
        HostBackend::RemoteIpc { .. } => Arc::new(AtomicBool::new(start_minimized)),
    };

    gpui_platform::application()
        .with_assets(HostAssets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            let startup_os_locale = i18n::detect_system_locale();
            let startup_resolved =
                i18n::resolve_runtime_language(initial.language, startup_os_locale);
            sync_gpui_locale(startup_resolved);
            tray_handle.set_language(startup_resolved);
            register_versyx_fonts(cx);

            let bounds = Bounds::centered(None, size(px(CARD_WIDTH), px(CARD_HEIGHT)), cx);
            let tray_c = tray_handle.clone();
            let hwnd_c = hwnd_slot.clone();
            let quit_c = quitting.clone();
            let hidden_c = hidden_in_tray.clone();

            let open_task = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("VersyxDesk Host".into()),
                        appears_transparent: true,
                        traffic_light_position: None,
                    }),
                    is_resizable: false,
                    window_min_size: Some(size(px(CARD_WIDTH), px(CARD_HEIGHT))),
                    show: !start_minimized,
                    ..Default::default()
                },
                move |window, cx| {
                    apply_versyx_theme(window, cx);
                    window.set_window_title("VersyxDesk Host");

                    // Capture native Win32 HWND so tray clicks can seamlessly hide/restore the card.
                    if let Ok(wh) = window.window_handle()
                        && let RawWindowHandle::Win32(win32) = wh.as_raw()
                    {
                        hwnd_c.store(win32.hwnd.get(), Ordering::Release);
                    }

                    // Intercept clicking the × button -> hide asynchronously to system tray!
                    let hwnd_close = hwnd_c.clone();
                    let quit_close = quit_c.clone();
                    let hidden_close = hidden_c.clone();
                    window.on_window_should_close(cx, move |_window, _cx| {
                        if quit_close.load(Ordering::SeqCst) {
                            return true;
                        }
                        hidden_close.store(true, Ordering::SeqCst);
                        tray::hide_window_async(hwnd_close.load(Ordering::Acquire));
                        false
                    });

                    let view = cx.new(|cx| {
                        HostCardView::new(
                            backend, initial, tray_c, tray_rx, hwnd_c, quit_c, hidden_c,
                            tokio_rt, launch_ctx, window, cx,
                        )
                    });
                    cx.new(|cx| Root::new(view, window, cx))
                },
            );
            cx.spawn(async move |cx| {
                if let Err(err) = open_task.await {
                    tracing::error!("Failed to open VersyxDesk Host window: {err}");
                    cx.update(|app| app.quit());
                } else if !start_minimized {
                    cx.update(|app| app.activate(true));
                }
            })
            .detach();
        });

    tray_for_cleanup.shutdown();
}

fn format_transport_security_label(
    allow_quic: bool,
    quic_active: bool,
    m16_supported: bool,
) -> &'static str {
    if !m16_supported {
        "TLS 1.3"
    } else if quic_active {
        "TLS 1.3 · QUIC + TCP"
    } else if allow_quic {
        "TLS 1.3 · UDP busy"
    } else {
        "TLS 1.3 · TCP only"
    }
}

fn transport_pill_label(transport: ActiveTransportKind) -> &'static str {
    match transport {
        ActiveTransportKind::Quic => "QUIC",
        ActiveTransportKind::Tcp => "TCP",
        ActiveTransportKind::SshTcp => "SSH",
    }
}

fn render_transport_pill(transport: ActiveTransportKind) -> impl IntoElement {
    let (bg, border, fg) = match transport {
        ActiveTransportKind::Quic => (live_bg(), live_border(), live_text()),
        ActiveTransportKind::Tcp => (bg_elevated(), border_hairline(), text_muted()),
        ActiveTransportKind::SshTcp => (bg_elevated(), border_hairline(), text_secondary()),
    };
    div()
        .flex_none()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(RADIUS_XS))
        .bg(bg)
        .border_1()
        .border_color(border)
        .font_family(MONO_FONT)
        .text_size(px(9.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(transport_pill_label(transport))
}

#[cfg(test)]
mod tests {
    use super::{
        IPC_SNAPSHOT_SOURCE_NOTE, PrivilegeInlineAction, ServiceBusyOp,
        classify_remote_log_open_error, format_display_summary, format_idle_subtitle,
        format_install_service_args, format_service_log_snapshot, format_transport_security_label,
        remove_stale_service_log_snapshot_in_dir, resolve_privilege_inline_action,
        snapshot_direct_service_log_in_dir, transport_pill_label,
        write_service_log_snapshot_in_dir_with_note,
    };
    use crate::service::ServiceState;
    use std::path::Path;
    use versyxdesk_core::types::{ActiveTransportKind, MonitorInfo};

    #[test]
    fn service_log_snapshot_formats_empty_and_truncated_states() {
        let empty = format_service_log_snapshot(r"C:\ProgramData\VersyxDesk-Host\host.log", "", false);
        assert!(empty.contains(r"C:\ProgramData\VersyxDesk-Host\host.log"));
        assert!(empty.contains("(Host log is currently empty)"));
        assert!(!empty.contains("earlier log entries omitted"));

        let trunc = format_service_log_snapshot(
            r"C:\ProgramData\VersyxDesk-Host\host.log",
            "2026-12-10T07:28:12Z INFO listening\n",
            true,
        );
        assert!(trunc.contains("earlier log entries omitted"));
        assert!(trunc.contains("INFO listening"));
    }

    #[test]
    fn write_service_log_snapshot_writes_atomically_without_leaving_temp_files() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-ui-log-snap-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);

        let first = write_service_log_snapshot_in_dir_with_note(
            &tmp_dir,
            r"C:\ProgramData\VersyxDesk-Host\host.log",
            IPC_SNAPSHOT_SOURCE_NOTE,
            "first-entry\n",
            false,
        )
        .expect("write first snapshot");
        assert!(first.is_absolute());
        assert_eq!(first.file_name().and_then(|n| n.to_str()), Some("service-host.log"));
        assert!(
            std::fs::read_to_string(&first)
                .expect("read first")
                .contains("first-entry")
        );

        let second = write_service_log_snapshot_in_dir_with_note(
            &tmp_dir,
            r"C:\ProgramData\VersyxDesk-Host\host.log",
            IPC_SNAPSHOT_SOURCE_NOTE,
            "second-entry\n",
            true,
        )
        .expect("overwrite snapshot atomically");
        let text = std::fs::read_to_string(&second).expect("read second");
        assert!(text.contains("second-entry"));
        assert!(!text.contains("first-entry"));
        assert!(text.contains("earlier log entries omitted"));

        // Confirm no leftover `.tmp.*` files remain after atomic rename.
        let entries: Vec<String> = std::fs::read_dir(&tmp_dir)
            .expect("read dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["service-host.log".to_string()]);

        // Direct-open elevated fallback also writes an atomic user-readable snapshot cleanly.
        let fake_service_log = tmp_dir.join("host.log");
        std::fs::write(&fake_service_log, "direct-fallback-entry\n").expect("write source log");
        let snap_dir = tmp_dir.join("snap-out");
        let direct_snap =
            snapshot_direct_service_log_in_dir(&fake_service_log, &snap_dir).expect("direct snap");
        let direct_text = std::fs::read_to_string(&direct_snap).expect("read direct snap");
        assert!(direct_text.contains("direct-fallback-entry"));
        assert!(direct_text.contains("Read from SYSTEM host log"));

        let snap_entries: Vec<String> = std::fs::read_dir(&snap_dir)
            .expect("read snap dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(snap_entries, vec!["service-host.log".to_string()]);

        // Clearing host log removes stale local `service-host.log` snapshot cleanly.
        remove_stale_service_log_snapshot_in_dir(&snap_dir);
        assert!(!snap_dir.join("service-host.log").exists());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn classify_remote_log_open_error_uses_live_service_state() {
        let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "access denied");
        let not_found = std::io::Error::new(std::io::ErrorKind::NotFound, "missing");

        assert!(
            classify_remote_log_open_error(ServiceState::Stopped, &denied)
                .contains("Host service stopped")
        );
        assert!(
            classify_remote_log_open_error(ServiceState::NotInstalled, &denied)
                .contains("Host service stopped")
        );
        assert!(
            classify_remote_log_open_error(ServiceState::StartPending, &denied)
                .contains("starting")
        );
        assert!(
            classify_remote_log_open_error(ServiceState::Running, &denied)
                .contains("reinstall service or run as Admin")
        );
        assert!(
            classify_remote_log_open_error(ServiceState::Running, &not_found)
                .contains("Could not open host log")
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn format_install_service_args_normalizes_and_quotes_migrate_dir() {
        assert_eq!(format_install_service_args(None), "--install-service");
        assert_eq!(
            format_install_service_args(Some(Path::new(""))),
            "--install-service"
        );
        assert_eq!(
            format_install_service_args(Some(Path::new("C:/Temp/VersyxDesk Host/"))),
            r#"--install-service --migrate-from "C:\Temp\VersyxDesk Host""#
        );
        assert_eq!(
            format_install_service_args(Some(Path::new(r"\\?\C:\Temp\host\"))),
            r#"--install-service --migrate-from "C:\Temp\host""#
        );
        assert_eq!(
            format_install_service_args(Some(Path::new(r"C:\"))),
            r#"--install-service --migrate-from "C:\\""#
        );

        let rel = format_install_service_args(Some(Path::new("local/sub/../host-data")));
        let quoted = rel
            .strip_prefix("--install-service --migrate-from ")
            .expect("must include --migrate-from");
        assert!(quoted.starts_with('"') && quoted.ends_with('"'));
        assert!(!quoted.contains('/'));
        assert!(quoted.ends_with(r#"\local\host-data""#));

        // Control characters (`\r`, `\n`, `\0`) and quotes are stripped cleanly.
        let sanitized = format_install_service_args(Some(Path::new("C:\\Temp\\bad\r\n\"dir")));
        assert_eq!(
            sanitized,
            r#"--install-service --migrate-from "C:\Temp\baddir""#
        );
    }

    #[test]
    fn host_card_display_summary_and_idle_subtitle_formatting() {
        assert_eq!(format_display_summary(&[]), "Default display");
        let primary = MonitorInfo {
            index: 0,
            name: "Display 1".into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            primary: true,
            hdr: false,
        };
        let secondary = MonitorInfo {
            index: 1,
            name: "Display 2".into(),
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
            primary: false,
            hdr: false,
        };
        assert_eq!(
            format_display_summary(std::slice::from_ref(&primary)),
            "Display 1 · 1920 × 1080"
        );
        assert_eq!(
            format_display_summary(&[secondary, primary]),
            "2 displays · 1920 × 1080"
        );

        assert_eq!(format_idle_subtitle(true, false, 60), "SYSTEM service · 60 FPS");
        assert_eq!(format_idle_subtitle(false, false, 60), "Standalone · 60 FPS");
        assert_eq!(
            format_idle_subtitle(true, true, 60),
            "Windows service unavailable"
        );
    }

    #[test]
    fn privilege_inline_action_matches_service_lifecycle_states() {
        // Running & reachable SYSTEM service shows no inline install/start link.
        assert_eq!(
            resolve_privilege_inline_action(true, false, ServiceState::Running, None),
            PrivilegeInlineAction::None
        );

        // Standalone mode offers Install service.
        assert_eq!(
            resolve_privilege_inline_action(false, false, ServiceState::NotInstalled, None),
            PrivilegeInlineAction::Install
        );

        // Unreachable SYSTEM service offers Start only when Stopped or StopPending,
        // Install only when NotInstalled, and no bogus Install action while StartPending/Running/Unknown.
        assert_eq!(
            resolve_privilege_inline_action(true, true, ServiceState::Stopped, None),
            PrivilegeInlineAction::Start
        );
        assert_eq!(
            resolve_privilege_inline_action(true, true, ServiceState::StopPending, None),
            PrivilegeInlineAction::Start
        );
        assert_eq!(
            resolve_privilege_inline_action(true, true, ServiceState::NotInstalled, None),
            PrivilegeInlineAction::Install
        );
        assert_eq!(
            resolve_privilege_inline_action(true, true, ServiceState::StartPending, None),
            PrivilegeInlineAction::None
        );
        assert_eq!(
            resolve_privilege_inline_action(true, true, ServiceState::Running, None),
            PrivilegeInlineAction::None
        );
        assert_eq!(
            resolve_privilege_inline_action(true, true, ServiceState::Unknown, None),
            PrivilegeInlineAction::None
        );

        // Active busy operations surface their exact status label without offering a clickable action.
        assert_eq!(
            resolve_privilege_inline_action(
                false,
                false,
                ServiceState::NotInstalled,
                Some(ServiceBusyOp::Installing)
            ),
            PrivilegeInlineAction::Busy("Installing service...")
        );
        assert_eq!(
            resolve_privilege_inline_action(
                true,
                true,
                ServiceState::Stopped,
                Some(ServiceBusyOp::Starting)
            ),
            PrivilegeInlineAction::Busy("Starting service...")
        );
        assert_eq!(
            resolve_privilege_inline_action(
                true,
                true,
                ServiceState::Stopped,
                Some(ServiceBusyOp::Uninstalling)
            ),
            PrivilegeInlineAction::Busy("Uninstalling...")
        );
        assert_eq!(ServiceBusyOp::Upgrading.label(), "Upgrading service...");
    }

    #[test]
    fn transport_security_label_and_pills_format_cleanly() {
        assert_eq!(
            format_transport_security_label(true, true, true),
            "TLS 1.3 · QUIC + TCP"
        );
        assert_eq!(
            format_transport_security_label(true, false, true),
            "TLS 1.3 · UDP busy"
        );
        assert_eq!(
            format_transport_security_label(false, false, true),
            "TLS 1.3 · TCP only"
        );
        // Pre-v0.1.29 SYSTEM service lacking M16 IPC fields must not show bogus "UDP busy".
        assert_eq!(
            format_transport_security_label(true, false, false),
            "TLS 1.3"
        );
        assert_eq!(
            format_transport_security_label(true, true, false),
            "TLS 1.3"
        );
        assert_eq!(transport_pill_label(ActiveTransportKind::Quic), "QUIC");
        assert_eq!(transport_pill_label(ActiveTransportKind::Tcp), "TCP");
        assert_eq!(transport_pill_label(ActiveTransportKind::SshTcp), "SSH");
    }

    #[test]
    fn host_language_picker_helpers_enforce_gates_and_format_labels() {
        use super::{
            LanguagePreference, Locale, ResolvedLanguage, host_language_badge,
            host_language_display_label, host_language_options,
        };
        let prod = host_language_options(false, false);
        assert_eq!(
            prod,
            vec![
                LanguagePreference::System,
                LanguagePreference::Locale(Locale::En),
            ]
        );
        let preview = host_language_options(true, true);
        assert_eq!(preview.len(), 1 + Locale::ALL.len() + 1);
        assert_eq!(preview[0], LanguagePreference::System);
        assert_eq!(*preview.last().unwrap(), LanguagePreference::Pseudo);

        let en = ResolvedLanguage::ENGLISH;
        assert_eq!(
            host_language_display_label(LanguagePreference::Locale(Locale::De), Locale::En, en),
            "Deutsch (German)"
        );
        assert_eq!(
            host_language_display_label(LanguagePreference::System, Locale::Ja, en),
            "System Default (Japanese)"
        );
        assert_eq!(host_language_badge(en), "en");
        assert_eq!(host_language_badge(ResolvedLanguage::pseudo()), "QA");
    }
}
