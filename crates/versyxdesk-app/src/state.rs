use crate::audio::ClientAudioPlayer;
use crate::clipboard::{
    ClientClipboardWatcher, ManualLocalClipboardRead, read_local_clipboard_once,
};
use crate::color_picker::{
    ColorInputMode, GridColorDrag, build_hsv_spectrum_image, format_hex, hsv_to_rgb,
    normalized_point_in_bounds, parse_hex_color, rgb_to_hsv,
};
use crate::keyboard_grab::{
    GrabEvent, KeyboardGrabManager, MAX_GRAB_WINDOWS, extract_win32_hwnd,
};
use crate::pen_input::{PenCanvasTarget, PenInputHandle, PenInputManager};
use crate::relative_mouse::{
    RelativeMouseManager, RelativeMouseReleaseReason, RelativeMouseUiEvent,
};
use crate::monitor_window::MonitorWindowView;
use crate::notifications::DesktopNotifier;
use crate::theme::{
    ActivityFilterKind, AgentSubView, ProvidersSubTab, ScaleMode, SidebarTab,
    data_url_to_render_image, image_bytes_to_render_image, keystroke_to_typed_char,
    keystroke_to_x11_keysym, rgba_bytes_to_render_image, rgba_frame_to_thumbnail_render_image,
    rgba_to_render_image,
};
use versyxdesk_core::agent::providers::anthropic::{self, DiscoveredModel};
use versyxdesk_core::agent::providers::gemini;
use versyxdesk_core::agent::providers::harness::{self, DiscoveredHarness};
use versyxdesk_core::agent::providers::ollama::{self, OllamaDiscoveryResult};
use versyxdesk_core::agent::providers::openai_compat;
use versyxdesk_core::agent::providers::openai_sub::{self, DeviceCodeResponse, OAuthFlowStatus};
use versyxdesk_core::agent::runner::{
    AGENT_RUNNER, StartAgentRunInput, list_all_pending_approvals,
};
use versyxdesk_core::agent::threads::{DEFAULT_THREAD_TITLE, THREAD_STORE};
use versyxdesk_core::desktop::coop::{
    MAX_AGENTS_PER_SESSION_HARD_CAP, sanitize_agent_label, sanitize_single_line_text,
};
use versyxdesk_core::desktop::direct_native::RemoteShellUpdate;
use versyxdesk_core::desktop::direct_rdp::keysym_to_rdp_scancode;
use versyxdesk_core::desktop::discovery::{
    DiscoveredHost, discover_nearby_hosts, parse_pairing_uri,
};
use versyxdesk_core::desktop::dvr_export::{
    DvrExportError, build_dvr_export_filename, export_dvr_replay, is_ffmpeg_available,
    paired_markdown_path, render_dvr_markdown_audit, write_export_bytes_atomic,
};
use versyxdesk_core::desktop::guardrails::normalize_hotkey_signature;
use versyxdesk_core::desktop::keysyms::{
    MAX_KEY_DECK_ENTRIES, format_key_deck_combo, hotkey_to_key_events, keysym,
    parse_key_deck_chord,
};
use versyxdesk_core::desktop::native_proto::{
    AnnotationEventPayload, AnnotationPoint, DEFAULT_ANNOTATION_COLOR_RGB,
    DEFAULT_ANNOTATION_THICKNESS_PX, DisplayModeEntry, DisplayModeResponsePayload,
    FileTransferDirection, HostUpdatePhase, HostUpdateStatusPayload, MAX_CHUNKED_FILE_BYTES,
    MAX_CONCURRENT_SHELLS_PER_CLIENT, MAX_SUBSCRIBED_MONITORS, MAX_SUPPORT_CHAT_HISTORY,
    NativePinchGestureEvent, PINCH_FLAG_PREFER_TOUCH, PINCH_SCALE_DELTA_PPM_MAX, PinchPhase,
    PinchWheelAccumulator, PowerActionKind, PrecisionScrollAccumulator, RemoteBrowseEntry,
    RemoteBrowseRoot, RemoteFileEntry, RemoteShellKind, StandardCursorKind,
    SupportChatEventPayload, SupportChatSender, TokenRole, pick_closest_display_mode,
};
use versyxdesk_core::desktop::terminal_emu::{TerminalEmulator, encode_keystroke_to_vt};
use versyxdesk_core::desktop::power::{
    parse_and_normalize_mac, send_wol_magic_packet, validate_wol_broadcast,
};
use versyxdesk_core::desktop::reachability::probe_hosts_reachability;
use versyxdesk_core::desktop::session_manager::{
    DesktopSession, SESSION_MANAGER, UploadPathOutcome, resolve_default_downloads_dir,
};
use versyxdesk_core::desktop::ssh_tunnel::{
    parse_and_normalize_ssh_host_key_pin, probe_ssh_host_key,
};
use versyxdesk_core::desktop::ui_tree::pick_best_point_hit_node;
use versyxdesk_core::desktop::watchers::{
    CreateRegionWatcherInput, DEFAULT_POLL_INTERVAL_MS, DEFAULT_QUIET_MS, REGION_WATCHER_MANAGER,
    WatcherToggleAction,
};
use versyxdesk_core::diagnostics::{
    DiagnosticsBundle, DiagnosticsOptions, McpClientKind, build_diagnostics_bundle,
    detect_runtime_environment_with_ffmpeg, export_diagnostics_bundle_atomic,
    probe_local_mcp_engine,
};
use versyxdesk_core::fleet::{FLEET_DISPATCHER, FleetRunInput, MAX_FLEET_TARGETS};
use versyxdesk_core::playbooks::{
    MAX_PLAYBOOK_STEPS, RenderedPlaybook, UpsertPlaybookInput, extract_sequence_placeholders,
    extract_template_placeholders, render_playbook_for_execution,
};
use versyxdesk_core::recorder::{
    PlaybookRecorder, RecordedControlSnap, RecordedStepKind, keysym_to_recordable_key_name,
};
use versyxdesk_core::store::backup::{
    BackupExportOptions, BackupImportMode, BackupPreviewSummary, decrypt_and_preview_backup,
    export_backup_bytes, read_backup_file_safe, write_backup_file_safe,
};
use versyxdesk_core::store::config::{
    CONFIG_STORE, UpsertHostInput, normalize_ollama_base_url, sanitize_optional_rdp_shared_dir,
};
use versyxdesk_core::store::vault::{
    check_windows_hello_availability, validate_new_passphrase, verify_windows_hello,
};
use versyxdesk_core::types::{
    ActionSequenceStepInput, ActionSource, ActiveInputLease, AgentRunState, AgentRunStatus, AgentWindowTarget,
    AutonomyMode, ControlMode, ConversationThread, CoopBoardKind, DesktopAction, DvrExportFormat,
    DvrExportOptions,
    FileTransferProgressInfo, FileTransferState, FleetDispatchRun, FleetDispatchStatus,
    HarnessMode, HarnessPreset, HostGuardrails, HostProtocol, HostPublicConfig,
    HostReachabilityInfo, KeyDeckEntry,
    KeyboardGrabEscapeChord, McpActivityRecord, MonitorInfo, MouseButton as CoreMouseButton,
    NativeTransportMode, NewlineMode, OcrFallbackMode, OcrMatchMode, OpenAISubMode,
    PendingApprovalItem, PendingApprovalKind, PinchGestureMode, Playbook, PlaybookKind,
    PlaybookParam, ProtectedZone, ProviderId, RdpDriveActivityEntry, RdpMonitorLayoutPreset,
    RdpSecurity, RecordedAction, RegionWatcherAlert, RegionWatcherInfo, RegionWatcherTrigger,
    RemoteWindowInfo, ResizeMethod, SanitizedConfig, SavedRegion, ScreenRegion,
    SessionCoopSnapshot, SessionInfo, SessionRecordingFormat, SessionRecordingOptions,
    SessionStreamEvent, SshAuthMethod, SshTunnelConfig, ThreadMessageRole,
    TimelineFrame, TransferredFileInfo, TypeMethod, UiInspectOptions, UiInspectScope,
    VaultLockMode, VaultPublicStatus, WindowsHelloAvailability, parse_host_tags_csv,
};
use versyxdesk_core::updater::{
    self, DownloadProgress, DownloadStage, InstallEligibility, SemVer, StagedUpdate,
    UpdateCheckOutcome, UpdateReleaseInfo, UpdateTarget,
};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Corners, CursorStyle, Entity,
    FocusHandle, Focusable as _, IntoElement, KeyDownEvent, KeyUpEvent, Modifiers,
    ModifiersChangedEvent, MouseButton, ParentElement as _, PathBuilder, Pixels, Point, Render,
    RenderImage, ScrollHandle, Styled as _, Task, TitlebarOptions, Window, WindowBounds,
    WindowOptions, canvas, div, fill, point, px, rgba, size,
};
use gpui_component::Root;
use gpui_component::input::{InputEvent, InputState, TextareaState};
use gpui_component::resizable::ResizableState;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerReplyTarget {
    pub message_id: String,
    pub author_label: String,
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposerMentionOption {
    LiveAgent {
        run_id: String,
        label: String,
        color: String,
    },
    NewCoAgent,
}

/// Parses an active leading `/query` Playbook trigger in the Chat composer.
/// Returns `Some(query)` when the trimmed-left draft starts with `/` on a single line.
pub fn parse_composer_slash_query(text: &str) -> Option<String> {
    let trimmed_start = text.trim_start_matches([' ', '\t']);
    if !trimmed_start.starts_with('/') || trimmed_start.contains('\n') || trimmed_start.contains('\r')
    {
        return None;
    }
    Some(trimmed_start[1..].to_string())
}

/// Parses an active trailing `@query` co-agent mention trigger at the end of `text`
/// (either at byte 0 or immediately after whitespace, with no whitespace inside `query`).
/// Returns `(at_byte_index, query)`.
pub fn parse_composer_mention_query(text: &str) -> Option<(usize, String)> {
    let at_idx = text.rfind('@')?;
    if at_idx > 0 {
        let prev = text[..at_idx].chars().next_back()?;
        if !prev.is_whitespace() {
            return None;
        }
    }
    let after = &text[at_idx + 1..];
    if after.chars().any(char::is_whitespace) || after.chars().count() > 32 {
        return None;
    }
    Some((at_idx, after.to_string()))
}

/// Parses a leading `@Label <message>` prefix when submitting a targeted steer message.
/// Matches `label` case-insensitively against any live co-agent label on the session, preferring
/// the longest label match so `"Agent 10"` beats `"Agent 1"`.
pub fn extract_leading_live_agent_mention<'a>(
    text: &'a str,
    live_labels: &[&str],
) -> Option<(String, &'a str)> {
    let trimmed = text.trim_start();
    let rest = trimmed.strip_prefix('@')?;
    let mut best: Option<(String, &'a str)> = None;
    for &lbl in live_labels {
        let lbl_clean = lbl.trim();
        if lbl_clean.is_empty() || rest.len() < lbl_clean.len() {
            continue;
        }
        if !rest.is_char_boundary(lbl_clean.len()) {
            continue;
        }
        let candidate = &rest[..lbl_clean.len()];
        if candidate.eq_ignore_ascii_case(lbl_clean) {
            let tail = &rest[lbl_clean.len()..];
            let boundary_ok = tail.is_empty()
                || tail.starts_with(char::is_whitespace)
                || tail.starts_with(':')
                || tail.starts_with(',');
            if boundary_ok {
                let tail_clean = tail.trim_start_matches([':', ',']).trim_start();
                let is_longer = best
                    .as_ref()
                    .is_none_or(|(prev, _)| lbl_clean.len() > prev.len());
                if is_longer {
                    best = Some((lbl_clean.to_string(), tail_clean));
                }
            }
        }
    }
    best
}

/// Returns `true` when a GPUI vertical `ScrollHandle` (`offset_y <= 0.0`, `max_offset_y >= 0.0`)
/// is within `threshold_px` of the bottom edge (or has no vertical overflow).
pub fn is_scroll_near_bottom(offset_y: f32, max_offset_y: f32, threshold_px: f32) -> bool {
    if !offset_y.is_finite() || !max_offset_y.is_finite() || max_offset_y <= 1.0 {
        return true;
    }
    let dist_from_bottom = (max_offset_y + offset_y).max(0.0);
    dist_from_bottom <= threshold_px.max(0.0)
}

pub const NATIVE_TOKEN_PLACEHOLDER: &str = "VXD-XXXX-XXXX-XXXX-XXXX (from VersyxDesk-Host.exe)";

pub(crate) fn format_host_port(host: &str, port: u16) -> String {
    let trimmed = host.trim();
    if trimmed.contains(':') && !trimmed.starts_with('[') {
        format!("[{trimmed}]:{port}")
    } else {
        format!("{trimmed}:{port}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpDrawerTab {
    About,
    Shortcuts,
    McpSetup,
    Diagnostics,
    Licenses,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpLicenseSection {
    Notice,
    Apache2,
    FontsIcons,
    Mpl2,
    ThirdParty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultModalTab {
    VaultLock,
    BackupRestore,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpVerifyState {
    Idle,
    Checking,
    Healthy {
        version: String,
        tools: usize,
        sse: bool,
    },
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerKind {
    Success,
    Info,
    Error,
}

#[derive(Debug, Clone)]
pub enum UpdateUiState {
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
    },
    Error {
        message: String,
        release: Option<UpdateReleaseInfo>,
    },
}

impl UpdateUiState {
    /// Returns the discovered release version while an update is available or in flight.
    pub fn known_latest_version(&self) -> Option<&str> {
        match self {
            Self::Available { release }
            | Self::Downloading { release, .. }
            | Self::ReadyToInstall { release, .. }
            | Self::Installing { release } => Some(release.version.as_str()),
            Self::Idle | Self::Checking | Self::UpToDate { .. } | Self::Error { .. } => None,
        }
    }
}

/// Dedicated GPUI view entity for the live remote desktop video surface.
/// Isolates 60 FPS framebuffer repaints from the Workbench so TopBar, Sidebar,
/// DVR lists, and Markdown do zero layout/render work during live streaming!
pub struct DesktopFrameView {
    pub current_render_image: Option<Arc<RenderImage>>,
    pub pending_render_image: Option<(u64, Arc<RenderImage>)>,
    pub current_frame_seq: u64,
}

impl DesktopFrameView {
    pub fn new() -> Self {
        Self {
            current_render_image: None,
            pending_render_image: None,
            current_frame_seq: 0,
        }
    }

    pub fn set_pending(&mut self, seq: u64, img: Arc<RenderImage>, cx: &mut Context<Self>) {
        self.pending_render_image = Some((seq, img));
        cx.notify();
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_render_image = None;
        self.current_frame_seq = 0;
        if let Some(prev) = self.current_render_image.take() {
            let _ = window.drop_image(prev);
        }
        cx.notify();
    }
}

impl Render for DesktopFrameView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((seq, next_img)) = self.pending_render_image.take() {
            if let Some(prev) = self.current_render_image.replace(next_img) {
                let _ = window.drop_image(prev);
            }
            self.current_frame_seq = seq;
        }
        if let Some(render_img) = self.current_render_image.clone() {
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _cx| {
                    let _ = window.paint_image(
                        bounds,
                        bounds,
                        Corners::default(),
                        render_img.clone(),
                        0,
                        false,
                    );
                },
            )
            .size_full()
            .into_any_element()
        } else {
            div().size_full().into_any_element()
        }
    }
}

/// Maps the 9 Windows system cursors that GPUI 0.3 natively backs with real OS hardware cursors
/// (`IDC_ARROW`, `IDC_IBEAM`, `IDC_HAND`, `IDC_CROSS`, `IDC_SIZEWE`, `IDC_SIZENS`, `IDC_SIZENWSE`,
/// `IDC_SIZENESW`, `IDC_NO`).
/// Returns `None` for extended/custom cursors (rendered via `RemoteCursorView` at zero-lag local coordinates).
pub fn standard_cursor_to_gpui(kind: StandardCursorKind) -> Option<CursorStyle> {
    match kind {
        StandardCursorKind::Arrow => Some(CursorStyle::Arrow),
        StandardCursorKind::IBeam => Some(CursorStyle::IBeam),
        StandardCursorKind::PointingHand => Some(CursorStyle::PointingHand),
        StandardCursorKind::Crosshair => Some(CursorStyle::Crosshair),
        StandardCursorKind::ResizeWe => Some(CursorStyle::ResizeLeftRight),
        StandardCursorKind::ResizeNs => Some(CursorStyle::ResizeUpDown),
        StandardCursorKind::ResizeNwse => Some(CursorStyle::ResizeUpLeftDownRight),
        StandardCursorKind::ResizeNesw => Some(CursorStyle::ResizeUpRightDownLeft),
        StandardCursorKind::NotAllowed => Some(CursorStyle::OperationNotAllowed),
        _ => None,
    }
}

/// Computes the logical pixel scale for rendering a remote cursor bitmap of `(cursor_w, cursor_h)`
/// physical pixels onto a GPUI canvas of logical `(canvas_w, canvas_h)` at `scale_factor` DPI.
/// `window.paint_image` multiplies logical bounds by `scale_factor`, so capping at `1.0 / sf`
/// maps 1 remote cursor bitmap pixel to 1 client physical pixel (exact 1:1 when host and client
/// share DPI, avoiding 2x blow-up on HiDPI monitors) while keeping downscaled Fit/Fill cursors
/// comfortably readable (>= 24 logical px when smaller than 1:1).
pub fn compute_remote_cursor_scale(
    canvas_w: f32,
    canvas_h: f32,
    remote_w: u32,
    remote_h: u32,
    cursor_w: u16,
    cursor_h: u16,
    scale_factor: f32,
) -> f32 {
    let sf = scale_factor.max(1.0);
    let max_scale = 1.0 / sf;
    if canvas_w > 1.0 && canvas_h > 1.0 && remote_w > 0 && remote_h > 0 {
        let fit_scale = (canvas_w / remote_w as f32).min(canvas_h / remote_h as f32);
        let max_dim = f32::from(cursor_w.max(cursor_h)).max(1.0);
        let min_scale = (24.0 / max_dim).min(max_scale);
        fit_scale.clamp(min_scale, max_scale)
    } else {
        max_scale
    }
}

/// Isolated GPUI view entity for rendering extended/custom remote cursor bitmaps (diagonal resize,
/// 4-way move, busy spinner, custom app brushes) at the client's live local pointer position.
/// Keeps mouse tracking completely decoupled from Workbench/TopBar/Sidebar repaints and drops old
/// GPU textures immediately via `window.drop_image(prev)`.
pub struct RemoteCursorView {
    pub current_image: Option<Arc<RenderImage>>,
    pub pending_image: Option<Option<Arc<RenderImage>>>,
    pub width: u16,
    pub height: u16,
    pub hotspot_x: u16,
    pub hotspot_y: u16,
    local_pos: Rc<Cell<Option<Point<Pixels>>>>,
    canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    render_ctx: Rc<Cell<(bool, u32, u32)>>,
}

impl RemoteCursorView {
    pub fn new(
        canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
        render_ctx: Rc<Cell<(bool, u32, u32)>>,
        local_pos: Rc<Cell<Option<Point<Pixels>>>>,
    ) -> Self {
        Self {
            current_image: None,
            pending_image: None,
            width: 0,
            height: 0,
            hotspot_x: 0,
            hotspot_y: 0,
            local_pos,
            canvas_bounds,
            render_ctx,
        }
    }

    pub fn set_custom_shape(
        &mut self,
        img: Arc<RenderImage>,
        width: u16,
        height: u16,
        hotspot_x: u16,
        hotspot_y: u16,
        cx: &mut Context<Self>,
    ) {
        self.pending_image = Some(Some(img));
        self.width = width;
        self.height = height;
        self.hotspot_x = hotspot_x;
        self.hotspot_y = hotspot_y;
        cx.notify();
    }

    pub fn clear_custom_shape(&mut self, cx: &mut Context<Self>) {
        if self.current_image.is_some()
            || matches!(self.pending_image, Some(Some(_)))
            || self.width != 0
        {
            self.pending_image = Some(None);
            self.width = 0;
            self.height = 0;
            self.hotspot_x = 0;
            self.hotspot_y = 0;
            cx.notify();
        }
    }

    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_image = None;
        self.width = 0;
        self.height = 0;
        self.hotspot_x = 0;
        self.hotspot_y = 0;
        self.local_pos.set(None);
        if let Some(prev) = self.current_image.take() {
            let _ = window.drop_image(prev);
        }
        cx.notify();
    }
}

impl Render for RemoteCursorView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(next_opt) = self.pending_image.take() {
            let prev = match next_opt {
                Some(img) => self.current_image.replace(img),
                None => self.current_image.take(),
            };
            if let Some(old) = prev {
                let _ = window.drop_image(old);
            }
        }

        let (active, remote_w, remote_h) = self.render_ctx.get();
        if !active || !window.is_window_hovered() || self.width == 0 || self.height == 0 {
            return div().into_any_element();
        }
        let (Some(img), Some(pos)) = (self.current_image.clone(), self.local_pos.get()) else {
            return div().into_any_element();
        };

        let (cw, ch) = self
            .canvas_bounds
            .get()
            .map(|cb| (cb.size.width.into(), cb.size.height.into()))
            .unwrap_or((0.0, 0.0));
        let scale = compute_remote_cursor_scale(
            cw,
            ch,
            remote_w,
            remote_h,
            self.width,
            self.height,
            window.scale_factor(),
        );

        let draw_w = f32::from(self.width) * scale;
        let draw_h = f32::from(self.height) * scale;
        let px_x: f32 = pos.x.into();
        let px_y: f32 = pos.y.into();
        let draw_x = px_x - f32::from(self.hotspot_x) * scale;
        let draw_y = px_y - f32::from(self.hotspot_y) * scale;

        canvas(
            |bounds, _, _| bounds,
            move |_bounds, _, window, _cx| {
                let dst = Bounds::new(point(px(draw_x), px(draw_y)), size(px(draw_w), px(draw_h)));
                let _ = window.paint_image(
                    dst,
                    dst,
                    Corners::default(),
                    img.clone(),
                    0,
                    false,
                );
            },
        )
        .size_full()
        .into_any_element()
    }
}

/// Isolated GPUI view entity for the `(x, y)` hover coordinate HUD pill.
/// Prevents 15 Hz mouse-hover coordinate updates from re-rendering the entire Workbench,
/// TopBar, Sidebar, and Markdown trees!
pub struct HoverCoordsView {
    pub coords: Option<(i32, i32)>,
}

impl HoverCoordsView {
    pub fn new() -> Self {
        Self { coords: None }
    }

    pub fn set_coords(&mut self, next: Option<(i32, i32)>, cx: &mut Context<Self>) {
        if self.coords != next {
            self.coords = next;
            cx.notify();
        }
    }
}

impl Render for HoverCoordsView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((hx, hy)) = self.coords {
            div()
                .px(px(8.))
                .py(px(3.))
                .rounded(px(crate::theme::RADIUS_SM))
                .bg(rgba(0x0e0e0ee8))
                .border_1()
                .border_color(crate::theme::border_hairline())
                .font_family(crate::theme::MONO_FONT)
                .text_size(px(crate::theme::TEXT_XS))
                .text_color(crate::theme::text_muted())
                .child(format!("({hx}, {hy})"))
                .into_any_element()
        } else {
            div().into_any_element()
        }
    }
}

/// Physical key identifier invariant across Shift state transitions (e.g. `1` and `!` share
/// AT scancode `(false, 0x02)`, so releasing Shift before releasing `1` still emits key-up for `!`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PhysicalKeyId {
    Scancode(bool, u8),
    Named(String),
}

pub const MAX_AGENT_CURSORS: usize = 16;

#[derive(Debug, Clone)]
pub struct CursorOverlay {
    pub x: i32,
    pub y: i32,
    pub action: String,
    pub label: String,
    pub from_x: Option<i32>,
    pub from_y: Option<i32>,
    pub run_id: Option<String>,
    pub agent_label: Option<String>,
    pub agent_color: Option<String>,
    pub expires_at: Instant,
}

/// Deterministic map key for simultaneous multi-agent viewport cursor reticles.
pub fn cursor_overlay_key(run_id: Option<&str>, agent_label: Option<&str>) -> String {
    if let Some(rid) = run_id.map(str::trim).filter(|s| !s.is_empty()) {
        return rid.to_string();
    }
    if let Some(lbl) = agent_label
        .map(sanitize_agent_label)
        .filter(|s| !s.is_empty())
    {
        return format!("mcp:{lbl}");
    }
    "default".to_string()
}

/// Inserts/updates an agent cursor overlay while preserving the bounded `MAX_AGENT_CURSORS` cap
/// (evicting the oldest expiring entry if full).
pub fn upsert_cursor_overlay(
    cursors: &mut HashMap<String, CursorOverlay>,
    overlay: CursorOverlay,
) {
    let key = cursor_overlay_key(overlay.run_id.as_deref(), overlay.agent_label.as_deref());
    if !cursors.contains_key(&key)
        && cursors.len() >= MAX_AGENT_CURSORS
        && let Some(oldest_key) = cursors
            .iter()
            .min_by_key(|(_, c)| c.expires_at)
            .map(|(k, _)| k.clone())
    {
        cursors.remove(&oldest_key);
    }
    cursors.insert(key, overlay);
}

/// Prunes expired multi-agent cursor overlays, returning `true` if any entry was removed.
pub fn prune_expired_cursors(
    cursors: &mut HashMap<String, CursorOverlay>,
    now: Instant,
) -> bool {
    let before = cursors.len();
    cursors.retain(|_, c| now < c.expires_at);
    cursors.len() != before
}

/// Picks the preferred live run for `session_id` (respecting `selected_run_id` when live on that
/// session, else preferring a run awaiting approval, else the first live run on that session).
pub fn pick_active_run_for_session<'a>(
    active_runs: &'a [AgentRunState],
    session_id: &str,
    selected_run_id: Option<&str>,
) -> Option<&'a AgentRunState> {
    if let Some(sel) = selected_run_id
        && let Some(found) = active_runs
            .iter()
            .find(|r| r.session_id == session_id && r.run_id == sel && r.status.is_live())
    {
        return Some(found);
    }
    active_runs
        .iter()
        .find(|r| r.session_id == session_id && r.status == AgentRunStatus::AwaitingApproval)
        .or_else(|| {
            active_runs
                .iter()
                .find(|r| r.session_id == session_id && r.status.is_live())
        })
        .or_else(|| active_runs.iter().find(|r| r.session_id == session_id))
}

#[derive(Debug, Clone)]
pub struct HudToast {
    pub text: String,
    pub kind: String,
    pub expires_at: Instant,
}

#[derive(Debug, Clone)]
pub struct DisplayModesCache {
    pub current_mode: Option<DisplayModeEntry>,
    pub current_dpi_scale_pct: Option<u32>,
    pub supported_modes: Vec<DisplayModeEntry>,
    pub modified: bool,
}

#[derive(Debug, Clone)]
pub struct PendingDisplayConfirm {
    pub session_id: String,
    pub monitor_index: u32,
    pub mode: Option<DisplayModeEntry>,
    pub dpi_scale_pct: Option<u32>,
    pub expires_at: Instant,
    pub last_rendered_secs: u64,
}

/// Computes target `(physical_width, physical_height, optional_dpi_scale_pct)` for the 1-click
/// "Match Window" display action from GPUI's logical viewport size and display scale factor.
/// On standard 100% displays (`scale_factor <= 1.05`), matches logical dimensions without changing
/// remote DPI. On HiDPI displays (`125%–200%`), scales to native physical pixels paired with the
/// nearest Windows DPI preset for crisp 1:1 text rendering.
pub fn compute_match_window_target(
    logical_w: f32,
    logical_h: f32,
    scale_factor: f32,
) -> (u32, u32, Option<u32>) {
    let sf = if scale_factor.is_finite() && scale_factor > 0.5 {
        scale_factor.clamp(1.0, 3.0)
    } else {
        1.0
    };
    if sf <= 1.05 {
        let w = (logical_w.round().clamp(800.0, 7680.0)) as u32;
        let h = (logical_h.round().clamp(600.0, 4320.0)) as u32;
        (w, h, None)
    } else {
        let w = ((logical_w * sf).round().clamp(800.0, 7680.0)) as u32;
        let h = ((logical_h * sf).round().clamp(600.0, 4320.0)) as u32;
        let target_pct = (sf * 100.0).round() as i32;
        let dpi_presets: [u32; 4] = [125, 150, 175, 200];
        let best_dpi = dpi_presets
            .into_iter()
            .min_by_key(|&p| (p as i32 - target_pct).abs())
            .unwrap_or(150);
        (w, h, Some(best_dpi))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayHighlightTarget {
    Region(String),
    ProtectedZone(usize),
    RegionWatcher(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionWatcherTriggerMode {
    VisualSettle,
    VisualChange,
    OcrMatch,
}

/// Local attended-support annotation tool mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotationToolMode {
    Laser,
    Draw,
}

/// Curated 4-color preset palette for on-screen laser pointer and freehand callout strokes.
pub const ANNOTATION_COLOR_PRESETS: [(u32, &str); 4] = [
    (0x00EF_4444, "Red"),
    (0x00F5_9E0B, "Amber"),
    (0x0038_BDF8, "Sky"),
    (0x0022_C55E, "Green"),
];

pub const LOCAL_LASER_HOLD_MS: u64 = 350;
pub const LOCAL_LASER_FADE_MS: u64 = 850;
pub const LOCAL_STROKE_HOLD_MS: u64 = 10_000;
pub const LOCAL_STROKE_FADE_MS: u64 = 2_000;
const LOCAL_MAX_STROKES: usize = 64;
const LOCAL_MAX_POINTS_PER_STROKE: usize = 512;

#[derive(Debug, Clone)]
pub struct LocalLaserOverlay {
    pub monitor_index: u32,
    pub x: i32,
    pub y: i32,
    pub color_rgb: u32,
    pub updated_at: Instant,
}

impl LocalLaserOverlay {
    pub fn opacity_at(&self, now: Instant) -> f32 {
        let ms = now.saturating_duration_since(self.updated_at).as_millis() as u64;
        if ms <= LOCAL_LASER_HOLD_MS {
            1.0
        } else if ms < LOCAL_LASER_HOLD_MS + LOCAL_LASER_FADE_MS {
            (1.0 - (ms - LOCAL_LASER_HOLD_MS) as f32 / (LOCAL_LASER_FADE_MS as f32)).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone)]
pub struct LocalStrokeOverlay {
    pub stroke_id: u64,
    pub monitor_index: u32,
    pub color_rgb: u32,
    pub thickness_px: u8,
    pub points: Vec<AnnotationPoint>,
    pub updated_at: Instant,
    pub finished: bool,
}

impl LocalStrokeOverlay {
    pub fn opacity_at(&self, now: Instant) -> f32 {
        let ms = now.saturating_duration_since(self.updated_at).as_millis() as u64;
        let hold = if self.finished {
            LOCAL_STROKE_HOLD_MS
        } else {
            15_000
        };
        if ms <= hold {
            1.0
        } else if ms < hold + LOCAL_STROKE_FADE_MS {
            (1.0 - (ms - hold) as f32 / (LOCAL_STROKE_FADE_MS as f32)).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// Shared local annotation scene rendered by isolated `LocalAnnotationOverlayView` entities.
#[derive(Default)]
pub struct LocalAnnotationScene {
    pub laser: Option<LocalLaserOverlay>,
    pub strokes: std::collections::VecDeque<LocalStrokeOverlay>,
}

impl LocalAnnotationScene {
    pub fn is_empty(&self) -> bool {
        self.laser.is_none() && self.strokes.is_empty()
    }

    pub fn clear(&mut self) {
        self.laser = None;
        self.strokes.clear();
    }
}

/// `(enabled, monitor_index, remote_w, remote_h)` updated lock-free on viewport render.
pub type LocalAnnotationRenderCtx = Rc<Cell<(bool, u32, u32, u32)>>;

/// Isolated GPUI view entity for 0 ms local vector rendering of laser pointer & freehand callout
/// strokes whenever `WDA_EXCLUDEFROMCAPTURE` excludes the host overlay from capture.
/// Keeps 60 Hz laser/draw pointer movement & fade animations completely decoupled from
/// Workbench, TopBar, Sidebar, and Markdown repaints!
pub struct LocalAnnotationOverlayView {
    scene: Rc<RefCell<LocalAnnotationScene>>,
    render_ctx: LocalAnnotationRenderCtx,
}

impl LocalAnnotationOverlayView {
    pub fn new(
        scene: Rc<RefCell<LocalAnnotationScene>>,
        render_ctx: LocalAnnotationRenderCtx,
    ) -> Self {
        Self { scene, render_ctx }
    }
}

impl Render for LocalAnnotationOverlayView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let (enabled, mon_idx, remote_w, remote_h) = self.render_ctx.get();
        if !enabled || remote_w == 0 || remote_h == 0 {
            return div().into_any_element();
        }
        let now_paint = Instant::now();
        let scene = self.scene.borrow();
        let laser_snap = scene
            .laser
            .as_ref()
            .filter(|l| l.monitor_index == mon_idx)
            .map(|l| (l.x as f32, l.y as f32, l.color_rgb, l.opacity_at(now_paint)))
            .filter(|(_, _, _, op)| *op > 0.001);
        struct LocalStrokePaint {
            rgb: u32,
            thick: f32,
            opacity: f32,
            pts: Vec<(f32, f32)>,
        }
        let strokes_snap: Vec<LocalStrokePaint> = scene
            .strokes
            .iter()
            .filter(|st| st.monitor_index == mon_idx && !st.points.is_empty())
            .filter_map(|st| {
                let opacity = st.opacity_at(now_paint);
                if opacity <= 0.001 {
                    return None;
                }
                let pts: Vec<(f32, f32)> =
                    st.points.iter().map(|p| (p.x as f32, p.y as f32)).collect();
                Some(LocalStrokePaint {
                    rgb: st.color_rgb,
                    thick: f32::from(st.thickness_px),
                    opacity,
                    pts,
                })
            })
            .collect();
        drop(scene);

        if laser_snap.is_none() && strokes_snap.is_empty() {
            return div().into_any_element();
        }

        canvas(
            move |bounds, _, _| bounds,
            move |bounds, _, window, _cx| {
                let ox: f32 = bounds.origin.x.into();
                let oy: f32 = bounds.origin.y.into();
                let bw: f32 = bounds.size.width.into();
                let bh: f32 = bounds.size.height.into();
                if bw <= 1.0 || bh <= 1.0 {
                    return;
                }
                let actual_sx = bw / remote_w as f32;
                let actual_sy = bh / remote_h as f32;
                let avg_s = ((actual_sx + actual_sy) * 0.5).clamp(0.35, 2.5);
                let rgb_alpha = |rgb: u32, a: f32| {
                    let aa = (a.clamp(0.0, 1.0) * 255.0).round() as u32;
                    rgba(((rgb & 0x00FF_FFFF) << 8) | (aa & 0xFF))
                };

                for stroke in &strokes_snap {
                    let (rgb, thick, op, pts) =
                        (stroke.rgb, stroke.thick, stroke.opacity, &stroke.pts);
                    let stroke_w = (thick * avg_s).max(2.0);
                    if pts.len() == 1 {
                        let cx_p = ox + pts[0].0 * actual_sx;
                        let cy_p = oy + pts[0].1 * actual_sy;
                        let r = (stroke_w * 0.6).max(2.0);
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(px(cx_p - r), px(cy_p - r)),
                                    size(px(r * 2.0), px(r * 2.0)),
                                ),
                                rgb_alpha(rgb, 0.94 * op),
                            )
                            .corner_radii(Corners::all(px(r))),
                        );
                    } else {
                        let mut halo = PathBuilder::stroke(px(stroke_w + 2.5));
                        halo.move_to(point(
                            px(ox + pts[0].0 * actual_sx),
                            px(oy + pts[0].1 * actual_sy),
                        ));
                        for p in &pts[1..] {
                            halo.line_to(point(
                                px(ox + p.0 * actual_sx),
                                px(oy + p.1 * actual_sy),
                            ));
                        }
                        if let Ok(path) = halo.build() {
                            window.paint_path(path, rgb_alpha(0x000C_0C0E, 0.42 * op));
                        }

                        let mut pb = PathBuilder::stroke(px(stroke_w));
                        pb.move_to(point(
                            px(ox + pts[0].0 * actual_sx),
                            px(oy + pts[0].1 * actual_sy),
                        ));
                        for p in &pts[1..] {
                            pb.line_to(point(
                                px(ox + p.0 * actual_sx),
                                px(oy + p.1 * actual_sy),
                            ));
                        }
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, rgb_alpha(rgb, 0.94 * op));
                        }
                    }
                }

                if let Some((lx, ly, rgb, op)) = laser_snap {
                    let cx_p = ox + lx * actual_sx;
                    let cy_p = oy + ly * actual_sy;
                    let outer_r = (16.0 * avg_s).clamp(10.0, 24.0);
                    let ring_r = (7.0 * avg_s).clamp(4.5, 11.0);
                    let core_r = (3.2 * avg_s).clamp(2.2, 5.5);
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(px(cx_p - outer_r), px(cy_p - outer_r)),
                                size(px(outer_r * 2.0), px(outer_r * 2.0)),
                            ),
                            rgb_alpha(rgb, 0.28 * op),
                        )
                        .corner_radii(Corners::all(px(outer_r))),
                    );
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(px(cx_p - ring_r), px(cy_p - ring_r)),
                                size(px(ring_r * 2.0), px(ring_r * 2.0)),
                            ),
                            rgb_alpha(rgb, 0.90 * op),
                        )
                        .corner_radii(Corners::all(px(ring_r))),
                    );
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(px(cx_p - core_r), px(cy_p - core_r)),
                                size(px(core_r * 2.0), px(core_r * 2.0)),
                            ),
                            rgb_alpha(0x00FF_FFFF, 0.95 * op),
                        )
                        .corner_radii(Corners::all(px(core_r))),
                    );
                }
            },
        )
        .size_full()
        .into_any_element()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ViewportDrawTarget {
    SavedRegion {
        /// Original Saved Region name when redrawing/editing an existing region.
        editing_name: Option<String>,
    },
    ProtectedZone {
        /// Original Protected Zone index when redrawing/editing an existing zone.
        editing_index: Option<usize>,
        /// Snapshot of the original Protected Zone when editing so external index shifts cannot
        /// silently overwrite a different zone.
        editing_original: Option<ProtectedZone>,
    },
    /// Interactive drag-to-select rectangle for a new Visual Region Watcher.
    RegionWatcher,
}

impl ViewportDrawTarget {
    pub fn new_protected_zone() -> Self {
        Self::ProtectedZone {
            editing_index: None,
            editing_original: None,
        }
    }

    pub fn edit_protected_zone(index: usize) -> Self {
        Self::ProtectedZone {
            editing_index: Some(index),
            editing_original: None,
        }
    }

    pub fn is_protected_zone(&self) -> bool {
        matches!(self, Self::ProtectedZone { .. })
    }

    pub fn is_region_watcher(&self) -> bool {
        matches!(self, Self::RegionWatcher)
    }

    pub fn is_editing(&self) -> bool {
        matches!(
            self,
            Self::SavedRegion {
                editing_name: Some(_)
            } | Self::ProtectedZone {
                editing_index: Some(_),
                ..
            }
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViewportDrawState {
    pub target: ViewportDrawTarget,
    /// Anchor point in remote desktop pixels while actively dragging.
    pub drag_start: Option<(i32, i32)>,
    /// Current pointer location in remote desktop pixels while actively dragging.
    pub drag_current: Option<(i32, i32)>,
    /// Normalized rectangle ready to save (or pre-seeded when editing an existing item).
    pub draft_rect: Option<ScreenRegion>,
}

pub const MIN_DRAW_RECT_PX: u32 = 8;

/// Normalizes two remote-desktop drag coordinates (from any drag direction/quadrant) into a
/// clamped `ScreenRegion` inside `[0, remote_w] × [0, remote_h]`, rejecting accidental clicks
/// smaller than `MIN_DRAW_RECT_PX` (8×8 px).
pub fn normalize_drag_rect(
    a: (i32, i32),
    b: (i32, i32),
    remote_w: u32,
    remote_h: u32,
) -> Option<ScreenRegion> {
    if remote_w < MIN_DRAW_RECT_PX || remote_h < MIN_DRAW_RECT_PX {
        return None;
    }
    let max_x = i32::try_from(remote_w).unwrap_or(i32::MAX);
    let max_y = i32::try_from(remote_h).unwrap_or(i32::MAX);
    let ax = a.0.clamp(0, max_x);
    let ay = a.1.clamp(0, max_y);
    let bx = b.0.clamp(0, max_x);
    let by = b.1.clamp(0, max_y);
    let x1 = ax.min(bx);
    let y1 = ay.min(by);
    let x2 = ax.max(bx);
    let y2 = ay.max(by);
    let width = u32::try_from(x2 - x1).ok()?;
    let height = u32::try_from(y2 - y1).ok()?;
    if width < MIN_DRAW_RECT_PX || height < MIN_DRAW_RECT_PX {
        return None;
    }
    let x = u32::try_from(x1).ok()?;
    let y = u32::try_from(y1).ok()?;
    Some(ScreenRegion {
        x,
        y,
        width,
        height,
    })
}

/// Clips an arbitrary rectangle `(x, y, w, h)` against the live desktop bounds
/// `[0, remote_w) × [0, remote_h)`, returning `None` when completely off-screen or empty.
pub fn clip_rect_to_desktop(
    x: i64,
    y: i64,
    w: u32,
    h: u32,
    remote_w: u32,
    remote_h: u32,
) -> Option<ScreenRegion> {
    if w == 0 || h == 0 || remote_w == 0 || remote_h == 0 {
        return None;
    }
    let rw = i64::from(remote_w);
    let rh = i64::from(remote_h);
    let x0 = x.clamp(0, rw);
    let y0 = y.clamp(0, rh);
    let x1 = x.saturating_add(i64::from(w)).clamp(0, rw);
    let y1 = y.saturating_add(i64::from(h)).clamp(0, rh);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(ScreenRegion {
        x: u32::try_from(x0).ok()?,
        y: u32::try_from(y0).ok()?,
        width: u32::try_from(x1 - x0).ok()?,
        height: u32::try_from(y1 - y0).ok()?,
    })
}

/// Converts a stored `ProtectedZone` into a non-negative draft `ScreenRegion` while preserving
/// its half-open right/bottom edges (`[x, x+width) × [y, y+height)`) if `x` or `y` was negative.
pub fn preseed_protected_zone_rect(z: &ProtectedZone) -> Option<ScreenRegion> {
    let x0 = i64::from(z.x);
    let y0 = i64::from(z.y);
    let x1 = x0.saturating_add(i64::from(z.width));
    let y1 = y0.saturating_add(i64::from(z.height));
    let clamped_x0 = x0.max(0);
    let clamped_y0 = y0.max(0);
    if x1 <= clamped_x0 || y1 <= clamped_y0 {
        return None;
    }
    Some(ScreenRegion {
        x: u32::try_from(clamped_x0).ok()?,
        y: u32::try_from(clamped_y0).ok()?,
        width: u32::try_from(x1 - clamped_x0).ok()?,
        height: u32::try_from(y1 - clamped_y0).ok()?,
    })
}

/// Validates a Saved Region create/rename commit using Unicode case-folding (`.to_lowercase()`),
/// preventing silent overwrites of a different region and preventing case-only Unicode renames
/// from triggering a post-upsert delete. Returns `Ok(Some(old_name))` only when `old_name`
/// differs case-insensitively from `new_name` and must be removed after upsert.
pub fn validate_saved_region_commit(
    existing: &[SavedRegion],
    editing_name: Option<&str>,
    new_name: &str,
) -> Result<Option<String>, String> {
    let clean = new_name.trim();
    if clean.is_empty() {
        return Err("Enter a name before saving".to_string());
    }
    let new_lower = clean.to_lowercase();
    let editing_lower = editing_name.map(|s| s.trim().to_lowercase());

    if let Some(collision) = existing
        .iter()
        .find(|r| r.name.to_lowercase() == new_lower)
        && editing_lower.as_deref() != Some(new_lower.as_str())
    {
        return Err(format!(
            "A saved region named \"{}\" already exists — choose another name",
            collision.name
        ));
    }

    let delete_old = editing_name
        .map(str::trim)
        .filter(|old| !old.is_empty() && old.to_lowercase() != new_lower)
        .map(str::to_string);
    Ok(delete_old)
}

/// Validates a Protected Zone create/edit commit against live zones, resolving external index
/// shifts via `editing_original` and rejecting duplicate names (Unicode case-insensitive).
/// Returns `Ok(Some(idx))` when updating in place or `Ok(None)` when appending a new zone.
pub fn validate_protected_zone_commit(
    existing: &[ProtectedZone],
    editing_index: Option<usize>,
    editing_original: Option<&ProtectedZone>,
    new_name: &str,
) -> Result<Option<usize>, String> {
    let clean = new_name.trim();
    if clean.is_empty() {
        return Err("Enter a name before saving".to_string());
    }
    let resolved_idx = match (editing_index, editing_original) {
        (Some(idx), Some(orig)) if existing.get(idx) == Some(orig) => Some(idx),
        (_, Some(orig)) => existing.iter().position(|z| z == orig),
        (Some(idx), None) if idx < existing.len() => Some(idx),
        _ => None,
    };
    let new_lower = clean.to_lowercase();
    if let Some((_, collision)) = existing
        .iter()
        .enumerate()
        .find(|(ix, z)| Some(*ix) != resolved_idx && z.name.to_lowercase() == new_lower)
    {
        return Err(format!(
            "A protected zone named \"{}\" already exists — choose another name",
            collision.name
        ));
    }
    Ok(resolved_idx)
}

/// Suggests a unique default name (`region_1`, `zone_1`, ...) avoiding Unicode case-insensitive collisions.
pub fn suggest_unique_overlay_name(prefix: &str, existing: &[String]) -> String {
    for n in 1usize..=9999 {
        let candidate = format!("{prefix}_{n}");
        let cand_lower = candidate.to_lowercase();
        if !existing.iter().any(|e| e.to_lowercase() == cand_lower) {
            return candidate;
        }
    }
    format!("{prefix}_new")
}

/// Ensures a save-dialog destination path carries the expected DVR export file extension without
/// clobbering dots in stems (e.g., `qa.run1` -> `qa.run1.webp`, `demo.` -> `demo.webp`,
/// `demo.WEBP` -> `demo.WEBP`) and without turning trailing-separator directory paths into dotfiles.
pub fn ensure_export_extension(
    path: &std::path::Path,
    format: DvrExportFormat,
) -> std::path::PathBuf {
    let raw_str = path.to_string_lossy();
    if raw_str.is_empty() || raw_str.ends_with(['\\', '/']) {
        return path.to_path_buf();
    }
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return path.to_path_buf();
    };
    let expected = format.extension();
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(expected))
    {
        return path.to_path_buf();
    }
    let trimmed_name = file_name.trim_end_matches('.');
    if trimmed_name.is_empty() {
        return path.to_path_buf();
    }
    path.with_file_name(format!("{trimmed_name}.{expected}"))
}

pub struct HostModalInputs {
    pub pairing_uri: Entity<InputState>,
    pub name: Entity<InputState>,
    pub description: Entity<InputState>,
    pub tags: Entity<InputState>,
    pub hostname: Entity<InputState>,
    pub port: Entity<InputState>,
    pub username: Entity<InputState>,
    pub password: Entity<InputState>,
    pub domain: Entity<InputState>,
    pub width: Entity<InputState>,
    pub height: Entity<InputState>,
    pub dpi: Entity<InputState>,
    pub mac_address: Entity<InputState>,
    pub wol_broadcast: Entity<InputState>,
    pub ssh_jump_host: Entity<InputState>,
    pub ssh_jump_port: Entity<InputState>,
    pub ssh_username: Entity<InputState>,
    pub ssh_key_path: Entity<InputState>,
    pub ssh_key_passphrase: Entity<InputState>,
    pub ssh_password: Entity<InputState>,
    pub ssh_pinned_host_key: Entity<InputState>,
    pub rdp_shared_dir: Entity<InputState>,
}

pub struct ControlInputs {
    pub type_text: Entity<TextareaState>,
    pub region_name: Entity<InputState>,
    pub region_x: Entity<InputState>,
    pub region_y: Entity<InputState>,
    pub region_w: Entity<InputState>,
    pub region_h: Entity<InputState>,
    pub zone_name: Entity<InputState>,
    pub zone_x: Entity<InputState>,
    pub zone_y: Entity<InputState>,
    pub zone_w: Entity<InputState>,
    pub zone_h: Entity<InputState>,
    pub blocked_hotkey: Entity<InputState>,
    pub watcher_name: Entity<InputState>,
    pub watcher_ocr_pattern: Entity<InputState>,
    pub key_deck_label: Entity<InputState>,
    pub key_deck_chord: Entity<InputState>,
    pub key_deck_desc: Entity<InputState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyDeckScope {
    Global,
    ThisHost,
}

pub struct ProviderInputs {
    pub anthropic_key: Entity<InputState>,
    pub anthropic_base_url: Entity<InputState>,
    pub anthropic_model: Entity<InputState>,
    pub anthropic_max_tokens: Entity<InputState>,
    pub anthropic_thinking: Entity<InputState>,

    pub openai_model: Entity<InputState>,
    pub openai_api_key: Entity<InputState>,
    pub openai_oauth_token: Entity<InputState>,
    pub openai_base_url: Entity<InputState>,
    pub openai_codex_base_url: Entity<InputState>,

    pub gemini_key: Entity<InputState>,
    pub gemini_base_url: Entity<InputState>,
    pub gemini_model: Entity<InputState>,
    pub gemini_max_tokens: Entity<InputState>,
    pub gemini_thinking: Entity<InputState>,

    pub openai_compat_key: Entity<InputState>,
    pub openai_compat_base_url: Entity<InputState>,
    pub openai_compat_model: Entity<InputState>,
    pub openai_compat_api_version: Entity<InputState>,
    pub openai_compat_max_tokens: Entity<InputState>,

    pub harness_binary: Entity<InputState>,
    pub harness_model: Entity<InputState>,
    pub harness_extra_args: Entity<InputState>,
    pub harness_custom_cmd: Entity<InputState>,
    pub harness_custom_mins: Entity<InputState>,

    pub ollama_base_url: Entity<InputState>,
    pub ollama_model: Entity<InputState>,
    pub ollama_num_ctx: Entity<InputState>,
    pub ollama_keep_alive: Entity<InputState>,
    pub ollama_pull_model: Entity<InputState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybookScopeFilter {
    ThisHost,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybookEditorKind {
    Prompt,
    ActionSequence,
}

pub struct PlaybookEditorInputs {
    pub name: Entity<InputState>,
    pub description: Entity<InputState>,
    pub body: Entity<TextareaState>,
}

/// Dedicated GPUI input entities for Multi-Agent Co-Agent composer and Shared Coordination Board,
/// strictly mounted only inside `sidebar/agent_tab.rs` (zero duplicate `Entity<InputState>` mounts).
pub struct AgentCoopInputs {
    pub co_agent_label: Entity<InputState>,
    pub co_agent_goal: Entity<TextareaState>,
    pub coop_board_note: Entity<InputState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CoAgentScopeDraft {
    #[default]
    FullDesktop,
    SavedRegion(String),
    Window {
        hwnd: u64,
        title: String,
        process_name: Option<String>,
    },
}

pub struct PlaybookEditorParamDraft {
    pub name: String,
    pub label: Option<String>,
    pub description: Option<String>,
    pub required: bool,
    pub secret: bool,
    pub default_input: Entity<InputState>,
}

pub struct PlaybookRunnerState {
    pub playbook_id: String,
    pub fields: Vec<(PlaybookParam, Entity<InputState>)>,
    pub _subscriptions: Vec<gpui::Subscription>,
}

pub struct FleetDispatchUiState {
    pub playbook_id: String,
    pub selected_host_ids: HashSet<String>,
    pub fields: Vec<(PlaybookParam, Entity<InputState>)>,
    pub _subscriptions: Vec<gpui::Subscription>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecorderUiMode {
    Recording,
    Review,
}

pub struct PlaybookRecordingReviewInputs {
    pub name: Entity<InputState>,
    pub description: Entity<InputState>,
    /// Per-step parameter inputs keyed by `RecordedStep.id`: `(param_name_input, default_value_input)`.
    pub step_param_inputs: HashMap<u64, (Entity<InputState>, Entity<InputState>)>,
    /// Live change subscriptions for parameter name inputs so Review labels & collision checks stay current.
    pub _subscriptions: Vec<gpui::Subscription>,
}

pub struct PlaybookRecordingState {
    pub recording_id: u64,
    pub mode: RecorderUiMode,
    pub session_id: String,
    pub host_id: String,
    pub recorder: PlaybookRecorder,
    pub host_scoped: bool,
    pub pause_before_submit: bool,
    pub pending_uia_snaps: usize,
    pub last_click_on_secondary_monitor: bool,
    pub error: Option<String>,
    pub inputs: PlaybookRecordingReviewInputs,
}

/// Tracks an open secondary pop-out GPUI monitor window so focus, grab slot lifecycle,
/// preference sync, and subscription cleanup stay 100% deterministic without ever calling
/// `Entity::read(cx)` on a leased `MonitorWindowView`.
pub struct OpenMonitorWindowEntry {
    pub window: AnyWindowHandle,
    pub view: Entity<MonitorWindowView>,
    pub window_hwnd: isize,
    pub grab_slot: usize,
    pub grab_enabled: Arc<AtomicBool>,
}

type PendingSessionThumbnails = Arc<Mutex<Vec<(String, u64, Arc<RenderImage>)>>>;

/// Orders remote displays left-to-right (breaking ties top-to-bottom, then monitor index)
/// to match the remote Windows virtual desktop layout in Side-by-Side mode.
pub fn sort_monitors_by_layout(monitors: &[MonitorInfo]) -> Vec<MonitorInfo> {
    let mut sorted = monitors.to_vec();
    sorted.sort_by_key(|m| (m.x, m.y, m.index));
    sorted
}

/// Selects up to `MAX_SUBSCRIBED_MONITORS` (4) layout-ordered displays for Side-by-Side mode,
/// guaranteeing that `active_monitor_index` and any already-open pop-out monitors are always
/// preserved inside the 4-monitor subscription budget (zero black tiles, zero pop-out eviction).
pub fn select_side_by_side_monitors(
    remote_monitors: &[MonitorInfo],
    active_monitor_index: u32,
    open_popouts: &[u32],
) -> Vec<u32> {
    let ordered = sort_monitors_by_layout(remote_monitors);
    let mut allowed: Vec<u32> = Vec::with_capacity(MAX_SUBSCRIBED_MONITORS);
    let mut push_valid = |idx: u32| {
        if allowed.len() < MAX_SUBSCRIBED_MONITORS
            && !allowed.contains(&idx)
            && ordered.iter().any(|m| m.index == idx)
        {
            allowed.push(idx);
        }
    };
    push_valid(active_monitor_index);
    let mut popouts_sorted = open_popouts.to_vec();
    popouts_sorted.sort_unstable();
    for idx in popouts_sorted {
        push_valid(idx);
    }
    for m in &ordered {
        push_valid(m.index);
    }
    ordered
        .into_iter()
        .map(|m| m.index)
        .filter(|idx| allowed.contains(idx))
        .collect()
}

/// Computes the exact `0x2B SubscribeMonitors` subscription list for a Native session.
/// Returns an empty `Vec` in single-monitor mode (zero pop-outs and Side-by-Side off) so the
/// host never spawns stray secondary DXGI capture streams on `--monitor N` hosts or REST/UI
/// display switches. Filters out hot-unplugged monitors when `remote_monitors` is populated.
pub fn compute_desired_monitor_subscriptions(
    remote_monitors: &[MonitorInfo],
    active_monitor_index: u32,
    open_popouts: &[u32],
    side_by_side_monitors: &[u32],
) -> Vec<u32> {
    let valid_mon = |idx: u32| {
        remote_monitors.is_empty() || remote_monitors.iter().any(|m| m.index == idx)
    };
    let mut popout_indices: Vec<u32> = open_popouts
        .iter()
        .copied()
        .filter(|&idx| valid_mon(idx))
        .collect();
    popout_indices.sort_unstable();
    popout_indices.dedup();

    let sbs_indices: Vec<u32> = side_by_side_monitors
        .iter()
        .copied()
        .filter(|&idx| valid_mon(idx))
        .collect();

    if popout_indices.is_empty() && sbs_indices.is_empty() {
        return Vec::new();
    }

    let mut desired: Vec<u32> = Vec::with_capacity(MAX_SUBSCRIBED_MONITORS);
    let push_unique = |list: &mut Vec<u32>, idx: u32| {
        if list.len() < MAX_SUBSCRIBED_MONITORS && !list.contains(&idx) {
            list.push(idx);
        }
    };
    push_unique(&mut desired, active_monitor_index);
    for idx in popout_indices {
        push_unique(&mut desired, idx);
    }
    for idx in sbs_indices {
        push_unique(&mut desired, idx);
    }
    desired
}

/// Pure-Rust geometry helper returning the 5 Windows Ink stylus exclusion rects for the main
/// viewport (`[top_hud, bottom_hud, chat_drawer, annot_toolbar, shell_drawer]`), sharing the exact
/// stacked Support Chat + Remote Shell layout math used by `viewport.rs` so stylus taps on overlay
/// chrome never bleed through onto the remote desktop.
#[allow(clippy::too_many_arguments)]
pub fn compute_viewport_pen_exclusion_rects(
    vb: Bounds<Pixels>,
    show_pill: bool,
    has_rec_hud: bool,
    has_watcher_alert: bool,
    has_sbs_bar: bool,
    has_hud_toast: bool,
    chat_visible: bool,
    annot_visible: bool,
    shell_visible: bool,
    shell_expanded: bool,
) -> [Option<(f32, f32, f32, f32)>; 5] {
    let ox: f32 = vb.origin.x.into();
    let oy: f32 = vb.origin.y.into();
    let w: f32 = vb.size.width.into();
    let h: f32 = vb.size.height.into();
    let cx = ox + w * 0.5;
    let top_hud = if show_pill || has_rec_hud || has_watcher_alert {
        let mut bottom_off = if show_pill {
            52.0
        } else if has_sbs_bar {
            36.0
        } else {
            12.0
        };
        if has_rec_hud {
            bottom_off += 46.0;
        }
        if has_watcher_alert {
            bottom_off += 46.0;
        }
        let top_off = if show_pill {
            0.0
        } else if has_sbs_bar {
            32.0
        } else {
            8.0
        };
        let half_w = (w * 0.45).min(360.0);
        Some((
            cx - half_w,
            oy + top_off,
            cx + half_w,
            (oy + bottom_off).min(oy + h),
        ))
    } else {
        None
    };
    let bottom_hud = if has_hud_toast {
        let half_w = (w * 0.45).min(320.0);
        Some((cx - half_w, (oy + h - 64.0).max(oy), cx + half_w, oy + h))
    } else {
        None
    };
    let chat_drawer = if chat_visible {
        let (dw, dh, chat_bottom) = crate::shell_drawer::support_chat_drawer_layout(
            w,
            h,
            shell_visible,
            shell_expanded,
        );
        let right = ox + w - 14.0;
        let bottom = (oy + h - chat_bottom).max(oy);
        Some((
            (right - dw).max(ox),
            (bottom - dh).max(oy),
            right,
            bottom,
        ))
    } else {
        None
    };
    let annot_toolbar = if annot_visible {
        let half_w = (w * 0.45).min(280.0);
        let top_off = if show_pill { 52.0 } else { 10.0 };
        Some((
            cx - half_w,
            oy + top_off,
            cx + half_w,
            (oy + top_off + 46.0).min(oy + h),
        ))
    } else {
        None
    };
    let shell_drawer = if shell_visible {
        let sh = crate::shell_drawer::shell_drawer_height(shell_expanded, h);
        let left = (ox + 12.0).min(ox + w);
        let right = (ox + w - 12.0).max(left);
        let bottom = (oy + h - 12.0).max(oy);
        let top = (bottom - sh).max(oy);
        Some((left, top, right, bottom))
    } else {
        None
    };
    [top_hud, bottom_hud, chat_drawer, annot_toolbar, shell_drawer]
}

/// Per-session isolated UI view preferences restored whenever switching tabs (Spec v1.0 §10 & AC 05).
#[derive(Debug, Clone)]
pub struct SessionViewState {
    pub scale_mode: ScaleMode,
    pub show_grid: bool,
    pub show_overlays: bool,
    pub support_chat_open: bool,
    pub shell_drawer_open: bool,
    pub last_focused_seq: u64,
}

/// Active floating popover / menu anchored beneath the Title Bar or Session Row.
/// Replacing scattered booleans guarantees mutually exclusive menus and clean dismissal on host switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveChromePopover {
    ConnectionDiagnostics,
    ModeMenu,
    InputMenu,
    ScalingMenu,
    MoreMenu,
    RecordingControls,
    SessionOverflowPicker,
    NewSessionPicker,
    TabContextMenu { session_id: String },
    TabCloseConfirm { session_id: String },
    Clipboard,
    Grid,
    Zones,
    Audio,
    Help,
    LanguagePicker,
}

/// Stable keyboard focus target across both chrome rows (preserved by ID across layout resizes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChromeFocusTarget {
    Brand,
    ConnectionStatus,
    Mode(ControlMode),
    ModeDropdown,
    TakeOver,
    Recording,
    Input,
    Scaling,
    More,
    CommandPalette,
    Help,
    HomeTab,
    SessionTab(String),
    OverflowPicker,
    NewSession,
    Panel(crate::topbar::PanelItemKind),
}

/// Human takeover acknowledgment lifecycle per session (Spec v1.0 §06).
#[derive(Debug, Clone)]
pub enum TakeoverUiState {
    Pending { started_at: Instant },
    Failed { message: String },
}

/// Video recording transitional/error UI states distinct from active recording timer (Spec v1.0 §07).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingUiPhase {
    Starting,
    Finishing,
    Failed { host_name: String, reason: String },
}

/// Rolling 5-second QUIC packet-loss tracker per session for transport degradation checks.
#[derive(Debug, Clone)]
pub struct QuicLossTracker {
    pub window_started: Instant,
    pub baseline_lost: u64,
    pub recent_delta: u64,
}

impl QuicLossTracker {
    pub fn update(&mut self, cumulative_lost: u64, now: Instant) -> u64 {
        if now.duration_since(self.window_started) >= Duration::from_secs(5) {
            self.window_started = now;
            self.baseline_lost = cumulative_lost;
            self.recent_delta = 0;
        } else {
            self.recent_delta = cumulative_lost.saturating_sub(self.baseline_lost);
        }
        self.recent_delta
    }
}

/// Computes the next session tab to activate after closing `closing_sid`:
/// right neighbor first, then left neighbor, then `None` (Home) per Spec v1.0 §05.
pub fn pick_next_tab_after_close(session_ids: &[String], closing_sid: &str) -> Option<String> {
    let idx = session_ids.iter().position(|id| id == closing_sid)?;
    if idx + 1 < session_ids.len() {
        Some(session_ids[idx + 1].clone())
    } else if idx > 0 {
        Some(session_ids[idx - 1].clone())
    } else {
        None
    }
}

pub struct VersyxDeskWorkbench {
    pub tokio_rt: Arc<tokio::runtime::Runtime>,
    pub server_bind_host: String,
    pub server_port: u16,

    // Cached snapshots (avoids locking CONFIG_STORE / fs::read_dir inside render())
    pub hosts: Vec<HostPublicConfig>,
    pub sessions: Vec<SessionInfo>,
    pub sanitized_config: SanitizedConfig,
    pub active_session_id: Option<String>,
    pub active_session: Option<Arc<DesktopSession>>,
    pub active_host_regions: Vec<SavedRegion>,
    pub active_host_guardrails: HostGuardrails,
    /// Active AI run scoped to `active_session_id` (if any).
    pub active_run: Option<AgentRunState>,
    /// All active AI runs across every open session simultaneously.
    pub active_runs: Vec<AgentRunState>,
    pub run_history: Vec<AgentRunState>,
    /// Unified pending approvals across ALL open sessions (built-in Co-Pilot + external MCP).
    pub all_pending_approvals: Vec<PendingApprovalItem>,
    /// Active and recent multi-host Fleet Playbook dispatches.
    pub fleet_runs: Vec<FleetDispatchRun>,
    pub fleet_drawer: Option<FleetDispatchUiState>,
    /// Visual Region Watchers & Smart Alerts across all open sessions.
    pub all_watchers: Vec<RegionWatcherInfo>,
    pub watcher_alerts: Vec<RegionWatcherAlert>,
    seen_toast_alert_ids: HashSet<String>,
    pub desktop_notifier: DesktopNotifier,
    _notify_click_task: Task<()>,
    pub watcher_form_open: bool,
    pub watcher_draft_region: Option<ScreenRegion>,
    pub watcher_draft_region_name: Option<String>,
    pub watcher_draft_mode: RegionWatcherTriggerMode,
    pub watcher_draft_ocr_mode: OcrMatchMode,
    pub watcher_draft_case_sensitive: bool,
    pub watcher_draft_invert: bool,
    pub watcher_draft_quiet_ms: u64,
    pub watcher_draft_poll_ms: u64,
    pub watcher_draft_repeating: bool,
    pub watcher_draft_notify_toast: bool,
    pub watcher_draft_playbook_id: Option<String>,
    pub watcher_form_error: Option<String>,
    pub mcp_activities: Vec<McpActivityRecord>,
    pub timeline_frames: Vec<TimelineFrame>,
    pub transferred_files: Vec<TransferredFileInfo>,
    pub active_transfers: Vec<FileTransferProgressInfo>,
    pub remote_files: Vec<RemoteFileEntry>,
    pub remote_transfers_dir: Option<String>,
    pub remote_files_loading: bool,
    pub remote_files_loaded: bool,
    pub remote_files_expanded: bool,
    pub remote_files_error: Option<String>,
    pub recorded_actions: Vec<RecordedAction>,

    // Dedicated 60fps framebuffer & remote cursor view entities (avoids re-rendering TopBar/Sidebar/Markdown)
    pub desktop_frame_view: Entity<DesktopFrameView>,
    pub remote_cursor_view: Entity<RemoteCursorView>,
    pub remote_cursor_render_ctx: Rc<Cell<(bool, u32, u32)>>,
    pub remote_cursor_local_pos: Rc<Cell<Option<Point<Pixels>>>>,
    pub remote_cursor_sync: bool,
    remote_cursor_sync_tx: tokio::sync::watch::Sender<bool>,
    pub remote_cursor_style: CursorStyle,
    pub remote_cursor_has_custom_image: bool,
    pub remote_cursor_hide_os: bool,
    pub viewport_canvas_hovered: bool,
    pub hover_coords_view: Entity<HoverCoordsView>,
    frame_watcher_task: Option<Task<()>>,
    cursor_watcher_task: Option<Task<()>>,

    // Multi-monitor simultaneous viewing (Pop-Out windows & Side-by-Side stage)
    pub open_monitor_windows: HashMap<(String, u32), OpenMonitorWindowEntry>,
    pending_monitor_windows: HashMap<(String, u32), usize>,
    pub side_by_side_monitors: Vec<u32>,
    pub secondary_frame_views: HashMap<u32, Entity<DesktopFrameView>>,
    pub secondary_annotation_views:
        HashMap<u32, (Entity<LocalAnnotationOverlayView>, LocalAnnotationRenderCtx)>,
    secondary_frame_tasks: HashMap<u32, Task<()>>,
    pub secondary_canvas_bounds: HashMap<u32, Rc<Cell<Option<Bounds<Pixels>>>>>,
    pub hovered_monitor_index: Option<u32>,

    // Mission Control live session thumbnails (320×180 GPU textures, freed immediately on attach)
    pub session_thumbnails: HashMap<String, (u64, Arc<RenderImage>)>,
    pending_session_thumbnails: PendingSessionThumbnails,
    last_thumbnail_refresh: Option<Instant>,
    thumbnail_refresh_in_flight: Arc<AtomicBool>,

    pub viewport_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub viewport_canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub viewport_focus: FocusHandle,
    pub window_hwnd: isize,
    pub is_fullscreen: bool,
    pub keyboard_grab_enabled: bool,
    pub keyboard_grab_auto_engaged: bool,
    pub pending_fullscreen_auto_grab: bool,
    pub keyboard_grab_escape_chord: KeyboardGrabEscapeChord,
    pub auto_grab_in_fullscreen: bool,
    pub fullscreen_pill_pinned: bool,
    pub fullscreen_pill_visible: bool,
    pub fullscreen_pill_hovered: bool,
    pub fullscreen_pill_hide_at: Option<Instant>,
    keyboard_grab: KeyboardGrabManager,
    _grab_event_task: Task<()>,
    grab_drain_task: Option<Task<()>>,
    pub relative_mouse_locked: bool,
    relative_mouse_auto_engaged_grab: bool,
    pub relative_mouse_sensitivity_pct: u16,
    relative_mouse: RelativeMouseManager,
    _rel_mouse_event_task: Task<()>,
    pub pinch_gesture_mode: PinchGestureMode,
    pen_input: PenInputManager,
    last_stylus_detected: bool,
    pub scroll_acc: PrecisionScrollAccumulator,
    scroll_acc_monitor: Option<u32>,
    pub pinch_wheel_acc: PinchWheelAccumulator,
    pinch_active: Option<(u32, i32, i32, u8)>,
    pinch_legacy_ctrl_held: bool,
    pub f11_key_held: bool,
    last_f11_event: Option<Instant>,
    pub grabbed_pressed_keys: HashSet<u32>,
    grabbed_win_combo_used: bool,
    pub pressed_mouse_mask: u8,
    pub held_modifier_syms: HashSet<u32>,
    /// Tracks exact X11 keysym sent on KeyDown per physical key so Shift-release ordering never leaves stuck keys.
    pub pressed_keys: HashMap<PhysicalKeyId, u32>,
    /// Keys whose KeyDown was consumed locally by overlay dismissal/commit (suppresses orphan remote KeyUp).
    suppressed_keyups: HashSet<String>,
    pub prev_mods: Modifiers,
    pub prev_capslock: bool,
    pub hover_coords: Option<(i32, i32)>,
    pub last_hover_notify: Instant,
    pub last_hover_send: Instant,
    pub tick_counter: u64,

    // View controls
    pub scale_mode: ScaleMode,
    pub show_grid: bool,
    pub show_overlays: bool,
    pub hovered_overlay: Option<OverlayHighlightTarget>,
    pub viewport_draw: Option<ViewportDrawState>,
    pub draw_name_input: Entity<InputState>,
    pub grid_hue: f32,
    pub grid_sat: f32,
    pub grid_val: f32,
    pub grid_color_mode: ColorInputMode,
    pub grid_mode_dropdown_open: bool,
    pub grid_dragging: GridColorDrag,
    pub grid_spectrum_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub grid_slider_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub grid_spectrum_image: Arc<RenderImage>,
    pub grid_hex_input: Entity<InputState>,
    pub grid_ch1_input: Entity<InputState>,
    pub grid_ch2_input: Entity<InputState>,
    pub grid_ch3_input: Entity<InputState>,
    pub grid_last_synced_hex: String,
    pub grid_last_synced_channels: [String; 3],
    pub show_sidebar: bool,
    pub sidebar_tab: SidebarTab,
    pub providers_subtab: ProvidersSubTab,
    pub sidebar_resizable: Entity<ResizableState>,

    // v1.0 Title Bar & Session Row chrome state, popovers, focus & per-session isolation
    pub active_chrome_popover: Option<ActiveChromePopover>,
    pub popover_anchor_x: Option<f32>,
    pub popover_anchor_y: Option<f32>,
    pub popover_selected_idx: usize,
    pub popover_opener_focus: Option<ChromeFocusTarget>,
    pub language_picker_scroll: ScrollHandle,
    pub mc_language_trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub chrome_focus: FocusHandle,
    pub chrome_focus_target: Option<ChromeFocusTarget>,
    pub chrome_layout_resolver: crate::topbar::ChromeLayoutResolver,
    pub chrome_measure_cache: crate::topbar::ChromeMeasureCache,
    pub last_chrome_layout: Option<crate::topbar::ResolvedChromeLayout>,
    pub language_pref: versyxdesk_core::i18n::LanguagePreference,
    pub os_detected_locale: versyxdesk_core::i18n::Locale,
    pub resolved_language: versyxdesk_core::i18n::ResolvedLanguage,
    pub session_picker_input: Entity<InputState>,
    pub new_session_picker_input: Entity<InputState>,
    pub pressed_tab_id: Option<String>,
    pub session_view_states: HashMap<String, SessionViewState>,
    session_focus_seq_counter: u64,
    pub taking_over_sessions: HashMap<String, TakeoverUiState>,
    pub recording_ui_phase: HashMap<String, RecordingUiPhase>,
    quic_loss_trackers: HashMap<String, QuicLossTracker>,
    last_synced_window_title: String,

    // Mission Control Scale (instant search, tag filtering/grouping, optional reachability probes)
    pub mc_search_input: Entity<InputState>,
    pub mc_selected_tag: Option<String>,
    pub mc_group_by_tag: bool,
    pub probe_host_reachability: bool,
    pub host_reachability: HashMap<String, HostReachabilityInfo>,
    pub reachability_probing: bool,
    reachability_probe_gen: u64,
    reachability_probe_abort: Option<tokio::task::AbortHandle>,
    last_reachability_probe_at: Option<Instant>,

    // Global Ctrl+K Command Palette
    pub command_palette_open: bool,
    pub command_palette_input: Entity<InputState>,
    pub command_palette_selected: usize,
    pub command_palette_scroll: ScrollHandle,
    pending_clear_command_palette_input: bool,
    pub audio_volume_dragging: bool,
    pub audio_slider_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub audio_muted: bool,
    pub audio_volume_percent: u8,
    pub last_nonzero_audio_volume: u8,
    pub audio_player: ClientAudioPlayer,
    pub clipboard_auto_sync: bool,
    pub clipboard_watcher: ClientClipboardWatcher,
    was_reconnecting: bool,
    /// Per-session tracking of `(previous_host_version)` while a 1-click remote host update is
    /// active so switching sessions never leaks/blocks tracking and post-reconnect version bumps
    /// always show a clean confirmation toast (even if broadcast events lag).
    pending_remote_updates: HashMap<String, Option<String>>,
    /// Per-session dismissed terminal (`Failed` / `UpToDate`) remote update payload so operators
    /// can dismiss stale banners while any new status automatically reappears.
    pub dismissed_remote_update_status: HashMap<String, HostUpdateStatusPayload>,

    // Client update & security vault state
    pub update_modal_open: bool,
    pub help_drawer_open: bool,
    pub help_drawer_tab: HelpDrawerTab,
    pub vault_status: VaultPublicStatus,
    pub vault_modal_open: bool,
    pub vault_modal_tab: VaultModalTab,
    pub vault_hello_availability: Option<WindowsHelloAvailability>,
    pub vault_draft_mode: VaultLockMode,
    pub vault_draft_hello_quick_unlock: bool,
    pub vault_draft_auto_lock_minutes: Option<u32>,
    pub vault_draft_disconnect_on_lock: bool,
    pub vault_unlock_passphrase_input: Entity<InputState>,
    pub vault_new_passphrase_input: Entity<InputState>,
    pub vault_confirm_passphrase_input: Entity<InputState>,
    pub vault_unlock_error: Option<String>,
    pub vault_config_error: Option<String>,
    pub vault_unlock_busy: bool,
    pub vault_save_busy: bool,
    pub last_user_activity: Instant,
    vault_action_gen: u64,
    // Encrypted .vxdbackup Export & Restore state
    pub backup_export_include_host_secrets: bool,
    pub backup_export_include_ai_providers: bool,
    pub backup_export_include_playbooks: bool,
    pub backup_export_include_preferences: bool,
    pub backup_export_passphrase_input: Entity<InputState>,
    pub backup_export_confirm_input: Entity<InputState>,
    pub backup_export_busy: bool,
    pub backup_export_error: Option<String>,
    pub backup_import_path: Option<std::path::PathBuf>,
    pub backup_import_passphrase_input: Entity<InputState>,
    pub backup_import_mode: BackupImportMode,
    pub backup_import_preview: Option<BackupPreviewSummary>,
    pub backup_import_busy: bool,
    pub backup_import_error: Option<String>,
    backup_action_gen: u64,
    pub help_mcp_client: McpClientKind,
    pub help_license_section: HelpLicenseSection,
    pub last_licenses_export: Option<std::path::PathBuf>,
    licenses_exporting: bool,
    pub diagnostics_mask_hosts: bool,
    pub diagnostics_preview_bundle: Option<DiagnosticsBundle>,
    pub last_diagnostics_export: Option<std::path::PathBuf>,
    pub mcp_verify_state: McpVerifyState,
    mcp_verify_gen: u64,
    pub update_state: UpdateUiState,
    pub update_etag: Option<String>,
    pub update_cached_release: Option<UpdateReleaseInfo>,
    pub install_eligibility: Option<InstallEligibility>,
    pub update_download_abort: Option<tokio::task::AbortHandle>,
    update_check_generation: u64,
    update_download_generation: u64,

    // Host modal state
    pub host_modal_open: bool,
    host_modal_open_gen: u64,
    pub host_modal_edit_id: Option<String>,
    /// Original saved hostname when editing an existing host, plus flag set when a pairing link
    /// or Nearby Hosts selection repoints an edited host to a different target without supplying
    /// a new token (preventing Host A's stored secret from silently carrying over onto Host B).
    host_modal_orig_hostname: Option<String>,
    pub host_modal_require_new_password: bool,
    pub host_modal_error: Option<String>,
    pub host_modal_pairing_error: Option<String>,
    pub host_modal_pinned_cert: Option<String>,
    pub host_modal_protocol: HostProtocol,
    pub host_modal_security: RdpSecurity,
    pub host_modal_resize_method: ResizeMethod,
    pub host_modal_ignore_cert: bool,
    pub host_modal_wallpaper: bool,
    pub host_modal_font_smoothing: bool,
    pub host_modal_audio: bool,
    pub host_modal_transport_mode: NativeTransportMode,
    pub host_modal_rdp_monitor_layout: RdpMonitorLayoutPreset,
    pub host_modal_rdp_drive_redirection: bool,
    pub host_modal_rdp_drive_read_only: bool,
    /// Cached Direct RDP Shared Drive activity for the active session (refreshed in `on_tick`
    /// via lock-free `rdp_drive_activity_revision()` so remote reads/writes update live without
    /// locking or cloning inside GPUI `render`).
    pub rdp_drive_activity: Vec<RdpDriveActivityEntry>,
    last_seen_rdp_drive_rev: u64,
    rdp_drive_activity_sid: Option<String>,
    /// Last live Direct RDP multi-monitor layout preset requested per session.
    pub rdp_monitor_layout_by_session: HashMap<String, RdpMonitorLayoutPreset>,
    pub host_modal_ssh_expanded: bool,
    pub host_modal_ssh_enabled: bool,
    pub host_modal_ssh_auth_method: SshAuthMethod,
    pub host_modal_ssh_use_known_hosts: bool,
    pub host_modal_ssh_has_saved_password: bool,
    host_modal_ssh_orig_jump_host: Option<String>,
    pub host_modal_ssh_probing: bool,
    pub host_modal_ssh_probe_status: Option<(bool, String)>,
    host_modal_ssh_probe_gen: u64,
    host_modal_ssh_probe_abort: Option<tokio::task::AbortHandle>,
    pub host_modal_inputs: HostModalInputs,
    /// On-demand LAN mDNS + Tailscale nearby hosts discovered inside Add Windows Target modal.
    pub discovered_hosts: Vec<DiscoveredHost>,
    pub host_discovery_scanning: bool,
    pub host_discovery_completed: bool,
    host_discovery_gen: u64,
    host_discovery_abort: Option<tokio::task::AbortHandle>,
    /// Two-step delete confirmation for saved hosts (`(host_id, expires_at)`).
    pub pending_delete_host: Option<(String, Instant)>,
    /// Two-step inline confirmation for destructive remote power actions (`(session_id, action, expires_at)`).
    pub pending_power_action: Option<(String, PowerActionKind, Instant)>,
    /// Per-session in-flight remote power action tracker (`session_id -> request_gen`) so
    /// switching tabs never allows duplicate overlapping requests or stale-request clear races.
    pub power_actions_in_flight: HashMap<String, u64>,
    power_action_gen: u64,
    /// Per-(session, monitor) cached host display modes, DPI scale, and modified flag.
    pub display_modes_cache: HashMap<(String, u32), DisplayModesCache>,
    pub display_modes_loading: HashSet<(String, u32)>,
    pub display_modes_attempted: HashSet<(String, u32)>,
    pub display_mode_in_flight: HashMap<String, u64>,
    display_mode_req_gen: u64,
    /// Active 15-second Keep / Revert countdown banner state after a dynamic display change.
    pub pending_display_confirm: Option<PendingDisplayConfirm>,
    /// Per-session Privacy Curtain "lock local keyboard & mouse" checkbox preference (default `true`).
    pub session_curtain_lock_prefs: HashMap<String, bool>,
    /// Per-session adaptive video codec preferences (`Auto`, `Tiles`, `H264`, `Hevc`, bitrate, polish).
    pub session_video_configs: HashMap<String, versyxdesk_core::types::VideoCodecConfigPayload>,
    /// Per-host 2-second UI cooldown for Wake-on-LAN Magic Packet triggers.
    wol_last_sent: HashMap<String, Instant>,

    // Topbar inputs
    pub clipboard_input: Entity<TextareaState>,
    pub resize_w_input: Entity<InputState>,
    pub resize_h_input: Entity<InputState>,

    // Overlays & copy badges
    pub agent_cursors: HashMap<String, CursorOverlay>,
    pub hud_toast: Option<HudToast>,
    pub copied_badge: Option<(String, Instant)>,

    // Attended support tools (click-through laser pointer, freehand annotations & Host ↔ Client chat)
    pub annotation_mode: Option<AnnotationToolMode>,
    pub annotation_color_rgb: u32,
    pub annotation_thickness_px: u8,
    pub local_annotation_scene: Rc<RefCell<LocalAnnotationScene>>,
    pub primary_annotation_view: Entity<LocalAnnotationOverlayView>,
    pub primary_annotation_ctx: LocalAnnotationRenderCtx,
    pub active_annotation_stroke_id: Option<u64>,
    next_annotation_stroke_id: u64,
    last_laser_send_at: Option<Instant>,
    last_annotation_repaint_at: Option<Instant>,
    pub support_chat_open: bool,
    pub support_chat_messages: HashMap<String, Vec<SupportChatEventPayload>>,
    pub support_chat_unread: HashMap<String, usize>,
    support_chat_seen_ids: HashMap<String, u64>,
    pub own_support_chat_msg_ids: HashSet<String>,
    own_support_chat_msg_order: std::collections::VecDeque<String>,
    pub support_chat_scroll: ScrollHandle,
    pub support_chat_focus: FocusHandle,
    pub support_chat_input: Entity<InputState>,
    pending_clear_support_chat_input: bool,
    pub update_modal_focus: FocusHandle,

    // Opt-in ConPTY Integrated Remote Shell drawer & per-session terminal tabs
    pub shell_drawer_open: bool,
    pub shell_drawer_expanded: bool,
    pub shell_focus: FocusHandle,
    pub shell_surface_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub remote_shells: HashMap<String, crate::shell_drawer::RemoteShellSessionState>,
    shell_watcher_tasks: HashMap<String, Task<()>>,
    shell_paste_lock: Arc<tokio::sync::Mutex<()>>,

    // Opt-in Remote File Browser modal state
    pub file_browser_open: bool,
    pub file_browser_session_id: Option<String>,
    pub file_browser_roots: Vec<RemoteBrowseRoot>,
    pub file_browser_current_path: Option<String>,
    pub file_browser_parent_path: Option<String>,
    pub file_browser_entries: Vec<RemoteBrowseEntry>,
    pub file_browser_truncated: bool,
    pub file_browser_loading: bool,
    pub file_browser_busy_op: Option<String>,
    pub file_browser_error: Option<String>,
    pub file_browser_filter_input: Entity<InputState>,
    pub file_browser_new_folder_open: bool,
    pub file_browser_new_folder_input: Entity<InputState>,
    pub file_browser_renaming_entry: Option<String>,
    pub file_browser_rename_input: Entity<InputState>,
    pub file_browser_pending_delete: Option<(String, Instant)>,
    pub file_browser_roots_scroll: ScrollHandle,
    pub file_browser_scroll: ScrollHandle,
    file_browser_req_gen: u64,
    pending_clear_file_browser_inputs: bool,

    // Multi-agent collaboration & Shared Coordination Board UI state
    pub selected_agent_run_id: Option<String>,
    pub session_coop_snapshot: Option<SessionCoopSnapshot>,
    pub all_session_leases: HashMap<String, ActiveInputLease>,
    pub session_windows_cache: Vec<RemoteWindowInfo>,
    pub session_windows_loading: bool,
    pub session_windows_fetched: bool,
    pub session_windows_error: Option<String>,
    session_windows_req_gen: u64,
    pub co_agent_composer_open: bool,
    pub co_agent_scope: CoAgentScopeDraft,
    pending_clear_coop_inputs: bool,
    pub agent_coop_inputs: AgentCoopInputs,

    // Agent tab state
    pub agent_sub_view: AgentSubView,
    pub agent_approvals_scroll: ScrollHandle,
    pub agent_activity_scroll: ScrollHandle,
    pub agent_board_scroll: ScrollHandle,
    pub agent_playbooks_scroll: ScrollHandle,
    pub activity_filter_run_id: Option<String>,
    pub activity_filter_kind: ActivityFilterKind,
    pub expanded_activity_ids: HashSet<String>,
    pub board_last_seen_rev: HashMap<String, u64>,
    pub threads_loaded: bool,
    last_seen_threads_rev: u64,
    threads_hydrate_gen: u64,
    pending_clear_agent_inputs: bool,
    pub threads_cache: Vec<ConversationThread>,
    pub active_thread_by_host: HashMap<String, String>,
    pub mission_control_thread_host_id: Option<String>,
    pub viewing_other_host_thread_id: Option<String>,
    pub thread_dropdown_open: bool,
    pub thread_dropdown_all_hosts: bool,
    pub thread_rename_id: Option<String>,
    pub thread_rename_input: Entity<InputState>,
    pub mcp_gate_popover_open: bool,
    pub composer_mode_popover_open: bool,
    pub agent_chat_context_message_id: Option<String>,
    pub reply_target: Option<ComposerReplyTarget>,
    pub composer_target_agent: Option<String>,
    pub composer_slash_query: Option<String>,
    pub composer_slash_index: usize,
    pub composer_mention_range: Option<(usize, String)>,
    pub composer_mention_index: usize,
    /// Fixed-point guard for programmatic `agent_goal_input.set_value(...)` calls so async
    /// `InputEvent::Change` flushes never overwrite another thread's draft or pop up `/` / `@`.
    composer_last_programmatic_val: Option<String>,
    pub thread_drafts: HashMap<String, String>,
    pub thread_scroll_offsets: HashMap<String, f32>,
    pub chat_pinned_to_bottom: bool,
    pub chat_has_unread_below: bool,
    pub pending_chat_scroll_bottom: bool,
    pub pending_chat_restore_offset: Option<f32>,
    pub pending_chat_scroll_item: Option<usize>,
    pub highlighted_message_id: Option<(String, Instant)>,
    pub pending_delete_thread: Option<(String, Instant)>,
    pub agent_goal_input: Entity<TextareaState>,
    pub agent_autonomy_mode: AutonomyMode,
    pub agent_max_steps: u32,
    pub agent_grid_overlay: bool,
    pub agent_ui_automation: bool,
    /// Cached global + host + built-in playbooks library.
    pub playbooks: Vec<Playbook>,
    pub playbooks_scope: PlaybookScopeFilter,
    pub playbook_editor_open: bool,
    pub playbook_editor_id: Option<String>,
    /// Preserved host scope when creating/editing (`None` = Global, `Some(host_id)` = host-scoped).
    pub playbook_editor_host_id: Option<String>,
    pub playbook_editor_tags: Vec<String>,
    pub playbook_editor_autonomy_mode: Option<AutonomyMode>,
    pub playbook_editor_max_steps: Option<u32>,
    pub playbook_editor_settle_ms: Option<u64>,
    pub playbook_editor_kind: PlaybookEditorKind,
    pub playbook_editor_pause_before_submit: bool,
    pub playbook_editor_inputs: PlaybookEditorInputs,
    pub playbook_editor_params: Vec<PlaybookEditorParamDraft>,
    /// Retains recently removed parameter drafts while the editor stays open so renaming `{{param}}`
    /// mid-edit doesn't reset flags or defaults.
    pub playbook_editor_param_stash: HashMap<String, PlaybookEditorParamDraft>,
    pub playbook_runner: Option<PlaybookRunnerState>,
    pub playbook_recording: Option<PlaybookRecordingState>,
    pub next_recording_id: u64,
    pub playbook_sequence_running: bool,
    pub pending_delete_playbook: Option<(String, Instant)>,
    /// Scroll handle for the Agent Chat thread message feed.
    pub agent_feed_scroll: ScrollHandle,
    /// Focus handle for the Agent sidebar chat feed so `Ctrl+C` and right-click context menu actions
    /// always route cleanly even when a selection starts in a `Label` or blank space.
    pub agent_feed_focus: FocusHandle,
    /// Run ID targeted by the most recent right-click context menu in the Agent chat feed.
    pub agent_chat_context_run_id: Option<String>,
    /// Independent horizontal scroll handles for Help Drawer snippets.
    pub md_scroll_handles: RefCell<HashMap<usize, ScrollHandle>>,

    // DVR state (lazy off-thread decode when DVR tab is visible)
    pub dvr_selected_index: Option<usize>,
    pub dvr_playing: bool,
    pub dvr_last_tick: Instant,
    pub dvr_preview_id: Option<String>,
    pub dvr_preview_loading_id: Option<String>,
    pub dvr_preview_image: Option<Arc<RenderImage>>,
    pub pending_dvr_preview: Option<(String, Arc<RenderImage>)>,
    pub dvr_zoom_open: bool,
    pub dvr_export_panel_open: bool,
    pub dvr_export_format: DvrExportFormat,
    pub dvr_export_delay_ms: u32,
    pub dvr_export_max_width: u32,
    pub dvr_export_region_name: Option<String>,
    pub dvr_export_highlights: bool,
    pub dvr_export_hud: bool,
    pub dvr_export_redact_text: bool,
    pub dvr_export_include_markdown: bool,
    pub dvr_exporting: bool,
    pub dvr_capturing_snapshot: bool,
    pub dvr_ffmpeg_available: bool,
    dvr_ffmpeg_probe_in_flight: bool,
    pub dvr_ffmpeg_select_mp4_pending: bool,

    // Controls tab state
    pub control_submit_enter: bool,
    pub control_restore_clipboard: bool,
    pub show_video_decoder_diag: bool,
    pub replaying_actions: bool,
    pub key_deck_edit_open: bool,
    pub key_deck_scope: KeyDeckScope,
    pub key_deck_editing_id: Option<String>,
    pub key_deck_error: Option<String>,
    pending_clear_key_deck_inputs: bool,
    pub recording_format: SessionRecordingFormat,
    pub recording_include_audio: bool,
    pub recording_busy: HashSet<String>,
    pub control_inputs: ControlInputs,

    // Providers tab & telemetry state
    pub provider_inputs: ProviderInputs,
    pub provider_banner: Option<(BannerKind, String)>,
    pub ollama_pulling: bool,
    pub openai_mode_draft: OpenAISubMode,
    pub openai_compat_preset_draft: String,
    pub openai_compat_auth_draft: versyxdesk_core::types::OpenAICompatAuthStyle,
    pub openai_compat_supports_tools_draft: bool,
    pub harness_preset_draft: HarnessPreset,
    pub harness_mode_draft: HarnessMode,
    pub harness_timeout_ms_draft: u64,
    pub discovered_harnesses: Vec<DiscoveredHarness>,
    pub harnesses_scanned: bool,
    pub anthropic_models: Vec<DiscoveredModel>,
    pub openai_models: Vec<DiscoveredModel>,
    pub openai_models_source: String,
    pub gemini_models: Vec<DiscoveredModel>,
    pub gemini_models_source: String,
    pub openai_compat_models: Vec<DiscoveredModel>,
    pub openai_compat_models_source: String,
    pub antigravity_models: Vec<DiscoveredModel>,
    pub antigravity_models_loading: bool,
    pub anthropic_model_dropdown_open: bool,
    pub anthropic_custom_model_mode: bool,
    pub openai_model_dropdown_open: bool,
    pub openai_custom_model_mode: bool,
    pub gemini_model_dropdown_open: bool,
    pub gemini_custom_model_mode: bool,
    pub openai_compat_model_dropdown_open: bool,
    pub openai_compat_custom_model_mode: bool,
    pub provider_testing: bool,
    pub ollama_discovery: Option<OllamaDiscoveryResult>,
    pub oauth_status: OAuthFlowStatus,
    pub device_code: Option<DeviceCodeResponse>,

    remote_files_req_gen: u64,
    privacy_curtain_in_flight: Option<(String, Instant)>,
    last_seen_config_rev: u64,
    last_seen_sessions_rev: u64,
    last_seen_agent_rev: u64,
    last_seen_approvals_rev: u64,
    last_seen_fleet_rev: u64,
    last_seen_watchers_rev: u64,
    last_seen_coop_rev: u64,
    active_host_cache_id: Option<String>,
    last_rendered_countdown_secs: Option<u64>,

    event_rx: Option<broadcast::Receiver<SessionStreamEvent>>,
}

fn single_input(
    placeholder: &str,
    initial: &str,
    masked: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut s = InputState::new(window, cx)
            .placeholder(placeholder.to_string())
            .masked(masked);
        if !initial.is_empty() {
            s.set_value(initial.to_string(), window, cx);
        }
        s
    })
}

fn multi_input(
    placeholder: &str,
    rows: usize,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TextareaState> {
    cx.new(|cx| {
        TextareaState::new(window, cx)
            .soft_wrap(true)
            .rows(rows)
            .placeholder(placeholder.to_string())
    })
}

impl VersyxDeskWorkbench {
    pub fn new(
        tokio_rt: Arc<tokio::runtime::Runtime>,
        server_bind_host: String,
        server_port: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let cfg = CONFIG_STORE.get_config();
        let sanitized = CONFIG_STORE.get_sanitized_config();
        let hosts = CONFIG_STORE.list_public_hosts();
        let sessions = SESSION_MANAGER.list_sessions();

        let host_modal_inputs = HostModalInputs {
            pairing_uri: single_input(
                "versyxdesk://pair?host=… (paste pairing link)",
                "",
                false,
                window,
                cx,
            ),
            name: single_input("e.g. Lab Windows 11 Workstation", "", false, window, cx),
            description: single_input("Optional notes", "", false, window, cx),
            tags: single_input("e.g. prod, gpu, office", "", false, window, cx),
            hostname: single_input("192.168.1.50", "", false, window, cx),
            port: single_input("3389", "3389", false, window, cx),
            username: single_input("Administrator", "", false, window, cx),
            password: single_input("Password", "", true, window, cx),
            domain: single_input("Optional domain", "", false, window, cx),
            width: single_input("1280", "1280", false, window, cx),
            height: single_input("720", "720", false, window, cx),
            dpi: single_input("96", "96", false, window, cx),
            mac_address: single_input("AA:BB:CC:DD:EE:FF (optional)", "", false, window, cx),
            wol_broadcast: single_input("Auto (e.g. 192.0.2.255)", "", false, window, cx),
            ssh_jump_host: single_input("e.g. bastion.example.com or 192.0.2.10", "", false, window, cx),
            ssh_jump_port: single_input("22", "22", false, window, cx),
            ssh_username: single_input("e.g. ops or ubuntu", "", false, window, cx),
            ssh_key_path: single_input("~/.ssh/id_ed25519", "", false, window, cx),
            ssh_key_passphrase: single_input("Optional key passphrase", "", true, window, cx),
            ssh_password: single_input("SSH password", "", true, window, cx),
            ssh_pinned_host_key: single_input("SHA256:… (click Probe & Pin)", "", false, window, cx),
            rdp_shared_dir: single_input(
                "Default (Downloads\\VersyxDesk RDP Share)",
                "",
                false,
                window,
                cx,
            ),
        };

        let control_inputs = ControlInputs {
            type_text: multi_input("Type or paste text to inject…", 2, window, cx),
            region_name: single_input("name (e.g. chat_input)", "", false, window, cx),
            region_x: single_input("x", "100", false, window, cx),
            region_y: single_input("y", "100", false, window, cx),
            region_w: single_input("w", "500", false, window, cx),
            region_h: single_input("h", "300", false, window, cx),
            zone_name: single_input("No-click zone name", "", false, window, cx),
            zone_x: single_input("x", "0", false, window, cx),
            zone_y: single_input("y", "0", false, window, cx),
            zone_w: single_input("w", "120", false, window, cx),
            zone_h: single_input("h", "60", false, window, cx),
            blocked_hotkey: single_input("Block hotkey (e.g. win+x)", "", false, window, cx),
            watcher_name: single_input("Watcher name (e.g. build_output)", "", false, window, cx),
            watcher_ocr_pattern: single_input(
                "Text or wildcard (e.g. Finished*|*error*)",
                "",
                false,
                window,
                cx,
            ),
            key_deck_label: single_input("Label (e.g. Clipboard History)", "", false, window, cx),
            key_deck_chord: single_input("Chord (e.g. Win+V, Ctrl+Shift+P)", "", false, window, cx),
            key_deck_desc: single_input("Optional description", "", false, window, cx),
        };

        let p = &cfg.providers;
        let provider_inputs = ProviderInputs {
            anthropic_key: single_input("sk-ant-api03-… (blank to keep)", "", true, window, cx),
            anthropic_base_url: single_input(
                "https://api.anthropic.com",
                &p.anthropic.base_url,
                false,
                window,
                cx,
            ),
            anthropic_model: single_input("Model ID", &p.anthropic.model, false, window, cx),
            anthropic_max_tokens: single_input(
                "4096",
                &p.anthropic.max_tokens.to_string(),
                false,
                window,
                cx,
            ),
            anthropic_thinking: single_input(
                "0 (off)",
                &p.anthropic.thinking_budget.unwrap_or(0).to_string(),
                false,
                window,
                cx,
            ),
            openai_model: single_input("Model ID", &p.openai_sub.model, false, window, cx),
            openai_api_key: single_input("sk-… (API Key mode)", "", true, window, cx),
            openai_oauth_token: single_input(
                "Paste ChatGPT OAuth access token (optional)",
                "",
                true,
                window,
                cx,
            ),
            openai_base_url: single_input(
                "https://api.openai.com/v1",
                &p.openai_sub.base_url,
                false,
                window,
                cx,
            ),
            openai_codex_base_url: single_input(
                "https://chatgpt.com/backend-api",
                &p.openai_sub.codex_base_url,
                false,
                window,
                cx,
            ),
            gemini_key: single_input("AIza… (blank to keep)", "", true, window, cx),
            gemini_base_url: single_input(
                "https://generativelanguage.googleapis.com",
                &p.gemini.base_url,
                false,
                window,
                cx,
            ),
            gemini_model: single_input("gemini-2.5-flash", &p.gemini.model, false, window, cx),
            gemini_max_tokens: single_input(
                "4096",
                &p.gemini.max_tokens.to_string(),
                false,
                window,
                cx,
            ),
            gemini_thinking: single_input(
                "0 (off)",
                &p.gemini.thinking_budget.unwrap_or(0).to_string(),
                false,
                window,
                cx,
            ),
            openai_compat_key: single_input("API key (blank to keep)", "", true, window, cx),
            openai_compat_base_url: single_input(
                "https://openrouter.ai/api/v1",
                &p.openai_compat.base_url,
                false,
                window,
                cx,
            ),
            openai_compat_model: single_input(
                "Model ID (e.g. google/gemini-2.5-flash)",
                &p.openai_compat.model,
                false,
                window,
                cx,
            ),
            openai_compat_api_version: single_input(
                "Optional (e.g. 2024-10-21 for Azure)",
                p.openai_compat.api_version.as_deref().unwrap_or(""),
                false,
                window,
                cx,
            ),
            openai_compat_max_tokens: single_input(
                "2048",
                &p.openai_compat.max_tokens.to_string(),
                false,
                window,
                cx,
            ),
            harness_binary: single_input(
                "Auto-detected if blank",
                &p.local_harness.binary_path,
                false,
                window,
                cx,
            ),
            harness_model: single_input(
                "Optional model override",
                &p.local_harness.model,
                false,
                window,
                cx,
            ),
            harness_extra_args: single_input(
                "Optional extra CLI flags",
                &p.local_harness.extra_args,
                false,
                window,
                cx,
            ),
            harness_custom_cmd: single_input(
                "Custom CLI template (optional)",
                &p.local_harness.custom_command_template,
                false,
                window,
                cx,
            ),
            harness_custom_mins: single_input(
                "Minutes (0 = Unlimited)",
                &(p.local_harness.timeout_ms / 60_000).to_string(),
                false,
                window,
                cx,
            ),
            ollama_base_url: single_input(
                "http://127.0.0.1:11434",
                &p.ollama.base_url,
                false,
                window,
                cx,
            ),
            ollama_model: single_input("e.g. qwen3-vl:8b", &p.ollama.model, false, window, cx),
            ollama_num_ctx: single_input(
                "16384",
                &p.ollama.num_ctx.to_string(),
                false,
                window,
                cx,
            ),
            ollama_keep_alive: single_input("15m", &p.ollama.keep_alive, false, window, cx),
            ollama_pull_model: single_input("e.g. qwen2.5vl:7b", "", false, window, cx),
        };

        let clipboard_input = multi_input("Clipboard text to push to PC…", 4, window, cx);
        let support_chat_input = single_input("Message remote host user…", "", false, window, cx);
        let support_chat_focus = cx.focus_handle();
        let update_modal_focus = cx.focus_handle();
        let agent_feed_focus = cx.focus_handle();
        let file_browser_filter_input =
            single_input("Filter files & folders…", "", false, window, cx);
        let file_browser_new_folder_input =
            single_input("New folder name (Enter to create)", "", false, window, cx);
        let file_browser_rename_input =
            single_input("New name (Enter to save)", "", false, window, cx);
        let shell_focus = cx.focus_handle();
        let resize_w_input = single_input("Width", "1280", false, window, cx);
        let resize_h_input = single_input("Height", "720", false, window, cx);
        let agent_goal_input = multi_input("Reply in this thread…", 2, window, cx);
        let thread_rename_input = single_input("Thread title…", "", false, window, cx);
        let agent_coop_inputs = AgentCoopInputs {
            co_agent_label: single_input("Optional name (e.g. Form Filler, Painter)", "", false, window, cx),
            co_agent_goal: multi_input("Describe subtask for this co-agent…", 2, window, cx),
            coop_board_note: single_input("Steer team (broadcast note to active agents)…", "", false, window, cx),
        };
        let playbook_editor_inputs = PlaybookEditorInputs {
            name: single_input("Playbook name (e.g. Deploy & verify)", "", false, window, cx),
            description: single_input("Short summary (optional)", "", false, window, cx),
            body: multi_input(
                "Prompt template with {{param}} placeholders…",
                4,
                window,
                cx,
            ),
        };
        let initial_playbooks = CONFIG_STORE.list_playbooks(None);
        let grid_hex_input = single_input("#ECECEC", "#ECECEC", false, window, cx);
        let grid_ch1_input = single_input("0", "236", false, window, cx);
        let grid_ch2_input = single_input("0", "236", false, window, cx);
        let grid_ch3_input = single_input("0", "236", false, window, cx);
        let draw_name_input = single_input("Name (e.g. taskbar_tray)", "", false, window, cx);
        let vault_unlock_passphrase_input =
            single_input("Enter Master Passphrase", "", true, window, cx);
        let vault_new_passphrase_input =
            single_input("New Master Passphrase (min 8 chars)", "", true, window, cx);
        let vault_confirm_passphrase_input =
            single_input("Confirm Master Passphrase", "", true, window, cx);
        let backup_export_passphrase_input =
            single_input("Backup passphrase (min 8 chars)", "", true, window, cx);
        let backup_export_confirm_input =
            single_input("Confirm backup passphrase", "", true, window, cx);
        let backup_import_passphrase_input =
            single_input("Enter backup passphrase", "", true, window, cx);
        let initial_vault_status = CONFIG_STORE.get_vault_status();
        let initial_playbooks = if initial_vault_status.locked {
            Vec::new()
        } else {
            initial_playbooks
        };
        let hosts = if initial_vault_status.locked {
            Vec::new()
        } else {
            hosts
        };
        let grid_spectrum_image = build_hsv_spectrum_image(200, 188);

        let viewport_focus = cx.focus_handle();
        let viewport_canvas_bounds = Rc::new(Cell::new(None));
        let remote_cursor_render_ctx = Rc::new(Cell::new((false, 1280, 720)));
        let remote_cursor_local_pos = Rc::new(Cell::new(None));
        let desktop_frame_view = cx.new(|_| DesktopFrameView::new());
        let remote_cursor_view = cx.new(|_| {
            RemoteCursorView::new(
                viewport_canvas_bounds.clone(),
                remote_cursor_render_ctx.clone(),
                remote_cursor_local_pos.clone(),
            )
        });
        let hover_coords_view = cx.new(|_| HoverCoordsView::new());
        let local_annotation_scene = Rc::new(RefCell::new(LocalAnnotationScene::default()));
        let primary_annotation_ctx = Rc::new(Cell::new((false, 0u32, 0u32, 0u32)));
        let primary_annotation_view = cx.new(|_| {
            LocalAnnotationOverlayView::new(
                local_annotation_scene.clone(),
                primary_annotation_ctx.clone(),
            )
        });
        let sidebar_resizable = cx.new(|_| ResizableState::default());
        let initial_capslock = window.capslock().on;

        // Re-render promptly when the user drags the sidebar divider
        cx.observe(&sidebar_resizable, |_, _, cx| cx.notify()).detach();

        let initial_subtab = match cfg.agent.active_provider {
            ProviderId::Anthropic => ProvidersSubTab::Anthropic,
            ProviderId::OpenAISub => ProvidersSubTab::OpenAISub,
            ProviderId::Gemini => ProvidersSubTab::Gemini,
            ProviderId::OpenAICompat => ProvidersSubTab::OpenAICompat,
            ProviderId::LocalHarness => ProvidersSubTab::LocalHarness,
            ProviderId::Ollama => ProvidersSubTab::Ollama,
        };

        let check_updates_on_launch =
            cfg.updates.check_on_launch && !updater::startup_update_check_disabled();

        Self::start_background_loops(cx);

        let initial_audio_muted = cfg.ui.audio_muted;
        let initial_audio_volume = cfg.ui.audio_volume_percent.min(100);
        let last_nonzero_audio_volume = if initial_audio_volume > 0 {
            initial_audio_volume
        } else {
            50
        };
        let audio_player = ClientAudioPlayer::new(initial_audio_muted, initial_audio_volume);
        let initial_clipboard_auto_sync = cfg.ui.clipboard_auto_sync;
        let initial_show_overlays = cfg.ui.show_overlays;
        let initial_probe_reachability = cfg.ui.probe_host_reachability;
        let initial_mc_group_by_tag = cfg.ui.mission_control_group_by_tag;
        let initial_remote_cursor_sync = cfg.ui.remote_cursor_sync;
        let mc_search_input = single_input("Search targets or tags…", "", false, window, cx);
        let command_palette_input =
            single_input("Jump to session, target, playbook, or action…", "", false, window, cx);
        let session_picker_input =
            single_input("Filter open sessions…", "", false, window, cx);
        let new_session_picker_input =
            single_input("Search saved PCs or tags…", "", false, window, cx);
        let chrome_focus = cx.focus_handle();
        crate::theme::refresh_system_accessibility_visuals();
        let initial_escape_chord = cfg.ui.keyboard_grab_escape_chord;
        let initial_auto_grab = cfg.ui.auto_grab_in_fullscreen;
        let initial_pill_pinned = cfg.ui.fullscreen_pill_pinned;
        let initial_rel_mouse_sens = cfg.ui.relative_mouse_sensitivity_pct;
        let initial_pinch_mode = cfg.ui.pinch_gesture_mode;
        let os_detected_locale = versyxdesk_core::i18n::detect_system_locale();
        let initial_language_pref = cfg
            .ui
            .language
            .normalize_for_runtime(versyxdesk_core::i18n::is_pseudo_locale_allowed());
        let initial_resolved_language = versyxdesk_core::i18n::resolve_runtime_language(
            initial_language_pref,
            os_detected_locale,
        );
        crate::theme::sync_gpui_locale(initial_resolved_language);
        let (remote_cursor_sync_tx, _) = tokio::sync::watch::channel(initial_remote_cursor_sync);
        let clipboard_watcher = ClientClipboardWatcher::new(initial_clipboard_auto_sync);
        let window_hwnd = extract_win32_hwnd(window);
        let win_handle_for_notify = window.window_handle();
        let (desktop_notifier, mut notify_click_rx) = DesktopNotifier::new(window_hwnd);
        let notify_click_task = cx.spawn(async move |weak, cx| {
            while let Some(session_id) = notify_click_rx.recv().await {
                let alive = cx
                    .update_window(win_handle_for_notify, |_, window, cx| {
                        weak.update(cx, |this, cx| {
                            // Fail closed when Security Vault is locked (never attach session behind lock screen)
                            if !this.vault_status.locked {
                                this.jump_to_session(&session_id, false, window, cx);
                            }
                            true
                        })
                        .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        });
        let (keyboard_grab, mut grab_rx) = KeyboardGrabManager::new(initial_escape_chord);
        let grab_event_task = cx.spawn(async move |weak, cx| {
            while let Some(ev) = grab_rx.recv().await {
                let alive = weak
                    .update(cx, |this, cx| {
                        this.handle_grab_event(ev, cx);
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        });
        let (relative_mouse, mut rel_mouse_rx) =
            RelativeMouseManager::new(initial_rel_mouse_sens, &tokio_rt);
        let pen_input = PenInputManager::new(&tokio_rt);
        let rel_mouse_event_task = cx.spawn(async move |weak, cx| {
            while let Some(ev) = rel_mouse_rx.recv().await {
                let alive = weak
                    .update(cx, |this, cx| {
                        this.handle_relative_mouse_ui_event(ev, cx);
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        });

        let mut wb = Self {
            tokio_rt,
            server_bind_host,
            server_port,
            hosts,
            sessions,
            sanitized_config: sanitized,
            active_session_id: None,
            active_session: None,
            active_host_regions: Vec::new(),
            active_host_guardrails: HostGuardrails::default(),
            active_run: None,
            active_runs: AGENT_RUNNER.list_active_runs(),
            run_history: AGENT_RUNNER.get_run_history(),
            all_pending_approvals: list_all_pending_approvals(),
            fleet_runs: FLEET_DISPATCHER.list_dispatches(),
            fleet_drawer: None,
            all_watchers: REGION_WATCHER_MANAGER.list_all_watchers(),
            watcher_alerts: REGION_WATCHER_MANAGER.list_recent_alerts(),
            seen_toast_alert_ids: HashSet::new(),
            desktop_notifier,
            _notify_click_task: notify_click_task,
            watcher_form_open: false,
            watcher_draft_region: None,
            watcher_draft_region_name: None,
            watcher_draft_mode: RegionWatcherTriggerMode::VisualSettle,
            watcher_draft_ocr_mode: OcrMatchMode::Contains,
            watcher_draft_case_sensitive: false,
            watcher_draft_invert: false,
            watcher_draft_quiet_ms: DEFAULT_QUIET_MS,
            watcher_draft_poll_ms: DEFAULT_POLL_INTERVAL_MS,
            watcher_draft_repeating: false,
            watcher_draft_notify_toast: true,
            watcher_draft_playbook_id: None,
            watcher_form_error: None,
            mcp_activities: Vec::new(),
            timeline_frames: Vec::new(),
            transferred_files: Vec::new(),
            active_transfers: Vec::new(),
            remote_files: Vec::new(),
            remote_transfers_dir: None,
            remote_files_loading: false,
            remote_files_loaded: false,
            remote_files_expanded: false,
            remote_files_error: None,
            recorded_actions: Vec::new(),
            desktop_frame_view,
            remote_cursor_view,
            remote_cursor_render_ctx,
            remote_cursor_local_pos,
            remote_cursor_sync: initial_remote_cursor_sync,
            remote_cursor_sync_tx,
            remote_cursor_style: CursorStyle::Arrow,
            remote_cursor_has_custom_image: false,
            remote_cursor_hide_os: false,
            viewport_canvas_hovered: false,
            hover_coords_view,
            frame_watcher_task: None,
            cursor_watcher_task: None,
            open_monitor_windows: HashMap::new(),
            pending_monitor_windows: HashMap::new(),
            side_by_side_monitors: Vec::new(),
            secondary_frame_views: HashMap::new(),
            secondary_annotation_views: HashMap::new(),
            secondary_frame_tasks: HashMap::new(),
            secondary_canvas_bounds: HashMap::new(),
            hovered_monitor_index: None,
            session_thumbnails: HashMap::new(),
            pending_session_thumbnails: Arc::new(Mutex::new(Vec::new())),
            last_thumbnail_refresh: None,
            thumbnail_refresh_in_flight: Arc::new(AtomicBool::new(false)),
            viewport_bounds: Rc::new(Cell::new(None)),
            viewport_canvas_bounds,
            viewport_focus,
            window_hwnd,
            is_fullscreen: window.is_fullscreen(),
            keyboard_grab_enabled: false,
            keyboard_grab_auto_engaged: false,
            pending_fullscreen_auto_grab: false,
            keyboard_grab_escape_chord: initial_escape_chord,
            auto_grab_in_fullscreen: initial_auto_grab,
            fullscreen_pill_pinned: initial_pill_pinned,
            fullscreen_pill_visible: false,
            fullscreen_pill_hovered: false,
            fullscreen_pill_hide_at: None,
            keyboard_grab,
            _grab_event_task: grab_event_task,
            grab_drain_task: None,
            relative_mouse_locked: false,
            relative_mouse_auto_engaged_grab: false,
            relative_mouse_sensitivity_pct: initial_rel_mouse_sens,
            relative_mouse,
            _rel_mouse_event_task: rel_mouse_event_task,
            pinch_gesture_mode: initial_pinch_mode,
            pen_input,
            last_stylus_detected: false,
            scroll_acc: PrecisionScrollAccumulator::new(),
            scroll_acc_monitor: None,
            pinch_wheel_acc: PinchWheelAccumulator::new(),
            pinch_active: None,
            pinch_legacy_ctrl_held: false,
            f11_key_held: false,
            last_f11_event: None,
            grabbed_pressed_keys: HashSet::new(),
            grabbed_win_combo_used: false,
            pressed_mouse_mask: 0,
            held_modifier_syms: HashSet::new(),
            pressed_keys: HashMap::new(),
            suppressed_keyups: HashSet::new(),
            prev_mods: Modifiers::default(),
            prev_capslock: initial_capslock,
            hover_coords: None,
            last_hover_notify: Instant::now(),
            last_hover_send: Instant::now(),
            tick_counter: 0,
            scale_mode: ScaleMode::Fit,
            show_grid: false,
            show_overlays: initial_show_overlays,
            hovered_overlay: None,
            viewport_draw: None,
            draw_name_input,
            grid_hue: 195.0,
            grid_sat: 0.0,
            grid_val: 236.0 / 255.0,
            grid_color_mode: ColorInputMode::Rgb,
            grid_mode_dropdown_open: false,
            grid_dragging: GridColorDrag::None,
            grid_spectrum_bounds: Rc::new(Cell::new(None)),
            grid_slider_bounds: Rc::new(Cell::new(None)),
            grid_spectrum_image,
            grid_hex_input,
            grid_ch1_input,
            grid_ch2_input,
            grid_ch3_input,
            grid_last_synced_hex: "#ECECEC".to_string(),
            grid_last_synced_channels: ["236".to_string(), "236".to_string(), "236".to_string()],
            show_sidebar: true,
            sidebar_tab: SidebarTab::Agent,
            providers_subtab: initial_subtab,
            sidebar_resizable,
            active_chrome_popover: None,
            popover_anchor_x: None,
            popover_anchor_y: None,
            popover_selected_idx: 0,
            popover_opener_focus: None,
            language_picker_scroll: ScrollHandle::new(),
            mc_language_trigger_bounds: Rc::new(Cell::new(None)),
            chrome_focus,
            chrome_focus_target: None,
            chrome_layout_resolver: crate::topbar::ChromeLayoutResolver::new(),
            chrome_measure_cache: crate::topbar::ChromeMeasureCache::new(),
            last_chrome_layout: None,
            language_pref: initial_language_pref,
            os_detected_locale,
            resolved_language: initial_resolved_language,
            session_picker_input,
            new_session_picker_input,
            pressed_tab_id: None,
            session_view_states: HashMap::new(),
            session_focus_seq_counter: 0,
            taking_over_sessions: HashMap::new(),
            recording_ui_phase: HashMap::new(),
            quic_loss_trackers: HashMap::new(),
            last_synced_window_title: "VersyxDesk — Versyx Digital".to_string(),
            mc_search_input,
            mc_selected_tag: None,
            mc_group_by_tag: initial_mc_group_by_tag,
            probe_host_reachability: initial_probe_reachability,
            host_reachability: HashMap::new(),
            reachability_probing: false,
            reachability_probe_gen: 0,
            reachability_probe_abort: None,
            last_reachability_probe_at: None,
            command_palette_open: false,
            command_palette_input,
            command_palette_selected: 0,
            command_palette_scroll: ScrollHandle::new(),
            pending_clear_command_palette_input: false,
            audio_volume_dragging: false,
            audio_slider_bounds: Rc::new(Cell::new(None)),
            audio_muted: initial_audio_muted,
            audio_volume_percent: initial_audio_volume,
            last_nonzero_audio_volume,
            audio_player,
            clipboard_auto_sync: initial_clipboard_auto_sync,
            clipboard_watcher,
            was_reconnecting: false,
            pending_remote_updates: HashMap::new(),
            dismissed_remote_update_status: HashMap::new(),
            update_modal_open: false,
            help_drawer_open: false,
            help_drawer_tab: HelpDrawerTab::About,
            vault_draft_mode: initial_vault_status.mode,
            vault_draft_hello_quick_unlock: initial_vault_status.allow_windows_hello_unlock,
            vault_draft_auto_lock_minutes: initial_vault_status.auto_lock_minutes,
            vault_draft_disconnect_on_lock: initial_vault_status.disconnect_sessions_on_lock,
            vault_status: initial_vault_status,
            vault_modal_open: false,
            vault_modal_tab: VaultModalTab::VaultLock,
            vault_hello_availability: None,
            vault_unlock_passphrase_input,
            vault_new_passphrase_input,
            vault_confirm_passphrase_input,
            vault_unlock_error: None,
            vault_config_error: None,
            vault_unlock_busy: false,
            vault_save_busy: false,
            last_user_activity: Instant::now(),
            vault_action_gen: 0,
            backup_export_include_host_secrets: true,
            backup_export_include_ai_providers: false,
            backup_export_include_playbooks: true,
            backup_export_include_preferences: true,
            backup_export_passphrase_input,
            backup_export_confirm_input,
            backup_export_busy: false,
            backup_export_error: None,
            backup_import_path: None,
            backup_import_passphrase_input,
            backup_import_mode: BackupImportMode::Merge,
            backup_import_preview: None,
            backup_import_busy: false,
            backup_import_error: None,
            backup_action_gen: 0,
            help_mcp_client: McpClientKind::ClaudeCode,
            help_license_section: HelpLicenseSection::Notice,
            last_licenses_export: None,
            licenses_exporting: false,
            diagnostics_mask_hosts: true,
            diagnostics_preview_bundle: None,
            last_diagnostics_export: None,
            mcp_verify_state: McpVerifyState::Idle,
            mcp_verify_gen: 0,
            update_state: UpdateUiState::Idle,
            update_etag: None,
            update_cached_release: None,
            install_eligibility: None,
            update_download_abort: None,
            update_check_generation: 0,
            update_download_generation: 0,
            host_modal_open: false,
            host_modal_open_gen: 0,
            host_modal_edit_id: None,
            host_modal_orig_hostname: None,
            host_modal_require_new_password: false,
            host_modal_error: None,
            host_modal_pairing_error: None,
            host_modal_pinned_cert: None,
            host_modal_protocol: HostProtocol::Rdp,
            host_modal_security: RdpSecurity::Any,
            host_modal_resize_method: ResizeMethod::DisplayUpdate,
            host_modal_ignore_cert: true,
            host_modal_wallpaper: true,
            host_modal_font_smoothing: true,
            host_modal_audio: false,
            host_modal_transport_mode: NativeTransportMode::Auto,
            host_modal_rdp_monitor_layout: RdpMonitorLayoutPreset::Single,
            host_modal_rdp_drive_redirection: false,
            host_modal_rdp_drive_read_only: false,
            rdp_drive_activity: Vec::new(),
            last_seen_rdp_drive_rev: 0,
            rdp_drive_activity_sid: None,
            rdp_monitor_layout_by_session: HashMap::new(),
            host_modal_ssh_expanded: false,
            host_modal_ssh_enabled: false,
            host_modal_ssh_auth_method: SshAuthMethod::PrivateKey,
            host_modal_ssh_use_known_hosts: true,
            host_modal_ssh_has_saved_password: false,
            host_modal_ssh_orig_jump_host: None,
            host_modal_ssh_probing: false,
            host_modal_ssh_probe_status: None,
            host_modal_ssh_probe_gen: 0,
            host_modal_ssh_probe_abort: None,
            host_modal_inputs,
            discovered_hosts: Vec::new(),
            host_discovery_scanning: false,
            host_discovery_completed: false,
            host_discovery_gen: 0,
            host_discovery_abort: None,
            pending_delete_host: None,
            pending_power_action: None,
            power_actions_in_flight: HashMap::new(),
            power_action_gen: 0,
            display_modes_cache: HashMap::new(),
            display_modes_loading: HashSet::new(),
            display_modes_attempted: HashSet::new(),
            display_mode_in_flight: HashMap::new(),
            display_mode_req_gen: 0,
            pending_display_confirm: None,
            session_curtain_lock_prefs: HashMap::new(),
            session_video_configs: HashMap::new(),
            wol_last_sent: HashMap::new(),
            clipboard_input,
            resize_w_input,
            resize_h_input,
            agent_cursors: HashMap::new(),
            hud_toast: None,
            copied_badge: None,
            annotation_mode: None,
            annotation_color_rgb: DEFAULT_ANNOTATION_COLOR_RGB,
            annotation_thickness_px: DEFAULT_ANNOTATION_THICKNESS_PX,
            local_annotation_scene,
            primary_annotation_view,
            primary_annotation_ctx,
            active_annotation_stroke_id: None,
            next_annotation_stroke_id: 1,
            last_laser_send_at: None,
            last_annotation_repaint_at: None,
            support_chat_open: false,
            support_chat_messages: HashMap::new(),
            support_chat_unread: HashMap::new(),
            support_chat_seen_ids: HashMap::new(),
            own_support_chat_msg_ids: HashSet::new(),
            own_support_chat_msg_order: std::collections::VecDeque::new(),
            support_chat_scroll: ScrollHandle::new(),
            support_chat_focus,
            support_chat_input,
            pending_clear_support_chat_input: false,
            update_modal_focus,
            shell_drawer_open: false,
            shell_drawer_expanded: false,
            shell_focus,
            shell_surface_bounds: Rc::new(Cell::new(None)),
            remote_shells: HashMap::new(),
            shell_watcher_tasks: HashMap::new(),
            shell_paste_lock: Arc::new(tokio::sync::Mutex::new(())),
            file_browser_open: false,
            file_browser_session_id: None,
            file_browser_roots: Vec::new(),
            file_browser_current_path: None,
            file_browser_parent_path: None,
            file_browser_entries: Vec::new(),
            file_browser_truncated: false,
            file_browser_loading: false,
            file_browser_busy_op: None,
            file_browser_error: None,
            file_browser_filter_input,
            file_browser_new_folder_open: false,
            file_browser_new_folder_input,
            file_browser_renaming_entry: None,
            file_browser_rename_input,
            file_browser_pending_delete: None,
            file_browser_roots_scroll: ScrollHandle::new(),
            file_browser_scroll: ScrollHandle::new(),
            file_browser_req_gen: 0,
            pending_clear_file_browser_inputs: false,
            selected_agent_run_id: None,
            session_coop_snapshot: None,
            all_session_leases: HashMap::new(),
            session_windows_cache: Vec::new(),
            session_windows_loading: false,
            session_windows_fetched: false,
            session_windows_error: None,
            session_windows_req_gen: 0,
            co_agent_composer_open: false,
            co_agent_scope: CoAgentScopeDraft::FullDesktop,
            pending_clear_coop_inputs: false,
            agent_coop_inputs,
            agent_sub_view: AgentSubView::Chat,
            agent_approvals_scroll: ScrollHandle::new(),
            agent_activity_scroll: ScrollHandle::new(),
            agent_board_scroll: ScrollHandle::new(),
            agent_playbooks_scroll: ScrollHandle::new(),
            activity_filter_run_id: None,
            activity_filter_kind: ActivityFilterKind::All,
            expanded_activity_ids: HashSet::new(),
            board_last_seen_rev: HashMap::new(),
            threads_loaded: false,
            last_seen_threads_rev: 0,
            threads_hydrate_gen: 0,
            pending_clear_agent_inputs: false,
            threads_cache: Vec::new(),
            active_thread_by_host: HashMap::new(),
            mission_control_thread_host_id: None,
            viewing_other_host_thread_id: None,
            thread_dropdown_open: false,
            thread_dropdown_all_hosts: false,
            thread_rename_id: None,
            thread_rename_input,
            mcp_gate_popover_open: false,
            composer_mode_popover_open: false,
            agent_chat_context_message_id: None,
            reply_target: None,
            composer_target_agent: None,
            composer_slash_query: None,
            composer_slash_index: 0,
            composer_mention_range: None,
            composer_mention_index: 0,
            composer_last_programmatic_val: None,
            thread_drafts: HashMap::new(),
            thread_scroll_offsets: HashMap::new(),
            chat_pinned_to_bottom: true,
            chat_has_unread_below: false,
            pending_chat_scroll_bottom: false,
            pending_chat_restore_offset: None,
            pending_chat_scroll_item: None,
            highlighted_message_id: None,
            pending_delete_thread: None,
            agent_goal_input,
            agent_autonomy_mode: cfg.agent.autonomy_mode,
            agent_max_steps: cfg.agent.max_steps,
            agent_grid_overlay: cfg.agent.grid_overlay_for_vision,
            agent_ui_automation: cfg.agent.ui_automation_for_agent,
            playbooks: initial_playbooks,
            playbooks_scope: PlaybookScopeFilter::ThisHost,
            playbook_editor_open: false,
            playbook_editor_id: None,
            playbook_editor_host_id: None,
            playbook_editor_tags: Vec::new(),
            playbook_editor_autonomy_mode: None,
            playbook_editor_max_steps: None,
            playbook_editor_settle_ms: None,
            playbook_editor_kind: PlaybookEditorKind::Prompt,
            playbook_editor_pause_before_submit: true,
            playbook_editor_inputs,
            playbook_editor_params: Vec::new(),
            playbook_editor_param_stash: HashMap::new(),
            playbook_runner: None,
            playbook_recording: None,
            next_recording_id: 1,
            playbook_sequence_running: false,
            pending_delete_playbook: None,
            agent_feed_scroll: ScrollHandle::new(),
            agent_feed_focus,
            agent_chat_context_run_id: None,
            md_scroll_handles: RefCell::new(HashMap::new()),
            dvr_selected_index: None,
            dvr_playing: false,
            dvr_last_tick: Instant::now(),
            dvr_preview_id: None,
            dvr_preview_loading_id: None,
            dvr_preview_image: None,
            pending_dvr_preview: None,
            dvr_zoom_open: false,
            dvr_export_panel_open: false,
            dvr_export_format: DvrExportFormat::Webp,
            dvr_export_delay_ms: 850,
            dvr_export_max_width: 1280,
            dvr_export_region_name: None,
            dvr_export_highlights: true,
            dvr_export_hud: true,
            dvr_export_redact_text: false,
            dvr_export_include_markdown: true,
            dvr_exporting: false,
            dvr_capturing_snapshot: false,
            dvr_ffmpeg_available: false,
            dvr_ffmpeg_probe_in_flight: false,
            dvr_ffmpeg_select_mp4_pending: false,
            control_submit_enter: true,
            control_restore_clipboard: true,
            show_video_decoder_diag: false,
            replaying_actions: false,
            key_deck_edit_open: false,
            key_deck_scope: KeyDeckScope::Global,
            key_deck_editing_id: None,
            key_deck_error: None,
            pending_clear_key_deck_inputs: false,
            recording_format: SessionRecordingFormat::Mp4,
            recording_include_audio: true,
            recording_busy: HashSet::new(),
            control_inputs,
            provider_inputs,
            provider_banner: None,
            ollama_pulling: false,
            openai_mode_draft: p.openai_sub.mode,
            openai_compat_preset_draft: p.openai_compat.preset.clone(),
            openai_compat_auth_draft: p.openai_compat.auth_style,
            openai_compat_supports_tools_draft: p.openai_compat.supports_tools,
            harness_preset_draft: p.local_harness.harness,
            harness_mode_draft: if p.local_harness.harness.is_mcp_only() {
                HarnessMode::Mcp
            } else {
                p.local_harness.mode
            },
            harness_timeout_ms_draft: p.local_harness.timeout_ms,
            discovered_harnesses: Vec::new(),
            harnesses_scanned: false,
            anthropic_models: Vec::new(),
            openai_models: Vec::new(),
            openai_models_source: String::new(),
            gemini_models: gemini::fallback_gemini_models(),
            gemini_models_source: "fallback".into(),
            openai_compat_models: Vec::new(),
            openai_compat_models_source: String::new(),
            antigravity_models: Vec::new(),
            antigravity_models_loading: false,
            anthropic_model_dropdown_open: false,
            anthropic_custom_model_mode: false,
            openai_model_dropdown_open: false,
            openai_custom_model_mode: false,
            gemini_model_dropdown_open: false,
            gemini_custom_model_mode: false,
            openai_compat_model_dropdown_open: false,
            openai_compat_custom_model_mode: false,
            provider_testing: false,
            ollama_discovery: None,
            oauth_status: openai_sub::get_openai_oauth_flow_status(),
            device_code: None,
            remote_files_req_gen: 0,
            privacy_curtain_in_flight: None,
            last_seen_config_rev: CONFIG_STORE.config_revision(),
            last_seen_sessions_rev: SESSION_MANAGER.sessions_revision(),
            last_seen_agent_rev: AGENT_RUNNER.revision(),
            last_seen_approvals_rev: SESSION_MANAGER.approvals_revision(),
            last_seen_fleet_rev: FLEET_DISPATCHER.revision(),
            last_seen_watchers_rev: REGION_WATCHER_MANAGER.revision(),
            last_seen_coop_rev: 0,
            active_host_cache_id: None,
            last_rendered_countdown_secs: None,
            event_rx: None,
        };

        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.unlock_relative_mouse(true, cx);
                this.cancel_active_pinch();
                this.pen_input.clear_window(this.window_hwnd);
                this.keyboard_grab.set_window_armed(0, this.window_hwnd, false);
                this.keyboard_grab.note_window_deactivated();
                this.f11_key_held = false;
                if this.fullscreen_pill_hovered {
                    this.fullscreen_pill_hovered = false;
                    if this.is_fullscreen
                        && !this.fullscreen_pill_pinned
                        && this.fullscreen_pill_visible
                    {
                        this.fullscreen_pill_hide_at =
                            Some(Instant::now() + Duration::from_millis(1200));
                    }
                }
                this.release_held_modifiers(cx);
                this.grid_dragging = GridColorDrag::None;
                this.commit_audio_volume_drag(cx);
                this.abort_active_draw_drag(cx);
            } else {
                // Refresh High Contrast / Reduced Motion flags on activation.
                crate::theme::refresh_system_accessibility_visuals();
                // Re-sync local CapsLock state without synthesizing a phantom remote CAPS_LOCK tap,
                // and reset hook state ONLY if focus previously left VersyxDesk (preserving held
                // `LWin` across same-app main <-> pop-out transitions).
                this.prev_capslock = window.capslock().on;
                this.keyboard_grab.note_window_activated();
                this.sync_keyboard_grab_arming(window);
                this.sync_pen_input_targets(window);
            }
        })
        .detach();

        cx.observe_window_bounds(window, |this, window, cx| {
            this.sync_fullscreen_and_grab(window, cx);
        })
        .detach();

        cx.on_focus(&wb.viewport_focus, window, |this, window, cx| {
            this.sync_keyboard_grab_arming(window);
            cx.notify();
        })
        .detach();

        cx.on_blur(&wb.viewport_focus, window, |this, window, cx| {
            this.unlock_relative_mouse(true, cx);
            this.cancel_active_pinch();
            this.sync_keyboard_grab_arming(window);
            this.release_held_modifiers(cx);
        })
        .detach();

        cx.on_focus(&wb.shell_focus, window, |this, window, cx| {
            this.unlock_relative_mouse(true, cx);
            this.cancel_active_pinch();
            this.sync_keyboard_grab_arming(window);
            this.release_held_modifiers(cx);
            cx.notify();
        })
        .detach();

        cx.on_blur(&wb.shell_focus, window, |_, _, cx| {
            cx.notify();
        })
        .detach();

        // Global keystroke interceptor:
        // 1. Escape dismisses any active modal/popover OR stops an active autonomous agent run.
        // 2. F11 toggles Fullscreen locally whenever Keyboard Grab is NOT armed (when Grab IS armed,
        //    F11 forwards straight to the remote PC!).
        // 3. Ctrl+Enter while focused in the AI Agent chat textbox submits the prompt cleanly
        //    without inserting a stray newline.
        let main_win_handle = window.window_handle();
        let wb_weak_keys = cx.entity().downgrade();
        cx.intercept_keystrokes(move |evt, window, cx| {
            // Strictly scope main-workbench global shortcuts to the main window so secondary
            // pop-out monitor windows handle their own F11/Escape/Ctrl+Tab without cross-window
            // focus or GPU texture corruption!
            if window.window_handle() != main_win_handle {
                return;
            }
            let vault_locked = wb_weak_keys
                .update(cx, |this, _| {
                    if !this.vault_status.locked {
                        this.note_user_activity();
                    }
                    this.vault_status.locked
                })
                .unwrap_or(false);
            if vault_locked {
                return;
            }
            let key = evt.keystroke.key.as_str();
            let shell_focused = wb_weak_keys
                .update(cx, |this, _| {
                    this.shell_drawer_open
                        && this.shell_focus.is_focused(window)
                        && !this.has_blocking_modal_or_popover()
                        && this
                            .active_session_id
                            .as_deref()
                            .and_then(|sid| this.remote_shells.get(sid))
                            .and_then(|st| st.active_tab())
                            .is_some_and(|t| t.status.is_live())
                })
                .unwrap_or(false);
            if key.eq_ignore_ascii_case("escape")
                && let Ok(handled) =
                    wb_weak_keys.update(cx, |this, cx| this.handle_global_escape(window, cx))
                && handled
            {
                cx.stop_propagation();
            } else if wb_weak_keys
                .update(cx, |this, _| {
                    matches!(
                        this.active_chrome_popover,
                        Some(
                            ActiveChromePopover::ModeMenu
                                | ActiveChromePopover::InputMenu
                                | ActiveChromePopover::MoreMenu
                                | ActiveChromePopover::Help
                                | ActiveChromePopover::LanguagePicker
                        )
                    )
                })
                .unwrap_or(false)
                && !evt.keystroke.modifiers.control
                && !evt.keystroke.modifiers.alt
                && !evt.keystroke.modifiers.platform
                && (key.eq_ignore_ascii_case("up")
                    || key.eq_ignore_ascii_case("arrowup")
                    || key.eq_ignore_ascii_case("down")
                    || key.eq_ignore_ascii_case("arrowdown")
                    || key.eq_ignore_ascii_case("enter")
                    || key.eq_ignore_ascii_case("return")
                    || key.eq_ignore_ascii_case("space"))
            {
                let is_up =
                    key.eq_ignore_ascii_case("up") || key.eq_ignore_ascii_case("arrowup");
                let is_down =
                    key.eq_ignore_ascii_case("down") || key.eq_ignore_ascii_case("arrowdown");
                let _ = wb_weak_keys.update(cx, |this, cx| {
                    if is_up {
                        this.move_popover_selection(-1, cx);
                    } else if is_down {
                        this.move_popover_selection(1, cx);
                    } else {
                        this.activate_selected_popover_item(window, cx);
                        this.suppress_enter_keyup();
                    }
                });
                cx.stop_propagation();
            } else if wb_weak_keys
                .update(cx, |this, _| {
                    this.chrome_focus.is_focused(window) && !this.has_blocking_modal_or_popover()
                })
                .unwrap_or(false)
                && !evt.keystroke.modifiers.control
                && !evt.keystroke.modifiers.alt
                && !evt.keystroke.modifiers.platform
                && (key.eq_ignore_ascii_case("tab")
                    || key.eq_ignore_ascii_case("left")
                    || key.eq_ignore_ascii_case("arrowleft")
                    || key.eq_ignore_ascii_case("right")
                    || key.eq_ignore_ascii_case("arrowright")
                    || key.eq_ignore_ascii_case("enter")
                    || key.eq_ignore_ascii_case("return")
                    || key.eq_ignore_ascii_case("space")
                    || key.eq_ignore_ascii_case("contextmenu")
                    || key.eq_ignore_ascii_case("menu")
                    || (key.eq_ignore_ascii_case("f10") && evt.keystroke.modifiers.shift))
            {
                let _ = wb_weak_keys.update(cx, |this, cx| {
                    if key.eq_ignore_ascii_case("tab") {
                        this.move_chrome_focus_group(evt.keystroke.modifiers.shift, window, cx);
                    } else if key.eq_ignore_ascii_case("left")
                        || key.eq_ignore_ascii_case("arrowleft")
                    {
                        this.move_chrome_focus_within_group(-1, window, cx);
                    } else if key.eq_ignore_ascii_case("right")
                        || key.eq_ignore_ascii_case("arrowright")
                    {
                        this.move_chrome_focus_within_group(1, window, cx);
                    } else if key.eq_ignore_ascii_case("contextmenu")
                        || key.eq_ignore_ascii_case("menu")
                        || (key.eq_ignore_ascii_case("f10") && evt.keystroke.modifiers.shift)
                    {
                        let _ = this.open_context_menu_for_focused_tab(window, cx);
                    } else {
                        this.activate_focused_chrome_target(window, cx);
                        this.suppress_enter_keyup();
                    }
                });
                cx.stop_propagation();
            } else if wb_weak_keys
                .update(cx, |this, _| {
                    matches!(
                        this.active_chrome_popover,
                        Some(
                            ActiveChromePopover::SessionOverflowPicker
                                | ActiveChromePopover::NewSessionPicker
                        )
                    )
                })
                .unwrap_or(false)
                && !evt.keystroke.modifiers.control
                && !evt.keystroke.modifiers.alt
                && !evt.keystroke.modifiers.platform
                && (key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return"))
            {
                let _ = wb_weak_keys.update(cx, |this, cx| {
                    this.activate_first_picker_match(window, cx);
                    this.suppress_enter_keyup();
                });
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("f6")
                && !evt.keystroke.modifiers.control
                && !evt.keystroke.modifiers.alt
                && !evt.keystroke.modifiers.platform
                && let Ok(handled) = wb_weak_keys.update(cx, |this, cx| {
                    if this.has_blocking_modal_or_popover() || this.is_keyboard_grab_armed(window)
                    {
                        return false;
                    }
                    if this.chrome_focus.is_focused(window) {
                        this.chrome_focus_target = None;
                        this.restore_viewport_focus_if_unblocked(window, cx);
                    } else {
                        let initial = this
                            .active_session_id
                            .clone()
                            .map(ChromeFocusTarget::SessionTab)
                            .unwrap_or(ChromeFocusTarget::HomeTab);
                        this.chrome_focus_target = Some(this.resolve_visible_focus_target(initial));
                        window.focus(&this.chrome_focus, cx);
                    }
                    this.suppressed_keyups.insert("f6".to_string());
                    cx.notify();
                    true
                })
                && handled
            {
                cx.stop_propagation();
            } else if (key == "`"
                || key.eq_ignore_ascii_case("grave")
                || key.eq_ignore_ascii_case("backquote"))
                && evt.keystroke.modifiers.control
                && !evt.keystroke.modifiers.alt
                && !evt.keystroke.modifiers.shift
                && !evt.keystroke.modifiers.platform
                && let Ok(handled) = wb_weak_keys.update(cx, |this, cx| {
                    if this.has_blocking_modal_or_popover()
                        || this.is_keyboard_grab_armed(window)
                    {
                        return false;
                    }
                    let can_toggle = this.active_session.as_ref().is_some_and(|s| {
                        let info = s.get_info();
                        info.protocol == HostProtocol::Native
                            && info.connected
                            && info.remote_shell_supported
                            && !matches!(info.token_role, Some(role) if role != TokenRole::Owner)
                    });
                    if !can_toggle && !this.shell_drawer_open {
                        return false;
                    }
                    this.toggle_remote_shell_drawer(window, cx);
                    this.suppressed_keyups.insert(key.to_ascii_lowercase());
                    true
                })
                && handled
            {
                cx.stop_propagation();
            } else if shell_focused {
                // Keep terminal chords (`Ctrl+K`, `Ctrl+Tab`, `Ctrl+1..9`, `F11`) flowing straight
                // into the focused ConPTY Remote Shell instead of workbench-global shortcuts.
            } else if key.eq_ignore_ascii_case("k")
                && evt.keystroke.modifiers.control
                && !evt.keystroke.modifiers.alt
                && !evt.keystroke.modifiers.shift
                && !evt.keystroke.modifiers.platform
                && let Ok(handled) = wb_weak_keys.update(cx, |this, cx| {
                    if this.command_palette_open {
                        this.close_command_palette(window, cx);
                        this.suppressed_keyups.insert("k".to_string());
                        return true;
                    }
                    if this.has_blocking_modal_or_popover()
                        || this.is_keyboard_grab_armed(window)
                    {
                        return false;
                    }
                    this.open_command_palette(window, cx);
                    this.suppressed_keyups.insert("k".to_string());
                    true
                })
                && handled
            {
                cx.stop_propagation();
            } else if wb_weak_keys
                .update(cx, |this, _| this.command_palette_open)
                .unwrap_or(false)
            {
                let is_up = key.eq_ignore_ascii_case("up")
                    || key.eq_ignore_ascii_case("arrowup")
                    || (key.eq_ignore_ascii_case("p")
                        && evt.keystroke.modifiers.control
                        && !evt.keystroke.modifiers.alt
                        && !evt.keystroke.modifiers.shift
                        && !evt.keystroke.modifiers.platform);
                let is_down = key.eq_ignore_ascii_case("down")
                    || key.eq_ignore_ascii_case("arrowdown")
                    || (key.eq_ignore_ascii_case("n")
                        && evt.keystroke.modifiers.control
                        && !evt.keystroke.modifiers.alt
                        && !evt.keystroke.modifiers.shift
                        && !evt.keystroke.modifiers.platform);
                let is_enter = (key.eq_ignore_ascii_case("enter")
                    || key.eq_ignore_ascii_case("return"))
                    && !evt.keystroke.modifiers.control
                    && !evt.keystroke.modifiers.alt
                    && !evt.keystroke.modifiers.platform;
                if is_up {
                    let _ = wb_weak_keys
                        .update(cx, |this, cx| this.move_command_palette_selection(-1, cx));
                    cx.stop_propagation();
                } else if is_down {
                    let _ = wb_weak_keys
                        .update(cx, |this, cx| this.move_command_palette_selection(1, cx));
                    cx.stop_propagation();
                } else if is_enter {
                    let _ = wb_weak_keys.update(cx, |this, cx| {
                        this.execute_selected_palette_command(window, cx);
                        // Suppress orphan Enter key-UP *after* executing the command because
                        // AttachSession / ConnectHost / ReconnectSession clear `suppressed_keyups`.
                        this.suppress_enter_keyup();
                    });
                    cx.stop_propagation();
                }
            } else if key.eq_ignore_ascii_case("f11")
                && !evt.keystroke.modifiers.control
                && !evt.keystroke.modifiers.alt
                && !evt.keystroke.modifiers.shift
                && !evt.keystroke.modifiers.platform
                && let Ok(handled) = wb_weak_keys.update(cx, |this, cx| {
                    let now = Instant::now();
                    // Reset stale hold flag if an unfocused KeyUp wasn't delivered after release
                    // (1100 ms covers Windows max KeyboardDelay = 3 / 1000 ms).
                    if this.f11_key_held
                        && this
                            .last_f11_event
                            .is_some_and(|t| now.duration_since(t) > Duration::from_millis(1100))
                    {
                        this.f11_key_held = false;
                    }
                    // Swallow F11 auto-repeat while held so holding F11 never bounces fullscreen
                    // or leaks F11 into the remote PC once auto-grab engages mid-hold!
                    if this.f11_key_held {
                        this.last_f11_event = Some(now);
                        return true;
                    }
                    if this.has_blocking_modal_or_popover()
                        || this.is_keyboard_grab_armed(window)
                    {
                        return false;
                    }
                    if this
                        .last_f11_event
                        .is_some_and(|t| now.duration_since(t) < Duration::from_millis(300))
                    {
                        return true;
                    }
                    this.f11_key_held = true;
                    this.last_f11_event = Some(now);
                    this.suppressed_keyups.insert("f11".to_string());
                    this.toggle_fullscreen_mode(window, cx);
                    true
                })
                && handled
            {
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("tab")
                && evt.keystroke.modifiers.control
                && !evt.keystroke.modifiers.alt
                && !evt.keystroke.modifiers.platform
                && let Ok(handled) = wb_weak_keys.update(cx, |this, cx| {
                    if this.has_blocking_modal()
                        || this.is_keyboard_grab_armed(window)
                        || this.sessions.len() < 2
                    {
                        return false;
                    }
                    this.close_topbar_popovers();
                    this.cycle_session_tab(evt.keystroke.modifiers.shift, window, cx);
                    // Insert AFTER `cycle_session_tab` -> `attach_session` clears `suppressed_keyups`
                    // so releasing Tab ~50 ms later never leaks an orphan key-UP to the new session!
                    this.suppressed_keyups.insert("tab".to_string());
                    true
                })
                && handled
            {
                cx.stop_propagation();
            } else if key.len() == 1
                && key.as_bytes()[0].is_ascii_digit()
                && key.as_bytes()[0] != b'0'
                && evt.keystroke.modifiers.control
                && !evt.keystroke.modifiers.alt
                && !evt.keystroke.modifiers.shift
                && !evt.keystroke.modifiers.platform
                && let Ok(handled) = wb_weak_keys.update(cx, |this, cx| {
                    if this.has_blocking_modal()
                        || this.is_keyboard_grab_armed(window)
                        || this.sessions.len() < 2
                    {
                        return false;
                    }
                    let idx = (key.as_bytes()[0] - b'1') as usize;
                    let Some(target_sid) = this.sessions.get(idx).map(|s| s.id.clone()) else {
                        return false;
                    };
                    if this.active_session_id.as_deref() == Some(target_sid.as_str()) {
                        return false;
                    }
                    this.close_topbar_popovers();
                    if let Some(sess) = SESSION_MANAGER.get_session(&target_sid) {
                        this.attach_session(sess, window, cx);
                    }
                    this.suppressed_keyups.insert(key.to_string());
                    true
                })
                && handled
            {
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("n")
                && evt.keystroke.modifiers.control
                && evt.keystroke.modifiers.shift
                && !evt.keystroke.modifiers.alt
                && !evt.keystroke.modifiers.platform
                && let Ok(handled) = wb_weak_keys.update(cx, |this, cx| {
                    if this.has_blocking_modal_or_popover()
                        || this.is_keyboard_grab_armed(window)
                        || this.viewport_focus.is_focused(window)
                        || this.support_chat_open
                        || this.playbook_editor_open
                        || this.fleet_drawer.is_some()
                        || !this.show_sidebar
                        || this.sidebar_tab != SidebarTab::Agent
                    {
                        return false;
                    }
                    this.create_new_thread(window, cx);
                    this.suppressed_keyups.insert("n".to_string());
                    true
                })
                && handled
            {
                cx.stop_propagation();
            } else if wb_weak_keys
                .update(cx, |this, cx| {
                    this.show_sidebar
                        && this.sidebar_tab == SidebarTab::Agent
                        && this.agent_sub_view == AgentSubView::Chat
                        && !this.is_viewing_readonly_other_host_thread()
                        && !this.has_blocking_modal_or_popover()
                        && (this.composer_slash_query.is_some()
                            || this.composer_mention_range.is_some())
                        && this
                            .agent_goal_input
                            .read(cx)
                            .focus_handle(cx)
                            .is_focused(window)
                })
                .unwrap_or(false)
                && !evt.keystroke.modifiers.control
                && !evt.keystroke.modifiers.alt
                && !evt.keystroke.modifiers.shift
                && !evt.keystroke.modifiers.platform
                && (key.eq_ignore_ascii_case("up")
                    || key.eq_ignore_ascii_case("arrowup")
                    || key.eq_ignore_ascii_case("down")
                    || key.eq_ignore_ascii_case("arrowdown")
                    || key.eq_ignore_ascii_case("tab")
                    || key.eq_ignore_ascii_case("enter")
                    || key.eq_ignore_ascii_case("return"))
                && let Ok(handled) = wb_weak_keys.update(cx, |this, cx| {
                    let is_up =
                        key.eq_ignore_ascii_case("up") || key.eq_ignore_ascii_case("arrowup");
                    let is_down =
                        key.eq_ignore_ascii_case("down") || key.eq_ignore_ascii_case("arrowdown");
                    if is_up {
                        this.move_composer_popover_selection(-1, cx)
                    } else if is_down {
                        this.move_composer_popover_selection(1, cx)
                    } else {
                        this.accept_composer_popover_selection(window, cx)
                    }
                })
                && handled
            {
                cx.stop_propagation();
            } else if (key.eq_ignore_ascii_case("enter") || key.eq_ignore_ascii_case("return"))
                && (evt.keystroke.modifiers.control || evt.keystroke.modifiers.secondary(cx))
                && !evt.keystroke.modifiers.alt
                && let Ok(handled) = wb_weak_keys.update(cx, |this, cx| {
                    let goal_focused = this.show_sidebar
                        && this.sidebar_tab == SidebarTab::Agent
                        && this.agent_sub_view == AgentSubView::Chat
                        && !this.is_viewing_readonly_other_host_thread()
                        && this
                            .agent_goal_input
                            .read(cx)
                            .focus_handle(cx)
                            .is_focused(window);
                    let co_goal_focused = this.is_coop_board_visible()
                        && this.co_agent_composer_open
                        && this
                            .agent_coop_inputs
                            .co_agent_goal
                            .read(cx)
                            .focus_handle(cx)
                            .is_focused(window);
                    if !goal_focused && !co_goal_focused {
                        return false;
                    }
                    if this.has_blocking_modal_or_popover() {
                        // Swallow Ctrl+Enter while an overlay/drawer is open so it neither submits
                        // a hidden prompt nor inserts a stray newline into the background input.
                        return true;
                    }
                    if co_goal_focused {
                        this.submit_co_agent_spawn(window, cx);
                    } else {
                        this.submit_agent_goal_shortcut(window, cx);
                    }
                    true
                })
                && handled
            {
                cx.stop_propagation();
            }
        })
        .detach();

        // Chat composer subscriptions: Ctrl+Enter submit + live draft persistence & `/` / `@` detection.
        cx.subscribe_in(
            &wb.agent_goal_input,
            window,
            |this, ent, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => {
                    this.submit_agent_goal_shortcut(window, cx);
                }
                InputEvent::Change => {
                    let val = ent.read(cx).value().to_string();
                    this.handle_agent_composer_change(val, cx);
                }
                _ => {}
            },
        )
        .detach();

        // Inline thread rename commit on Enter
        cx.subscribe_in(
            &wb.thread_rename_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { secondary: false, .. })
                    && this.thread_rename_id.is_some()
                {
                    this.suppress_enter_keyup();
                    this.commit_rename_thread(window, cx);
                }
            },
        )
        .detach();

        // Fallback Ctrl+Enter for Add Co-Agent composer; Enter posts an operator Steer Team note
        // strictly when the Shared Coordination Board is mounted and expanded.
        cx.subscribe_in(
            &wb.agent_coop_inputs.co_agent_goal,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary: true, .. } = ev
                    && this.is_coop_board_visible()
                    && this.co_agent_composer_open
                    && !this.has_blocking_modal_or_popover()
                {
                    this.submit_co_agent_spawn(window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &wb.agent_coop_inputs.coop_board_note,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary: false, .. } = ev
                    && this.is_coop_board_visible()
                    && !this.has_blocking_modal_or_popover()
                {
                    this.submit_coop_board_note(window, cx);
                }
            },
        )
        .detach();

        // Live auto-detection of `{{param}}` variables while editing a Playbook template
        cx.subscribe_in(
            &wb.playbook_editor_inputs.body,
            window,
            |this, _, evt: &InputEvent, window, cx| {
                if matches!(evt, InputEvent::Change) && this.playbook_editor_open {
                    this.sync_playbook_editor_params(window, cx);
                }
            },
        )
        .detach();

        // Apply Quick Pair URI immediately on Enter inside the Add Windows Target modal
        cx.subscribe_in(
            &wb.host_modal_inputs.pairing_uri,
            window,
            |this, ent, evt: &InputEvent, window, cx| {
                if matches!(evt, InputEvent::PressEnter { .. }) {
                    let raw = ent.read(cx).value().to_string();
                    this.apply_pairing_uri_str(&raw, window, cx);
                }
            },
        )
        .detach();

        // Keep Harness custom timeout summary label live as minutes are typed
        cx.subscribe_in(
            &wb.provider_inputs.harness_custom_mins,
            window,
            |_this, _, evt: &InputEvent, _window, cx| {
                if matches!(evt, InputEvent::Change) {
                    cx.notify();
                }
            },
        )
        .detach();

        // Commit interactive viewport draw immediately on Enter inside the floating HUD name input
        cx.subscribe_in(
            &wb.draw_name_input,
            window,
            |this, _, evt: &InputEvent, window, cx| {
                if matches!(evt, InputEvent::PressEnter { .. }) {
                    this.suppress_enter_keyup();
                    this.commit_viewport_draw(window, cx);
                }
            },
        )
        .detach();

        // Send Host ↔ Client support chat message immediately on Enter inside the chat composer
        cx.subscribe_in(
            &wb.support_chat_input,
            window,
            |this, _, evt: &InputEvent, window, cx| {
                if matches!(evt, InputEvent::PressEnter { secondary: false, .. }) {
                    this.suppress_enter_keyup();
                    this.send_support_chat_message(window, cx);
                }
            },
        )
        .detach();

        // Live Mission Control instant search filtering
        cx.subscribe_in(
            &wb.mc_search_input,
            window,
            |_this, _, evt: &InputEvent, _window, cx| {
                if matches!(evt, InputEvent::Change) {
                    cx.notify();
                }
            },
        )
        .detach();

        // Remote File Browser live filter & Enter-to-commit inline folder creation / rename
        cx.subscribe_in(
            &wb.file_browser_filter_input,
            window,
            |this, _, evt: &InputEvent, _window, cx| {
                if matches!(evt, InputEvent::Change) && this.file_browser_open {
                    cx.notify();
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &wb.file_browser_new_folder_input,
            window,
            |this, _, evt: &InputEvent, window, cx| {
                if matches!(evt, InputEvent::PressEnter { secondary: false, .. })
                    && this.file_browser_open
                    && this.file_browser_new_folder_open
                {
                    this.suppress_enter_keyup();
                    this.submit_remote_create_dir(window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &wb.file_browser_rename_input,
            window,
            |this, _, evt: &InputEvent, window, cx| {
                if matches!(evt, InputEvent::PressEnter { secondary: false, .. })
                    && this.file_browser_open
                    && this.file_browser_renaming_entry.is_some()
                {
                    this.suppress_enter_keyup();
                    this.submit_remote_rename_entry(window, cx);
                }
            },
        )
        .detach();

        // Live Command Palette fuzzy filter reset & Enter execution
        cx.subscribe_in(
            &wb.command_palette_input,
            window,
            |this, _, evt: &InputEvent, window, cx| match evt {
                InputEvent::Change if this.command_palette_open => {
                    this.command_palette_selected = 0;
                    this.command_palette_scroll
                        .set_offset(point(px(0.), px(0.)));
                    cx.notify();
                }
                InputEvent::PressEnter {
                    secondary: false, ..
                } if this.command_palette_open => {
                    this.execute_selected_palette_command(window, cx);
                    this.suppress_enter_keyup();
                }
                _ => {}
            },
        )
        .detach();

        // Live color picker input subscriptions — update the remote grid overlay immediately as values are typed
        cx.subscribe_in(
            &wb.grid_hex_input,
            window,
            |this, _, evt: &InputEvent, window, cx| {
                if matches!(evt, InputEvent::Change) {
                    this.on_grid_hex_changed(window, cx);
                }
            },
        )
        .detach();
        for ch_input in [&wb.grid_ch1_input, &wb.grid_ch2_input, &wb.grid_ch3_input] {
            cx.subscribe_in(
                ch_input,
                window,
                |this, _, evt: &InputEvent, window, cx| {
                    if matches!(evt, InputEvent::Change) {
                        this.on_grid_channels_changed(window, cx);
                    }
                },
            )
            .detach();
        }

        // Live Key Deck chord preview & Enter-to-save inside the Key Deck editor
        cx.subscribe_in(
            &wb.control_inputs.key_deck_chord,
            window,
            |this, _, evt: &InputEvent, window, cx| match evt {
                InputEvent::Change => {
                    this.key_deck_error = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } if this.key_deck_edit_open => {
                    this.save_key_deck_entry(window, cx);
                }
                _ => {}
            },
        )
        .detach();
        for kd_inp in [
            &wb.control_inputs.key_deck_label,
            &wb.control_inputs.key_deck_desc,
        ] {
            cx.subscribe_in(
                kd_inp,
                window,
                |this, _, evt: &InputEvent, window, cx| match evt {
                    InputEvent::Change => {
                        if this.key_deck_error.take().is_some() {
                            cx.notify();
                        }
                    }
                    InputEvent::PressEnter { .. } if this.key_deck_edit_open => {
                        this.save_key_deck_entry(window, cx);
                    }
                    _ => {}
                },
            )
            .detach();
        }

        // Submit Master Passphrase immediately on Enter inside the Vault Lock screen
        cx.subscribe_in(
            &wb.vault_unlock_passphrase_input,
            window,
            |this, _, evt: &InputEvent, window, cx| {
                if matches!(evt, InputEvent::PressEnter { .. }) && this.vault_status.locked {
                    this.trigger_vault_unlock_passphrase(window, cx);
                }
            },
        )
        .detach();

        if !wb.vault_status.locked {
            wb.trigger_discovery(cx);
        }

        // Probe install eligibility & optional local ffmpeg off the UI thread so startup never
        // performs synchronous filesystem probes on the foreground thread.
        wb.refresh_install_eligibility_async(cx);
        wb.refresh_ffmpeg_availability_async(cx);
        if !wb.vault_status.locked {
            wb.hydrate_threads_async(cx);
        }
        if wb.probe_host_reachability && !wb.vault_status.locked && wb.active_session.is_none() {
            wb.refresh_host_reachability_async(false, cx);
        }

        // Quiet background update check ~1.5s after launch (never pops modals, error toasts, or downloads).
        if check_updates_on_launch {
            let weak_update = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
                    .await;
                let _ = weak_update.update(cx, |this, cx| {
                    if matches!(this.update_state, UpdateUiState::Idle) {
                        this.check_for_updates(false, cx);
                    }
                });
            })
            .detach();
        }

        wb
    }

    /// Adaptive maintenance loop: sleeps 250ms when idle (near-0% CPU on Mission Control)
    /// and 50ms when an active session / overlay / playback is running.
    /// Live video frames wake the UI immediately with sub-ms latency via `start_frame_watcher`.
    fn start_background_loops(cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            loop {
                let sleep_ms = weak
                    .update(cx, |this, cx| this.background_tick(cx))
                    .unwrap_or(0);
                if sleep_ms == 0 {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(sleep_ms))
                    .await;
            }
        })
        .detach();
    }

    /// Starts an event-driven off-thread frame watcher for the attached session:
    /// awaits `frame_rx.changed()`, performs RGBA->BGRA swizzle on `tokio::task::spawn_blocking`,
    /// coalesces via a 1-slot `watch` channel, and wakes GPUI immediately with ready `RenderImage`s.
    fn start_frame_watcher(&mut self, sess: Arc<DesktopSession>, cx: &mut Context<Self>) {
        let rt = self.tokio_rt.clone();
        let mut frame_rx = sess.subscribe_frames();
        let (img_tx, mut img_rx) =
            tokio::sync::watch::channel::<Option<(u64, u32, u32, Arc<RenderImage>)>>(None);

        let rt_handle = rt.spawn(async move {
            let mut last_seq = 0u64;
            let mut last_frame_ptr = 0usize;
            loop {
                if img_tx.is_closed() {
                    break;
                }
                let frame = frame_rx.borrow_and_update().clone();
                let frame_ptr = Arc::as_ptr(&frame) as usize;
                // Skip seq == 0 blank placeholder frames so the first real remote frame paints cleanly.
                // Compare both seq and Arc pointer so frame #1 after an auto-reconnect always paints.
                if frame.seq > 0
                    && (frame.seq != last_seq || frame_ptr != last_frame_ptr)
                    && frame.width > 0
                    && frame.height > 0
                {
                    let seq = frame.seq;
                    let fw = frame.width;
                    let fh = frame.height;
                    last_seq = seq;
                    last_frame_ptr = frame_ptr;
                    let converted =
                        tokio::task::spawn_blocking(move || rgba_to_render_image(&frame))
                            .await
                            .ok()
                            .flatten();
                    if let Some(img) = converted {
                        img_tx.send_replace(Some((seq, fw, fh, img)));
                    }
                }
                tokio::select! {
                    changed = frame_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    _ = img_tx.closed() => {
                        break;
                    }
                }
            }
        });

        let expected_sid = sess.id.clone();
        let frame_view = self.desktop_frame_view.clone();
        self.frame_watcher_task = Some(cx.spawn(async move |weak, cx| {
            let mut first_notified = false;
            let mut last_dims: Option<(u32, u32)> = None;
            while img_rx.changed().await.is_ok() {
                let next = img_rx.borrow_and_update().clone();
                let Some((seq, fw, fh, img)) = next else {
                    continue;
                };
                let alive = weak
                    .update(cx, |this, cx| {
                        if this.active_session_id.as_deref() != Some(expected_sid.as_str()) {
                            return false;
                        }
                        frame_view.update(cx, |fv, cx| fv.set_pending(seq, img, cx));
                        // Notify the outer workbench on first frame OR when remote resolution changes
                        // so overlays dismiss and aspect ratio/TopBar update immediately; steady-state
                        // 60fps frames repaint ONLY DesktopFrameView!
                        let dims_changed = last_dims != Some((fw, fh));
                        if !first_notified || dims_changed {
                            first_notified = true;
                            last_dims = Some((fw, fh));
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
            drop(img_rx);
            rt_handle.abort();
        }));
    }

    /// Event-driven remote cursor watcher: subscribes to `sess.subscribe_cursor()`, converts
    /// optional custom cursor RGBA bitmaps off-thread into GPUI `RenderImage`s, and updates the
    /// native OS cursor style or isolated `RemoteCursorView` with zero steady-state Workbench repaints.
    fn start_cursor_watcher(&mut self, sess: Arc<DesktopSession>, cx: &mut Context<Self>) {
        let rt = self.tokio_rt.clone();
        let mut cursor_rx = sess.subscribe_cursor();
        let mut sync_rx = self.remote_cursor_sync_tx.subscribe();
        enum ReadyCursor {
            Reset,
            Hidden,
            Os(CursorStyle),
            Custom {
                img: Arc<RenderImage>,
                width: u16,
                height: u16,
                hotspot_x: u16,
                hotspot_y: u16,
            },
        }
        let (out_tx, mut out_rx) =
            tokio::sync::watch::channel::<(u64, ReadyCursor)>((0, ReadyCursor::Reset));

        let rt_handle = rt.spawn(async move {
            let mut gen_id = 0u64;
            let mut last_shape_id: Option<u64> = None;
            loop {
                if out_tx.is_closed() {
                    break;
                }
                if !*sync_rx.borrow_and_update() {
                    // Drain pending watch updates without running off-thread BGRA conversion
                    // while remote cursor sync is toggled off (level-triggered via watch::Receiver,
                    // eliminating lost wakeups on rapid OFF -> ON toggles).
                    let _ = cursor_rx.borrow_and_update();
                    if last_shape_id.take().is_some() {
                        gen_id = gen_id.wrapping_add(1);
                        out_tx.send_replace((gen_id, ReadyCursor::Reset));
                    }
                    tokio::select! {
                        changed = sync_rx.changed() => {
                            if changed.is_err() {
                                break;
                            }
                        }
                        changed = cursor_rx.changed() => {
                            if changed.is_err() {
                                break;
                            }
                        }
                        _ = out_tx.closed() => {
                            break;
                        }
                    }
                    continue;
                }
                let next_opt = cursor_rx.borrow_and_update().clone();
                match next_opt {
                    None => {
                        if last_shape_id.take().is_some() {
                            gen_id = gen_id.wrapping_add(1);
                            out_tx.send_replace((gen_id, ReadyCursor::Reset));
                        }
                    }
                    Some(shape) => {
                        if last_shape_id != Some(shape.shape_id) {
                            let ready = if !shape.visible {
                                ReadyCursor::Hidden
                            } else if let Some(os_style) = standard_cursor_to_gpui(shape.standard) {
                                ReadyCursor::Os(os_style)
                            } else if let Some(ref rgba) = shape.rgba {
                                let w = u32::from(shape.width);
                                let h = u32::from(shape.height);
                                let rgba_c = rgba.clone();
                                let img_opt = tokio::task::spawn_blocking(move || {
                                    rgba_bytes_to_render_image(w, h, &rgba_c)
                                })
                                .await
                                .ok()
                                .flatten();
                                // Re-check sync toggle after off-thread decode so disabling sync
                                // mid-conversion never publishes a stale GPU texture.
                                if !*sync_rx.borrow() {
                                    last_shape_id = None;
                                    continue;
                                }
                                if let Some(img) = img_opt {
                                    ReadyCursor::Custom {
                                        img,
                                        width: shape.width,
                                        height: shape.height,
                                        hotspot_x: shape.hotspot_x,
                                        hotspot_y: shape.hotspot_y,
                                    }
                                } else {
                                    ReadyCursor::Os(CursorStyle::Arrow)
                                }
                            } else {
                                ReadyCursor::Os(CursorStyle::Arrow)
                            };
                            last_shape_id = Some(shape.shape_id);
                            gen_id = gen_id.wrapping_add(1);
                            out_tx.send_replace((gen_id, ready));
                        }
                    }
                }
                tokio::select! {
                    changed = sync_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    changed = cursor_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    _ = out_tx.closed() => {
                        break;
                    }
                }
            }
        });

        let expected_sid = sess.id.clone();
        let cursor_view = self.remote_cursor_view.clone();
        self.cursor_watcher_task = Some(cx.spawn(async move |weak, cx| {
            let mut last_gen = 0u64;
            while out_rx.changed().await.is_ok() {
                let (gen_id, ready) = {
                    let guard = out_rx.borrow_and_update();
                    if guard.0 == last_gen {
                        continue;
                    }
                    let next_ready = match &guard.1 {
                        ReadyCursor::Reset => ReadyCursor::Reset,
                        ReadyCursor::Hidden => ReadyCursor::Hidden,
                        ReadyCursor::Os(s) => ReadyCursor::Os(*s),
                        ReadyCursor::Custom {
                            img,
                            width,
                            height,
                            hotspot_x,
                            hotspot_y,
                        } => ReadyCursor::Custom {
                            img: img.clone(),
                            width: *width,
                            height: *height,
                            hotspot_x: *hotspot_x,
                            hotspot_y: *hotspot_y,
                        },
                    };
                    (guard.0, next_ready)
                };
                last_gen = gen_id;
                let alive = weak
                    .update(cx, |this, cx| {
                        if this.active_session_id.as_deref() != Some(expected_sid.as_str()) {
                            return false;
                        }
                        if !this.remote_cursor_sync {
                            cursor_view.update(cx, |cv, cx| cv.clear_custom_shape(cx));
                            this.remote_cursor_style = CursorStyle::Arrow;
                            this.remote_cursor_has_custom_image = false;
                            this.remote_cursor_hide_os = false;
                            crate::keyboard_grab::set_window_os_cursor_hidden(
                                this.window_hwnd,
                                this.is_relative_mouse_effectively_locked(),
                            );
                            return true;
                        }
                        let (next_style, next_custom, next_hide_os) = match ready {
                            ReadyCursor::Reset => {
                                cursor_view.update(cx, |cv, cx| cv.clear_custom_shape(cx));
                                (CursorStyle::Arrow, false, false)
                            }
                            ReadyCursor::Hidden => {
                                cursor_view.update(cx, |cv, cx| cv.clear_custom_shape(cx));
                                (CursorStyle::Arrow, false, true)
                            }
                            ReadyCursor::Os(style) => {
                                cursor_view.update(cx, |cv, cx| cv.clear_custom_shape(cx));
                                (style, false, false)
                            }
                            ReadyCursor::Custom {
                                img,
                                width,
                                height,
                                hotspot_x,
                                hotspot_y,
                            } => {
                                cursor_view.update(cx, |cv, cx| {
                                    cv.set_custom_shape(
                                        img, width, height, hotspot_x, hotspot_y, cx,
                                    );
                                });
                                (CursorStyle::Arrow, true, true)
                            }
                        };
                        if this.remote_cursor_style != next_style
                            || this.remote_cursor_has_custom_image != next_custom
                            || this.remote_cursor_hide_os != next_hide_os
                        {
                            this.remote_cursor_style = next_style;
                            this.remote_cursor_has_custom_image = next_custom;
                            this.remote_cursor_hide_os = next_hide_os;
                            let should_hide = this.is_relative_mouse_effectively_locked()
                                || (this.viewport_canvas_hovered
                                    && next_hide_os
                                    && this.side_by_side_monitors.is_empty()
                                    && this.viewport_draw.is_none()
                                    && this.annotation_mode.is_none()
                                    && this.remote_cursor_render_ctx.get().0);
                            crate::keyboard_grab::set_window_os_cursor_hidden(
                                this.window_hwnd,
                                should_hide,
                            );
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
            drop(out_rx);
            rt_handle.abort();
        }));
    }

    pub fn should_apply_remote_cursor(&self, info: &SessionInfo) -> bool {
        !self.relative_mouse_locked
            && self.remote_cursor_sync
            && info.connected
            && info.headless_ready
            && info.cursor_shape_supported
            && self.viewport_draw.is_none()
            && self.annotation_mode.is_none()
            && !self.has_blocking_modal_or_popover()
            && !matches!(info.control_mode, ControlMode::Watch)
    }

    /// Always keeps `remote_cursor_local_pos` live in O(1) with zero GPUI repaints while using
    /// standard OS cursors, so stationary switches to a custom bitmap paint immediately at the
    /// live pointer coordinate. Only notifies `RemoteCursorView` when a custom bitmap is active
    /// and remote cursor rendering is currently enabled.
    pub fn update_remote_cursor_local_pos(
        &mut self,
        pos: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        if self.remote_cursor_local_pos.get() != pos {
            self.remote_cursor_local_pos.set(pos);
            if self.remote_cursor_has_custom_image && self.remote_cursor_render_ctx.get().0 {
                self.remote_cursor_view.update(cx, |_, cx| cx.notify());
            }
        }
    }

    pub fn toggle_remote_cursor_sync(&mut self, cx: &mut Context<Self>) {
        let next = !self.remote_cursor_sync;
        self.remote_cursor_sync = next;
        self.remote_cursor_sync_tx.send_replace(next);
        self.sanitized_config.ui = CONFIG_STORE.set_remote_cursor_sync(next);
        if !next {
            self.remote_cursor_style = CursorStyle::Arrow;
            self.remote_cursor_has_custom_image = false;
            self.remote_cursor_hide_os = false;
            crate::keyboard_grab::set_window_os_cursor_hidden(
                self.window_hwnd,
                self.is_relative_mouse_effectively_locked(),
            );
            self.remote_cursor_view
                .update(cx, |cv, cx| cv.clear_custom_shape(cx));
        }
        self.sync_popout_preferences(cx);
        self.show_toast(
            if next {
                "Remote cursor shape sync enabled"
            } else {
                "Remote cursor shape sync disabled"
            },
            "info",
            cx,
        );
        cx.notify();
    }

    /// Matches `DesktopSession::send_human_key()` — only `Human` and `Copilot` forward human keys
    /// (`Watch` and `Autonomous` discard them, so Keyboard Grab must never swallow OS chords then).
    pub fn is_human_input_mode(mode: ControlMode) -> bool {
        matches!(mode, ControlMode::Human | ControlMode::Copilot)
    }

    /// True when the top-center fullscreen floating pill should be painted.
    /// Hidden while Relative Mouse Lock is active (even when pinned) so the hidden clipped cursor
    /// cannot overlap or obscure the 3D/CAD viewport.
    pub fn is_fullscreen_pill_shown(&self) -> bool {
        !self.is_relative_mouse_effectively_locked()
            && self.is_fullscreen
            && (self.fullscreen_pill_pinned || self.fullscreen_pill_visible)
    }

    /// True ONLY when GPUI believes Relative Mouse Lock is active AND the Win32 subclass lock
    /// is still live on `self.window_hwnd` (prevents stale re-hiding after Win32 auto-release).
    pub fn is_relative_mouse_effectively_locked(&self) -> bool {
        self.relative_mouse_locked && self.relative_mouse.is_window_locked(self.window_hwnd)
    }

    /// True when Keyboard Grab is actively armed for this window (foreground, viewport focused,
    /// connected interactive session, no blocking overlays).
    pub fn is_keyboard_grab_armed(&self, window: &Window) -> bool {
        self.keyboard_grab_enabled
            && self.window_hwnd != 0
            && window.is_window_active()
            && self.viewport_focus.is_focused(window)
            && !self.has_blocking_modal_or_popover()
            && self.viewport_draw.is_none()
            && self.annotation_mode.is_none()
            && self.active_session.as_ref().is_some_and(|s| {
                let info = s.get_info();
                info.connected && Self::is_human_input_mode(info.control_mode)
            })
    }

    /// Lock-free update of the background hook's armed HWND slot (safe to call from `render()`).
    pub fn sync_keyboard_grab_arming(&self, window: &Window) {
        let armed = self.is_keyboard_grab_armed(window);
        self.keyboard_grab
            .set_window_armed(0, self.window_hwnd, armed);
    }

    /// Disarms the hook slot immediately and releases any remote held modifiers/keys (used when
    /// switching to `Watch`/`Autonomous` or losing transport connection).
    pub fn disarm_keyboard_grab_and_release(&mut self, cx: &mut Context<Self>) {
        self.unlock_relative_mouse(false, cx);
        self.cancel_active_pinch();
        self.pen_input.clear_window(self.window_hwnd);
        self.keyboard_grab.set_window_armed(0, self.window_hwnd, false);
        if !self.held_modifier_syms.is_empty()
            || !self.grabbed_pressed_keys.is_empty()
            || !self.pressed_keys.is_empty()
        {
            self.release_held_modifiers(cx);
        }
    }

    fn is_relative_mouse_eligible(&self, window: &Window) -> bool {
        self.window_hwnd != 0
            && window.is_window_active()
            && self.viewport_focus.is_focused(window)
            && !self.has_blocking_modal_or_popover()
            && self.viewport_draw.is_none()
            && self.annotation_mode.is_none()
            && self.active_session.as_ref().is_some_and(|s| {
                let info = s.get_info();
                info.protocol == HostProtocol::Native
                    && info.connected
                    && info.input_allowed
                    && info.relative_mouse_supported
                    && Self::is_human_input_mode(info.control_mode)
            })
    }

    fn relative_mouse_target_bounds(&self) -> Option<Bounds<Pixels>> {
        if self.side_by_side_monitors.is_empty() {
            self.viewport_canvas_bounds
                .get()
                .or_else(|| self.viewport_bounds.get())
        } else {
            self.viewport_bounds.get()
        }
    }

    pub fn toggle_relative_mouse_lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.relative_mouse_locked {
            self.unlock_relative_mouse(true, cx);
            self.show_toast("Relative Mouse Lock OFF", "info", cx);
            return;
        }
        self.close_topbar_popovers();
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Versyx Native session first", "warning", cx);
            return;
        };
        let info = sess.get_info();
        if info.protocol != HostProtocol::Native {
            self.show_toast(
                "Relative Mouse Lock requires a Versyx Native session",
                "warning",
                cx,
            );
            return;
        }
        if !info.connected {
            self.show_toast("Connect to the remote host first", "warning", cx);
            return;
        }
        if !info.relative_mouse_supported {
            self.show_toast(
                "Upgrade VersyxDesk-Host to v0.1.26+ for Relative Mouse Lock",
                "warning",
                cx,
            );
            return;
        }
        if !info.input_allowed || !Self::is_human_input_mode(info.control_mode) {
            self.show_toast(
                "Switch to Human or Co-Pilot mode with input allowed to lock relative mouse",
                "warning",
                cx,
            );
            return;
        }
        if self.viewport_draw.is_some()
            || self.annotation_mode.is_some()
            || self.has_blocking_modal_or_popover()
        {
            self.show_toast(
                "Close overlays or exit Draw/Annotation Mode before locking relative mouse",
                "warning",
                cx,
            );
            return;
        }

        // Pair Relative Mouse Lock with Grab All Keys so the configured Escape Chord always works.
        let mut auto_engaged_grab = false;
        if !self.keyboard_grab_enabled {
            if let Err(err) = self.set_keyboard_grab_inner(true, false, Some(window), cx) {
                self.show_toast(err, "error", cx);
                return;
            }
            auto_engaged_grab = true;
        } else {
            self.restore_viewport_focus_if_unblocked(window, cx);
            self.sync_keyboard_grab_arming(window);
        }

        // Flush any GPUI-tracked absolute mouse buttons before switching to raw WM_INPUT deltas.
        if self.pressed_mouse_mask != 0 {
            let (rx, ry) = self.hover_coords.unwrap_or((0, 0));
            if let Some(mon_idx) = self.hovered_monitor_index {
                sess.send_human_mouse_on_monitor(mon_idx, rx, ry, 0);
            } else {
                sess.send_human_mouse(rx, ry, 0);
            }
            self.pressed_mouse_mask = 0;
        }

        let bounds = self.relative_mouse_target_bounds();
        let scale_factor = window.scale_factor();
        if let Err(err) = self
            .relative_mouse
            .lock_window(self.window_hwnd, sess, bounds, scale_factor)
        {
            if auto_engaged_grab {
                let _ = self.set_keyboard_grab_inner(false, false, Some(window), cx);
            }
            self.show_toast(err, "error", cx);
            return;
        }

        self.relative_mouse_locked = true;
        self.relative_mouse_auto_engaged_grab = auto_engaged_grab;
        self.cancel_active_pinch();
        self.pen_input.clear_window(self.window_hwnd);
        self.update_remote_cursor_local_pos(None, cx);
        if self.is_fullscreen && !self.fullscreen_pill_pinned {
            self.fullscreen_pill_visible = false;
            self.fullscreen_pill_hovered = false;
            self.fullscreen_pill_hide_at = None;
        }
        self.show_toast(
            format!(
                "Relative Mouse Lock ON — Press {} to release",
                self.keyboard_grab_escape_chord.label()
            ),
            "info",
            cx,
        );
        cx.notify();
    }

    pub fn unlock_relative_mouse(&mut self, restore_grab: bool, cx: &mut Context<Self>) {
        let was_locked = self.relative_mouse_locked;
        self.relative_mouse_locked = false;
        self.relative_mouse.unlock_window(self.window_hwnd);
        if was_locked {
            crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
        }
        let auto_grab = std::mem::take(&mut self.relative_mouse_auto_engaged_grab);
        if restore_grab && auto_grab && self.keyboard_grab_enabled {
            let _ = self.set_keyboard_grab_inner(false, false, None, cx);
        }
        if was_locked {
            cx.notify();
        }
    }

    pub fn set_relative_mouse_sensitivity_pct(&mut self, pct: u16, cx: &mut Context<Self>) {
        let updated = CONFIG_STORE.set_relative_mouse_sensitivity_pct(pct);
        self.relative_mouse_sensitivity_pct = updated.relative_mouse_sensitivity_pct;
        self.sanitized_config.ui = updated;
        self.relative_mouse
            .set_sensitivity_pct(self.relative_mouse_sensitivity_pct);
        cx.notify();
    }

    pub fn set_pinch_gesture_mode(&mut self, mode: PinchGestureMode, cx: &mut Context<Self>) {
        let updated = CONFIG_STORE.set_pinch_gesture_mode(mode);
        self.pinch_gesture_mode = updated.pinch_gesture_mode;
        self.sanitized_config.ui = updated;
        self.sync_popout_preferences(cx);
        cx.notify();
    }

    pub fn stylus_detected(&self) -> bool {
        self.pen_input.stylus_detected()
    }

    pub fn pen_input_handle(&self) -> PenInputHandle {
        self.pen_input.handle()
    }

    pub fn cancel_active_pinch(&mut self) {
        self.pinch_wheel_acc.reset();
        self.scroll_acc.reset();
        self.scroll_acc_monitor = None;
        if let Some((mon, x, y, flags)) = self.pinch_active.take()
            && let Some(ref s) = self.active_session
        {
            let _ = s.release_human_pinch(mon, x, y, flags);
        }
        if self.pinch_legacy_ctrl_held {
            self.pinch_legacy_ctrl_held = false;
            if let Some(ref s) = self.active_session
                && !self.held_modifier_syms.contains(&keysym::CTRL)
            {
                let _ = s.release_human_key(keysym::CTRL);
            }
        }
    }

    /// True when a confirmation-critical floating HUD banner (15s Display Mode Keep/Revert or
    /// Co-Pilot / MCP Approve/Deny gate) is overlaid on the active session viewport so stylus taps
    /// always click GPUI confirmation buttons rather than leaking ink strokes onto the remote PC.
    pub fn has_blocking_viewport_hud(&self) -> bool {
        let Some(active_sid) = self.active_session_id.as_deref() else {
            return false;
        };
        if self
            .pending_display_confirm
            .as_ref()
            .is_some_and(|p| p.session_id == active_sid)
        {
            return true;
        }
        self.all_pending_approvals
            .iter()
            .any(|a| a.session_id == active_sid)
    }

    /// Returns logical-pixel exclusion rects covering interactive floating viewport chrome
    /// (pinned or auto-shown fullscreen pill, top-stacked Record-to-Playbook Stop/Cancel pill and
    /// Region Watcher alert banner, bottom HUD toast, bottom-right Support Chat drawer,
    /// top-center Annotation Toolbar, and docked bottom Remote Shell drawer) so Windows Ink stylus
    /// taps on those controls fall through to GPUI natively.
    pub fn viewport_pen_exclusion_rects(&self) -> [Option<(f32, f32, f32, f32)>; 5] {
        let Some(vb) = self.viewport_bounds.get() else {
            return [None; 5];
        };
        let is_native = self
            .active_session
            .as_ref()
            .is_some_and(|s| s.host.protocol == HostProtocol::Native);
        let chat_visible = self.support_chat_open
            && self.active_session.as_ref().is_some_and(|s| {
                let info = s.get_info();
                info.protocol == HostProtocol::Native
                    && info.connected
                    && info.support_chat_supported
            });
        let shell_visible = self.shell_drawer_open && is_native;
        compute_viewport_pen_exclusion_rects(
            vb,
            self.is_fullscreen_pill_shown(),
            self.is_recording_active_session(),
            !self.watcher_alerts.is_empty(),
            !self.side_by_side_monitors.is_empty(),
            self.hud_toast.is_some(),
            chat_visible,
            self.annotation_mode.is_some(),
            shell_visible,
            self.shell_drawer_expanded,
        )
    }

    /// Processes a GPUI `ScrollEvent` over the primary (`monitor_index == None`) or a specific
    /// Side-by-Side monitor canvas using drift-free `PrecisionScrollAccumulator`.
    /// Returns `true` when consumed (caller should stop propagation).
    pub fn handle_canvas_scroll(
        &mut self,
        monitor_index: Option<u32>,
        rx: i32,
        ry: i32,
        evt: &gpui::ScrollEvent,
    ) -> bool {
        let Some(s) = self.active_session.clone() else {
            return false;
        };
        if self.scroll_acc_monitor != monitor_index {
            self.scroll_acc.reset();
            self.scroll_acc_monitor = monitor_index;
        }
        if evt.touch_phase == gpui::TouchPhase::Started {
            self.scroll_acc.reset();
        }
        let (wy, wx, is_pixels) = match evt.delta {
            gpui::ScrollDelta::Lines(pt) => {
                let (wy, wx) = self.scroll_acc.accumulate_lines(pt.x, pt.y);
                (wy, wx, false)
            }
            gpui::ScrollDelta::Pixels(pt) => {
                let dx: f32 = pt.x.into();
                let dy: f32 = pt.y.into();
                let (wy, wx) = self.scroll_acc.accumulate_pixels(dx, dy);
                (wy, wx, true)
            }
        };
        if matches!(
            evt.touch_phase,
            gpui::TouchPhase::Ended | gpui::TouchPhase::Cancelled
        ) {
            self.scroll_acc.reset();
        }
        if wy != 0 || wx != 0 {
            self.note_user_activity();
            let base = i32::from(self.pressed_mouse_mask);
            if let Some(mon_idx) = monitor_index {
                s.send_human_wheel_on_monitor(mon_idx, rx, ry, base, wy, wx);
            } else {
                s.send_human_wheel(rx, ry, base, wy, wx);
            }
            true
        } else if is_pixels {
            self.note_user_activity();
            true
        } else {
            false
        }
    }

    /// Processes a GPUI `PinchEvent` over a remote canvas, routing to `0x38 PinchGestureEvent`
    /// on modern Native hosts or smooth client-side `Ctrl + High-Res Wheel` on legacy / RDP / VNC
    /// / Sandbox peers.
    pub fn handle_canvas_pinch(
        &mut self,
        monitor_index: u32,
        is_primary_single: bool,
        rx: i32,
        ry: i32,
        evt: &gpui::PinchEvent,
    ) -> bool {
        let Some(s) = self.active_session.clone() else {
            return false;
        };
        self.note_user_activity();
        let info = s.get_info();
        let ppm = if evt.delta.is_finite() {
            (f64::from(evt.delta) * 1_000_000.0)
                .round()
                .clamp(
                    -f64::from(PINCH_SCALE_DELTA_PPM_MAX),
                    f64::from(PINCH_SCALE_DELTA_PPM_MAX),
                ) as i32
        } else {
            0
        };
        let flags = if self.pinch_gesture_mode == PinchGestureMode::TouchPinch {
            PINCH_FLAG_PREFER_TOUCH
        } else {
            0
        };

        if info.protocol == HostProtocol::Native && info.precision_gesture_supported {
            match evt.phase {
                gpui::TouchPhase::Started => {
                    if let Some((prev_m, prev_x, prev_y, prev_f)) = self.pinch_active.take() {
                        let _ = s.release_human_pinch(prev_m, prev_x, prev_y, prev_f);
                    }
                    if !s.send_human_pinch(NativePinchGestureEvent {
                        monitor_index,
                        x: rx,
                        y: ry,
                        phase: PinchPhase::Start,
                        flags,
                        scale_delta_ppm: 0,
                    }) {
                        return false;
                    }
                    self.pinch_active = Some((monitor_index, rx, ry, flags));
                    if ppm != 0 {
                        let _ = s.send_human_pinch(NativePinchGestureEvent {
                            monitor_index,
                            x: rx,
                            y: ry,
                            phase: PinchPhase::Update,
                            flags,
                            scale_delta_ppm: ppm,
                        });
                    }
                }
                gpui::TouchPhase::Moved => {
                    let prev_flags = if let Some((prev_m, prev_x, prev_y, prev_f)) = self.pinch_active {
                        if prev_m != monitor_index {
                            let _ = s.release_human_pinch(prev_m, prev_x, prev_y, prev_f);
                            self.pinch_active = None;
                            if !s.send_human_pinch(NativePinchGestureEvent {
                                monitor_index,
                                x: rx,
                                y: ry,
                                phase: PinchPhase::Start,
                                flags,
                                scale_delta_ppm: 0,
                            }) {
                                return false;
                            }
                            flags
                        } else {
                            prev_f
                        }
                    } else {
                        if !s.send_human_pinch(NativePinchGestureEvent {
                            monitor_index,
                            x: rx,
                            y: ry,
                            phase: PinchPhase::Start,
                            flags,
                            scale_delta_ppm: 0,
                        }) {
                            return false;
                        }
                        flags
                    };
                    self.pinch_active = Some((monitor_index, rx, ry, prev_flags));
                    if ppm != 0 {
                        let _ = s.send_human_pinch(NativePinchGestureEvent {
                            monitor_index,
                            x: rx,
                            y: ry,
                            phase: PinchPhase::Update,
                            flags: prev_flags,
                            scale_delta_ppm: ppm,
                        });
                    }
                }
                gpui::TouchPhase::Ended => {
                    let Some((m, _, _, f)) = self.pinch_active.take() else {
                        return false;
                    };
                    if ppm != 0 {
                        let _ = s.send_human_pinch(NativePinchGestureEvent {
                            monitor_index: m,
                            x: rx,
                            y: ry,
                            phase: PinchPhase::Update,
                            flags: f,
                            scale_delta_ppm: ppm,
                        });
                    }
                    if !s.send_human_pinch(NativePinchGestureEvent {
                        monitor_index: m,
                        x: rx,
                        y: ry,
                        phase: PinchPhase::End,
                        flags: f,
                        scale_delta_ppm: 0,
                    }) {
                        let _ = s.release_human_pinch(m, rx, ry, f);
                    }
                }
                gpui::TouchPhase::Cancelled => {
                    let Some((m, prev_x, prev_y, f)) = self.pinch_active.take() else {
                        return false;
                    };
                    let _ = s.release_human_pinch(m, prev_x, prev_y, f);
                }
            }
            return true;
        }

        // Legacy Native (<= v0.1.25), RDP, VNC, or Sandbox fallback: smooth Ctrl + High-Res Wheel
        // with lazy virtual Ctrl press (only once wy != 0) and Watch/Autonomous-safe key release.
        let can_send = info.connected
            && info.input_allowed
            && Self::is_human_input_mode(info.control_mode);
        let emit_wheel = |wy: i16| {
            let base = i32::from(self.pressed_mouse_mask);
            if is_primary_single {
                s.send_human_wheel(rx, ry, base, wy, 0);
            } else {
                s.send_human_wheel_on_monitor(monitor_index, rx, ry, base, wy, 0);
            }
        };
        match evt.phase {
            gpui::TouchPhase::Started => {
                if !can_send {
                    return false;
                }
                self.pinch_wheel_acc.reset();
                let wy = self.pinch_wheel_acc.accumulate_ppm(ppm);
                if wy != 0 {
                    if !self.held_modifier_syms.contains(&keysym::CTRL)
                        && !evt.modifiers.control
                        && !self.pinch_legacy_ctrl_held
                    {
                        s.send_human_key(true, keysym::CTRL);
                        self.pinch_legacy_ctrl_held = true;
                    }
                    emit_wheel(wy);
                }
                true
            }
            gpui::TouchPhase::Moved => {
                if !can_send {
                    self.cancel_active_pinch();
                    return false;
                }
                let wy = self.pinch_wheel_acc.accumulate_ppm(ppm);
                if wy != 0 {
                    if !self.held_modifier_syms.contains(&keysym::CTRL)
                        && !evt.modifiers.control
                        && !self.pinch_legacy_ctrl_held
                    {
                        s.send_human_key(true, keysym::CTRL);
                        self.pinch_legacy_ctrl_held = true;
                    }
                    emit_wheel(wy);
                }
                true
            }
            gpui::TouchPhase::Ended | gpui::TouchPhase::Cancelled => {
                if evt.phase == gpui::TouchPhase::Ended && can_send && ppm != 0 {
                    let wy = self.pinch_wheel_acc.accumulate_ppm(ppm);
                    if wy != 0 {
                        if !self.held_modifier_syms.contains(&keysym::CTRL)
                            && !evt.modifiers.control
                            && !self.pinch_legacy_ctrl_held
                        {
                            s.send_human_key(true, keysym::CTRL);
                            self.pinch_legacy_ctrl_held = true;
                        }
                        emit_wheel(wy);
                    }
                }
                self.pinch_wheel_acc.reset();
                if self.pinch_legacy_ctrl_held {
                    self.pinch_legacy_ctrl_held = false;
                    if !self.held_modifier_syms.contains(&keysym::CTRL) {
                        let _ = s.release_human_key(keysym::CTRL);
                    }
                }
                true
            }
        }
    }

    fn sync_pen_input_targets(&self, window: &Window) {
        if self.window_hwnd == 0
            || !window.is_window_active()
            || self.relative_mouse_locked
            || self.viewport_draw.is_some()
            || self.annotation_mode.is_some()
            || self.has_blocking_modal_or_popover()
            || self.has_blocking_viewport_hud()
            || self.vault_status.locked
        {
            self.pen_input.clear_window(self.window_hwnd);
            return;
        }
        let Some(sess) = self.active_session.as_ref() else {
            self.pen_input.clear_window(self.window_hwnd);
            return;
        };
        let info = sess.get_info();
        if info.protocol != HostProtocol::Native
            || !info.connected
            || !info.input_allowed
            || !info.pen_input_supported
            || !Self::is_human_input_mode(info.control_mode)
        {
            self.pen_input.clear_window(self.window_hwnd);
            return;
        }

        let clip_bounds = self.viewport_bounds.get();
        let hud_excls = self.viewport_pen_exclusion_rects();
        let mut allowed_monitors: Vec<u32> = Vec::with_capacity(4);
        let mut targets: Vec<PenCanvasTarget> = Vec::with_capacity(4);
        if self.side_by_side_monitors.is_empty() {
            allowed_monitors.push(info.active_monitor_index);
            if let Some(cb) = self.viewport_canvas_bounds.get()
                && let Some(t) = PenCanvasTarget::from_gpui_bounds_clipped(
                    info.active_monitor_index,
                    cb,
                    clip_bounds,
                    hud_excls,
                    info.width,
                    info.height,
                )
            {
                targets.push(t);
            }
        } else {
            for &mon_idx in &self.side_by_side_monitors {
                allowed_monitors.push(mon_idx);
                let (rw, rh) = info
                    .remote_monitors
                    .iter()
                    .find(|m| m.index == mon_idx)
                    .map(|m| (m.width, m.height))
                    .unwrap_or((info.width, info.height));
                let bounds = if mon_idx == info.active_monitor_index {
                    self.viewport_canvas_bounds.get()
                } else {
                    self.secondary_canvas_bounds
                        .get(&mon_idx)
                        .and_then(|c| c.get())
                };
                if let Some(cb) = bounds
                    && let Some(t) = PenCanvasTarget::from_gpui_bounds_clipped(
                        mon_idx,
                        cb,
                        clip_bounds,
                        hud_excls,
                        rw,
                        rh,
                    )
                {
                    targets.push(t);
                }
            }
        }

        self.pen_input.sync_window(
            self.window_hwnd,
            Some(sess.clone()),
            &allowed_monitors,
            &targets,
            window.scale_factor(),
        );
    }

    fn handle_relative_mouse_ui_event(
        &mut self,
        ev: RelativeMouseUiEvent,
        cx: &mut Context<Self>,
    ) {
        let RelativeMouseUiEvent::AutoReleased { hwnd, reason } = ev;
        if hwnd == self.window_hwnd {
            if self.relative_mouse_locked {
                self.relative_mouse_locked = false;
                crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
                let auto_grab = std::mem::take(&mut self.relative_mouse_auto_engaged_grab);
                if auto_grab && self.keyboard_grab_enabled {
                    let _ = self.set_keyboard_grab_inner(false, false, None, cx);
                }
                if self.is_fullscreen {
                    self.reveal_fullscreen_pill(Duration::from_secs(3), cx);
                }
                if !matches!(
                    reason,
                    RelativeMouseReleaseReason::WindowDestroyed
                        | RelativeMouseReleaseReason::SupersededByOtherWindow
                ) {
                    self.show_toast("Relative Mouse Lock released", "info", cx);
                }
                cx.notify();
            }
            return;
        }
        let popout_view = self
            .open_monitor_windows
            .values()
            .find(|e| e.window_hwnd == hwnd)
            .map(|e| e.view.clone());
        if let Some(view) = popout_view {
            let should_check_idle =
                view.update(cx, |mv, cx| mv.handle_relative_mouse_auto_released(cx));
            if should_check_idle {
                self.maybe_stop_grab_hook_if_idle(cx);
            }
        }
    }

    /// Reconciles GPUI's asynchronous `window.toggle_fullscreen()` state transitions with
    /// topbar collapse, floating pill reveal, and optional auto-grab in fullscreen.
    pub fn sync_fullscreen_and_grab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now_fs = window.is_fullscreen();
        if now_fs != self.is_fullscreen {
            if self.relative_mouse_locked {
                if !now_fs {
                    // Exiting fullscreen: restore auto-engaged grab cleanly.
                    self.unlock_relative_mouse(true, cx);
                } else if self.relative_mouse_auto_engaged_grab && self.auto_grab_in_fullscreen {
                    // Entering fullscreen with Auto-Grab enabled: hand ownership of auto-engaged
                    // grab over to fullscreen so exiting fullscreen later restores it cleanly.
                    self.keyboard_grab_auto_engaged = true;
                    self.unlock_relative_mouse(false, cx);
                } else {
                    self.unlock_relative_mouse(true, cx);
                }
            }
            self.is_fullscreen = now_fs;
            if now_fs {
                self.close_topbar_popovers();
                self.fullscreen_pill_visible = true;
                self.fullscreen_pill_hovered = false;
                self.fullscreen_pill_hide_at = if self.fullscreen_pill_pinned {
                    None
                } else {
                    Some(Instant::now() + Duration::from_millis(2500))
                };
                if self.auto_grab_in_fullscreen && !self.keyboard_grab_enabled {
                    if let Some(ref s) = self.active_session {
                        let info = s.get_info();
                        if Self::is_human_input_mode(info.control_mode) {
                            if info.connected {
                                if let Err(err) =
                                    self.set_keyboard_grab_inner(true, true, Some(window), cx)
                                {
                                    self.show_toast(err, "warning", cx);
                                }
                            } else {
                                self.pending_fullscreen_auto_grab = true;
                                self.restore_viewport_focus_if_unblocked(window, cx);
                            }
                        } else {
                            self.restore_viewport_focus_if_unblocked(window, cx);
                        }
                    }
                } else {
                    self.restore_viewport_focus_if_unblocked(window, cx);
                }
            } else {
                self.fullscreen_pill_visible = false;
                self.fullscreen_pill_hovered = false;
                self.fullscreen_pill_hide_at = None;
                self.pending_fullscreen_auto_grab = false;
                if self.keyboard_grab_auto_engaged {
                    let _ = self.set_keyboard_grab_inner(false, false, Some(window), cx);
                }
            }
            cx.notify();
        }
        self.sync_keyboard_grab_arming(window);
    }

    /// Safe to invoke at the top of `render()` without calling `cx.notify()` synchronously:
    /// updates lock-free grab arming and schedules `sync_fullscreen_and_grab` on the next window
    /// tick if GPUI flipped fullscreen outside `observe_window_bounds`.
    pub fn sync_render_window_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_keyboard_grab_arming(window);
        if self.relative_mouse_locked {
            if !self.relative_mouse.is_window_locked(self.window_hwnd)
                || !self.is_relative_mouse_eligible(window)
            {
                // Synchronously clear UI lock state & unhide OS cursor BEFORE `render_viewport`
                // paints this frame so the same frame can never re-hide the cursor.
                self.relative_mouse_locked = false;
                self.relative_mouse.unlock_window(self.window_hwnd);
                crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
                let weak = cx.entity().downgrade();
                window.defer(cx, move |_window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let auto_grab = std::mem::take(&mut this.relative_mouse_auto_engaged_grab);
                        if auto_grab && this.keyboard_grab_enabled {
                            let _ = this.set_keyboard_grab_inner(false, false, None, cx);
                        }
                        cx.notify();
                    });
                });
            } else {
                let bounds = self.relative_mouse_target_bounds();
                self.relative_mouse.update_clip_rect(
                    self.window_hwnd,
                    bounds,
                    window.scale_factor(),
                );
            }
        }
        self.sync_pen_input_targets(window);
        self.sync_shell_drawer_resize(window, cx);
        self.sync_chat_scroll_state();
        // Keep the Windows native title / taskbar / Alt+Tab label synced with the active host's full name.
        let desired_title = match self.active_session.as_ref() {
            Some(s) => format!("{} — VersyxDesk", s.host.name),
            None => "VersyxDesk — Versyx Digital".to_string(),
        };
        if desired_title != self.last_synced_window_title {
            self.last_synced_window_title = desired_title.clone();
            window.set_window_title(&desired_title);
        }
        if window.is_fullscreen() != self.is_fullscreen {
            let weak = cx.entity().downgrade();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.sync_fullscreen_and_grab(window, cx);
                });
            });
        }
    }

    pub fn toggle_fullscreen_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_topbar_popovers();
        self.release_held_modifiers(cx);
        window.toggle_fullscreen();
        cx.notify();
    }

    pub fn toggle_keyboard_grab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_fullscreen_auto_grab = false;
        let next = !self.keyboard_grab_enabled;
        match self.set_keyboard_grab_inner(next, false, Some(window), cx) {
            Ok(()) => {
                if next {
                    self.show_toast(
                        format!(
                            "Keyboard Grab ON — Escape with {}",
                            self.keyboard_grab_escape_chord.label()
                        ),
                        "info",
                        cx,
                    );
                } else {
                    self.show_toast("Keyboard Grab OFF", "info", cx);
                }
            }
            Err(err) => {
                self.show_toast(err, "error", cx);
            }
        }
        cx.notify();
    }

    fn schedule_grab_drain_cleanup(&mut self, cx: &mut Context<Self>) {
        let rt = self.tokio_rt.clone();
        self.grab_drain_task = Some(cx.spawn(async move |weak, cx| {
            let _ = rt
                .spawn(async {
                    tokio::time::sleep(Duration::from_millis(650)).await;
                })
                .await;
            let _ = weak.update(cx, |this, _cx| {
                if !this.keyboard_grab_enabled && !this.any_popout_grab_enabled() {
                    this.keyboard_grab.stop();
                }
                this.grab_drain_task = None;
            });
        }));
    }

    pub fn ensure_popout_grab_hook_running(&mut self) -> Result<(), String> {
        self.grab_drain_task = None;
        self.keyboard_grab
            .set_escape_chord(self.keyboard_grab_escape_chord);
        self.keyboard_grab.set_hook_running(true)
    }

    /// Lock-free check of whether any open pop-out monitor window currently has Keyboard Grab
    /// enabled (uses shared `AtomicBool` flags — never calls `Entity::read(cx)` so it is 100%
    /// re-entrancy safe even when invoked from inside a `MonitorWindowView` update!).
    pub fn any_popout_grab_enabled(&self) -> bool {
        self.open_monitor_windows
            .values()
            .any(|e| e.grab_enabled.load(Ordering::Acquire))
    }

    pub fn maybe_stop_grab_hook_if_idle(&mut self, cx: &mut Context<Self>) {
        if self.keyboard_grab_enabled || self.any_popout_grab_enabled() {
            return;
        }
        if self.keyboard_grab.request_graceful_stop() {
            self.schedule_grab_drain_cleanup(cx);
        } else {
            self.grab_drain_task = None;
        }
    }

    fn sync_popout_preferences(&self, cx: &mut Context<Self>) {
        let cursor_sync = self.remote_cursor_sync;
        let chord = self.keyboard_grab_escape_chord;
        let auto_grab = self.auto_grab_in_fullscreen;
        let pinch_mode = self.pinch_gesture_mode;
        let resolved_language = self.resolved_language;
        let views: Vec<Entity<MonitorWindowView>> = self
            .open_monitor_windows
            .values()
            .map(|e| e.view.clone())
            .collect();
        for view in views {
            view.update(cx, |mv, cx| {
                mv.sync_preferences(
                    cursor_sync,
                    chord,
                    auto_grab,
                    pinch_mode,
                    resolved_language,
                    cx,
                );
            });
        }
    }

    /// Recomputes live display-language runtime state across main window, `gpui-component`,
    /// `topbar/layout.rs` text-measurement & hysteresis caches, and open pop-out windows without
    /// requiring a `&mut Window` (safe to call from background `poll_tick` config-revision sync).
    fn apply_language_state_inner(
        &mut self,
        pref: versyxdesk_core::i18n::LanguagePreference,
        cx: &mut Context<Self>,
    ) {
        let normalized = pref.normalize_for_runtime(versyxdesk_core::i18n::is_pseudo_locale_allowed());
        let resolved =
            versyxdesk_core::i18n::resolve_runtime_language(normalized, self.os_detected_locale);
        self.language_pref = normalized;
        self.resolved_language = resolved;
        crate::theme::sync_gpui_locale(resolved);
        self.chrome_measure_cache.invalidate();
        self.chrome_layout_resolver.invalidate();
        self.sync_popout_preferences(cx);
        cx.refresh_windows();
        cx.notify();
    }

    /// Recomputes live display-language runtime state (DirectWrite font fallbacks,
    /// `gpui-component` locale, `topbar/layout.rs` text-measurement & hysteresis caches, and
    /// open pop-out monitor windows) without persisting to disk.
    pub fn apply_language_state(
        &mut self,
        pref: versyxdesk_core::i18n::LanguagePreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_language_state_inner(pref, cx);
        window.refresh();
    }

    /// Persists a user-selected display language to `config.json` and hot-reloads the client UI,
    /// `gpui-component` built-in widgets, and open pop-out windows immediately without restart.
    pub fn set_language_preference(
        &mut self,
        pref: versyxdesk_core::i18n::LanguagePreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let allow_pseudo = versyxdesk_core::i18n::is_pseudo_locale_allowed();
        if let Err(err) = pref.validate_for_write(allow_pseudo) {
            let msg = versyxdesk_core::i18n::t_fmt(
                self.resolved_language,
                versyxdesk_core::i18n::MsgKey::LangPickerToastSaveFailed,
                &[("error", err)],
            );
            self.show_toast(msg, "warning", cx);
            return;
        }
        self.sanitized_config.ui = CONFIG_STORE.set_language(pref);
        let saved_pref = self.sanitized_config.ui.language;
        self.close_topbar_popovers();
        self.apply_language_state(saved_pref, window, cx);
        let label = crate::language_picker::preference_display_label(
            saved_pref,
            self.os_detected_locale,
            self.resolved_language,
        );
        let toast = versyxdesk_core::i18n::t_fmt(
            self.resolved_language,
            versyxdesk_core::i18n::MsgKey::LangPickerToastUpdated,
            &[("language", label.as_str())],
        );
        self.show_toast(toast, "success", cx);
        self.restore_viewport_focus_if_unblocked(window, cx);
        self.sync_keyboard_grab_arming(window);
    }

    fn set_keyboard_grab_inner(
        &mut self,
        enabled: bool,
        auto_engaged: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if enabled {
            let Some(ref s) = self.active_session else {
                return Err("Connect to a remote session to enable Keyboard Grab".into());
            };
            if !Self::is_human_input_mode(s.get_info().control_mode) {
                return Err("Switch to Human or Co-Pilot mode to enable Keyboard Grab".into());
            }
            self.grab_drain_task = None;
            self.pending_fullscreen_auto_grab = false;
            self.keyboard_grab
                .set_escape_chord(self.keyboard_grab_escape_chord);
            self.keyboard_grab.set_hook_running(true)?;
            self.keyboard_grab_enabled = true;
            self.keyboard_grab_auto_engaged = auto_engaged;
            if let Some(w) = window {
                self.restore_viewport_focus_if_unblocked(w, cx);
                self.sync_keyboard_grab_arming(w);
            }
        } else {
            self.unlock_relative_mouse(false, cx);
            self.keyboard_grab_enabled = false;
            self.keyboard_grab_auto_engaged = false;
            self.pending_fullscreen_auto_grab = false;
            self.keyboard_grab
                .set_window_armed(0, self.window_hwnd, false);
            self.maybe_stop_grab_hook_if_idle(cx);
            self.release_held_modifiers(cx);
        }
        Ok(())
    }

    pub fn disable_keyboard_grab(&mut self, cx: &mut Context<Self>) {
        self.unlock_relative_mouse(false, cx);
        self.pending_fullscreen_auto_grab = false;
        self.keyboard_grab_enabled = false;
        self.keyboard_grab_auto_engaged = false;
        self.keyboard_grab
            .set_window_armed(0, self.window_hwnd, false);
        if !self.any_popout_grab_enabled() {
            self.grab_drain_task = None;
            self.keyboard_grab.stop();
        }
        self.release_held_modifiers(cx);
    }

    pub fn set_keyboard_grab_escape_chord(
        &mut self,
        chord: KeyboardGrabEscapeChord,
        cx: &mut Context<Self>,
    ) {
        self.keyboard_grab_escape_chord = chord;
        self.keyboard_grab.set_escape_chord(chord);
        self.sanitized_config.ui = CONFIG_STORE.set_keyboard_grab_escape_chord(chord);
        self.sync_popout_preferences(cx);
        self.show_toast(
            format!("Keyboard Grab escape chord set to {}", chord.label()),
            "info",
            cx,
        );
        cx.notify();
    }

    pub fn toggle_auto_grab_in_fullscreen(&mut self, cx: &mut Context<Self>) {
        let next = !self.auto_grab_in_fullscreen;
        self.auto_grab_in_fullscreen = next;
        if !next {
            self.pending_fullscreen_auto_grab = false;
        }
        self.sanitized_config.ui = CONFIG_STORE.set_auto_grab_in_fullscreen(next);
        self.sync_popout_preferences(cx);
        self.show_toast(
            if next {
                "Auto-Grab in Fullscreen enabled"
            } else {
                "Auto-Grab in Fullscreen disabled"
            },
            "info",
            cx,
        );
        cx.notify();
    }

    pub fn toggle_fullscreen_pill_pinned(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = !self.fullscreen_pill_pinned;
        self.fullscreen_pill_pinned = next;
        self.sanitized_config.ui = CONFIG_STORE.set_fullscreen_pill_pinned(next);
        if next {
            self.fullscreen_pill_visible = true;
            self.fullscreen_pill_hide_at = None;
        } else if !self.fullscreen_pill_hovered {
            self.fullscreen_pill_hide_at = Some(Instant::now() + Duration::from_millis(1200));
        }
        self.restore_viewport_focus_if_unblocked(window, cx);
        cx.notify();
    }

    pub fn on_fullscreen_pill_hotzone_hover(&mut self, cx: &mut Context<Self>) {
        if !self.is_fullscreen || self.relative_mouse_locked {
            return;
        }
        let was_visible = self.fullscreen_pill_visible;
        self.fullscreen_pill_visible = true;
        self.fullscreen_pill_hide_at = if self.fullscreen_pill_pinned {
            None
        } else {
            Some(Instant::now() + Duration::from_millis(2200))
        };
        if !was_visible {
            cx.notify();
        }
    }

    pub fn on_fullscreen_pill_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.fullscreen_pill_hovered = hovered;
        if hovered {
            self.fullscreen_pill_visible = true;
            self.fullscreen_pill_hide_at = None;
            self.update_remote_cursor_local_pos(None, cx);
        } else if !self.fullscreen_pill_pinned && self.is_fullscreen {
            self.fullscreen_pill_hide_at = Some(Instant::now() + Duration::from_millis(1200));
        }
    }

    pub fn reveal_fullscreen_pill(&mut self, hold_for: Duration, cx: &mut Context<Self>) {
        if !self.is_fullscreen {
            return;
        }
        self.fullscreen_pill_visible = true;
        self.fullscreen_pill_hide_at = if self.fullscreen_pill_pinned || self.fullscreen_pill_hovered
        {
            None
        } else {
            Some(Instant::now() + hold_for)
        };
        cx.notify();
    }

    pub fn cycle_active_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.exit_side_by_side_monitors(window, cx);
        if let Some(s) = self.active_session.clone() {
            let info = s.get_info();
            if info.remote_monitors.len() > 1 {
                let cur_pos = info
                    .remote_monitors
                    .iter()
                    .position(|m| m.index == info.active_monitor_index)
                    .unwrap_or(0);
                let next_mon = &info.remote_monitors[(cur_pos + 1) % info.remote_monitors.len()];
                s.select_monitor(next_mon.index);
                self.sync_multi_monitor_subscriptions_for_session(&s);
                self.show_toast(
                    format!(
                        "Switched to Display {} ({}×{})",
                        next_mon.index + 1,
                        next_mon.width,
                        next_mon.height
                    ),
                    "info",
                    cx,
                );
                self.restore_viewport_focus_if_unblocked(window, cx);
                cx.notify();
            }
        }
    }

    /// Returns the deduplicated number of distinct active monitors for a session across
    /// `subscribed_monitors`, `active_monitor_index`, and open pop-out windows (shared by
    /// both the Session Tab Bar and Mission Control badges).
    pub fn session_active_monitor_count(&self, sess: &SessionInfo) -> usize {
        let mut distinct_mons: Vec<u32> = sess.subscribed_monitors.clone();
        if distinct_mons.is_empty() {
            distinct_mons.push(sess.active_monitor_index);
        }
        for (s, mon_idx) in self.open_monitor_windows.keys() {
            if s == &sess.id && !distinct_mons.contains(mon_idx) {
                distinct_mons.push(*mon_idx);
            }
        }
        distinct_mons.len()
    }

    pub fn is_side_by_side_active(&self, info: &SessionInfo) -> bool {
        self.side_by_side_monitors.len() >= 2
            && info.multi_monitor_supported
            && info.remote_monitors.len() >= 2
            && self.viewport_draw.is_none()
    }

    pub fn cycle_session_tab(
        &mut self,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sessions.len() < 2 {
            return;
        }
        let len = self.sessions.len();
        let next_idx = match self
            .active_session_id
            .as_deref()
            .and_then(|sid| self.sessions.iter().position(|s| s.id == sid))
        {
            Some(cur) if reverse => (cur + len - 1) % len,
            Some(cur) => (cur + 1) % len,
            None if reverse => len - 1,
            None => 0,
        };
        let next_id = self.sessions[next_idx].id.clone();
        if let Some(sess) = SESSION_MANAGER.get_session(&next_id) {
            self.attach_session(sess, window, cx);
        }
    }

    pub fn toggle_side_by_side_monitors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.side_by_side_monitors.is_empty() {
            self.exit_side_by_side_monitors(window, cx);
            self.close_topbar_popovers();
            self.restore_viewport_focus_if_unblocked(window, cx);
            self.show_toast("Switched back to Single Monitor view", "info", cx);
            cx.notify();
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let info = sess.get_info();
        if !info.multi_monitor_supported {
            self.show_toast(
                "Side-by-Side requires Versyx Native v0.1.14+ or Direct RDP multi-monitor",
                "warning",
                cx,
            );
            return;
        }
        if info.remote_monitors.len() < 2 {
            self.show_toast("Only 1 display detected on remote PC", "info", cx);
            return;
        }
        self.viewport_draw = None;
        let open_popouts: Vec<u32> = self
            .open_monitor_windows
            .keys()
            .filter(|(sid, _)| sid == &sess.id)
            .map(|(_, mon)| *mon)
            .collect();
        let indices = select_side_by_side_monitors(
            &info.remote_monitors,
            info.active_monitor_index,
            &open_popouts,
        );
        let count = indices.len();
        self.side_by_side_monitors = indices;
        self.viewport_canvas_hovered = false;
        crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
        self.sync_secondary_frame_watchers(sess.clone(), window, cx);
        self.sync_multi_monitor_subscriptions_for_session(&sess);
        self.close_topbar_popovers();
        self.restore_viewport_focus_if_unblocked(window, cx);
        self.show_toast(format!("Side-by-Side view ({count} displays)"), "info", cx);
        cx.notify();
    }

    pub fn exit_side_by_side_monitors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side_by_side_monitors.is_empty()
            && self.secondary_frame_views.is_empty()
            && self.secondary_frame_tasks.is_empty()
        {
            return;
        }
        self.side_by_side_monitors.clear();
        self.secondary_frame_tasks.clear();
        for (_, fv) in self.secondary_frame_views.drain() {
            fv.update(cx, |view, cx| view.clear(window, cx));
        }
        self.secondary_annotation_views.clear();
        self.secondary_canvas_bounds.clear();
        self.hovered_monitor_index = None;
        if let Some(sess) = self.active_session.clone() {
            self.sync_multi_monitor_subscriptions_for_session(&sess);
        }
    }

    pub fn focus_single_monitor(
        &mut self,
        monitor_index: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.exit_side_by_side_monitors(window, cx);
        if let Some(sess) = self.active_session.clone() {
            sess.select_monitor(monitor_index);
            self.sync_multi_monitor_subscriptions_for_session(&sess);
            self.close_topbar_popovers();
            self.restore_viewport_focus_if_unblocked(window, cx);
            self.refresh_all_snapshots(cx);
        }
    }

    pub fn open_or_focus_monitor_window(
        &mut self,
        monitor_index: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let info = sess.get_info();
        if !info.multi_monitor_supported {
            self.show_toast(
                "Pop-out monitor windows require Versyx Native v0.1.14+ or Direct RDP multi-monitor",
                "warning",
                cx,
            );
            return;
        }
        let key = (sess.id.clone(), monitor_index);
        if self.pending_monitor_windows.contains_key(&key) {
            return;
        }
        if let Some(existing) = self.open_monitor_windows.get(&key) {
            let handle = existing.window;
            let ok = cx.update_window(handle, |_, win, _| win.activate_window()).is_ok();
            if ok {
                self.close_topbar_popovers();
                cx.notify();
                return;
            }
            self.open_monitor_windows.remove(&key);
        }

        let used_slots: HashSet<usize> = self
            .open_monitor_windows
            .values()
            .map(|e| e.grab_slot)
            .chain(self.pending_monitor_windows.values().copied())
            .collect();
        let Some(grab_slot) = (1..MAX_GRAB_WINDOWS).find(|s| !used_slots.contains(s)) else {
            self.show_toast(
                "Maximum 7 pop-out display windows are already open",
                "warning",
                cx,
            );
            return;
        };

        // Enforce the protocol's 4-display simultaneous streaming cap BEFORE opening a new pop-out
        // window so a 5th display never opens with a dropped watch channel and black canvas.
        let valid_mon = |idx: u32| {
            info.remote_monitors.is_empty()
                || info.remote_monitors.iter().any(|m| m.index == idx)
        };
        let mut active_set: HashSet<u32> = HashSet::new();
        active_set.insert(info.active_monitor_index);
        if self.active_session_id.as_deref() == Some(sess.id.as_str()) {
            for &idx in &self.side_by_side_monitors {
                if valid_mon(idx) {
                    active_set.insert(idx);
                }
            }
        }
        for (sid, mon_idx) in self
            .open_monitor_windows
            .keys()
            .chain(self.pending_monitor_windows.keys())
        {
            if sid == &sess.id && valid_mon(*mon_idx) {
                active_set.insert(*mon_idx);
            }
        }
        if !active_set.contains(&monitor_index) && active_set.len() >= MAX_SUBSCRIBED_MONITORS {
            self.show_toast(
                format!(
                    "Maximum {MAX_SUBSCRIBED_MONITORS} simultaneous displays per session — close another pop-out or exit Side-by-Side first"
                ),
                "warning",
                cx,
            );
            return;
        }

        let mon_label = info
            .remote_monitors
            .iter()
            .find(|m| m.index == monitor_index)
            .map(|m| format!("Display {} ({}×{})", m.index + 1, m.width, m.height))
            .unwrap_or_else(|| format!("Display {}", monitor_index + 1));
        let title = format!("{} — {mon_label} — VersyxDesk", info.host_name);
        let bounds = Bounds::centered(None, size(px(1180.), px(720.)), cx);
        let grab_handle = self.keyboard_grab.slot_handle();
        let rel_mouse_handle = self.relative_mouse.handle();
        let pen_input_handle = self.pen_input.handle();
        let pinch_mode = self.pinch_gesture_mode;
        let grab_enabled_flag = Arc::new(AtomicBool::new(false));
        let grab_enabled_for_view = grab_enabled_flag.clone();
        let cursor_sync_rx = self.remote_cursor_sync_tx.subscribe();
        let rt = self.tokio_rt.clone();
        let parent_wb = cx.entity().downgrade();
        let remote_cursor_sync = self.remote_cursor_sync;
        let escape_chord = self.keyboard_grab_escape_chord;
        let auto_grab = self.auto_grab_in_fullscreen;
        let resolved_language = self.resolved_language;
        let sess_for_win = sess.clone();
        let title_for_win = title.clone();

        type CreatedPopout = Option<(Entity<MonitorWindowView>, isize)>;
        let created_view: Rc<RefCell<CreatedPopout>> = Rc::new(RefCell::new(None));
        let created_view_c = created_view.clone();

        self.pending_monitor_windows.insert(key.clone(), grab_slot);

        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(title.into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                window_min_size: Some(size(px(640.), px(400.))),
                ..Default::default()
            },
            move |win, cx| {
                crate::theme::apply_versyx_theme(win, cx);
                win.set_window_title(&title_for_win);
                let pop_hwnd = extract_win32_hwnd(win);
                let view = cx.new(|cx| {
                    MonitorWindowView::new(
                        sess_for_win,
                        monitor_index,
                        grab_slot,
                        grab_handle,
                        rel_mouse_handle,
                        pen_input_handle,
                        grab_enabled_for_view,
                        cursor_sync_rx,
                        rt,
                        parent_wb,
                        remote_cursor_sync,
                        escape_chord,
                        auto_grab,
                        pinch_mode,
                        resolved_language,
                        win,
                        cx,
                    )
                });
                *created_view_c.borrow_mut() = Some((view.clone(), pop_hwnd));
                cx.new(|cx| Root::new(view, win, cx))
            },
        );
        cx.spawn_in(window, async move |weak, cx| {
            let open_res = open_task.await;
            let mut orphan_to_close: Option<gpui::AnyWindowHandle> = None;
            let wb_alive = weak
                .update_in(cx, |this, window, cx| {
                    this.pending_monitor_windows.remove(&key);
                    match &open_res {
                        Ok(win_handle) => {
                            let session_gone = sess.is_disposed()
                                || SESSION_MANAGER.get_session(&key.0).is_none();
                            if session_gone || this.open_monitor_windows.contains_key(&key) {
                                orphan_to_close = Some((*win_handle).into());
                                return;
                            }
                            if let Some((view, pop_hwnd)) = created_view.borrow_mut().take() {
                                this.open_monitor_windows.insert(
                                    key.clone(),
                                    OpenMonitorWindowEntry {
                                        window: (*win_handle).into(),
                                        view,
                                        window_hwnd: pop_hwnd,
                                        grab_slot,
                                        grab_enabled: grab_enabled_flag,
                                    },
                                );
                                this.sync_multi_monitor_subscriptions_for_session(&sess);
                                this.close_topbar_popovers();
                                this.restore_viewport_focus_if_unblocked(window, cx);
                                this.show_toast(format!("Popped out {mon_label}"), "info", cx);
                                cx.notify();
                            }
                        }
                        Err(err) => {
                            this.show_toast(
                                format!("Failed opening pop-out display window: {err}"),
                                "error",
                                cx,
                            );
                        }
                    }
                })
                .is_ok();
            if !wb_alive
                && let Ok(win_handle) = open_res
            {
                orphan_to_close = Some(win_handle.into());
            }
            if let Some(handle) = orphan_to_close {
                let orphan_view = created_view.borrow_mut().take().map(|(v, _)| v);
                let _ = cx.update_window(handle, |_, win, cx| {
                    if let Some(v) = orphan_view {
                        v.update(cx, |mv, cx| mv.cleanup_before_close(false, win, cx));
                    }
                    win.remove_window();
                });
            }
        })
        .detach();
    }

    pub fn on_monitor_window_closed(
        &mut self,
        session_id: &str,
        monitor_index: u32,
        cx: &mut Context<Self>,
    ) {
        self.open_monitor_windows
            .remove(&(session_id.to_string(), monitor_index));
        self.maybe_stop_grab_hook_if_idle(cx);
        if let Some(sess) = SESSION_MANAGER.get_session(session_id) {
            self.sync_multi_monitor_subscriptions_for_session(&sess);
        }
        cx.notify();
    }

    pub fn close_popout_windows_for_session(
        &mut self,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        let keys: Vec<(String, u32)> = self
            .open_monitor_windows
            .keys()
            .filter(|(sid, _)| sid == session_id)
            .cloned()
            .collect();
        for key in keys {
            if let Some(entry) = self.open_monitor_windows.remove(&key) {
                let view = entry.view.clone();
                let _ = cx.update_window(entry.window, |_, win, cx| {
                    // Pass `notify_parent = false` — we already hold a mutable lease on
                    // `VersyxDeskWorkbench` and removed `key` above!
                    view.update(cx, |mv, cx| mv.cleanup_before_close(false, win, cx));
                    win.remove_window();
                });
            }
        }
        self.maybe_stop_grab_hook_if_idle(cx);
    }

    pub fn close_all_popout_windows(&mut self, cx: &mut Context<Self>) {
        let entries: Vec<OpenMonitorWindowEntry> = self
            .open_monitor_windows
            .drain()
            .map(|(_, e)| e)
            .collect();
        for entry in entries {
            let view = entry.view.clone();
            let _ = cx.update_window(entry.window, |_, win, cx| {
                view.update(cx, |mv, cx| mv.cleanup_before_close(false, win, cx));
                win.remove_window();
            });
        }
        self.maybe_stop_grab_hook_if_idle(cx);
    }

    pub fn sync_multi_monitor_subscriptions_for_session(&self, sess: &DesktopSession) {
        if sess.host.protocol != HostProtocol::Native {
            return;
        }
        // Always update `sess.set_subscribed_monitors` even while transiently disconnected so
        // closing a pop-out or exiting Side-by-Side while offline never leaves stale subscriptions
        // that auto-resubscribe on reconnect (`DesktopSession` gates wire sends on connected + supported).
        let info = sess.get_info();
        let popout_indices: Vec<u32> = self
            .open_monitor_windows
            .keys()
            .filter(|(sid, _)| sid == &sess.id)
            .map(|(_, mon)| *mon)
            .collect();
        let sbs = if self.active_session_id.as_deref() == Some(sess.id.as_str()) {
            self.side_by_side_monitors.as_slice()
        } else {
            &[]
        };
        let desired = compute_desired_monitor_subscriptions(
            &info.remote_monitors,
            info.active_monitor_index,
            &popout_indices,
            sbs,
        );
        sess.set_subscribed_monitors(desired);
    }

    fn sync_secondary_frame_watchers(
        &mut self,
        sess: Arc<DesktopSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let primary_idx = sess.get_info().active_monitor_index;
        let needed: HashSet<u32> = self
            .side_by_side_monitors
            .iter()
            .copied()
            .filter(|&idx| idx != primary_idx)
            .collect();

        // Tear down any watcher/texture no longer needed
        let stale: Vec<u32> = self
            .secondary_frame_views
            .keys()
            .copied()
            .filter(|idx| !needed.contains(idx))
            .collect();
        for idx in stale {
            self.secondary_frame_tasks.remove(&idx);
            if let Some(fv) = self.secondary_frame_views.remove(&idx) {
                fv.update(cx, |v, cx| v.clear(window, cx));
            }
            self.secondary_annotation_views.remove(&idx);
            self.secondary_canvas_bounds.remove(&idx);
        }

        // Spawn watcher + DesktopFrameView for newly needed secondary tiles
        for idx in needed {
            if self.secondary_frame_views.contains_key(&idx) {
                continue;
            }
            let fv = cx.new(|_| DesktopFrameView::new());
            self.secondary_frame_views.insert(idx, fv.clone());
            let annot_ctx = Rc::new(Cell::new((false, idx, 0u32, 0u32)));
            let scene_ref = self.local_annotation_scene.clone();
            let annot_view = cx.new(|_| LocalAnnotationOverlayView::new(scene_ref, annot_ctx.clone()));
            self.secondary_annotation_views
                .insert(idx, (annot_view, annot_ctx));
            self.secondary_canvas_bounds
                .entry(idx)
                .or_insert_with(|| Rc::new(Cell::new(None)));

            let rt = self.tokio_rt.clone();
            let mut frame_rx = sess.subscribe_monitor_frames(idx);
            let (img_tx, mut img_rx) =
                tokio::sync::watch::channel::<Option<(u64, Arc<RenderImage>)>>(None);
            let rt_handle = rt.spawn(async move {
                let mut last_seq = 0u64;
                let mut last_ptr = 0usize;
                loop {
                    if img_tx.is_closed() {
                        break;
                    }
                    let frame = frame_rx.borrow_and_update().clone();
                    let ptr = Arc::as_ptr(&frame) as usize;
                    if frame.seq > 0
                        && (frame.seq != last_seq || ptr != last_ptr)
                        && frame.width > 1
                        && frame.height > 1
                    {
                        let seq = frame.seq;
                        last_seq = seq;
                        last_ptr = ptr;
                        let img_opt =
                            tokio::task::spawn_blocking(move || rgba_to_render_image(&frame))
                                .await
                                .ok()
                                .flatten();
                        if let Some(img) = img_opt {
                            img_tx.send_replace(Some((seq, img)));
                        }
                    }
                    tokio::select! {
                        changed = frame_rx.changed() => {
                            if changed.is_err() {
                                break;
                            }
                        }
                        _ = img_tx.closed() => {
                            break;
                        }
                    }
                }
            });
            let expected_sid = sess.id.clone();
            let task = cx.spawn(async move |weak, cx| {
                while img_rx.changed().await.is_ok() {
                    let Some((seq, img)) = img_rx.borrow_and_update().clone() else {
                        continue;
                    };
                    let alive = weak
                        .update(cx, |this, cx| {
                            if this.active_session_id.as_deref() != Some(expected_sid.as_str()) {
                                return false;
                            }
                            fv.update(cx, |view, cx| view.set_pending(seq, img, cx));
                            true
                        })
                        .unwrap_or(false);
                    if !alive {
                        break;
                    }
                }
                drop(img_rx);
                rt_handle.abort();
            });
            self.secondary_frame_tasks.insert(idx, task);
        }
    }

    pub fn handle_side_by_side_mouse_move(
        &mut self,
        monitor_index: u32,
        rx: i32,
        ry: i32,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let tile_changed = self.hovered_monitor_index != Some(monitor_index);
        self.hovered_monitor_index = Some(monitor_index);
        if tile_changed {
            cx.notify();
        }
        if self.hover_coords != Some((rx, ry)) {
            self.hover_coords = Some((rx, ry));
            if now.duration_since(self.last_hover_notify) >= Duration::from_millis(66) {
                self.last_hover_notify = now;
                self.hover_coords_view
                    .update(cx, |hv, cx| hv.set_coords(Some((rx, ry)), cx));
            }
        }
        if let Some(ref s) = self.active_session
            && (self.pressed_mouse_mask != 0
                || now.duration_since(self.last_hover_send) >= Duration::from_millis(16))
        {
            self.last_hover_send = now;
            s.send_human_mouse_on_monitor(
                monitor_index,
                rx,
                ry,
                i32::from(self.pressed_mouse_mask),
            );
        }
    }

    fn handle_grab_event(&mut self, ev: GrabEvent, cx: &mut Context<Self>) {
        let target_hwnd = match ev {
            GrabEvent::EscapeChord { hwnd, .. } | GrabEvent::Key { hwnd, .. } => hwnd,
        };
        if target_hwnd != self.window_hwnd {
            let popout_view = self
                .open_monitor_windows
                .values()
                .find(|e| e.window_hwnd == target_hwnd)
                .map(|e| e.view.clone());
            if let Some(view) = popout_view {
                let disarmed_by_escape = view.update(cx, |mv, cx| mv.handle_grab_event(ev, cx));
                if disarmed_by_escape {
                    self.maybe_stop_grab_hook_if_idle(cx);
                }
            }
            return;
        }
        match ev {
            GrabEvent::EscapeChord { hwnd, chord } => {
                if hwnd != self.window_hwnd {
                    return;
                }
                let was_rel_locked = self.relative_mouse_locked;
                self.unlock_relative_mouse(false, cx);
                self.keyboard_grab_enabled = false;
                self.keyboard_grab_auto_engaged = false;
                self.pending_fullscreen_auto_grab = false;
                let esc_key = match chord {
                    KeyboardGrabEscapeChord::CtrlAltG => "g",
                    KeyboardGrabEscapeChord::CtrlAltHome => "home",
                    KeyboardGrabEscapeChord::CtrlAltF12 => "f12",
                    KeyboardGrabEscapeChord::ScrollLock => "scrolllock",
                };
                self.suppressed_keyups.insert(esc_key.to_string());
                self.keyboard_grab
                    .set_window_armed(0, self.window_hwnd, false);
                self.maybe_stop_grab_hook_if_idle(cx);
                // Release remote held keys while preserving `prev_mods` so lifting physical
                // Ctrl/Alt ~50ms later never synthesizes a phantom remote Ctrl/Alt press!
                self.release_held_modifiers_preserving_prev_mods(cx);
                if self.is_fullscreen {
                    self.reveal_fullscreen_pill(Duration::from_secs(4), cx);
                }
                self.show_toast(
                    if was_rel_locked {
                        format!(
                            "Relative mouse & keyboard grab released ({})",
                            chord.label()
                        )
                    } else {
                        format!(
                            "Keyboard grab released ({}) — click Grab to resume",
                            chord.label()
                        )
                    },
                    "info",
                    cx,
                );
                cx.notify();
            }
            GrabEvent::Key {
                hwnd,
                keysym: ks,
                pressed,
                required_mods,
            } => {
                if hwnd != self.window_hwnd {
                    return;
                }
                let Some(ref s) = self.active_session else {
                    return;
                };
                let is_win_ks = ks == keysym::WIN || ks == keysym::SUPER_RIGHT;
                if !pressed {
                    let was_tracked = if is_win_ks {
                        self.held_modifier_syms.remove(&ks)
                    } else {
                        self.grabbed_pressed_keys.remove(&ks)
                    };
                    if was_tracked {
                        s.send_human_key(false, ks);
                        if is_win_ks
                            && !self.grabbed_win_combo_used
                            && !self.held_modifier_syms.contains(&keysym::WIN)
                            && !self.held_modifier_syms.contains(&keysym::SUPER_RIGHT)
                        {
                            self.record_human_grabbed_bare_win(cx);
                        }
                    }
                    return;
                }
                if !self.keyboard_grab_enabled || self.has_active_overlay() {
                    return;
                }
                let info = s.get_info();
                if !info.connected || !Self::is_human_input_mode(info.control_mode) {
                    return;
                }
                // Synchronize required non-Win modifiers first in case the fast hook event arrived
                // ahead of GPUI's `ModifiersChangedEvent`.
                if required_mods.ctrl && !self.held_modifier_syms.contains(&keysym::CTRL) {
                    s.send_human_key(true, keysym::CTRL);
                    self.held_modifier_syms.insert(keysym::CTRL);
                    self.prev_mods.control = true;
                }
                if required_mods.alt && !self.held_modifier_syms.contains(&keysym::ALT) {
                    s.send_human_key(true, keysym::ALT);
                    self.held_modifier_syms.insert(keysym::ALT);
                    self.prev_mods.alt = true;
                }
                if required_mods.shift && !self.held_modifier_syms.contains(&keysym::SHIFT) {
                    s.send_human_key(true, keysym::SHIFT);
                    self.held_modifier_syms.insert(keysym::SHIFT);
                    self.prev_mods.shift = true;
                }
                if required_mods.win
                    && !self.held_modifier_syms.contains(&keysym::WIN)
                    && !self.held_modifier_syms.contains(&keysym::SUPER_RIGHT)
                {
                    s.send_human_key(true, keysym::WIN);
                    self.held_modifier_syms.insert(keysym::WIN);
                    self.grabbed_win_combo_used = false;
                }

                s.send_human_key(true, ks);
                if is_win_ks {
                    if !self.held_modifier_syms.contains(&keysym::WIN)
                        && !self.held_modifier_syms.contains(&keysym::SUPER_RIGHT)
                    {
                        self.grabbed_win_combo_used = false;
                    }
                    self.held_modifier_syms.insert(ks);
                } else {
                    let win_held = required_mods.win
                        || self.held_modifier_syms.contains(&keysym::WIN)
                        || self.held_modifier_syms.contains(&keysym::SUPER_RIGHT);
                    if win_held {
                        self.grabbed_win_combo_used = true;
                    }
                    self.grabbed_pressed_keys.insert(ks);
                    self.record_human_grabbed_key(
                        ks,
                        required_mods.ctrl || self.held_modifier_syms.contains(&keysym::CTRL),
                        required_mods.alt || self.held_modifier_syms.contains(&keysym::ALT),
                        required_mods.shift || self.held_modifier_syms.contains(&keysym::SHIFT),
                        win_held,
                        cx,
                    );
                }
            }
        }
    }

    fn background_tick(&mut self, cx: &mut Context<Self>) -> u64 {
        let mut changed = false;
        self.tick_counter = self.tick_counter.wrapping_add(1);

        if self.relative_mouse.take_activity() || self.pen_input.take_activity() {
            self.note_user_activity();
        }
        let now_stylus = self.pen_input.stylus_detected();
        if now_stylus != self.last_stylus_detected {
            self.last_stylus_detected = now_stylus;
            changed = true;
        }

        // Enforce optional idle auto-lock timeout while unlocked
        if !self.vault_status.locked
            && self.vault_status.mode != VaultLockMode::DpapiOnly
            && let Some(mins) = self.vault_status.auto_lock_minutes
            && self.last_user_activity.elapsed() >= Duration::from_secs(u64::from(mins) * 60)
        {
            self.lock_vault_headless(cx);
            changed = true;
        }
        if self.vault_status.locked {
            if changed {
                cx.notify();
            }
            return 250;
        }

        let has_active_work = self.active_session.is_some()
            || !self.active_runs.is_empty()
            || !self.all_pending_approvals.is_empty()
            || self
                .fleet_runs
                .iter()
                .any(|f| f.status == FleetDispatchStatus::Running)
            || !self.agent_cursors.is_empty()
            || !self.local_annotation_scene.borrow().is_empty()
            || self.hud_toast.is_some()
            || self.copied_badge.is_some()
            || self.highlighted_message_id.is_some()
            || self.pending_delete_thread.is_some()
            || self.pending_delete_host.is_some()
            || self.pending_power_action.is_some()
            || self.pending_display_confirm.is_some()
            || self.pending_delete_playbook.is_some()
            || self.file_browser_pending_delete.is_some()
            || self.has_pending_shell_resize()
            || self.fullscreen_pill_hide_at.is_some()
            || self.dvr_playing
            || self.oauth_status.state == "pending";

        // Poll global session list: event-driven `SessionStreamEvent::SessionUpdate` keeps the
        // active session fresh at 20 Hz, so skip 4 Hz full `list_sessions()` cloning when only a
        // single active session exists and `sessions_revision` has not changed (falling back to
        // 1 Hz safety reconciliation).
        let mut sessions_polled_changed = false;
        let mut recording_stop_toasted_this_tick = false;
        let current_sessions_rev = SESSION_MANAGER.sessions_revision();
        let sessions_rev_changed = current_sessions_rev != self.last_seen_sessions_rev;
        let single_active_steady =
            self.active_session.is_some() && self.sessions.len() <= 1 && !sessions_rev_changed;
        let poll_sessions_every = if !has_active_work {
            1
        } else if single_active_steady {
            20
        } else {
            5
        };
        if sessions_rev_changed || self.tick_counter.is_multiple_of(poll_sessions_every) {
            self.last_seen_sessions_rev = current_sessions_rev;
            let next_sessions = SESSION_MANAGER.list_sessions();
            if next_sessions.len() != self.sessions.len()
                || next_sessions
                    .iter()
                    .zip(self.sessions.iter())
                    .any(|(a, b)| {
                        a.id != b.id
                            || a.control_mode != b.control_mode
                            || a.mcp_approval_mode != b.mcp_approval_mode
                            || a.width != b.width
                            || a.height != b.height
                            || a.connected != b.connected
                            || a.headless_ready != b.headless_ready
                            || a.timeline_count != b.timeline_count
                            || a.host_version != b.host_version
                            || a.audio_supported != b.audio_supported
                            || a.audio_allowed != b.audio_allowed
                            || a.audio_active != b.audio_active
                            || a.audio_streaming != b.audio_streaming
                            || a.audio_status_message != b.audio_status_message
                            || a.clipboard_image_supported != b.clipboard_image_supported
                            || a.clipboard_image != b.clipboard_image
                            || a.telemetry_supported != b.telemetry_supported
                            || a.ui_automation_supported != b.ui_automation_supported
                            || a.ui_automation_allowed != b.ui_automation_allowed
                            || a.window_control_supported != b.window_control_supported
                            || a.relative_mouse_supported != b.relative_mouse_supported
                            || a.pen_input_supported != b.pen_input_supported
                            || a.precision_gesture_supported != b.precision_gesture_supported
                            || a.remote_update_supported != b.remote_update_supported
                            || a.remote_update_allowed != b.remote_update_allowed
                            || a.host_install_mode != b.host_install_mode
                            || a.cursor_shape_supported != b.cursor_shape_supported
                            || a.multi_monitor_supported != b.multi_monitor_supported
                            || a.subscribed_monitors != b.subscribed_monitors
                            || a.remote_monitors != b.remote_monitors
                            || a.active_monitor_index != b.active_monitor_index
                            || a.file_transfer_v2_supported != b.file_transfer_v2_supported
                            || a.max_chunked_file_bytes != b.max_chunked_file_bytes
                            || a.power_actions_supported != b.power_actions_supported
                            || a.power_actions_allowed != b.power_actions_allowed
                            || a.host_mac_address != b.host_mac_address
                            || a.display_resize_supported != b.display_resize_supported
                            || a.display_resize_allowed != b.display_resize_allowed
                            || a.headless_display != b.headless_display
                            || a.display_mode_modified != b.display_mode_modified
                            || a.privacy_curtain_supported != b.privacy_curtain_supported
                            || a.privacy_curtain_allowed != b.privacy_curtain_allowed
                            || a.privacy_curtain_active != b.privacy_curtain_active
                            || a.privacy_curtain_local_input_locked
                                != b.privacy_curtain_local_input_locked
                            || a.approval_pending != b.approval_pending
                            || a.video_codec_supported != b.video_codec_supported
                            || a.video_codec != b.video_codec
                            || a.video_decoder_diag != b.video_decoder_diag
                            || a.token_label != b.token_label
                            || a.token_role != b.token_role
                            || a.token_expires_at != b.token_expires_at
                            || a.input_allowed != b.input_allowed
                            || a.clipboard_allowed != b.clipboard_allowed
                            || a.files_allowed != b.files_allowed
                            || a.remote_update != b.remote_update
                            || a.reconnect != b.reconnect
                            || a.video_recording != b.video_recording
                            || a.annotations_supported != b.annotations_supported
                            || a.annotations_allowed != b.annotations_allowed
                            || a.annotations_active != b.annotations_active
                            || a.annotations_captured_in_video != b.annotations_captured_in_video
                            || a.support_chat_supported != b.support_chat_supported
                            || a.support_chat_allowed != b.support_chat_allowed
                            || a.support_chat_count != b.support_chat_count
                            || a.support_chat_last_id != b.support_chat_last_id
                            || a.remote_shell_supported != b.remote_shell_supported
                            || a.remote_shell_allowed != b.remote_shell_allowed
                            || a.file_browser_supported != b.file_browser_supported
                            || a.file_browser_allowed != b.file_browser_allowed
                            || a.active_transport != b.active_transport
                            || a.rdp_drive_enabled != b.rdp_drive_enabled
                            || a.rdp_drive_read_only != b.rdp_drive_read_only
                            || a.rdp_shared_dir != b.rdp_shared_dir
                    })
            {
                let prev_active_rec = self.active_session_id.as_ref().is_some_and(|sid| {
                    self.sessions
                        .iter()
                        .find(|s| &s.id == sid)
                        .and_then(|s| s.video_recording.as_ref())
                        .is_some_and(|r| r.recording)
                });
                let prev_active_captured = self.active_session_id.as_ref().is_some_and(|sid| {
                    self.sessions
                        .iter()
                        .find(|s| &s.id == sid)
                        .is_some_and(|s| s.annotations_captured_in_video)
                });
                self.sessions = next_sessions;
                let next_active_captured = self.active_session_id.as_ref().is_some_and(|sid| {
                    self.sessions
                        .iter()
                        .find(|s| &s.id == sid)
                        .is_some_and(|s| s.annotations_captured_in_video)
                });
                if next_active_captured != prev_active_captured {
                    self.notify_local_annotation_views(cx);
                }
                if prev_active_rec
                    && let Some(ref sid) = self.active_session_id
                    && !self.recording_busy.contains(sid)
                    && let Some(rec) = self
                        .sessions
                        .iter()
                        .find(|s| &s.id == sid)
                        .and_then(|s| s.video_recording.as_ref())
                    && !rec.recording
                {
                    if let Some(ref err) = rec.last_error {
                        let host_n = self
                            .sessions
                            .iter()
                            .find(|s| &s.id == sid)
                            .map(|s| s.host_name.clone())
                            .unwrap_or_else(|| "host".into());
                        self.recording_ui_phase.insert(
                            sid.clone(),
                            RecordingUiPhase::Failed {
                                host_name: host_n,
                                reason: err.clone(),
                            },
                        );
                        self.hud_toast = Some(HudToast {
                            text: format!("Recording error: {err}"),
                            kind: "error".into(),
                            expires_at: Instant::now() + Duration::from_millis(4000),
                        });
                        recording_stop_toasted_this_tick = true;
                    } else if let Some(ref note) = rec.notice {
                        self.hud_toast = Some(HudToast {
                            text: note.clone(),
                            kind: "info".into(),
                            expires_at: Instant::now() + Duration::from_millis(4000),
                        });
                        recording_stop_toasted_this_tick = true;
                    }
                }
                // Close any pop-out windows & prune ephemeral chat/shell/file-browser/view state for sessions ended externally
                let live_sids: HashSet<&str> = self.sessions.iter().map(|s| s.id.as_str()).collect();
                self.session_view_states
                    .retain(|sid, _| live_sids.contains(sid.as_str()));
                self.taking_over_sessions
                    .retain(|sid, _| live_sids.contains(sid.as_str()));
                self.recording_ui_phase
                    .retain(|sid, _| live_sids.contains(sid.as_str()));
                self.quic_loss_trackers
                    .retain(|sid, _| live_sids.contains(sid.as_str()));
                let now_loss = Instant::now();
                for s_info in &self.sessions {
                    if let Some(lost) = s_info.telemetry.and_then(|t| t.quic_lost_packets) {
                        let entry = self
                            .quic_loss_trackers
                            .entry(s_info.id.clone())
                            .or_insert_with(|| QuicLossTracker {
                                window_started: now_loss,
                                baseline_lost: lost,
                                recent_delta: 0,
                            });
                        entry.update(lost, now_loss);
                    }
                }
                self.support_chat_messages
                    .retain(|sid, _| live_sids.contains(sid.as_str()));
                self.support_chat_unread
                    .retain(|sid, _| live_sids.contains(sid.as_str()));
                self.support_chat_seen_ids
                    .retain(|sid, _| live_sids.contains(sid.as_str()));
                self.remote_shells
                    .retain(|sid, _| live_sids.contains(sid.as_str()));
                self.shell_watcher_tasks
                    .retain(|sid, _| live_sids.contains(sid.as_str()));
                let connected_sids: HashSet<&str> = self
                    .sessions
                    .iter()
                    .filter(|s| s.connected)
                    .map(|s| s.id.as_str())
                    .collect();
                self.rdp_monitor_layout_by_session
                    .retain(|sid, _| connected_sids.contains(sid.as_str()));
                let fb_orphaned = self
                    .file_browser_session_id
                    .as_deref()
                    .is_some_and(|fb_sid| !live_sids.contains(fb_sid));
                // Track unread support chat counts on background (non-active) session tabs using
                // monotonic message IDs so unread tracking still advances past the 100-message cap.
                for sess_info in &self.sessions {
                    if self.active_session_id.as_deref() == Some(sess_info.id.as_str()) {
                        continue;
                    }
                    let last_id = sess_info.support_chat_last_id;
                    let prev_id = self
                        .support_chat_seen_ids
                        .insert(sess_info.id.clone(), last_id)
                        .unwrap_or(0);
                    if sess_info.support_chat_count == 0 || last_id == 0 {
                        self.support_chat_unread.remove(&sess_info.id);
                    } else if last_id > prev_id {
                        let delta = (last_id - prev_id)
                            .min(sess_info.support_chat_count as u64)
                            .min(MAX_SUPPORT_CHAT_HISTORY as u64) as usize;
                        *self
                            .support_chat_unread
                            .entry(sess_info.id.clone())
                            .or_insert(0) += delta;
                    }
                }
                let orphan_sids: Vec<String> = self
                    .open_monitor_windows
                    .keys()
                    .filter(|(sid, _)| !live_sids.contains(sid.as_str()))
                    .map(|(sid, _)| sid.clone())
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect();
                for orphan in orphan_sids {
                    self.close_popout_windows_for_session(&orphan, cx);
                }
                if fb_orphaned {
                    self.reset_file_browser_state();
                }
                if let Some(ref active) = self.active_session {
                    let active_info = active.get_info();
                    self.clipboard_watcher.set_connected(active_info.connected);
                    if !active_info.connected
                        || !Self::is_human_input_mode(active_info.control_mode)
                    {
                        self.disarm_keyboard_grab_and_release(cx);
                        if !active_info.connected {
                            let sid = active_info.id.clone();
                            self.clear_transient_session_ui_on_disconnect(&sid, cx);
                        }
                    } else if self.pending_fullscreen_auto_grab
                        && self.is_fullscreen
                        && self.auto_grab_in_fullscreen
                        && !self.keyboard_grab_enabled
                        && let Err(err) = self.set_keyboard_grab_inner(true, true, None, cx)
                    {
                        self.show_toast(err, "warning", cx);
                    }
                    if (!active_info.power_actions_supported || !active_info.power_actions_allowed)
                        && self.pending_power_action.is_some()
                    {
                        self.pending_power_action = None;
                    }
                }
                self.sync_audio_player_active();
                sessions_polled_changed = true;
                changed = true;
            }
            let current_cfg_rev = CONFIG_STORE.config_revision();
            let cfg_changed = current_cfg_rev != self.last_seen_config_rev;
            let active_host_id = self.active_session.as_ref().map(|s| s.host.id.as_str());
            let active_host_switched = self.active_host_cache_id.as_deref() != active_host_id;
            if cfg_changed || active_host_switched {
                let store_uia = CONFIG_STORE.ui_automation_for_agent();
                if store_uia != self.agent_ui_automation {
                    self.agent_ui_automation = store_uia;
                    self.sanitized_config.agent.ui_automation_for_agent = store_uia;
                    changed = true;
                }
                if cfg_changed {
                    let store_max_agents = CONFIG_STORE
                        .get_config()
                        .agent
                        .max_agents_per_session
                        .clamp(1, MAX_AGENTS_PER_SESSION_HARD_CAP);
                    self.sanitized_config.agent.max_agents_per_session = store_max_agents;
                    self.sanitized_config.key_deck = CONFIG_STORE.get_global_key_deck();
                    let store_ui = CONFIG_STORE.get_ui_preferences();
                    self.sanitized_config.ui = store_ui.clone();
                    let store_lang = store_ui
                        .language
                        .normalize_for_runtime(versyxdesk_core::i18n::is_pseudo_locale_allowed());
                    if store_lang != self.language_pref {
                        self.apply_language_state_inner(store_lang, cx);
                    }
                    self.hosts = CONFIG_STORE.list_public_hosts();
                    self.prune_mission_control_state();
                    if self.key_deck_scope == KeyDeckScope::ThisHost
                        && self.active_host().is_none()
                    {
                        self.key_deck_scope = KeyDeckScope::Global;
                        self.key_deck_editing_id = None;
                        self.key_deck_error = None;
                    }
                    changed = true;
                }
                if self.refresh_playbooks_cache() {
                    changed = true;
                }
                if self.refresh_active_host_cache() {
                    changed = true;
                }
                self.last_seen_config_rev = current_cfg_rev;
            }
        }

        // Properly drain broadcast channel even on Lagged(_) without aborting!
        let mut collected = Vec::new();
        let mut rx_closed = false;
        let mut rx_lagged = false;
        if let Some(ref mut rx) = self.event_rx {
            loop {
                match rx.try_recv() {
                    Ok(evt) => collected.push(evt),
                    Err(broadcast::error::TryRecvError::Lagged(_)) => {
                        rx_lagged = true;
                        changed = true;
                        continue;
                    }
                    Err(broadcast::error::TryRecvError::Empty) => break,
                    Err(broadcast::error::TryRecvError::Closed) => {
                        rx_closed = true;
                        break;
                    }
                }
            }
        }
        if rx_closed {
            self.event_rx = None;
        }

        // Coalesce bursty session events so large snapshots (e.g. 120 DVR frames) are cloned at most ONCE per tick
        let mut need_files_refresh = rx_lagged;
        let mut need_remote_files_refresh = rx_lagged;
        let mut need_mcp_refresh = rx_lagged;
        let mut need_timeline_refresh = rx_lagged;
        let mut need_recorded_refresh = rx_lagged;
        let mut need_run_refresh = rx_lagged;
        let mut need_history_refresh = rx_lagged;
        let mut need_coop_refresh = rx_lagged;
        let mut saw_session_update = rx_lagged;
        if rx_lagged
            && let Some(ref s) = self.active_session
        {
            self.active_transfers = s.list_transfers();
            let sid = s.id.clone();
            let msgs = s.support_chat_messages();
            let last_id = msgs
                .iter()
                .rev()
                .find(|m| m.id != 0)
                .map(|m| m.id)
                .unwrap_or(0);
            let prev_id = self
                .support_chat_seen_ids
                .insert(sid.clone(), last_id)
                .unwrap_or(0);
            if msgs.is_empty() {
                self.support_chat_messages.remove(&sid);
                self.support_chat_unread.remove(&sid);
            } else {
                let count = msgs.len();
                self.support_chat_messages.insert(sid.clone(), msgs);
                if last_id > prev_id {
                    self.support_chat_scroll
                        .set_offset(point(px(0.), px(-1_000_000.)));
                    if !self.support_chat_open {
                        let delta = (last_id - prev_id)
                            .min(count as u64)
                            .min(MAX_SUPPORT_CHAT_HISTORY as u64)
                            as usize;
                        *self.support_chat_unread.entry(sid).or_insert(0) += delta;
                    }
                }
            }
        }

        for evt in collected {
            changed = true;
            match evt {
                SessionStreamEvent::AgentCursor {
                    x,
                    y,
                    action,
                    label,
                    from_x,
                    from_y,
                    run_id,
                    agent_label,
                    agent_color,
                    ..
                } => {
                    // The native GPUI workbench renders `GhostActionPreview` directly from
                    // `AwaitingApproval` state; ignore transient `"preview"` cursors so Reject /
                    // Deny never flashes a stale green approval reticle.
                    if action != "preview" {
                        upsert_cursor_overlay(
                            &mut self.agent_cursors,
                            CursorOverlay {
                                x,
                                y,
                                action,
                                label: label.unwrap_or_default(),
                                from_x,
                                from_y,
                                run_id,
                                agent_label,
                                agent_color,
                                expires_at: Instant::now() + Duration::from_millis(3000),
                            },
                        );
                    }
                }
                SessionStreamEvent::AgentHud { text, kind, .. } => {
                    let duration_ms = if text.starts_with("Delivered to remote PC:") {
                        6500
                    } else {
                        3200
                    };
                    self.hud_toast = Some(HudToast {
                        text,
                        kind,
                        expires_at: Instant::now() + Duration::from_millis(duration_ms),
                    });
                }
                SessionStreamEvent::AgentRunUpdate { run } => {
                    let is_awaiting = run.status == AgentRunStatus::AwaitingApproval;
                    if self.active_session_id.as_deref() == Some(run.session_id.as_str())
                        && (self.selected_agent_run_id.is_none()
                            || self.selected_agent_run_id.as_deref() == Some(run.run_id.as_str()))
                    {
                        self.active_run = Some(run);
                    }
                    need_run_refresh = true;
                    need_history_refresh = true;
                    if is_awaiting && self.refresh_active_host_cache() {
                        changed = true;
                    }
                }
                SessionStreamEvent::AgentStepUpdate { .. } => {
                    need_run_refresh = true;
                }
                SessionStreamEvent::AgentLeaseUpdate { .. }
                | SessionStreamEvent::CoopBoardUpdate { .. } => {
                    need_coop_refresh = true;
                }
                SessionStreamEvent::McpActivity { .. } => {
                    need_mcp_refresh = true;
                }
                SessionStreamEvent::TimelineFrame { .. } => {
                    need_timeline_refresh = true;
                }
                SessionStreamEvent::RecordedAction { .. } => {
                    need_recorded_refresh = true;
                }
                SessionStreamEvent::FileTransferred { .. } => {
                    need_files_refresh = true;
                }
                SessionStreamEvent::FileTransferProgress { transfer } => {
                    let completed_upload = transfer.status == FileTransferState::Completed
                        && transfer.direction == FileTransferDirection::Upload;
                    if self.remote_transfers_dir.is_none()
                        && let Some(dir) = infer_default_remote_transfers_dir(&transfer)
                    {
                        self.remote_transfers_dir = Some(dir);
                    }
                    apply_transfer_progress_update(&mut self.active_transfers, *transfer);
                    if completed_upload {
                        need_remote_files_refresh = true;
                        if self.file_browser_open
                            && !self.file_browser_loading
                            && self.file_browser_busy_op.is_none()
                            && self.file_browser_current_path.is_some()
                            && self.file_browser_session_id.as_deref()
                                == self.active_session_id.as_deref()
                        {
                            self.refresh_remote_file_browser_headless(cx);
                        }
                    }
                }
                SessionStreamEvent::FileTransfersCleared { transfer_ids } => {
                    apply_transfers_cleared(&mut self.active_transfers, &transfer_ids);
                }
                SessionStreamEvent::SessionUpdate { session } => {
                    saw_session_update = true;
                    if session.timeline_count != self.timeline_frames.len() {
                        need_timeline_refresh = true;
                    }
                    let is_active = self.active_session_id.as_deref() == Some(session.id.as_str());
                    let is_connected = session.connected;
                    let file_transfer_v2_supported = session.file_transfer_v2_supported;
                    let file_browser_supported = session.file_browser_supported;
                    let file_browser_allowed = session.file_browser_allowed;
                    let is_owner_token =
                        !matches!(session.token_role, Some(r) if r != TokenRole::Owner);
                    let control_mode = session.control_mode;
                    let has_reconnect = session.reconnect.is_some();
                    let host_name = session.host_name.clone();
                    let session_id = session.id.clone();
                    let updated_to = if is_active {
                        self.reconcile_remote_update_completion(&session)
                    } else {
                        None
                    };
                    if let Some(existing) = self.sessions.iter_mut().find(|s| s.id == session.id) {
                        *existing = *session;
                    }
                    if !is_connected {
                        self.rdp_monitor_layout_by_session.remove(&session_id);
                    }
                    if is_active {
                        self.reconcile_file_browser_policy_change(
                            &session_id,
                            is_connected,
                            is_owner_token,
                            file_browser_supported,
                            file_browser_allowed,
                            cx,
                        );
                        self.clipboard_watcher.set_connected(is_connected);
                        if !is_connected || !Self::is_human_input_mode(control_mode) {
                            self.disarm_keyboard_grab_and_release(cx);
                        } else if self.pending_fullscreen_auto_grab
                            && self.is_fullscreen
                            && self.auto_grab_in_fullscreen
                            && !self.keyboard_grab_enabled
                            && let Err(err) = self.set_keyboard_grab_inner(true, true, None, cx)
                        {
                            self.show_toast(err, "warning", cx);
                        }
                        if !is_connected && self.viewport_draw.is_some() {
                            self.viewport_draw = None;
                        }
                        if !is_connected {
                            self.clear_transient_session_ui_on_disconnect(&session_id, cx);
                            self.remote_files_loaded = false;
                            self.remote_files_error = None;
                        } else if file_transfer_v2_supported
                            && !self.remote_files_loaded
                            && !self.remote_files_loading
                            && self.remote_files_error.is_none()
                        {
                            need_remote_files_refresh = true;
                        }
                        if has_reconnect {
                            self.was_reconnecting = true;
                        } else if is_connected {
                            if let Some(new_ver) = updated_to {
                                self.was_reconnecting = false;
                                self.hud_toast = Some(HudToast {
                                    text: format!("Remote host {host_name} updated to v{new_ver}"),
                                    kind: "info".into(),
                                    expires_at: Instant::now() + Duration::from_millis(4500),
                                });
                            } else if self.was_reconnecting {
                                self.was_reconnecting = false;
                                self.pending_remote_updates.remove(&session_id);
                                self.hud_toast = Some(HudToast {
                                    text: format!("Reconnected to {host_name}"),
                                    kind: "info".into(),
                                    expires_at: Instant::now() + Duration::from_millis(3200),
                                });
                            }
                        } else if !self.active_session.as_ref().is_some_and(|s| s.is_connecting()) {
                            self.was_reconnecting = false;
                            self.pending_remote_updates.remove(&session_id);
                        }
                    }
                    self.sync_audio_player_active();
                }
                SessionStreamEvent::ClipboardUpdate { text, from_remote } => {
                    if from_remote
                        && self.clipboard_auto_sync
                        && let Some(ref sid) = self.active_session_id
                    {
                        self.clipboard_watcher.write_remote_text(sid.clone(), text);
                    }
                }
                SessionStreamEvent::ClipboardImageUpdate { meta, from_remote } => {
                    if let Some(ref sid) = self.active_session_id
                        && let Some(existing) = self.sessions.iter_mut().find(|s| &s.id == sid)
                    {
                        existing.clipboard_image = Some(meta.clone());
                    }
                    if from_remote
                        && self.clipboard_auto_sync
                        && let Some(ref s) = self.active_session
                        && let Some((img, cur_meta)) = s.clipboard_image_with_meta()
                        && cur_meta.sha256_hex == meta.sha256_hex
                    {
                        self.clipboard_watcher
                            .write_remote_image(s.id.clone(), img, &meta.sha256_hex);
                    }
                }
                SessionStreamEvent::TelemetryUpdate { telemetry } => {
                    if let Some(ref sid) = self.active_session_id
                        && let Some(existing) = self.sessions.iter_mut().find(|s| &s.id == sid)
                    {
                        existing.telemetry = Some(telemetry);
                    }
                }
                SessionStreamEvent::HostUpdateStatus { status } => {
                    if let Some(ref sid) = self.active_session_id {
                        match status.phase {
                            HostUpdatePhase::Restarting | HostUpdatePhase::Installing => {
                                if !self.pending_remote_updates.contains_key(sid) {
                                    let prev = self
                                        .sessions
                                        .iter()
                                        .find(|s| &s.id == sid)
                                        .and_then(|s| s.host_version.clone());
                                    self.pending_remote_updates.insert(sid.clone(), prev);
                                }
                                self.dismissed_remote_update_status.remove(sid);
                            }
                            HostUpdatePhase::Failed | HostUpdatePhase::UpToDate => {
                                self.pending_remote_updates.remove(sid);
                                if self
                                    .dismissed_remote_update_status
                                    .get(sid)
                                    .is_some_and(|prev| prev != &status)
                                {
                                    self.dismissed_remote_update_status.remove(sid);
                                }
                            }
                            HostUpdatePhase::Idle
                            | HostUpdatePhase::Checking
                            | HostUpdatePhase::Downloading
                            | HostUpdatePhase::Verifying => {
                                self.dismissed_remote_update_status.remove(sid);
                            }
                        }
                        if let Some(existing) = self.sessions.iter_mut().find(|s| &s.id == sid) {
                            existing.remote_update = Some(Box::new(status));
                        }
                    }
                }
                SessionStreamEvent::DisplayModeUpdate { response } => {
                    if let Some(ref sid) = self.active_session_id {
                        let sid = sid.clone();
                        self.apply_display_mode_response_to_ui(&sid, &response);
                    }
                }
                SessionStreamEvent::PrivacyCurtainStatus { status } => {
                    if let Some(ref sid) = self.active_session_id {
                        if self
                            .privacy_curtain_in_flight
                            .as_ref()
                            .is_some_and(|(s, _)| s == sid)
                        {
                            self.privacy_curtain_in_flight = None;
                        }
                        if let Some(existing) = self.sessions.iter_mut().find(|s| &s.id == sid) {
                            existing.privacy_curtain_allowed = status.allowed;
                            existing.privacy_curtain_active = status.active;
                            existing.privacy_curtain_local_input_locked =
                                status.active && status.local_input_locked;
                        }
                        if status.active {
                            self.session_curtain_lock_prefs
                                .insert(sid.clone(), status.local_input_locked);
                        }
                    }
                    if let Some(err) = status.error {
                        self.hud_toast = Some(HudToast {
                            text: err,
                            kind: "warning".into(),
                            expires_at: Instant::now() + Duration::from_millis(4500),
                        });
                    } else if let Some(msg) = status.message {
                        self.hud_toast = Some(HudToast {
                            text: msg,
                            kind: "info".into(),
                            expires_at: Instant::now() + Duration::from_millis(3600),
                        });
                    }
                }
                SessionStreamEvent::VideoCodecStatus { status } => {
                    if let Some(ref sid) = self.active_session_id {
                        if let Some(existing) = self.sessions.iter_mut().find(|s| &s.id == sid) {
                            existing.video_codec = Some(status.clone());
                        }
                        let entry = self.session_video_configs.entry(sid.clone()).or_default();
                        entry.lossless_text_refinement = status.lossless_text_refinement;
                        entry.hdr_tone_map = status.hdr_tone_map;
                        // Keep `entry.mode` as the user's explicit preference (`Auto` stays `Auto`
                        // even when the host transiently pauses or falls back to Tiles).
                    }
                    if let Some(msg) = status.message {
                        self.hud_toast = Some(HudToast {
                            text: msg,
                            kind: "info".into(),
                            expires_at: Instant::now() + Duration::from_millis(3600),
                        });
                    }
                }
                SessionStreamEvent::RecordingStatus { status } => {
                    if let Some(ref sid) = self.active_session_id
                        && let Some(existing) = self.sessions.iter_mut().find(|s| &s.id == sid)
                    {
                        let was_recording = existing
                            .video_recording
                            .as_ref()
                            .is_some_and(|r| r.recording);
                        existing.video_recording = Some((*status).clone());
                        if was_recording
                            && !status.recording
                            && !recording_stop_toasted_this_tick
                            && !self.recording_busy.contains(sid)
                        {
                            if let Some(ref err) = status.last_error {
                                let host_n = existing.host_name.clone();
                                self.recording_ui_phase.insert(
                                    sid.clone(),
                                    RecordingUiPhase::Failed {
                                        host_name: host_n,
                                        reason: err.clone(),
                                    },
                                );
                                self.hud_toast = Some(HudToast {
                                    text: format!("Recording error: {err}"),
                                    kind: "error".into(),
                                    expires_at: Instant::now() + Duration::from_millis(4000),
                                });
                                recording_stop_toasted_this_tick = true;
                            } else if let Some(ref note) = status.notice {
                                self.hud_toast = Some(HudToast {
                                    text: note.clone(),
                                    kind: "info".into(),
                                    expires_at: Instant::now() + Duration::from_millis(4000),
                                });
                                recording_stop_toasted_this_tick = true;
                            }
                        }
                        changed = true;
                    }
                }
                SessionStreamEvent::AnnotationStatus { status } => {
                    let mut captured_changed = false;
                    if let Some(ref sid) = self.active_session_id
                        && let Some(existing) = self.sessions.iter_mut().find(|s| &s.id == sid)
                    {
                        captured_changed =
                            existing.annotations_captured_in_video != status.captured_in_video;
                        existing.annotations_allowed = status.allowed;
                        existing.annotations_active = status.active;
                        existing.annotations_captured_in_video = status.captured_in_video;
                        if existing.support_chat_supported {
                            existing.support_chat_allowed = status.allowed;
                        }
                    }
                    if !status.allowed {
                        self.annotation_mode = None;
                        self.active_annotation_stroke_id = None;
                        self.local_annotation_scene.borrow_mut().clear();
                        self.notify_local_annotation_views(cx);
                    } else if !status.active {
                        if status.message.is_some() || status.error.is_some() {
                            // Explicit host owner clear, Secure Desktop teardown, or policy error:
                            // immediately clear local vectors & cancel any live drag.
                            self.local_annotation_scene.borrow_mut().clear();
                            self.active_annotation_stroke_id = None;
                            self.notify_local_annotation_views(cx);
                        } else {
                            // Natural host idle fade-out: preserve an in-progress draw drag and
                            // any fresh strokes/laser updated within the last 600 ms so RTT lag
                            // never cancels a brand-new stroke mid-drag.
                            let now = Instant::now();
                            let recent_cutoff = Duration::from_millis(600);
                            let mut scene = self.local_annotation_scene.borrow_mut();
                            let mut cleared_any = false;
                            if let Some(ref l) = scene.laser
                                && now.saturating_duration_since(l.updated_at) >= recent_cutoff
                            {
                                scene.laser = None;
                                cleared_any = true;
                            }
                            let active_sid = self.active_annotation_stroke_id;
                            let before = scene.strokes.len();
                            scene.strokes.retain(|st| {
                                Some(st.stroke_id) == active_sid
                                    || now.saturating_duration_since(st.updated_at) < recent_cutoff
                            });
                            if scene.strokes.len() != before {
                                cleared_any = true;
                            }
                            drop(scene);
                            if cleared_any || captured_changed {
                                self.notify_local_annotation_views(cx);
                            }
                        }
                    } else if captured_changed {
                        self.notify_local_annotation_views(cx);
                    }
                    if let Some(ref err) = status.error {
                        self.hud_toast = Some(HudToast {
                            text: err.clone(),
                            kind: "warning".into(),
                            expires_at: Instant::now() + Duration::from_millis(3600),
                        });
                    } else if let Some(ref msg) = status.message {
                        self.hud_toast = Some(HudToast {
                            text: msg.clone(),
                            kind: "info".into(),
                            expires_at: Instant::now() + Duration::from_millis(3200),
                        });
                    }
                    changed = true;
                }
                SessionStreamEvent::SupportChatMessage { message } => {
                    if let Some(ref sid) = self.active_session_id {
                        let sid_owned = sid.clone();
                        let list = self
                            .support_chat_messages
                            .entry(sid_owned.clone())
                            .or_default();
                        if message.id == 0 || !list.iter().any(|m| m.id == message.id) {
                            while list.len() >= MAX_SUPPORT_CHAT_HISTORY {
                                list.remove(0);
                            }
                            list.push((*message).clone());
                            if message.id != 0 {
                                self.support_chat_seen_ids
                                    .insert(sid_owned.clone(), message.id);
                            }
                            self.support_chat_scroll
                                .set_offset(point(px(0.), px(-1_000_000.)));
                            if message.sender == SupportChatSender::System {
                                self.hud_toast = Some(HudToast {
                                    text: message.text.clone(),
                                    kind: "warning".into(),
                                    expires_at: Instant::now() + Duration::from_millis(4000),
                                });
                            } else if !self.support_chat_open {
                                *self.support_chat_unread.entry(sid_owned).or_insert(0) += 1;
                                if message.sender == SupportChatSender::Host {
                                    let preview: String = message.text.chars().take(60).collect();
                                    self.hud_toast = Some(HudToast {
                                        text: format!("{}: {preview}", message.sender_name),
                                        kind: "info".into(),
                                        expires_at: Instant::now() + Duration::from_millis(4200),
                                    });
                                }
                            }
                        }
                        changed = true;
                    }
                }
                SessionStreamEvent::SupportChatCleared => {
                    if let Some(ref sid) = self.active_session_id {
                        self.support_chat_messages.remove(sid);
                        self.support_chat_unread.remove(sid);
                        self.support_chat_seen_ids.remove(sid);
                        changed = true;
                    }
                }
                SessionStreamEvent::RegionWatcherUpdate { .. }
                | SessionStreamEvent::RegionWatcherTriggered { .. } => {
                    // Handled uniformly across ALL open sessions via `REGION_WATCHER_MANAGER.revision()` below
                }
            }
        }
        // Fallback reconciliation AFTER draining `collected` (handles broadcast `Lagged(_)` without
        // racing same-tick disconnect + upgraded reconnect events).
        if sessions_polled_changed
            && let Some(ref active) = self.active_session
        {
            let active_info = active.get_info();
            if let Some(new_ver) = self.reconcile_remote_update_completion(&active_info) {
                self.was_reconnecting = false;
                self.hud_toast = Some(HudToast {
                    text: format!(
                        "Remote host {} updated to v{new_ver}",
                        active_info.host_name
                    ),
                    kind: "info".into(),
                    expires_at: Instant::now() + Duration::from_millis(4500),
                });
                changed = true;
            }
        }
        // Reconcile open pop-out window subscriptions when session topology/state updates so
        // hot-unplugged displays drop cleanly and automatically resume streaming on hot-replug
        // (without per-render allocations in `sync_gpu_images`).
        if !self.open_monitor_windows.is_empty()
            && (sessions_polled_changed || saw_session_update)
        {
            let popout_sids: HashSet<String> = self
                .open_monitor_windows
                .keys()
                .map(|(sid, _)| sid.clone())
                .collect();
            for sid in popout_sids {
                if let Some(sess) = SESSION_MANAGER.get_session(&sid) {
                    let info = sess.get_info();
                    let transient_reconnect =
                        !info.connected && (info.reconnect.is_some() || sess.is_connecting());
                    if !transient_reconnect {
                        self.sync_multi_monitor_subscriptions_for_session(&sess);
                    }
                }
            }
        }
        // O(1) lock-free revision checks avoid cloning active runs (which include base64 step
        // screenshots) or fleet history on unchanged 20 Hz ticks.
        if let Some(ref s) = self.active_session {
            let cur_rdp_rev = s.rdp_drive_activity_revision();
            if self.rdp_drive_activity_sid.as_deref() != Some(s.id.as_str())
                || cur_rdp_rev != self.last_seen_rdp_drive_rev
            {
                self.rdp_drive_activity_sid = Some(s.id.clone());
                self.last_seen_rdp_drive_rev = cur_rdp_rev;
                self.rdp_drive_activity = s.rdp_drive_activity();
                changed = true;
            }
        } else if !self.rdp_drive_activity.is_empty() || self.rdp_drive_activity_sid.is_some() {
            self.rdp_drive_activity.clear();
            self.last_seen_rdp_drive_rev = 0;
            self.rdp_drive_activity_sid = None;
            changed = true;
        }
        let cur_agent_rev = AGENT_RUNNER.revision();
        let cur_approvals_rev = SESSION_MANAGER.approvals_revision();
        let cur_fleet_rev = FLEET_DISPATCHER.revision();
        let agent_rev_changed = cur_agent_rev != self.last_seen_agent_rev;
        let approvals_rev_changed = cur_approvals_rev != self.last_seen_approvals_rev;
        let fleet_rev_changed = cur_fleet_rev != self.last_seen_fleet_rev;

        if need_run_refresh || agent_rev_changed || sessions_polled_changed {
            self.last_seen_agent_rev = cur_agent_rev;
            let next_active_runs = AGENT_RUNNER.list_active_runs();
            if next_active_runs != self.active_runs {
                self.active_runs = next_active_runs;
                need_history_refresh = true;
                changed = true;
            }
            self.reconcile_selected_agent_run();
            let next_active_run = self.active_session_id.as_deref().and_then(|sid| {
                pick_active_run_for_session(
                    &self.active_runs,
                    sid,
                    self.selected_agent_run_id.as_deref(),
                )
                .cloned()
            });
            if next_active_run != self.active_run {
                self.active_run = next_active_run;
                changed = true;
            }
        }
        if agent_rev_changed || approvals_rev_changed || need_mcp_refresh || sessions_polled_changed {
            self.last_seen_approvals_rev = cur_approvals_rev;
            let next_approvals = list_all_pending_approvals();
            if next_approvals != self.all_pending_approvals {
                self.all_pending_approvals = next_approvals;
                changed = true;
            }
        }
        if fleet_rev_changed {
            self.last_seen_fleet_rev = cur_fleet_rev;
            let next_fleet = FLEET_DISPATCHER.list_dispatches();
            if next_fleet != self.fleet_runs {
                self.fleet_runs = next_fleet;
                changed = true;
            }
        }
        if self.threads_loaded {
            let cur_threads_rev = THREAD_STORE.revision();
            if cur_threads_rev != self.last_seen_threads_rev {
                let prev_active_sig = self.active_thread_message_signature();
                self.last_seen_threads_rev = cur_threads_rev;
                self.threads_cache = THREAD_STORE.list_all_threads();
                let next_active_sig = self.active_thread_message_signature();
                if next_active_sig != prev_active_sig {
                    if self.chat_pinned_to_bottom {
                        self.pending_chat_scroll_bottom = true;
                        self.chat_has_unread_below = false;
                    } else if self.agent_sub_view == AgentSubView::Chat {
                        self.chat_has_unread_below = true;
                    }
                }
                changed = true;
            }
        }
        if self.sync_watchers_and_dispatch_toasts() {
            changed = true;
        }
        if need_history_refresh {
            let next_history = AGENT_RUNNER.get_run_history();
            if next_history != self.run_history {
                self.run_history = next_history;
                changed = true;
            }
        }
        if let Some(ref s) = self.active_session {
            let cur_coop_rev = s.coop().revision();
            if need_coop_refresh
                || cur_coop_rev != self.last_seen_coop_rev
                || self.session_coop_snapshot.is_none()
            {
                self.last_seen_coop_rev = cur_coop_rev;
                self.session_coop_snapshot = Some(s.coop().full_snapshot());
                if self.show_sidebar
                    && self.sidebar_tab == SidebarTab::Agent
                    && self.agent_sub_view == AgentSubView::Board
                {
                    self.board_last_seen_rev.insert(s.id.clone(), cur_coop_rev);
                }
                changed = true;
            }
            if need_mcp_refresh {
                self.mcp_activities = s.mcp_activities();
            }
            if need_timeline_refresh {
                let prev_selected_id = self
                    .dvr_selected_index
                    .and_then(|ix| self.timeline_frames.get(ix))
                    .map(|f| f.id.clone());
                self.timeline_frames = s.timeline_frames();
                if let Some(sel_id) = prev_selected_id {
                    self.dvr_selected_index =
                        self.timeline_frames.iter().position(|f| f.id == sel_id);
                }
            }
            if need_recorded_refresh {
                self.recorded_actions = s.recorded_actions();
            }
            // Populate remote window bounds lazily when a window-scoped agent is running on
            // this session so viewport window workspace outlines render automatically.
            let has_window_scoped_live = self.active_runs.iter().any(|r| {
                r.session_id == s.id && r.status.is_live() && r.target_window.is_some()
            });
            if has_window_scoped_live
                && !self.session_windows_fetched
                && !self.session_windows_loading
                && self.session_windows_error.is_none()
                && s.get_info().window_control_supported
            {
                self.refresh_session_windows_async(cx);
            }
        }
        if !self.sessions.is_empty() {
            let next_leases = SESSION_MANAGER.list_coop_lease_holders();
            if next_leases != self.all_session_leases {
                self.all_session_leases = next_leases;
                changed = true;
            }
        } else if !self.all_session_leases.is_empty() {
            self.all_session_leases.clear();
            changed = true;
        }
        if self.reconcile_takeover_states() {
            changed = true;
        }
        if (need_mcp_refresh || need_run_refresh) && self.refresh_active_host_cache() {
            changed = true;
        }
        if need_files_refresh {
            self.refresh_transferred_files_async(cx);
        }
        if need_remote_files_refresh {
            self.refresh_remote_files_async(cx);
        }

        let now = Instant::now();
        if prune_expired_cursors(&mut self.agent_cursors, now) {
            changed = true;
        }
        if self.prune_and_animate_local_annotations(now) {
            self.notify_local_annotation_views(cx);
        }
        if let Some(ref h) = self.hud_toast
            && now >= h.expires_at
        {
            self.hud_toast = None;
            changed = true;
        }
        if let Some((_, exp)) = self.pending_delete_playbook
            && now >= exp
        {
            self.pending_delete_playbook = None;
            changed = true;
        }
        if let Some((_, exp)) = self.copied_badge
            && now >= exp
        {
            self.copied_badge = None;
            changed = true;
        }
        if let Some((_, exp)) = self.highlighted_message_id
            && now >= exp
        {
            self.highlighted_message_id = None;
            changed = true;
        }
        if let Some((_, exp)) = self.pending_delete_thread
            && now >= exp
        {
            self.pending_delete_thread = None;
            changed = true;
        }
        if let Some((_, exp)) = self.pending_delete_host
            && now >= exp
        {
            self.pending_delete_host = None;
            changed = true;
        }
        if let Some((_, exp)) = self.file_browser_pending_delete
            && now >= exp
        {
            self.file_browser_pending_delete = None;
            changed = true;
        }
        self.flush_pending_shell_resizes(now);
        if self.file_browser_open
            && let Some(active_sid) = self.active_session_id.clone()
            && self.file_browser_session_id.as_deref() == Some(active_sid.as_str())
            && let Some(info) = self.sessions.iter().find(|s| s.id == active_sid).cloned()
        {
            let is_owner_token = !matches!(info.token_role, Some(r) if r != TokenRole::Owner);
            self.reconcile_file_browser_policy_change(
                &active_sid,
                info.connected,
                is_owner_token,
                info.file_browser_supported,
                info.file_browser_allowed,
                cx,
            );
        }
        if let Some((_, _, exp)) = self.pending_power_action
            && now >= exp
        {
            self.pending_power_action = None;
            changed = true;
        }
        if let Some((_, exp)) = self.privacy_curtain_in_flight
            && now >= exp
        {
            self.privacy_curtain_in_flight = None;
        }
        if let Some(ref mut confirm) = self.pending_display_confirm {
            if now >= confirm.expires_at {
                self.pending_display_confirm = None;
                changed = true;
            } else {
                let rem = (confirm.expires_at.saturating_duration_since(now).as_millis() as u64)
                    .div_ceil(1000)
                    .clamp(1, 60);
                if rem != confirm.last_rendered_secs {
                    confirm.last_rendered_secs = rem;
                    changed = true;
                }
            }
        }
        // Auto-fetch display modes once for connected Native sessions supporting dynamic display resize
        // when the Controls sidebar is open and this monitor has not been queried yet (read cached
        // `self.sessions` instead of cloning `SessionInfo` at 20 Hz).
        if self.show_sidebar
            && self.sidebar_tab == SidebarTab::Controls
            && let Some(active_sid) = self.active_session_id.as_deref()
            && let Some(info) = self.sessions.iter().find(|s| s.id == active_sid)
        {
            let key = (info.id.clone(), info.active_monitor_index);
            if info.protocol == HostProtocol::Native
                && info.connected
                && info.display_resize_supported
                && !self.display_modes_cache.contains_key(&key)
                && !self.display_modes_loading.contains(&key)
                && !self.display_modes_attempted.contains(&key)
            {
                self.refresh_remote_display_modes(cx);
            }
        }
        if let Some(hide_at) = self.fullscreen_pill_hide_at
            && now >= hide_at
        {
            self.fullscreen_pill_hide_at = None;
            if !self.fullscreen_pill_pinned && !self.fullscreen_pill_hovered {
                self.fullscreen_pill_visible = false;
                changed = true;
            }
        }

        if self.dvr_playing && now.duration_since(self.dvr_last_tick) >= Duration::from_millis(850)
        {
            self.dvr_last_tick = now;
            if !self.timeline_frames.is_empty() {
                let next = match self.dvr_selected_index {
                    Some(i) if i + 1 < self.timeline_frames.len() => i + 1,
                    _ => {
                        self.dvr_playing = false;
                        self.timeline_frames.len() - 1
                    }
                };
                self.dvr_selected_index = Some(next);
                changed = true;
            } else {
                self.dvr_playing = false;
            }
        }

        if self.oauth_status.state == "pending" {
            let next_oauth = openai_sub::get_openai_oauth_flow_status();
            if next_oauth.state != self.oauth_status.state {
                let succeeded = next_oauth.state == "success";
                self.oauth_status = next_oauth;
                self.sanitized_config = CONFIG_STORE.get_sanitized_config();
                if succeeded {
                    self.provider_banner = Some((
                        BannerKind::Success,
                        "Signed in with ChatGPT Subscription.".into(),
                    ));
                    self.refresh_openai_models_for_mode(OpenAISubMode::Subscription, cx);
                }
                changed = true;
            }
        }

        // Tick live auto-reconnect or Knock-to-Connect approval countdown strictly at 1 Hz (only
        // when the displayed integer second changes), reading cached `self.sessions` instead of
        // calling `sess.get_info()`.
        let countdown_sec = self
            .active_session_id
            .as_deref()
            .and_then(|sid| self.sessions.iter().find(|s| s.id == sid))
            .and_then(|info| {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                if let Some(ref ap) = info.approval_pending {
                    Some(((ap.expires_at_ms - now_ms).max(0) as u64).div_ceil(1000))
                } else {
                    info.reconnect
                        .as_ref()
                        .map(|rec| ((rec.next_retry_at_ms - now_ms).max(0) as u64).div_ceil(1000))
                }
            });
        if countdown_sec != self.last_rendered_countdown_secs {
            self.last_rendered_countdown_secs = countdown_sec;
            if countdown_sec.is_some() {
                changed = true;
            }
        }

        // Refresh Mission Control live 320×180 session thumbnails every ~2s ONLY while Mission
        // Control is visible and at least 1 persistent session is running.
        if self.active_session.is_none()
            && !self.sessions.is_empty()
            && self
                .last_thumbnail_refresh
                .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(2))
            && !self.thumbnail_refresh_in_flight.swap(true, Ordering::AcqRel)
        {
            self.last_thumbnail_refresh = Some(now);
            let targets: Vec<(String, u64)> = self
                .sessions
                .iter()
                .take(16)
                .map(|s| {
                    let prev_seq = self
                        .session_thumbnails
                        .get(&s.id)
                        .map(|(seq, _)| *seq)
                        .unwrap_or(0);
                    (s.id.clone(), prev_seq)
                })
                .collect();
            let pending_q = self.pending_session_thumbnails.clone();
            let in_flight = self.thumbnail_refresh_in_flight.clone();
            let rt = self.tokio_rt.clone();
            let weak = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                let any_updated = rt
                    .spawn_blocking(move || {
                        let mut updates = Vec::new();
                        for (sid, prev_seq) in targets {
                            let Some(sess) = SESSION_MANAGER.get_session(&sid) else {
                                continue;
                            };
                            let frame = sess.latest_rgba_frame();
                            if frame.seq > 0
                                && frame.seq != prev_seq
                                && frame.width > 1
                                && frame.height > 1
                                && let Some(img) =
                                    rgba_frame_to_thumbnail_render_image(&frame, 320, 180)
                            {
                                updates.push((sid, frame.seq, img));
                            }
                        }
                        let updated = !updates.is_empty();
                        if updated
                            && let Ok(mut guard) = pending_q.lock()
                        {
                            guard.extend(updates);
                        }
                        in_flight.store(false, Ordering::Release);
                        updated
                    })
                    .await
                    .unwrap_or(false);
                if any_updated {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
            })
            .detach();
        }

        if changed {
            cx.notify();
        }

        if has_active_work { 50 } else { 250 }
    }

    /// Swaps finished off-thread DVR preview decodes and triggers lazy off-thread decoding
    /// when the DVR tab or zoom lightbox is open (live 60fps desktop frames are managed directly
    /// by `DesktopFrameView` so they don't re-render the Workbench).
    pub fn sync_gpu_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fv_has_img = {
            let fv = self.desktop_frame_view.read(cx);
            fv.current_render_image.is_some() || fv.pending_render_image.is_some()
        };
        if self.active_session.is_none() && fv_has_img {
            self.desktop_frame_view
                .update(cx, |fv, cx| fv.clear(window, cx));
        }
        let cv_has_img = {
            let cv = self.remote_cursor_view.read(cx);
            cv.current_image.is_some() || cv.pending_image.is_some()
        };
        if self.active_session.is_none() && cv_has_img {
            self.remote_cursor_view
                .update(cx, |cv, cx| cv.clear(window, cx));
        }

        // Mission Control live thumbnail GPU texture lifecycle:
        // - While viewing an active session, drop every Mission Control thumbnail immediately (0 VRAM).
        // - On Mission Control, swap newly decoded 320×180 textures & prune closed sessions.
        if self.active_session.is_some() {
            if let Ok(mut pending) = self.pending_session_thumbnails.lock() {
                pending.clear();
            }
            for (_, (_, img)) in self.session_thumbnails.drain() {
                let _ = window.drop_image(img);
            }
        } else {
            let live_sids: HashSet<&str> = self.sessions.iter().map(|s| s.id.as_str()).collect();
            let stale_sids: Vec<String> = self
                .session_thumbnails
                .keys()
                .filter(|sid| !live_sids.contains(sid.as_str()))
                .cloned()
                .collect();
            for sid in stale_sids {
                if let Some((_, prev)) = self.session_thumbnails.remove(&sid) {
                    let _ = window.drop_image(prev);
                }
            }
            let drained: Vec<(String, u64, Arc<RenderImage>)> = self
                .pending_session_thumbnails
                .lock()
                .map(|mut q| std::mem::take(&mut *q))
                .unwrap_or_default();
            for (sid, seq, img) in drained {
                if live_sids.contains(sid.as_str()) {
                    if let Some((_, prev)) = self.session_thumbnails.insert(sid, (seq, img)) {
                        let _ = window.drop_image(prev);
                    }
                } else {
                    let _ = window.drop_image(img);
                }
            }
        }

        // Reconcile Side-by-Side secondary monitor watchers if remote monitor topology or active
        // primary monitor changed underneath us (preserving Side-by-Side across transient
        // auto-reconnects so brief network blips don't unexpectedly collapse multi-monitor view!).
        if !self.side_by_side_monitors.is_empty() {
            if let Some(sess) = self.active_session.clone() {
                let info = sess.get_info();
                let transient_reconnect =
                    !info.connected && (info.reconnect.is_some() || sess.is_connecting());
                if !transient_reconnect {
                    let valid_set: HashSet<u32> =
                        info.remote_monitors.iter().map(|m| m.index).collect();
                    let before_len = self.side_by_side_monitors.len();
                    self.side_by_side_monitors
                        .retain(|idx| valid_set.contains(idx));
                    if !info.multi_monitor_supported || self.side_by_side_monitors.len() < 2 {
                        self.exit_side_by_side_monitors(window, cx);
                    } else {
                        self.sync_secondary_frame_watchers(sess.clone(), window, cx);
                        if self.side_by_side_monitors.len() != before_len {
                            self.sync_multi_monitor_subscriptions_for_session(&sess);
                        }
                    }
                }
            } else {
                self.exit_side_by_side_monitors(window, cx);
            }
        }

        // Apply any finished off-thread DVR preview decode
        if let Some((id, next_img)) = self.pending_dvr_preview.take() {
            if let Some(prev) = self.dvr_preview_image.replace(next_img) {
                let _ = window.drop_image(prev);
            }
            self.dvr_preview_id = Some(id);
            self.dvr_preview_loading_id = None;
        }

        // Always free stale DVR preview GPU texture when timeline is empty (even when off the DVR tab!)
        if self.timeline_frames.is_empty() {
            self.dvr_preview_id = None;
            self.dvr_preview_loading_id = None;
            if let Some(prev) = self.dvr_preview_image.take() {
                let _ = window.drop_image(prev);
            }
            return;
        }

        // Lazily decode DVR thumbnails off-thread ONLY when DVR tab or zoom lightbox is visible;
        // drop resident DVR preview GPU texture immediately when hidden so VRAM stays flat.
        let dvr_visible = (self.show_sidebar && self.sidebar_tab == SidebarTab::Dvr)
            || self.dvr_zoom_open;
        if !dvr_visible {
            if let Some(prev) = self.dvr_preview_image.take() {
                let _ = window.drop_image(prev);
            }
            self.dvr_preview_id = None;
            self.dvr_preview_loading_id = None;
            self.pending_dvr_preview = None;
            return;
        }
        if dvr_visible {
            let target_frame = self
                .dvr_selected_index
                .and_then(|ix| self.timeline_frames.get(ix))
                .or_else(|| self.timeline_frames.last());
            if let Some(tf) = target_frame {
                let desired_id = tf.id.clone();
                if self.dvr_preview_id.as_deref() != Some(desired_id.as_str())
                    && self.dvr_preview_loading_id.as_deref() != Some(desired_id.as_str())
                {
                    self.dvr_preview_loading_id = Some(desired_id.clone());
                    let url = tf.thumbnail_data_url.clone();
                    let sess_opt = self.active_session.clone();
                    let desired_id_bg = desired_id.clone();
                    let weak = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        let decoded = cx
                            .background_executor()
                            .spawn(async move {
                                sess_opt
                                    .and_then(|s| s.read_dvr_frame_jpeg(&desired_id_bg))
                                    .and_then(|bytes| image_bytes_to_render_image(&bytes))
                                    .or_else(|| data_url_to_render_image(&url))
                            })
                            .await;
                        let _ = weak.update(cx, |this, cx| {
                            if this.dvr_preview_loading_id.as_deref() == Some(desired_id.as_str()) {
                                if let Some(img) = decoded {
                                    this.pending_dvr_preview = Some((desired_id, img));
                                } else {
                                    // Mark this frame ID attempted so corrupt thumbnails never spin-loop!
                                    this.dvr_preview_id = Some(desired_id);
                                    this.dvr_preview_loading_id = None;
                                }
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
            }
        }
    }

    pub fn copy_to_local(&mut self, tag: &str, text: &str, cx: &mut Context<Self>) {
        // Write synchronously via GPUI's native Win32 clipboard so Ctrl+V works immediately
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
        self.copied_badge = Some((tag.to_string(), Instant::now() + Duration::from_millis(1800)));
        cx.notify();
    }

    /// Returns the ordered list of agent runs currently visible in the Agent tab feed
    /// (matching the active session scope and selected roster pill pinning).
    pub fn visible_agent_runs(&self) -> Vec<&AgentRunState> {
        let active_sid = self.active_session_id.as_deref();
        let mut all_runs: Vec<&AgentRunState> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        if active_sid.is_none() {
            for r in &self.active_runs {
                if seen.insert(r.run_id.as_str()) {
                    all_runs.push(r);
                }
            }
            for r in &self.run_history {
                if seen.insert(r.run_id.as_str()) {
                    all_runs.push(r);
                }
            }
        } else if let Some(sid) = active_sid {
            if let Some(sel_id) = self.selected_agent_run_id.as_deref()
                && let Some(sel_run) = self
                    .active_runs
                    .iter()
                    .find(|r| r.session_id == sid && r.run_id == sel_id)
                && seen.insert(sel_run.run_id.as_str())
            {
                all_runs.push(sel_run);
            }
            for r in &self.active_runs {
                if r.session_id == sid && seen.insert(r.run_id.as_str()) {
                    all_runs.push(r);
                }
            }
            for r in &self.run_history {
                if r.session_id == sid && seen.insert(r.run_id.as_str()) {
                    all_runs.push(r);
                }
            }
        }
        all_runs
    }

    pub fn copy_agent_run_by_id(&mut self, run_id: &str, cx: &mut Context<Self>) {
        let formatted = self
            .active_runs
            .iter()
            .chain(self.run_history.iter())
            .find(|r| r.run_id == run_id)
            .map(crate::sidebar::agent_tab::format_run_markdown);
        if let Some(text) = formatted
            && !text.trim().is_empty()
        {
            self.copy_to_local(&format!("run-turn:{run_id}"), &text, cx);
            self.show_toast("Copied agent turn to clipboard", "success", cx);
        }
    }

    pub fn copy_visible_agent_conversation(&mut self, cx: &mut Context<Self>) {
        if let Some(thread) = self.active_thread() {
            if thread.messages.is_empty() {
                self.show_toast("No messages in this thread to copy", "warning", cx);
                return;
            }
            let text = crate::sidebar::agent_tab::format_thread_markdown(thread);
            if text.trim().is_empty() {
                self.show_toast("No messages in this thread to copy", "warning", cx);
                return;
            }
            let count = thread.messages.len();
            self.copy_to_local("agent-conv", &text, cx);
            self.show_toast(
                if count == 1 {
                    "Copied 1 message to clipboard".to_string()
                } else {
                    format!("Copied {count} messages to clipboard")
                },
                "success",
                cx,
            );
            return;
        }
        let runs = self.visible_agent_runs();
        let text = crate::sidebar::agent_tab::format_conversation_markdown(&runs);
        if text.trim().is_empty() {
            self.show_toast("No agent conversation to copy", "warning", cx);
            return;
        }
        let count = runs.len();
        self.copy_to_local("agent-conv", &text, cx);
        self.show_toast(
            if count == 1 {
                "Copied 1 agent turn to clipboard".to_string()
            } else {
                format!("Copied {count} agent turns to clipboard")
            },
            "success",
            cx,
        );
    }

    pub fn is_copied(&self, tag: &str) -> bool {
        self.copied_badge
            .as_ref()
            .map(|(t, exp)| t == tag && Instant::now() < *exp)
            .unwrap_or(false)
    }

    pub fn md_scroll_handle(&self, key: usize) -> ScrollHandle {
        let mut map = self.md_scroll_handles.borrow_mut();
        if map.len() > 256 && !map.contains_key(&key) {
            map.clear();
        }
        map.entry(key).or_default().clone()
    }

    pub fn show_toast(&mut self, text: impl Into<String>, kind: &str, cx: &mut Context<Self>) {
        self.hud_toast = Some(HudToast {
            text: text.into(),
            kind: kind.to_string(),
            expires_at: Instant::now() + Duration::from_millis(3200),
        });
        cx.notify();
    }

    pub fn refresh_active_host_cache(&mut self) -> bool {
        self.active_host_cache_id = self.active_session.as_ref().map(|s| s.host.id.clone());
        let (next_regions, next_guardrails) = if let Some(ref s) = self.active_session
            && let Some(host) = CONFIG_STORE.get_host(&s.host.id)
        {
            (
                host.saved_regions.unwrap_or_default(),
                host.guardrails.unwrap_or_default(),
            )
        } else {
            (Vec::new(), HostGuardrails::default())
        };
        let changed = self.active_host_regions != next_regions
            || self.active_host_guardrails != next_guardrails;
        if changed {
            self.active_host_regions = next_regions;
            self.active_host_guardrails = next_guardrails;
            if let Some(ref sel) = self.dvr_export_region_name {
                let sel_lower = sel.to_lowercase();
                if !self
                    .active_host_regions
                    .iter()
                    .any(|r| r.name.to_lowercase() == sel_lower)
                {
                    self.dvr_export_region_name = None;
                }
            }
        }
        changed
    }

    pub fn refresh_transferred_files_async(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            self.transferred_files.clear();
            return;
        };
        let expected_sid = sess.id.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let files = cx
                .background_executor()
                .spawn(async move { sess.list_transferred_files() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.active_session_id.as_deref() == Some(expected_sid.as_str()) {
                    this.transferred_files = files;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn delete_transferred_file(&mut self, filename: String, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move {
                    if let Some(path) = sess.get_transferred_file_path(&filename) {
                        let _ = std::fs::remove_file(path);
                    }
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.refresh_transferred_files_async(cx);
            });
        })
        .detach();
    }

    fn prune_mission_control_state(&mut self) {
        self.host_reachability
            .retain(|hid, _| self.hosts.iter().any(|h| h.id == *hid));
        if let Some(ref sel_tag) = self.mc_selected_tag {
            let sel_lower = sel_tag.to_lowercase();
            let tag_still_exists = self.hosts.iter().any(|h| {
                h.protocol != HostProtocol::Sandbox
                    && h.tags
                        .as_deref()
                        .is_some_and(|tags| tags.iter().any(|t| t.to_lowercase() == sel_lower))
            });
            if !tag_still_exists {
                self.mc_selected_tag = None;
            }
        }
    }

    pub fn refresh_all_snapshots(&mut self, cx: &mut Context<Self>) {
        self.hosts = CONFIG_STORE.list_public_hosts();
        self.sessions = SESSION_MANAGER.list_sessions();
        self.all_session_leases = SESSION_MANAGER.list_coop_lease_holders();
        let _ = self.reconcile_takeover_states();
        self.sanitized_config = CONFIG_STORE.get_sanitized_config();
        self.prune_mission_control_state();
        self.agent_ui_automation = self.sanitized_config.agent.ui_automation_for_agent;
        self.last_seen_agent_rev = AGENT_RUNNER.revision();
        self.active_runs = AGENT_RUNNER.list_active_runs();
        self.run_history = AGENT_RUNNER.get_run_history();
        self.reconcile_selected_agent_run();
        self.active_run = self.active_session_id.as_deref().and_then(|sid| {
            pick_active_run_for_session(
                &self.active_runs,
                sid,
                self.selected_agent_run_id.as_deref(),
            )
            .cloned()
        });
        self.last_seen_approvals_rev = SESSION_MANAGER.approvals_revision();
        self.all_pending_approvals = list_all_pending_approvals();
        self.last_seen_fleet_rev = FLEET_DISPATCHER.revision();
        self.fleet_runs = FLEET_DISPATCHER.list_dispatches();
        if self.threads_loaded {
            self.last_seen_threads_rev = THREAD_STORE.revision();
            self.threads_cache = THREAD_STORE.list_all_threads();
        }
        self.sync_watchers_and_dispatch_toasts();
        self.refresh_active_host_cache();
        self.refresh_playbooks_cache();
        if let Some(ref s) = self.active_session {
            self.last_seen_coop_rev = s.coop().revision();
            self.session_coop_snapshot = Some(s.coop().full_snapshot());
            self.mcp_activities = s.mcp_activities();
            self.timeline_frames = s.timeline_frames();
            self.recorded_actions = s.recorded_actions();
            self.active_transfers = s.list_transfers();
            self.last_seen_rdp_drive_rev = s.rdp_drive_activity_revision();
            self.rdp_drive_activity = s.rdp_drive_activity();
            self.rdp_drive_activity_sid = Some(s.id.clone());
            self.refresh_transferred_files_async(cx);
        } else {
            self.last_seen_coop_rev = 0;
            self.session_coop_snapshot = None;
            self.rdp_drive_activity.clear();
            self.last_seen_rdp_drive_rev = 0;
            self.rdp_drive_activity_sid = None;
        }
        cx.notify();
    }

    pub fn launch_host(&mut self, host_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let latest_host = CONFIG_STORE.get_host(host_id);
        let matches_latest = |sess: &DesktopSession| -> bool {
            latest_host
                .as_ref()
                .map(|lh| {
                    sess.host.protocol == lh.protocol
                        && sess.host.hostname == lh.hostname
                        && sess.host.port == lh.port
                        && sess.host.pinned_cert_sha256 == lh.pinned_cert_sha256
                        && sess.host.ssh_tunnel == lh.ssh_tunnel
                })
                .unwrap_or(true)
        };

        // Avoid dropping GPU texture / reconnect flicker when clicking an already-active live host
        // ONLY if its saved config (including TLS certificate pin!) still matches the live session.
        if let Some(ref active) = self.active_session
            && active.host.id == host_id
            && matches_latest(active)
            && {
                let info = active.get_info();
                info.connected || info.reconnect.is_some() || active.is_connecting()
            }
        {
            self.close_topbar_popovers();
            self.restore_viewport_focus_if_unblocked(window, cx);
            cx.notify();
            return;
        }
        let _tokio_guard = self.tokio_rt.enter();
        let existing = SESSION_MANAGER
            .list_sessions()
            .into_iter()
            .find(|s| s.host_id == host_id);
        let reusable = existing.and_then(|ex| {
            let sess = SESSION_MANAGER.get_session(&ex.id)?;
            let config_matches = matches_latest(&sess);
            let alive = ex.connected || ex.reconnect.is_some() || sess.is_connecting();
            if config_matches && alive {
                Some(sess)
            } else {
                // Dispose stale/disconnected or protocol/TLS-pin-changed session so Connect uses fresh settings!
                if self.active_session_id.as_deref() == Some(ex.id.as_str()) {
                    self.end_session(&ex.id, window, cx);
                } else {
                    self.close_popout_windows_for_session(&ex.id, cx);
                    self.pending_remote_updates.remove(&ex.id);
                    self.dismissed_remote_update_status.remove(&ex.id);
                    SESSION_MANAGER.delete_session(&ex.id);
                }
                None
            }
        });
        let session_res = if let Some(sess) = reusable {
            Ok(sess)
        } else {
            SESSION_MANAGER.create_session(host_id, None, None)
        };

        match session_res {
            Ok(sess) => self.attach_session(sess, window, cx),
            Err(e) => self.show_toast(e, "warning", cx),
        }
    }

    pub fn attach_session(
        &mut self,
        sess: Arc<DesktopSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Save outgoing session's isolated view state (scale, grid, overlays, panels) before switching (Spec §10 & AC 05).
        let prev_session = self.active_session.clone();
        if let Some(prev) = prev_session.as_ref()
            && prev.id != sess.id
        {
            self.save_session_view_state(&prev.id);
            prev.detach_audio_sink();
        }
        let had_sbs = !self.side_by_side_monitors.is_empty();
        self.exit_side_by_side_monitors(window, cx);
        if !had_sbs
            && let Some(prev) = prev_session.as_ref()
            && prev.id != sess.id
        {
            self.sync_multi_monitor_subscriptions_for_session(prev);
        }
        // Release any held keys/mouse on previous session & flush stale GPU textures cleanly
        self.unlock_relative_mouse(true, cx);
        self.cancel_active_pinch();
        self.pen_input.clear_window(self.window_hwnd);
        self.release_held_modifiers(cx);
        self.frame_watcher_task = None;
        self.cursor_watcher_task = None;
        self.remote_cursor_style = CursorStyle::Arrow;
        self.remote_cursor_has_custom_image = false;
        self.remote_cursor_hide_os = false;
        self.viewport_canvas_hovered = false;
        crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
        self.desktop_frame_view
            .update(cx, |fv, cx| fv.clear(window, cx));
        self.remote_cursor_view
            .update(cx, |cv, cx| cv.clear(window, cx));
        self.pending_dvr_preview = None;
        self.dvr_preview_id = None;
        self.dvr_preview_loading_id = None;
        if let Some(prev) = self.dvr_preview_image.take() {
            let _ = window.drop_image(prev);
        }
        self.hover_coords = None;
        self.hover_coords_view
            .update(cx, |hv, cx| hv.set_coords(None, cx));
        self.clear_session_coop_ui_state();
        self.clear_session_coop_inputs(window, cx);
        self.viewport_draw = None;
        self.hovered_overlay = None;
        self.exit_annotation_mode_silent(cx);
        let restored_view = self.session_view_states.get(&sess.id).cloned();
        if let Some(ref rv) = restored_view {
            self.scale_mode = rv.scale_mode;
            self.show_grid = rv.show_grid;
            self.show_overlays = rv.show_overlays;
            self.support_chat_open = rv.support_chat_open;
            self.shell_drawer_open = rv.shell_drawer_open;
        } else {
            self.scale_mode = ScaleMode::Fit;
            self.show_grid = false;
            self.show_overlays = self.sanitized_config.ui.show_overlays;
            self.support_chat_open = false;
            self.shell_drawer_open = false;
        }
        self.touch_session_focus_seq(&sess.id);
        let initial_chat_supported = sess.get_info().support_chat_supported;
        if !initial_chat_supported {
            self.support_chat_open = false;
        }
        if self.file_browser_open
            && self.file_browser_session_id.as_deref() != Some(sess.id.as_str())
        {
            self.reset_file_browser_state();
        }
        let initial_shell_supported =
            sess.host.protocol == HostProtocol::Native && sess.get_info().remote_shell_supported;
        if !initial_shell_supported {
            self.shell_drawer_open = false;
            self.shell_surface_bounds.set(None);
        }
        let existing_chat = sess.support_chat_messages();
        let existing_last_id = existing_chat
            .iter()
            .rev()
            .find(|m| m.id != 0)
            .map(|m| m.id)
            .unwrap_or(0);
        self.support_chat_seen_ids
            .insert(sess.id.clone(), existing_last_id);
        if !existing_chat.is_empty() {
            self.support_chat_messages
                .insert(sess.id.clone(), existing_chat);
        } else {
            self.support_chat_messages.remove(&sess.id);
        }
        if self.support_chat_open {
            self.support_chat_unread.remove(&sess.id);
            self.support_chat_scroll
                .set_offset(point(px(0.), px(-1_000_000.)));
        }
        self.suppressed_keyups.clear();
        self.dvr_selected_index = None;
        self.dvr_playing = false;
        self.dvr_zoom_open = false;
        self.dvr_export_panel_open = false;
        self.dvr_export_region_name = None;
        self.playbook_runner = None;
        self.watcher_form_open = false;
        self.watcher_draft_region = None;
        self.watcher_draft_region_name = None;
        self.watcher_draft_playbook_id = None;
        self.watcher_form_error = None;
        if self.key_deck_scope == KeyDeckScope::ThisHost
            && self.active_host_cache_id.as_deref() != Some(sess.host.id.as_str())
        {
            self.cancel_edit_key_deck_entry(window, cx);
        }
        self.close_topbar_popovers();
        self.close_provider_dropdowns();
        self.on_session_host_switch(
            prev_session.as_ref().map(|s| s.host.id.as_str()),
            &sess.host.id,
            window,
            cx,
        );
        self.pending_delete_host = None;
        self.pending_power_action = None;
        self.privacy_curtain_in_flight = None;
        // Invalidate cached display modes on re-attach so external/host display changes refresh.
        self.display_modes_cache
            .retain(|(sid, _), _| sid != &sess.id);
        self.display_modes_attempted
            .retain(|(sid, _)| sid != &sess.id);

        self.active_session_id = Some(sess.id.clone());
        self.event_rx = Some(sess.subscribe_events());
        self.mcp_activities = sess.mcp_activities();
        self.timeline_frames = sess.timeline_frames();
        self.recorded_actions = sess.recorded_actions();
        self.active_transfers = sess.list_transfers();
        self.last_seen_rdp_drive_rev = sess.rdp_drive_activity_revision();
        self.rdp_drive_activity = sess.rdp_drive_activity();
        self.rdp_drive_activity_sid = Some(sess.id.clone());
        self.remote_files.clear();
        self.remote_transfers_dir = None;
        self.remote_files_loading = false;
        self.remote_files_loaded = false;
        self.remote_files_expanded = false;
        self.remote_files_error = None;
        let (w, h) = sess.dimensions();
        self.resize_w_input
            .update(cx, |s, cx| s.set_value(w.to_string(), window, cx));
        self.resize_h_input
            .update(cx, |s, cx| s.set_value(h.to_string(), window, cx));
        let clip = sess.clipboard_text();
        self.clipboard_input
            .update(cx, |s, cx| s.set_value(clip, window, cx));
        self.active_session = Some(sess.clone());
        let initial_info = sess.get_info();
        self.was_reconnecting = initial_info.reconnect.is_some();
        self.clipboard_watcher
            .set_active_session(Some(sess.clone()), initial_info.connected);
        self.attach_audio_for_session(&sess);
        self.start_frame_watcher(sess.clone(), cx);
        self.start_cursor_watcher(sess.clone(), cx);
        self.sync_multi_monitor_subscriptions_for_session(&sess);
        self.refresh_all_snapshots(cx);
        if initial_info.connected && initial_info.file_transfer_v2_supported {
            self.refresh_remote_files_async(cx);
        }
        window.focus(&self.viewport_focus, cx);
        self.pending_fullscreen_auto_grab = false;
        if self.is_fullscreen {
            self.reveal_fullscreen_pill(Duration::from_millis(2500), cx);
            if self.auto_grab_in_fullscreen
                && !self.keyboard_grab_enabled
                && Self::is_human_input_mode(initial_info.control_mode)
            {
                if initial_info.connected {
                    if let Err(err) = self.set_keyboard_grab_inner(true, true, Some(window), cx) {
                        self.show_toast(err, "warning", cx);
                    }
                } else {
                    self.pending_fullscreen_auto_grab = true;
                    self.sync_keyboard_grab_arming(window);
                }
            } else {
                self.sync_keyboard_grab_arming(window);
            }
        } else {
            self.sync_keyboard_grab_arming(window);
        }
    }

    fn clear_transient_session_ui_on_disconnect(&mut self, sid: &str, cx: &mut Context<Self>) {
        if self
            .pending_power_action
            .as_ref()
            .is_some_and(|(s, _, _)| s == sid)
        {
            self.pending_power_action = None;
        }
        self.display_modes_cache.retain(|(k, _), _| k != sid);
        self.display_modes_loading.retain(|(k, _)| k != sid);
        self.display_modes_attempted.retain(|(k, _)| k != sid);
        self.display_mode_in_flight.remove(sid);
        if self
            .pending_display_confirm
            .as_ref()
            .is_some_and(|p| p.session_id == sid)
        {
            self.pending_display_confirm = None;
        }
        self.session_video_configs.remove(sid);
        self.rdp_monitor_layout_by_session.remove(sid);
        if self
            .privacy_curtain_in_flight
            .as_ref()
            .is_some_and(|(s, _)| s == sid)
        {
            self.privacy_curtain_in_flight = None;
        }
        if self.active_session_id.as_deref() == Some(sid) {
            self.rdp_drive_activity.clear();
            self.last_seen_rdp_drive_rev = 0;
            self.rdp_drive_activity_sid = None;
            self.session_windows_req_gen = self.session_windows_req_gen.wrapping_add(1);
            self.session_windows_cache.clear();
            self.session_windows_loading = false;
            self.session_windows_fetched = false;
            self.session_windows_error = None;
            if matches!(self.co_agent_scope, CoAgentScopeDraft::Window { .. }) {
                self.co_agent_scope = CoAgentScopeDraft::FullDesktop;
            }
            self.exit_annotation_mode_silent(cx);
            self.support_chat_open = false;
            if self.file_browser_session_id.as_deref() == Some(sid) {
                self.reset_file_browser_state();
            }
        }
        if let Some(st) = self.remote_shells.get_mut(sid) {
            for tab in &mut st.tabs {
                if tab.status.is_live() {
                    tab.status = crate::shell_drawer::ShellTabStatus::Disconnected(
                        "Remote session disconnected.".into(),
                    );
                }
            }
        }
        self.support_chat_messages.remove(sid);
        self.support_chat_unread.remove(sid);
        self.support_chat_seen_ids.remove(sid);
    }

    pub fn reconnect_active_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _tokio_guard = self.tokio_rt.enter();
        if let Some(s) = self.active_session.clone() {
            self.unlock_relative_mouse(true, cx);
            self.cancel_active_pinch();
            self.pen_input.clear_window(self.window_hwnd);
            self.release_held_modifiers(cx);
            self.clear_transient_session_ui_on_disconnect(&s.id, cx);
            self.viewport_draw = None;
            self.hovered_overlay = None;
            self.suppressed_keyups.clear();
            self.was_reconnecting = false;
            if s.get_info()
                .remote_update
                .as_ref()
                .is_none_or(|u| !matches!(u.phase, HostUpdatePhase::Installing | HostUpdatePhase::Restarting))
            {
                self.pending_remote_updates.remove(&s.id);
            }
            self.clipboard_watcher.set_connected(false);
            self.frame_watcher_task = None;
            self.cursor_watcher_task = None;
            self.remote_cursor_style = CursorStyle::Arrow;
            self.remote_cursor_has_custom_image = false;
            self.remote_cursor_hide_os = false;
            crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
            self.desktop_frame_view
                .update(cx, |fv, cx| fv.clear(window, cx));
            self.remote_cursor_view
                .update(cx, |cv, cx| cv.clear(window, cx));
            // Reconnect first so stale `connected`/`audio_supported` flags (e.g. from a legacy
            // host before upgrade) are cleared, then attach the audio sink and desired stream flag
            // for the fresh connection (also resetting the local player without waking cpal early).
            s.reconnect();
            self.attach_audio_for_session(&s);
            self.sync_audio_player_active();
            self.event_rx = Some(s.subscribe_events());
            self.start_frame_watcher(s.clone(), cx);
            self.start_cursor_watcher(s, cx);
            self.refresh_all_snapshots(cx);
        }
    }

    pub fn cancel_active_auto_reconnect(&mut self, cx: &mut Context<Self>) {
        if let Some(ref s) = self.active_session {
            self.was_reconnecting = false;
            s.cancel_auto_reconnect();
            self.show_toast("Auto-reconnect cancelled", "info", cx);
            self.refresh_all_snapshots(cx);
        }
    }

    fn protocol_supports_audio(protocol: HostProtocol) -> bool {
        matches!(protocol, HostProtocol::Native | HostProtocol::Rdp)
    }

    fn host_default_audio_enabled(sess: &DesktopSession) -> bool {
        if !Self::protocol_supports_audio(sess.host.protocol) {
            return false;
        }
        CONFIG_STORE
            .get_host(&sess.host.id)
            .and_then(|h| h.enable_audio)
            .unwrap_or_else(|| sess.host.enable_audio.unwrap_or(true))
    }

    fn attach_audio_for_session(&self, sess: &DesktopSession) {
        if Self::protocol_supports_audio(sess.host.protocol) {
            let wants_audio = Self::host_default_audio_enabled(sess)
                && !self.audio_muted
                && self.audio_volume_percent > 0;
            let info = sess.get_info();
            let play_now = wants_audio
                && info.connected
                && info.audio_supported
                && info.audio_allowed
                && info.audio_active;
            // Queue the FlushBarrier BEFORE attaching the replacement session sink so any stale
            // packets still in `packet_rx` from the previous tab are discarded cleanly.
            self.audio_player.reset_for_session(play_now);
            sess.attach_audio_sink_with_depth(
                self.audio_player.sender(),
                Some(self.audio_player.queued_ms_handle()),
                wants_audio,
            );
        } else {
            self.audio_player.set_active(false);
            sess.detach_audio_sink();
        }
    }

    /// Reconciles the local `cpal` output stream with live session state so ZERO OS audio output
    /// handles are held while connecting, disconnected, muted, at steady-state 0%, legacy `< v0.1.7`,
    /// blocked/disabled on host, or while host/RDP audio capture is inactive.
    pub fn sync_audio_player_active(&self) {
        let should_play = self
            .active_session
            .as_ref()
            .filter(|s| {
                self.sessions
                    .iter()
                    .any(|listed| listed.id == s.id)
                    || s.get_info().connected
            })
            .map(|s| s.get_info())
            .is_some_and(|info| {
                Self::protocol_supports_audio(info.protocol)
                    && info.connected
                    && info.audio_supported
                    && info.audio_allowed
                    && info.audio_streaming
                    && info.audio_active
                    && !self.audio_muted
                    && (self.audio_volume_percent > 0 || self.audio_volume_dragging)
            });
        self.audio_player.set_active(should_play);
    }

    fn pause_audio_stream_if_zero_volume(&self) {
        if self.audio_volume_percent == 0 {
            if let Some(ref s) = self.active_session
                && Self::protocol_supports_audio(s.host.protocol)
                && s.is_audio_streaming()
            {
                s.set_audio_streaming(false);
            }
            self.sync_audio_player_active();
        }
    }

    /// True when audio for the active session is effectively silenced (either globally muted OR
    /// paused on this audio-capable host because `enable_audio` was disabled or volume is `0%`).
    pub fn is_active_audio_effectively_muted(&self) -> bool {
        self.audio_muted
            || self.audio_volume_percent == 0
            || self
                .active_session
                .as_ref()
                .is_some_and(|s| Self::protocol_supports_audio(s.host.protocol) && !s.is_audio_streaming())
    }

    pub fn toggle_audio_mute(&mut self, cx: &mut Context<Self>) {
        let next_muted = !self.is_active_audio_effectively_muted();
        self.set_audio_muted_state(next_muted, cx);
    }

    pub fn set_audio_muted_state(&mut self, muted: bool, cx: &mut Context<Self>) {
        if !muted && self.audio_volume_percent == 0 {
            let restored = self.last_nonzero_audio_volume.clamp(10, 100);
            self.audio_volume_percent = restored;
            self.audio_player.set_volume_percent(restored);
            if self.sanitized_config.ui.audio_volume_percent != restored {
                self.sanitized_config.ui = CONFIG_STORE.set_audio_volume_percent(restored);
            }
        }
        self.audio_muted = muted;
        if self.sanitized_config.ui.audio_muted != muted {
            self.sanitized_config.ui = CONFIG_STORE.set_audio_muted(muted);
        }
        self.audio_player.set_muted(muted);

        if let Some(ref s) = self.active_session
            && Self::protocol_supports_audio(s.host.protocol)
        {
            if !muted {
                s.attach_audio_sink_with_depth(
                    self.audio_player.sender(),
                    Some(self.audio_player.queued_ms_handle()),
                    true,
                );
            } else {
                s.set_audio_streaming(false);
            }
        }
        self.sync_audio_player_active();
        cx.notify();
    }

    pub fn set_audio_volume_live(&mut self, percent: u8, persist: bool, cx: &mut Context<Self>) {
        let clamped = percent.min(100);
        self.audio_volume_percent = clamped;
        if clamped > 0 {
            self.last_nonzero_audio_volume = clamped;
        }
        self.audio_player.set_volume_percent(clamped);

        // Dragging or selecting volume above 0% naturally unmutes AND enables streaming even on
        // hosts whose saved default had `enable_audio == false`.
        if clamped > 0 {
            if self.audio_muted {
                self.audio_muted = false;
                if self.sanitized_config.ui.audio_muted {
                    self.sanitized_config.ui = CONFIG_STORE.set_audio_muted(false);
                }
                self.audio_player.set_muted(false);
            }
            if let Some(ref s) = self.active_session
                && Self::protocol_supports_audio(s.host.protocol)
                && !s.is_audio_streaming()
            {
                s.attach_audio_sink_with_depth(
                    self.audio_player.sender(),
                    Some(self.audio_player.queued_ms_handle()),
                    true,
                );
            }
            self.sync_audio_player_active();
        }
        if persist {
            if self.sanitized_config.ui.audio_volume_percent != clamped {
                self.sanitized_config.ui = CONFIG_STORE.set_audio_volume_percent(clamped);
            }
            if clamped == 0 {
                self.pause_audio_stream_if_zero_volume();
            }
        }
        cx.notify();
    }

    pub fn update_audio_volume_from_point(
        &mut self,
        pos: gpui::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = self.audio_slider_bounds.get() else {
            return;
        };
        let (nx, _) = normalized_point_in_bounds(pos, bounds);
        let pct = (nx * 100.0).round().clamp(0.0, 100.0) as u8;
        self.set_audio_volume_live(pct, false, cx);
    }

    pub fn commit_audio_volume_drag(&mut self, cx: &mut Context<Self>) {
        if self.audio_volume_dragging {
            self.audio_volume_dragging = false;
            if self.sanitized_config.ui.audio_volume_percent != self.audio_volume_percent {
                self.sanitized_config.ui =
                    CONFIG_STORE.set_audio_volume_percent(self.audio_volume_percent);
            }
            self.pause_audio_stream_if_zero_volume();
            cx.notify();
        }
    }

    pub fn request_active_session_resize(
        &mut self,
        width: u32,
        height: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(u32, u32)> {
        let s = self.active_session.clone()?;
        if s.host.protocol != HostProtocol::Sandbox && !s.get_info().connected {
            self.show_toast(
                "Display resize requires a connected session",
                "warning",
                cx,
            );
            return None;
        }
        let (nw, nh) = s.request_resize(width, height);
        if s.host.protocol == HostProtocol::Rdp {
            self.rdp_monitor_layout_by_session
                .insert(s.id.clone(), RdpMonitorLayoutPreset::Single);
        }
        self.resize_w_input
            .update(cx, |st, cx| st.set_value(nw.to_string(), window, cx));
        self.resize_h_input
            .update(cx, |st, cx| st.set_value(nh.to_string(), window, cx));
        Some((nw, nh))
    }

    pub fn match_viewport_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = self.viewport_bounds.get() {
            let vw: f32 = b.size.width.into();
            let vh: f32 = b.size.height.into();
            let target_w = ((vw.round() as u32).saturating_sub(20)).clamp(800, 2560);
            let target_h = ((vh.round() as u32).saturating_sub(20)).clamp(600, 1600);
            if self
                .request_active_session_resize(target_w, target_h, window, cx)
                .is_some()
            {
                self.refresh_all_snapshots(cx);
            }
        }
    }

    pub fn detach_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prev_session = self.active_session.clone();
        if let Some(prev) = prev_session.as_ref() {
            self.save_session_view_state(&prev.id);
            prev.detach_audio_sink();
        }
        let had_sbs = !self.side_by_side_monitors.is_empty();
        self.exit_side_by_side_monitors(window, cx);
        self.audio_player.set_active(false);
        self.clipboard_watcher.set_active_session(None, false);
        self.was_reconnecting = false;
        self.fullscreen_pill_visible = false;
        self.fullscreen_pill_hovered = false;
        self.fullscreen_pill_hide_at = None;
        self.disable_keyboard_grab(cx);
        self.cancel_active_pinch();
        self.pen_input.clear_window(self.window_hwnd);
        self.frame_watcher_task = None;
        self.cursor_watcher_task = None;
        self.remote_cursor_style = CursorStyle::Arrow;
        self.remote_cursor_has_custom_image = false;
        self.remote_cursor_hide_os = false;
        self.viewport_canvas_hovered = false;
        crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
        self.exit_annotation_mode_silent(cx);
        // Save outgoing host's active thread draft & scroll offset BEFORE detaching active_session.
        self.save_current_thread_draft(cx);
        self.save_current_thread_scroll_offset();
        self.mission_control_thread_host_id = prev_session.as_ref().map(|s| s.host.id.clone());
        self.viewing_other_host_thread_id = None;
        self.set_agent_composer_value_programmatic(String::new(), window, cx);
        self.active_session_id = None;
        self.active_session = None;
        if !had_sbs && let Some(prev) = prev_session.as_ref() {
            self.sync_multi_monitor_subscriptions_for_session(prev);
        }
        self.last_thumbnail_refresh = None;
        if self.probe_host_reachability
            && !self.vault_status.locked
            && self
                .last_reachability_probe_at
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
        {
            self.refresh_host_reachability_async(false, cx);
        }
        self.active_host_regions.clear();
        self.active_host_guardrails = HostGuardrails::default();
        self.event_rx = None;
        self.hover_coords = None;
        self.hover_coords_view
            .update(cx, |hv, cx| hv.set_coords(None, cx));
        self.clear_session_coop_ui_state();
        self.clear_session_coop_inputs(window, cx);
        self.viewport_draw = None;
        self.hovered_overlay = None;
        self.support_chat_open = false;
        self.shell_drawer_open = false;
        self.shell_surface_bounds.set(None);
        self.reset_file_browser_state();
        self.suppressed_keyups.clear();
        self.viewport_canvas_bounds.set(None);
        self.timeline_frames.clear();
        self.mcp_activities.clear();
        self.transferred_files.clear();
        self.active_transfers.clear();
        self.rdp_drive_activity.clear();
        self.last_seen_rdp_drive_rev = 0;
        self.rdp_drive_activity_sid = None;
        self.remote_files.clear();
        self.remote_transfers_dir = None;
        self.remote_files_loading = false;
        self.remote_files_loaded = false;
        self.remote_files_expanded = false;
        self.remote_files_error = None;
        self.recorded_actions.clear();
        self.dvr_selected_index = None;
        self.dvr_playing = false;
        self.dvr_zoom_open = false;
        self.dvr_export_panel_open = false;
        self.dvr_export_region_name = None;
        self.playbook_runner = None;
        self.watcher_form_open = false;
        self.watcher_draft_region = None;
        self.watcher_draft_region_name = None;
        self.watcher_draft_playbook_id = None;
        self.watcher_form_error = None;
        if self.key_deck_scope == KeyDeckScope::ThisHost {
            self.key_deck_scope = KeyDeckScope::Global;
            self.cancel_edit_key_deck_entry(window, cx);
        }
        if let Some(ref mut rec) = self.playbook_recording {
            rec.recorder.cancel_pending_mouse_press();
        }
        self.desktop_frame_view
            .update(cx, |fv, cx| fv.clear(window, cx));
        self.remote_cursor_view
            .update(cx, |cv, cx| cv.clear(window, cx));
        self.pending_dvr_preview = None;
        self.dvr_preview_loading_id = None;
        if let Some(prev) = self.dvr_preview_image.take() {
            let _ = window.drop_image(prev);
        }
        self.dvr_preview_id = None;
        self.close_topbar_popovers();
        self.close_provider_dropdowns();
        self.close_agent_popovers();
        self.reply_target = None;
        self.composer_target_agent = None;
        self.activity_filter_run_id = None;
        self.pending_delete_host = None;
        self.pending_power_action = None;
        self.privacy_curtain_in_flight = None;
        self.refresh_all_snapshots(cx);
    }

    pub fn end_session(&mut self, session_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Stop ONLY the active agent run targeting this session before disposing it
        AGENT_RUNNER.stop_run_for_session(session_id);
        let is_active = self.active_session_id.as_deref() == Some(session_id);
        self.close_popout_windows_for_session(session_id, cx);
        self.pending_remote_updates.remove(session_id);
        self.dismissed_remote_update_status.remove(session_id);
        self.recording_busy.remove(session_id);
        self.recording_ui_phase.remove(session_id);
        self.taking_over_sessions.remove(session_id);
        self.session_view_states.remove(session_id);
        self.quic_loss_trackers.remove(session_id);
        self.power_actions_in_flight.remove(session_id);
        self.display_mode_in_flight.remove(session_id);
        self.session_curtain_lock_prefs.remove(session_id);
        self.session_video_configs.remove(session_id);
        self.rdp_monitor_layout_by_session.remove(session_id);
        self.support_chat_messages.remove(session_id);
        self.support_chat_unread.remove(session_id);
        self.support_chat_seen_ids.remove(session_id);
        self.board_last_seen_rev.remove(session_id);
        self.remote_shells.remove(session_id);
        self.shell_watcher_tasks.remove(session_id);
        if self.file_browser_session_id.as_deref() == Some(session_id) {
            self.reset_file_browser_state();
        }
        if is_active {
            self.support_chat_open = false;
            self.shell_drawer_open = false;
        }
        self.display_modes_cache
            .retain(|(sid, _), _| sid != session_id);
        self.display_modes_loading
            .retain(|(sid, _)| sid != session_id);
        self.display_modes_attempted
            .retain(|(sid, _)| sid != session_id);
        if self
            .pending_display_confirm
            .as_ref()
            .is_some_and(|p| p.session_id == session_id)
        {
            self.pending_display_confirm = None;
        }
        if self
            .pending_power_action
            .as_ref()
            .is_some_and(|(sid, _, _)| sid == session_id)
        {
            self.pending_power_action = None;
        }
        if self
            .privacy_curtain_in_flight
            .as_ref()
            .is_some_and(|(sid, _)| sid == session_id)
        {
            self.privacy_curtain_in_flight = None;
        }
        if self
            .playbook_recording
            .as_ref()
            .is_some_and(|rec| rec.session_id == session_id && rec.mode == RecorderUiMode::Recording)
        {
            self.stop_playbook_recording_for_review(window, cx);
        }
        if matches!(
            self.active_chrome_popover,
            Some(
                ActiveChromePopover::TabContextMenu {
                    session_id: ref sid
                } | ActiveChromePopover::TabCloseConfirm {
                    session_id: ref sid
                }
            ) if sid == session_id
        ) {
            self.close_topbar_popovers();
        }
        SESSION_MANAGER.delete_session(session_id);
        if is_active {
            self.detach_session(window, cx);
        } else {
            self.refresh_all_snapshots(cx);
        }
    }

    /// Coalesced mouse move handler: sends pure hover at <=60 Hz (button drags immediately)
    /// and updates the isolated `HoverCoordsView` entity at <=15 Hz (ZERO Workbench re-renders!).
    pub fn handle_viewport_mouse_move(&mut self, rx: i32, ry: i32, cx: &mut Context<Self>) {
        let now = Instant::now();
        let coords_changed = self.hover_coords != Some((rx, ry));
        if coords_changed {
            self.hover_coords = Some((rx, ry));
            if now.duration_since(self.last_hover_notify) >= Duration::from_millis(66) {
                self.last_hover_notify = now;
                self.hover_coords_view
                    .update(cx, |hv, cx| hv.set_coords(Some((rx, ry)), cx));
            }
        }
        if let Some(ref s) = self.active_session
            && (self.pressed_mouse_mask != 0
                || now.duration_since(self.last_hover_send) >= Duration::from_millis(16))
        {
            self.last_hover_send = now;
            s.send_human_mouse(rx, ry, i32::from(self.pressed_mouse_mask));
        }
    }

    pub fn update_hover_coords_now(&mut self, rx: i32, ry: i32, cx: &mut Context<Self>) {
        self.hover_coords = Some((rx, ry));
        self.last_hover_notify = Instant::now();
        self.hover_coords_view
            .update(cx, |hv, cx| hv.set_coords(Some((rx, ry)), cx));
    }

    pub fn update_hover_coords_throttled(&mut self, rx: i32, ry: i32, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self.hover_coords != Some((rx, ry)) {
            self.hover_coords = Some((rx, ry));
            if now.duration_since(self.last_hover_notify) >= Duration::from_millis(66) {
                self.last_hover_notify = now;
                self.hover_coords_view
                    .update(cx, |hv, cx| hv.set_coords(Some((rx, ry)), cx));
            }
        }
    }

    pub fn focus_viewport(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette_open
            || self.file_browser_open
            || self.update_modal_open
            || self.help_drawer_open
            || self.vault_modal_open
            || self.vault_status.locked
            || self.host_modal_open
            || self.dvr_zoom_open
        {
            return;
        }
        let was_focused = self.viewport_focus.is_focused(window);
        let had_popover = self.active_chrome_popover.is_some();
        if !was_focused {
            window.focus(&self.viewport_focus, cx);
        }
        if had_popover {
            self.close_topbar_popovers();
        }
        if !was_focused || had_popover {
            cx.notify();
        }
    }

    pub fn send_human_hotkey(&mut self, keys: &[&str], cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let info = s.get_info();
        if !info.connected {
            self.show_toast("Session is not connected", "warning", cx);
            return;
        }
        if !info.input_allowed {
            self.show_toast(
                "View-only access token: remote keyboard & mouse input is disabled",
                "warning",
                cx,
            );
            return;
        }
        if matches!(info.control_mode, ControlMode::Watch | ControlMode::Autonomous) {
            self.show_toast(
                "Switch to Human or Co-Pilot mode to send shortcuts",
                "warning",
                cx,
            );
            return;
        }
        let is_cad = keys.len() == 3
            && keys.iter().any(|k| {
                matches!(
                    k.trim().to_ascii_lowercase().as_str(),
                    "ctrl" | "control" | "ctrlr" | "rctrl"
                )
            })
            && keys.iter().any(|k| {
                matches!(
                    k.trim().to_ascii_lowercase().as_str(),
                    "alt" | "altr" | "ralt"
                )
            })
            && keys.iter().any(|k| {
                matches!(k.trim().to_ascii_lowercase().as_str(), "delete" | "del")
            });
        if is_cad && info.protocol == HostProtocol::Native {
            self.show_toast(
                "Ctrl+Alt+Del requires Direct RDP (Versyx Native runs in user mode)",
                "warning",
                cx,
            );
            return;
        }
        for step in hotkey_to_key_events(keys) {
            s.send_human_key(step.pressed == 1, step.keysym);
        }
        self.record_human_hotkey(keys, cx);
        self.show_toast(format!("Sent {}", format_key_deck_combo(keys)), "key", cx);
    }

    pub fn send_human_hotkey_strings(&mut self, keys: &[String], cx: &mut Context<Self>) {
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        self.send_human_hotkey(&refs, cx);
    }

    pub fn active_host(&self) -> Option<&HostPublicConfig> {
        let host_id = self.active_session.as_ref()?.host.id.as_str();
        self.hosts.iter().find(|h| h.id == host_id)
    }

    pub fn active_host_key_deck(&self) -> Vec<KeyDeckEntry> {
        self.active_host()
            .map(|h| h.key_deck.clone())
            .unwrap_or_default()
    }

    /// Returns the active Key Deck entries in display order: host-specific shortcuts pinned first
    /// (`is_host = true`), followed by global shortcuts (`is_host = false`).
    pub fn effective_key_deck_entries(&self) -> Vec<(KeyDeckEntry, bool)> {
        let mut out = Vec::new();
        for entry in self.active_host_key_deck() {
            out.push((entry, true));
        }
        for entry in &self.sanitized_config.key_deck {
            out.push((entry.clone(), false));
        }
        out
    }

    fn sync_key_deck_caches(&mut self) {
        self.hosts = CONFIG_STORE.list_public_hosts();
        self.sanitized_config.key_deck = CONFIG_STORE.get_global_key_deck();
    }

    pub fn set_key_deck_scope(
        &mut self,
        scope: KeyDeckScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = if scope == KeyDeckScope::ThisHost && self.active_host().is_none() {
            KeyDeckScope::Global
        } else {
            scope
        };
        if self.key_deck_scope != next {
            self.key_deck_scope = next;
            self.cancel_edit_key_deck_entry(window, cx);
        }
    }

    pub fn start_edit_key_deck_entry(
        &mut self,
        scope: KeyDeckScope,
        entry: &KeyDeckEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.key_deck_scope = scope;
        self.key_deck_edit_open = true;
        self.key_deck_editing_id = Some(entry.id.clone());
        self.key_deck_error = None;
        let label = entry.label.clone();
        let chord = format_key_deck_combo(&entry.keys);
        let desc = entry.description.clone().unwrap_or_default();
        self.control_inputs
            .key_deck_label
            .update(cx, |s, cx| s.set_value(label, window, cx));
        self.control_inputs
            .key_deck_chord
            .update(cx, |s, cx| s.set_value(chord, window, cx));
        self.control_inputs
            .key_deck_desc
            .update(cx, |s, cx| s.set_value(desc, window, cx));
        cx.notify();
    }

    pub fn cancel_edit_key_deck_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.key_deck_editing_id = None;
        self.key_deck_error = None;
        self.control_inputs
            .key_deck_label
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        self.control_inputs
            .key_deck_chord
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        self.control_inputs
            .key_deck_desc
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        cx.notify();
    }

    pub fn apply_key_deck_chord_preset(
        &mut self,
        label: &str,
        chord: &str,
        desc: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.key_deck_editing_id = None;
        self.key_deck_error = None;
        let lbl = label.to_string();
        let ch = chord.to_string();
        let d = desc.to_string();
        self.control_inputs
            .key_deck_label
            .update(cx, |s, cx| s.set_value(lbl, window, cx));
        self.control_inputs
            .key_deck_chord
            .update(cx, |s, cx| s.set_value(ch, window, cx));
        self.control_inputs
            .key_deck_desc
            .update(cx, |s, cx| s.set_value(d, window, cx));
        cx.notify();
    }

    pub fn save_key_deck_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = self.control_inputs.key_deck_label.read(cx).value().trim().to_string();
        let chord_raw = self.control_inputs.key_deck_chord.read(cx).value().trim().to_string();
        let desc = self.control_inputs.key_deck_desc.read(cx).value().trim().to_string();

        if label.is_empty() {
            self.key_deck_error = Some("Enter a shortcut label.".into());
            cx.notify();
            return;
        }
        let keys = match parse_key_deck_chord(&chord_raw) {
            Ok(k) => k,
            Err(err) => {
                self.key_deck_error = Some(err);
                cx.notify();
                return;
            }
        };

        let effective_scope = self.key_deck_scope;

        let mut list = match effective_scope {
            KeyDeckScope::Global => CONFIG_STORE.get_global_key_deck(),
            KeyDeckScope::ThisHost => {
                let Some(host_id) = self.active_host().map(|h| h.id.clone()) else {
                    self.key_deck_error = Some(
                        "Connect to a saved host to save per-host shortcuts (or switch to Global)."
                            .into(),
                    );
                    cx.notify();
                    return;
                };
                match CONFIG_STORE.get_host_key_deck(&host_id) {
                    Ok(v) => v,
                    Err(err) => {
                        self.key_deck_error = Some(err.to_string());
                        cx.notify();
                        return;
                    }
                }
            }
        };

        let entry = KeyDeckEntry {
            id: self.key_deck_editing_id.clone().unwrap_or_default(),
            label: label.clone(),
            keys,
            description: (!desc.is_empty()).then_some(desc),
        };

        if let Some(ref edit_id) = self.key_deck_editing_id {
            if let Some(slot) = list.iter_mut().find(|e| &e.id == edit_id) {
                *slot = entry;
            } else {
                if list.len() >= MAX_KEY_DECK_ENTRIES {
                    self.key_deck_error = Some(format!(
                        "Key Deck supports at most {MAX_KEY_DECK_ENTRIES} shortcuts per scope."
                    ));
                    cx.notify();
                    return;
                }
                list.push(entry);
            }
        } else {
            if list.len() >= MAX_KEY_DECK_ENTRIES {
                self.key_deck_error = Some(format!(
                    "Key Deck supports at most {MAX_KEY_DECK_ENTRIES} shortcuts per scope."
                ));
                cx.notify();
                return;
            }
            list.push(entry);
        }

        let res = match effective_scope {
            KeyDeckScope::Global => CONFIG_STORE.set_global_key_deck(list),
            KeyDeckScope::ThisHost => {
                let host_id = self.active_host().map(|h| h.id.clone()).unwrap_or_default();
                CONFIG_STORE.set_host_key_deck(&host_id, list)
            }
        };

        match res {
            Ok(_) => {
                let was_edit = self.key_deck_editing_id.is_some();
                self.sync_key_deck_caches();
                self.cancel_edit_key_deck_entry(window, cx);
                self.show_toast(
                    if was_edit {
                        format!("Updated shortcut \"{label}\"")
                    } else {
                        format!("Added shortcut \"{label}\"")
                    },
                    "success",
                    cx,
                );
            }
            Err(err) => {
                self.key_deck_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    pub fn move_key_deck_entry(
        &mut self,
        scope: KeyDeckScope,
        id: &str,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        let mut list = match scope {
            KeyDeckScope::Global => CONFIG_STORE.get_global_key_deck(),
            KeyDeckScope::ThisHost => {
                let Some(host_id) = self.active_host().map(|h| h.id.clone()) else {
                    return;
                };
                match CONFIG_STORE.get_host_key_deck(&host_id) {
                    Ok(v) => v,
                    Err(_) => return,
                }
            }
        };
        let Some(pos) = list.iter().position(|e| e.id == id) else {
            return;
        };
        let target = pos as isize + delta;
        if target < 0 || (target as usize) >= list.len() {
            return;
        }
        list.swap(pos, target as usize);
        let save_res = match scope {
            KeyDeckScope::Global => CONFIG_STORE.set_global_key_deck(list),
            KeyDeckScope::ThisHost => {
                let host_id = self.active_host().map(|h| h.id.clone()).unwrap_or_default();
                CONFIG_STORE.set_host_key_deck(&host_id, list)
            }
        };
        if let Err(err) = save_res {
            self.show_toast(err.to_string(), "error", cx);
            return;
        }
        self.sync_key_deck_caches();
        cx.notify();
    }

    pub fn delete_key_deck_entry(
        &mut self,
        scope: KeyDeckScope,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut list = match scope {
            KeyDeckScope::Global => CONFIG_STORE.get_global_key_deck(),
            KeyDeckScope::ThisHost => {
                let Some(host_id) = self.active_host().map(|h| h.id.clone()) else {
                    return;
                };
                match CONFIG_STORE.get_host_key_deck(&host_id) {
                    Ok(v) => v,
                    Err(_) => return,
                }
            }
        };
        let before = list.len();
        list.retain(|e| e.id != id);
        if list.len() == before {
            return;
        }
        let save_res = match scope {
            KeyDeckScope::Global => CONFIG_STORE.set_global_key_deck(list),
            KeyDeckScope::ThisHost => {
                let host_id = self.active_host().map(|h| h.id.clone()).unwrap_or_default();
                CONFIG_STORE.set_host_key_deck(&host_id, list)
            }
        };
        match save_res {
            Ok(_) => {
                if self.key_deck_editing_id.as_deref() == Some(id) {
                    self.cancel_edit_key_deck_entry(window, cx);
                }
                self.sync_key_deck_caches();
                self.show_toast("Shortcut removed from Key Deck", "info", cx);
            }
            Err(err) => {
                self.show_toast(err.to_string(), "error", cx);
            }
        }
    }

    pub fn reset_global_key_deck(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match CONFIG_STORE.reset_global_key_deck() {
            Ok(_) => {
                self.sync_key_deck_caches();
                self.cancel_edit_key_deck_entry(window, cx);
                self.show_toast("Restored default Windows Key Deck", "success", cx);
            }
            Err(err) => {
                self.show_toast(err.to_string(), "error", cx);
            }
        }
    }

    pub fn is_active_session_video_recording(&self) -> bool {
        self.active_session
            .as_ref()
            .and_then(|s| s.video_recording_status())
            .is_some_and(|r| r.recording)
    }

    pub fn toggle_session_video_recording(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let target_sid = sess.id.clone();
        if self.recording_busy.contains(&target_sid) {
            return;
        }
        let is_rec = sess.video_recording_status().is_some_and(|r| r.recording);
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();

        if is_rec {
            self.recording_busy.insert(target_sid.clone());
            self.recording_ui_phase
                .insert(target_sid.clone(), RecordingUiPhase::Finishing);
            cx.notify();
            cx.spawn(async move |_, cx| {
                let res = rt
                    .spawn_blocking(move || sess.stop_video_recording())
                    .await
                    .unwrap_or_else(|e| {
                        Err(versyxdesk_core::desktop::session_manager::SessionRecordingError::Failed(
                            format!("Recording finalize task failed: {e}"),
                        ))
                    });
                let _ = weak.update(cx, |this, cx| {
                    this.recording_busy.remove(&target_sid);
                    this.recording_ui_phase.remove(&target_sid);
                    let host_name = this
                        .sessions
                        .iter()
                        .find(|s| s.id == target_sid)
                        .map(|s| s.host_name.clone())
                        .unwrap_or_else(|| "host".into());
                    match res {
                        Ok(status) => {
                            let latest = SESSION_MANAGER
                                .get_session(&target_sid)
                                .and_then(|s| s.video_recording_status())
                                .unwrap_or_else(|| status.clone());
                            if let Some(existing) =
                                this.sessions.iter_mut().find(|s| s.id == target_sid)
                            {
                                existing.video_recording = Some(latest);
                            }
                            if let Some(ref path) = status.last_completed_path {
                                let fname = std::path::Path::new(path)
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(path.as_str());
                                this.show_toast(format!("Saved recording: {fname}"), "success", cx);
                            } else if let Some(ref err) = status.last_error {
                                this.recording_ui_phase.insert(
                                    target_sid.clone(),
                                    RecordingUiPhase::Failed {
                                        host_name,
                                        reason: err.clone(),
                                    },
                                );
                                this.show_toast(format!("Recording error: {err}"), "error", cx);
                            } else if let Some(ref note) = status.notice {
                                this.show_toast(note.clone(), "info", cx);
                            } else {
                                this.show_toast("Recording stopped", "info", cx);
                            }
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            this.recording_ui_phase.insert(
                                target_sid.clone(),
                                RecordingUiPhase::Failed {
                                    host_name,
                                    reason: msg.clone(),
                                },
                            );
                            this.show_toast(msg, "error", cx);
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        let info = sess.get_info();
        if info.protocol != HostProtocol::Native {
            self.show_toast(
                "Zero-re-encode recording requires Versyx Native (use DVR Export for RDP/VNC/Sandbox)",
                "warning",
                cx,
            );
            return;
        }
        if !info.connected {
            self.show_toast("Session is not connected", "warning", cx);
            return;
        }
        if !info.video_codec_supported {
            self.show_toast(
                "Update VersyxDesk-Host to v0.1.17+ for H.264/HEVC video recording",
                "warning",
                cx,
            );
            return;
        }

        let opts = SessionRecordingOptions {
            format: self.recording_format,
            include_audio: self.recording_include_audio,
        };
        let fmt_lbl = opts.format.label();
        let host_name = info.host_name.clone();
        self.recording_busy.insert(target_sid.clone());
        self.recording_ui_phase
            .insert(target_sid.clone(), RecordingUiPhase::Starting);
        cx.notify();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn_blocking(move || sess.start_video_recording(opts, None))
                .await
                .unwrap_or_else(|e| {
                    Err(versyxdesk_core::desktop::session_manager::SessionRecordingError::Failed(
                        format!("Recording start task failed: {e}"),
                    ))
                });
            let _ = weak.update(cx, |this, cx| {
                this.recording_busy.remove(&target_sid);
                this.recording_ui_phase.remove(&target_sid);
                match res {
                    Ok(status) => {
                        if let Some(cfg) = this.session_video_configs.get_mut(&target_sid)
                            && cfg.mode == versyxdesk_core::types::VideoCodecMode::Tiles
                        {
                            cfg.mode = versyxdesk_core::types::VideoCodecMode::Auto;
                        }
                        let latest = SESSION_MANAGER
                            .get_session(&target_sid)
                            .and_then(|s| s.video_recording_status())
                            .unwrap_or(status);
                        if let Some(existing) =
                            this.sessions.iter_mut().find(|s| s.id == target_sid)
                        {
                            existing.video_recording = Some(latest);
                        }
                        this.show_toast(
                            format!("Recording session ({fmt_lbl}, zero re-encode)…"),
                            "success",
                            cx,
                        );
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        this.recording_ui_phase.insert(
                            target_sid.clone(),
                            RecordingUiPhase::Failed {
                                host_name,
                                reason: msg.clone(),
                            },
                        );
                        this.show_toast(msg, "error", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ==================== Attended Support Tools (Laser, Annotations & Host Chat) ====================

    fn notify_local_annotation_views(&self, cx: &mut Context<Self>) {
        self.primary_annotation_view.update(cx, |_, cx| cx.notify());
        for (av, _) in self.secondary_annotation_views.values() {
            av.update(cx, |_, cx| cx.notify());
        }
    }

    fn exit_annotation_mode_silent(&mut self, cx: &mut Context<Self>) {
        if self.annotation_mode.is_some()
            && let Some(ref s) = self.active_session
        {
            let _ = s.send_annotation_event(AnnotationEventPayload::LaserOff);
        }
        self.annotation_mode = None;
        self.active_annotation_stroke_id = None;
        self.local_annotation_scene.borrow_mut().clear();
        self.last_laser_send_at = None;
        self.last_annotation_repaint_at = None;
        self.notify_local_annotation_views(cx);
    }

    fn prune_and_animate_local_annotations(&mut self, now: Instant) -> bool {
        let mut scene = self.local_annotation_scene.borrow_mut();
        let mut needs_repaint = false;
        if let Some(ref l) = scene.laser {
            let op = l.opacity_at(now);
            if op <= 0.001 {
                scene.laser = None;
                needs_repaint = true;
            } else if op < 0.999 {
                needs_repaint = true;
            }
        }
        let before = scene.strokes.len();
        let mut any_fading = false;
        scene.strokes.retain(|s| {
            let op = s.opacity_at(now);
            if op > 0.001 && op < 0.999 {
                any_fading = true;
            }
            op > 0.001
        });
        if scene.strokes.len() != before || any_fading {
            needs_repaint = true;
        }
        needs_repaint
    }

    pub fn toggle_annotation_mode(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.annotation_mode.is_some() {
            self.exit_annotation_mode(window, cx);
            return;
        }
        let Some(s) = self.active_session.clone() else {
            return;
        };
        let info = s.get_info();
        if !info.connected || !info.annotations_supported || !info.annotations_allowed {
            self.show_toast(
                "On-screen annotations are unavailable on this session",
                "warning",
                cx,
            );
            return;
        }
        self.unlock_relative_mouse(true, cx);
        self.cancel_active_pinch();
        self.pen_input.clear_window(self.window_hwnd);
        // Release any held remote mouse buttons before intercepting pointer events.
        if self.pressed_mouse_mask != 0 {
            let (rx, ry) = self.hover_coords.unwrap_or((0, 0));
            if let Some(mon_idx) = self.hovered_monitor_index {
                s.send_human_mouse_on_monitor(mon_idx, rx, ry, 0);
            } else {
                s.send_human_mouse(rx, ry, 0);
            }
            self.pressed_mouse_mask = 0;
        }
        self.viewport_draw = None;
        self.annotation_mode = Some(AnnotationToolMode::Laser);
        self.active_annotation_stroke_id = None;
        self.close_topbar_popovers();
        crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
        self.focus_viewport(window, cx);
        self.sync_keyboard_grab_arming(window);
        cx.notify();
    }

    pub fn exit_annotation_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ref s) = self.active_session {
            let _ = s.send_annotation_event(AnnotationEventPayload::LaserOff);
        }
        self.annotation_mode = None;
        self.active_annotation_stroke_id = None;
        self.local_annotation_scene.borrow_mut().laser = None;
        self.last_laser_send_at = None;
        self.last_annotation_repaint_at = None;
        self.notify_local_annotation_views(cx);
        self.restore_viewport_focus_if_unblocked(window, cx);
        self.sync_keyboard_grab_arming(window);
        cx.notify();
    }

    pub fn set_annotation_tool(&mut self, tool: AnnotationToolMode, cx: &mut Context<Self>) {
        if self.annotation_mode == Some(tool) {
            return;
        }
        if tool == AnnotationToolMode::Draw {
            self.local_annotation_scene.borrow_mut().laser = None;
            if let Some(ref s) = self.active_session {
                let _ = s.send_annotation_event(AnnotationEventPayload::LaserOff);
            }
            self.notify_local_annotation_views(cx);
        } else {
            self.active_annotation_stroke_id = None;
        }
        self.annotation_mode = Some(tool);
        cx.notify();
    }

    pub fn set_annotation_color(&mut self, rgb: u32, cx: &mut Context<Self>) {
        self.annotation_color_rgb = rgb & 0x00FF_FFFF;
        cx.notify();
    }

    pub fn clear_annotations(&mut self, cx: &mut Context<Self>) {
        self.local_annotation_scene.borrow_mut().clear();
        self.active_annotation_stroke_id = None;
        if let Some(ref s) = self.active_session {
            let _ = s.send_annotation_event(AnnotationEventPayload::ClearAll);
        }
        self.notify_local_annotation_views(cx);
        cx.notify();
    }

    pub fn handle_annotation_pointer_move(
        &mut self,
        mon_idx: u32,
        rx: i32,
        ry: i32,
        cx: &mut Context<Self>,
    ) {
        let Some(mode) = self.annotation_mode else {
            return;
        };
        let Some(ref s) = self.active_session else {
            return;
        };
        let now = Instant::now();
        let should_repaint = self
            .last_annotation_repaint_at
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(16));
        match mode {
            AnnotationToolMode::Laser => {
                self.local_annotation_scene.borrow_mut().laser = Some(LocalLaserOverlay {
                    monitor_index: mon_idx,
                    x: rx,
                    y: ry,
                    color_rgb: self.annotation_color_rgb,
                    updated_at: now,
                });
                let should_send = self
                    .last_laser_send_at
                    .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(16));
                if should_send {
                    self.last_laser_send_at = Some(now);
                    let _ = s.send_annotation_event(AnnotationEventPayload::LaserMove {
                        monitor_index: mon_idx,
                        x: rx,
                        y: ry,
                        color_rgb: self.annotation_color_rgb,
                    });
                }
                if should_repaint {
                    self.last_annotation_repaint_at = Some(now);
                    self.notify_local_annotation_views(cx);
                }
            }
            AnnotationToolMode::Draw => {
                let Some(stroke_id) = self.active_annotation_stroke_id else {
                    return;
                };
                let pt = AnnotationPoint { x: rx, y: ry };
                let mut append_send = None;
                {
                    let mut scene = self.local_annotation_scene.borrow_mut();
                    if let Some(stroke) = scene
                        .strokes
                        .iter_mut()
                        .find(|st| st.stroke_id == stroke_id && st.monitor_index == mon_idx)
                    {
                        let too_close = stroke.points.last().is_some_and(|last| {
                            (last.x - rx).abs() < 2 && (last.y - ry).abs() < 2
                        });
                        if !too_close && stroke.points.len() < LOCAL_MAX_POINTS_PER_STROKE {
                            let prev_pt = stroke.points.last().copied();
                            stroke.points.push(pt);
                            stroke.updated_at = now;
                            let mut seg = Vec::with_capacity(2);
                            if let Some(p) = prev_pt {
                                seg.push(p);
                            }
                            seg.push(pt);
                            append_send = Some((stroke.color_rgb, stroke.thickness_px, seg));
                        }
                    }
                }
                if let Some((color_rgb, thickness_px, points)) = append_send {
                    let _ = s.send_annotation_event(AnnotationEventPayload::StrokeSegment {
                        stroke_id,
                        monitor_index: mon_idx,
                        color_rgb,
                        thickness_px,
                        points,
                        finished: false,
                    });
                    if should_repaint {
                        self.last_annotation_repaint_at = Some(now);
                        self.notify_local_annotation_views(cx);
                    }
                }
            }
        }
    }

    pub fn handle_annotation_pointer_down(
        &mut self,
        mon_idx: u32,
        rx: i32,
        ry: i32,
        cx: &mut Context<Self>,
    ) {
        let Some(mode) = self.annotation_mode else {
            return;
        };
        let Some(ref s) = self.active_session else {
            return;
        };
        let now = Instant::now();
        self.last_annotation_repaint_at = Some(now);
        match mode {
            AnnotationToolMode::Laser => {
                self.local_annotation_scene.borrow_mut().laser = Some(LocalLaserOverlay {
                    monitor_index: mon_idx,
                    x: rx,
                    y: ry,
                    color_rgb: self.annotation_color_rgb,
                    updated_at: now,
                });
                self.last_laser_send_at = Some(now);
                let _ = s.send_annotation_event(AnnotationEventPayload::LaserMove {
                    monitor_index: mon_idx,
                    x: rx,
                    y: ry,
                    color_rgb: self.annotation_color_rgb,
                });
                self.notify_local_annotation_views(cx);
            }
            AnnotationToolMode::Draw => {
                let stroke_id = self.next_annotation_stroke_id;
                self.next_annotation_stroke_id =
                    self.next_annotation_stroke_id.wrapping_add(1).max(1);
                self.active_annotation_stroke_id = Some(stroke_id);
                let pt = AnnotationPoint { x: rx, y: ry };
                {
                    let mut scene = self.local_annotation_scene.borrow_mut();
                    while scene.strokes.len() >= LOCAL_MAX_STROKES {
                        scene.strokes.pop_front();
                    }
                    scene.strokes.push_back(LocalStrokeOverlay {
                        stroke_id,
                        monitor_index: mon_idx,
                        color_rgb: self.annotation_color_rgb,
                        thickness_px: self.annotation_thickness_px,
                        points: vec![pt],
                        updated_at: now,
                        finished: false,
                    });
                }
                let _ = s.send_annotation_event(AnnotationEventPayload::StrokeSegment {
                    stroke_id,
                    monitor_index: mon_idx,
                    color_rgb: self.annotation_color_rgb,
                    thickness_px: self.annotation_thickness_px,
                    points: vec![pt],
                    finished: false,
                });
                self.notify_local_annotation_views(cx);
            }
        }
    }

    pub fn handle_annotation_pointer_up(&mut self, cx: &mut Context<Self>) {
        if let Some(stroke_id) = self.active_annotation_stroke_id.take() {
            let mut finish_meta = None;
            {
                let mut scene = self.local_annotation_scene.borrow_mut();
                if let Some(stroke) = scene.strokes.iter_mut().find(|st| st.stroke_id == stroke_id)
                {
                    stroke.finished = true;
                    stroke.updated_at = Instant::now();
                    finish_meta =
                        Some((stroke.monitor_index, stroke.color_rgb, stroke.thickness_px));
                }
            }
            if let (Some((mon_idx, color_rgb, thickness_px)), Some(s)) =
                (finish_meta, &self.active_session)
            {
                let _ = s.send_annotation_event(AnnotationEventPayload::StrokeSegment {
                    stroke_id,
                    monitor_index: mon_idx,
                    color_rgb,
                    thickness_px,
                    points: Vec::new(),
                    finished: true,
                });
            }
            self.notify_local_annotation_views(cx);
        }
    }

    pub fn toggle_support_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.support_chat_open {
            self.support_chat_open = false;
            self.restore_viewport_focus_if_unblocked(window, cx);
            self.sync_keyboard_grab_arming(window);
            cx.notify();
            return;
        }
        let Some(ref s) = self.active_session else {
            return;
        };
        let info = s.get_info();
        if !info.connected || !info.support_chat_supported {
            self.show_toast(
                "Host ↔ Client chat requires VersyxDesk Host v0.1.27+",
                "warning",
                cx,
            );
            return;
        }
        let msgs = s.support_chat_messages();
        let last_id = msgs
            .iter()
            .rev()
            .find(|m| m.id != 0)
            .map(|m| m.id)
            .unwrap_or(0);
        self.support_chat_seen_ids
            .insert(info.id.clone(), last_id);
        if msgs.is_empty() {
            self.support_chat_messages.remove(&info.id);
        } else {
            self.support_chat_messages.insert(info.id.clone(), msgs);
        }
        self.support_chat_unread.remove(&info.id);
        self.support_chat_open = true;
        self.support_chat_scroll
            .set_offset(point(px(0.), px(-1_000_000.)));
        self.close_topbar_popovers();
        if self.pending_clear_support_chat_input {
            self.pending_clear_support_chat_input = false;
            self.support_chat_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
        }
        self.support_chat_input
            .update(cx, |inp, cx| inp.focus(window, cx));
        self.sync_keyboard_grab_arming(window);
        cx.notify();
    }

    pub fn send_support_chat_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let raw = self.support_chat_input.read(cx).value().trim().to_string();
        if raw.is_empty() {
            return;
        }
        let client_msg_id = format!(
            "c-{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        );
        match s.send_support_chat(raw, Some(client_msg_id.clone())) {
            Ok(_) => {
                if self.own_support_chat_msg_ids.insert(client_msg_id.clone()) {
                    self.own_support_chat_msg_order.push_back(client_msg_id);
                    while self.own_support_chat_msg_order.len() > 256 {
                        if let Some(oldest) = self.own_support_chat_msg_order.pop_front() {
                            self.own_support_chat_msg_ids.remove(&oldest);
                        }
                    }
                }
                self.support_chat_input
                    .update(cx, |inp, cx| inp.set_value("", window, cx));
                self.support_chat_scroll
                    .set_offset(point(px(0.), px(-1_000_000.)));
                cx.notify();
            }
            Err(err) => {
                self.show_toast(err.to_string(), "warning", cx);
            }
        }
    }

    /// True when a full modal dialog or overlay (excluding lightweight chrome popovers) is open.
    pub fn has_blocking_modal(&self) -> bool {
        self.command_palette_open
            || self.file_browser_open
            || self.host_modal_open
            || self.update_modal_open
            || self.help_drawer_open
            || self.vault_modal_open
            || self.vault_status.locked
            || self.dvr_zoom_open
    }

    /// True when a modal dialog or TopBar/Session-Row popover is open (excluding interactive Draw Mode).
    pub fn has_blocking_modal_or_popover(&self) -> bool {
        self.has_blocking_modal()
            || self.active_chrome_popover.is_some()
            || self.grid_mode_dropdown_open
    }

    // ==================== Mission Control Scale & Global Command Palette ====================

    pub fn open_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault_status.locked {
            return;
        }
        self.unlock_relative_mouse(true, cx);
        self.cancel_active_pinch();
        self.pen_input.clear_window(self.window_hwnd);
        self.release_held_modifiers(cx);
        self.close_topbar_popovers();
        self.close_agent_popovers();
        self.command_palette_open = true;
        self.command_palette_selected = 0;
        self.command_palette_scroll
            .set_offset(point(px(0.), px(0.)));
        self.pending_clear_command_palette_input = false;
        self.command_palette_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.command_palette_input
            .update(cx, |inp, cx| inp.focus(window, cx));
        self.sync_keyboard_grab_arming(window);
        cx.notify();
    }

    pub fn close_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.command_palette_open {
            return;
        }
        self.command_palette_open = false;
        self.command_palette_selected = 0;
        self.restore_viewport_focus_if_unblocked(window, cx);
        self.sync_keyboard_grab_arming(window);
        cx.notify();
    }

    pub fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.command_palette_open {
            self.close_command_palette(window, cx);
        } else {
            self.open_command_palette(window, cx);
        }
    }

    pub fn move_command_palette_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.command_palette_open {
            return;
        }
        let active_info = self.active_session.as_ref().map(|s| s.get_info());
        let query = self.command_palette_input.read(cx).value().to_string();
        let filtered = crate::command_palette::filter_palette_items(
            crate::command_palette::build_palette_items(self, active_info.as_ref()),
            &query,
        );
        let len = filtered.len();
        if len == 0 {
            self.command_palette_selected = 0;
            return;
        }
        let cur = self.command_palette_selected.min(len - 1) as isize;
        let next = (cur + delta).rem_euclid(len as isize) as usize;
        self.command_palette_selected = next;
        crate::command_palette::scroll_palette_selection_into_view(
            &self.command_palette_scroll,
            next,
            len,
        );
        cx.notify();
    }

    pub fn execute_selected_palette_command(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.command_palette_open {
            return;
        }
        let active_info = self.active_session.as_ref().map(|s| s.get_info());
        let query = self.command_palette_input.read(cx).value().to_string();
        let filtered = crate::command_palette::filter_palette_items(
            crate::command_palette::build_palette_items(self, active_info.as_ref()),
            &query,
        );
        if filtered.is_empty() {
            return;
        }
        let idx = self.command_palette_selected.min(filtered.len() - 1);
        let action = filtered[idx].action.clone();
        crate::command_palette::execute_palette_action(self, action, window, cx);
    }

    pub fn toggle_mc_group_by_tag(&mut self, cx: &mut Context<Self>) {
        let next = !self.mc_group_by_tag;
        self.mc_group_by_tag = next;
        self.sanitized_config.ui = CONFIG_STORE.set_mission_control_group_by_tag(next);
        cx.notify();
    }

    pub fn toggle_probe_host_reachability(&mut self, cx: &mut Context<Self>) {
        let next = !self.probe_host_reachability;
        self.probe_host_reachability = next;
        self.sanitized_config.ui = CONFIG_STORE.set_probe_host_reachability(next);
        if next {
            self.refresh_host_reachability_async(true, cx);
        } else {
            self.reachability_probe_gen = self.reachability_probe_gen.wrapping_add(1);
            if let Some(abort) = self.reachability_probe_abort.take() {
                abort.abort();
            }
            self.reachability_probing = false;
            self.host_reachability.clear();
        }
        cx.notify();
    }

    pub fn set_mc_tag_filter(&mut self, tag: Option<String>, cx: &mut Context<Self>) {
        self.mc_selected_tag = tag;
        cx.notify();
    }

    pub fn clear_mc_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mc_selected_tag = None;
        self.mc_search_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        cx.notify();
    }

    pub fn refresh_host_reachability_async(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.vault_status.locked || (!self.probe_host_reachability && !manual) {
            return;
        }
        if manual && !self.probe_host_reachability {
            self.probe_host_reachability = true;
            self.sanitized_config.ui = CONFIG_STORE.set_probe_host_reachability(true);
        }
        let hosts: Vec<_> = CONFIG_STORE
            .get_config()
            .hosts
            .into_iter()
            .filter(|h| h.protocol != HostProtocol::Sandbox)
            .collect();
        if hosts.is_empty() {
            if let Some(abort) = self.reachability_probe_abort.take() {
                abort.abort();
            }
            self.host_reachability.clear();
            self.reachability_probing = false;
            self.last_reachability_probe_at = Some(Instant::now());
            cx.notify();
            return;
        }

        self.reachability_probe_gen = self.reachability_probe_gen.wrapping_add(1);
        let my_gen = self.reachability_probe_gen;
        if let Some(prev_abort) = self.reachability_probe_abort.take() {
            prev_abort.abort();
        }
        self.reachability_probing = true;
        cx.notify();

        let join_handle = self.tokio_rt.spawn(probe_hosts_reachability(hosts));
        self.reachability_probe_abort = Some(join_handle.abort_handle());
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Ok(results) = join_handle.await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.reachability_probe_gen != my_gen || this.vault_status.locked {
                    return;
                }
                this.reachability_probe_abort = None;
                this.reachability_probing = false;
                this.last_reachability_probe_at = Some(Instant::now());
                let mut map = HashMap::with_capacity(results.len());
                for info in results {
                    if this.hosts.iter().any(|h| h.id == info.host_id) {
                        map.insert(info.host_id.clone(), info);
                    }
                }
                this.host_reachability = map;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn has_active_overlay(&self) -> bool {
        self.has_blocking_modal_or_popover()
            || self.viewport_draw.is_some()
            || self.annotation_mode.is_some()
    }

    pub fn restore_viewport_focus_if_unblocked(&self, window: &mut Window, cx: &mut App) {
        if self.active_session.is_some() && !self.has_active_overlay() {
            window.focus(&self.viewport_focus, cx);
        }
    }

    fn suppress_enter_keyup(&mut self) {
        self.suppressed_keyups.insert("enter".to_string());
        self.suppressed_keyups.insert("return".to_string());
    }

    pub fn handle_viewport_tab(
        &mut self,
        shift: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_active_overlay() || !self.viewport_focus.is_focused(window) {
            return;
        }
        let Some(ref s) = self.active_session else {
            return;
        };
        if shift {
            let need_shift = !self.held_modifier_syms.contains(&keysym::SHIFT);
            if need_shift {
                s.send_human_key(true, keysym::SHIFT);
            }
            s.send_human_key(true, keysym::TAB);
            s.send_human_key(false, keysym::TAB);
            if need_shift {
                s.send_human_key(false, keysym::SHIFT);
            }
        } else {
            s.send_human_key(true, keysym::TAB);
            s.send_human_key(false, keysym::TAB);
        }
        self.record_human_tab(shift, cx);
        cx.stop_propagation();
    }

    /// Global Escape handler invoked from window-level keystroke interception so Escape works
    /// consistently even when focus is inside a sidebar input or modal text field.
    ///
    /// Priority (Spec v1.0 §§06 & 08):
    /// 1. Protect active self-update installation from cancellation.
    /// 2. Active-run / active-lease human takeover on the selected session ALWAYS takes priority
    ///    over menus, popovers, and remote forwarding.
    /// 3. When idle, close the topmost local surface (modal / popover / drawer / selection) first.
    pub fn handle_global_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.update_modal_open && matches!(self.update_state, UpdateUiState::Installing { .. }) {
            self.suppressed_keyups.insert("escape".to_string());
            return true;
        }
        // Priority 1: Active agent run or live agent input lease on the active session.
        if let Some(sid) = self.active_session_id.clone() {
            let live_count = self
                .active_runs
                .iter()
                .filter(|r| r.session_id == sid && r.status.is_live())
                .count();
            let has_lease = self.all_session_leases.contains_key(&sid);
            if live_count > 0 || has_lease {
                self.take_over_session(&sid, cx);
                self.suppressed_keyups.insert("escape".to_string());
                return true;
            }
        }
        if self.dismiss_active_overlay(window, cx) {
            self.suppressed_keyups.insert("escape".to_string());
            return true;
        }
        // If keyboard focus is on the two-row chrome, Escape returns focus to the desktop viewport.
        if self.chrome_focus.is_focused(window) {
            self.chrome_focus_target = None;
            self.restore_viewport_focus_if_unblocked(window, cx);
            self.suppressed_keyups.insert("escape".to_string());
            cx.notify();
            return true;
        }
        // Dismiss open Agent sidebar popovers, inline thread rename, or reply chip when idle.
        if self.show_sidebar
            && self.sidebar_tab == SidebarTab::Agent
            && !self.viewport_focus.is_focused(window)
        {
            let was_renaming = self.thread_rename_id.is_some();
            let has_visible_composer_popover = !self.filtered_composer_slash_playbooks().is_empty()
                || !self.filtered_composer_mentions().is_empty();
            if has_visible_composer_popover
                || self.thread_dropdown_open
                || self.mcp_gate_popover_open
                || self.composer_mode_popover_open
                || was_renaming
            {
                self.close_agent_popovers();
                if was_renaming
                    && self.agent_sub_view == AgentSubView::Chat
                    && !self.is_viewing_readonly_other_host_thread()
                {
                    let focus = self.agent_goal_input.focus_handle(cx);
                    window.focus(&focus, cx);
                }
                self.suppressed_keyups.insert("escape".to_string());
                cx.notify();
                return true;
            }
            if self.reply_target.take().is_some() {
                self.suppressed_keyups.insert("escape".to_string());
                cx.notify();
                return true;
            }
        }
        if self.annotation_mode.is_some() {
            self.exit_annotation_mode(window, cx);
            self.suppressed_keyups.insert("escape".to_string());
            return true;
        }
        if self.shell_drawer_open && self.shell_focus.is_focused(window) {
            let active_live = self
                .active_session_id
                .as_deref()
                .and_then(|sid| self.remote_shells.get(sid))
                .and_then(|s| s.active_tab())
                .is_some_and(|t| t.status.is_live());
            if active_live {
                // Allow Escape to flow directly to ConPTY (PSReadLine / Vim / Less).
                return false;
            }
            self.suppressed_keyups.insert("escape".to_string());
            if self.active_session.is_some() {
                self.focus_viewport(window, cx);
            }
            cx.notify();
            return true;
        }
        if self.support_chat_open {
            let chat_visible = self.active_session.as_ref().is_some_and(|s| {
                let info = s.get_info();
                info.protocol == HostProtocol::Native
                    && info.connected
                    && info.support_chat_supported
            });
            if !chat_visible {
                self.support_chat_open = false;
            } else if !self.viewport_focus.is_focused(window) {
                self.support_chat_open = false;
                self.suppressed_keyups.insert("escape".to_string());
                if self.active_session.is_some() {
                    self.focus_viewport(window, cx);
                }
                cx.notify();
                return true;
            }
        }
        if self.fleet_drawer.is_some()
            && (self.active_session.is_none() || !self.viewport_focus.is_focused(window))
        {
            self.fleet_drawer = None;
            self.suppressed_keyups.insert("escape".to_string());
            if self.active_session.is_some() {
                self.focus_viewport(window, cx);
            }
            cx.notify();
            return true;
        }
        if self.show_sidebar
            && self.sidebar_tab == SidebarTab::Agent
            && !self.viewport_focus.is_focused(window)
        {
            if self.co_agent_composer_open {
                self.co_agent_composer_open = false;
                self.suppressed_keyups.insert("escape".to_string());
                if self.active_session.is_some() {
                    self.focus_viewport(window, cx);
                }
                cx.notify();
                return true;
            }
            if self.playbook_runner.take().is_some() {
                self.suppressed_keyups.insert("escape".to_string());
                if self.active_session.is_some() {
                    self.focus_viewport(window, cx);
                }
                cx.notify();
                return true;
            }
            if self.playbook_editor_open {
                self.close_playbook_editor(cx);
                self.suppressed_keyups.insert("escape".to_string());
                if self.active_session.is_some() {
                    self.focus_viewport(window, cx);
                }
                return true;
            }
            if self
                .playbook_recording
                .as_ref()
                .is_some_and(|r| r.mode == RecorderUiMode::Review)
            {
                // Blur Review input without silently discarding a recorded workflow; require explicit Discard click.
                self.suppressed_keyups.insert("escape".to_string());
                if self.active_session.is_some() {
                    self.focus_viewport(window, cx);
                }
                return true;
            }
        }
        if self.show_sidebar
            && self.sidebar_tab == SidebarTab::Controls
            && self.key_deck_edit_open
            && !self.viewport_focus.is_focused(window)
        {
            self.key_deck_edit_open = false;
            self.cancel_edit_key_deck_entry(window, cx);
            self.suppressed_keyups.insert("escape".to_string());
            if self.active_session.is_some() {
                self.focus_viewport(window, cx);
            }
            return true;
        }
        if self.show_sidebar
            && self.sidebar_tab == SidebarTab::Controls
            && self.watcher_form_open
            && !self.viewport_focus.is_focused(window)
        {
            self.watcher_form_open = false;
            self.watcher_form_error = None;
            self.suppressed_keyups.insert("escape".to_string());
            if self.active_session.is_some() {
                self.focus_viewport(window, cx);
            }
            cx.notify();
            return true;
        }
        if !self.viewport_focus.is_focused(window)
            && gpui_base::TextSelection::has_selection(window, cx)
        {
            gpui_base::TextSelection::clear(window, cx);
            self.suppressed_keyups.insert("escape".to_string());
            cx.notify();
            return true;
        }
        false
    }

    /// Dismisses the topmost open modal, lightbox, popover, or dropdown.
    /// Restores keyboard focus to the live desktop viewport when the last overlay closes.
    pub fn dismiss_active_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut dismissed = false;
        if self.command_palette_open {
            self.close_command_palette(window, cx);
            return true;
        } else if self.file_browser_open {
            if self.file_browser_renaming_entry.is_some() {
                self.file_browser_renaming_entry = None;
                cx.notify();
                return true;
            }
            if self.file_browser_new_folder_open {
                self.file_browser_new_folder_open = false;
                self.file_browser_new_folder_input
                    .update(cx, |inp, cx| inp.set_value("", window, cx));
                cx.notify();
                return true;
            }
            self.close_remote_file_browser(window, cx);
            return true;
        } else if self.update_modal_open {
            if !matches!(self.update_state, UpdateUiState::Installing { .. }) {
                self.update_modal_open = false;
                dismissed = true;
            }
        } else if self.help_drawer_open {
            self.help_drawer_open = false;
            dismissed = true;
        } else if self.vault_modal_open {
            self.close_vault_modal(window, cx);
            dismissed = true;
        } else if self.dvr_zoom_open {
            self.dvr_zoom_open = false;
            dismissed = true;
        } else if self.host_modal_open {
            self.reset_and_close_host_modal(window, cx);
            dismissed = true;
        } else if self.grid_mode_dropdown_open {
            self.grid_mode_dropdown_open = false;
            dismissed = true;
        } else if self.active_chrome_popover.is_some() {
            self.close_topbar_popovers_and_restore_focus(window, cx);
            return true;
        } else if self.viewport_draw.is_some() {
            self.viewport_draw = None;
            dismissed = true;
        } else if self.anthropic_model_dropdown_open
            || self.openai_model_dropdown_open
            || self.gemini_model_dropdown_open
            || self.openai_compat_model_dropdown_open
        {
            self.close_provider_dropdowns();
            dismissed = true;
        }
        if dismissed {
            self.restore_viewport_focus_if_unblocked(window, cx);
            cx.notify();
        }
        dismissed
    }

    pub fn close_topbar_popovers(&mut self) {
        self.active_chrome_popover = None;
        self.popover_anchor_x = None;
        self.popover_anchor_y = None;
        self.popover_opener_focus = None;
        self.popover_selected_idx = 0;
        self.grid_mode_dropdown_open = false;
        self.grid_dragging = GridColorDrag::None;
        if self.audio_volume_dragging {
            self.audio_volume_dragging = false;
            if self.sanitized_config.ui.audio_volume_percent != self.audio_volume_percent {
                self.sanitized_config.ui =
                    CONFIG_STORE.set_audio_volume_percent(self.audio_volume_percent);
            }
            self.pause_audio_stream_if_zero_volume();
        }
    }

    /// Closes the active chrome popover and restores keyboard focus either to its opener control
    /// (or overflow replacement `More` if resized while open) or back to the desktop viewport.
    pub fn close_topbar_popovers_and_restore_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opener = self.popover_opener_focus.take();
        self.close_topbar_popovers();
        if let Some(target) = opener {
            let resolved_target = self.resolve_visible_focus_target(target);
            self.chrome_focus_target = Some(resolved_target);
            window.focus(&self.chrome_focus, cx);
        } else {
            self.restore_viewport_focus_if_unblocked(window, cx);
        }
        cx.notify();
    }

    pub fn open_chrome_popover(
        &mut self,
        pop: ActiveChromePopover,
        anchor_x: Option<f32>,
        opener: Option<ChromeFocusTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_topbar_popovers();
        self.release_held_modifiers(cx);
        self.popover_anchor_x = anchor_x;
        self.popover_opener_focus = opener;
        self.popover_selected_idx = 0;
        match &pop {
            ActiveChromePopover::ScalingMenu => {
                if let Some(ref s) = self.active_session {
                    let (w, h) = s.dimensions();
                    self.resize_w_input
                        .update(cx, |st, cx| st.set_value(w.to_string(), window, cx));
                    self.resize_h_input
                        .update(cx, |st, cx| st.set_value(h.to_string(), window, cx));
                }
            }
            ActiveChromePopover::SessionOverflowPicker => {
                self.session_picker_input.update(cx, |inp, cx| {
                    inp.set_value("", window, cx);
                    inp.focus(window, cx);
                });
            }
            ActiveChromePopover::NewSessionPicker => {
                self.new_session_picker_input.update(cx, |inp, cx| {
                    inp.set_value("", window, cx);
                    inp.focus(window, cx);
                });
            }
            ActiveChromePopover::LanguagePicker => {
                let allow_pseudo = versyxdesk_core::i18n::is_pseudo_locale_allowed();
                let options = crate::language_picker::language_picker_options(
                    versyxdesk_core::i18n::is_dev_locale_preview_enabled(),
                    allow_pseudo,
                );
                self.popover_selected_idx = options
                    .iter()
                    .position(|&opt| opt == self.language_pref)
                    .unwrap_or(0);
                crate::language_picker::scroll_language_picker_into_view(
                    &self.language_picker_scroll,
                    self.popover_selected_idx,
                    options.len(),
                    allow_pseudo,
                );
            }
            _ => {}
        }
        self.active_chrome_popover = Some(pop);
        self.sync_keyboard_grab_arming(window);
        cx.notify();
    }

    pub fn toggle_chrome_popover(
        &mut self,
        pop: ActiveChromePopover,
        anchor_x: Option<f32>,
        opener: Option<ChromeFocusTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_chrome_popover_anchored(pop, anchor_x, None, opener, window, cx);
    }

    pub fn toggle_chrome_popover_anchored(
        &mut self,
        pop: ActiveChromePopover,
        anchor_x: Option<f32>,
        anchor_y: Option<f32>,
        opener: Option<ChromeFocusTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_chrome_popover.as_ref() == Some(&pop) {
            self.close_topbar_popovers_and_restore_focus(window, cx);
        } else {
            self.open_chrome_popover(pop, anchor_x, opener, window, cx);
            self.popover_anchor_y = anchor_y;
            cx.notify();
        }
    }

    pub fn resolve_chrome_layout_for_frame(
        &mut self,
        active_info: Option<&SessionInfo>,
        is_connecting: bool,
        window: &Window,
    ) -> crate::topbar::ResolvedChromeLayout {
        let client_w: f32 = window.viewport_size().width.into();
        let input = crate::topbar::build_chrome_layout_input(
            self,
            active_info,
            is_connecting,
            client_w,
            window.is_fullscreen(),
        );
        let mut measurer = crate::topbar::WindowTextMeasurer::new(
            window,
            &mut self.chrome_measure_cache,
            self.resolved_language.locale,
        );
        let resolved = self.chrome_layout_resolver.resolve(&input, &mut measurer);
        self.last_chrome_layout = Some(resolved.clone());
        resolved
    }

    fn save_session_view_state(&mut self, session_id: &str) {
        let seq = self
            .session_view_states
            .get(session_id)
            .map(|v| v.last_focused_seq)
            .unwrap_or(self.session_focus_seq_counter);
        self.session_view_states.insert(
            session_id.to_string(),
            SessionViewState {
                scale_mode: self.scale_mode,
                show_grid: self.show_grid,
                show_overlays: self.show_overlays,
                support_chat_open: self.support_chat_open,
                shell_drawer_open: self.shell_drawer_open,
                last_focused_seq: seq,
            },
        );
    }

    fn touch_session_focus_seq(&mut self, session_id: &str) {
        self.session_focus_seq_counter = self.session_focus_seq_counter.saturating_add(1);
        let seq = self.session_focus_seq_counter;
        let entry = self
            .session_view_states
            .entry(session_id.to_string())
            .or_insert_with(|| SessionViewState {
                scale_mode: self.scale_mode,
                show_grid: self.show_grid,
                show_overlays: self.show_overlays,
                support_chat_open: self.support_chat_open,
                shell_drawer_open: self.shell_drawer_open,
                last_focused_seq: seq,
            });
        entry.last_focused_seq = seq;
    }

    pub fn active_session_quic_loss_delta(&self, session_id: &str) -> u64 {
        self.quic_loss_trackers
            .get(session_id)
            .map(|t| t.recent_delta)
            .unwrap_or(0)
    }

    /// Initiates a human takeover on `session_id`: stops all live agent runs on that session and
    /// immediately preempts any active cooperative input lease, keeping a visible Pending state
    /// until the runtime confirms input is free (Spec v1.0 §06).
    pub fn take_over_session(&mut self, session_id: &str, cx: &mut Context<Self>) {
        self.taking_over_sessions.insert(
            session_id.to_string(),
            TakeoverUiState::Pending {
                started_at: Instant::now(),
            },
        );
        let stopped = AGENT_RUNNER.stop_run_for_session(session_id);
        if let Some(sess) = SESSION_MANAGER.get_session(session_id) {
            sess.coop().record_human_input();
        }
        let msg = if stopped.len() > 1 {
            format!("Stopping {} agents — returning control", stopped.len())
        } else {
            "Stopping agent — returning control".to_string()
        };
        self.show_toast(msg, "warning", cx);
        self.refresh_all_snapshots(cx);
    }

    fn reconcile_takeover_states(&mut self) -> bool {
        if self.taking_over_sessions.is_empty() {
            return false;
        }
        let mut changed = false;
        let now = Instant::now();
        let sids: Vec<String> = self.taking_over_sessions.keys().cloned().collect();
        for sid in sids {
            let still_live = self
                .active_runs
                .iter()
                .any(|r| r.session_id == sid && r.status.is_live())
                || self.all_session_leases.contains_key(&sid);
            if !still_live {
                self.taking_over_sessions.remove(&sid);
                changed = true;
            } else if let Some(TakeoverUiState::Pending { started_at }) =
                self.taking_over_sessions.get(&sid)
                && now.duration_since(*started_at) >= Duration::from_millis(2500)
            {
                self.taking_over_sessions.insert(
                    sid,
                    TakeoverUiState::Failed {
                        message: "Agent did not release input yet — click Retry".into(),
                    },
                );
                changed = true;
            }
        }
        changed
    }

    pub fn dismiss_recording_error(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if matches!(
            self.recording_ui_phase.get(session_id),
            Some(RecordingUiPhase::Failed { .. })
        ) {
            self.recording_ui_phase.remove(session_id);
            cx.notify();
        }
    }

    /// Returns a brief description if `session_id` has active work that warrants close confirmation.
    pub fn session_has_active_work(&self, session_id: &str) -> Option<&'static str> {
        if self.sessions.iter().any(|s| {
            s.id == session_id && s.video_recording.as_ref().is_some_and(|r| r.recording)
        }) {
            return Some("an active video recording");
        }
        if self
            .active_runs
            .iter()
            .any(|r| r.session_id == session_id && r.status.is_live())
            || self.all_session_leases.contains_key(session_id)
        {
            return Some("an active AI agent run");
        }
        if self.playbook_recording.as_ref().is_some_and(|r| {
            r.session_id == session_id && r.mode == RecorderUiMode::Recording
        }) {
            return Some("an active workflow recording");
        }
        if self
            .remote_shells
            .get(session_id)
            .is_some_and(|st| st.live_tab_count() > 0)
        {
            return Some("an active Remote Shell session");
        }
        None
    }

    /// Requests closing a single session tab: prompts inline confirmation if the session has
    /// active work, otherwise closes immediately with right -> left -> Home neighbor selection.
    pub fn request_close_session_tab(
        &mut self,
        session_id: &str,
        anchor_x: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session_has_active_work(session_id).is_some() {
            self.open_chrome_popover(
                ActiveChromePopover::TabCloseConfirm {
                    session_id: session_id.to_string(),
                },
                anchor_x,
                None,
                window,
                cx,
            );
        } else {
            self.confirm_close_session_tab(session_id, window, cx);
        }
    }

    /// Closes `session_id` cleanly; if it was the selected tab, activates the right neighbor,
    /// then the left neighbor, then Home (Spec v1.0 §05). Closing a background tab preserves focus.
    pub fn confirm_close_session_tab(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_active = self.active_session_id.as_deref() == Some(session_id);
        let ordered_ids: Vec<String> = self.sessions.iter().map(|s| s.id.clone()).collect();
        let next_sid = if was_active {
            pick_next_tab_after_close(&ordered_ids, session_id)
        } else {
            None
        };
        self.end_session(session_id, window, cx);
        if let Some(target_sid) = next_sid
            && let Some(sess) = SESSION_MANAGER.get_session(&target_sid)
        {
            self.attach_session(sess, window, cx);
        }
    }

    /// Always spawns a fresh independent session tab for `host_id` (used by the `+` New Session
    /// connection picker so existing sessions are reused only when the user explicitly clicks Switch).
    pub fn launch_new_session_for_host(
        &mut self,
        host_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _tokio_guard = self.tokio_rt.enter();
        match SESSION_MANAGER.create_session(host_id, None, None) {
            Ok(sess) => self.attach_session(sess, window, cx),
            Err(e) => self.show_toast(e, "warning", cx),
        }
    }

    fn resolve_visible_focus_target(&self, target: ChromeFocusTarget) -> ChromeFocusTarget {
        let Some(ref layout) = self.last_chrome_layout else {
            return target;
        };
        match target {
            ChromeFocusTarget::Help if !layout.titlebar.show_help_in_bar => ChromeFocusTarget::More,
            ChromeFocusTarget::CommandPalette
                if layout.titlebar.palette_style == crate::topbar::layout::PaletteButtonStyle::InMore =>
            {
                ChromeFocusTarget::More
            }
            ChromeFocusTarget::Input if !layout.titlebar.show_input_in_bar => {
                ChromeFocusTarget::More
            }
            ChromeFocusTarget::Scaling if !layout.titlebar.show_scale_in_bar => {
                ChromeFocusTarget::More
            }
            ChromeFocusTarget::Mode(_) if layout.titlebar.mode_as_dropdown => {
                ChromeFocusTarget::ModeDropdown
            }
            ChromeFocusTarget::ModeDropdown if !layout.titlebar.mode_as_dropdown => {
                let mode = self
                    .active_session
                    .as_ref()
                    .map(|s| s.get_info().control_mode)
                    .unwrap_or(ControlMode::Human);
                ChromeFocusTarget::Mode(mode)
            }
            ChromeFocusTarget::Panel(p) if !layout.session_row.visible_panels.contains(&p) => {
                ChromeFocusTarget::More
            }
            ChromeFocusTarget::SessionTab(ref sid)
                if !layout
                    .session_row
                    .visible_tabs
                    .iter()
                    .any(|t| t.session_id == *sid) =>
            {
                if !layout.session_row.hidden_session_ids.is_empty() {
                    ChromeFocusTarget::OverflowPicker
                } else {
                    ChromeFocusTarget::HomeTab
                }
            }
            other => other,
        }
    }

    pub fn move_chrome_focus_group(
        &mut self,
        reverse: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ref layout) = self.last_chrome_layout else {
            return;
        };
        let on_session = self.active_session.is_some();
        let mut stops: Vec<ChromeFocusTarget> = vec![ChromeFocusTarget::Brand];
        if on_session {
            stops.push(ChromeFocusTarget::ConnectionStatus);
            if layout.titlebar.mode_as_dropdown {
                stops.push(ChromeFocusTarget::ModeDropdown);
            } else {
                let mode = self
                    .active_session
                    .as_ref()
                    .map(|s| s.get_info().control_mode)
                    .unwrap_or(ControlMode::Human);
                stops.push(ChromeFocusTarget::Mode(mode));
            }
            if layout.titlebar.takeover_style != crate::topbar::TakeoverDisplayStyle::Hidden {
                stops.push(ChromeFocusTarget::TakeOver);
            }
            if layout.titlebar.recording_style != crate::topbar::RecordingDisplayStyle::Hidden {
                stops.push(ChromeFocusTarget::Recording);
            }
            if layout.titlebar.show_input_in_bar {
                stops.push(ChromeFocusTarget::Input);
            }
            if layout.titlebar.show_scale_in_bar {
                stops.push(ChromeFocusTarget::Scaling);
            }
            stops.push(ChromeFocusTarget::More);
        } else if !layout.titlebar.show_help_in_bar
            || layout.titlebar.palette_style == crate::topbar::layout::PaletteButtonStyle::InMore
        {
            stops.push(ChromeFocusTarget::More);
        }
        if layout.titlebar.palette_style != crate::topbar::layout::PaletteButtonStyle::InMore {
            stops.push(ChromeFocusTarget::CommandPalette);
        }
        if layout.titlebar.show_help_in_bar {
            stops.push(ChromeFocusTarget::Help);
        }
        stops.push(ChromeFocusTarget::HomeTab);
        if let Some(first_tab) = layout.session_row.visible_tabs.first() {
            stops.push(ChromeFocusTarget::SessionTab(first_tab.session_id.clone()));
        }
        if !layout.session_row.hidden_session_ids.is_empty() {
            stops.push(ChromeFocusTarget::OverflowPicker);
        }
        stops.push(ChromeFocusTarget::NewSession);
        for &p in &layout.session_row.visible_panels {
            stops.push(ChromeFocusTarget::Panel(p));
        }
        if stops.is_empty() {
            return;
        }
        let cur_idx = self
            .chrome_focus_target
            .as_ref()
            .and_then(|cur| stops.iter().position(|s| s == cur));
        let next_idx = match cur_idx {
            Some(i) if reverse => (i + stops.len() - 1) % stops.len(),
            Some(i) => (i + 1) % stops.len(),
            None if reverse => stops.len() - 1,
            None => 0,
        };
        self.chrome_focus_target = Some(stops[next_idx].clone());
        cx.notify();
    }

    pub fn move_chrome_focus_within_group(
        &mut self,
        delta: isize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ref cur) = self.chrome_focus_target else {
            return;
        };
        match cur {
            ChromeFocusTarget::Mode(mode) => {
                let modes = [
                    ControlMode::Human,
                    ControlMode::Copilot,
                    ControlMode::Autonomous,
                    ControlMode::Watch,
                ];
                if let Some(pos) = modes.iter().position(|m| m == mode) {
                    let next = (pos as isize + delta).rem_euclid(modes.len() as isize) as usize;
                    self.chrome_focus_target = Some(ChromeFocusTarget::Mode(modes[next]));
                    cx.notify();
                }
            }
            ChromeFocusTarget::HomeTab
            | ChromeFocusTarget::SessionTab(_)
            | ChromeFocusTarget::OverflowPicker
            | ChromeFocusTarget::NewSession => {
                let Some(ref layout) = self.last_chrome_layout else {
                    return;
                };
                let mut tab_items = vec![ChromeFocusTarget::HomeTab];
                for t in &layout.session_row.visible_tabs {
                    tab_items.push(ChromeFocusTarget::SessionTab(t.session_id.clone()));
                }
                if !layout.session_row.hidden_session_ids.is_empty() {
                    tab_items.push(ChromeFocusTarget::OverflowPicker);
                }
                tab_items.push(ChromeFocusTarget::NewSession);
                if let Some(pos) = tab_items.iter().position(|item| item == cur) {
                    let next =
                        (pos as isize + delta).rem_euclid(tab_items.len() as isize) as usize;
                    self.chrome_focus_target = Some(tab_items[next].clone());
                    cx.notify();
                }
            }
            ChromeFocusTarget::Panel(p) => {
                let Some(ref layout) = self.last_chrome_layout else {
                    return;
                };
                let panels = &layout.session_row.visible_panels;
                if let Some(pos) = panels.iter().position(|item| item == p) {
                    let next = (pos as isize + delta).rem_euclid(panels.len() as isize) as usize;
                    self.chrome_focus_target = Some(ChromeFocusTarget::Panel(panels[next]));
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    pub fn activate_focused_chrome_target(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.chrome_focus_target.clone() else {
            return;
        };
        let active_sid = self.active_session_id.clone();
        match target {
            ChromeFocusTarget::Brand | ChromeFocusTarget::HomeTab => {
                if self.active_session.is_some() {
                    self.detach_session(window, cx);
                }
            }
            ChromeFocusTarget::ConnectionStatus => {
                self.toggle_chrome_popover(
                    ActiveChromePopover::ConnectionDiagnostics,
                    Some(44.0),
                    Some(ChromeFocusTarget::ConnectionStatus),
                    window,
                    cx,
                );
            }
            ChromeFocusTarget::Mode(mode) => {
                crate::topbar::commands::dispatch_command(
                    self,
                    crate::topbar::commands::ChromeCommandId::SetControlMode(mode),
                    active_sid.as_deref(),
                    window,
                    cx,
                );
            }
            ChromeFocusTarget::ModeDropdown => {
                self.toggle_chrome_popover(
                    ActiveChromePopover::ModeMenu,
                    Some(220.0),
                    Some(ChromeFocusTarget::ModeDropdown),
                    window,
                    cx,
                );
            }
            ChromeFocusTarget::TakeOver => {
                if let Some(sid) = active_sid {
                    self.take_over_session(&sid, cx);
                }
            }
            ChromeFocusTarget::Recording => {
                self.toggle_chrome_popover(
                    ActiveChromePopover::RecordingControls,
                    Some(420.0),
                    Some(ChromeFocusTarget::Recording),
                    window,
                    cx,
                );
            }
            ChromeFocusTarget::Input => {
                self.toggle_chrome_popover(
                    ActiveChromePopover::InputMenu,
                    None,
                    Some(ChromeFocusTarget::Input),
                    window,
                    cx,
                );
            }
            ChromeFocusTarget::Scaling => {
                self.toggle_chrome_popover(
                    ActiveChromePopover::ScalingMenu,
                    None,
                    Some(ChromeFocusTarget::Scaling),
                    window,
                    cx,
                );
            }
            ChromeFocusTarget::More => {
                self.toggle_chrome_popover(
                    ActiveChromePopover::MoreMenu,
                    None,
                    Some(ChromeFocusTarget::More),
                    window,
                    cx,
                );
            }
            ChromeFocusTarget::CommandPalette => {
                self.toggle_command_palette(window, cx);
            }
            ChromeFocusTarget::Help => {
                self.toggle_chrome_popover(
                    ActiveChromePopover::Help,
                    None,
                    Some(ChromeFocusTarget::Help),
                    window,
                    cx,
                );
            }
            ChromeFocusTarget::SessionTab(sid) => {
                self.close_topbar_popovers();
                if self.active_session_id.as_deref() != Some(sid.as_str())
                    && let Some(s) = SESSION_MANAGER.get_session(&sid)
                {
                    self.attach_session(s, window, cx);
                }
            }
            ChromeFocusTarget::OverflowPicker => {
                self.toggle_chrome_popover(
                    ActiveChromePopover::SessionOverflowPicker,
                    Some(180.0),
                    Some(ChromeFocusTarget::OverflowPicker),
                    window,
                    cx,
                );
            }
            ChromeFocusTarget::NewSession => {
                self.toggle_chrome_popover(
                    ActiveChromePopover::NewSessionPicker,
                    Some(220.0),
                    Some(ChromeFocusTarget::NewSession),
                    window,
                    cx,
                );
            }
            ChromeFocusTarget::Panel(panel) => {
                let cmd = match panel {
                    crate::topbar::PanelItemKind::Audio => {
                        crate::topbar::commands::ChromeCommandId::ToggleAudioMute
                    }
                    crate::topbar::PanelItemKind::Chat => {
                        crate::topbar::commands::ChromeCommandId::ToggleSupportChat
                    }
                    crate::topbar::PanelItemKind::Shell => {
                        crate::topbar::commands::ChromeCommandId::ToggleRemoteShell
                    }
                    crate::topbar::PanelItemKind::Files => {
                        crate::topbar::commands::ChromeCommandId::ToggleFileBrowser
                    }
                    crate::topbar::PanelItemKind::Agent => {
                        crate::topbar::commands::ChromeCommandId::ToggleAgentSidebar
                    }
                    crate::topbar::PanelItemKind::Fullscreen => {
                        crate::topbar::commands::ChromeCommandId::ToggleFullscreen
                    }
                };
                crate::topbar::commands::dispatch_command(
                    self,
                    cmd,
                    active_sid.as_deref(),
                    window,
                    cx,
                );
            }
        }
    }

    pub fn open_context_menu_for_focused_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(ChromeFocusTarget::SessionTab(sid)) = self.chrome_focus_target.clone() {
            self.open_chrome_popover(
                ActiveChromePopover::TabContextMenu {
                    session_id: sid.clone(),
                },
                Some(120.0),
                Some(ChromeFocusTarget::SessionTab(sid)),
                window,
                cx,
            );
            return true;
        }
        false
    }

    pub fn move_popover_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if matches!(
            self.active_chrome_popover,
            Some(ActiveChromePopover::LanguagePicker)
        ) {
            let allow_pseudo = versyxdesk_core::i18n::is_pseudo_locale_allowed();
            let options = crate::language_picker::language_picker_options(
                versyxdesk_core::i18n::is_dev_locale_preview_enabled(),
                allow_pseudo,
            );
            if options.is_empty() {
                return;
            }
            let len = options.len() as isize;
            let next = (self.popover_selected_idx as isize + delta).rem_euclid(len) as usize;
            self.popover_selected_idx = next;
            crate::language_picker::scroll_language_picker_into_view(
                &self.language_picker_scroll,
                next,
                options.len(),
                allow_pseudo,
            );
            cx.notify();
            return;
        }
        let cmds = crate::topbar::popovers::active_popover_commands(
            self,
            self.last_chrome_layout.as_ref(),
        );
        if cmds.is_empty() {
            return;
        }
        let len = cmds.len() as isize;
        let next = (self.popover_selected_idx as isize + delta).rem_euclid(len) as usize;
        self.popover_selected_idx = next;
        cx.notify();
    }

    pub fn activate_selected_popover_item(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(
            self.active_chrome_popover,
            Some(ActiveChromePopover::LanguagePicker)
        ) {
            let options = crate::language_picker::language_picker_options(
                versyxdesk_core::i18n::is_dev_locale_preview_enabled(),
                versyxdesk_core::i18n::is_pseudo_locale_allowed(),
            );
            let Some(&pref) = options.get(self.popover_selected_idx) else {
                return false;
            };
            self.set_language_preference(pref, window, cx);
            return true;
        }
        let cmds = crate::topbar::popovers::active_popover_commands(
            self,
            self.last_chrome_layout.as_ref(),
        );
        let Some(&cmd) = cmds.get(self.popover_selected_idx) else {
            return false;
        };
        let sid = self.active_session_id.clone();
        crate::topbar::commands::dispatch_command(self, cmd, sid.as_deref(), window, cx);
        true
    }

    /// Invokes the first matching item when pressing Enter inside the searchable Session Overflow
    /// Picker or New Session Connection Picker.
    pub fn activate_first_picker_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_chrome_popover.as_ref() {
            Some(ActiveChromePopover::SessionOverflowPicker) => {
                let query = self
                    .session_picker_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_lowercase();
                let target_sid = self
                    .sessions
                    .iter()
                    .find(|s| {
                        query.is_empty()
                            || s.host_name.to_lowercase().contains(&query)
                            || s.id.to_lowercase().contains(&query)
                    })
                    .map(|s| s.id.clone());
                if let Some(sid) = target_sid {
                    self.close_topbar_popovers();
                    if let Some(s) = SESSION_MANAGER.get_session(&sid) {
                        self.attach_session(s, window, cx);
                    }
                }
            }
            Some(ActiveChromePopover::NewSessionPicker) => {
                let query = self
                    .new_session_picker_input
                    .read(cx)
                    .value()
                    .trim()
                    .to_lowercase();
                let show_sandbox = self.is_sandbox_enabled();
                let target_hid = self
                    .hosts
                    .iter()
                    .find(|h| {
                        (h.protocol != HostProtocol::Sandbox || show_sandbox)
                            && (query.is_empty()
                                || h.name.to_lowercase().contains(&query)
                                || h.hostname.to_lowercase().contains(&query))
                    })
                    .map(|h| h.id.clone());
                if let Some(hid) = target_hid {
                    self.close_topbar_popovers();
                    self.launch_new_session_for_host(&hid, window, cx);
                }
            }
            _ => {}
        }
    }

    pub fn is_sandbox_enabled(&self) -> bool {
        self.sanitized_config.ui.show_sandbox
            && self
                .hosts
                .iter()
                .any(|h| h.protocol == HostProtocol::Sandbox)
    }

    pub fn toggle_sandbox_visibility(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = !self.is_sandbox_enabled();
        self.sanitized_config.ui = CONFIG_STORE.set_show_sandbox(next);
        if next {
            self.hosts = CONFIG_STORE.list_public_hosts();
        }
        self.close_topbar_popovers();
        self.restore_viewport_focus_if_unblocked(window, cx);
        let has_live_sandbox_session = self
            .active_session
            .as_ref()
            .is_some_and(|s| s.host.protocol == HostProtocol::Sandbox)
            || self
                .sessions
                .iter()
                .any(|s| s.protocol == HostProtocol::Sandbox);
        self.show_toast(
            if next {
                "Windows Sandbox shown in Mission Control"
            } else if has_live_sandbox_session {
                "Windows Sandbox hidden from Mission Control (active session stays open until ended)"
            } else {
                "Windows Sandbox hidden — show anytime from the Help menu"
            },
            "info",
            cx,
        );
        cx.notify();
    }

    pub fn grid_rgb(&self) -> (u8, u8, u8) {
        hsv_to_rgb(self.grid_hue, self.grid_sat, self.grid_val)
    }

    pub fn sync_grid_color_inputs(
        &mut self,
        update_hex: bool,
        update_channels: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (r, g, b) = self.grid_rgb();
        if update_hex {
            let hex = format_hex(r, g, b);
            self.grid_last_synced_hex = hex.clone();
            if self.grid_hex_input.read(cx).value().as_ref() != hex {
                self.grid_hex_input
                    .update(cx, |st, cx| st.set_value(hex, window, cx));
            }
        }
        if update_channels {
            let (c1, c2, c3) = match self.grid_color_mode {
                ColorInputMode::Rgb => (r.to_string(), g.to_string(), b.to_string()),
                ColorInputMode::Hsv => (
                    (self.grid_hue.rem_euclid(360.0).round() as u32).to_string(),
                    ((self.grid_sat.clamp(0.0, 1.0) * 100.0).round() as u32).to_string(),
                    ((self.grid_val.clamp(0.0, 1.0) * 100.0).round() as u32).to_string(),
                ),
            };
            self.grid_last_synced_channels = [c1.clone(), c2.clone(), c3.clone()];
            if self.grid_ch1_input.read(cx).value().as_ref() != c1 {
                self.grid_ch1_input
                    .update(cx, |st, cx| st.set_value(c1, window, cx));
            }
            if self.grid_ch2_input.read(cx).value().as_ref() != c2 {
                self.grid_ch2_input
                    .update(cx, |st, cx| st.set_value(c2, window, cx));
            }
            if self.grid_ch3_input.read(cx).value().as_ref() != c3 {
                self.grid_ch3_input
                    .update(cx, |st, cx| st.set_value(c3, window, cx));
            }
        }
    }

    pub fn set_grid_rgb(
        &mut self,
        r: u8,
        g: u8,
        b: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (h, s, v) = rgb_to_hsv(r, g, b, self.grid_hue, self.grid_sat);
        self.grid_hue = h;
        self.grid_sat = s;
        self.grid_val = v;
        self.sync_grid_color_inputs(true, true, window, cx);
        cx.notify();
    }

    pub fn set_grid_color_mode(
        &mut self,
        mode: ColorInputMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.grid_color_mode = mode;
        self.grid_mode_dropdown_open = false;
        self.sync_grid_color_inputs(false, true, window, cx);
        cx.notify();
    }

    pub fn update_grid_from_spectrum_point(
        &mut self,
        pos: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = self.grid_spectrum_bounds.get() else {
            return;
        };
        let (u, v) = normalized_point_in_bounds(pos, bounds);
        self.grid_hue = (u * 360.0).clamp(0.0, 359.99);
        self.grid_sat = (1.0 - v).clamp(0.0, 1.0);
        // If brightness was previously dragged to pure black, keep it visible only when user picks a color?
        // No: preserve exact Windows 11 picker behavior (brightness slider stays independent!).
        self.sync_grid_color_inputs(true, true, window, cx);
        cx.notify();
    }

    pub fn update_grid_from_slider_point(
        &mut self,
        pos: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = self.grid_slider_bounds.get() else {
            return;
        };
        let (_u, v) = normalized_point_in_bounds(pos, bounds);
        self.grid_val = (1.0 - v).clamp(0.0, 1.0);
        self.sync_grid_color_inputs(true, true, window, cx);
        cx.notify();
    }

    fn on_grid_hex_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.grid_hex_input.read(cx).value().to_string();
        if raw == self.grid_last_synced_hex {
            return;
        }
        self.grid_last_synced_hex = raw.clone();
        if let Some((r, g, b)) = parse_hex_color(&raw) {
            let (h, s, v) = rgb_to_hsv(r, g, b, self.grid_hue, self.grid_sat);
            self.grid_hue = h;
            self.grid_sat = s;
            self.grid_val = v;
            self.sync_grid_color_inputs(false, true, window, cx);
            cx.notify();
        }
    }

    fn on_grid_channels_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s1 = self.grid_ch1_input.read(cx).value().trim().to_string();
        let s2 = self.grid_ch2_input.read(cx).value().trim().to_string();
        let s3 = self.grid_ch3_input.read(cx).value().trim().to_string();
        let current = [s1, s2, s3];
        if current == self.grid_last_synced_channels {
            return;
        }
        self.grid_last_synced_channels = current.clone();

        match self.grid_color_mode {
            ColorInputMode::Rgb => {
                let (Ok(r), Ok(g), Ok(b)) = (
                    current[0].parse::<u16>(),
                    current[1].parse::<u16>(),
                    current[2].parse::<u16>(),
                ) else {
                    return;
                };
                let (r, g, b) = (r.min(255) as u8, g.min(255) as u8, b.min(255) as u8);
                let (h, s, v) = rgb_to_hsv(r, g, b, self.grid_hue, self.grid_sat);
                self.grid_hue = h;
                self.grid_sat = s;
                self.grid_val = v;
                self.sync_grid_color_inputs(true, false, window, cx);
                cx.notify();
            }
            ColorInputMode::Hsv => {
                let (Ok(h), Ok(s), Ok(v)) = (
                    current[0].parse::<f32>(),
                    current[1].parse::<f32>(),
                    current[2].parse::<f32>(),
                ) else {
                    return;
                };
                self.grid_hue = h.clamp(0.0, 360.0).rem_euclid(360.0);
                self.grid_sat = (s.clamp(0.0, 100.0)) / 100.0;
                self.grid_val = (v.clamp(0.0, 100.0)) / 100.0;
                self.sync_grid_color_inputs(true, false, window, cx);
                cx.notify();
            }
        }
    }

    pub fn physical_key_id(keystroke: &gpui::Keystroke, sym: Option<u32>) -> PhysicalKeyId {
        if let Some(ks) = sym
            && let Some((ext, code)) = keysym_to_rdp_scancode(ks)
        {
            return PhysicalKeyId::Scancode(ext, code);
        }
        PhysicalKeyId::Named(keystroke.key.to_lowercase())
    }

    pub fn handle_viewport_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key.eq_ignore_ascii_case("escape")
            && self.handle_global_escape(window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if (event.keystroke.key.eq_ignore_ascii_case("enter")
            || event.keystroke.key.eq_ignore_ascii_case("return"))
            && !event.keystroke.modifiers.control
            && !event.keystroke.modifiers.alt
            && !event.keystroke.modifiers.platform
            && !self.has_blocking_modal_or_popover()
            && !self.support_chat_focus.contains_focused(window, cx)
            && self
                .viewport_draw
                .as_ref()
                .is_some_and(|d| d.draft_rect.is_some() && d.drag_start.is_none())
        {
            self.suppress_enter_keyup();
            self.commit_viewport_draw(window, cx);
            cx.stop_propagation();
            return;
        }
        if self.has_active_overlay() || !self.viewport_focus.is_focused(window) {
            return;
        }

        let Some(ref s) = self.active_session else {
            return;
        };
        let key_lower = event.keystroke.key.to_ascii_lowercase();
        self.suppressed_keyups.remove(&key_lower);
        if let Some(sym) = keystroke_to_x11_keysym(&event.keystroke, self.prev_capslock) {
            let phys = Self::physical_key_id(&event.keystroke, Some(sym));
            if let Some(prev_sym) = self.pressed_keys.insert(phys, sym)
                && prev_sym != sym
            {
                s.send_human_key(false, prev_sym);
            }
            s.send_human_key(true, sym);
            if self.held_modifier_syms.contains(&keysym::WIN)
                || self.held_modifier_syms.contains(&keysym::SUPER_RIGHT)
            {
                self.grabbed_win_combo_used = true;
            }
            self.record_human_key_down(event, cx);
        }
        // Prevent Windows DefWindowProcW from intercepting Alt+F4 / Alt+Space locally!
        cx.stop_propagation();
    }

    pub fn handle_viewport_key_up(
        &mut self,
        event: &KeyUpEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let key_lower = event.keystroke.key.to_ascii_lowercase();
        if key_lower == "f11" {
            self.f11_key_held = false;
        }
        if self.suppressed_keyups.remove(&key_lower) {
            cx.stop_propagation();
            return;
        }
        if self.has_active_overlay() || !self.viewport_focus.is_focused(window) {
            return;
        }
        let Some(ref s) = self.active_session else {
            return;
        };
        let fallback_sym = keystroke_to_x11_keysym(&event.keystroke, self.prev_capslock);
        let phys = Self::physical_key_id(&event.keystroke, fallback_sym);
        let sym = self
            .pressed_keys
            .remove(&phys)
            .or_else(|| {
                self.pressed_keys
                    .remove(&PhysicalKeyId::Named(event.keystroke.key.to_lowercase()))
            })
            .or(fallback_sym);
        if let Some(sym) = sym {
            s.send_human_key(false, sym);
        }
        cx.stop_propagation();
    }

    pub fn handle_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let next = event.modifiers;
        let next_caps = event.capslock.on;
        if self.has_active_overlay() || !self.viewport_focus.is_focused(window) {
            self.prev_mods = next;
            self.prev_capslock = next_caps;
            return;
        }
        let checks = [
            (self.prev_mods.control, next.control, keysym::CTRL),
            (self.prev_mods.alt, next.alt, keysym::ALT),
            (self.prev_mods.shift, next.shift, keysym::SHIFT),
            (self.prev_mods.platform, next.platform, keysym::WIN),
        ];
        if let Some(ref s) = self.active_session {
            for (was, is_now, sym) in checks {
                if was != is_now {
                    if is_now {
                        s.send_human_key(true, sym);
                        self.held_modifier_syms.insert(sym);
                    } else if self.held_modifier_syms.remove(&sym) {
                        s.send_human_key(false, sym);
                    }
                }
            }
            if next_caps != self.prev_capslock {
                s.send_human_key(true, keysym::CAPS_LOCK);
                s.send_human_key(false, keysym::CAPS_LOCK);
            }
            cx.stop_propagation();
        }
        self.prev_mods = next;
        self.prev_capslock = next_caps;
    }

    pub fn release_held_modifiers(&mut self, cx: &mut Context<Self>) {
        self.release_held_modifiers_inner(true, cx);
    }

    fn release_held_modifiers_preserving_prev_mods(&mut self, cx: &mut Context<Self>) {
        self.release_held_modifiers_inner(false, cx);
    }

    fn release_held_modifiers_inner(&mut self, reset_prev_mods: bool, cx: &mut Context<Self>) {
        if let Some(ref s) = self.active_session {
            for (_, sym) in self.pressed_keys.drain() {
                s.send_human_key(false, sym);
            }
            for sym in self.grabbed_pressed_keys.drain() {
                s.send_human_key(false, sym);
            }
            for &sym in &self.held_modifier_syms {
                s.send_human_key(false, sym);
            }
            if self.pressed_mouse_mask != 0 {
                let (rx, ry) = self.hover_coords.unwrap_or((0, 0));
                if let Some(mon_idx) = self.hovered_monitor_index {
                    s.send_human_mouse_on_monitor(mon_idx, rx, ry, 0);
                } else {
                    s.send_human_mouse(rx, ry, 0);
                }
                self.pressed_mouse_mask = 0;
            }
        } else {
            self.pressed_keys.clear();
            self.grabbed_pressed_keys.clear();
            self.pressed_mouse_mask = 0;
        }
        self.held_modifier_syms.clear();
        self.grabbed_win_combo_used = false;
        if let Some(ref mut rec) = self.playbook_recording {
            rec.recorder.cancel_pending_mouse_press();
        }
        if reset_prev_mods {
            self.prev_mods = Modifiers::default();
        }
        cx.notify();
    }

    pub fn mouse_button_bit(btn: MouseButton) -> u8 {
        match btn {
            MouseButton::Left => 1,
            MouseButton::Middle => 2,
            MouseButton::Right => 4,
            MouseButton::Navigate(_) => 0,
        }
    }

    fn reconcile_remote_update_completion(&mut self, session: &SessionInfo) -> Option<String> {
        let sid = session.id.as_str();
        if !self.pending_remote_updates.contains_key(sid) {
            return None;
        }
        if !session.connected || session.reconnect.is_some() {
            return None;
        }
        let prev_ver = self.pending_remote_updates.get(sid).cloned().flatten();
        let upgraded_ver = session.host_version.as_deref().and_then(|next_v| {
            let new_sv = SemVer::parse(next_v)?;
            let is_newer = match prev_ver.as_deref().and_then(SemVer::parse) {
                Some(old_sv) => new_sv > old_sv,
                None => true,
            };
            is_newer.then(|| new_sv.to_string())
        });
        if let Some(new_ver) = upgraded_ver {
            self.pending_remote_updates.remove(sid);
            self.dismissed_remote_update_status.remove(sid);
            return Some(new_ver);
        }
        // If the host reconnected cleanly with `remote_update == None` on the same/older version
        // (e.g., rollback or manual reconnect), clear pending state so it never lingers.
        if session.remote_update.is_none() && self.was_reconnecting {
            self.pending_remote_updates.remove(sid);
        }
        None
    }

    pub fn trigger_remote_host_update(
        &mut self,
        target_version: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows host first", "warning", cx);
            return;
        };
        let info = sess.get_info();
        if info
            .remote_update
            .as_ref()
            .is_some_and(|u| u.phase.is_in_progress())
        {
            return;
        }
        match sess.trigger_remote_host_update(target_version) {
            Ok(_) => {
                self.pending_remote_updates
                    .insert(sess.id.clone(), info.host_version);
                self.dismissed_remote_update_status.remove(&sess.id);
                self.refresh_all_snapshots(cx);
            }
            Err(err) => {
                self.show_toast(err.to_string(), "warning", cx);
            }
        }
    }

    pub fn dismiss_remote_host_update_status(&mut self, cx: &mut Context<Self>) {
        let Some(ref sid) = self.active_session_id else {
            return;
        };
        if let Some(status) = self
            .sessions
            .iter()
            .find(|s| &s.id == sid)
            .and_then(|s| s.remote_update.as_deref())
            .cloned()
        {
            self.dismissed_remote_update_status
                .insert(sid.clone(), status);
            cx.notify();
        }
    }

    pub fn cancel_host_discovery(&mut self) {
        self.host_discovery_gen = self.host_discovery_gen.wrapping_add(1);
        if let Some(abort) = self.host_discovery_abort.take() {
            abort.abort();
        }
        self.host_discovery_scanning = false;
    }

    fn cancel_ssh_host_key_probe(&mut self) {
        self.host_modal_ssh_probe_gen = self.host_modal_ssh_probe_gen.wrapping_add(1);
        if let Some(abort) = self.host_modal_ssh_probe_abort.take() {
            abort.abort();
        }
        self.host_modal_ssh_probing = false;
    }

    pub fn browse_rdp_shared_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let expected_gen = self.host_modal_open_gen;
        let prompt_rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select RDP Shared Folder".into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            let Ok(Ok(Some(paths))) = prompt_rx.await else {
                return;
            };
            let Some(first) = paths.into_iter().next() else {
                return;
            };
            let path_str = first.to_string_lossy().to_string();
            let _ = weak.update_in(cx, |this, window, cx| {
                if !this.host_modal_open
                    || this.host_modal_open_gen != expected_gen
                    || this.host_modal_protocol != HostProtocol::Rdp
                {
                    return;
                }
                this.host_modal_error = None;
                this.host_modal_inputs
                    .rdp_shared_dir
                    .update(cx, |s, cx| s.set_value(path_str, window, cx));
                cx.notify();
            });
        })
        .detach();
    }

    /// Requests a live Direct RDP multi-monitor layout transition (`MS-RDPEDISP`) without reconnecting.
    pub fn set_active_rdp_monitor_layout(
        &mut self,
        preset: RdpMonitorLayoutPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        if sess.set_rdp_monitor_layout(preset) {
            self.rdp_monitor_layout_by_session
                .insert(sess.id.clone(), preset);
            self.close_topbar_popovers();
            self.restore_viewport_focus_if_unblocked(window, cx);
            let label = match preset {
                RdpMonitorLayoutPreset::Single => "Single",
                RdpMonitorLayoutPreset::MatchLocal => "Match Local",
                RdpMonitorLayoutPreset::Dual1080p => "Dual 1080p",
                RdpMonitorLayoutPreset::Dual1440p => "Dual 1440p",
            };
            self.show_toast(
                format!("Requested {label} RDP layout (requires server Display Control)…"),
                "info",
                cx,
            );
        } else {
            self.show_toast(
                "RDP multi-monitor layout change requires an active Direct RDP session",
                "warning",
                cx,
            );
        }
    }

    /// Opens the active Direct RDP session's local shared folder (`\\tsclient\VersyxDesk`) in
    /// Windows Explorer on a background thread (`CREATE_NO_WINDOW`).
    pub fn open_active_rdp_shared_folder(&mut self, cx: &mut Context<Self>) {
        let Some(ref sess) = self.active_session else {
            return;
        };
        let info = sess.get_info();
        if !info.rdp_drive_enabled {
            self.show_toast("RDP Shared Drive is not active on this session", "warning", cx);
            return;
        }
        let Some(dir) = info.rdp_shared_dir.filter(|s| !s.trim().is_empty()) else {
            self.show_toast("RDP shared folder path is unavailable", "warning", cx);
            return;
        };
        self.open_local_path_in_explorer(std::path::PathBuf::from(dir), false, cx);
    }

    pub fn browse_ssh_private_key_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt_rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select SSH Private Key".into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            let Ok(Ok(Some(paths))) = prompt_rx.await else {
                return;
            };
            let Some(first) = paths.into_iter().next() else {
                return;
            };
            let path_str = first.to_string_lossy().to_string();
            let _ = weak.update_in(cx, |this, window, cx| {
                this.host_modal_inputs
                    .ssh_key_path
                    .update(cx, |s, cx| s.set_value(path_str, window, cx));
                cx.notify();
            });
        })
        .detach();
    }

    pub fn probe_and_pin_ssh_host_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let jump_host = self
            .host_modal_inputs
            .ssh_jump_host
            .read(cx)
            .value()
            .trim()
            .to_string();
        if jump_host.is_empty() {
            self.host_modal_ssh_probe_status = Some((
                false,
                "Enter the SSH Jump Host address before probing.".into(),
            ));
            cx.notify();
            return;
        }
        let port_raw = self
            .host_modal_inputs
            .ssh_jump_port
            .read(cx)
            .value()
            .trim()
            .to_string();
        let jump_port = if port_raw.is_empty() {
            22u16
        } else {
            match port_raw.parse::<u16>() {
                Ok(p) if p > 0 => p,
                _ => {
                    self.host_modal_ssh_probe_status =
                        Some((false, "SSH port must be between 1 and 65535.".into()));
                    cx.notify();
                    return;
                }
            }
        };

        self.cancel_ssh_host_key_probe();
        let probe_gen = self.host_modal_ssh_probe_gen;
        self.host_modal_ssh_probing = true;
        self.host_modal_ssh_probe_status = None;
        let rt = self.tokio_rt.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let jh = rt.spawn(async move {
            let res = probe_ssh_host_key(&jump_host, jump_port, Duration::from_secs(5)).await;
            let _ = tx.send(res);
        });
        self.host_modal_ssh_probe_abort = Some(jh.abort_handle());
        cx.notify();

        cx.spawn_in(window, async move |weak, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = weak.update_in(cx, |this, window, cx| {
                if !this.host_modal_open || this.host_modal_ssh_probe_gen != probe_gen {
                    return;
                }
                this.host_modal_ssh_probing = false;
                this.host_modal_ssh_probe_abort = None;
                match res {
                    Ok(probe) => {
                        let fp = probe.fingerprint_sha256.clone();
                        this.host_modal_inputs
                            .ssh_pinned_host_key
                            .update(cx, |s, cx| s.set_value(fp.clone(), window, cx));
                        this.host_modal_ssh_probe_status = Some((
                            true,
                            format!("Pinned {} ({fp})", probe.algorithm),
                        ));
                    }
                    Err(err) => {
                        this.host_modal_ssh_probe_status = Some((false, err));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reset_and_close_host_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host_modal_open = false;
        self.host_modal_open_gen = self.host_modal_open_gen.wrapping_add(1);
        self.host_modal_orig_hostname = None;
        self.host_modal_require_new_password = false;
        self.host_modal_error = None;
        self.host_modal_pairing_error = None;
        self.host_modal_pinned_cert = None;
        self.host_modal_transport_mode = NativeTransportMode::Auto;
        self.host_modal_rdp_monitor_layout = RdpMonitorLayoutPreset::Single;
        self.host_modal_rdp_drive_redirection = false;
        self.host_modal_rdp_drive_read_only = false;
        self.host_modal_ssh_expanded = false;
        self.host_modal_ssh_enabled = false;
        self.host_modal_ssh_auth_method = SshAuthMethod::PrivateKey;
        self.host_modal_ssh_use_known_hosts = true;
        self.host_modal_ssh_has_saved_password = false;
        self.host_modal_ssh_orig_jump_host = None;
        self.host_modal_ssh_probe_status = None;
        self.cancel_ssh_host_key_probe();
        self.discovered_hosts.clear();
        self.host_discovery_completed = false;
        self.cancel_host_discovery();
        // Scrub any unapplied plaintext pairing token or typed secrets from InputStates on close.
        self.host_modal_inputs
            .pairing_uri
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        self.host_modal_inputs
            .password
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        self.host_modal_inputs
            .mac_address
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        self.host_modal_inputs
            .wol_broadcast
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        self.host_modal_inputs
            .ssh_key_passphrase
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        self.host_modal_inputs
            .ssh_password
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        self.host_modal_inputs
            .rdp_shared_dir
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
    }

    pub fn close_host_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_and_close_host_modal(window, cx);
        self.restore_viewport_focus_if_unblocked(window, cx);
        cx.notify();
    }

    pub fn apply_pairing_uri_str(
        &mut self,
        raw: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.host_modal_pairing_error =
                Some("Paste a versyxdesk://pair?... link from VersyxDesk Host.".into());
            cx.notify();
            return;
        }
        match parse_pairing_uri(trimmed) {
            Ok(parsed) => {
                let prev_hostname = self
                    .host_modal_inputs
                    .hostname
                    .read(cx)
                    .value()
                    .trim()
                    .to_string();
                let prev_name = self
                    .host_modal_inputs
                    .name
                    .read(cx)
                    .value()
                    .trim()
                    .to_string();
                let switching_host = !prev_hostname.eq_ignore_ascii_case(&parsed.host);

                self.host_modal_pairing_error = None;
                self.host_modal_error = None;
                self.host_modal_protocol = HostProtocol::Native;
                if self.host_modal_edit_id.is_none() {
                    self.host_modal_audio = true;
                }
                let display_name = parsed
                    .name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        if !prev_name.is_empty() {
                            prev_name
                        } else {
                            parsed.host.clone()
                        }
                    });
                let set = |ent: &Entity<InputState>, v: String, w: &mut Window, cx: &mut Context<Self>| {
                    ent.update(cx, |s, cx| s.set_value(v, w, cx));
                };
                set(&self.host_modal_inputs.name, display_name, window, cx);
                set(&self.host_modal_inputs.hostname, parsed.host, window, cx);
                set(
                    &self.host_modal_inputs.port,
                    parsed.port.to_string(),
                    window,
                    cx,
                );
                let has_token = if let Some(tok) = parsed.token {
                    set(&self.host_modal_inputs.password, tok, window, cx);
                    self.host_modal_require_new_password = false;
                    true
                } else {
                    // Never allow a previously pasted/typed or saved token from Host A to linger
                    // onto a tokenless pairing link for Host B (or a new host).
                    if self.host_modal_edit_id.is_none() || switching_host {
                        set(&self.host_modal_inputs.password, String::new(), window, cx);
                    }
                    if self.host_modal_edit_id.is_some() && switching_host {
                        self.host_modal_require_new_password = true;
                    }
                    false
                };
                if switching_host {
                    set(&self.host_modal_inputs.mac_address, String::new(), window, cx);
                    set(
                        &self.host_modal_inputs.wol_broadcast,
                        String::new(),
                        window,
                        cx,
                    );
                }
                let has_pin = parsed.fingerprint.is_some();
                self.host_modal_pinned_cert = parsed.fingerprint;
                let placeholder =
                    if self.host_modal_edit_id.is_some() && !self.host_modal_require_new_password {
                        "Leave blank to keep saved access token"
                    } else {
                        NATIVE_TOKEN_PLACEHOLDER
                    };
                self.host_modal_inputs
                    .password
                    .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
                // Clear the raw pairing URI input immediately so the access token is not left
                // visible in plaintext outside the masked password input.
                set(&self.host_modal_inputs.pairing_uri, String::new(), window, cx);
                if !has_token {
                    self.host_modal_inputs
                        .password
                        .update(cx, |s, cx| s.focus(window, cx));
                } else {
                    // Move focus out of the emptied pairing URI field so a second Enter does not
                    // immediately show a validation error on the empty pairing box.
                    self.host_modal_inputs
                        .name
                        .update(cx, |s, cx| s.focus(window, cx));
                }
                self.show_toast(
                    if has_pin {
                        "Pairing link applied (TLS fingerprint pinned)"
                    } else {
                        "Pairing link applied"
                    },
                    "info",
                    cx,
                );
            }
            Err(err) => {
                self.host_modal_pairing_error = Some(err);
                cx.notify();
            }
        }
    }

    pub fn paste_pairing_link_from_clipboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text().map(|s| s.to_string()))
        else {
            self.host_modal_pairing_error = Some("Clipboard does not contain a pairing link.".into());
            cx.notify();
            return;
        };
        self.apply_pairing_uri_str(&text, window, cx);
    }

    pub fn clear_host_modal_pinned_cert(&mut self, cx: &mut Context<Self>) {
        self.host_modal_pinned_cert = None;
        cx.notify();
    }

    pub fn trigger_host_discovery(&mut self, cx: &mut Context<Self>) {
        if self.host_discovery_scanning {
            return;
        }
        self.host_discovery_gen = self.host_discovery_gen.wrapping_add(1);
        let scan_gen = self.host_discovery_gen;
        self.host_discovery_scanning = true;
        cx.notify();

        let join_handle = self
            .tokio_rt
            .spawn(async { discover_nearby_hosts(Duration::from_millis(1500)).await });
        self.host_discovery_abort = Some(join_handle.abort_handle());

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let found = join_handle.await.unwrap_or_default();
            let _ = weak.update(cx, |this, cx| {
                if this.host_discovery_gen != scan_gen || !this.host_modal_open {
                    return;
                }
                this.host_discovery_abort = None;
                this.discovered_hosts = found;
                this.host_discovery_scanning = false;
                this.host_discovery_completed = true;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_discovered_host(
        &mut self,
        host: DiscoveredHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.host_modal_error = None;
        self.host_modal_pairing_error = None;
        let prev_hostname = self
            .host_modal_inputs
            .hostname
            .read(cx)
            .value()
            .trim()
            .to_string();
        let prev_port = self
            .host_modal_inputs
            .port
            .read(cx)
            .value()
            .trim()
            .to_string();
        let next_port = host.port.to_string();
        let same_host = prev_hostname.eq_ignore_ascii_case(&host.ip);
        let fp_prefix_mismatch = match (
            self.host_modal_pinned_cert.as_deref(),
            host.cert_fp_prefix.as_deref(),
        ) {
            (Some(pinned), Some(pref)) if !pref.is_empty() => {
                !pinned.to_ascii_lowercase().starts_with(&pref.to_ascii_lowercase())
            }
            _ => false,
        };
        if !same_host || prev_port != next_port || fp_prefix_mismatch {
            self.host_modal_pinned_cert = None;
        }
        self.host_modal_protocol = HostProtocol::Native;
        if self.host_modal_edit_id.is_none() {
            self.host_modal_audio = true;
        }
        let set = |ent: &Entity<InputState>, v: String, w: &mut Window, cx: &mut Context<Self>| {
            ent.update(cx, |s, cx| s.set_value(v, w, cx));
        };
        set(&self.host_modal_inputs.name, host.name.clone(), window, cx);
        set(&self.host_modal_inputs.hostname, host.ip.clone(), window, cx);
        set(&self.host_modal_inputs.port, next_port, window, cx);
        if self.host_modal_edit_id.is_none() || !same_host {
            set(&self.host_modal_inputs.password, String::new(), window, cx);
            set(&self.host_modal_inputs.mac_address, String::new(), window, cx);
            set(
                &self.host_modal_inputs.wol_broadcast,
                String::new(),
                window,
                cx,
            );
        }
        if self.host_modal_edit_id.is_some() && !same_host {
            self.host_modal_require_new_password = true;
        }
        let placeholder =
            if self.host_modal_edit_id.is_some() && !self.host_modal_require_new_password {
                "Leave blank to keep saved access token"
            } else {
                NATIVE_TOKEN_PLACEHOLDER
            };
        self.host_modal_inputs
            .password
            .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        self.host_modal_inputs
            .password
            .update(cx, |s, cx| s.focus(window, cx));
        let addr_display = format_host_port(&host.ip, host.port);
        self.show_toast(
            format!(
                "Filled {} ({addr_display}) — paste Access Token to connect",
                host.name
            ),
            "info",
            cx,
        );
    }

    pub fn open_new_host_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_host_discovery();
        self.host_modal_open_gen = self.host_modal_open_gen.wrapping_add(1);
        self.host_modal_edit_id = None;
        self.host_modal_orig_hostname = None;
        self.host_modal_require_new_password = false;
        self.host_modal_error = None;
        self.host_modal_pairing_error = None;
        self.host_modal_pinned_cert = None;
        self.discovered_hosts.clear();
        self.host_discovery_completed = false;
        self.host_modal_protocol = HostProtocol::Native;
        self.host_modal_security = RdpSecurity::Any;
        self.host_modal_resize_method = ResizeMethod::DisplayUpdate;
        self.host_modal_ignore_cert = true;
        self.host_modal_wallpaper = true;
        self.host_modal_font_smoothing = true;
        self.host_modal_audio = true;
        self.host_modal_transport_mode = NativeTransportMode::Auto;
        self.host_modal_rdp_monitor_layout = RdpMonitorLayoutPreset::Single;
        self.host_modal_rdp_drive_redirection = false;
        self.host_modal_rdp_drive_read_only = false;
        self.host_modal_ssh_expanded = false;
        self.host_modal_ssh_enabled = false;
        self.host_modal_ssh_auth_method = SshAuthMethod::PrivateKey;
        self.host_modal_ssh_use_known_hosts = true;
        self.host_modal_ssh_has_saved_password = false;
        self.host_modal_ssh_orig_jump_host = None;
        self.host_modal_ssh_probe_status = None;
        self.cancel_ssh_host_key_probe();

        let set = |ent: &Entity<InputState>, v: &str, w: &mut Window, cx: &mut Context<Self>| {
            ent.update(cx, |s, cx| s.set_value(v.to_string(), w, cx));
        };
        set(&self.host_modal_inputs.pairing_uri, "", window, cx);
        set(&self.host_modal_inputs.name, "", window, cx);
        set(&self.host_modal_inputs.description, "", window, cx);
        set(&self.host_modal_inputs.tags, "", window, cx);
        set(&self.host_modal_inputs.hostname, "", window, cx);
        set(&self.host_modal_inputs.port, "4685", window, cx);
        set(&self.host_modal_inputs.username, "", window, cx);
        set(&self.host_modal_inputs.password, "", window, cx);
        self.host_modal_inputs.password.update(cx, |s, cx| {
            s.set_placeholder(NATIVE_TOKEN_PLACEHOLDER, window, cx);
        });
        set(&self.host_modal_inputs.domain, "", window, cx);
        set(&self.host_modal_inputs.width, "1280", window, cx);
        set(&self.host_modal_inputs.height, "720", window, cx);
        set(&self.host_modal_inputs.dpi, "96", window, cx);
        set(&self.host_modal_inputs.mac_address, "", window, cx);
        set(&self.host_modal_inputs.wol_broadcast, "", window, cx);
        set(&self.host_modal_inputs.ssh_jump_host, "", window, cx);
        set(&self.host_modal_inputs.ssh_jump_port, "22", window, cx);
        set(&self.host_modal_inputs.ssh_username, "", window, cx);
        set(&self.host_modal_inputs.ssh_key_path, "", window, cx);
        set(&self.host_modal_inputs.ssh_key_passphrase, "", window, cx);
        self.host_modal_inputs.ssh_key_passphrase.update(cx, |s, cx| {
            s.set_placeholder("Optional key passphrase", window, cx);
        });
        set(&self.host_modal_inputs.ssh_password, "", window, cx);
        self.host_modal_inputs.ssh_password.update(cx, |s, cx| {
            s.set_placeholder("SSH password", window, cx);
        });
        set(&self.host_modal_inputs.ssh_pinned_host_key, "", window, cx);
        set(&self.host_modal_inputs.rdp_shared_dir, "", window, cx);

        self.release_held_modifiers(cx);
        self.close_topbar_popovers();
        self.host_modal_open = true;
        self.host_modal_inputs
            .name
            .update(cx, |s, cx| s.focus(window, cx));
        self.trigger_host_discovery(cx);
    }

    pub fn open_edit_host_modal(
        &mut self,
        host_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(h) = CONFIG_STORE.get_host(host_id) else {
            return;
        };
        self.cancel_host_discovery();
        self.host_modal_open_gen = self.host_modal_open_gen.wrapping_add(1);
        self.host_modal_edit_id = Some(h.id.clone());
        self.host_modal_orig_hostname = Some(h.hostname.clone());
        self.host_modal_require_new_password = false;
        self.host_modal_error = None;
        self.host_modal_pairing_error = None;
        self.host_modal_pinned_cert = h.pinned_cert_sha256.clone();
        self.discovered_hosts.clear();
        self.host_discovery_completed = false;
        self.host_modal_protocol = h.protocol;
        self.host_modal_security = h.security.unwrap_or(RdpSecurity::Any);
        self.host_modal_resize_method = h.resize_method.unwrap_or(ResizeMethod::DisplayUpdate);
        self.host_modal_ignore_cert = h.ignore_cert.unwrap_or(true);
        self.host_modal_wallpaper = h.enable_wallpaper.unwrap_or(true);
        self.host_modal_font_smoothing = h.enable_font_smoothing.unwrap_or(true);
        self.host_modal_audio = h
            .enable_audio
            .unwrap_or(Self::protocol_supports_audio(h.protocol));
        self.host_modal_transport_mode = h.transport_mode.unwrap_or(NativeTransportMode::Auto);
        self.host_modal_rdp_monitor_layout = h
            .rdp_monitor_layout
            .unwrap_or(RdpMonitorLayoutPreset::Single);
        self.host_modal_rdp_drive_redirection = h.rdp_drive_redirection.unwrap_or(false);
        self.host_modal_rdp_drive_read_only = h.rdp_drive_read_only.unwrap_or(false);

        let set = |ent: &Entity<InputState>, v: String, w: &mut Window, cx: &mut Context<Self>| {
            ent.update(cx, |s, cx| s.set_value(v, w, cx));
        };
        set(&self.host_modal_inputs.pairing_uri, String::new(), window, cx);
        set(&self.host_modal_inputs.name, h.name, window, cx);
        set(
            &self.host_modal_inputs.description,
            h.description.unwrap_or_default(),
            window,
            cx,
        );
        set(
            &self.host_modal_inputs.tags,
            h.tags.map(|t| t.join(", ")).unwrap_or_default(),
            window,
            cx,
        );
        set(&self.host_modal_inputs.hostname, h.hostname, window, cx);
        set(&self.host_modal_inputs.port, h.port.to_string(), window, cx);
        set(
            &self.host_modal_inputs.username,
            h.username.unwrap_or_default(),
            window,
            cx,
        );
        set(&self.host_modal_inputs.password, String::new(), window, cx);
        let edit_pw_placeholder = if h.protocol == HostProtocol::Native {
            "Leave blank to keep saved access token"
        } else {
            "Leave blank to keep saved password"
        };
        self.host_modal_inputs.password.update(cx, |s, cx| {
            s.set_placeholder(edit_pw_placeholder, window, cx);
        });
        set(
            &self.host_modal_inputs.domain,
            h.domain.unwrap_or_default(),
            window,
            cx,
        );
        set(
            &self.host_modal_inputs.width,
            h.width.unwrap_or(1280).to_string(),
            window,
            cx,
        );
        set(
            &self.host_modal_inputs.height,
            h.height.unwrap_or(720).to_string(),
            window,
            cx,
        );
        set(
            &self.host_modal_inputs.dpi,
            h.dpi.unwrap_or(96).to_string(),
            window,
            cx,
        );
        set(
            &self.host_modal_inputs.mac_address,
            h.mac_address.unwrap_or_default(),
            window,
            cx,
        );
        set(
            &self.host_modal_inputs.wol_broadcast,
            h.wol_broadcast.unwrap_or_default(),
            window,
            cx,
        );
        set(
            &self.host_modal_inputs.rdp_shared_dir,
            h.rdp_shared_dir.unwrap_or_default(),
            window,
            cx,
        );
        self.cancel_ssh_host_key_probe();
        self.host_modal_ssh_probe_status = None;
        if let Some(ssh) = h.ssh_tunnel {
            self.host_modal_ssh_enabled = ssh.enabled;
            self.host_modal_ssh_expanded = ssh.enabled || !ssh.jump_host.is_empty();
            self.host_modal_ssh_auth_method = ssh.auth_method;
            self.host_modal_ssh_use_known_hosts = ssh.use_known_hosts;
            self.host_modal_ssh_has_saved_password =
                ssh.password.as_deref().is_some_and(|s| !s.is_empty());
            self.host_modal_ssh_orig_jump_host = Some(ssh.jump_host.clone());
            set(&self.host_modal_inputs.ssh_jump_host, ssh.jump_host, window, cx);
            set(
                &self.host_modal_inputs.ssh_jump_port,
                if ssh.jump_port == 0 {
                    "22".to_string()
                } else {
                    ssh.jump_port.to_string()
                },
                window,
                cx,
            );
            set(&self.host_modal_inputs.ssh_username, ssh.username, window, cx);
            set(
                &self.host_modal_inputs.ssh_key_path,
                ssh.private_key_path.unwrap_or_default(),
                window,
                cx,
            );
            set(&self.host_modal_inputs.ssh_key_passphrase, String::new(), window, cx);
            let kp_ph = if ssh.key_passphrase.as_deref().is_some_and(|s| !s.is_empty()) {
                "Leave blank to keep saved passphrase"
            } else {
                "Optional key passphrase"
            };
            self.host_modal_inputs.ssh_key_passphrase.update(cx, |s, cx| {
                s.set_placeholder(kp_ph, window, cx);
            });
            set(&self.host_modal_inputs.ssh_password, String::new(), window, cx);
            let pw_ph = if ssh.password.as_deref().is_some_and(|s| !s.is_empty()) {
                "Leave blank to keep saved SSH password"
            } else {
                "SSH password"
            };
            self.host_modal_inputs.ssh_password.update(cx, |s, cx| {
                s.set_placeholder(pw_ph, window, cx);
            });
            set(
                &self.host_modal_inputs.ssh_pinned_host_key,
                ssh.pinned_host_key_sha256.unwrap_or_default(),
                window,
                cx,
            );
        } else {
            self.host_modal_ssh_enabled = false;
            self.host_modal_ssh_expanded = false;
            self.host_modal_ssh_auth_method = SshAuthMethod::PrivateKey;
            self.host_modal_ssh_use_known_hosts = true;
            self.host_modal_ssh_has_saved_password = false;
            self.host_modal_ssh_orig_jump_host = None;
            set(&self.host_modal_inputs.ssh_jump_host, String::new(), window, cx);
            set(&self.host_modal_inputs.ssh_jump_port, "22".to_string(), window, cx);
            set(&self.host_modal_inputs.ssh_username, String::new(), window, cx);
            set(&self.host_modal_inputs.ssh_key_path, String::new(), window, cx);
            set(&self.host_modal_inputs.ssh_key_passphrase, String::new(), window, cx);
            self.host_modal_inputs.ssh_key_passphrase.update(cx, |s, cx| {
                s.set_placeholder("Optional key passphrase", window, cx);
            });
            set(&self.host_modal_inputs.ssh_password, String::new(), window, cx);
            self.host_modal_inputs.ssh_password.update(cx, |s, cx| {
                s.set_placeholder("SSH password", window, cx);
            });
            set(&self.host_modal_inputs.ssh_pinned_host_key, String::new(), window, cx);
        }

        self.release_held_modifiers(cx);
        self.close_topbar_popovers();
        self.host_modal_open = true;
        self.host_modal_inputs
            .name
            .update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    pub fn save_host_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let get = |ent: &Entity<InputState>, cx: &App| ent.read(cx).value().to_string();
        let name = get(&self.host_modal_inputs.name, cx).trim().to_string();
        let hostname = if self.host_modal_protocol == HostProtocol::Sandbox {
            "sandbox.local".to_string()
        } else {
            get(&self.host_modal_inputs.hostname, cx).trim().to_string()
        };
        if name.is_empty() || hostname.is_empty() {
            self.host_modal_error = Some("Display Name and Hostname / IP are required.".into());
            self.show_toast("Display Name and Hostname are required.", "warning", cx);
            return;
        }
        let port_raw = get(&self.host_modal_inputs.port, cx).trim().to_string();
        let port = if port_raw.is_empty() {
            None
        } else {
            match port_raw.parse::<u16>() {
                Ok(p) if p > 0 => Some(p),
                _ => {
                    self.host_modal_error = Some("Port must be a number between 1 and 65535.".into());
                    self.show_toast("Invalid port number.", "warning", cx);
                    return;
                }
            }
        };
        let description = {
            let d = get(&self.host_modal_inputs.description, cx).trim().to_string();
            if d.is_empty() { None } else { Some(d) }
        };
        let username = if self.host_modal_protocol == HostProtocol::Rdp {
            let u = get(&self.host_modal_inputs.username, cx).trim().to_string();
            if u.is_empty() { None } else { Some(u) }
        } else {
            None
        };
        let hostname_changed_on_edit = self
            .host_modal_orig_hostname
            .as_deref()
            .is_some_and(|orig| !orig.trim().eq_ignore_ascii_case(&hostname));
        let password = {
            let p = get(&self.host_modal_inputs.password, cx);
            if p.is_empty() && self.host_modal_edit_id.is_some() {
                if self.host_modal_require_new_password || hostname_changed_on_edit {
                    // Explicitly clear the previous host's saved secret in ConfigStore so Host A's
                    // token is never silently retained and sent to repointed Host B.
                    Some(String::new())
                } else {
                    Some("__UNCHANGED__".to_string())
                }
            } else if p.is_empty() {
                None
            } else {
                Some(p)
            }
        };
        let domain = if self.host_modal_protocol == HostProtocol::Rdp {
            let d = get(&self.host_modal_inputs.domain, cx).trim().to_string();
            if d.is_empty() { None } else { Some(d) }
        } else {
            None
        };
        let width = get(&self.host_modal_inputs.width, cx)
            .trim()
            .parse::<u32>()
            .ok()
            .map(|v| v.clamp(320, 3840));
        let height = get(&self.host_modal_inputs.height, cx)
            .trim()
            .parse::<u32>()
            .ok()
            .map(|v| v.clamp(240, 2160));
        let dpi = get(&self.host_modal_inputs.dpi, cx)
            .trim()
            .parse::<u32>()
            .ok()
            .map(|v| v.clamp(72, 288));

        let pinned_cert_sha256 = if self.host_modal_protocol == HostProtocol::Native {
            match &self.host_modal_pinned_cert {
                Some(fp) => Some(fp.clone()),
                None if self.host_modal_edit_id.is_some() => Some(String::new()),
                None => None,
            }
        } else if self.host_modal_edit_id.is_some() {
            Some(String::new())
        } else {
            None
        };

        let mac_address = if self.host_modal_protocol == HostProtocol::Sandbox {
            if self.host_modal_edit_id.is_some() {
                Some(String::new())
            } else {
                None
            }
        } else {
            let raw = get(&self.host_modal_inputs.mac_address, cx)
                .trim()
                .to_string();
            if raw.is_empty() {
                if self.host_modal_edit_id.is_some() {
                    Some(String::new())
                } else {
                    None
                }
            } else {
                match parse_and_normalize_mac(&raw) {
                    Ok((_, norm)) => Some(norm),
                    Err(err) => {
                        self.host_modal_error = Some(err.clone());
                        self.show_toast(err, "warning", cx);
                        return;
                    }
                }
            }
        };

        let wol_broadcast = if self.host_modal_protocol == HostProtocol::Sandbox {
            if self.host_modal_edit_id.is_some() {
                Some(String::new())
            } else {
                None
            }
        } else {
            let raw = get(&self.host_modal_inputs.wol_broadcast, cx)
                .trim()
                .to_string();
            if raw.is_empty() {
                if self.host_modal_edit_id.is_some() {
                    Some(String::new())
                } else {
                    None
                }
            } else {
                match validate_wol_broadcast(&raw) {
                    Ok(valid) => Some(valid.to_string()),
                    Err(err) => {
                        self.host_modal_error = Some(err.clone());
                        self.show_toast(err, "warning", cx);
                        return;
                    }
                }
            }
        };

        let ssh_tunnel = if self.host_modal_protocol == HostProtocol::Sandbox {
            None
        } else {
            let jump_host = get(&self.host_modal_inputs.ssh_jump_host, cx)
                .trim()
                .to_string();
            let jump_port_raw = get(&self.host_modal_inputs.ssh_jump_port, cx)
                .trim()
                .to_string();
            let username = get(&self.host_modal_inputs.ssh_username, cx)
                .trim()
                .to_string();
            let key_path = get(&self.host_modal_inputs.ssh_key_path, cx)
                .trim()
                .to_string();
            let pin_raw = get(&self.host_modal_inputs.ssh_pinned_host_key, cx)
                .trim()
                .to_string();
            let enabled = self.host_modal_ssh_enabled;

            if !enabled && jump_host.is_empty() && username.is_empty() && key_path.is_empty() {
                Some(SshTunnelConfig::default())
            } else {
                let jump_port = if jump_port_raw.is_empty() {
                    22u16
                } else {
                    match jump_port_raw.parse::<u16>() {
                        Ok(p) if p > 0 => p,
                        _ => {
                            self.host_modal_error =
                                Some("SSH jump port must be between 1 and 65535.".into());
                            self.show_toast("Invalid SSH jump port.", "warning", cx);
                            return;
                        }
                    }
                };
                if enabled {
                    if jump_host.is_empty()
                        || jump_host
                            .chars()
                            .any(|c| c.is_whitespace() || c.is_control())
                    {
                        self.host_modal_error =
                            Some("SSH Jump Host address is required when SSH tunnel is enabled.".into());
                        self.show_toast("Enter an SSH Jump Host address.", "warning", cx);
                        return;
                    }
                    if username.is_empty() || username.chars().any(char::is_control) {
                        self.host_modal_error =
                            Some("SSH Username is required when SSH tunnel is enabled.".into());
                        self.show_toast("Enter an SSH Username.", "warning", cx);
                        return;
                    }
                    if self.host_modal_ssh_auth_method == SshAuthMethod::PrivateKey
                        && key_path.is_empty()
                    {
                        self.host_modal_error = Some(
                            "SSH Private Key path is required for Private Key authentication."
                                .into(),
                        );
                        self.show_toast("Select an SSH private key file.", "warning", cx);
                        return;
                    }
                }
                let pinned_host_key_sha256 = if pin_raw.is_empty() {
                    None
                } else {
                    match parse_and_normalize_ssh_host_key_pin(&pin_raw) {
                        Ok((_, canon)) => Some(canon),
                        Err(err) => {
                            self.host_modal_error = Some(err.clone());
                            self.show_toast(err, "warning", cx);
                            return;
                        }
                    }
                };
                let jump_host_changed_on_edit = self
                    .host_modal_ssh_orig_jump_host
                    .as_deref()
                    .is_some_and(|orig| !orig.trim().eq_ignore_ascii_case(&jump_host));
                let ssh_kp_raw = get(&self.host_modal_inputs.ssh_key_passphrase, cx);
                let key_passphrase = if ssh_kp_raw.is_empty() && self.host_modal_edit_id.is_some() {
                    if jump_host_changed_on_edit {
                        Some(String::new())
                    } else {
                        Some("__UNCHANGED__".to_string())
                    }
                } else if ssh_kp_raw.is_empty() {
                    None
                } else {
                    Some(ssh_kp_raw)
                };
                let ssh_pw_raw = get(&self.host_modal_inputs.ssh_password, cx);
                let has_usable_saved_ssh_pw = self.host_modal_edit_id.is_some()
                    && self.host_modal_ssh_has_saved_password
                    && !jump_host_changed_on_edit;
                if enabled
                    && self.host_modal_ssh_auth_method == SshAuthMethod::Password
                    && ssh_pw_raw.is_empty()
                    && !has_usable_saved_ssh_pw
                {
                    self.host_modal_error = Some(
                        "SSH Password is required for Password authentication.".into(),
                    );
                    self.show_toast("Enter an SSH Password.", "warning", cx);
                    return;
                }
                let ssh_password = if ssh_pw_raw.is_empty() && self.host_modal_edit_id.is_some() {
                    if jump_host_changed_on_edit {
                        Some(String::new())
                    } else {
                        Some("__UNCHANGED__".to_string())
                    }
                } else if ssh_pw_raw.is_empty() {
                    None
                } else {
                    Some(ssh_pw_raw)
                };
                Some(SshTunnelConfig {
                    enabled,
                    jump_host,
                    jump_port,
                    username,
                    auth_method: self.host_modal_ssh_auth_method,
                    private_key_path: (!key_path.is_empty()).then_some(key_path),
                    key_passphrase,
                    password: ssh_password,
                    pinned_host_key_sha256,
                    use_known_hosts: self.host_modal_ssh_use_known_hosts,
                })
            }
        };

        let tags = if self.host_modal_protocol == HostProtocol::Sandbox {
            None
        } else {
            Some(parse_host_tags_csv(&get(&self.host_modal_inputs.tags, cx)))
        };

        let ssh_active = ssh_tunnel.as_ref().is_some_and(|s| s.enabled);
        let transport_mode = if self.host_modal_protocol == HostProtocol::Native {
            if self.host_modal_transport_mode == NativeTransportMode::Quic && ssh_active {
                let err = "QUIC (UDP) transport cannot be used over an SSH jump host. Select Auto or TCP, or disable SSH tunneling.";
                self.host_modal_error = Some(err.into());
                self.show_toast(err, "warning", cx);
                cx.notify();
                return;
            }
            Some(self.host_modal_transport_mode)
        } else {
            None
        };

        let (rdp_monitor_layout, rdp_drive_redirection, rdp_shared_dir, rdp_drive_read_only) =
            if self.host_modal_protocol == HostProtocol::Rdp {
                let raw_dir = get(&self.host_modal_inputs.rdp_shared_dir, cx)
                    .trim()
                    .to_string();
                let dir_opt = if raw_dir.is_empty() {
                    if self.host_modal_edit_id.is_some() {
                        Some(String::new())
                    } else {
                        None
                    }
                } else {
                    match sanitize_optional_rdp_shared_dir(&raw_dir) {
                        Some(clean) => Some(clean),
                        None if self.host_modal_rdp_drive_redirection => {
                            let err = "Invalid RDP Shared Folder path (must be a non-root local folder without traversal, UNC prefix, or reserved names).";
                            self.host_modal_error = Some(err.into());
                            self.show_toast(err, "warning", cx);
                            cx.notify();
                            return;
                        }
                        None => {
                            // Drive redirection is unchecked (input hidden); clear invalid hidden
                            // text instead of blocking unrelated edits.
                            if self.host_modal_edit_id.is_some() {
                                Some(String::new())
                            } else {
                                None
                            }
                        }
                    }
                };
                (
                    Some(self.host_modal_rdp_monitor_layout),
                    Some(self.host_modal_rdp_drive_redirection),
                    dir_opt,
                    Some(self.host_modal_rdp_drive_read_only),
                )
            } else {
                (None, None, None, None)
            };

        let prev_host = self
            .host_modal_edit_id
            .as_deref()
            .and_then(|id| CONFIG_STORE.get_host(id));

        let saved = CONFIG_STORE.upsert_host(UpsertHostInput {
            id: self.host_modal_edit_id.clone(),
            name,
            description,
            protocol: Some(self.host_modal_protocol),
            hostname,
            port,
            username,
            password,
            domain,
            security: Some(self.host_modal_security),
            ignore_cert: Some(self.host_modal_ignore_cert),
            pinned_cert_sha256,
            width,
            height,
            dpi,
            resize_method: Some(self.host_modal_resize_method),
            monitor_preset: None,
            enable_wallpaper: Some(self.host_modal_wallpaper),
            enable_font_smoothing: Some(self.host_modal_font_smoothing),
            enable_desktop_composition: Some(true),
            enable_audio: Some(self.host_modal_audio),
            color_depth: Some(24),
            tags,
            mac_address,
            wol_broadcast,
            ssh_tunnel,
            transport_mode,
            rdp_monitor_layout,
            rdp_drive_redirection,
            rdp_shared_dir,
            rdp_drive_read_only,
        });
        if self.probe_host_reachability && self.active_session.is_none() {
            self.refresh_host_reachability_async(false, cx);
        }

        // Dispose any stale or protocol/port/TLS-pin/SSH-tunnel-changed sessions for the edited host cleanly via end_session
        // (stops active agent runs, releases held keys, frees GPU textures, and deletes session).
        let stale_ids: Vec<String> = SESSION_MANAGER
            .list_sessions()
            .into_iter()
            .filter(|s| s.host_id == saved.id)
            .filter(|ex| {
                SESSION_MANAGER
                    .get_session(&ex.id)
                    .map(|sess| {
                        sess.host.protocol != saved.protocol
                            || sess.host.hostname != saved.hostname
                            || sess.host.port != saved.port
                            || sess.host.pinned_cert_sha256 != saved.pinned_cert_sha256
                            || sess.host.ssh_tunnel != saved.ssh_tunnel
                            || !ex.connected
                    })
                    .unwrap_or(false)
            })
            .map(|ex| ex.id)
            .collect();
        for sid in stale_ids {
            self.end_session(&sid, window, cx);
        }

        // If the edited host is currently active on a live Native or RDP session, sync its audio preference
        // and surface a reconnect hint when transport or RDP drive settings changed.
        let mut rdp_audio_reconnect_hint = false;
        let mut channel_reconnect_hint = false;
        if let Some(ref active) = self.active_session
            && active.host.id == saved.id
            && Self::protocol_supports_audio(active.host.protocol)
        {
            let cur_info = active.get_info();
            if host_edit_needs_channel_reconnect(prev_host.as_ref(), &saved, &cur_info) {
                channel_reconnect_hint = true;
            }
            let wants = saved.enable_audio.unwrap_or(true)
                && !self.audio_muted
                && self.audio_volume_percent > 0;
            if active.host.protocol == HostProtocol::Rdp
                && saved.enable_audio.unwrap_or(true)
                && cur_info.connected
                && cur_info.audio_supported
                && !cur_info.audio_allowed
            {
                rdp_audio_reconnect_hint = true;
            }
            if wants {
                active.attach_audio_sink(self.audio_player.sender(), true);
            } else {
                active.set_audio_streaming(false);
            }
            self.sync_audio_player_active();
        }

        self.reset_and_close_host_modal(window, cx);
        self.restore_viewport_focus_if_unblocked(window, cx);
        self.refresh_all_snapshots(cx);
        let save_msg = if rdp_audio_reconnect_hint {
            format!("Saved \"{}\" — reconnect to open RDP audio channel", saved.name)
        } else if channel_reconnect_hint {
            format!(
                "Saved \"{}\" — reconnect to apply transport / RDP drive changes",
                saved.name
            )
        } else {
            format!("Saved target \"{}\"", saved.name)
        };
        self.show_toast(save_msg, "info", cx);
    }

    /// Returns the post-auth MAC address reported by a live connected Native session for the
    /// currently edited host, only while protocol remains Native and hostname was not repointed.
    pub fn live_host_mac_for_modal(&self, cx: &App) -> Option<String> {
        if self.host_modal_protocol != HostProtocol::Native {
            return None;
        }
        let edit_id = self.host_modal_edit_id.as_deref()?;
        let cur_hostname = self
            .host_modal_inputs
            .hostname
            .read(cx)
            .value()
            .trim()
            .to_string();
        if let Some(orig) = self.host_modal_orig_hostname.as_deref()
            && !orig.trim().eq_ignore_ascii_case(&cur_hostname)
        {
            return None;
        }
        self.sessions.iter().find_map(|s| {
            if s.host_id == edit_id && s.connected && s.protocol == HostProtocol::Native {
                s.host_mac_address.clone()
            } else {
                None
            }
        })
    }

    pub fn fill_host_modal_mac_from_live_session(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mac) = self.live_host_mac_for_modal(cx) else {
            self.show_toast(
                "Connect to this Native host first to read its LAN MAC address",
                "warning",
                cx,
            );
            return;
        };
        self.host_modal_inputs
            .mac_address
            .update(cx, |s, cx| s.set_value(mac.clone(), window, cx));
        self.host_modal_error = None;
        self.show_toast(format!("Filled MAC {mac} from live host"), "info", cx);
    }

    /// Broadcasts a Wake-on-LAN Magic Packet off the UI thread for a saved host with a MAC address.
    pub fn wake_saved_host(&mut self, host_id: &str, cx: &mut Context<Self>) {
        let Some(host) = CONFIG_STORE.get_host(host_id) else {
            self.show_toast("Saved target not found", "warning", cx);
            return;
        };
        if host.protocol == HostProtocol::Sandbox {
            self.show_toast("Wake-on-LAN is not applicable to the local Sandbox", "warning", cx);
            return;
        }
        let Some(mac) = host.mac_address.clone() else {
            self.show_toast(
                format!("Configure a MAC address on \"{}\" first", host.name),
                "warning",
                cx,
            );
            return;
        };
        let now = Instant::now();
        if let Some(prev) = self.wol_last_sent.get(host_id)
            && now.duration_since(*prev) < Duration::from_secs(2)
        {
            self.show_toast("Wake packet just sent — please wait a moment", "info", cx);
            return;
        }
        self.wol_last_sent.insert(host_id.to_string(), now);
        self.wol_last_sent
            .retain(|_, ts| now.duration_since(*ts) < Duration::from_secs(60));

        let host_name = host.name.clone();
        let broadcast = host.wol_broadcast.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let mac_for_send = mac.clone();
            let res = cx
                .background_executor()
                .spawn(async move { send_wol_magic_packet(&mac_for_send, broadcast.as_deref()) })
                .await;
            let _ = weak.update(cx, |this, cx| match res {
                Ok(report) => {
                    this.show_toast(
                        format!(
                            "Sent Wake-on-LAN packet to {} ({}) ({} packet(s))",
                            host_name,
                            report.mac_address,
                            report.packets_sent
                        ),
                        "info",
                        cx,
                    );
                }
                Err(err) => {
                    this.show_toast(format!("Wake-on-LAN failed: {err}"), "warning", cx);
                }
            });
        })
        .detach();
    }

    pub fn is_power_action_in_flight_for(&self, session_id: &str) -> bool {
        self.power_actions_in_flight.contains_key(session_id)
    }

    pub fn is_display_mode_in_flight_for(&self, session_id: &str) -> bool {
        self.display_mode_in_flight.contains_key(session_id)
    }

    fn apply_display_mode_response_to_ui(
        &mut self,
        session_id: &str,
        resp: &DisplayModeResponsePayload,
    ) {
        let key = (session_id.to_string(), resp.monitor_index);
        if resp.ok || !resp.supported_modes.is_empty() || resp.current_mode.is_some() {
            let entry = self
                .display_modes_cache
                .entry(key)
                .or_insert_with(|| DisplayModesCache {
                    current_mode: None,
                    current_dpi_scale_pct: None,
                    supported_modes: Vec::new(),
                    modified: false,
                });
            if resp.current_mode.is_some() {
                entry.current_mode = resp.current_mode;
            }
            if resp.current_dpi_scale_pct.is_some() {
                entry.current_dpi_scale_pct = resp.current_dpi_scale_pct;
            }
            if !resp.supported_modes.is_empty() {
                entry.supported_modes = resp.supported_modes.clone();
            }
            entry.modified = resp.modified;
        }

        if resp.awaiting_confirm {
            // Preserve an existing active confirmation timer if this is a lightweight policy-only
            // notice (`current_mode.is_none() && current_dpi_scale_pct.is_none()`).
            let is_policy_only =
                resp.request_id == 0 && resp.current_mode.is_none() && resp.current_dpi_scale_pct.is_none();
            if !is_policy_only
                || !self
                    .pending_display_confirm
                    .as_ref()
                    .is_some_and(|p| p.session_id == session_id)
            {
                let timeout_secs = u64::from(resp.confirm_timeout_secs.clamp(1, 60));
                self.pending_display_confirm = Some(PendingDisplayConfirm {
                    session_id: session_id.to_string(),
                    monitor_index: resp.monitor_index,
                    mode: resp.current_mode,
                    dpi_scale_pct: resp.current_dpi_scale_pct,
                    expires_at: Instant::now() + Duration::from_secs(timeout_secs),
                    last_rendered_secs: timeout_secs,
                });
            }
        } else if self
            .pending_display_confirm
            .as_ref()
            .is_some_and(|p| p.session_id == session_id && p.monitor_index == resp.monitor_index)
        {
            self.pending_display_confirm = None;
        }
    }

    /// Queries the connected Native host's supported resolutions and active DPI scale for the
    /// active monitor. Strictly human-initiated — never called by MCP/AI.
    pub fn refresh_remote_display_modes(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let info = sess.get_info();
        if info.protocol != HostProtocol::Native
            || !info.connected
            || !info.display_resize_supported
        {
            return;
        }
        let key = (sess.id.clone(), info.active_monitor_index);
        if self.display_modes_loading.contains(&key) {
            return;
        }
        self.display_modes_attempted.insert(key.clone());
        self.display_modes_loading.insert(key.clone());
        cx.notify();

        let mon_idx = info.active_monitor_index;
        let expected_sid = sess.id.clone();
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.query_display_modes(mon_idx).await })
                .await
                .unwrap_or_else(|e| Err(format!("Display query task failed: {e}")));
            let _ = weak.update(cx, |this, cx| {
                this.display_modes_loading.remove(&(expected_sid.clone(), mon_idx));
                if let Ok(resp) = res {
                    this.apply_display_mode_response_to_ui(&expected_sid, &resp);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 1-click "Match Window": snaps the remote host's active display to the closest supported
    /// resolution (and HiDPI scale when running on a >100% display) matching the local viewport.
    pub fn match_viewport_display_resolution(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Native Windows host first", "warning", cx);
            return;
        };
        if self.display_mode_in_flight.contains_key(&sess.id) {
            return;
        }
        let info = sess.get_info();
        if info.protocol != HostProtocol::Native || !info.connected {
            self.show_toast("Display matching requires a live Native session", "warning", cx);
            return;
        }
        if !info.display_resize_supported {
            self.show_toast(
                "Upgrade VersyxDesk Host to v0.1.17+ for dynamic display matching",
                "warning",
                cx,
            );
            return;
        }
        if !info.display_resize_allowed {
            self.show_toast(
                "Enable \"Dynamic display resize\" in Host Card Settings on the remote PC",
                "warning",
                cx,
            );
            return;
        }
        let scale_factor = window.scale_factor();
        let (target_w, target_h, target_dpi) = self
            .viewport_bounds
            .get()
            .map(|b| {
                let w: f32 = b.size.width.into();
                let h: f32 = b.size.height.into();
                compute_match_window_target(w, h, scale_factor)
            })
            .unwrap_or((1920, 1080, None));

        let mon_idx = info.active_monitor_index;
        let expected_sid = sess.id.clone();
        let cached_modes = self
            .display_modes_cache
            .get(&(expected_sid.clone(), mon_idx))
            .map(|c| c.supported_modes.clone())
            .filter(|m| !m.is_empty());

        self.display_mode_req_gen = self.display_mode_req_gen.wrapping_add(1);
        let req_gen = self.display_mode_req_gen;
        self.display_mode_in_flight
            .insert(expected_sid.clone(), req_gen);
        cx.notify();

        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move {
                    let modes = if let Some(m) = cached_modes {
                        m
                    } else {
                        let q = sess.query_display_modes(mon_idx).await?;
                        if !q.ok {
                            return Err(q
                                .error
                                .unwrap_or_else(|| "Failed querying remote display modes.".into()));
                        }
                        q.supported_modes
                    };
                    let Some(best) = pick_closest_display_mode(&modes, target_w, target_h) else {
                        return Err("Remote host reported no compatible display modes.".into());
                    };
                    sess.apply_display_mode(
                        mon_idx,
                        best.width,
                        best.height,
                        Some(best.refresh_hz),
                        target_dpi,
                        true,
                    )
                    .await
                })
                .await
                .unwrap_or_else(|e| Err(format!("Display match task failed: {e}")));
            let _ = weak.update(cx, |this, cx| {
                if this.display_mode_in_flight.get(&expected_sid).copied() == Some(req_gen) {
                    this.display_mode_in_flight.remove(&expected_sid);
                }
                match res {
                    Ok(resp) => {
                        this.apply_display_mode_response_to_ui(&expected_sid, &resp);
                        if !resp.ok {
                            this.show_toast(
                                resp.error
                                    .unwrap_or_else(|| "Host rejected display resize.".into()),
                                "warning",
                                cx,
                            );
                        } else if !resp.awaiting_confirm
                            && let Some(msg) = resp.message
                        {
                            this.show_toast(msg, "info", cx);
                        }
                    }
                    Err(err) => {
                        this.show_toast(err, "warning", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Applies an explicit resolution and/or DPI scale to the remote Native host's active monitor
    /// with a 15-second confirmation window and guaranteed auto-restore on disconnect.
    pub fn apply_remote_display_mode(
        &mut self,
        width: u32,
        height: u32,
        refresh_hz: Option<u32>,
        dpi_scale_pct: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        if self.display_mode_in_flight.contains_key(&sess.id) {
            return;
        }
        let info = sess.get_info();
        if info.protocol != HostProtocol::Native
            || !info.connected
            || !info.display_resize_supported
            || !info.display_resize_allowed
        {
            return;
        }
        let mon_idx = info.active_monitor_index;
        let expected_sid = sess.id.clone();
        self.display_mode_req_gen = self.display_mode_req_gen.wrapping_add(1);
        let req_gen = self.display_mode_req_gen;
        self.display_mode_in_flight
            .insert(expected_sid.clone(), req_gen);
        cx.notify();

        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move {
                    sess.apply_display_mode(mon_idx, width, height, refresh_hz, dpi_scale_pct, true)
                        .await
                })
                .await
                .unwrap_or_else(|e| Err(format!("Display resize task failed: {e}")));
            let _ = weak.update(cx, |this, cx| {
                if this.display_mode_in_flight.get(&expected_sid).copied() == Some(req_gen) {
                    this.display_mode_in_flight.remove(&expected_sid);
                }
                match res {
                    Ok(resp) => {
                        this.apply_display_mode_response_to_ui(&expected_sid, &resp);
                        if !resp.ok {
                            this.show_toast(
                                resp.error
                                    .unwrap_or_else(|| "Host rejected display mode change.".into()),
                                "warning",
                                cx,
                            );
                        } else if !resp.awaiting_confirm
                            && let Some(msg) = resp.message
                        {
                            this.show_toast(msg, "info", cx);
                        }
                    }
                    Err(err) => {
                        this.show_toast(err, "warning", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_remote_dpi_scale(&mut self, dpi_scale_pct: u32, cx: &mut Context<Self>) {
        let Some(ref sess) = self.active_session else {
            return;
        };
        let info = sess.get_info();
        let (w, h, hz) = self
            .display_modes_cache
            .get(&(info.id.clone(), info.active_monitor_index))
            .and_then(|c| c.current_mode)
            .map(|m| (m.width, m.height, Some(m.refresh_hz)))
            .unwrap_or((info.width, info.height, None));
        self.apply_remote_display_mode(w, h, hz, Some(dpi_scale_pct), cx);
    }

    /// Confirms the pending remote display mode (cancels the host's 15-second rollback timer).
    pub fn confirm_remote_display_mode(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        if self.display_mode_in_flight.contains_key(&sess.id) {
            return;
        }
        let mon_idx = self
            .pending_display_confirm
            .as_ref()
            .filter(|p| p.session_id == sess.id)
            .map(|p| p.monitor_index)
            .unwrap_or_else(|| sess.get_info().active_monitor_index);
        self.pending_display_confirm = None;
        let expected_sid = sess.id.clone();
        self.display_mode_req_gen = self.display_mode_req_gen.wrapping_add(1);
        let req_gen = self.display_mode_req_gen;
        self.display_mode_in_flight
            .insert(expected_sid.clone(), req_gen);
        cx.notify();

        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.confirm_display_mode(mon_idx).await })
                .await
                .unwrap_or_else(|e| Err(format!("Confirm display mode task failed: {e}")));
            let _ = weak.update(cx, |this, cx| {
                if this.display_mode_in_flight.get(&expected_sid).copied() == Some(req_gen) {
                    this.display_mode_in_flight.remove(&expected_sid);
                }
                match res {
                    Ok(resp) => {
                        this.apply_display_mode_response_to_ui(&expected_sid, &resp);
                        if resp.ok {
                            this.show_toast(
                                resp.message.unwrap_or_else(|| {
                                    "Display settings kept (auto-restores on disconnect)".into()
                                }),
                                "info",
                                cx,
                            );
                        } else if let Some(err) = resp.error {
                            this.show_toast(err, "warning", cx);
                        }
                    }
                    Err(err) => this.show_toast(err, "warning", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reverts ONLY the currently unconfirmed display change back to the last confirmed mode
    /// (preserving any earlier confirmed pre-session baseline for Restore / disconnect).
    pub fn revert_pending_remote_display_mode(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        if self.display_mode_in_flight.contains_key(&sess.id) {
            return;
        }
        let mon_idx = self
            .pending_display_confirm
            .as_ref()
            .filter(|p| p.session_id == sess.id)
            .map(|p| p.monitor_index)
            .unwrap_or_else(|| sess.get_info().active_monitor_index);
        self.pending_display_confirm = None;
        let expected_sid = sess.id.clone();
        self.display_mode_req_gen = self.display_mode_req_gen.wrapping_add(1);
        let req_gen = self.display_mode_req_gen;
        self.display_mode_in_flight
            .insert(expected_sid.clone(), req_gen);
        cx.notify();

        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.revert_pending_display_mode(mon_idx).await })
                .await
                .unwrap_or_else(|e| Err(format!("Revert display mode task failed: {e}")));
            let _ = weak.update(cx, |this, cx| {
                if this.display_mode_in_flight.get(&expected_sid).copied() == Some(req_gen) {
                    this.display_mode_in_flight.remove(&expected_sid);
                }
                match res {
                    Ok(resp) => {
                        this.apply_display_mode_response_to_ui(&expected_sid, &resp);
                        if resp.ok {
                            this.show_toast(
                                resp.message.unwrap_or_else(|| {
                                    "Reverted to previous display settings".into()
                                }),
                                "info",
                                cx,
                            );
                        } else if let Some(err) = resp.error {
                            this.show_toast(err, "warning", cx);
                        }
                    }
                    Err(err) => this.show_toast(err, "warning", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Restores the remote monitor's pre-session original resolution and DPI scale immediately.
    pub fn restore_remote_display_mode(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        if self.display_mode_in_flight.contains_key(&sess.id) {
            return;
        }
        let mon_idx = self
            .pending_display_confirm
            .as_ref()
            .filter(|p| p.session_id == sess.id)
            .map(|p| p.monitor_index)
            .unwrap_or_else(|| sess.get_info().active_monitor_index);
        self.pending_display_confirm = None;
        let expected_sid = sess.id.clone();
        self.display_mode_req_gen = self.display_mode_req_gen.wrapping_add(1);
        let req_gen = self.display_mode_req_gen;
        self.display_mode_in_flight
            .insert(expected_sid.clone(), req_gen);
        cx.notify();

        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.restore_display_mode(mon_idx).await })
                .await
                .unwrap_or_else(|e| Err(format!("Restore display mode task failed: {e}")));
            let _ = weak.update(cx, |this, cx| {
                if this.display_mode_in_flight.get(&expected_sid).copied() == Some(req_gen) {
                    this.display_mode_in_flight.remove(&expected_sid);
                }
                match res {
                    Ok(resp) => {
                        this.apply_display_mode_response_to_ui(&expected_sid, &resp);
                        if resp.ok {
                            this.show_toast(
                                resp.message.unwrap_or_else(|| {
                                    "Restored original host display settings".into()
                                }),
                                "info",
                                cx,
                            );
                        } else if let Some(err) = resp.error {
                            this.show_toast(err, "warning", cx);
                        }
                    }
                    Err(err) => this.show_toast(err, "warning", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Step 1 of the two-step inline confirmation for remote Lock / Sleep / Restart.
    pub fn arm_remote_power_action(&mut self, action: PowerActionKind, cx: &mut Context<Self>) {
        let Some(ref sess) = self.active_session else {
            self.show_toast("Connect to a Native Windows host first", "warning", cx);
            return;
        };
        if self.power_actions_in_flight.contains_key(&sess.id) {
            return;
        }
        let info = sess.get_info();
        if info.protocol != HostProtocol::Native || !info.connected {
            self.show_toast("Remote power actions require a live Native session", "warning", cx);
            return;
        }
        if !info.power_actions_supported {
            self.show_toast(
                "Upgrade VersyxDesk Host to v0.1.16+ for remote power actions",
                "warning",
                cx,
            );
            return;
        }
        if !info.power_actions_allowed {
            self.show_toast(
                "Enable \"Remote power actions\" in Host Card Settings on the remote PC",
                "warning",
                cx,
            );
            return;
        }
        self.pending_power_action = Some((
            sess.id.clone(),
            action,
            Instant::now() + Duration::from_secs(6),
        ));
        cx.notify();
    }

    pub fn cancel_pending_power_action(&mut self, cx: &mut Context<Self>) {
        if self.pending_power_action.take().is_some() {
            cx.notify();
        }
    }

    /// Step 2 of the two-step confirmation: dispatches the confirmed `0x31 PowerActionRequest`.
    pub fn confirm_remote_power_action(&mut self, cx: &mut Context<Self>) {
        let Some((armed_sid, action, expires_at)) = self.pending_power_action.take() else {
            return;
        };
        if Instant::now() >= expires_at {
            cx.notify();
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            cx.notify();
            return;
        };
        if sess.id != armed_sid || self.power_actions_in_flight.contains_key(&sess.id) {
            cx.notify();
            return;
        }

        let host_name = sess.host.name.clone();
        let expected_sid = sess.id.clone();
        self.power_action_gen = self.power_action_gen.wrapping_add(1);
        let req_gen = self.power_action_gen;
        self.power_actions_in_flight
            .insert(expected_sid.clone(), req_gen);
        cx.notify();

        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.trigger_remote_power_action(action).await })
                .await
                .unwrap_or_else(|e| {
                    Err(
                        versyxdesk_core::desktop::session_manager::TriggerPowerActionError::Transport(
                            format!("Power action task failed: {e}"),
                        ),
                    )
                });
            let _ = weak.update(cx, |this, cx| {
                if this.power_actions_in_flight.get(&expected_sid).copied() == Some(req_gen) {
                    this.power_actions_in_flight.remove(&expected_sid);
                }
                match res {
                    Ok(payload) => {
                        let msg = if payload.message.is_empty() {
                            format!("{} sent to {}", action.label(), host_name)
                        } else {
                            payload.message
                        };
                        this.show_toast(msg, "info", cx);
                    }
                    Err(err) => {
                        this.show_toast(err.to_string(), "warning", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn start_agent_run_with_goal(
        &mut self,
        goal: String,
        mode: AutonomyMode,
        clear_input: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.start_agent_run_with_overrides(goal, None, mode, None, true, clear_input, cx);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_agent_run_with_overrides(
        &mut self,
        goal: String,
        display_goal: Option<String>,
        mode: AutonomyMode,
        max_steps_override: Option<u32>,
        persist_defaults: bool,
        clear_input: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let _tokio_guard = self.tokio_rt.enter();
        let Some(sess_id) = self.active_session_id.clone() else {
            return;
        };
        let trimmed = goal.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let eff_max_steps = max_steps_override
            .map(|n| n.clamp(1, versyxdesk_core::playbooks::MAX_PLAYBOOK_AGENT_STEPS))
            .unwrap_or(self.agent_max_steps);
        let from_composer = clear_input.is_some();
        let is_secret_run = display_goal.is_some();
        let active_thread_id = if is_secret_run {
            None
        } else {
            self.resolve_or_create_active_thread_id()
        };
        let reply_to_id = if from_composer && !is_secret_run {
            self.reply_target.as_ref().map(|r| r.message_id.clone())
        } else {
            None
        };
        let target_agent = if from_composer && !is_secret_run {
            self.composer_target_agent.clone()
        } else {
            None
        };
        match AGENT_RUNNER.start_run(StartAgentRunInput {
            session_id: sess_id,
            goal: trimmed,
            display_goal,
            provider: None,
            autonomy_mode: Some(mode),
            max_steps: Some(eff_max_steps),
            grid_overlay: Some(self.agent_grid_overlay),
            thread_id: active_thread_id,
            reply_to_message_id: reply_to_id,
            target_agent_label: target_agent,
            ..Default::default()
        }) {
            Ok(run) => {
                if persist_defaults {
                    self.sanitized_config.agent = CONFIG_STORE.update_agent_defaults(json!({
                        "autonomyMode": mode,
                        "maxSteps": self.agent_max_steps,
                        "gridOverlayForVision": self.agent_grid_overlay,
                        "uiAutomationForAgent": self.agent_ui_automation,
                    }));
                }
                self.viewing_other_host_thread_id = None;
                let attached_to_thread = run.thread_id.is_some();
                if let Some(ref tid) = run.thread_id
                    && let Some(hid) = self.active_thread_host_id()
                {
                    self.active_thread_by_host.insert(hid, tid.clone());
                    if from_composer {
                        self.thread_drafts.remove(tid);
                    }
                }
                if from_composer {
                    self.reply_target = None;
                    self.composer_target_agent = None;
                    self.composer_slash_query = None;
                    self.composer_mention_range = None;
                }
                let run_id = run.run_id.clone();
                self.selected_agent_run_id = Some(run_id.clone());
                self.active_run = Some(run);
                self.active_runs = AGENT_RUNNER.list_active_runs();
                if attached_to_thread || self.threads_loaded {
                    self.threads_loaded = true;
                    self.last_seen_threads_rev = THREAD_STORE.revision();
                    self.threads_cache = THREAD_STORE.list_all_threads();
                }
                if attached_to_thread {
                    self.agent_sub_view = AgentSubView::Chat;
                    self.chat_pinned_to_bottom = true;
                    self.chat_has_unread_below = false;
                    self.pending_chat_scroll_bottom = true;
                    self.pending_chat_restore_offset = None;
                    self.pending_chat_scroll_item = None;
                } else {
                    self.activity_filter_run_id = Some(run_id);
                    self.activity_filter_kind = ActivityFilterKind::All;
                    self.agent_sub_view = AgentSubView::Activity;
                    self.agent_activity_scroll
                        .set_offset(point(px(0.), px(0.)));
                }
                if let Some(window) = clear_input {
                    self.set_agent_composer_value_programmatic(String::new(), window, cx);
                }
                cx.notify();
            }
            Err(e) => self.show_toast(e, "warning", cx),
        }
    }

    fn clear_session_coop_ui_state(&mut self) {
        self.agent_cursors.clear();
        self.selected_agent_run_id = None;
        self.session_coop_snapshot = None;
        self.last_seen_coop_rev = 0;
        self.session_windows_req_gen = self.session_windows_req_gen.wrapping_add(1);
        self.session_windows_cache.clear();
        self.session_windows_loading = false;
        self.session_windows_fetched = false;
        self.session_windows_error = None;
        self.co_agent_composer_open = false;
        self.co_agent_scope = CoAgentScopeDraft::FullDesktop;
    }

    fn clear_session_coop_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_clear_coop_inputs = false;
        self.agent_coop_inputs
            .co_agent_label
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        self.agent_coop_inputs
            .co_agent_goal
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        self.agent_coop_inputs
            .coop_board_note
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
    }

    /// Returns `true` when the Shared Coordination Board view is currently mounted and visible
    /// in the Agent sidebar (prevents hidden `coop_board_note` focus from submitting on Enter).
    pub fn is_coop_board_visible(&self) -> bool {
        self.active_session.is_some()
            && self.show_sidebar
            && self.sidebar_tab == SidebarTab::Agent
            && self.agent_sub_view == AgentSubView::Board
    }

    fn reconcile_selected_agent_run(&mut self) {
        let Some(sid) = self.active_session_id.as_deref() else {
            self.selected_agent_run_id = None;
            return;
        };
        if let Some(ref sel) = self.selected_agent_run_id {
            let live_on_session = self
                .active_runs
                .iter()
                .any(|r| r.session_id == sid && &r.run_id == sel && r.status.is_live());
            if !live_on_session {
                self.selected_agent_run_id = None;
            }
        }
    }

    pub fn active_session_live_runs(&self) -> Vec<&AgentRunState> {
        let Some(sid) = self.active_session_id.as_deref() else {
            return Vec::new();
        };
        self.active_runs
            .iter()
            .filter(|r| r.session_id == sid && r.status.is_live())
            .collect()
    }

    pub fn max_agents_per_session(&self) -> u32 {
        self.sanitized_config
            .agent
            .max_agents_per_session
            .clamp(1, MAX_AGENTS_PER_SESSION_HARD_CAP)
    }

    pub fn set_max_agents_per_session(&mut self, max_agents: u32, cx: &mut Context<Self>) {
        let clamped = max_agents.clamp(1, MAX_AGENTS_PER_SESSION_HARD_CAP);
        if self.sanitized_config.agent.max_agents_per_session == clamped {
            return;
        }
        self.sanitized_config.agent = CONFIG_STORE.update_agent_defaults(json!({
            "maxAgentsPerSession": clamped,
        }));
        self.last_seen_config_rev = CONFIG_STORE.config_revision();
        if clamped == 1 {
            self.co_agent_composer_open = false;
        }
        cx.notify();
    }

    pub fn select_agent_run(&mut self, run_id: Option<String>, cx: &mut Context<Self>) {
        self.selected_agent_run_id = run_id;
        self.active_run = self.active_session_id.as_deref().and_then(|sid| {
            pick_active_run_for_session(
                &self.active_runs,
                sid,
                self.selected_agent_run_id.as_deref(),
            )
            .cloned()
        });
        cx.notify();
    }

    pub fn refresh_session_windows_async(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let sid = sess.id.clone();
        self.session_windows_req_gen = self.session_windows_req_gen.wrapping_add(1);
        let req_gen = self.session_windows_req_gen;
        self.session_windows_loading = true;
        self.session_windows_error = None;
        let rt = self.tokio_rt.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { sess.list_remote_windows().await })
                .await
                .unwrap_or_else(|e| Err(format!("Window list task failed: {e}")));
            let _ = this.update(cx, |this, cx| {
                if this.session_windows_req_gen != req_gen
                    || this.active_session_id.as_deref() != Some(sid.as_str())
                {
                    return;
                }
                this.session_windows_loading = false;
                match res {
                    Ok(wins) => {
                        this.session_windows_cache = wins;
                        this.session_windows_fetched = true;
                        this.session_windows_error = None;
                    }
                    Err(err) => {
                        this.session_windows_cache.clear();
                        this.session_windows_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_co_agent_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref sess) = self.active_session else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let live_count = self.active_session_live_runs().len();
        let max_agents = self.max_agents_per_session() as usize;
        if live_count >= max_agents {
            self.show_toast(
                format!(
                    "Active session already at max concurrent agents ({live_count}/{max_agents}). Increase limit in Providers."
                ),
                "warning",
                cx,
            );
            return;
        }
        self.agent_sub_view = AgentSubView::Board;
        self.agent_board_scroll.set_offset(point(px(0.), px(0.)));
        self.co_agent_composer_open = true;
        if sess.get_info().window_control_supported && !self.session_windows_loading {
            self.refresh_session_windows_async(cx);
        }
        let focus_h = self.agent_coop_inputs.co_agent_goal.focus_handle(cx);
        window.focus(&focus_h, cx);
        cx.notify();
    }

    pub fn close_co_agent_composer(&mut self, cx: &mut Context<Self>) {
        self.co_agent_composer_open = false;
        cx.notify();
    }

    pub fn submit_co_agent_spawn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _tokio_guard = self.tokio_rt.enter();
        let Some(sess_id) = self.active_session_id.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let goal = self
            .agent_coop_inputs
            .co_agent_goal
            .read(cx)
            .value()
            .trim()
            .to_string();
        if goal.is_empty() {
            self.show_toast("Enter a subtask goal for the co-agent", "warning", cx);
            return;
        }
        let raw_label = self
            .agent_coop_inputs
            .co_agent_label
            .read(cx)
            .value()
            .trim()
            .to_string();
        let agent_label = (!raw_label.is_empty()).then_some(raw_label);

        let (workspace_region, workspace_region_name, target_window) = match &self.co_agent_scope {
            CoAgentScopeDraft::FullDesktop => (None, None, None),
            CoAgentScopeDraft::SavedRegion(name) => {
                if let Some(reg) = self
                    .active_host_regions
                    .iter()
                    .find(|r| r.name.eq_ignore_ascii_case(name))
                {
                    // Pass `workspace_region: None` + `workspace_region_name: Some(name)` so
                    // `AgentRunner::start_run` resolves live host coordinates AND preserves the
                    // region name for Run Card badges & Viewport workspace labels.
                    (None, Some(reg.name.clone()), None)
                } else {
                    self.co_agent_scope = CoAgentScopeDraft::FullDesktop;
                    self.show_toast(
                        "Selected saved region no longer exists on this host.",
                        "warning",
                        cx,
                    );
                    cx.notify();
                    return;
                }
            }
            CoAgentScopeDraft::Window {
                hwnd,
                title,
                process_name,
            } => (
                None,
                None,
                Some(AgentWindowTarget {
                    hwnd: *hwnd,
                    title: Some(title.clone()),
                    process_name: process_name.clone(),
                }),
            ),
        };

        let active_thread_id = self.resolve_or_create_active_thread_id();
        match AGENT_RUNNER.start_run(StartAgentRunInput {
            session_id: sess_id,
            goal,
            display_goal: None,
            provider: None,
            autonomy_mode: Some(self.agent_autonomy_mode),
            max_steps: Some(self.agent_max_steps),
            grid_overlay: Some(self.agent_grid_overlay),
            parent_run_id: None,
            agent_label,
            agent_color: None,
            workspace_region,
            workspace_region_name,
            target_window,
            thread_id: active_thread_id,
            ..Default::default()
        }) {
            Ok(run) => {
                let lbl = run
                    .agent_label
                    .clone()
                    .unwrap_or_else(|| "Co-Agent".to_string());
                if let Some(ref tid) = run.thread_id
                    && let Some(hid) = self.active_thread_host_id()
                {
                    self.active_thread_by_host.insert(hid, tid.clone());
                    self.threads_loaded = true;
                }
                self.selected_agent_run_id = Some(run.run_id.clone());
                self.co_agent_composer_open = false;
                self.co_agent_scope = CoAgentScopeDraft::FullDesktop;
                self.agent_coop_inputs
                    .co_agent_label
                    .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                self.agent_coop_inputs
                    .co_agent_goal
                    .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                self.show_toast(format!("Spawned {lbl}"), "info", cx);
                self.refresh_all_snapshots(cx);
            }
            Err(err) => self.show_toast(err, "warning", cx),
        }
    }

    pub fn submit_coop_board_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let note = self
            .agent_coop_inputs
            .coop_board_note
            .read(cx)
            .value()
            .trim()
            .to_string();
        if note.is_empty() {
            return;
        }
        match sess.coop().post_board_note(
            None,
            "Operator",
            "#f2f2f2",
            CoopBoardKind::Operator,
            None,
            &note,
        ) {
            Ok(_) => {
                sess.broadcast_coop_board_update();
                self.agent_coop_inputs
                    .coop_board_note
                    .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                self.last_seen_coop_rev = sess.coop().revision();
                self.session_coop_snapshot = Some(sess.coop().full_snapshot());
                cx.notify();
            }
            Err(err) => self.show_toast(err, "warning", cx),
        }
    }

    pub fn clear_coop_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        sess.coop().clear_board();
        sess.broadcast_coop_board_update();
        self.last_seen_coop_rev = sess.coop().revision();
        self.session_coop_snapshot = Some(sess.coop().full_snapshot());
        if !self.is_coop_board_visible()
            && self
                .agent_coop_inputs
                .coop_board_note
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            self.restore_viewport_focus_if_unblocked(window, cx);
        }
        cx.notify();
    }

    pub fn stop_agent_run_for_session(
        &mut self,
        session_id: &str,
        show_takeover_toast: bool,
        cx: &mut Context<Self>,
    ) {
        let stopped = AGENT_RUNNER.stop_run_for_session(session_id);
        if !stopped.is_empty() && show_takeover_toast {
            self.show_toast(
                if stopped.len() > 1 {
                    format!("Stopped {} agents — human takeover", stopped.len())
                } else {
                    "Agent stopped — human takeover".to_string()
                },
                "warning",
                cx,
            );
        }
        self.refresh_all_snapshots(cx);
    }

    pub fn stop_agent_run_by_id(&mut self, run_id: &str, cx: &mut Context<Self>) {
        let has_live_children = self
            .active_runs
            .iter()
            .any(|r| r.parent_run_id.as_deref() == Some(run_id) && r.status.is_live());
        if has_live_children {
            let stopped = AGENT_RUNNER.stop_run_and_children_by_id(run_id);
            if !stopped.is_empty() {
                let kids = stopped.len().saturating_sub(1);
                self.show_toast(
                    format!("Stopped lead agent and {kids} co-agent(s)"),
                    "warning",
                    cx,
                );
            }
        } else if AGENT_RUNNER.stop_run_by_id(run_id).is_some() {
            self.show_toast("Agent run stopped", "warning", cx);
        }
        self.refresh_all_snapshots(cx);
    }

    /// Switches the active viewport to `session_id` (if still open) and optionally opens the Agent sidebar.
    pub fn jump_to_session(
        &mut self,
        session_id: &str,
        open_agent_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_session_id.as_deref() != Some(session_id) {
            if let Some(sess) = SESSION_MANAGER.get_session(session_id) {
                self.attach_session(sess, window, cx);
            } else {
                self.show_toast("That session is no longer open", "warning", cx);
                return;
            }
        }
        if open_agent_tab {
            self.show_sidebar = true;
            self.sidebar_tab = SidebarTab::Agent;
            self.pending_chat_restore_offset = None;
            self.pending_chat_scroll_item = None;
            self.pending_chat_scroll_bottom = true;
            self.chat_pinned_to_bottom = true;
        }
        cx.notify();
    }

    /// Resolves a unified cross-session Co-Pilot (`AgentStep`) or external MCP (`McpCall`) approval.
    pub fn resolve_unified_approval(
        &mut self,
        item: &PendingApprovalItem,
        approved: bool,
        cx: &mut Context<Self>,
    ) {
        let resolved = match item.kind {
            PendingApprovalKind::AgentStep => AGENT_RUNNER.resolve_approval(&item.item_id, approved),
            PendingApprovalKind::McpCall => SESSION_MANAGER
                .get_session(&item.session_id)
                .is_some_and(|s| s.resolve_mcp_approval(&item.item_id, approved)),
        };
        if resolved {
            let verb = if approved { "Approved" } else { "Denied" };
            self.show_toast(
                format!("{verb} on {}: {}", item.host_name, item.action_summary),
                if approved { "info" } else { "warning" },
                cx,
            );
        }
        self.refresh_all_snapshots(cx);
    }

    // ==================== Multi-Host Fleet Playbook Dispatch ====================

    pub fn fleet_eligible_hosts(&self) -> Vec<HostPublicConfig> {
        let show_sandbox = self.is_sandbox_enabled();
        self.hosts
            .iter()
            .filter(|h| show_sandbox || h.protocol != HostProtocol::Sandbox)
            .cloned()
            .collect()
    }

    fn build_fleet_param_fields(
        pb: &Playbook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Vec<(PlaybookParam, Entity<InputState>)>, Vec<gpui::Subscription>) {
        let mut subscriptions = Vec::new();
        let fields = pb
            .params
            .iter()
            .map(|p| {
                let initial = if p.secret {
                    String::new()
                } else {
                    p.default_value.clone().unwrap_or_default()
                };
                let ph = p
                    .description
                    .clone()
                    .unwrap_or_else(|| format!("Enter {}", p.label.as_deref().unwrap_or(&p.name)));
                let input = single_input(&ph, &initial, p.secret, window, cx);
                subscriptions.push(cx.subscribe_in(
                    &input,
                    window,
                    |this, _, evt: &InputEvent, _, cx| {
                        if matches!(evt, InputEvent::PressEnter { .. }) {
                            this.submit_fleet_dispatch(cx);
                        }
                    },
                ));
                (p.clone(), input)
            })
            .collect::<Vec<_>>();
        (fields, subscriptions)
    }

    pub fn open_fleet_dispatch(
        &mut self,
        playbook_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .playbook_recording
            .as_ref()
            .is_some_and(|r| r.mode == RecorderUiMode::Review)
        {
            self.show_toast(
                "Save or discard your recorded workflow before opening Fleet Dispatch",
                "warning",
                cx,
            );
            return;
        }
        self.refresh_playbooks_cache();
        let target_pb = playbook_id
            .as_deref()
            .and_then(|id| self.playbooks.iter().find(|p| p.id == id))
            .or_else(|| self.playbooks.first())
            .cloned();
        let Some(pb) = target_pb else {
            self.show_toast("Create a Playbook first before starting a Fleet dispatch", "warning", cx);
            return;
        };

        let eligible = self.fleet_eligible_hosts();
        if eligible.is_empty() {
            self.show_toast("Add at least one Windows PC before starting a Fleet dispatch", "warning", cx);
            return;
        }

        // Pre-select the playbook's scoped host if host-scoped; otherwise pre-select connected
        // saved hosts (or up to 4 eligible hosts when none are connected yet).
        let mut selected = HashSet::new();
        if let Some(ref scoped_hid) = pb.host_id
            && eligible.iter().any(|h| &h.id == scoped_hid)
        {
            selected.insert(scoped_hid.clone());
        } else {
            let connected_ids: HashSet<&str> = self
                .sessions
                .iter()
                .filter(|s| s.connected)
                .map(|s| s.host_id.as_str())
                .collect();
            for h in &eligible {
                if connected_ids.contains(h.id.as_str()) && selected.len() < MAX_FLEET_TARGETS {
                    selected.insert(h.id.clone());
                }
            }
            if selected.is_empty() {
                for h in eligible.iter().take(4.min(MAX_FLEET_TARGETS)) {
                    selected.insert(h.id.clone());
                }
            }
        }

        let (fields, subscriptions) = Self::build_fleet_param_fields(&pb, window, cx);
        if let Some((_, first)) = fields.first() {
            first.update(cx, |s, cx| s.focus(window, cx));
        }

        self.close_playbook_editor(cx);
        self.playbook_runner = None;
        self.fleet_drawer = Some(FleetDispatchUiState {
            playbook_id: pb.id,
            selected_host_ids: selected,
            fields,
            _subscriptions: subscriptions,
            error: None,
        });
        if self.active_session.is_some() {
            self.show_sidebar = true;
            self.sidebar_tab = SidebarTab::Agent;
            self.agent_sub_view = AgentSubView::Playbooks;
            self.agent_playbooks_scroll
                .set_offset(point(px(0.), px(0.)));
        }
        cx.notify();
    }

    pub fn select_fleet_playbook(
        &mut self,
        playbook_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pb) = self.playbooks.iter().find(|p| p.id == playbook_id).cloned() else {
            return;
        };
        let (fields, subscriptions) = Self::build_fleet_param_fields(&pb, window, cx);
        if let Some((_, first)) = fields.first() {
            first.update(cx, |s, cx| s.focus(window, cx));
        }
        if let Some(ref mut drawer) = self.fleet_drawer {
            drawer.playbook_id = pb.id;
            drawer.fields = fields;
            drawer._subscriptions = subscriptions;
            drawer.error = None;
        }
        cx.notify();
    }

    pub fn toggle_fleet_host(&mut self, host_id: String, cx: &mut Context<Self>) {
        if let Some(ref mut drawer) = self.fleet_drawer {
            if !drawer.selected_host_ids.remove(&host_id) {
                if drawer.selected_host_ids.len() >= MAX_FLEET_TARGETS {
                    drawer.error = Some(format!(
                        "Fleet dispatch supports at most {MAX_FLEET_TARGETS} targets at once."
                    ));
                } else {
                    drawer.selected_host_ids.insert(host_id);
                    drawer.error = None;
                }
            } else {
                drawer.error = None;
            }
            cx.notify();
        }
    }

    pub fn select_all_fleet_hosts(&mut self, cx: &mut Context<Self>) {
        let eligible = self.fleet_eligible_hosts();
        if let Some(ref mut drawer) = self.fleet_drawer {
            drawer.selected_host_ids = eligible
                .into_iter()
                .take(MAX_FLEET_TARGETS)
                .map(|h| h.id)
                .collect();
            drawer.error = None;
            cx.notify();
        }
    }

    pub fn clear_fleet_hosts(&mut self, cx: &mut Context<Self>) {
        if let Some(ref mut drawer) = self.fleet_drawer {
            drawer.selected_host_ids.clear();
            drawer.error = None;
            cx.notify();
        }
    }

    pub fn close_fleet_dispatch(&mut self, cx: &mut Context<Self>) {
        if self.fleet_drawer.take().is_some() {
            cx.notify();
        }
    }

    pub fn submit_fleet_dispatch(&mut self, cx: &mut Context<Self>) {
        let _tokio_guard = self.tokio_rt.enter();
        let Some(drawer) = self.fleet_drawer.as_ref() else {
            return;
        };
        let pb_id = drawer.playbook_id.clone();
        let eligible_order: Vec<String> = self
            .fleet_eligible_hosts()
            .into_iter()
            .filter(|h| drawer.selected_host_ids.contains(&h.id))
            .map(|h| h.id)
            .collect();
        if eligible_order.is_empty() {
            if let Some(ref mut d) = self.fleet_drawer {
                d.error = Some("Select at least one Windows PC target.".into());
            }
            cx.notify();
            return;
        }
        let mut supplied = HashMap::with_capacity(drawer.fields.len());
        for (param, ent) in &drawer.fields {
            supplied.insert(param.name.clone(), ent.read(cx).value().to_string());
        }

        // Preserve any explicit autonomyMode/maxSteps pinned on a Prompt playbook (never silently
        // escalate an `Ask` or `Confirm` playbook to `Autonomous`!), only falling back to composer
        // defaults when the playbook leaves them as `None`.
        let (pb_autonomy, pb_max_steps) = self
            .playbooks
            .iter()
            .find(|p| p.id == pb_id)
            .map(|pb| match &pb.kind {
                PlaybookKind::Prompt {
                    autonomy_mode,
                    max_steps,
                    ..
                } => (*autonomy_mode, *max_steps),
                PlaybookKind::ActionSequence { .. } => (None, None),
            })
            .unwrap_or((None, None));

        // Human operator explicitly selected target hosts in the Fleet UI -> allow_cross_host = true
        match FLEET_DISPATCHER.start_dispatch(FleetRunInput {
            playbook_id: pb_id,
            host_ids: eligible_order,
            params: supplied,
            autonomy_mode: pb_autonomy.or(Some(self.agent_autonomy_mode)),
            max_steps: pb_max_steps.or(Some(self.agent_max_steps)),
            connect_timeout_ms: None,
            allow_cross_host: true,
        }) {
            Ok(dispatch) => {
                let target_count = dispatch.targets.len();
                let pb_name = dispatch.playbook_name.clone();
                self.fleet_drawer = None;
                self.fleet_runs = FLEET_DISPATCHER.list_dispatches();
                self.show_toast(
                    format!(
                        "Fleet dispatch \"{pb_name}\" started across {target_count} host{}",
                        if target_count == 1 { "" } else { "s" }
                    ),
                    "info",
                    cx,
                );
                self.refresh_all_snapshots(cx);
            }
            Err(err) => {
                if let Some(ref mut d) = self.fleet_drawer {
                    d.error = Some(err.to_string());
                }
                cx.notify();
            }
        }
    }

    pub fn cancel_fleet_dispatch(&mut self, dispatch_id: String, cx: &mut Context<Self>) {
        if FLEET_DISPATCHER.cancel_dispatch(&dispatch_id).is_some() {
            self.show_toast("Fleet dispatch cancelled", "warning", cx);
        }
        self.refresh_all_snapshots(cx);
    }

    pub fn dismiss_fleet_dispatch(&mut self, dispatch_id: String, cx: &mut Context<Self>) {
        if FLEET_DISPATCHER.dismiss_dispatch(&dispatch_id) {
            self.refresh_all_snapshots(cx);
        }
    }

    // ==================== Playbooks & Reusable Workflows ====================

    pub fn refresh_playbooks_cache(&mut self) -> bool {
        let latest = CONFIG_STORE.list_playbooks(None);
        if self.playbooks == latest {
            return false;
        }
        self.playbooks = latest;
        if let Some(ref runner) = self.playbook_runner
            && !self.playbooks.iter().any(|p| p.id == runner.playbook_id)
        {
            self.playbook_runner = None;
        }
        if let Some(ref fleet) = self.fleet_drawer
            && !self.playbooks.iter().any(|p| p.id == fleet.playbook_id)
        {
            self.fleet_drawer = None;
        }
        true
    }

    pub fn active_saved_host_id(&self) -> Option<String> {
        let active_id = self.active_session_id.as_deref()?;
        let info = self.sessions.iter().find(|s| s.id == active_id)?;
        self.hosts
            .iter()
            .find(|h| h.id == info.host_id)
            .map(|h| h.id.clone())
    }

    pub fn sync_playbook_editor_params(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let body = self.playbook_editor_inputs.body.read(cx).value().to_string();
        let names = match self.playbook_editor_kind {
            PlaybookEditorKind::Prompt => extract_template_placeholders(&body),
            PlaybookEditorKind::ActionSequence => {
                match serde_json::from_str::<Vec<ActionSequenceStepInput>>(&body) {
                    Ok(steps) => extract_sequence_placeholders(&steps),
                    Err(_) => extract_template_placeholders(&body),
                }
            }
        };

        let mut existing: HashMap<String, PlaybookEditorParamDraft> = self
            .playbook_editor_params
            .drain(..)
            .map(|d| (d.name.clone(), d))
            .collect();
        let mut next = Vec::with_capacity(names.len());
        for name in names
            .into_iter()
            .take(versyxdesk_core::playbooks::MAX_PLAYBOOK_PARAMS)
        {
            if let Some(prev) = existing
                .remove(&name)
                .or_else(|| self.playbook_editor_param_stash.remove(&name))
            {
                next.push(prev);
            } else {
                let default_input = single_input(
                    &format!("Default for {name} (optional)"),
                    "",
                    false,
                    window,
                    cx,
                );
                next.push(PlaybookEditorParamDraft {
                    name,
                    label: None,
                    description: None,
                    required: true,
                    secret: false,
                    default_input,
                });
            }
        }
        // Stash temporarily removed drafts until editor closes so editing `{{name}}` mid-typing
        // never wipes flags or defaults.
        for (k, v) in existing {
            if self.playbook_editor_param_stash.len() < 32 {
                self.playbook_editor_param_stash.insert(k, v);
            }
        }
        self.playbook_editor_params = next;
        cx.notify();
    }

    pub fn open_new_playbook_editor(
        &mut self,
        prefill_prompt: Option<String>,
        prefill_name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .playbook_recording
            .as_ref()
            .is_some_and(|r| r.mode == RecorderUiMode::Review)
        {
            self.show_toast(
                "Save or discard your recorded workflow before opening the Playbook editor",
                "warning",
                cx,
            );
            return;
        }
        self.playbook_runner = None;
        self.fleet_drawer = None;
        self.playbook_editor_open = true;
        self.playbook_editor_id = None;
        self.playbook_editor_host_id = None;
        self.playbook_editor_tags.clear();
        self.playbook_editor_autonomy_mode = None;
        self.playbook_editor_max_steps = None;
        self.playbook_editor_settle_ms = None;
        self.playbook_editor_kind = PlaybookEditorKind::Prompt;
        self.playbook_editor_pause_before_submit = true;
        self.playbook_editor_params.clear();
        self.playbook_editor_param_stash.clear();

        let name_val = prefill_name.unwrap_or_default();
        let body_val = prefill_prompt.unwrap_or_default();
        self.playbook_editor_inputs
            .name
            .update(cx, |s, cx| s.set_value(name_val, window, cx));
        self.playbook_editor_inputs
            .description
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        self.playbook_editor_inputs
            .body
            .update(cx, |s, cx| s.set_value(body_val, window, cx));
        self.sync_playbook_editor_params(window, cx);
        self.show_sidebar = true;
        self.sidebar_tab = SidebarTab::Agent;
        self.agent_sub_view = AgentSubView::Playbooks;
        self.agent_playbooks_scroll
            .set_offset(point(px(0.), px(0.)));
        self.playbook_editor_inputs
            .name
            .update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    pub fn open_edit_playbook_editor(
        &mut self,
        pb: &Playbook,
        duplicate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .playbook_recording
            .as_ref()
            .is_some_and(|r| r.mode == RecorderUiMode::Review)
        {
            self.show_toast(
                "Save or discard your recorded workflow before editing a Playbook",
                "warning",
                cx,
            );
            return;
        }
        self.playbook_runner = None;
        self.fleet_drawer = None;
        self.playbook_editor_open = true;
        self.playbook_editor_id = if duplicate || pb.builtin {
            None
        } else {
            Some(pb.id.clone())
        };
        // Preserve original host scope verbatim so editing a host-scoped playbook while connected
        // elsewhere or disconnected never silently turns it Global!
        self.playbook_editor_host_id = pb.host_id.clone();
        self.playbook_editor_tags = pb.tags.clone();
        self.playbook_editor_param_stash.clear();

        let name_val = if duplicate || pb.builtin {
            format!("{} (Copy)", pb.name)
        } else {
            pb.name.clone()
        };
        let desc_val = pb.description.clone().unwrap_or_default();
        let body_val = match &pb.kind {
            PlaybookKind::Prompt {
                prompt,
                autonomy_mode,
                max_steps,
            } => {
                self.playbook_editor_kind = PlaybookEditorKind::Prompt;
                self.playbook_editor_autonomy_mode = *autonomy_mode;
                self.playbook_editor_max_steps = *max_steps;
                self.playbook_editor_settle_ms = None;
                self.playbook_editor_pause_before_submit = true;
                prompt.clone()
            }
            PlaybookKind::ActionSequence {
                steps,
                pause_before_submit,
                settle_ms,
            } => {
                self.playbook_editor_kind = PlaybookEditorKind::ActionSequence;
                self.playbook_editor_autonomy_mode = None;
                self.playbook_editor_max_steps = None;
                self.playbook_editor_settle_ms = *settle_ms;
                self.playbook_editor_pause_before_submit = *pause_before_submit;
                serde_json::to_string_pretty(steps).unwrap_or_else(|_| "[]".into())
            }
        };

        self.playbook_editor_inputs
            .name
            .update(cx, |s, cx| s.set_value(name_val, window, cx));
        self.playbook_editor_inputs
            .description
            .update(cx, |s, cx| s.set_value(desc_val, window, cx));
        self.playbook_editor_inputs
            .body
            .update(cx, |s, cx| s.set_value(body_val, window, cx));

        self.playbook_editor_params = pb
            .params
            .iter()
            .map(|p| {
                let default_str = if p.secret {
                    String::new()
                } else {
                    p.default_value.clone().unwrap_or_default()
                };
                let default_input = single_input(
                    &format!("Default for {} (optional)", p.name),
                    &default_str,
                    false,
                    window,
                    cx,
                );
                PlaybookEditorParamDraft {
                    name: p.name.clone(),
                    label: p.label.clone(),
                    description: p.description.clone(),
                    required: p.required,
                    secret: p.secret,
                    default_input,
                }
            })
            .collect();
        self.sync_playbook_editor_params(window, cx);
        self.show_sidebar = true;
        self.sidebar_tab = SidebarTab::Agent;
        self.agent_sub_view = AgentSubView::Playbooks;
        self.agent_playbooks_scroll
            .set_offset(point(px(0.), px(0.)));
        self.playbook_editor_inputs
            .name
            .update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    pub fn set_playbook_editor_kind(
        &mut self,
        kind: PlaybookEditorKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.playbook_editor_kind == kind {
            return;
        }
        self.playbook_editor_kind = kind;
        let current_body = self.playbook_editor_inputs.body.read(cx).value().to_string();
        if kind == PlaybookEditorKind::ActionSequence && current_body.trim().is_empty() {
            let starter = serde_json::to_string_pretty(&json!([
                { "action": "hotkey", "args": { "keys": ["Win", "r"] }, "delayAfterMs": 350 },
                { "action": "type_text", "args": { "text": "{{command}}", "submit": true } }
            ]))
            .unwrap_or_default();
            self.playbook_editor_inputs
                .body
                .update(cx, |s, cx| s.set_value(starter, window, cx));
        }
        self.sync_playbook_editor_params(window, cx);
        cx.notify();
    }

    pub fn close_playbook_editor(&mut self, cx: &mut Context<Self>) {
        self.playbook_editor_open = false;
        self.playbook_editor_id = None;
        self.playbook_editor_host_id = None;
        self.playbook_editor_tags.clear();
        self.playbook_editor_autonomy_mode = None;
        self.playbook_editor_max_steps = None;
        self.playbook_editor_settle_ms = None;
        self.playbook_editor_params.clear();
        self.playbook_editor_param_stash.clear();
        cx.notify();
    }

    pub fn save_playbook_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_playbook_editor_params(window, cx);
        let name = self.playbook_editor_inputs.name.read(cx).value().to_string();
        let description = self
            .playbook_editor_inputs
            .description
            .read(cx)
            .value()
            .to_string();
        let body = self.playbook_editor_inputs.body.read(cx).value().to_string();
        let host_id = self.playbook_editor_host_id.clone();

        let kind = match self.playbook_editor_kind {
            PlaybookEditorKind::Prompt => PlaybookKind::Prompt {
                prompt: body,
                autonomy_mode: self.playbook_editor_autonomy_mode,
                max_steps: self.playbook_editor_max_steps,
            },
            PlaybookEditorKind::ActionSequence => {
                match serde_json::from_str::<Vec<ActionSequenceStepInput>>(&body) {
                    Ok(steps) => PlaybookKind::ActionSequence {
                        steps,
                        pause_before_submit: self.playbook_editor_pause_before_submit,
                        settle_ms: self.playbook_editor_settle_ms.or(Some(250)),
                    },
                    Err(err) => {
                        self.show_toast(
                            format!("Invalid Action Sequence JSON: {err}"),
                            "warning",
                            cx,
                        );
                        return;
                    }
                }
            }
        };

        let params: Vec<PlaybookParam> = self
            .playbook_editor_params
            .iter()
            .map(|d| {
                let default_value = if d.secret {
                    None
                } else {
                    let v = d.default_input.read(cx).value().to_string();
                    (!v.is_empty()).then_some(v)
                };
                PlaybookParam {
                    name: d.name.clone(),
                    label: d.label.clone(),
                    description: d.description.clone(),
                    default_value,
                    required: d.required,
                    secret: d.secret,
                }
            })
            .collect();

        let input = UpsertPlaybookInput {
            id: self.playbook_editor_id.clone(),
            name,
            description: (!description.trim().is_empty()).then_some(description),
            host_id,
            tags: self.playbook_editor_tags.clone(),
            params,
            kind,
        };

        match CONFIG_STORE.upsert_playbook(input) {
            Ok(saved) => {
                self.playbooks = CONFIG_STORE.list_playbooks(None);
                self.close_playbook_editor(cx);
                self.show_toast(format!("Saved playbook \"{}\"", saved.name), "info", cx);
            }
            Err(err) => {
                self.show_toast(err, "warning", cx);
            }
        }
    }

    pub fn request_or_confirm_delete_playbook(&mut self, id: String, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Some((ref pending_id, exp)) = self.pending_delete_playbook
            && pending_id == &id
            && now < exp
        {
            self.pending_delete_playbook = None;
            match CONFIG_STORE.delete_playbook(&id) {
                Ok(true) => {
                    self.playbooks = CONFIG_STORE.list_playbooks(None);
                    if self
                        .playbook_runner
                        .as_ref()
                        .is_some_and(|r| r.playbook_id == id)
                    {
                        self.playbook_runner = None;
                    }
                    if self.playbook_editor_id.as_deref() == Some(id.as_str()) {
                        self.close_playbook_editor(cx);
                    }
                    self.show_toast("Playbook deleted", "info", cx);
                }
                Ok(false) => {}
                Err(e) => self.show_toast(e, "warning", cx),
            }
            cx.notify();
            return;
        }
        self.pending_delete_playbook = Some((id, now + Duration::from_secs(4)));
        cx.notify();
    }

    pub fn trigger_playbook(
        &mut self,
        pb: &Playbook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .playbook_recording
            .as_ref()
            .is_some_and(|r| r.mode == RecorderUiMode::Review)
        {
            self.show_toast(
                "Save or discard your recorded workflow before running another Playbook",
                "warning",
                cx,
            );
            return;
        }
        if self.active_session.is_none() {
            if let PlaybookKind::Prompt { ref prompt, .. } = pb.kind {
                self.set_agent_composer_value_programmatic(prompt.clone(), window, cx);
                if let Some(tid) = self.active_thread().map(|t| t.id.clone())
                    && !self.is_viewing_readonly_other_host_thread()
                {
                    if prompt.is_empty() {
                        self.thread_drafts.remove(&tid);
                    } else {
                        self.thread_drafts.insert(tid, prompt.clone());
                    }
                }
            }
            self.show_toast(
                if self.is_sandbox_enabled() {
                    "Launch Sandbox or connect a PC first"
                } else {
                    "Connect to a Windows target first"
                },
                "warning",
                cx,
            );
            return;
        }

        if let Some(ref scoped_hid) = pb.host_id
            && let Some(ref sess) = self.active_session
            && scoped_hid != &sess.host.id
        {
            let target_name = self
                .hosts
                .iter()
                .find(|h| &h.id == scoped_hid)
                .map(|h| h.name.as_str())
                .unwrap_or(scoped_hid.as_str());
            self.show_toast(
                format!(
                    "\"{}\" is scoped to \"{}\". Switch to that host or duplicate it to re-scope.",
                    pb.name, target_name
                ),
                "warning",
                cx,
            );
            return;
        }

        if !pb.params.is_empty() {
            let mut subscriptions = Vec::with_capacity(pb.params.len());
            let fields = pb
                .params
                .iter()
                .map(|p| {
                    let placeholder = p
                        .description
                        .as_deref()
                        .or(p.label.as_deref())
                        .unwrap_or(&p.name);
                    let init_val = if p.secret {
                        ""
                    } else {
                        p.default_value.as_deref().unwrap_or("")
                    };
                    let input = single_input(placeholder, init_val, p.secret, window, cx);
                    subscriptions.push(cx.subscribe_in(
                        &input,
                        window,
                        |this, _, evt: &InputEvent, _window, cx| {
                            if matches!(evt, InputEvent::PressEnter { .. }) {
                                this.suppress_enter_keyup();
                                this.submit_playbook_runner(cx);
                            }
                        },
                    ));
                    (p.clone(), input)
                })
                .collect::<Vec<_>>();
            if let Some((_, first)) = fields.first() {
                first.update(cx, |s, cx| s.focus(window, cx));
            }
            self.close_playbook_editor(cx);
            self.fleet_drawer = None;
            self.show_sidebar = true;
            self.sidebar_tab = SidebarTab::Agent;
            self.agent_sub_view = AgentSubView::Playbooks;
            self.agent_playbooks_scroll
                .set_offset(point(px(0.), px(0.)));
            self.playbook_runner = Some(PlaybookRunnerState {
                playbook_id: pb.id.clone(),
                fields,
                _subscriptions: subscriptions,
            });
            cx.notify();
            return;
        }

        self.execute_playbook_with_params(pb, HashMap::new(), cx);
    }

    pub fn submit_playbook_runner(&mut self, cx: &mut Context<Self>) {
        let Some(runner) = self.playbook_runner.as_ref() else {
            return;
        };
        let pb_id = runner.playbook_id.clone();
        let mut supplied = HashMap::with_capacity(runner.fields.len());
        for (param, ent) in &runner.fields {
            supplied.insert(param.name.clone(), ent.read(cx).value().to_string());
        }
        let Some(pb) = self.playbooks.iter().find(|p| p.id == pb_id).cloned() else {
            self.playbook_runner = None;
            cx.notify();
            return;
        };
        self.execute_playbook_with_params(&pb, supplied, cx);
    }

    pub fn execute_playbook_with_params(
        &mut self,
        pb: &Playbook,
        supplied: HashMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };

        if let Some(ref scoped_hid) = pb.host_id
            && scoped_hid != &session.host.id
        {
            let target_name = self
                .hosts
                .iter()
                .find(|h| &h.id == scoped_hid)
                .map(|h| h.name.as_str())
                .unwrap_or(scoped_hid.as_str());
            self.playbook_runner = None;
            self.show_toast(
                format!(
                    "\"{}\" is scoped to \"{}\". Switch to that host or duplicate it to re-scope.",
                    pb.name, target_name
                ),
                "warning",
                cx,
            );
            cx.notify();
            return;
        }

        let rendered = match render_playbook_for_execution(pb, &supplied) {
            Ok(r) => r,
            Err(err) => {
                self.show_toast(err, "warning", cx);
                return;
            }
        };

        match rendered {
            RenderedPlaybook::Prompt {
                prompt,
                autonomy_mode,
                max_steps,
                display_summary,
            } => {
                let live_count = self.active_session_live_runs().len();
                let max_agents = self.max_agents_per_session() as usize;
                if live_count >= max_agents {
                    self.show_toast(
                        if max_agents == 1 {
                            "Stop the active agent run before launching another playbook."
                                .to_string()
                        } else {
                            format!(
                                "Session already at max concurrent agents ({live_count}/{max_agents}). Stop an agent before launching another playbook."
                            )
                        },
                        "warning",
                        cx,
                    );
                    return;
                }
                self.playbook_runner = None;
                let mode = autonomy_mode.unwrap_or(self.agent_autonomy_mode);
                // Only pass `display_goal` when the playbook has secret parameters so normal
                // prompt playbooks attach cleanly to the active conversation thread, while secret
                // playbooks stay redacted and never persist to plaintext `agent-threads.json`.
                let has_secret_param = pb.params.iter().any(|p| p.secret);
                self.start_agent_run_with_overrides(
                    prompt,
                    has_secret_param.then_some(display_summary),
                    mode,
                    max_steps,
                    false,
                    None,
                    cx,
                );
            }
            RenderedPlaybook::ActionSequence {
                steps,
                pause_before_submit,
                settle_ms,
                redact_text_telemetry,
            } => {
                if self.playbook_sequence_running {
                    self.show_toast("An action sequence playbook is already running.", "warning", cx);
                    return;
                }
                self.playbook_runner = None;
                self.playbook_sequence_running = true;
                let pb_name = pb.name.clone();
                let rt = self.tokio_rt.clone();
                cx.notify();
                cx.spawn(async move |this, cx| {
                    let result = rt
                        .spawn(async move {
                            session
                                .execute_playbook_action_sequence(
                                    steps,
                                    ActionSource::Api,
                                    pause_before_submit,
                                    settle_ms,
                                    false,
                                    redact_text_telemetry,
                                )
                                .await
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.playbook_sequence_running = false;
                        match result {
                            Ok(Ok(seq)) if seq.paused_before_submit => {
                                this.show_toast(
                                    format!(
                                        "\"{pb_name}\" paused before submit ({}/{} steps)",
                                        seq.completed_steps, seq.total_steps
                                    ),
                                    "warning",
                                    cx,
                                );
                            }
                            Ok(Ok(seq)) if seq.ok => {
                                this.show_toast(
                                    format!(
                                        "\"{pb_name}\" completed ({}/{} steps)",
                                        seq.completed_steps, seq.total_steps
                                    ),
                                    "info",
                                    cx,
                                );
                            }
                            Ok(Ok(seq)) => {
                                let err_detail = seq
                                    .steps
                                    .iter()
                                    .find_map(|s| s.error.as_deref())
                                    .unwrap_or("Sequence failed");
                                this.show_toast(
                                    format!("\"{pb_name}\" stopped: {err_detail}"),
                                    "warning",
                                    cx,
                                );
                            }
                            Ok(Err(err)) => {
                                this.show_toast(format!("\"{pb_name}\": {err}"), "warning", cx);
                            }
                            Err(join_err) => {
                                this.show_toast(
                                    format!("Playbook task failed: {join_err}"),
                                    "warning",
                                    cx,
                                );
                            }
                        }
                        this.refresh_all_snapshots(cx);
                    });
                })
                .detach();
            }
        }
    }

    pub fn start_agent_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw_goal = self.agent_goal_input.read(cx).value().to_string();
        let trimmed = raw_goal.trim();
        if trimmed.is_empty() {
            return;
        }
        // If user addressed a currently live co-agent via `@Agent N` (either via the composer chip
        // or a leading `@Agent N` token), steer that live co-agent via the Shared Coordination
        // Board and record the message in the thread instead of spawning a redundant agent slot.
        if self.try_steer_live_co_agent_from_composer(trimmed, window, cx) {
            return;
        }
        self.start_agent_run_with_goal(raw_goal, self.agent_autonomy_mode, Some(window), cx);
    }

    pub fn toggle_agent_ui_automation(&mut self, cx: &mut Context<Self>) {
        self.agent_ui_automation = !self.agent_ui_automation;
        self.sanitized_config.agent =
            CONFIG_STORE.set_ui_automation_for_agent(self.agent_ui_automation);
        cx.notify();
    }

    pub fn submit_agent_goal_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_blocking_modal_or_popover()
            || !self.show_sidebar
            || self.sidebar_tab != SidebarTab::Agent
            || self.agent_sub_view != AgentSubView::Chat
            || self.is_viewing_readonly_other_host_thread()
        {
            return;
        }
        if self.active_session.is_none() {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        }
        let raw_goal = self.agent_goal_input.read(cx).value().to_string();
        let trimmed = raw_goal.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.try_steer_live_co_agent_from_composer(trimmed, window, cx) {
            return;
        }
        let live_count = self.active_session_live_runs().len();
        let max_agents = self.max_agents_per_session() as usize;
        if live_count >= max_agents {
            self.show_toast(
                format!(
                    "Session already at max concurrent agents ({live_count}/{max_agents})."
                ),
                "warning",
                cx,
            );
            return;
        }
        self.start_agent_run_with_goal(raw_goal, self.agent_autonomy_mode, Some(window), cx);
    }

    // ==================== Agent Threads, Sub-Views, Popovers & Scroll ====================

    /// Loads persisted conversation threads off the GPUI UI thread so startup and Vault unlock
    /// never perform synchronous disk reads on the foreground thread.
    pub fn hydrate_threads_async(&mut self, cx: &mut Context<Self>) {
        self.threads_hydrate_gen = self.threads_hydrate_gen.wrapping_add(1);
        let hydrate_gen = self.threads_hydrate_gen;
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (rev, list) = cx
                .background_executor()
                .spawn(async move { (THREAD_STORE.revision(), THREAD_STORE.list_all_threads()) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.vault_status.locked || this.threads_hydrate_gen != hydrate_gen {
                    return;
                }
                if this.threads_loaded && rev < this.last_seen_threads_rev {
                    return;
                }
                this.threads_loaded = true;
                this.last_seen_threads_rev = rev;
                this.threads_cache = list;
                if this.chat_pinned_to_bottom && !this.threads_cache.is_empty() {
                    this.pending_chat_scroll_bottom = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn active_thread_host_id(&self) -> Option<String> {
        if let Some(ref sess) = self.active_session {
            return Some(sess.host.id.clone());
        }
        if let Some(ref mc_hid) = self.mission_control_thread_host_id
            && self
                .threads_cache
                .iter()
                .any(|t| t.host_id == *mc_hid && !t.archived)
        {
            return Some(mc_hid.clone());
        }
        self.threads_cache
            .iter()
            .find(|t| !t.archived)
            .map(|t| t.host_id.clone())
    }

    /// Returns `true` when the user is inspecting an "All Hosts" thread belonging to a host
    /// other than the currently connected session's host (read-only preview mode so the active
    /// session's composer draft and agent runs stay cleanly scoped).
    pub fn is_viewing_readonly_other_host_thread(&self) -> bool {
        let Some(ref other_tid) = self.viewing_other_host_thread_id else {
            return false;
        };
        let Some(ref sess) = self.active_session else {
            return false;
        };
        self.threads_cache
            .iter()
            .find(|t| t.id == *other_tid && !t.archived)
            .is_some_and(|t| t.host_id != sess.host.id)
    }

    pub fn exit_readonly_other_host_thread(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.viewing_other_host_thread_id.is_none() {
            return;
        }
        self.save_current_thread_scroll_offset();
        self.viewing_other_host_thread_id = None;
        self.close_agent_popovers();
        self.chat_has_unread_below = false;
        if let Some(tid) = self.active_thread().map(|t| t.id.clone()) {
            let restored = self.thread_drafts.get(&tid).cloned().unwrap_or_default();
            self.set_agent_composer_value_programmatic(restored, window, cx);
            self.pending_chat_scroll_item = None;
            if let Some(&saved_y) = self.thread_scroll_offsets.get(&tid) {
                self.pending_chat_restore_offset = Some(saved_y);
                self.pending_chat_scroll_bottom = false;
            } else {
                self.pending_chat_restore_offset = None;
                self.pending_chat_scroll_bottom = true;
                self.chat_pinned_to_bottom = true;
            }
        } else {
            self.set_agent_composer_value_programmatic(String::new(), window, cx);
            self.pending_chat_restore_offset = None;
            self.pending_chat_scroll_item = None;
            self.pending_chat_scroll_bottom = true;
            self.chat_pinned_to_bottom = true;
        }
        cx.notify();
    }

    pub fn threads_for_active_host(&self) -> Vec<&ConversationThread> {
        let Some(hid) = self.active_thread_host_id() else {
            return Vec::new();
        };
        self.threads_cache
            .iter()
            .filter(|t| t.host_id == hid && !t.archived)
            .collect()
    }

    pub fn active_thread(&self) -> Option<&ConversationThread> {
        if let Some(ref other_tid) = self.viewing_other_host_thread_id
            && let Some(found) = self
                .threads_cache
                .iter()
                .find(|t| t.id == *other_tid && !t.archived)
        {
            return Some(found);
        }
        let hid = self.active_thread_host_id()?;
        if let Some(sel_id) = self.active_thread_by_host.get(&hid)
            && let Some(found) = self
                .threads_cache
                .iter()
                .find(|t| t.id == *sel_id && t.host_id == hid && !t.archived)
        {
            return Some(found);
        }
        self.threads_cache
            .iter()
            .find(|t| t.host_id == hid && !t.archived)
    }

    fn resolve_or_create_active_thread_id(&mut self) -> Option<String> {
        let hid = self.active_thread_host_id()?;
        if let Some(sel_id) = self.active_thread_by_host.get(&hid).cloned()
            && self
                .threads_cache
                .iter()
                .any(|t| t.id == sel_id && t.host_id == hid && !t.archived)
        {
            return Some(sel_id);
        }
        if let Some(existing_id) = self
            .threads_cache
            .iter()
            .find(|t| t.host_id == hid && !t.archived)
            .map(|t| t.id.clone())
        {
            self.active_thread_by_host.insert(hid, existing_id.clone());
            return Some(existing_id);
        }
        if !self.threads_loaded {
            return None;
        }
        if let Ok(created) = THREAD_STORE.create_thread_in_memory(&hid, None) {
            THREAD_STORE.schedule_persist();
            self.last_seen_threads_rev = THREAD_STORE.revision();
            self.threads_cache = THREAD_STORE.list_all_threads();
            self.active_thread_by_host.insert(hid, created.id.clone());
            return Some(created.id);
        }
        None
    }

    fn active_thread_message_signature(&self) -> Option<(String, usize, u64)> {
        use std::hash::{Hash, Hasher};
        let thr = self.active_thread()?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for m in &thr.messages {
            m.id.hash(&mut h);
            m.content.len().hash(&mut h);
            m.content.hash(&mut h);
            if let Some(ref s) = m.execution_summary {
                std::mem::discriminant(&s.status).hash(&mut h);
                s.step_count.hash(&mut h);
                s.tool_call_count.hash(&mut h);
                s.duration_ms.hash(&mut h);
            }
        }
        Some((thr.id.clone(), thr.messages.len(), h.finish()))
    }

    pub fn close_agent_popovers(&mut self) {
        self.thread_dropdown_open = false;
        self.mcp_gate_popover_open = false;
        self.composer_mode_popover_open = false;
        self.composer_slash_query = None;
        self.composer_mention_range = None;
        self.thread_rename_id = None;
        self.pending_delete_thread = None;
    }

    pub fn set_agent_sub_view(&mut self, view: AgentSubView, cx: &mut Context<Self>) {
        if self.agent_sub_view == AgentSubView::Chat && view != AgentSubView::Chat {
            self.save_current_thread_scroll_offset();
        }
        self.close_agent_popovers();
        self.agent_sub_view = view;
        if view == AgentSubView::Board
            && let Some(ref sid) = self.active_session_id
            && let Some(ref snap) = self.session_coop_snapshot
        {
            self.board_last_seen_rev
                .insert(sid.clone(), snap.revision);
        }
        if view == AgentSubView::Chat
            && let Some(tid) = self.active_thread().map(|t| t.id.clone())
        {
            self.pending_chat_scroll_item = None;
            if let Some(&saved) = self.thread_scroll_offsets.get(&tid) {
                self.pending_chat_restore_offset = Some(saved);
                self.pending_chat_scroll_bottom = false;
            } else {
                self.pending_chat_restore_offset = None;
                self.pending_chat_scroll_bottom = true;
            }
        }
        cx.notify();
    }

    pub fn open_activity_for_run(&mut self, run_id: String, cx: &mut Context<Self>) {
        self.save_current_thread_scroll_offset();
        self.close_agent_popovers();
        self.activity_filter_run_id = Some(run_id);
        self.activity_filter_kind = ActivityFilterKind::All;
        self.agent_sub_view = AgentSubView::Activity;
        self.agent_activity_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub fn clear_activity_run_filter(&mut self, cx: &mut Context<Self>) {
        self.activity_filter_run_id = None;
        cx.notify();
    }

    pub fn toggle_activity_item_expanded(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.expanded_activity_ids.remove(&key) {
            self.expanded_activity_ids.insert(key);
        }
        cx.notify();
    }

    pub fn is_activity_executing(&self) -> bool {
        let Some(sid) = self.active_session_id.as_deref() else {
            return self.active_runs.iter().any(|r| r.status.is_live());
        };
        let has_live_run = self
            .active_runs
            .iter()
            .any(|r| r.session_id == sid && r.status.is_live());
        let has_live_mcp = self.mcp_activities.iter().any(|a| {
            matches!(
                a.status,
                versyxdesk_core::types::McpActivityStatus::Running
                    | versyxdesk_core::types::McpActivityStatus::AwaitingApproval
            )
        });
        has_live_run || has_live_mcp
    }

    pub fn board_attention_count(&self) -> usize {
        let Some(sid) = self.active_session_id.as_deref() else {
            return 0;
        };
        if self.agent_sub_view == AgentSubView::Board {
            return 0;
        }
        let Some(ref snap) = self.session_coop_snapshot else {
            return 0;
        };
        let has_content = !snap.board.claims.is_empty() || !snap.board.notes.is_empty();
        let last_seen = self.board_last_seen_rev.get(sid).copied().unwrap_or(0);
        if has_content && snap.revision > last_seen {
            1
        } else {
            0
        }
    }

    /// Returns `true` when submitting the Chat composer will steer an already-running co-agent
    /// (via the active `Steering @Agent` chip or a leading `@LiveAgent` mention) without needing
    /// a new concurrent agent slot.
    pub fn is_composer_steering_live_agent(&self, cx: &App) -> bool {
        if self.active_session.is_none() {
            return false;
        }
        if self.composer_target_agent.is_some() {
            return true;
        }
        let live_labels: Vec<String> = self
            .active_session_live_runs()
            .iter()
            .filter_map(|r| r.agent_label.clone())
            .collect();
        if live_labels.is_empty() {
            return false;
        }
        let val = self.agent_goal_input.read(cx).value();
        let trimmed = val.trim();
        if !trimmed.starts_with('@') {
            return false;
        }
        let label_refs: Vec<&str> = live_labels.iter().map(String::as_str).collect();
        extract_leading_live_agent_mention(trimmed, &label_refs).is_some()
    }

    fn save_current_thread_draft(&mut self, cx: &App) {
        if self.is_viewing_readonly_other_host_thread() {
            return;
        }
        if let Some(tid) = self.active_thread().map(|t| t.id.clone()) {
            let cur_draft = self.agent_goal_input.read(cx).value().to_string();
            if cur_draft.is_empty() {
                self.thread_drafts.remove(&tid);
            } else {
                self.thread_drafts.insert(tid, cur_draft);
            }
        }
    }

    pub fn save_current_thread_scroll_offset(&mut self) {
        if let Some(tid) = self.active_thread().map(|t| t.id.clone()) {
            if self.chat_pinned_to_bottom {
                self.thread_scroll_offsets.remove(&tid);
            } else {
                let y: f32 = self.agent_feed_scroll.offset().y.into();
                if y.is_finite() {
                    self.thread_scroll_offsets.insert(tid, y);
                }
            }
        }
    }

    fn set_agent_composer_value_programmatic(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer_last_programmatic_val = Some(value.clone());
        self.agent_goal_input
            .update(cx, |s, cx| s.set_value(value, window, cx));
    }

    fn on_session_host_switch(
        &mut self,
        prev_host_id: Option<&str>,
        new_host_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Save outgoing host's thread draft & scroll offset ONLY when switching away from an
        // attached session (never overwrite a Mission Control preview thread's saved draft).
        if prev_host_id.is_some() {
            self.save_current_thread_draft(cx);
            self.save_current_thread_scroll_offset();
        }
        self.viewing_other_host_thread_id = None;
        self.mission_control_thread_host_id = None;
        self.close_agent_popovers();
        self.reply_target = None;
        self.composer_target_agent = None;
        self.activity_filter_run_id = None;
        self.chat_has_unread_below = false;

        if self.threads_loaded {
            self.last_seen_threads_rev = THREAD_STORE.revision();
            self.threads_cache = THREAD_STORE.list_all_threads();
        }

        let next_tid = self
            .active_thread_by_host
            .get(new_host_id)
            .cloned()
            .filter(|id| {
                self.threads_cache
                    .iter()
                    .any(|t| t.id == *id && t.host_id == new_host_id && !t.archived)
            })
            .or_else(|| {
                self.threads_cache
                    .iter()
                    .find(|t| t.host_id == new_host_id && !t.archived)
                    .map(|t| t.id.clone())
            });
        if let Some(ref tid) = next_tid {
            self.active_thread_by_host
                .insert(new_host_id.to_string(), tid.clone());
        }
        let next_draft = next_tid
            .as_ref()
            .and_then(|id| self.thread_drafts.get(id).cloned())
            .unwrap_or_default();
        self.set_agent_composer_value_programmatic(next_draft, window, cx);
        self.pending_chat_scroll_item = None;
        if let Some(ref tid) = next_tid
            && let Some(&saved_y) = self.thread_scroll_offsets.get(tid)
        {
            self.pending_chat_restore_offset = Some(saved_y);
            self.pending_chat_scroll_bottom = false;
        } else {
            self.pending_chat_restore_offset = None;
            self.pending_chat_scroll_bottom = true;
            self.chat_pinned_to_bottom = true;
        }
    }

    pub fn select_thread(
        &mut self,
        thread_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target_host_id) = self
            .threads_cache
            .iter()
            .find(|t| t.id == thread_id && !t.archived)
            .map(|t| t.host_id.clone())
        else {
            return;
        };

        // Cross-host selection from the "All Hosts" dropdown while connected to another host:
        // if that target host already has an open live session, jump straight to it; otherwise
        // preview the thread read-only without clobbering the active host's composer draft.
        if let Some(active_host_id) = self.active_session.as_ref().map(|s| s.host.id.clone())
            && target_host_id != active_host_id
        {
            let open_target_sess = SESSION_MANAGER
                .list_sessions()
                .into_iter()
                .find(|s| s.host_id == target_host_id)
                .and_then(|info| SESSION_MANAGER.get_session(&info.id));
            if let Some(target_sess) = open_target_sess {
                self.active_thread_by_host
                    .insert(target_host_id, thread_id);
                self.attach_session(target_sess, window, cx);
                self.show_sidebar = true;
                self.sidebar_tab = SidebarTab::Agent;
                self.agent_sub_view = AgentSubView::Chat;
                cx.notify();
                return;
            }

            if self.active_thread().is_some_and(|t| t.id != thread_id) {
                self.save_current_thread_draft(cx);
                self.save_current_thread_scroll_offset();
            }
            self.viewing_other_host_thread_id = Some(thread_id.clone());
            self.close_agent_popovers();
            self.reply_target = None;
            self.composer_target_agent = None;
            self.chat_has_unread_below = false;
            self.agent_sub_view = AgentSubView::Chat;
            self.pending_chat_scroll_item = None;
            if let Some(&saved_y) = self.thread_scroll_offsets.get(&thread_id) {
                self.pending_chat_restore_offset = Some(saved_y);
                self.pending_chat_scroll_bottom = false;
            } else {
                self.pending_chat_restore_offset = None;
                self.pending_chat_scroll_bottom = true;
                self.chat_pinned_to_bottom = true;
            }
            cx.notify();
            return;
        }

        if let Some(prev_tid) = self.active_thread().map(|t| t.id.clone())
            && prev_tid != thread_id
        {
            self.save_current_thread_draft(cx);
            self.save_current_thread_scroll_offset();
        }

        self.viewing_other_host_thread_id = None;
        if self.active_session.is_none() {
            self.mission_control_thread_host_id = Some(target_host_id.clone());
        }
        self.active_thread_by_host
            .insert(target_host_id, thread_id.clone());
        self.close_agent_popovers();
        self.reply_target = None;
        self.composer_target_agent = None;
        self.chat_has_unread_below = false;
        self.agent_sub_view = AgentSubView::Chat;

        let restored_draft = self
            .thread_drafts
            .get(&thread_id)
            .cloned()
            .unwrap_or_default();
        self.set_agent_composer_value_programmatic(restored_draft, window, cx);
        self.pending_chat_scroll_item = None;
        if let Some(&saved_y) = self.thread_scroll_offsets.get(&thread_id) {
            self.pending_chat_restore_offset = Some(saved_y);
            self.pending_chat_scroll_bottom = false;
        } else {
            self.pending_chat_restore_offset = None;
            self.pending_chat_scroll_bottom = true;
            self.chat_pinned_to_bottom = true;
        }
        cx.notify();
    }

    pub fn create_new_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault_status.locked {
            return;
        }
        if !self.threads_loaded {
            self.show_toast("Loading conversation threads…", "info", cx);
            return;
        }
        let Some(hid) = self.active_thread_host_id() else {
            self.show_toast("Connect to a Windows target to start a thread", "warning", cx);
            return;
        };
        if self.viewing_other_host_thread_id.is_some() {
            self.save_current_thread_scroll_offset();
            self.viewing_other_host_thread_id = None;
        }
        // If the currently active thread for this host is already an empty untitled thread, reuse it
        // cleanly and just focus the composer instead of creating duplicate blank threads.
        if let Some(cur) = self.active_thread()
            && cur.host_id == hid
            && cur.messages.is_empty()
            && cur.title == DEFAULT_THREAD_TITLE
            && cur.parent_thread_id.is_none()
        {
            self.close_agent_popovers();
            self.agent_sub_view = AgentSubView::Chat;
            self.reply_target = None;
            self.composer_target_agent = None;
            let focus = self.agent_goal_input.focus_handle(cx);
            window.focus(&focus, cx);
            cx.notify();
            return;
        }

        // Save outgoing thread's draft & scroll offset BEFORE mutating `threads_cache` so the
        // new thread becoming newest-first never steals the previous thread's draft/scroll.
        self.save_current_thread_draft(cx);
        self.save_current_thread_scroll_offset();

        match THREAD_STORE.create_thread_in_memory(&hid, None) {
            Ok(created) => {
                THREAD_STORE.schedule_persist();
                self.last_seen_threads_rev = THREAD_STORE.revision();
                self.threads_cache = THREAD_STORE.list_all_threads();
                self.select_thread(created.id, window, cx);
                let focus = self.agent_goal_input.focus_handle(cx);
                window.focus(&focus, cx);
            }
            Err(err) => self.show_toast(err, "warning", cx),
        }
    }

    pub fn start_rename_thread(
        &mut self,
        thread_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cur_title) = self
            .threads_cache
            .iter()
            .find(|t| t.id == thread_id)
            .map(|t| t.title.clone())
        else {
            return;
        };
        self.thread_dropdown_open = false;
        self.mcp_gate_popover_open = false;
        self.composer_mode_popover_open = false;
        self.thread_rename_id = Some(thread_id);
        self.thread_rename_input
            .update(cx, |s, cx| s.set_value(cur_title, window, cx));
        let focus = self.thread_rename_input.focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    pub fn commit_rename_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tid) = self.thread_rename_id.take() else {
            return;
        };
        let raw = self.thread_rename_input.read(cx).value().to_string();
        match THREAD_STORE.update_thread_in_memory(&tid, Some(&raw), None) {
            Ok(_) => {
                THREAD_STORE.schedule_persist();
                self.last_seen_threads_rev = THREAD_STORE.revision();
                self.threads_cache = THREAD_STORE.list_all_threads();
            }
            Err(err) => self.show_toast(err, "warning", cx),
        }
        if self.agent_sub_view == AgentSubView::Chat
            && !self.is_viewing_readonly_other_host_thread()
        {
            let focus = self.agent_goal_input.focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub fn request_or_confirm_delete_thread(
        &mut self,
        thread_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        if let Some((ref armed_id, exp)) = self.pending_delete_thread
            && armed_id == &thread_id
            && now < exp
        {
            self.pending_delete_thread = None;
            self.delete_thread_by_id(&thread_id, window, cx);
            return;
        }
        self.pending_delete_thread = Some((thread_id, now + Duration::from_secs(4)));
        cx.notify();
    }

    pub fn delete_thread_by_id(
        &mut self,
        thread_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_delete_thread = None;
        let deleted_host = self
            .threads_cache
            .iter()
            .find(|t| t.id == thread_id)
            .map(|t| t.host_id.clone());
        let was_active = self.active_thread().is_some_and(|t| t.id == thread_id);
        if THREAD_STORE.delete_thread_in_memory(thread_id) {
            THREAD_STORE.schedule_persist();
            self.last_seen_threads_rev = THREAD_STORE.revision();
            self.threads_cache = THREAD_STORE.list_all_threads();
            self.thread_drafts.remove(thread_id);
            self.thread_scroll_offsets.remove(thread_id);
            if self.thread_rename_id.as_deref() == Some(thread_id) {
                self.thread_rename_id = None;
            }
            if self.viewing_other_host_thread_id.as_deref() == Some(thread_id) {
                self.viewing_other_host_thread_id = None;
            }
            if let Some(ref hid) = deleted_host
                && self.active_thread_by_host.get(hid).map(String::as_str) == Some(thread_id)
            {
                self.active_thread_by_host.remove(hid);
            }
            if was_active {
                self.close_agent_popovers();
                self.reply_target = None;
                self.composer_target_agent = None;
                self.highlighted_message_id = None;
                self.agent_chat_context_message_id = None;
                let next_draft = self
                    .active_thread()
                    .and_then(|t| self.thread_drafts.get(&t.id).cloned())
                    .unwrap_or_default();
                self.set_agent_composer_value_programmatic(next_draft, window, cx);
                self.pending_chat_restore_offset = None;
                self.pending_chat_scroll_item = None;
                self.pending_chat_scroll_bottom = true;
            }
            cx.notify();
        }
    }

    pub fn branch_thread_from_message(
        &mut self,
        thread_id: &str,
        message_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Save outgoing thread's draft & scroll offset BEFORE creating the branched thread.
        self.save_current_thread_draft(cx);
        self.save_current_thread_scroll_offset();
        match THREAD_STORE.branch_thread_in_memory(thread_id, message_id, None) {
            Ok(branched) => {
                THREAD_STORE.schedule_persist();
                self.last_seen_threads_rev = THREAD_STORE.revision();
                self.threads_cache = THREAD_STORE.list_all_threads();
                let title = branched.title.clone();
                self.select_thread(branched.id, window, cx);
                self.pending_chat_restore_offset = None;
                self.pending_chat_scroll_item = None;
                self.pending_chat_scroll_bottom = true;
                if !self.is_viewing_readonly_other_host_thread() {
                    let focus = self.agent_goal_input.focus_handle(cx);
                    window.focus(&focus, cx);
                }
                self.show_toast(format!("Branched thread: {title}"), "info", cx);
            }
            Err(err) => self.show_toast(err, "warning", cx),
        }
    }

    pub fn set_reply_target_message(
        &mut self,
        message_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_viewing_readonly_other_host_thread() {
            return;
        }
        let found = self.active_thread().and_then(|t| {
            t.messages.iter().find(|m| m.id == message_id).map(|m| {
                let author = match m.role {
                    ThreadMessageRole::User => "You".to_string(),
                    ThreadMessageRole::Assistant => m
                        .agent_label
                        .clone()
                        .unwrap_or_else(|| "Agent".to_string()),
                    ThreadMessageRole::System => "System".to_string(),
                };
                let mut preview = sanitize_single_line_text(&m.content.replace('`', ""), 100);
                if preview.is_empty() {
                    preview = "(empty message)".to_string();
                }
                ComposerReplyTarget {
                    message_id: m.id.clone(),
                    author_label: author,
                    preview,
                }
            })
        });
        if let Some(target) = found {
            self.reply_target = Some(target);
            self.agent_sub_view = AgentSubView::Chat;
            self.close_agent_popovers();
            let focus = self.agent_goal_input.focus_handle(cx);
            window.focus(&focus, cx);
            cx.notify();
        }
    }

    pub fn jump_to_thread_message(&mut self, message_id: &str, cx: &mut Context<Self>) {
        let Some(idx) = self
            .active_thread()
            .and_then(|t| t.messages.iter().position(|m| m.id == message_id))
        else {
            return;
        };
        self.agent_sub_view = AgentSubView::Chat;
        self.highlighted_message_id = Some((
            message_id.to_string(),
            Instant::now() + Duration::from_millis(1800),
        ));
        self.chat_pinned_to_bottom = false;
        self.pending_chat_scroll_bottom = false;
        self.pending_chat_restore_offset = None;
        self.pending_chat_scroll_item = Some(idx);
        cx.notify();
    }

    pub fn copy_thread_message_by_id(&mut self, message_id: &str, cx: &mut Context<Self>) {
        let content = self
            .active_thread()
            .and_then(|t| t.messages.iter().find(|m| m.id == message_id))
            .and_then(|m| {
                let body = m.content.trim();
                if !body.is_empty() {
                    return Some(m.content.clone());
                }
                if let Some(err) = m
                    .execution_summary
                    .as_ref()
                    .and_then(|s| s.error.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    return Some(err.to_string());
                }
                m.run_id.as_deref().and_then(|rid| {
                    self.active_runs
                        .iter()
                        .chain(self.run_history.iter())
                        .find(|r| r.run_id == rid)
                        .and_then(|r| {
                            r.final_summary
                                .as_deref()
                                .or(r.error.as_deref())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                        })
                })
            });
        if let Some(txt) = content {
            self.copy_to_local(&format!("msg:{message_id}"), &txt, cx);
            self.show_toast("Copied message to clipboard", "success", cx);
        } else {
            self.show_toast("Nothing to copy yet", "warning", cx);
        }
    }

    pub fn scroll_chat_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.chat_pinned_to_bottom = true;
        self.chat_has_unread_below = false;
        self.pending_chat_restore_offset = None;
        self.pending_chat_scroll_item = None;
        self.pending_chat_scroll_bottom = true;
        self.agent_feed_scroll.scroll_to_bottom();
        cx.notify();
    }

    pub fn sync_chat_scroll_state(&mut self) {
        if self.vault_status.locked
            || !self.show_sidebar
            || self.sidebar_tab != SidebarTab::Agent
            || self.agent_sub_view != AgentSubView::Chat
        {
            return;
        }
        if self.pending_chat_scroll_bottom {
            self.pending_chat_scroll_bottom = false;
            self.pending_chat_restore_offset = None;
            self.pending_chat_scroll_item = None;
            self.chat_pinned_to_bottom = true;
            self.chat_has_unread_below = false;
            self.agent_feed_scroll.scroll_to_bottom();
            return;
        }
        if let Some(y) = self.pending_chat_restore_offset.take() {
            self.pending_chat_scroll_item = None;
            self.agent_feed_scroll.set_offset(point(px(0.), px(y)));
            self.chat_pinned_to_bottom = false;
            return;
        }
        if let Some(idx) = self.pending_chat_scroll_item.take() {
            self.agent_feed_scroll.scroll_to_top_of_item(idx);
            self.chat_pinned_to_bottom = false;
            return;
        }
        let offset_y: f32 = self.agent_feed_scroll.offset().y.into();
        let max_y: f32 = self.agent_feed_scroll.max_offset().y.into();
        let near_bottom = is_scroll_near_bottom(offset_y, max_y, 48.0);
        self.chat_pinned_to_bottom = near_bottom;
        if near_bottom {
            self.chat_has_unread_below = false;
        }
    }

    fn handle_agent_composer_change(&mut self, value: String, cx: &mut Context<Self>) {
        // Guard against async `InputEvent::Change` emitted by programmatic `set_value` calls
        // (e.g. thread switch or post-submit clear) using fixed-point string equality.
        if let Some(ref expected) = self.composer_last_programmatic_val
            && *expected == value
        {
            self.composer_last_programmatic_val = None;
            return;
        }
        self.composer_last_programmatic_val = None;

        if !self.is_viewing_readonly_other_host_thread()
            && let Some(tid) = self.active_thread().map(|t| t.id.clone())
        {
            if value.is_empty() {
                self.thread_drafts.remove(&tid);
            } else {
                self.thread_drafts.insert(tid, value.clone());
            }
        }

        let next_slash = parse_composer_slash_query(&value);
        if next_slash != self.composer_slash_query {
            self.composer_slash_query = next_slash;
            self.composer_slash_index = 0;
        }
        let next_mention = if self.composer_slash_query.is_none() {
            parse_composer_mention_query(&value)
        } else {
            None
        };
        if next_mention != self.composer_mention_range {
            self.composer_mention_range = next_mention;
            self.composer_mention_index = 0;
        }
        cx.notify();
    }

    pub fn filtered_composer_slash_playbooks(&self) -> Vec<&Playbook> {
        let Some(ref q) = self.composer_slash_query else {
            return Vec::new();
        };
        let q_lower = q.trim().to_ascii_lowercase();
        let active_hid = self.active_session.as_ref().map(|s| s.host.id.as_str());
        self.playbooks
            .iter()
            .filter(|pb| match (pb.host_id.as_deref(), active_hid) {
                (None, _) => true,
                (Some(hid), Some(cur)) => hid == cur,
                (Some(_), None) => false,
            })
            .filter(|pb| {
                if q_lower.is_empty() {
                    return true;
                }
                pb.name.to_ascii_lowercase().contains(&q_lower)
                    || pb
                        .description
                        .as_deref()
                        .is_some_and(|d| d.to_ascii_lowercase().contains(&q_lower))
                    || pb
                        .tags
                        .iter()
                        .any(|t| t.to_ascii_lowercase().contains(&q_lower))
            })
            .take(8)
            .collect()
    }

    pub fn filtered_composer_mentions(&self) -> Vec<ComposerMentionOption> {
        let Some((_, ref q)) = self.composer_mention_range else {
            return Vec::new();
        };
        let q_lower = q.trim().to_ascii_lowercase();
        let mut out: Vec<ComposerMentionOption> = Vec::new();
        let live_runs = self.active_session_live_runs();
        for run in &live_runs {
            let label = run
                .agent_label
                .as_deref()
                .map(|s| sanitize_single_line_text(s, 32))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Agent".to_string());
            if q_lower.is_empty() || label.to_ascii_lowercase().contains(&q_lower) {
                out.push(ComposerMentionOption::LiveAgent {
                    run_id: run.run_id.clone(),
                    label,
                    color: run
                        .agent_color
                        .clone()
                        .unwrap_or_else(|| "#22c55e".to_string()),
                });
            }
        }
        let max_agents = self.max_agents_per_session() as usize;
        if self.active_session.is_some()
            && max_agents > 1
            && live_runs.len() < max_agents
            && (q_lower.is_empty()
                || "new co-agent".contains(&q_lower)
                || "coagent".contains(&q_lower))
        {
            out.push(ComposerMentionOption::NewCoAgent);
        }
        out
    }

    pub fn move_composer_popover_selection(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        if self.composer_slash_query.is_some() {
            let len = self.filtered_composer_slash_playbooks().len();
            if len == 0 {
                return false;
            }
            self.composer_slash_index =
                (self.composer_slash_index as isize + delta).rem_euclid(len as isize) as usize;
            cx.notify();
            return true;
        }
        if self.composer_mention_range.is_some() {
            let len = self.filtered_composer_mentions().len();
            if len == 0 {
                return false;
            }
            self.composer_mention_index =
                (self.composer_mention_index as isize + delta).rem_euclid(len as isize) as usize;
            cx.notify();
            return true;
        }
        false
    }

    pub fn accept_composer_popover_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.composer_slash_query.is_some() {
            let ix = self.composer_slash_index;
            return self.apply_composer_slash_playbook(ix, window, cx);
        }
        if self.composer_mention_range.is_some() {
            let ix = self.composer_mention_index;
            return self.apply_composer_mention(ix, window, cx);
        }
        false
    }

    pub fn apply_composer_slash_playbook(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let items = self.filtered_composer_slash_playbooks();
        if items.is_empty() {
            return false;
        }
        let pb = items[ix.min(items.len() - 1)].clone();
        self.composer_slash_query = None;
        self.composer_slash_index = 0;
        let active_tid = (!self.is_viewing_readonly_other_host_thread())
            .then(|| self.active_thread().map(|t| t.id.clone()))
            .flatten();
        match &pb.kind {
            PlaybookKind::Prompt { prompt, .. } if pb.params.is_empty() => {
                self.set_agent_composer_value_programmatic(prompt.clone(), window, cx);
                if let Some(tid) = active_tid {
                    if prompt.is_empty() {
                        self.thread_drafts.remove(&tid);
                    } else {
                        self.thread_drafts.insert(tid, prompt.clone());
                    }
                }
                let focus = self.agent_goal_input.focus_handle(cx);
                window.focus(&focus, cx);
                cx.notify();
            }
            _ => {
                self.set_agent_composer_value_programmatic(String::new(), window, cx);
                if let Some(tid) = active_tid {
                    self.thread_drafts.remove(&tid);
                }
                self.trigger_playbook(&pb, window, cx);
            }
        }
        true
    }

    pub fn apply_composer_mention(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let items = self.filtered_composer_mentions();
        if items.is_empty() {
            return false;
        }
        let opt = items[ix.min(items.len() - 1)].clone();
        let range_start = self.composer_mention_range.as_ref().map(|(s, _)| *s);
        self.composer_mention_range = None;
        self.composer_mention_index = 0;

        let current = self.agent_goal_input.read(cx).value().to_string();
        let stripped = match range_start {
            Some(at_idx) if at_idx <= current.len() && current.is_char_boundary(at_idx) => {
                current[..at_idx].trim_end().to_string()
            }
            _ => current,
        };
        let active_tid = (!self.is_viewing_readonly_other_host_thread())
            .then(|| self.active_thread().map(|t| t.id.clone()))
            .flatten();

        match opt {
            ComposerMentionOption::LiveAgent { label, .. } => {
                self.composer_target_agent = Some(label);
                let next_val = if stripped.is_empty() {
                    String::new()
                } else {
                    format!("{stripped} ")
                };
                self.set_agent_composer_value_programmatic(next_val.clone(), window, cx);
                if let Some(tid) = active_tid {
                    if next_val.is_empty() {
                        self.thread_drafts.remove(&tid);
                    } else {
                        self.thread_drafts.insert(tid, next_val);
                    }
                }
                let focus = self.agent_goal_input.focus_handle(cx);
                window.focus(&focus, cx);
                cx.notify();
            }
            ComposerMentionOption::NewCoAgent => {
                self.set_agent_composer_value_programmatic(String::new(), window, cx);
                if let Some(tid) = active_tid {
                    self.thread_drafts.remove(&tid);
                }
                if !stripped.is_empty() {
                    self.agent_coop_inputs
                        .co_agent_goal
                        .update(cx, |s, cx| s.set_value(stripped, window, cx));
                }
                self.open_co_agent_composer(window, cx);
            }
        }
        true
    }

    fn try_steer_live_co_agent_from_composer(
        &mut self,
        trimmed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(sess) = self.active_session.clone() else {
            return false;
        };
        let live_labels: Vec<String> = self
            .active_session_live_runs()
            .iter()
            .filter_map(|r| r.agent_label.clone())
            .collect();

        // If the user explicitly targeted a live co-agent chip that has finished in the meantime,
        // clear the stale chip and warn instead of silently spawning a brand-new agent run.
        let resolved: Option<(String, String)> = if let Some(chip_lbl) =
            self.composer_target_agent.clone()
        {
            if let Some(matched) = live_labels
                .iter()
                .find(|l| l.eq_ignore_ascii_case(&chip_lbl))
            {
                Some((matched.clone(), trimmed.to_string()))
            } else {
                self.composer_target_agent = None;
                self.show_toast(
                    format!("@{chip_lbl} is no longer running — send again to start a new run"),
                    "warning",
                    cx,
                );
                cx.notify();
                return true;
            }
        } else if !live_labels.is_empty() {
            let label_refs: Vec<&str> = live_labels.iter().map(String::as_str).collect();
            extract_leading_live_agent_mention(trimmed, &label_refs)
                .map(|(lbl, body)| (lbl, body.to_string()))
        } else {
            None
        };

        let Some((target_label, body)) = resolved else {
            return false;
        };
        if body.trim().is_empty() {
            self.show_toast(format!("Enter a message for @{target_label}"), "warning", cx);
            return true;
        }

        if let Err(err) = sess.coop().post_board_note(
            None,
            "Operator",
            "#f2f2f2",
            CoopBoardKind::Operator,
            Some(&target_label),
            &body,
        ) {
            self.show_toast(err, "warning", cx);
            return true;
        }
        sess.broadcast_coop_board_update();
        self.last_seen_coop_rev = sess.coop().revision();
        self.session_coop_snapshot = Some(sess.coop().full_snapshot());

        if let Some(tid) = self.resolve_or_create_active_thread_id() {
            let reply_id = self.reply_target.as_ref().map(|r| r.message_id.clone());
            let append_res = THREAD_STORE.append_user_message_in_memory(
                &tid,
                &body,
                reply_id.as_deref(),
                Some(&target_label),
                None,
            );
            if append_res.is_err() && reply_id.is_some() {
                let _ = THREAD_STORE.append_user_message_in_memory(
                    &tid,
                    &body,
                    None,
                    Some(&target_label),
                    None,
                );
            }
            THREAD_STORE.schedule_persist();
            self.last_seen_threads_rev = THREAD_STORE.revision();
            self.threads_cache = THREAD_STORE.list_all_threads();
            self.thread_drafts.remove(&tid);
        }
        self.reply_target = None;
        self.composer_target_agent = None;
        self.composer_slash_query = None;
        self.composer_mention_range = None;
        self.agent_sub_view = AgentSubView::Chat;
        self.set_agent_composer_value_programmatic(String::new(), window, cx);
        self.chat_pinned_to_bottom = true;
        self.chat_has_unread_below = false;
        self.pending_chat_restore_offset = None;
        self.pending_chat_scroll_item = None;
        self.pending_chat_scroll_bottom = true;
        self.show_toast(format!("Steered @{target_label}"), "info", cx);
        cx.notify();
        true
    }

    pub fn inject_text(&mut self, as_paste: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let info = sess.get_info();
        if !info.input_allowed {
            self.show_toast(
                "View-only access token: remote input is disabled by the host",
                "warning",
                cx,
            );
            return;
        }
        if as_paste && !info.clipboard_allowed {
            self.show_toast(
                "Clipboard access is disabled for this access token",
                "warning",
                cx,
            );
            return;
        }
        let text = self.control_inputs.type_text.read(cx).value().to_string();
        if text.is_empty() {
            self.show_toast("Enter text to inject first", "warning", cx);
            return;
        }
        let submit = self.control_submit_enter;
        let restore = self.control_restore_clipboard;
        let method = if as_paste {
            TypeMethod::Paste
        } else {
            TypeMethod::Keys
        };
        let text_for_rec = text.clone();
        let action = DesktopAction::TypeText {
            text,
            submit: Some(submit),
            newline_mode: Some(NewlineMode::ShiftEnter),
            method: Some(method),
            restore_clipboard: Some(restore),
        };
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        let win_handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.execute_action(action, ActionSource::Human).await })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    match res {
                        Ok(lbl) => {
                            this.record_human_text_injection(
                                &text_for_rec,
                                submit,
                                method,
                                restore,
                                cx,
                            );
                            this.control_inputs
                                .type_text
                                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                            this.show_toast(lbl, "type", cx);
                        }
                        Err(e) => this.show_toast(e, "warning", cx),
                    }
                    this.refresh_all_snapshots(cx);
                });
            });
        })
        .detach();
    }

    // ==================== Record-to-Playbook ("Show, Don't Prompt") ====================

    pub fn is_recording_active_session(&self) -> bool {
        let Some(ref active_sid) = self.active_session_id else {
            return false;
        };
        self.playbook_recording.as_ref().is_some_and(|r| {
            r.mode == RecorderUiMode::Recording && r.session_id == *active_sid
        })
    }

    fn make_recorded_step_param_inputs(
        step_id: u64,
        param_name: &str,
        default_value: &str,
        secret: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ((Entity<InputState>, Entity<InputState>), gpui::Subscription) {
        let safe_def = if secret { "" } else { default_value };
        let name_in = single_input("param_name", param_name, false, window, cx);
        let def_in = single_input("Default value (optional)", safe_def, false, window, cx);
        let sub = cx.subscribe_in(
            &name_in,
            window,
            move |this, ent, evt: &InputEvent, _window, cx| {
                if matches!(evt, InputEvent::Change)
                    && let Some(ref mut rec) = this.playbook_recording
                    && let Some(step) = rec.recorder.steps.iter_mut().find(|s| s.id == step_id)
                    && let Some(ref mut p) = step.param
                {
                    p.param_name = ent.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        ((name_in, def_in), sub)
    }

    fn notify_if_recording_limit_reached(&mut self, was_at_limit: bool, cx: &mut Context<Self>) {
        if !was_at_limit
            && self
                .playbook_recording
                .as_ref()
                .is_some_and(|r| r.recorder.limit_reached)
        {
            self.show_toast(
                format!(
                    "Recording limit reached ({MAX_PLAYBOOK_STEPS} steps) — click Stop & Review"
                ),
                "warning",
                cx,
            );
        }
    }

    pub fn start_playbook_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref sess) = self.active_session else {
            self.show_toast("Connect to a Windows target before recording", "warning", cx);
            return;
        };
        let info = sess.get_info();
        if !info.connected {
            self.show_toast("Session is not connected", "warning", cx);
            return;
        }
        if !info.input_allowed {
            self.show_toast(
                "View-only access token: input must be enabled to record a playbook",
                "warning",
                cx,
            );
            return;
        }
        if !Self::is_human_input_mode(info.control_mode) {
            self.show_toast(
                "Switch to Human or Co-Pilot mode before recording",
                "warning",
                cx,
            );
            return;
        }
        if let Some(ref existing) = self.playbook_recording {
            if existing.mode == RecorderUiMode::Review {
                self.show_toast(
                    "Save or discard your recorded workflow before starting a new recording",
                    "warning",
                    cx,
                );
                return;
            }
            if existing.session_id != info.id && !existing.recorder.steps.is_empty() {
                self.show_toast(
                    "Stop or discard the active recording on the other session first",
                    "warning",
                    cx,
                );
                return;
            }
        }
        let session_id = info.id.clone();
        let host_id = info.host_id.clone();
        let default_name = format!("{} Workflow", info.host_name);
        let name_input = single_input("Playbook name (e.g. Deploy & Verify)", &default_name, false, window, cx);
        let desc_input = single_input("Optional description", "", false, window, cx);

        let recording_id = self.next_recording_id;
        self.next_recording_id = self.next_recording_id.wrapping_add(1).max(1);

        self.viewport_draw = None;
        self.close_playbook_editor(cx);
        self.playbook_runner = None;
        self.fleet_drawer = None;
        self.playbook_recording = Some(PlaybookRecordingState {
            recording_id,
            mode: RecorderUiMode::Recording,
            session_id: session_id.clone(),
            host_id: host_id.clone(),
            recorder: PlaybookRecorder::new(session_id, host_id),
            host_scoped: self.active_saved_host_id().is_some(),
            pause_before_submit: true,
            pending_uia_snaps: 0,
            last_click_on_secondary_monitor: false,
            error: None,
            inputs: PlaybookRecordingReviewInputs {
                name: name_input,
                description: desc_input,
                step_param_inputs: HashMap::new(),
                _subscriptions: Vec::new(),
            },
        });
        self.focus_viewport(window, cx);
        self.show_toast(
            "Recording started — interact normally, then click Stop & Review",
            "info",
            cx,
        );
        cx.notify();
    }

    pub fn stop_playbook_recording_for_review(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let steps_snapshot: Vec<(u64, String, String, bool)> = {
            let Some(ref mut rec) = self.playbook_recording else {
                return;
            };
            if rec.recorder.steps.is_empty() {
                self.playbook_recording = None;
                self.show_toast("Recording cancelled (no steps captured)", "info", cx);
                cx.notify();
                return;
            }
            rec.recorder.cancel_pending_mouse_press();
            rec.mode = RecorderUiMode::Review;
            rec.error = None;
            rec.recorder
                .steps
                .iter()
                .filter_map(|s| {
                    let p = s.param.as_ref().filter(|p| p.enabled)?;
                    (!rec.inputs.step_param_inputs.contains_key(&s.id)).then(|| {
                        (s.id, p.param_name.clone(), p.default_value.clone(), p.secret)
                    })
                })
                .collect()
        };
        let mut created = Vec::with_capacity(steps_snapshot.len());
        for (step_id, pname, pdef, secret) in steps_snapshot {
            created.push((
                step_id,
                Self::make_recorded_step_param_inputs(step_id, &pname, &pdef, secret, window, cx),
            ));
        }
        if let Some(ref mut rec) = self.playbook_recording {
            for (step_id, (pair, sub)) in created {
                rec.inputs.step_param_inputs.insert(step_id, pair);
                rec.inputs._subscriptions.push(sub);
            }
        }
        self.show_sidebar = true;
        self.sidebar_tab = SidebarTab::Agent;
        self.agent_sub_view = AgentSubView::Playbooks;
        self.agent_playbooks_scroll
            .set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    pub fn cancel_playbook_recording(&mut self, cx: &mut Context<Self>) {
        if self.playbook_recording.take().is_some() {
            self.show_toast("Recording discarded", "info", cx);
            cx.notify();
        }
    }

    pub fn toggle_recorded_step_semantic(&mut self, step_id: u64, cx: &mut Context<Self>) {
        if let Some(ref mut rec) = self.playbook_recording {
            rec.recorder.toggle_step_semantic(step_id);
            cx.notify();
        }
    }

    pub fn toggle_recorded_step_param(
        &mut self,
        step_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let need_inputs = if let Some(ref mut rec) = self.playbook_recording {
            rec.recorder
                .toggle_step_param(step_id)
                .filter(|cfg| cfg.enabled && !rec.inputs.step_param_inputs.contains_key(&step_id))
                .map(|cfg| (cfg.param_name.clone(), cfg.default_value.clone(), cfg.secret))
        } else {
            return;
        };
        if let Some((pname, pdef, secret)) = need_inputs {
            let (pair, sub) =
                Self::make_recorded_step_param_inputs(step_id, &pname, &pdef, secret, window, cx);
            if let Some(ref mut rec) = self.playbook_recording {
                rec.inputs.step_param_inputs.insert(step_id, pair);
                rec.inputs._subscriptions.push(sub);
            }
        }
        cx.notify();
    }

    pub fn toggle_recorded_step_param_secret(
        &mut self,
        step_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ref mut rec) = self.playbook_recording
            && let Some(step) = rec.recorder.steps.iter_mut().find(|s| s.id == step_id)
        {
            let force_secret = matches!(
                step.kind,
                RecordedStepKind::TypeText {
                    redacted_literal: true,
                    ..
                }
            );
            if let Some(ref mut p) = step.param {
                p.secret = if force_secret { true } else { !p.secret };
                if p.secret {
                    p.default_value.clear();
                    if let Some((_, def_in)) = rec.inputs.step_param_inputs.get(&step_id) {
                        def_in.update(cx, |st, cx| st.set_value(String::new(), window, cx));
                    }
                }
            }
            cx.notify();
        }
    }

    pub fn toggle_recorded_step_param_required(&mut self, step_id: u64, cx: &mut Context<Self>) {
        if let Some(ref mut rec) = self.playbook_recording
            && let Some(step) = rec.recorder.steps.iter_mut().find(|s| s.id == step_id)
            && let Some(ref mut p) = step.param
        {
            let force_secret = matches!(
                step.kind,
                RecordedStepKind::TypeText {
                    redacted_literal: true,
                    ..
                }
            );
            p.required = if force_secret { true } else { !p.required };
            cx.notify();
        }
    }

    pub fn move_recorded_step_up(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(ref mut rec) = self.playbook_recording {
            rec.recorder.move_step_up(idx);
            cx.notify();
        }
    }

    pub fn move_recorded_step_down(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(ref mut rec) = self.playbook_recording {
            rec.recorder.move_step_down(idx);
            cx.notify();
        }
    }

    pub fn delete_recorded_step(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(ref mut rec) = self.playbook_recording {
            if let Some(step) = rec.recorder.steps.get(idx) {
                let sid = step.id;
                rec.inputs.step_param_inputs.remove(&sid);
            }
            rec.recorder.delete_step(idx);
            cx.notify();
        }
    }

    pub fn save_recorded_playbook(&mut self, cx: &mut Context<Self>) {
        let Some(ref mut rec) = self.playbook_recording else {
            return;
        };
        if rec.pending_uia_snaps > 0 {
            self.show_toast(
                "Waiting for UI snap verification to complete — try saving again in a moment",
                "warning",
                cx,
            );
            return;
        }
        let name = rec.inputs.name.read(cx).value().to_string();
        let desc_raw = rec.inputs.description.read(cx).value().to_string();
        let desc = (!desc_raw.trim().is_empty()).then_some(desc_raw);
        let pause = rec.pause_before_submit;
        let host_id = if rec.host_scoped {
            let hid = rec.host_id.clone();
            self.hosts
                .iter()
                .any(|h| h.id == hid)
                .then_some(hid)
        } else {
            None
        };

        let param_updates: Vec<(u64, String, String, bool, bool)> = rec
            .recorder
            .steps
            .iter()
            .filter_map(|step| {
                let p = step.param.as_ref()?;
                if !p.enabled {
                    return None;
                }
                let (pname, pdef) = match rec.inputs.step_param_inputs.get(&step.id) {
                    Some((name_ent, def_ent)) => (
                        name_ent.read(cx).value().to_string(),
                        if p.secret {
                            String::new()
                        } else {
                            def_ent.read(cx).value().to_string()
                        },
                    ),
                    None => (p.param_name.clone(), p.default_value.clone()),
                };
                Some((step.id, pname, pdef, p.required, p.secret))
            })
            .collect();
        for (step_id, pname, pdef, req, sec) in param_updates {
            rec.recorder.update_step_param(step_id, pname, pdef, req, sec);
        }

        let input = match rec
            .recorder
            .compile_to_upsert_input(name, desc, host_id, pause)
        {
            Ok(inp) => inp,
            Err(err) => {
                rec.error = Some(err.clone());
                self.show_toast(err, "warning", cx);
                cx.notify();
                return;
            }
        };

        match CONFIG_STORE.create_playbook(input) {
            Ok(saved) => {
                self.playbooks = CONFIG_STORE.list_playbooks(None);
                self.playbook_recording = None;
                self.show_toast(
                    format!("Saved recorded playbook \"{}\"", saved.name),
                    "info",
                    cx,
                );
                cx.notify();
            }
            Err(err) => {
                let msg = err.to_string();
                if let Some(ref mut rec) = self.playbook_recording {
                    rec.error = Some(msg.clone());
                }
                self.show_toast(msg, "warning", cx);
                cx.notify();
            }
        }
    }

    pub fn record_human_mouse_down(
        &mut self,
        rx: i32,
        ry: i32,
        button: CoreMouseButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_recording_active_session() {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let info = sess.get_info();
        if !info.connected || !info.input_allowed || !Self::is_human_input_mode(info.control_mode) {
            return;
        }
        let Some(ref mut rec) = self.playbook_recording else {
            return;
        };
        rec.last_click_on_secondary_monitor = false;
        let prev_limit = rec.recorder.limit_reached;
        let maybe_step_id = rec.recorder.record_mouse_down(rx, ry, button);
        let can_snap_uia = info.ui_automation_supported && info.ui_automation_allowed;

        if let Some(step_id) = maybe_step_id
            && can_snap_uia
        {
            rec.pending_uia_snaps = rec.pending_uia_snaps.saturating_add(1);
            let target_rec_id = rec.recording_id;
            let target_sid = rec.session_id.clone();
            let rt = self.tokio_rt.clone();
            let weak = cx.entity().downgrade();
            let win_handle = window.window_handle();
            cx.spawn(async move |_, cx| {
                let snap_opt = rt
                    .spawn(async move {
                        let opts = UiInspectOptions {
                            scope: UiInspectScope::Point,
                            max_depth: Some(2),
                            max_nodes: Some(12),
                            include_offscreen: false,
                            point_x: Some(rx),
                            point_y: Some(ry),
                            region: None,
                            region_name: None,
                            ocr_fallback: OcrFallbackMode::Off,
                            ocr_include_words: false,
                            filter_text: None,
                            roles: None,
                        };
                        match tokio::time::timeout(
                            Duration::from_millis(600),
                            sess.inspect_ui(opts),
                        )
                        .await
                        {
                            Ok(Ok(res)) => pick_best_point_hit_node(&res.nodes, rx, ry).map(|n| {
                                RecordedControlSnap::from_node(
                                    &n,
                                    res.window_title,
                                    res.process_name,
                                )
                            }),
                            _ => None,
                        }
                    })
                    .await
                    .ok()
                    .flatten();

                let _ = cx.update_window(win_handle, |_, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let (redacted_defs_to_wipe, missing_inputs) = {
                            let Some(ref mut rec) = this.playbook_recording else {
                                return;
                            };
                            if rec.recording_id != target_rec_id || rec.session_id != target_sid {
                                return;
                            }
                            rec.pending_uia_snaps = rec.pending_uia_snaps.saturating_sub(1);
                            let Some(snap) = snap_opt else {
                                cx.notify();
                                return;
                            };
                            if !rec.recorder.attach_uia_snap(step_id, snap) {
                                cx.notify();
                                return;
                            }
                            // Unconditionally wipe any existing default_value InputState on
                            // retroactively redacted password steps so plaintext cannot persist in RAM.
                            let wipe: Vec<Entity<InputState>> = rec
                                .recorder
                                .steps
                                .iter()
                                .filter(|s| {
                                    matches!(
                                        s.kind,
                                        RecordedStepKind::TypeText {
                                            redacted_literal: true,
                                            ..
                                        }
                                    )
                                })
                                .filter_map(|s| {
                                    rec.inputs
                                        .step_param_inputs
                                        .get(&s.id)
                                        .map(|(_, def_in)| def_in.clone())
                                })
                                .collect();
                            let missing: Vec<(u64, String, String, bool)> = if rec.mode
                                == RecorderUiMode::Review
                            {
                                rec.recorder
                                    .steps
                                    .iter()
                                    .filter_map(|s| {
                                        let p = s.param.as_ref()?;
                                        (p.enabled
                                            && !rec.inputs.step_param_inputs.contains_key(&s.id))
                                        .then(|| {
                                            (
                                                s.id,
                                                p.param_name.clone(),
                                                p.default_value.clone(),
                                                p.secret,
                                            )
                                        })
                                    })
                                    .collect()
                            } else {
                                Vec::new()
                            };
                            (wipe, missing)
                        };
                        for def_in in redacted_defs_to_wipe {
                            def_in.update(cx, |st, cx| st.set_value(String::new(), window, cx));
                        }
                        let mut created = Vec::with_capacity(missing_inputs.len());
                        for (sid_step, pname, pdef, secret) in missing_inputs {
                            created.push((
                                sid_step,
                                Self::make_recorded_step_param_inputs(
                                    sid_step, &pname, &pdef, secret, window, cx,
                                ),
                            ));
                        }
                        if let Some(ref mut rec) = this.playbook_recording
                            && rec.recording_id == target_rec_id
                        {
                            for (sid_step, (pair, sub)) in created {
                                rec.inputs.step_param_inputs.insert(sid_step, pair);
                                rec.inputs._subscriptions.push(sub);
                            }
                        }
                        cx.notify();
                    });
                });
            })
            .detach();
        }
        self.notify_if_recording_limit_reached(prev_limit, cx);
        cx.notify();
    }

    /// Marks that the user clicked on a secondary display in Side-by-Side mode so subsequent
    /// typing on that non-primary display is never recorded in plaintext without UIA snapping.
    pub fn record_secondary_monitor_click(&mut self) {
        if !self.is_recording_active_session() {
            return;
        }
        if let Some(ref mut rec) = self.playbook_recording {
            rec.last_click_on_secondary_monitor = true;
            rec.recorder.reset_focus_tracking();
        }
    }

    pub fn cancel_pending_recorded_mouse_press(&mut self) {
        if let Some(ref mut rec) = self.playbook_recording {
            rec.recorder.cancel_pending_mouse_press();
        }
    }

    pub fn record_human_mouse_up(
        &mut self,
        rx: i32,
        ry: i32,
        button: CoreMouseButton,
        cx: &mut Context<Self>,
    ) {
        if !self.is_recording_active_session() {
            return;
        }
        if let Some(ref mut rec) = self.playbook_recording {
            rec.recorder.record_mouse_up(rx, ry, button);
            cx.notify();
        }
    }

    pub fn record_human_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if !self.is_recording_active_session() {
            return;
        }
        let Some(ref sess) = self.active_session else {
            return;
        };
        let info = sess.get_info();
        if !info.connected || !info.input_allowed || !Self::is_human_input_mode(info.control_mode) {
            return;
        }
        let mods = event.keystroke.modifiers;
        let text_char = keystroke_to_typed_char(&event.keystroke, self.prev_capslock);
        let prev_limit = {
            let Some(ref mut rec) = self.playbook_recording else {
                return;
            };
            if rec.last_click_on_secondary_monitor {
                return;
            }
            let prev = rec.recorder.limit_reached;
            rec.recorder.record_key_press(
                &event.keystroke.key,
                text_char,
                mods.control,
                mods.alt,
                mods.shift,
                mods.platform,
            );
            prev
        };
        self.notify_if_recording_limit_reached(prev_limit, cx);
        cx.notify();
    }

    pub fn record_human_tab(&mut self, shift: bool, cx: &mut Context<Self>) {
        if !self.is_recording_active_session() {
            return;
        }
        let prev_limit = {
            let Some(ref mut rec) = self.playbook_recording else {
                return;
            };
            if rec.last_click_on_secondary_monitor {
                return;
            }
            let prev = rec.recorder.limit_reached;
            rec.recorder
                .record_key_press("Tab", None, false, false, shift, false);
            prev
        };
        self.notify_if_recording_limit_reached(prev_limit, cx);
        cx.notify();
    }

    pub fn record_human_grabbed_bare_win(&mut self, cx: &mut Context<Self>) {
        if !self.is_recording_active_session() {
            return;
        }
        let prev_limit = {
            let Some(ref mut rec) = self.playbook_recording else {
                return;
            };
            if rec.last_click_on_secondary_monitor {
                return;
            }
            let prev = rec.recorder.limit_reached;
            rec.recorder.record_hotkey(&["Win"]);
            prev
        };
        self.notify_if_recording_limit_reached(prev_limit, cx);
        cx.notify();
    }

    pub fn record_human_grabbed_key(
        &mut self,
        ks: u32,
        ctrl: bool,
        alt: bool,
        shift: bool,
        win: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.is_recording_active_session() {
            return;
        }
        let Some(key_name) = keysym_to_recordable_key_name(ks) else {
            return;
        };
        let prev_limit = {
            let Some(ref mut rec) = self.playbook_recording else {
                return;
            };
            if rec.last_click_on_secondary_monitor {
                return;
            }
            let prev = rec.recorder.limit_reached;
            rec.recorder
                .record_key_press(&key_name, None, ctrl, alt, shift, win);
            prev
        };
        self.notify_if_recording_limit_reached(prev_limit, cx);
        cx.notify();
    }

    pub fn record_human_hotkey(&mut self, keys: &[&str], cx: &mut Context<Self>) {
        if !self.is_recording_active_session() {
            return;
        }
        let prev_limit = {
            let Some(ref mut rec) = self.playbook_recording else {
                return;
            };
            let prev = rec.recorder.limit_reached;
            rec.recorder.record_hotkey(keys);
            prev
        };
        self.notify_if_recording_limit_reached(prev_limit, cx);
        cx.notify();
    }

    pub fn record_human_text_injection(
        &mut self,
        text: &str,
        submit: bool,
        method: TypeMethod,
        restore_clipboard: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.is_recording_active_session() {
            return;
        }
        let prev_limit = {
            let Some(ref mut rec) = self.playbook_recording else {
                return;
            };
            let prev = rec.recorder.limit_reached;
            rec.recorder
                .record_text_injection(text, submit, method, restore_clipboard);
            prev
        };
        self.notify_if_recording_limit_reached(prev_limit, cx);
        cx.notify();
    }

    pub fn replay_recorded_actions(&mut self, cx: &mut Context<Self>) {
        if self.replaying_actions {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let actions: Vec<DesktopAction> = self
            .recorded_actions
            .iter()
            .map(|r| r.action.clone())
            .collect();
        if actions.is_empty() {
            self.show_toast("No recorded actions to replay", "warning", cx);
            return;
        }
        self.replaying_actions = true;
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        self.show_toast(
            format!("Replaying {} recorded actions…", actions.len()),
            "info",
            cx,
        );
        cx.spawn(async move |_, cx| {
            let count = actions.len();
            let _ = rt
                .spawn(async move {
                    for act in actions {
                        let _ = sess.execute_action(act, ActionSource::Human).await;
                        tokio::time::sleep(Duration::from_millis(120)).await;
                    }
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.replaying_actions = false;
                this.show_toast(format!("Replayed {count} actions"), "info", cx);
                this.refresh_all_snapshots(cx);
            });
        })
        .detach();
    }

    pub fn toggle_clipboard_auto_sync(&mut self, cx: &mut Context<Self>) {
        let next = !self.clipboard_auto_sync;
        self.clipboard_auto_sync = next;
        self.sanitized_config.ui = CONFIG_STORE.set_clipboard_auto_sync(next);
        self.clipboard_watcher.set_auto_sync(next);
        self.show_toast(
            if next {
                "Bidirectional clipboard auto-sync enabled"
            } else {
                "Clipboard auto-sync paused (manual push/pull still active)"
            },
            "info",
            cx,
        );
        cx.notify();
    }

    pub fn sync_clipboard_to_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.clipboard_input.read(cx).value().to_string();
        if let Some(ref s) = self.active_session {
            if !s.get_info().connected {
                self.show_toast("Session is not connected", "warning", cx);
                return;
            }
            s.set_clipboard(&text);
            self.close_topbar_popovers();
            self.restore_viewport_focus_if_unblocked(window, cx);
            self.show_toast("Clipboard pushed to remote machine", "info", cx);
        }
    }

    pub fn pull_remote_clipboard_to_local(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let clip = s.clipboard_text();
        self.clipboard_input
            .update(cx, |st, cx| st.set_value(clip.clone(), window, cx));
        if clip.is_empty() {
            self.show_toast("Remote clipboard is currently empty", "warning", cx);
            return;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(clip.clone()));
        self.clipboard_watcher.mark_synced_local_text(&clip);
        self.show_toast("Copied remote text to local clipboard", "info", cx);
    }

    pub fn copy_remote_image_to_local(&mut self, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let Some(img) = s.clipboard_image() else {
            self.show_toast("No remote clipboard image available", "warning", cx);
            return;
        };
        let (w, h) = (img.width, img.height);
        let done_rx = self.clipboard_watcher.copy_image_to_local_now(img);
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Ok(res) = done_rx.await else {
                // Superseded by a newer copy request or app shutdown; do not flash a false warning.
                return;
            };
            let _ = weak.update(cx, |this, cx| match res {
                Ok(()) => {
                    this.show_toast(
                        format!("Copied remote image ({w}×{h}) to local clipboard"),
                        "info",
                        cx,
                    );
                }
                Err(err) => {
                    this.show_toast(err, "warning", cx);
                }
            });
        })
        .detach();
    }

    pub fn paste_from_local_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let info = s.get_info();
        if !info.connected {
            self.show_toast("Session is not connected", "warning", cx);
            return;
        }
        let expected_sid = s.id.clone();
        let allow_images = info.clipboard_image_supported;
        let weak = cx.entity().downgrade();
        let win_handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { read_local_clipboard_once(allow_images) })
                .await;
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let Some(ref active) = this.active_session else {
                        return;
                    };
                    if active.id != expected_sid || !active.get_info().connected {
                        return;
                    }
                    match result {
                        ManualLocalClipboardRead::Text { text, seq_before } => {
                            this.clipboard_input
                                .update(cx, |st, cx| st.set_value(text.clone(), window, cx));
                            this.clipboard_watcher
                                .mark_manual_pushed_text(&text, seq_before);
                            active.set_clipboard(&text);
                            this.show_toast("Local text → remote PC synced", "info", cx);
                        }
                        ManualLocalClipboardRead::Image {
                            image,
                            rgba_sha256,
                            png_sha256,
                            seq_before,
                        } => {
                            let (w, h) = (image.width, image.height);
                            this.clipboard_watcher.mark_manual_pushed_image(
                                rgba_sha256,
                                png_sha256,
                                seq_before,
                            );
                            match active.set_clipboard_image(image) {
                                Ok(_) => {
                                    this.show_toast(
                                        format!("Local image ({w}×{h}) → remote PC synced"),
                                        "info",
                                        cx,
                                    );
                                }
                                Err(err) => {
                                    this.show_toast(err, "warning", cx);
                                }
                            }
                        }
                        ManualLocalClipboardRead::ImageUnsupportedOnHost => {
                            this.show_toast(
                                "Image clipboard sync requires VersyxDesk-Host v0.1.8+",
                                "warning",
                                cx,
                            );
                        }
                        ManualLocalClipboardRead::ImageError(err) => {
                            this.show_toast(err, "warning", cx);
                        }
                        ManualLocalClipboardRead::Empty => {
                            this.show_toast("Local clipboard is empty or unavailable", "warning", cx);
                        }
                    }
                });
            });
        })
        .detach();
    }

    pub fn refresh_ffmpeg_availability_async(&mut self, cx: &mut Context<Self>) {
        self.refresh_ffmpeg_availability_inner(false, cx);
    }

    pub fn recheck_ffmpeg_and_select_mp4(&mut self, cx: &mut Context<Self>) {
        self.refresh_ffmpeg_availability_inner(true, cx);
    }

    fn refresh_ffmpeg_availability_inner(
        &mut self,
        select_mp4_on_found: bool,
        cx: &mut Context<Self>,
    ) {
        if select_mp4_on_found {
            // Upgrade an already in-flight passive probe rather than silently dropping the click.
            self.dvr_ffmpeg_select_mp4_pending = true;
        }
        if self.dvr_ffmpeg_probe_in_flight {
            return;
        }
        self.dvr_ffmpeg_probe_in_flight = true;
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let available = cx
                .background_executor()
                .spawn(async move { is_ffmpeg_available() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.dvr_ffmpeg_probe_in_flight = false;
                let pending_select = std::mem::take(&mut this.dvr_ffmpeg_select_mp4_pending);
                let changed = this.dvr_ffmpeg_available != available;
                this.dvr_ffmpeg_available = available;
                if changed && this.diagnostics_preview_bundle.is_some() {
                    this.refresh_diagnostics_preview();
                }

                if this.dvr_exporting {
                    if changed {
                        cx.notify();
                    }
                    return;
                }

                let format_reset = !available && this.dvr_export_format == DvrExportFormat::Mp4;
                if format_reset {
                    this.dvr_export_format = DvrExportFormat::Webp;
                }
                if pending_select {
                    if available {
                        this.dvr_export_format = DvrExportFormat::Mp4;
                        this.show_toast("Local ffmpeg detected — MP4 export enabled", "info", cx);
                    } else {
                        this.show_toast(
                            "MP4 export requires local ffmpeg on PATH (e.g. winget install Gyan.FFmpeg)",
                            "warning",
                            cx,
                        );
                    }
                } else if changed || format_reset {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_dvr_export_panel(&mut self, cx: &mut Context<Self>) {
        self.dvr_export_panel_open = !self.dvr_export_panel_open;
        if self.dvr_export_panel_open {
            self.refresh_active_host_cache();
            self.refresh_ffmpeg_availability_async(cx);
        }
        cx.notify();
    }

    pub fn active_dvr_export_region(&self) -> Option<&SavedRegion> {
        let sel = self.dvr_export_region_name.as_deref()?;
        let sel_lower = sel.to_lowercase();
        self.active_host_regions
            .iter()
            .find(|r| r.name.to_lowercase() == sel_lower)
    }

    pub fn build_dvr_export_options(&self) -> DvrExportOptions {
        let region = if self.dvr_export_format.is_animated() {
            self.active_dvr_export_region().map(|r| ScreenRegion {
                x: r.x,
                y: r.y,
                width: r.width,
                height: r.height,
            })
        } else {
            None
        };
        DvrExportOptions {
            format: self.dvr_export_format,
            frame_delay_ms: self.dvr_export_delay_ms,
            max_width: self.dvr_export_max_width,
            include_highlights: self.dvr_export_highlights,
            include_hud: self.dvr_export_hud,
            redact_text_inputs: self.dvr_export_redact_text,
            region,
        }
    }

    pub fn capture_manual_dvr_snapshot(&mut self, cx: &mut Context<Self>) {
        if self.dvr_capturing_snapshot {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        if !sess.get_info().connected {
            self.show_toast("Session is not connected", "warning", cx);
            return;
        }
        self.dvr_capturing_snapshot = true;
        cx.notify();

        let expected_sid = sess.id.clone();
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let captured = rt
                .spawn(async move {
                    let frame = sess
                        .record_timeline_snapshot(
                            ActionSource::Human,
                            "snapshot",
                            "Manual Snapshot",
                            true,
                        )
                        .await;
                    (frame, sess)
                })
                .await
                .ok();

            let _ = weak.update(cx, |this, cx| {
                this.dvr_capturing_snapshot = false;
                let same_session =
                    this.active_session_id.as_deref() == Some(expected_sid.as_str());
                if let Some((Some(frame), sess)) = captured {
                    if same_session {
                        this.timeline_frames = sess.timeline_frames();
                        this.dvr_playing = false;
                        this.dvr_selected_index = this
                            .timeline_frames
                            .iter()
                            .position(|f| f.id == frame.id)
                            .or_else(|| this.timeline_frames.len().checked_sub(1));
                        this.show_toast("Captured DVR snapshot", "info", cx);
                    }
                } else if same_session {
                    this.show_toast(
                        "Could not capture DVR snapshot (awaiting desktop frame)",
                        "warning",
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn export_dvr_replay_to_disk(&mut self, cx: &mut Context<Self>) {
        if self.dvr_exporting {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        // Refresh host regions before building options so REST/MCP region edits/deletions
        // made while the Export card stayed open are never exported with stale coordinates.
        let prev_crop_name = self.dvr_export_region_name.clone();
        self.refresh_active_host_cache();
        if let Some(removed_name) = prev_crop_name
            && self.dvr_export_format.is_animated()
            && self.dvr_export_region_name.is_none()
        {
            self.show_toast(
                format!(
                    "Crop region \"{removed_name}\" was removed — switched to Full screen; click Export again to confirm"
                ),
                "warning",
                cx,
            );
            return;
        }
        let snapshot = sess.dvr_export_snapshot();
        if snapshot.frames.is_empty() {
            self.show_toast("Capture at least 1 DVR frame before exporting", "warning", cx);
            return;
        }
        let opts = self.build_dvr_export_options();
        if opts.format == DvrExportFormat::Mp4 && !self.dvr_ffmpeg_available {
            self.show_toast(
                "MP4 export requires local ffmpeg on PATH — select WebP or GIF",
                "warning",
                cx,
            );
            return;
        }
        let include_sidecar_md = self.dvr_export_include_markdown && opts.format.is_animated();
        let default_name = build_dvr_export_filename(&snapshot.host_name, opts.format);

        self.dvr_exporting = true;
        self.dvr_ffmpeg_select_mp4_pending = false;
        self.release_held_modifiers(cx);

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            // Resolve default save folder off-thread so redirected/OneDrive Downloads folders
            // never stall the GPUI foreground thread.
            let default_dir = cx
                .background_executor()
                .spawn(async move {
                    std::env::var_os("USERPROFILE")
                        .map(|p| {
                            let base = std::path::PathBuf::from(p);
                            let downloads = base.join("Downloads");
                            if downloads.is_dir() {
                                downloads
                            } else {
                                base.join("Desktop")
                            }
                        })
                        .filter(|p| p.is_dir())
                        .unwrap_or_default()
                })
                .await;

            // Use GPUI's native Windows STA foreground Save dialog (never spawn rfd on MTA executor!).
            let prompt_rx =
                cx.update(|app| app.prompt_for_new_path(&default_dir, Some(&default_name)));
            let picked = match prompt_rx.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) | Err(_) => {
                    cx.background_executor()
                        .spawn(async move { drop(snapshot) })
                        .detach();
                    let _ = weak.update(cx, |this, cx| {
                        this.dvr_exporting = false;
                        cx.notify();
                    });
                    return;
                }
                Ok(Err(err)) => {
                    cx.background_executor()
                        .spawn(async move { drop(snapshot) })
                        .detach();
                    let _ = weak.update(cx, |this, cx| {
                        this.dvr_exporting = false;
                        this.show_toast(
                            format!("Could not open Save dialog: {err}"),
                            "warning",
                            cx,
                        );
                    });
                    return;
                }
            };

            let dest_path = ensure_export_extension(&picked, opts.format);
            enum ExportOutcome {
                Saved {
                    primary_path: std::path::PathBuf,
                    sidecar_path: Option<std::path::PathBuf>,
                    sidecar_err: Option<String>,
                    frame_count: usize,
                    format: DvrExportFormat,
                },
                Failed {
                    message: String,
                    ffmpeg_missing: bool,
                },
            }

            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let artifact = match export_dvr_replay(&snapshot, opts.clone(), None) {
                        Ok(a) => a,
                        Err(err) => {
                            let ffmpeg_missing = matches!(err, DvrExportError::FfmpegUnavailable(_));
                            return ExportOutcome::Failed {
                                message: err.to_string(),
                                ffmpeg_missing,
                            };
                        }
                    };
                    if let Err(io_err) = write_export_bytes_atomic(&dest_path, &artifact.bytes) {
                        return ExportOutcome::Failed {
                            message: format!("Failed writing export file: {io_err}"),
                            ffmpeg_missing: false,
                        };
                    }
                    let (sidecar_path, sidecar_err) = if include_sidecar_md {
                        let md_path = paired_markdown_path(&dest_path);
                        let embed_name = dest_path.file_name().and_then(|n| n.to_str());
                        let md = render_dvr_markdown_audit(&snapshot, &opts, embed_name);
                        match write_export_bytes_atomic(&md_path, md.as_bytes()) {
                            Ok(()) => (Some(md_path), None),
                            Err(e) => (None, Some(e.to_string())),
                        }
                    } else {
                        (None, None)
                    };
                    ExportOutcome::Saved {
                        primary_path: dest_path,
                        sidecar_path,
                        sidecar_err,
                        frame_count: artifact.frame_count,
                        format: artifact.format,
                    }
                })
                .await;

            let _ = weak.update(cx, |this, cx| {
                this.dvr_exporting = false;
                match outcome {
                    ExportOutcome::Saved {
                        primary_path,
                        sidecar_path,
                        sidecar_err,
                        frame_count,
                        format,
                    } => {
                        let ext_upper = format.extension().to_ascii_uppercase();
                        let frames_word = if frame_count == 1 { "frame" } else { "frames" };
                        let display_name = primary_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(str::to_string)
                            .unwrap_or_else(|| primary_path.display().to_string());
                        if let Some(err) = sidecar_err {
                            this.hud_toast = Some(HudToast {
                                text: format!(
                                    "Saved {display_name} ({frame_count} {frames_word}), but paired .md audit failed: {err}"
                                ),
                                kind: "warning".into(),
                                expires_at: Instant::now() + Duration::from_millis(5500),
                            });
                        } else if sidecar_path.is_some() {
                            this.hud_toast = Some(HudToast {
                                text: format!(
                                    "Exported {frame_count} {frames_word} ({ext_upper}) + paired .md audit -> {display_name}"
                                ),
                                kind: "success".into(),
                                expires_at: Instant::now() + Duration::from_millis(5000),
                            });
                        } else {
                            this.hud_toast = Some(HudToast {
                                text: format!(
                                    "Exported {frame_count} {frames_word} ({ext_upper}) -> {display_name}"
                                ),
                                kind: "success".into(),
                                expires_at: Instant::now() + Duration::from_millis(4500),
                            });
                        }
                    }
                    ExportOutcome::Failed {
                        message,
                        ffmpeg_missing,
                    } => {
                        if ffmpeg_missing {
                            this.dvr_ffmpeg_available = false;
                            if this.dvr_export_format == DvrExportFormat::Mp4 {
                                this.dvr_export_format = DvrExportFormat::Webp;
                            }
                        }
                        this.show_toast(message, "warning", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_png_snapshot(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let rt = self.tokio_rt.clone();
        let host_name = sess.host.name.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let shot_res = rt
                .spawn(async move { sess.capture_screenshot(false, None, None, None, None).await })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let Ok(shot) = shot_res else {
                let _ = weak.update(cx, |this, cx| {
                    this.show_toast("Failed capturing PNG snapshot", "warning", cx);
                });
                return;
            };
            let default_name = format!(
                "{}-{}.png",
                host_name.to_lowercase().replace(' ', "-"),
                chrono::Utc::now().format("%Y%m%d-%H%M%S")
            );
            let default_dir = std::env::var_os("USERPROFILE")
                .map(|p| std::path::PathBuf::from(p).join("Desktop"))
                .filter(|p| p.is_dir())
                .unwrap_or_default();
            // Use GPUI's native STA foreground save dialog (parented to the active window).
            let prompt_rx =
                cx.update(|app| app.prompt_for_new_path(&default_dir, Some(&default_name)));
            let picked = prompt_rx.await.ok().and_then(|res| res.ok()).flatten();
            if let Some(path) = picked {
                let write_path = path.clone();
                let buf = shot.buffer;
                let res = cx
                    .background_executor()
                    .spawn(async move { std::fs::write(&write_path, &buf) })
                    .await;
                let _ = weak.update(cx, |this, cx| match res {
                    Ok(()) => this.show_toast(
                        format!("Saved PNG snapshot to {}", path.display()),
                        "info",
                        cx,
                    ),
                    Err(e) => this.show_toast(format!("Save failed: {e}"), "warning", cx),
                });
            }
        })
        .detach();
    }

    pub fn pick_and_upload_file(&mut self, cx: &mut Context<Self>) {
        self.pick_and_upload_files_to_dir(None, cx);
    }

    pub fn pick_and_upload_files_to_dir(
        &mut self,
        remote_dir: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.vault_status.locked {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let sess_info = sess.get_info();
        if !sess_info.files_allowed {
            self.show_toast(
                "File transfers are disabled for this access token",
                "warning",
                cx,
            );
            return;
        }
        let expected_sid = sess.id.clone();
        let is_native = sess.host.protocol == HostProtocol::Native;
        let is_rdp_drive =
            sess.host.protocol == HostProtocol::Rdp && sess_info.rdp_drive_enabled;
        // Use GPUI's built-in native Windows STA IFileOpenDialog (running rfd on MTA
        // background_executor silently failed with COM RPC_E_CHANGED_MODE on Windows!).
        let prompt_rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(
                if is_native {
                    "Send to PC"
                } else if is_rdp_drive {
                    "Copy to RDP Drive"
                } else {
                    "Upload"
                }
                .into(),
            ),
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = prompt_rx.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            let _ = weak.update(cx, |this, cx| {
                if this.vault_status.locked
                    || this.active_session_id.as_deref() != Some(expected_sid.as_str())
                {
                    return;
                }
                this.upload_paths_to_active_session(paths, remote_dir, cx);
            });
        })
        .detach();
    }

    pub fn pick_and_upload_folder_to_dir(
        &mut self,
        remote_dir: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.vault_status.locked {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let info = sess.get_info();
        if info.protocol != HostProtocol::Native
            || !info.connected
            || !info.file_transfer_v2_supported
            || !info.file_browser_supported
        {
            self.show_toast(
                "Recursive folder uploads require a connected Versyx Native v0.1.28+ host",
                "warning",
                cx,
            );
            return;
        }
        if !info.files_allowed {
            self.show_toast(
                "File transfers are disabled for this access token",
                "warning",
                cx,
            );
            return;
        }
        let expected_sid = sess.id.clone();
        let prompt_rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Send Folder to PC".into()),
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = prompt_rx.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            let _ = weak.update(cx, |this, cx| {
                if this.vault_status.locked
                    || this.active_session_id.as_deref() != Some(expected_sid.as_str())
                {
                    return;
                }
                this.upload_paths_to_active_session(paths, remote_dir, cx);
            });
        })
        .detach();
    }

    pub fn stage_dropped_files(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        if paths.is_empty() || self.vault_status.locked {
            return;
        }
        self.upload_paths_to_active_session(paths.to_vec(), None, cx);
    }

    fn upload_paths_to_active_session(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        remote_dir: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.vault_status.locked {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let expected_sid = sess.id.clone();
        let is_native = sess.host.protocol == HostProtocol::Native;
        let info = sess.get_info();
        if !info.files_allowed {
            self.show_toast(
                "File transfers are disabled for this access token",
                "warning",
                cx,
            );
            return;
        }
        let v2_supported = info.file_transfer_v2_supported;
        let is_rdp_drive = sess.host.protocol == HostProtocol::Rdp && info.rdp_drive_enabled;
        let folder_sync_supported = is_native && v2_supported && info.file_browser_supported;
        let max_label = if v2_supported {
            let max_bytes = if info.max_chunked_file_bytes > 0 {
                info.max_chunked_file_bytes
            } else {
                MAX_CHUNKED_FILE_BYTES
            };
            format_transfer_byte_limit(max_bytes)
        } else if is_rdp_drive {
            "2 GB".to_string()
        } else {
            "25 MB".to_string()
        };
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Ok((chunked_started, folders_started, legacy_uploaded, first_err, failed)) = rt
                .spawn(async move {
                    let mut chunked_n = 0usize;
                    let mut folder_n = 0usize;
                    let mut legacy_n = 0usize;
                    let mut errs = 0usize;
                    let mut first_error: Option<String> = None;
                    let max_slots =
                        versyxdesk_core::desktop::native_proto::MAX_CONCURRENT_FILE_TRANSFERS;
                    let total_paths = paths.len();
                    'paths: for (idx, path) in paths.into_iter().enumerate() {
                        // Inspect local path kind off Tokio worker threads so dropped folders route
                        // to recursive folder sync while symlinks/junctions/disallowed reparse points
                        // (including WSL symlinks & appexec links) are skipped safely (preserving OneDrive).
                        let meta_path = path.clone();
                        let meta_res = tokio::task::spawn_blocking(move || {
                            if versyxdesk_core::desktop::native_proto::is_disallowed_reparse_path(
                                &meta_path,
                            )
                            .map_err(std::io::Error::other)?
                            {
                                return Ok((true, false));
                            }
                            let meta = std::fs::symlink_metadata(&meta_path)?;
                            Ok::<(bool, bool), std::io::Error>((
                                meta.file_type().is_symlink(),
                                meta.is_dir(),
                            ))
                        })
                        .await;
                        let is_dir = match meta_res {
                            Ok(Ok((true, _))) => {
                                errs += 1;
                                if first_error.is_none() {
                                    first_error = Some(
                                        "Symlinks and NTFS junctions are skipped for safety."
                                            .into(),
                                    );
                                }
                                continue;
                            }
                            Ok(Ok((false, dir))) => dir,
                            Ok(Err(err)) => {
                                errs += 1;
                                if first_error.is_none() {
                                    first_error = Some(format!("Cannot inspect path: {err}"));
                                }
                                continue;
                            }
                            Err(err) => {
                                errs += 1;
                                if first_error.is_none() {
                                    first_error = Some(format!("Path check failed: {err}"));
                                }
                                continue;
                            }
                        };

                        if is_dir {
                            if !folder_sync_supported {
                                errs += 1;
                                if first_error.is_none() {
                                    first_error = Some(
                                        "Upgrade VersyxDesk-Host to v0.1.28+ for recursive folder uploads."
                                            .into(),
                                    );
                                }
                                continue;
                            }
                            match sess
                                .upload_folder_from_path(path.clone(), remote_dir.clone())
                                .await
                            {
                                Ok(_) => {
                                    folder_n += 1;
                                }
                                Err(err) => {
                                    errs += 1;
                                    if first_error.is_none() {
                                        first_error = Some(err);
                                    }
                                }
                            }
                            continue;
                        }

                        // Queue multi-file drops cleanly behind active chunked transfer slots so
                        // dropping 3+ files never fails files 3..N with a concurrency-cap error,
                        // and abort the remaining batch cleanly if the session disconnects.
                        let mut slot_retries = 0u32;
                        loop {
                            if v2_supported {
                                loop {
                                    if sess.is_disposed() || !sess.get_info().connected {
                                        let remaining = total_paths - idx;
                                        errs += remaining;
                                        if first_error.is_none() {
                                            first_error = Some(
                                                "Session disconnected before remaining files could upload."
                                                    .into(),
                                            );
                                        }
                                        break 'paths;
                                    }
                                    let active_now = sess
                                        .list_transfers()
                                        .iter()
                                        .filter(|t| t.status.is_active())
                                        .count();
                                    if active_now < max_slots {
                                        break;
                                    }
                                    tokio::time::sleep(Duration::from_millis(120)).await;
                                }
                            } else if sess.is_disposed() || !sess.get_info().connected {
                                let remaining = total_paths - idx;
                                errs += remaining;
                                if first_error.is_none() {
                                    first_error = Some(
                                        "Session disconnected before remaining files could upload."
                                            .into(),
                                    );
                                }
                                break 'paths;
                            }
                            match sess
                                .upload_file_from_path_to_dir(path.clone(), remote_dir.clone())
                                .await
                            {
                                Ok(UploadPathOutcome::Chunked(_)) => {
                                    chunked_n += 1;
                                    break;
                                }
                                Ok(UploadPathOutcome::Legacy(_)) => {
                                    legacy_n += 1;
                                    break;
                                }
                                Err(err)
                                    if v2_supported
                                        && slot_retries < 8
                                        && err.contains("concurrent file transfers")
                                        && !sess.is_disposed()
                                        && sess.get_info().connected =>
                                {
                                    slot_retries += 1;
                                    tokio::time::sleep(Duration::from_millis(150)).await;
                                }
                                Err(err) => {
                                    errs += 1;
                                    if first_error.is_none() {
                                        first_error = Some(err);
                                    }
                                    break;
                                }
                            }
                        }
                    }
                    (chunked_n, folder_n, legacy_n, first_error, errs)
                })
                .await
            else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if this.vault_status.locked
                    || this.active_session_id.as_deref() != Some(expected_sid.as_str())
                {
                    return;
                }
                if let Some(ref active) = this.active_session {
                    this.active_transfers = active.list_transfers();
                }
                if legacy_uploaded > 0 {
                    this.refresh_transferred_files_async(cx);
                }
                let total_ok = chunked_started + folders_started + legacy_uploaded;
                if total_ok > 0 && failed == 0 {
                    if folders_started > 0 {
                        this.show_toast(
                            format!("Started recursive upload for {folders_started} folder(s)"),
                            "info",
                            cx,
                        );
                    } else if is_rdp_drive && legacy_uploaded > 0 {
                        this.show_toast(
                            format!(
                                "Copied {legacy_uploaded} file(s) to RDP Shared Drive (\\\\tsclient\\VersyxDesk)"
                            ),
                            "info",
                            cx,
                        );
                    } else if !is_native && legacy_uploaded > 0 {
                        this.show_toast(
                            format!("Staged {legacy_uploaded} file(s) in local transfer folder"),
                            "info",
                            cx,
                        );
                    }
                } else if total_ok > 0 {
                    let detail = first_err
                        .map(|e| format!(": {e}"))
                        .unwrap_or_else(|| format!(" (>{max_label})"));
                    this.show_toast(
                        format!("Started {total_ok} transfer(s); {failed} skipped{detail}"),
                        "warning",
                        cx,
                    );
                } else if failed > 0 {
                    let msg = first_err.unwrap_or_else(|| {
                        format!("Transfer failed (files >{max_label} are not supported)")
                    });
                    this.show_toast(msg, "warning", cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_remote_files_async(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            self.remote_files.clear();
            self.remote_transfers_dir = None;
            self.remote_files_loading = false;
            self.remote_files_loaded = false;
            self.remote_files_error = None;
            return;
        };
        let info = sess.get_info();
        if info.protocol != HostProtocol::Native || !info.connected || !info.file_transfer_v2_supported
        {
            self.remote_files.clear();
            self.remote_transfers_dir = None;
            self.remote_files_loading = false;
            self.remote_files_loaded = false;
            self.remote_files_error = None;
            return;
        }
        let expected_sid = sess.id.clone();
        self.remote_files_req_gen = self.remote_files_req_gen.wrapping_add(1);
        let req_gen = self.remote_files_req_gen;
        self.remote_files_loading = true;
        self.remote_files_error = None;
        cx.notify();
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.list_remote_files().await })
                .await
                .unwrap_or_else(|e| Err(format!("Remote file list failed: {e}")));
            let _ = weak.update(cx, |this, cx| {
                if this.active_session_id.as_deref() != Some(expected_sid.as_str())
                    || this.remote_files_req_gen != req_gen
                {
                    return;
                }
                this.remote_files_loading = false;
                this.remote_files_loaded = true;
                match res {
                    Ok(resp) => {
                        if resp.ok {
                            this.remote_files = resp.files;
                            this.remote_transfers_dir = resp.transfers_dir;
                            this.remote_files_error = None;
                        } else {
                            this.remote_files_error = Some(
                                resp.error
                                    .unwrap_or_else(|| "Failed listing remote files.".into()),
                            );
                        }
                    }
                    Err(err) => {
                        this.remote_files_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn pull_remote_file(&mut self, filename: String, cx: &mut Context<Self>) {
        self.pull_remote_file_from_dir(filename, None, cx);
    }

    pub fn pull_remote_file_from_dir(
        &mut self,
        filename: String,
        remote_dir: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.vault_status.locked {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let expected_sid = sess.id.clone();
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move {
                    sess.start_remote_file_pull_from_dir(&filename, remote_dir, None)
                        .await
                })
                .await
                .unwrap_or_else(|e| Err(format!("Failed starting file pull: {e}")));
            let _ = weak.update(cx, |this, cx| {
                if this.vault_status.locked
                    || this.active_session_id.as_deref() != Some(expected_sid.as_str())
                {
                    return;
                }
                if let Some(ref active) = this.active_session {
                    this.active_transfers = active.list_transfers();
                }
                if let Err(err) = res {
                    this.show_toast(err, "warning", cx);
                } else {
                    this.show_toast("Started file download to Downloads\\VersyxDesk", "info", cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn pull_remote_folder(
        &mut self,
        remote_dir: Option<String>,
        folder_name: String,
        cx: &mut Context<Self>,
    ) {
        if self.vault_status.locked {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let expected_sid = sess.id.clone();
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move {
                    sess.start_remote_folder_pull(remote_dir, &folder_name, None)
                        .await
                })
                .await
                .unwrap_or_else(|e| Err(format!("Failed starting folder pull: {e}")));
            let _ = weak.update(cx, |this, cx| {
                if this.vault_status.locked
                    || this.active_session_id.as_deref() != Some(expected_sid.as_str())
                {
                    return;
                }
                if let Some(ref active) = this.active_session {
                    this.active_transfers = active.list_transfers();
                }
                match res {
                    Ok(batch) => {
                        let trunc = if batch.truncated {
                            " (truncated at host cap)"
                        } else {
                            ""
                        };
                        this.show_toast(
                            format!(
                                "Pulling folder \"{}\" ({} file(s)){trunc}",
                                batch.label, batch.files_total
                            ),
                            "info",
                            cx,
                        );
                    }
                    Err(err) => {
                        this.show_toast(err, "warning", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn resume_file_transfer(&mut self, transfer_id: u64, cx: &mut Context<Self>) {
        if self.vault_status.locked {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let expected_sid = sess.id.clone();
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.resume_file_transfer(transfer_id).await })
                .await
                .unwrap_or_else(|e| Err(format!("Failed resuming transfer: {e}")));
            let _ = weak.update(cx, |this, cx| {
                if this.vault_status.locked
                    || this.active_session_id.as_deref() != Some(expected_sid.as_str())
                {
                    return;
                }
                if let Some(ref active) = this.active_session {
                    this.active_transfers = active.list_transfers();
                }
                if let Err(err) = res {
                    this.show_toast(err, "warning", cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn cancel_file_transfer(&mut self, transfer_id: u64, cx: &mut Context<Self>) {
        let Some(ref sess) = self.active_session else {
            return;
        };
        let _ = sess.cancel_transfer(transfer_id);
        self.active_transfers = sess.list_transfers();
        cx.notify();
    }

    pub fn cancel_transfer_batch(&mut self, batch_id: String, cx: &mut Context<Self>) {
        let Some(ref sess) = self.active_session else {
            return;
        };
        let cancelled = sess.cancel_transfer_batch(&batch_id);
        self.active_transfers = sess.list_transfers();
        if cancelled {
            self.show_toast("Cancelled folder transfer batch", "info", cx);
        }
        cx.notify();
    }

    pub fn dismiss_file_transfer(&mut self, transfer_id: u64, cx: &mut Context<Self>) {
        if self.vault_status.locked {
            return;
        }
        let Some(ref sess) = self.active_session else {
            return;
        };
        let _ = sess.dismiss_transfer(transfer_id);
        self.active_transfers = sess.list_transfers();
        cx.notify();
    }

    pub fn clear_finished_file_transfers(&mut self, cx: &mut Context<Self>) {
        if self.vault_status.locked {
            return;
        }
        let Some(ref sess) = self.active_session else {
            return;
        };
        let _ = sess.clear_finished_transfers();
        self.active_transfers = sess.list_transfers();
        cx.notify();
    }

    // ==================== Opt-In ConPTY Integrated Remote Shell ====================

    pub fn toggle_remote_shell_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shell_drawer_open {
            self.close_remote_shell_drawer(window, cx);
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let info = sess.get_info();
        if info.protocol != HostProtocol::Native {
            self.show_toast(
                "Integrated Remote Shell is only available on Versyx Native sessions",
                "warning",
                cx,
            );
            return;
        }
        self.close_topbar_popovers();
        self.shell_drawer_open = true;
        let is_owner = !matches!(info.token_role, Some(role) if role != TokenRole::Owner);
        let has_tabs = self
            .remote_shells
            .get(&info.id)
            .is_some_and(|st| !st.tabs.is_empty());
        if !has_tabs && info.connected && info.remote_shell_supported && is_owner && info.remote_shell_allowed
        {
            self.open_remote_shell_tab(RemoteShellKind::PowerShell, None, window, cx);
            return;
        }
        if has_tabs {
            self.focus_remote_shell(window, cx);
        } else {
            self.unlock_relative_mouse(true, cx);
            self.cancel_active_pinch();
            self.release_held_modifiers(cx);
            self.sync_keyboard_grab_arming(window);
            cx.notify();
        }
    }

    pub fn close_remote_shell_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shell_drawer_open {
            return;
        }
        self.shell_drawer_open = false;
        self.shell_surface_bounds.set(None);
        self.restore_viewport_focus_if_unblocked(window, cx);
        self.sync_keyboard_grab_arming(window);
        cx.notify();
    }

    pub fn focus_remote_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.unlock_relative_mouse(true, cx);
        self.cancel_active_pinch();
        self.release_held_modifiers(cx);
        window.focus(&self.shell_focus, cx);
        self.sync_keyboard_grab_arming(window);
        cx.notify();
    }

    fn ensure_shell_watcher(&mut self, sess: Arc<DesktopSession>, cx: &mut Context<Self>) {
        let sid = sess.id.clone();
        if self.shell_watcher_tasks.contains_key(&sid) {
            return;
        }
        let mut rx = sess.subscribe_shell_events();
        let sid_task = sid.clone();
        let task = cx.spawn(async move |weak, cx| {
            loop {
                let mut batch: Vec<RemoteShellUpdate> = Vec::new();
                let mut lagged_total = 0u64;
                let mut closed = false;
                match rx.recv().await {
                    Ok(first) => {
                        batch.push(first);
                        // Drain up to 63 additional queued updates per wake so high-throughput
                        // ConPTY output batches into a single Workbench repaint without starving 60 FPS video.
                        for _ in 0..63 {
                            match rx.try_recv() {
                                Ok(next) => batch.push(next),
                                Err(broadcast::error::TryRecvError::Lagged(skipped)) => {
                                    lagged_total = lagged_total.saturating_add(skipped);
                                }
                                Err(broadcast::error::TryRecvError::Empty) => break,
                                Err(broadcast::error::TryRecvError::Closed) => {
                                    closed = true;
                                    break;
                                }
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        lagged_total = lagged_total.saturating_add(skipped);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
                let alive = weak
                    .update(cx, |this, cx| {
                        let mut need_notify = false;
                        for update in batch {
                            if this.apply_shell_update(&sid_task, update, cx) {
                                need_notify = true;
                            }
                        }
                        if lagged_total > 0
                            && let Some(st) = this.remote_shells.get_mut(&sid_task)
                            && let Some(tab) = st.active_tab_mut()
                        {
                            tab.lagged_events = tab.lagged_events.saturating_add(lagged_total);
                            if this.active_session_id.as_deref() == Some(sid_task.as_str())
                                && this.shell_drawer_open
                            {
                                need_notify = true;
                            }
                        }
                        if need_notify {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !alive || closed {
                    break;
                }
            }
        });
        self.shell_watcher_tasks.insert(sid, task);
    }

    /// Applies one `RemoteShellUpdate` and returns `true` when the visible UI needs repainting.
    /// Suppresses full Workbench repaints for background sessions, closed drawers, or inactive tabs.
    fn apply_shell_update(
        &mut self,
        sid: &str,
        update: RemoteShellUpdate,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_active_sess = self.active_session_id.as_deref() == Some(sid);
        match update {
            RemoteShellUpdate::Opened {
                shell_id,
                shell_kind,
                shell_label,
                cwd,
            } => {
                let (cols, rows) = self.current_shell_grid_size();
                let st = self.remote_shells.entry(sid.to_string()).or_default();
                st.banner_error = None;
                if let Some(tab) = st.tabs.iter_mut().find(|t| t.shell_id == shell_id) {
                    tab.kind = shell_kind;
                    tab.label = shell_label;
                    tab.cwd = cwd;
                    tab.status = crate::shell_drawer::ShellTabStatus::Running;
                } else {
                    st.tabs.push(crate::shell_drawer::RemoteShellTab {
                        shell_id,
                        kind: shell_kind,
                        label: shell_label,
                        cwd: cwd.clone(),
                        initial_cwd: cwd,
                        emu: TerminalEmulator::new(cols, rows),
                        status: crate::shell_drawer::ShellTabStatus::Running,
                        scroll_offset: 0,
                        last_sent_cols: cols,
                        last_sent_rows: rows,
                        last_resize_sent_at: None,
                        lagged_events: 0,
                    });
                    if st.active_tab_id.is_none() {
                        st.active_tab_id = Some(shell_id);
                    }
                }
                is_active_sess
            }
            RemoteShellUpdate::Output { shell_id, data } => {
                let mut touched_active_tab = false;
                if let Some(st) = self.remote_shells.get_mut(sid) {
                    touched_active_tab = st.active_tab_id == Some(shell_id);
                    if let Some(tab) = st.tabs.iter_mut().find(|t| t.shell_id == shell_id) {
                        let prev_sb = tab.emu.scrollback_len();
                        tab.emu.feed_bytes(&data);
                        let next_sb = tab.emu.scrollback_len();
                        if tab.scroll_offset > 0 {
                            let added = next_sb.saturating_sub(prev_sb);
                            tab.scroll_offset = tab.scroll_offset.saturating_add(added).min(next_sb);
                        }
                    }
                }
                is_active_sess && self.shell_drawer_open && touched_active_tab
            }
            RemoteShellUpdate::Exited {
                shell_id,
                exit_code,
                reason,
            } => {
                if let Some(st) = self.remote_shells.get_mut(sid)
                    && let Some(tab) = st.tabs.iter_mut().find(|t| t.shell_id == shell_id)
                {
                    tab.status = crate::shell_drawer::ShellTabStatus::Exited { exit_code, reason };
                }
                is_active_sess
            }
            RemoteShellUpdate::Error { shell_id, message } => {
                let st = self.remote_shells.entry(sid.to_string()).or_default();
                if shell_id == 0 {
                    st.banner_error = Some(message.clone());
                } else if let Some(tab) = st.tabs.iter_mut().find(|t| t.shell_id == shell_id) {
                    tab.status = crate::shell_drawer::ShellTabStatus::Error(message.clone());
                } else {
                    st.banner_error = Some(message.clone());
                }
                if is_active_sess {
                    self.show_toast(message, "warning", cx);
                }
                is_active_sess
            }
            RemoteShellUpdate::PolicyChanged { allowed, message } => {
                let st = self.remote_shells.entry(sid.to_string()).or_default();
                if !allowed {
                    let msg = message
                        .clone()
                        .unwrap_or_else(|| "Remote shell disabled on host.".into());
                    for tab in &mut st.tabs {
                        if tab.status.is_live() {
                            tab.status = crate::shell_drawer::ShellTabStatus::Exited {
                                exit_code: None,
                                reason: Some(msg.clone()),
                            };
                        }
                    }
                    if is_active_sess {
                        self.show_toast(msg, "warning", cx);
                    }
                } else {
                    st.banner_error = None;
                }
                is_active_sess
            }
            RemoteShellUpdate::SessionDisconnected { reason } => {
                if let Some(st) = self.remote_shells.get_mut(sid) {
                    for tab in &mut st.tabs {
                        if tab.status.is_live() {
                            tab.status =
                                crate::shell_drawer::ShellTabStatus::Disconnected(reason.clone());
                        }
                    }
                }
                is_active_sess
            }
        }
    }

    fn current_shell_grid_size(&self) -> (u16, u16) {
        if let Some(b) = self.shell_surface_bounds.get() {
            let w: f32 = b.size.width.into();
            let h: f32 = b.size.height.into();
            if w > 10.0 && h > 10.0 {
                return crate::shell_drawer::compute_terminal_grid_size(w, h);
            }
        }
        let stage_w: f32 = self
            .viewport_bounds
            .get()
            .map(|b| f32::from(b.size.width) - 24.0)
            .unwrap_or(920.0);
        let drawer_h = if self.shell_drawer_expanded {
            crate::shell_drawer::SHELL_DRAWER_EXPANDED_HEIGHT - 36.0
        } else {
            crate::shell_drawer::SHELL_DRAWER_COMPACT_HEIGHT - 36.0
        };
        crate::shell_drawer::compute_terminal_grid_size(stage_w, drawer_h)
    }

    pub fn open_remote_shell_tab(
        &mut self,
        kind: RemoteShellKind,
        initial_cwd: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let sid = sess.id.clone();
        let live_now = self
            .remote_shells
            .get(&sid)
            .map(|s| s.live_tab_count())
            .unwrap_or(0);
        if live_now >= MAX_CONCURRENT_SHELLS_PER_CLIENT {
            self.show_toast(
                format!(
                    "Maximum {MAX_CONCURRENT_SHELLS_PER_CLIENT} simultaneous shell tabs reached"
                ),
                "warning",
                cx,
            );
            return;
        }
        // Subscribe BEFORE opening so the immediate `Opened` & initial prompt bytes are never missed.
        self.ensure_shell_watcher(sess.clone(), cx);
        let (cols, rows) = self.current_shell_grid_size();
        self.shell_drawer_open = true;
        match sess.open_remote_shell(kind, cols, rows, initial_cwd.clone()) {
            Ok(shell_id) => {
                let st = self.remote_shells.entry(sid).or_default();
                st.banner_error = None;
                st.tabs.push(crate::shell_drawer::RemoteShellTab {
                    shell_id,
                    kind,
                    label: kind.short_label().to_string(),
                    cwd: initial_cwd.clone(),
                    initial_cwd,
                    emu: TerminalEmulator::new(cols, rows),
                    status: crate::shell_drawer::ShellTabStatus::Opening,
                    scroll_offset: 0,
                    last_sent_cols: cols,
                    last_sent_rows: rows,
                    last_resize_sent_at: None,
                    lagged_events: 0,
                });
                st.active_tab_id = Some(shell_id);
                self.focus_remote_shell(window, cx);
            }
            Err(err) => {
                let st = self.remote_shells.entry(sid).or_default();
                st.banner_error = Some(err.clone());
                self.show_toast(err, "warning", cx);
                cx.notify();
            }
        }
    }

    pub fn select_remote_shell_tab(
        &mut self,
        shell_id: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        if let Some(st) = self.remote_shells.get_mut(&sid)
            && st.tabs.iter().any(|t| t.shell_id == shell_id)
        {
            st.active_tab_id = Some(shell_id);
            self.focus_remote_shell(window, cx);
        }
    }

    pub fn close_remote_shell_tab(
        &mut self,
        shell_id: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        if let Some(ref sess) = self.active_session {
            let _ = sess.close_remote_shell(shell_id);
        }
        if let Some(st) = self.remote_shells.get_mut(&sid) {
            st.tabs.retain(|t| t.shell_id != shell_id);
            if st.active_tab_id == Some(shell_id) {
                st.active_tab_id = st.tabs.last().map(|t| t.shell_id);
            }
            if st.tabs.is_empty() {
                self.shell_surface_bounds.set(None);
                self.restore_viewport_focus_if_unblocked(window, cx);
            }
        }
        cx.notify();
    }

    pub fn restart_remote_shell_tab(
        &mut self,
        old_shell_id: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        let live_now = self
            .remote_shells
            .get(&sid)
            .map(|s| s.live_tab_count())
            .unwrap_or(0);
        if live_now >= MAX_CONCURRENT_SHELLS_PER_CLIENT {
            self.show_toast(
                format!(
                    "Close a live shell tab first (max {MAX_CONCURRENT_SHELLS_PER_CLIENT} simultaneous tabs)"
                ),
                "warning",
                cx,
            );
            return;
        }
        let (kind, initial_cwd) = self
            .remote_shells
            .get(&sid)
            .and_then(|st| st.tabs.iter().find(|t| t.shell_id == old_shell_id))
            .map(|t| (t.kind, t.initial_cwd.clone()))
            .unwrap_or((RemoteShellKind::PowerShell, None));
        let prev_count = self
            .remote_shells
            .get(&sid)
            .map(|s| s.tabs.len())
            .unwrap_or(0);
        self.open_remote_shell_tab(kind, initial_cwd, window, cx);
        let opened_new = self
            .remote_shells
            .get(&sid)
            .is_some_and(|s| s.tabs.len() > prev_count);
        if opened_new && let Some(st) = self.remote_shells.get_mut(&sid) {
            st.tabs.retain(|t| t.shell_id != old_shell_id);
            if st.active_tab_id == Some(old_shell_id) {
                st.active_tab_id = st.tabs.last().map(|t| t.shell_id);
            }
        }
    }

    pub fn send_active_shell_tab(
        &mut self,
        shift: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.shell_drawer_open
            || self.has_active_overlay()
            || !self.shell_focus.is_focused(window)
        {
            return;
        }
        let bytes = if shift {
            b"\x1b[Z".to_vec()
        } else {
            vec![b'\t']
        };
        self.send_bytes_to_active_shell(bytes, cx);
    }

    fn send_bytes_to_active_shell(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if bytes.is_empty() || self.vault_status.locked || self.has_active_overlay() {
            return;
        }
        let (Some(sess), Some(sid)) = (self.active_session.clone(), self.active_session_id.clone())
        else {
            return;
        };
        let Some(st) = self.remote_shells.get_mut(&sid) else {
            return;
        };
        let Some(tab) = st.active_tab_mut() else {
            return;
        };
        if !tab.status.is_live() {
            return;
        }
        tab.scroll_offset = 0;
        let shell_id = tab.shell_id;
        if let Err(err) = sess.send_shell_input(shell_id, bytes) {
            self.show_toast(err, "warning", cx);
        }
        cx.notify();
    }

    pub fn handle_shell_key_down(
        &mut self,
        evt: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.shell_drawer_open
            || self.has_active_overlay()
            || !self.shell_focus.is_focused(window)
        {
            return;
        }
        let mods = evt.keystroke.modifiers;
        let key = evt.keystroke.key.as_str();

        // Ctrl+Shift+C: Copy terminal text
        if mods.control && mods.shift && !mods.alt && !mods.platform && key.eq_ignore_ascii_case("c")
        {
            self.copy_active_shell_output(cx);
            cx.stop_propagation();
            return;
        }
        // Ctrl+Shift+V: Paste local clipboard into active ConPTY shell
        if mods.control && mods.shift && !mods.alt && !mods.platform && key.eq_ignore_ascii_case("v")
        {
            self.paste_into_active_shell(cx);
            cx.stop_propagation();
            return;
        }
        // Shift+PageUp / Shift+PageDown: local scrollback browsing
        if mods.shift && !mods.control && !mods.alt && !mods.platform {
            if key.eq_ignore_ascii_case("pageup") {
                let page = self
                    .active_session_id
                    .as_deref()
                    .and_then(|sid| self.remote_shells.get(sid))
                    .and_then(|s| s.active_tab())
                    .map(|t| (t.emu.rows() as isize / 2).max(4))
                    .unwrap_or(8);
                self.scroll_active_shell_lines(page, cx);
                cx.stop_propagation();
                return;
            }
            if key.eq_ignore_ascii_case("pagedown") {
                let page = self
                    .active_session_id
                    .as_deref()
                    .and_then(|sid| self.remote_shells.get(sid))
                    .and_then(|s| s.active_tab())
                    .map(|t| (t.emu.rows() as isize / 2).max(4))
                    .unwrap_or(8);
                self.scroll_active_shell_lines(-page, cx);
                cx.stop_propagation();
                return;
            }
        }

        if mods.platform {
            cx.stop_propagation();
            return;
        }

        if let Some(vt_bytes) = encode_keystroke_to_vt(
            key,
            evt.keystroke.key_char.as_deref(),
            mods.control,
            mods.alt,
            mods.shift,
        ) {
            self.send_bytes_to_active_shell(vt_bytes, cx);
        }
        cx.stop_propagation();
    }

    pub fn scroll_active_shell_lines(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        if let Some(st) = self.remote_shells.get_mut(&sid)
            && let Some(tab) = st.active_tab_mut()
        {
            let max_sb = tab.emu.scrollback_len();
            let next = if delta >= 0 {
                tab.scroll_offset.saturating_add(delta as usize).min(max_sb)
            } else {
                tab.scroll_offset.saturating_sub(delta.unsigned_abs())
            };
            if next != tab.scroll_offset {
                tab.scroll_offset = next;
                cx.notify();
            }
        }
    }

    pub fn jump_active_shell_to_bottom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        if let Some(st) = self.remote_shells.get_mut(&sid)
            && let Some(tab) = st.active_tab_mut()
        {
            tab.scroll_offset = 0;
        }
        self.focus_remote_shell(window, cx);
    }

    pub fn copy_active_shell_output(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        let Some(text) = self
            .remote_shells
            .get(&sid)
            .and_then(|st| st.active_tab())
            .map(|t| t.emu.extract_plain_text(500))
        else {
            return;
        };
        if text.is_empty() {
            self.show_toast("Shell screen is empty", "info", cx);
            return;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.show_toast("Copied shell output to clipboard", "info", cx);
        cx.notify();
    }

    pub fn paste_into_active_shell(&mut self, cx: &mut Context<Self>) {
        if self.vault_status.locked || self.has_active_overlay() {
            return;
        }
        let (Some(sess), Some(sid)) = (self.active_session.clone(), self.active_session_id.clone())
        else {
            return;
        };
        let Some(shell_id) = self
            .remote_shells
            .get_mut(&sid)
            .and_then(|st| st.active_tab_mut())
            .and_then(|t| {
                if t.status.is_live() {
                    t.scroll_offset = 0;
                    Some(t.shell_id)
                } else {
                    None
                }
            })
        else {
            return;
        };
        let Some(raw) = cx
            .read_from_clipboard()
            .and_then(|item| item.text().map(|s| s.to_string()))
        else {
            return;
        };
        let bytes = crate::shell_drawer::normalize_shell_paste(&raw);
        if bytes.is_empty() {
            return;
        }
        let expected_sid = sid.clone();
        let rt = self.tokio_rt.clone();
        let paste_lock = self.shell_paste_lock.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move {
                    let _paste_guard = paste_lock.lock().await;
                    sess.send_shell_input_async(shell_id, bytes).await
                })
                .await
                .unwrap_or_else(|e| Err(format!("Shell paste failed: {e}")));
            if let Err(err) = res {
                let _ = weak.update(cx, |this, cx| {
                    if this.vault_status.locked
                        || this.active_session_id.as_deref() != Some(expected_sid.as_str())
                    {
                        return;
                    }
                    this.show_toast(err, "warning", cx);
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub fn clear_active_shell_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        if let Some(st) = self.remote_shells.get_mut(&sid) {
            st.banner_error = None;
            if let Some(tab) = st.active_tab_mut() {
                tab.emu.clear_all();
                tab.scroll_offset = 0;
                tab.lagged_events = 0;
            }
        }
        self.focus_remote_shell(window, cx);
    }

    /// Synchronizes local `TerminalEmulator` dimensions and debounced `0x3B Resize` control frames
    /// against the measured GPUI shell surface bounds without triggering synchronous render notifies.
    pub fn sync_shell_drawer_resize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shell_drawer_open {
            return;
        }
        let Some(bounds) = self.shell_surface_bounds.get() else {
            return;
        };
        let w: f32 = bounds.size.width.into();
        let h: f32 = bounds.size.height.into();
        if w <= 10.0 || h <= 10.0 {
            return;
        }
        let (target_cols, target_rows) = crate::shell_drawer::compute_terminal_grid_size(w, h);
        let (Some(sess), Some(sid)) = (self.active_session.clone(), self.active_session_id.clone())
        else {
            return;
        };
        let Some(st) = self.remote_shells.get_mut(&sid) else {
            return;
        };
        let now = Instant::now();
        let mut any_resized = false;
        for tab in &mut st.tabs {
            if tab.emu.cols() != target_cols || tab.emu.rows() != target_rows {
                tab.emu.resize(target_cols, target_rows);
                tab.scroll_offset = tab.scroll_offset.min(tab.emu.scrollback_len());
                any_resized = true;
            }
            if tab.status.is_live()
                && (tab.last_sent_cols != target_cols || tab.last_sent_rows != target_rows)
                && tab
                    .last_resize_sent_at
                    .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(80))
                && sess
                    .resize_remote_shell(tab.shell_id, target_cols, target_rows)
                    .is_ok()
            {
                tab.last_sent_cols = target_cols;
                tab.last_sent_rows = target_rows;
                tab.last_resize_sent_at = Some(now);
            }
        }
        if any_resized {
            let weak = cx.entity().downgrade();
            window.defer(cx, move |_, cx| {
                let _ = weak.update(cx, |_, cx| cx.notify());
            });
        }
    }

    fn has_pending_shell_resize(&self) -> bool {
        let Some(sid) = self.active_session_id.as_deref() else {
            return false;
        };
        self.remote_shells.get(sid).is_some_and(|st| {
            st.tabs.iter().any(|t| {
                t.status.is_live()
                    && (t.last_sent_cols != t.emu.cols() || t.last_sent_rows != t.emu.rows())
            })
        })
    }

    /// Trailing debounce flush called from `background_tick` so rapid window/sidebar drags never
    /// leave remote ConPTY dimensions out of sync with the local `TerminalEmulator`.
    fn flush_pending_shell_resizes(&mut self, now: Instant) {
        let (Some(sess), Some(sid)) = (self.active_session.clone(), self.active_session_id.clone())
        else {
            return;
        };
        let Some(st) = self.remote_shells.get_mut(&sid) else {
            return;
        };
        for tab in &mut st.tabs {
            let cols = tab.emu.cols();
            let rows = tab.emu.rows();
            if tab.status.is_live()
                && (tab.last_sent_cols != cols || tab.last_sent_rows != rows)
                && tab
                    .last_resize_sent_at
                    .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(80))
                && sess.resize_remote_shell(tab.shell_id, cols, rows).is_ok()
            {
                tab.last_sent_cols = cols;
                tab.last_sent_rows = rows;
                tab.last_resize_sent_at = Some(now);
            }
        }
    }

    // ==================== Opt-In Remote File Browser ====================

    fn clear_file_browser_listing_cache(&mut self) {
        self.file_browser_req_gen = self.file_browser_req_gen.wrapping_add(1);
        self.file_browser_roots.clear();
        self.file_browser_current_path = None;
        self.file_browser_parent_path = None;
        self.file_browser_entries.clear();
        self.file_browser_truncated = false;
        self.file_browser_loading = false;
        self.file_browser_busy_op = None;
        self.file_browser_error = None;
        self.file_browser_new_folder_open = false;
        self.file_browser_renaming_entry = None;
        self.file_browser_pending_delete = None;
    }

    fn reset_file_browser_state(&mut self) {
        self.clear_file_browser_listing_cache();
        self.file_browser_open = false;
        self.file_browser_session_id = None;
    }

    fn reconcile_file_browser_policy_change(
        &mut self,
        session_id: &str,
        connected: bool,
        is_owner: bool,
        file_browser_supported: bool,
        file_browser_allowed: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.file_browser_open
            || self.vault_status.locked
            || self.file_browser_session_id.as_deref() != Some(session_id)
        {
            return;
        }
        if !file_browser_allowed || !is_owner {
            if !self.file_browser_roots.is_empty()
                || self.file_browser_current_path.is_some()
                || !self.file_browser_entries.is_empty()
                || self.file_browser_loading
                || self.file_browser_busy_op.is_some()
                || self.file_browser_error.is_some()
            {
                self.clear_file_browser_listing_cache();
            }
        } else if connected
            && file_browser_supported
            && self.file_browser_roots.is_empty()
            && !self.file_browser_loading
            && self.file_browser_error.is_none()
        {
            self.refresh_remote_file_browser_headless(cx);
        }
    }

    pub fn open_remote_file_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault_status.locked {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let info = sess.get_info();
        if info.protocol != HostProtocol::Native {
            self.show_toast(
                "Remote File Browser is only available on Versyx Native sessions",
                "warning",
                cx,
            );
            return;
        }
        self.unlock_relative_mouse(true, cx);
        self.cancel_active_pinch();
        self.pen_input.clear_window(self.window_hwnd);
        self.release_held_modifiers(cx);
        self.close_topbar_popovers();

        let switching = self.file_browser_session_id.as_deref() != Some(sess.id.as_str());
        if switching || self.pending_clear_file_browser_inputs {
            self.reset_file_browser_state();
            self.pending_clear_file_browser_inputs = false;
            self.file_browser_filter_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
            self.file_browser_new_folder_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
            self.file_browser_rename_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
        }
        self.file_browser_open = true;
        self.file_browser_session_id = Some(sess.id.clone());
        self.sync_keyboard_grab_arming(window);

        let is_owner = !matches!(info.token_role, Some(role) if role != TokenRole::Owner);
        if info.connected && info.file_browser_supported && is_owner && info.file_browser_allowed {
            self.file_browser_filter_input
                .update(cx, |inp, cx| inp.focus(window, cx));
            self.refresh_remote_file_browser(window, cx);
        } else {
            self.clear_file_browser_listing_cache();
            cx.notify();
        }
    }

    pub fn close_remote_file_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.file_browser_open {
            return;
        }
        self.file_browser_open = false;
        self.file_browser_busy_op = None;
        self.file_browser_new_folder_open = false;
        self.file_browser_renaming_entry = None;
        self.file_browser_pending_delete = None;
        self.restore_viewport_focus_if_unblocked(window, cx);
        self.sync_keyboard_grab_arming(window);
        cx.notify();
    }

    pub fn refresh_remote_file_browser(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_remote_file_browser_headless(cx);
    }

    fn refresh_remote_file_browser_headless(&mut self, cx: &mut Context<Self>) {
        if self.vault_status.locked {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let expected_sid = sess.id.clone();
        let target_dir = self.file_browser_current_path.clone();
        let need_roots = self.file_browser_roots.is_empty() || target_dir.is_none();
        self.file_browser_req_gen = self.file_browser_req_gen.wrapping_add(1);
        let req_gen = self.file_browser_req_gen;
        self.file_browser_loading = true;
        self.file_browser_busy_op = None;
        self.file_browser_error = None;
        self.file_browser_pending_delete = None;
        cx.notify();

        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let outcome = rt
                .spawn(async move {
                    let roots = if need_roots {
                        let r = sess.browse_remote_roots().await?;
                        Some(r.roots)
                    } else {
                        None
                    };
                    let dir_to_open = target_dir.or_else(|| {
                        roots
                            .as_ref()
                            .and_then(|list| list.first().map(|r| r.path.clone()))
                    });
                    let listing = if let Some(path) = dir_to_open {
                        Some(sess.browse_remote_dir(&path).await?)
                    } else {
                        None
                    };
                    Ok::<_, String>((roots, listing))
                })
                .await
                .unwrap_or_else(|e| Err(format!("Remote browse failed: {e}")));

            let _ = weak.update(cx, |this, cx| {
                if !this.file_browser_open
                    || this.vault_status.locked
                    || this.file_browser_session_id.as_deref() != Some(expected_sid.as_str())
                    || this.file_browser_req_gen != req_gen
                {
                    return;
                }
                this.file_browser_loading = false;
                match outcome {
                    Ok((roots_opt, listing_opt)) => {
                        if let Some(roots) = roots_opt {
                            this.file_browser_roots = roots;
                        }
                        if let Some(resp) = listing_opt {
                            this.file_browser_current_path = resp.current_path;
                            this.file_browser_parent_path = resp.parent_path;
                            this.file_browser_entries = resp.entries;
                            this.file_browser_truncated = resp.truncated;
                        }
                        this.file_browser_error = None;
                    }
                    Err(err) => {
                        this.file_browser_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn browse_remote_dir_async(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vault_status.locked {
            return;
        }
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let expected_sid = sess.id.clone();
        self.file_browser_req_gen = self.file_browser_req_gen.wrapping_add(1);
        let req_gen = self.file_browser_req_gen;
        self.file_browser_loading = true;
        self.file_browser_busy_op = None;
        self.file_browser_error = None;
        self.file_browser_new_folder_open = false;
        self.file_browser_renaming_entry = None;
        self.file_browser_pending_delete = None;
        self.file_browser_filter_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.file_browser_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();

        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.browse_remote_dir(&path).await })
                .await
                .unwrap_or_else(|e| Err(format!("Remote directory listing failed: {e}")));
            let _ = weak.update(cx, |this, cx| {
                if !this.file_browser_open
                    || this.vault_status.locked
                    || this.file_browser_session_id.as_deref() != Some(expected_sid.as_str())
                    || this.file_browser_req_gen != req_gen
                {
                    return;
                }
                this.file_browser_loading = false;
                match res {
                    Ok(resp) => {
                        this.file_browser_current_path = resp.current_path;
                        this.file_browser_parent_path = resp.parent_path;
                        this.file_browser_entries = resp.entries;
                        this.file_browser_truncated = resp.truncated;
                        this.file_browser_error = None;
                    }
                    Err(err) => {
                        this.file_browser_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_remote_new_folder_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_browser_new_folder_open = !self.file_browser_new_folder_open;
        self.file_browser_renaming_entry = None;
        self.file_browser_pending_delete = None;
        if self.file_browser_new_folder_open {
            self.file_browser_new_folder_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
            self.file_browser_new_folder_input
                .update(cx, |inp, cx| inp.focus(window, cx));
        }
        cx.notify();
    }

    pub fn submit_remote_create_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault_status.locked || self.file_browser_busy_op.is_some() {
            return;
        }
        let (Some(sess), Some(parent)) = (
            self.active_session.clone(),
            self.file_browser_current_path.clone(),
        ) else {
            return;
        };
        let name = self
            .file_browser_new_folder_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() {
            self.file_browser_error = Some("Enter a folder name first.".into());
            cx.notify();
            return;
        }
        let expected_sid = sess.id.clone();
        self.file_browser_req_gen = self.file_browser_req_gen.wrapping_add(1);
        let req_gen = self.file_browser_req_gen;
        self.file_browser_busy_op = Some(format!("Creating folder \"{name}\"…"));
        self.file_browser_error = None;
        cx.notify();

        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        let win_handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.create_remote_dir(&parent, &name).await })
                .await
                .unwrap_or_else(|e| Err(format!("Create folder failed: {e}")));
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if !this.file_browser_open
                        || this.vault_status.locked
                        || this.file_browser_session_id.as_deref() != Some(expected_sid.as_str())
                        || this.file_browser_req_gen != req_gen
                    {
                        return;
                    }
                    this.file_browser_busy_op = None;
                    match res {
                        Ok(_) => {
                            this.file_browser_new_folder_open = false;
                            this.file_browser_new_folder_input
                                .update(cx, |inp, cx| inp.set_value("", window, cx));
                            this.refresh_remote_file_browser(window, cx);
                        }
                        Err(err) => {
                            this.file_browser_error = Some(err);
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    pub fn start_remote_rename_entry(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_browser_busy_op.is_some() {
            return;
        }
        self.file_browser_new_folder_open = false;
        self.file_browser_pending_delete = None;
        self.file_browser_renaming_entry = Some(name.clone());
        self.file_browser_rename_input
            .update(cx, |inp, cx| inp.set_value(name, window, cx));
        self.file_browser_rename_input
            .update(cx, |inp, cx| inp.focus(window, cx));
        cx.notify();
    }

    pub fn submit_remote_rename_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault_status.locked || self.file_browser_busy_op.is_some() {
            return;
        }
        let (Some(sess), Some(parent), Some(old_name)) = (
            self.active_session.clone(),
            self.file_browser_current_path.clone(),
            self.file_browser_renaming_entry.clone(),
        ) else {
            return;
        };
        let new_name = self
            .file_browser_rename_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if new_name.is_empty() || new_name == old_name {
            self.file_browser_renaming_entry = None;
            cx.notify();
            return;
        }
        let full_path = crate::file_browser::join_windows_child_path(&parent, &old_name);
        let expected_sid = sess.id.clone();
        self.file_browser_req_gen = self.file_browser_req_gen.wrapping_add(1);
        let req_gen = self.file_browser_req_gen;
        self.file_browser_busy_op = Some(format!("Renaming \"{old_name}\"…"));
        self.file_browser_error = None;
        cx.notify();

        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        let win_handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.rename_remote_entry(&full_path, &new_name).await })
                .await
                .unwrap_or_else(|e| Err(format!("Rename failed: {e}")));
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if !this.file_browser_open
                        || this.vault_status.locked
                        || this.file_browser_session_id.as_deref() != Some(expected_sid.as_str())
                        || this.file_browser_req_gen != req_gen
                    {
                        return;
                    }
                    this.file_browser_busy_op = None;
                    match res {
                        Ok(_) => {
                            this.file_browser_renaming_entry = None;
                            this.refresh_remote_file_browser(window, cx);
                        }
                        Err(err) => {
                            this.file_browser_error = Some(err);
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    pub fn arm_or_delete_remote_entry(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vault_status.locked || self.file_browser_busy_op.is_some() {
            return;
        }
        let now = Instant::now();
        let confirmed = self
            .file_browser_pending_delete
            .as_ref()
            .is_some_and(|(armed, exp)| armed == &name && now < *exp);
        if !confirmed {
            self.file_browser_pending_delete = Some((name, now + Duration::from_secs(4)));
            cx.notify();
            return;
        }
        self.file_browser_pending_delete = None;
        let (Some(sess), Some(parent)) = (
            self.active_session.clone(),
            self.file_browser_current_path.clone(),
        ) else {
            return;
        };
        let full_path = crate::file_browser::join_windows_child_path(&parent, &name);
        let expected_sid = sess.id.clone();
        self.file_browser_req_gen = self.file_browser_req_gen.wrapping_add(1);
        let req_gen = self.file_browser_req_gen;
        self.file_browser_busy_op = Some(format!("Deleting \"{name}\"…"));
        self.file_browser_error = None;
        cx.notify();

        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        let win_handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.delete_remote_entry(&full_path).await })
                .await
                .unwrap_or_else(|e| Err(format!("Delete failed: {e}")));
            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if !this.file_browser_open
                        || this.vault_status.locked
                        || this.file_browser_session_id.as_deref() != Some(expected_sid.as_str())
                        || this.file_browser_req_gen != req_gen
                    {
                        return;
                    }
                    this.file_browser_busy_op = None;
                    match res {
                        Ok(_) => {
                            this.refresh_remote_file_browser(window, cx);
                        }
                        Err(err) => {
                            this.file_browser_error = Some(err);
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    pub fn active_privacy_curtain_lock_local_input(&self) -> bool {
        self.active_session_id
            .as_deref()
            .and_then(|sid| self.session_curtain_lock_prefs.get(sid).copied())
            .unwrap_or(true)
    }

    pub fn set_privacy_curtain_lock_local_input(
        &mut self,
        locked: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(sid) = self.active_session_id.clone() {
            self.session_curtain_lock_prefs.insert(sid, locked);
        }
        if let Some(ref s) = self.active_session {
            let info = s.get_info();
            if info.connected
                && info.privacy_curtain_active
                && let Err(err) = s.set_privacy_curtain(true, locked)
            {
                self.show_toast(err, "warning", cx);
            }
        }
        cx.notify();
    }

    pub fn set_privacy_curtain_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let sid = s.id.clone();
        let now = Instant::now();
        if self
            .privacy_curtain_in_flight
            .as_ref()
            .is_some_and(|(in_sid, exp)| in_sid == &sid && now < *exp)
        {
            return;
        }
        let lock_local = self.active_privacy_curtain_lock_local_input();
        if let Err(err) = s.set_privacy_curtain(enabled, lock_local) {
            self.show_toast(err, "warning", cx);
        } else {
            self.privacy_curtain_in_flight = Some((sid, now + Duration::from_secs(4)));
            cx.notify();
        }
    }

    pub fn toggle_privacy_curtain(&mut self, cx: &mut Context<Self>) {
        let currently_active = self
            .active_session
            .as_ref()
            .is_some_and(|s| s.get_info().privacy_curtain_active);
        self.set_privacy_curtain_enabled(!currently_active, cx);
    }

    pub fn cancel_pending_approval_session(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sid) = self.active_session_id.clone() {
            self.end_session(&sid, window, cx);
            self.show_toast("Cancelled connection approval request", "info", cx);
        }
    }

    pub fn active_video_codec_config(&self) -> versyxdesk_core::types::VideoCodecConfigPayload {
        self.active_session_id
            .as_deref()
            .and_then(|sid| self.session_video_configs.get(sid).copied())
            .unwrap_or_default()
    }

    fn update_active_video_codec_config(
        &mut self,
        mutate: impl FnOnce(&mut versyxdesk_core::types::VideoCodecConfigPayload),
        cx: &mut Context<Self>,
    ) {
        let Some(sid) = self.active_session_id.clone() else {
            return;
        };
        let entry = self.session_video_configs.entry(sid).or_default();
        mutate(entry);
        let cfg = *entry;
        if let Some(ref s) = self.active_session {
            let info = s.get_info();
            if info.connected
                && info.video_codec_supported
                && let Err(err) = s.set_video_codec_config(cfg)
            {
                self.show_toast(err, "warning", cx);
            }
        }
        cx.notify();
    }

    pub fn set_video_codec_mode(
        &mut self,
        mode: versyxdesk_core::types::VideoCodecMode,
        cx: &mut Context<Self>,
    ) {
        self.update_active_video_codec_config(|c| c.mode = mode, cx);
    }

    pub fn set_video_max_bitrate_kbps(&mut self, kbps: u32, cx: &mut Context<Self>) {
        self.update_active_video_codec_config(|c| c.max_bitrate_kbps = kbps, cx);
    }

    pub fn set_video_lossless_polish(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.update_active_video_codec_config(|c| c.lossless_text_refinement = enabled, cx);
    }

    pub fn set_video_hdr_tone_map(
        &mut self,
        op: versyxdesk_core::types::HdrToneMapOperator,
        cx: &mut Context<Self>,
    ) {
        self.update_active_video_codec_config(|c| c.hdr_tone_map = op, cx);
    }

    pub fn open_downloads_folder(&mut self, cx: &mut Context<Self>) {
        let dir = resolve_default_downloads_dir();
        self.open_local_path_in_explorer(dir, false, cx);
    }

    /// Reveals a local file or opens a local folder in Windows Explorer off the GPUI UI thread
    /// using `%SystemRoot%\explorer.exe` (`CREATE_NO_WINDOW`) so GPUI's `AppCell` is never borrowed
    /// re-entrantly and PATH hijacking is impossible.
    pub fn open_local_path_in_explorer(
        &mut self,
        path: std::path::PathBuf,
        select_file: bool,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { open_path_in_explorer_sync(&path, select_file) })
                .await;
            if let Err(err) = res {
                let _ = weak.update(cx, |this, cx| {
                    this.show_toast(err, "warning", cx);
                });
            }
        })
        .detach();
    }

    pub fn trigger_discovery(&mut self, cx: &mut Context<Self>) {
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        let edited_url = self
            .provider_inputs
            .ollama_base_url
            .read(cx)
            .value()
            .trim()
            .to_string();
        let ol_url = if edited_url.is_empty() {
            CONFIG_STORE.get_config().providers.ollama.base_url
        } else {
            normalize_ollama_base_url(Some(&edited_url))
        };
        cx.spawn(async move |_, cx| {
            let Ok((harnesses, anth, oai, gem, ollama_res)) = rt
                .spawn(async move {
                    tokio::join!(
                        harness::scan_local_harnesses(),
                        anthropic::fetch_anthropic_models(),
                        openai_sub::fetch_openai_sub_models(),
                        gemini::fetch_gemini_models(),
                        ollama::fetch_ollama_models(Some(&ol_url)),
                    )
                })
                .await
            else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                this.discovered_harnesses = harnesses;
                this.harnesses_scanned = true;
                this.anthropic_models = anth.0;
                this.openai_models = oai.0;
                this.openai_models_source = oai.1.to_string();
                this.gemini_models = gem.0;
                this.gemini_models_source = gem.1.to_string();
                this.ollama_discovery = Some(ollama_res);
                this.sanitized_config = CONFIG_STORE.get_sanitized_config();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn close_provider_dropdowns(&mut self) {
        self.anthropic_model_dropdown_open = false;
        self.openai_model_dropdown_open = false;
        self.gemini_model_dropdown_open = false;
        self.openai_compat_model_dropdown_open = false;
    }

    /// Re-synchronizes all Providers tab `InputState` fields and draft toggles from the active
    /// `CONFIG_STORE` snapshot (used after Vault unlock or `.vxdbackup` restore so stale pre-unlock
    /// or pre-restore UI drafts can never silently overwrite restored provider settings).
    pub fn sync_provider_inputs_from_config(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cfg = CONFIG_STORE.get_sanitized_config();
        let p = &cfg.providers;
        let set = |ent: &Entity<InputState>, val: String, win: &mut Window, cx: &mut Context<Self>| {
            ent.update(cx, |st, cx| st.set_value(val, win, cx));
        };

        set(&self.provider_inputs.anthropic_key, String::new(), window, cx);
        set(&self.provider_inputs.anthropic_base_url, p.anthropic.base_url.clone(), window, cx);
        set(&self.provider_inputs.anthropic_model, p.anthropic.model.clone(), window, cx);
        set(&self.provider_inputs.anthropic_max_tokens, p.anthropic.max_tokens.to_string(), window, cx);
        set(&self.provider_inputs.anthropic_thinking, p.anthropic.thinking_budget.unwrap_or(0).to_string(), window, cx);

        self.openai_mode_draft = p.openai_sub.mode;
        set(&self.provider_inputs.openai_model, p.openai_sub.model.clone(), window, cx);
        set(&self.provider_inputs.openai_api_key, String::new(), window, cx);
        set(&self.provider_inputs.openai_oauth_token, String::new(), window, cx);
        set(&self.provider_inputs.openai_base_url, p.openai_sub.base_url.clone(), window, cx);
        set(&self.provider_inputs.openai_codex_base_url, p.openai_sub.codex_base_url.clone(), window, cx);

        set(&self.provider_inputs.gemini_key, String::new(), window, cx);
        set(&self.provider_inputs.gemini_base_url, p.gemini.base_url.clone(), window, cx);
        set(&self.provider_inputs.gemini_model, p.gemini.model.clone(), window, cx);
        set(&self.provider_inputs.gemini_max_tokens, p.gemini.max_tokens.to_string(), window, cx);
        set(&self.provider_inputs.gemini_thinking, p.gemini.thinking_budget.unwrap_or(0).to_string(), window, cx);

        self.openai_compat_preset_draft = p.openai_compat.preset.clone();
        self.openai_compat_auth_draft = p.openai_compat.auth_style;
        self.openai_compat_supports_tools_draft = p.openai_compat.supports_tools;
        set(&self.provider_inputs.openai_compat_key, String::new(), window, cx);
        set(&self.provider_inputs.openai_compat_base_url, p.openai_compat.base_url.clone(), window, cx);
        set(&self.provider_inputs.openai_compat_model, p.openai_compat.model.clone(), window, cx);
        set(&self.provider_inputs.openai_compat_api_version, p.openai_compat.api_version.clone().unwrap_or_default(), window, cx);
        set(&self.provider_inputs.openai_compat_max_tokens, p.openai_compat.max_tokens.to_string(), window, cx);

        self.harness_preset_draft = p.local_harness.harness;
        self.harness_mode_draft = if p.local_harness.harness.is_mcp_only() {
            HarnessMode::Mcp
        } else {
            p.local_harness.mode
        };
        self.harness_timeout_ms_draft = p.local_harness.timeout_ms;
        set(&self.provider_inputs.harness_binary, p.local_harness.binary_path.clone(), window, cx);
        set(&self.provider_inputs.harness_model, p.local_harness.model.clone(), window, cx);
        set(&self.provider_inputs.harness_extra_args, p.local_harness.extra_args.clone(), window, cx);
        set(&self.provider_inputs.harness_custom_cmd, p.local_harness.custom_command_template.clone(), window, cx);
        set(&self.provider_inputs.harness_custom_mins, (p.local_harness.timeout_ms / 60_000).to_string(), window, cx);

        set(&self.provider_inputs.ollama_base_url, p.ollama.base_url.clone(), window, cx);
        set(&self.provider_inputs.ollama_model, p.ollama.model.clone(), window, cx);
        set(&self.provider_inputs.ollama_num_ctx, p.ollama.num_ctx.to_string(), window, cx);
        set(&self.provider_inputs.ollama_keep_alive, p.ollama.keep_alive.clone(), window, cx);

        self.close_provider_dropdowns();
        self.sanitized_config = cfg;
    }

    pub fn clear_saved_provider_api_key(
        &mut self,
        provider: ProviderId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = CONFIG_STORE.update_provider_config(provider, json!({ "clearApiKey": true })) {
            self.provider_banner = Some((BannerKind::Error, err));
            cx.notify();
            return;
        }
        match provider {
            ProviderId::Gemini => {
                self.provider_inputs
                    .gemini_key
                    .update(cx, |st, cx| st.set_value(String::new(), window, cx));
            }
            ProviderId::OpenAICompat => {
                self.provider_inputs
                    .openai_compat_key
                    .update(cx, |st, cx| st.set_value(String::new(), window, cx));
            }
            _ => {}
        }
        self.sanitized_config = CONFIG_STORE.get_sanitized_config();
        self.provider_banner = Some((BannerKind::Info, "Saved API key cleared.".into()));
        cx.notify();
    }

    /// Switches the Providers inspection tab without silently mutating the active saved engine
    /// (users confirm activation via "Save & Use", while the green dot always indicates the live engine).
    pub fn select_provider_card(
        &mut self,
        subtab: ProvidersSubTab,
        provider: ProviderId,
        cx: &mut Context<Self>,
    ) {
        self.providers_subtab = subtab;
        self.close_provider_dropdowns();
        self.provider_banner = None;
        match provider {
            ProviderId::OpenAISub => {
                self.refresh_openai_models_for_mode(self.openai_mode_draft, cx);
            }
            ProviderId::Gemini => {
                self.refresh_gemini_models(cx);
            }
            ProviderId::OpenAICompat => {
                self.refresh_openai_compat_models(false, cx);
            }
            ProviderId::LocalHarness
                if self.harness_preset_draft == HarnessPreset::Antigravity
                    && self.antigravity_models.is_empty() =>
            {
                self.refresh_antigravity_models(cx);
            }
            _ => {}
        }
        cx.notify();
    }

    pub fn refresh_gemini_models(&mut self, cx: &mut Context<Self>) {
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (models, src) = rt
                .spawn(gemini::fetch_gemini_models())
                .await
                .unwrap_or_else(|_| (gemini::fallback_gemini_models(), "fallback"));
            let _ = weak.update(cx, |this, cx| {
                this.gemini_models = models;
                this.gemini_models_source = src.to_string();
                this.sanitized_config = CONFIG_STORE.get_sanitized_config();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_openai_compat_models(&mut self, show_feedback: bool, cx: &mut Context<Self>) {
        if show_feedback {
            self.provider_banner = Some((BannerKind::Info, "Fetching models from endpoint…".into()));
            cx.notify();
        }
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Ok(res) = rt.spawn(openai_compat::fetch_openai_compat_models()).await else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                let count = res.models.len();
                this.openai_compat_models = res.models;
                this.openai_compat_models_source = res.source.to_string();
                if count > 0 {
                    this.openai_compat_custom_model_mode = false;
                }
                if show_feedback {
                    if let Some(err) = res.error {
                        this.provider_banner = Some((BannerKind::Error, err));
                    } else if count > 0 {
                        this.provider_banner = Some((
                            BannerKind::Success,
                            format!("Discovered {count} model{} from endpoint.", if count == 1 { "" } else { "s" }),
                        ));
                    } else {
                        this.provider_banner = Some((
                            BannerKind::Info,
                            "Endpoint reachable, but /models returned 0 entries — enter a custom model ID below.".into(),
                        ));
                    }
                }
                this.sanitized_config = CONFIG_STORE.get_sanitized_config();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_antigravity_models(&mut self, cx: &mut Context<Self>) {
        if self.antigravity_models_loading {
            return;
        }
        self.antigravity_models_loading = true;
        cx.notify();
        let bin = self
            .provider_inputs
            .harness_binary
            .read(cx)
            .value()
            .trim()
            .to_string();
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move {
                    harness::list_antigravity_models((!bin.is_empty()).then_some(bin.as_str()))
                        .await
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                this.antigravity_models_loading = false;
                match res {
                    Ok(models) => {
                        this.antigravity_models = models;
                    }
                    Err(err) => {
                        this.provider_banner = Some((BannerKind::Error, err));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_openai_compat_preset(
        &mut self,
        preset_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = openai_compat::find_openai_compat_preset(preset_id) else {
            return;
        };
        self.openai_compat_preset_draft = p.id.to_string();
        self.openai_compat_auth_draft = p.default_auth_style;
        self.openai_compat_supports_tools_draft = p.default_supports_tools;
        self.openai_compat_model_dropdown_open = false;
        self.openai_compat_models.clear();
        self.openai_compat_models_source.clear();
        if !p.default_base_url.is_empty() {
            self.provider_inputs
                .openai_compat_base_url
                .update(cx, |st, cx| {
                    st.set_value(p.default_base_url.to_string(), window, cx)
                });
        }
        self.provider_inputs
            .openai_compat_model
            .update(cx, |st, cx| {
                st.set_value(p.default_model.to_string(), window, cx)
            });
        self.provider_inputs
            .openai_compat_api_version
            .update(cx, |st, cx| {
                st.set_value(
                    p.default_api_version.unwrap_or("").to_string(),
                    window,
                    cx,
                )
            });
        cx.notify();
    }

    pub fn refresh_openai_models_for_mode(
        &mut self,
        mode: OpenAISubMode,
        cx: &mut Context<Self>,
    ) {
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (models, src) = rt
                .spawn(openai_sub::fetch_openai_sub_models_for_mode(mode))
                .await
                .unwrap_or_default();
            let _ = weak.update(cx, |this, cx| {
                this.openai_models = models;
                this.openai_models_source = src.to_string();
                this.sanitized_config = CONFIG_STORE.get_sanitized_config();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn test_provider_connection(
        &mut self,
        provider: ProviderId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.provider_testing {
            return;
        }
        // Persist draft provider fields first so Test verifies the edited URL/key/model!
        if let Err(err) = self.persist_provider_draft(provider, window, cx) {
            self.provider_banner = Some((BannerKind::Error, err));
            cx.notify();
            return;
        }
        self.provider_testing = true;
        self.provider_banner = Some((BannerKind::Info, "Testing provider connection…".into()));
        cx.notify();
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(versyxdesk_core::agent::providers::test_provider(provider))
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                this.provider_testing = false;
                this.provider_banner = Some(match res {
                    Ok(msg) => (BannerKind::Success, msg),
                    Err(err) => (BannerKind::Error, err),
                });
                this.sanitized_config = CONFIG_STORE.get_sanitized_config();
                cx.notify();
            });
        })
        .detach();
    }

    /// Two-step host delete: first click arms confirmation for 3.5s, second click deletes
    /// the host and cleanly disposes any active/background sessions targeting it.
    pub fn request_delete_host(
        &mut self,
        host_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let confirmed = self
            .pending_delete_host
            .as_ref()
            .map(|(id, exp)| id == host_id && now < *exp)
            .unwrap_or(false);
        if confirmed {
            self.pending_delete_host = None;
            let orphan_sids: Vec<String> = SESSION_MANAGER
                .list_sessions()
                .into_iter()
                .filter(|s| s.host_id == host_id)
                .map(|s| s.id)
                .collect();
            for sid in orphan_sids {
                self.end_session(&sid, window, cx);
            }
            let _ = CONFIG_STORE.delete_host(host_id);
            self.refresh_all_snapshots(cx);
            self.show_toast("Removed saved Windows target", "info", cx);
        } else {
            self.pending_delete_host =
                Some((host_id.to_string(), now + Duration::from_millis(3500)));
            cx.notify();
        }
    }

    pub fn toggle_overlays(&mut self, cx: &mut Context<Self>) {
        let next = !self.show_overlays;
        self.show_overlays = next;
        self.sanitized_config.ui = CONFIG_STORE.set_show_overlays(next);
        cx.notify();
    }

    pub fn set_hovered_overlay(
        &mut self,
        target: Option<OverlayHighlightTarget>,
        cx: &mut Context<Self>,
    ) {
        if self.hovered_overlay != target {
            self.hovered_overlay = target;
            cx.notify();
        }
    }

    pub fn is_viewport_draw_dragging(&self) -> bool {
        self.viewport_draw
            .as_ref()
            .is_some_and(|d| d.drag_start.is_some())
    }

    pub fn start_viewport_draw(
        &mut self,
        target: ViewportDrawTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ref _sess) = self.active_session else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        self.exit_side_by_side_monitors(window, cx);
        self.unlock_relative_mouse(true, cx);
        self.cancel_active_pinch();
        self.pen_input.clear_window(self.window_hwnd);
        self.refresh_active_host_cache();
        self.release_held_modifiers(cx);
        self.close_topbar_popovers();

        if !self.show_overlays {
            self.show_overlays = true;
            self.sanitized_config.ui = CONFIG_STORE.set_show_overlays(true);
        }

        let (resolved_target, initial_name, preseeded_rect, placeholder) = match target {
            ViewportDrawTarget::SavedRegion { editing_name } => {
                if let Some(orig_name) = editing_name
                    && let Some(reg) = self
                        .active_host_regions
                        .iter()
                        .find(|r| r.name.to_lowercase() == orig_name.to_lowercase())
                {
                    let rect = ScreenRegion {
                        x: reg.x,
                        y: reg.y,
                        width: reg.width.max(1),
                        height: reg.height.max(1),
                    };
                    (
                        ViewportDrawTarget::SavedRegion {
                            editing_name: Some(reg.name.clone()),
                        },
                        reg.name.clone(),
                        Some(rect),
                        "Region name (e.g. chat_input)",
                    )
                } else {
                    let existing: Vec<String> = self
                        .active_host_regions
                        .iter()
                        .map(|r| r.name.clone())
                        .collect();
                    (
                        ViewportDrawTarget::SavedRegion { editing_name: None },
                        suggest_unique_overlay_name("region", &existing),
                        None,
                        "Region name (e.g. chat_input)",
                    )
                }
            }
            ViewportDrawTarget::ProtectedZone { editing_index, .. } => {
                if let Some(ix) = editing_index
                    && let Some(z) = self.active_host_guardrails.protected_zones.get(ix).cloned()
                {
                    let rect = preseed_protected_zone_rect(&z);
                    (
                        ViewportDrawTarget::ProtectedZone {
                            editing_index: Some(ix),
                            editing_original: Some(z.clone()),
                        },
                        z.name,
                        rect,
                        "Protected zone name (e.g. taskbar_power)",
                    )
                } else {
                    let existing: Vec<String> = self
                        .active_host_guardrails
                        .protected_zones
                        .iter()
                        .map(|z| z.name.clone())
                        .collect();
                    (
                        ViewportDrawTarget::new_protected_zone(),
                        suggest_unique_overlay_name("zone", &existing),
                        None,
                        "Protected zone name (e.g. taskbar_power)",
                    )
                }
            }
            ViewportDrawTarget::RegionWatcher => {
                // Preserve any custom name the user already typed when redrawing from the open creator
                let current_typed = self
                    .control_inputs
                    .watcher_name
                    .read(cx)
                    .value()
                    .trim()
                    .to_string();
                let initial = if self.watcher_form_open && !current_typed.is_empty() {
                    current_typed
                } else {
                    let existing: Vec<String> = self
                        .all_watchers
                        .iter()
                        .map(|w| w.name.clone())
                        .collect();
                    suggest_unique_overlay_name("watch", &existing)
                };
                (
                    ViewportDrawTarget::RegionWatcher,
                    initial,
                    self.watcher_draft_region,
                    "Watcher name (e.g. build_output)",
                )
            }
        };

        self.draw_name_input.update(cx, |st, cx| {
            st.set_placeholder(placeholder, window, cx);
            st.set_value(initial_name.clone(), window, cx);
        });
        if let Some(rect) = preseeded_rect {
            self.sync_controls_inputs_for_draw(
                &resolved_target,
                Some(&initial_name),
                rect,
                window,
                cx,
            );
        }

        self.viewport_draw = Some(ViewportDrawState {
            target: resolved_target,
            drag_start: None,
            drag_current: None,
            draft_rect: preseeded_rect,
        });
        // When editing an existing item with a pre-seeded rectangle, focus the HUD name input so
        // operators can type immediately to rename (dragging on the canvas still works seamlessly).
        if preseeded_rect.is_some() {
            self.draw_name_input
                .update(cx, |st, cx| st.focus(window, cx));
        } else {
            window.focus(&self.viewport_focus, cx);
        }
        cx.notify();
    }

    fn sync_controls_inputs_for_draw(
        &self,
        target: &ViewportDrawTarget,
        name: Option<&str>,
        rect: ScreenRegion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let set = |ent: &Entity<InputState>, v: String, w: &mut Window, cx: &mut Context<Self>| {
            ent.update(cx, |st, cx| st.set_value(v, w, cx));
        };
        match target {
            ViewportDrawTarget::SavedRegion { .. } => {
                if let Some(n) = name {
                    set(&self.control_inputs.region_name, n.to_string(), window, cx);
                }
                set(&self.control_inputs.region_x, rect.x.to_string(), window, cx);
                set(&self.control_inputs.region_y, rect.y.to_string(), window, cx);
                set(
                    &self.control_inputs.region_w,
                    rect.width.to_string(),
                    window,
                    cx,
                );
                set(
                    &self.control_inputs.region_h,
                    rect.height.to_string(),
                    window,
                    cx,
                );
            }
            ViewportDrawTarget::ProtectedZone { .. } => {
                if let Some(n) = name {
                    set(&self.control_inputs.zone_name, n.to_string(), window, cx);
                }
                set(&self.control_inputs.zone_x, rect.x.to_string(), window, cx);
                set(&self.control_inputs.zone_y, rect.y.to_string(), window, cx);
                set(
                    &self.control_inputs.zone_w,
                    rect.width.to_string(),
                    window,
                    cx,
                );
                set(
                    &self.control_inputs.zone_h,
                    rect.height.to_string(),
                    window,
                    cx,
                );
            }
            ViewportDrawTarget::RegionWatcher => {
                if let Some(n) = name {
                    set(&self.control_inputs.watcher_name, n.to_string(), window, cx);
                }
            }
        }
    }

    pub fn begin_viewport_draw_drag(
        &mut self,
        rx: i32,
        ry: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ref mut draw) = self.viewport_draw else {
            return;
        };
        draw.drag_start = Some((rx, ry));
        draw.drag_current = Some((rx, ry));
        self.update_hover_coords_now(rx, ry, cx);
        // Move focus off any sidebar/HUD text box while rubber-banding
        if !self.viewport_focus.is_focused(window) {
            window.focus(&self.viewport_focus, cx);
        }
        cx.notify();
    }

    pub fn update_viewport_draw_drag(&mut self, rx: i32, ry: i32, cx: &mut Context<Self>) {
        let Some(ref mut draw) = self.viewport_draw else {
            return;
        };
        if draw.drag_start.is_none() {
            return;
        }
        if draw.drag_current != Some((rx, ry)) {
            draw.drag_current = Some((rx, ry));
            self.hover_coords = Some((rx, ry));
            self.hover_coords_view
                .update(cx, |hv, cx| hv.set_coords(Some((rx, ry)), cx));
            cx.notify();
        }
    }

    pub fn finish_viewport_draw_drag(
        &mut self,
        end: Option<(i32, i32)>,
        remote_w: u32,
        remote_h: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ref mut draw) = self.viewport_draw else {
            return;
        };
        let Some(start) = draw.drag_start.take() else {
            return;
        };
        let finish = end.or(draw.drag_current.take()).unwrap_or(start);
        draw.drag_current = None;

        if let Some(rect) = normalize_drag_rect(start, finish, remote_w, remote_h) {
            draw.draft_rect = Some(rect);
            let target = draw.target.clone();
            self.sync_controls_inputs_for_draw(&target, None, rect, window, cx);
            self.draw_name_input
                .update(cx, |st, cx| st.focus(window, cx));
            cx.notify();
        } else {
            self.show_toast(
                format!("Drag at least {MIN_DRAW_RECT_PX}×{MIN_DRAW_RECT_PX} px to define a rectangle"),
                "warning",
                cx,
            );
        }
    }

    pub fn abort_active_draw_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(ref mut draw) = self.viewport_draw
            && draw.drag_start.is_some()
        {
            draw.drag_start = None;
            draw.drag_current = None;
            cx.notify();
        }
    }

    pub fn reset_viewport_draw_rect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ref mut draw) = self.viewport_draw {
            draw.drag_start = None;
            draw.drag_current = None;
            draw.draft_rect = None;
            window.focus(&self.viewport_focus, cx);
            cx.notify();
        }
    }

    pub fn cancel_viewport_draw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewport_draw.take().is_some() {
            self.restore_viewport_focus_if_unblocked(window, cx);
            cx.notify();
        }
    }

    pub fn commit_viewport_draw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref sess) = self.active_session else {
            self.viewport_draw = None;
            cx.notify();
            return;
        };
        let host_id = sess.host.id.clone();
        let Some(draw) = self.viewport_draw.clone() else {
            return;
        };
        let Some(rect) = draw.draft_rect else {
            self.show_toast("Drag a rectangle on the desktop first", "warning", cx);
            return;
        };
        let name = self.draw_name_input.read(cx).value().trim().to_string();

        match draw.target {
            ViewportDrawTarget::SavedRegion { editing_name } => {
                let existing_regions = CONFIG_STORE
                    .get_host(&host_id)
                    .and_then(|h| h.saved_regions)
                    .unwrap_or_default();
                let delete_old = match validate_saved_region_commit(
                    &existing_regions,
                    editing_name.as_deref(),
                    &name,
                ) {
                    Ok(old) => old,
                    Err(msg) => {
                        self.show_toast(msg, "warning", cx);
                        self.draw_name_input
                            .update(cx, |st, cx| st.focus(window, cx));
                        return;
                    }
                };
                let preserved_desc = editing_name.as_deref().and_then(|old| {
                    let old_lower = old.to_lowercase();
                    existing_regions
                        .iter()
                        .find(|r| r.name.to_lowercase() == old_lower)
                        .and_then(|r| r.description.clone())
                });
                let upsert_res = CONFIG_STORE.upsert_host_region(
                    &host_id,
                    SavedRegion {
                        name: name.clone(),
                        description: preserved_desc,
                        x: rect.x,
                        y: rect.y,
                        width: rect.width,
                        height: rect.height,
                    },
                );
                match upsert_res {
                    Ok(_) => {
                        if let Some(ref old_name) = delete_old {
                            let _ = CONFIG_STORE.delete_host_region(&host_id, old_name);
                            let old_lower = old_name.to_lowercase();
                            if self
                                .dvr_export_region_name
                                .as_deref()
                                .is_some_and(|sel| sel.to_lowercase() == old_lower)
                            {
                                self.dvr_export_region_name = Some(name.clone());
                            }
                        } else if self.show_sidebar
                            && self.sidebar_tab == SidebarTab::Dvr
                            && self.dvr_export_panel_open
                            && editing_name.is_none()
                        {
                            self.dvr_export_region_name = Some(name.clone());
                        }
                        self.control_inputs
                            .region_name
                            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                        self.viewport_draw = None;
                        self.hovered_overlay = None;
                        self.refresh_all_snapshots(cx);
                        if !self.has_active_overlay() {
                            window.focus(&self.viewport_focus, cx);
                        }
                        self.show_toast(
                            format!(
                                "Saved region \"{name}\" ({}×{} @ {},{})",
                                rect.width, rect.height, rect.x, rect.y
                            ),
                            "info",
                            cx,
                        );
                    }
                    Err(e) => self.show_toast(e, "warning", cx),
                }
            }
            ViewportDrawTarget::ProtectedZone {
                editing_index,
                editing_original,
            } => {
                let mut current = CONFIG_STORE
                    .get_host(&host_id)
                    .and_then(|h| h.guardrails)
                    .unwrap_or_default();
                let resolved_idx = match validate_protected_zone_commit(
                    &current.protected_zones,
                    editing_index,
                    editing_original.as_ref(),
                    &name,
                ) {
                    Ok(ix) => ix,
                    Err(msg) => {
                        self.show_toast(msg, "warning", cx);
                        self.draw_name_input
                            .update(cx, |st, cx| st.focus(window, cx));
                        return;
                    }
                };
                let zone = ProtectedZone {
                    name: name.clone(),
                    x: i32::try_from(rect.x).unwrap_or(i32::MAX),
                    y: i32::try_from(rect.y).unwrap_or(i32::MAX),
                    width: rect.width,
                    height: rect.height,
                };
                if let Some(idx) = resolved_idx {
                    current.protected_zones[idx] = zone;
                } else {
                    current.protected_zones.push(zone);
                }
                match CONFIG_STORE.update_host_guardrails(
                    &host_id,
                    None,
                    Some(current.protected_zones),
                ) {
                    Ok(_) => {
                        self.control_inputs
                            .zone_name
                            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                        self.viewport_draw = None;
                        self.hovered_overlay = None;
                        self.refresh_all_snapshots(cx);
                        if !self.has_active_overlay() {
                            window.focus(&self.viewport_focus, cx);
                        }
                        self.show_toast(
                            format!(
                                "Protected zone \"{name}\" saved ({}×{} @ {},{})",
                                rect.width, rect.height, rect.x, rect.y
                            ),
                            "info",
                            cx,
                        );
                    }
                    Err(e) => self.show_toast(e, "warning", cx),
                }
            }
            ViewportDrawTarget::RegionWatcher => {
                let clean = if name.is_empty() {
                    let existing: Vec<String> =
                        self.all_watchers.iter().map(|w| w.name.clone()).collect();
                    suggest_unique_overlay_name("watch", &existing)
                } else {
                    name
                };
                self.watcher_draft_region = Some(rect);
                self.watcher_draft_region_name = None;
                self.watcher_form_error = None;
                self.control_inputs
                    .watcher_name
                    .update(cx, |st, cx| st.set_value(clean.clone(), window, cx));
                self.watcher_form_open = true;
                self.show_sidebar = true;
                self.sidebar_tab = SidebarTab::Controls;
                self.viewport_draw = None;
                self.hovered_overlay = None;
                self.show_toast(
                    format!(
                        "Watch region captured ({}×{} @ {},{}) — configure trigger & click Arm Watcher",
                        rect.width, rect.height, rect.x, rect.y
                    ),
                    "info",
                    cx,
                );
                cx.notify();
            }
        }
    }

    // ==================== Visual Region Watchers & Smart Alerts ====================

    /// Synchronizes cached Region Watchers & alerts using an O(1) lock-free revision check and
    /// dispatches native Windows Action Center toasts in chronological (oldest-to-newest) order.
    fn sync_watchers_and_dispatch_toasts(&mut self) -> bool {
        let cur_watchers_rev = REGION_WATCHER_MANAGER.revision();
        if cur_watchers_rev == self.last_seen_watchers_rev {
            return false;
        }
        self.last_seen_watchers_rev = cur_watchers_rev;
        let mut changed = false;

        let next_watchers = REGION_WATCHER_MANAGER.list_all_watchers();
        if next_watchers != self.all_watchers {
            self.all_watchers = next_watchers;
            changed = true;
        }
        let next_alerts = REGION_WATCHER_MANAGER.list_recent_alerts();
        if next_alerts != self.watcher_alerts {
            if !self.vault_status.locked {
                // `next_alerts` is ordered newest-first; iterate `.rev()` so toasts fire oldest -> newest
                // and `DesktopNotifier::last_session_id` points to the newest alert in the batch!
                for alert in next_alerts.iter().rev() {
                    if alert.notify_toast && self.seen_toast_alert_ids.insert(alert.alert_id.clone())
                    {
                        let title = format!("VersyxDesk · {}", alert.host_name);
                        let body = match alert.ocr_snippet.as_deref().filter(|s| !s.is_empty()) {
                            Some(snip) => {
                                format!("{}: {} ({snip})", alert.watcher_name, alert.summary)
                            }
                            None => format!("{}: {}", alert.watcher_name, alert.summary),
                        };
                        self.desktop_notifier
                            .notify(title, body, alert.session_id.clone());
                    }
                }
            }
            if self.seen_toast_alert_ids.len() > 128 {
                let keep: HashSet<String> =
                    next_alerts.iter().map(|a| a.alert_id.clone()).collect();
                self.seen_toast_alert_ids = keep;
            }
            self.watcher_alerts = next_alerts;
            changed = true;
        }
        changed
    }

    pub fn open_watcher_creator_from_saved_region(
        &mut self,
        reg: &SavedRegion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rect = ScreenRegion {
            x: reg.x,
            y: reg.y,
            width: reg.width.max(1),
            height: reg.height.max(1),
        };
        let suggested = format!("Watch {}", reg.name);
        self.watcher_draft_region = Some(rect);
        self.watcher_draft_region_name = Some(reg.name.clone());
        self.watcher_form_error = None;
        self.watcher_form_open = true;
        self.control_inputs
            .watcher_name
            .update(cx, |st, cx| st.set_value(suggested, window, cx));
        self.show_sidebar = true;
        self.sidebar_tab = SidebarTab::Controls;
        cx.notify();
    }

    pub fn submit_create_region_watcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _tokio_guard = self.tokio_rt.enter();
        let Some(sid) = self.active_session_id.clone() else {
            self.watcher_form_error = Some("Connect to a Windows target first.".into());
            cx.notify();
            return;
        };
        let Some(rect) = self.watcher_draft_region else {
            self.watcher_form_error =
                Some("Click \"Draw on Canvas\" or \"Watch\" on a Saved Region first.".into());
            cx.notify();
            return;
        };
        let raw_name = self.control_inputs.watcher_name.read(cx).value().trim().to_string();
        let name = if raw_name.is_empty() {
            let existing: Vec<String> = self.all_watchers.iter().map(|w| w.name.clone()).collect();
            suggest_unique_overlay_name("watch", &existing)
        } else {
            raw_name
        };

        let trigger = match self.watcher_draft_mode {
            RegionWatcherTriggerMode::VisualSettle => RegionWatcherTrigger::VisualSettle {
                quiet_ms: self.watcher_draft_quiet_ms,
                change_threshold: None,
                require_change_first: true,
            },
            RegionWatcherTriggerMode::VisualChange => RegionWatcherTrigger::VisualChange {
                change_threshold: None,
            },
            RegionWatcherTriggerMode::OcrMatch => {
                let pat = self
                    .control_inputs
                    .watcher_ocr_pattern
                    .read(cx)
                    .value()
                    .trim()
                    .to_string();
                RegionWatcherTrigger::OcrMatch {
                    pattern: pat,
                    match_mode: self.watcher_draft_ocr_mode,
                    case_sensitive: self.watcher_draft_case_sensitive,
                    invert: self.watcher_draft_invert,
                }
            }
        };

        match REGION_WATCHER_MANAGER.create_watcher(
            &sid,
            CreateRegionWatcherInput {
                name,
                region: Some(rect),
                region_name: self.watcher_draft_region_name.clone(),
                trigger,
                poll_interval_ms: Some(self.watcher_draft_poll_ms),
                cooldown_ms: None,
                repeating: self.watcher_draft_repeating,
                notify_toast: self.watcher_draft_notify_toast,
                trigger_playbook_id: self.watcher_draft_playbook_id.clone(),
                playbook_params: HashMap::new(),
            },
        ) {
            Ok(w) => {
                self.watcher_form_open = false;
                self.watcher_form_error = None;
                self.watcher_draft_region = None;
                self.watcher_draft_region_name = None;
                self.watcher_draft_playbook_id = None;
                self.control_inputs
                    .watcher_name
                    .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                self.control_inputs
                    .watcher_ocr_pattern
                    .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                self.show_toast(format!("Armed Region Watcher \"{}\"", w.name), "info", cx);
                self.refresh_all_snapshots(cx);
            }
            Err(err) => {
                self.watcher_form_error = Some(err.to_string());
                cx.notify();
            }
        }
    }

    pub fn toggle_region_watcher(
        &mut self,
        session_id: &str,
        watcher_id: &str,
        action: WatcherToggleAction,
        cx: &mut Context<Self>,
    ) {
        if let Some(updated) = REGION_WATCHER_MANAGER.toggle_watcher(session_id, watcher_id, action)
        {
            self.show_toast(
                format!("Watcher \"{}\" → {:?}", updated.name, updated.status),
                "info",
                cx,
            );
            self.refresh_all_snapshots(cx);
        }
    }

    pub fn delete_region_watcher(
        &mut self,
        session_id: &str,
        watcher_id: &str,
        cx: &mut Context<Self>,
    ) {
        if REGION_WATCHER_MANAGER.delete_watcher(session_id, watcher_id) {
            self.hovered_overlay = None;
            self.refresh_all_snapshots(cx);
        }
    }

    pub fn dismiss_watcher_alert(&mut self, alert_id: &str, cx: &mut Context<Self>) {
        if REGION_WATCHER_MANAGER.dismiss_alert(alert_id) {
            self.refresh_all_snapshots(cx);
        }
    }

    pub fn clear_all_watcher_alerts(&mut self, cx: &mut Context<Self>) {
        REGION_WATCHER_MANAGER.clear_alerts();
        self.refresh_all_snapshots(cx);
    }

    pub fn delete_saved_region(&mut self, region_name: &str, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let host_id = s.host.id.clone();
        let target_lower = region_name.to_lowercase();
        if self.viewport_draw.as_ref().is_some_and(|d| {
            matches!(
                &d.target,
                ViewportDrawTarget::SavedRegion {
                    editing_name: Some(orig)
                } if orig.to_lowercase() == target_lower
            )
        }) {
            self.viewport_draw = None;
        }
        if self.hovered_overlay.as_ref().is_some_and(|h| {
            matches!(h, OverlayHighlightTarget::Region(n) if n.to_lowercase() == target_lower)
        }) {
            self.hovered_overlay = None;
        }
        let _ = CONFIG_STORE.delete_host_region(&host_id, region_name);
        self.refresh_all_snapshots(cx);
    }

    pub fn add_saved_region(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let host_id = s.host.id.clone();
        let get = |ent: &Entity<InputState>| ent.read(cx).value().to_string();
        let name = get(&self.control_inputs.region_name).trim().to_string();
        if name.is_empty() {
            self.show_toast("Enter a region name first", "warning", cx);
            return;
        }
        let x = get(&self.control_inputs.region_x).trim().parse::<u32>().unwrap_or(0);
        let y = get(&self.control_inputs.region_y).trim().parse::<u32>().unwrap_or(0);
        let width = get(&self.control_inputs.region_w)
            .trim()
            .parse::<u32>()
            .unwrap_or(200)
            .max(1);
        let height = get(&self.control_inputs.region_h)
            .trim()
            .parse::<u32>()
            .unwrap_or(200)
            .max(1);
        let existing_regions = CONFIG_STORE
            .get_host(&host_id)
            .and_then(|h| h.saved_regions)
            .unwrap_or_default();
        let editing_name = match self.viewport_draw.as_ref().map(|d| &d.target) {
            Some(ViewportDrawTarget::SavedRegion { editing_name }) => editing_name.clone(),
            _ => None,
        };
        let delete_old = if let Some(ref orig) = editing_name {
            match validate_saved_region_commit(&existing_regions, Some(orig.as_str()), &name) {
                Ok(old) => old,
                Err(msg) => {
                    self.show_toast(msg, "warning", cx);
                    return;
                }
            }
        } else {
            None
        };
        let desc_lookup_lower = editing_name
            .as_deref()
            .unwrap_or(name.as_str())
            .to_lowercase();
        let preserved_desc = existing_regions
            .iter()
            .find(|r| r.name.to_lowercase() == desc_lookup_lower)
            .and_then(|r| r.description.clone());
        match CONFIG_STORE.upsert_host_region(
            &host_id,
            SavedRegion {
                name: name.clone(),
                description: preserved_desc,
                x,
                y,
                width,
                height,
            },
        ) {
            Ok(_) => {
                if let Some(ref old_name) = delete_old {
                    let _ = CONFIG_STORE.delete_host_region(&host_id, old_name);
                    let old_lower = old_name.to_lowercase();
                    if self
                        .dvr_export_region_name
                        .as_deref()
                        .is_some_and(|sel| sel.to_lowercase() == old_lower)
                    {
                        self.dvr_export_region_name = Some(name.clone());
                    }
                }
                self.control_inputs
                    .region_name
                    .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                if matches!(
                    self.viewport_draw.as_ref().map(|d| &d.target),
                    Some(ViewportDrawTarget::SavedRegion { .. })
                ) {
                    self.viewport_draw = None;
                }
                self.hovered_overlay = None;
                self.refresh_all_snapshots(cx);
                self.show_toast(format!("Saved region \"{name}\""), "info", cx);
            }
            Err(e) => self.show_toast(e, "warning", cx),
        }
    }

    pub fn toggle_blocked_hotkey(&mut self, sig: &str, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let normalized = normalize_hotkey_signature(sig);
        if normalized.is_empty() {
            return;
        }
        let mut current = CONFIG_STORE
            .get_host(&s.host.id)
            .and_then(|h| h.guardrails)
            .unwrap_or_default();
        if current
            .blocked_hotkeys
            .iter()
            .any(|k| normalize_hotkey_signature(k.as_str()) == normalized)
        {
            current
                .blocked_hotkeys
                .retain(|k| normalize_hotkey_signature(k.as_str()) != normalized);
        } else {
            current.blocked_hotkeys.push(normalized);
        }
        let _ = CONFIG_STORE.update_host_guardrails(&s.host.id, Some(current.blocked_hotkeys), None);
        self.refresh_all_snapshots(cx);
    }

    pub fn add_protected_zone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let host_id = s.host.id.clone();
        let get = |ent: &Entity<InputState>| ent.read(cx).value().to_string();
        let name = get(&self.control_inputs.zone_name).trim().to_string();
        if name.is_empty() {
            self.show_toast("Enter a protected zone name first", "warning", cx);
            return;
        }
        let x = get(&self.control_inputs.zone_x).trim().parse::<i32>().unwrap_or(0);
        let y = get(&self.control_inputs.zone_y).trim().parse::<i32>().unwrap_or(0);
        let width = get(&self.control_inputs.zone_w)
            .trim()
            .parse::<u32>()
            .unwrap_or(120)
            .max(1);
        let height = get(&self.control_inputs.zone_h)
            .trim()
            .parse::<u32>()
            .unwrap_or(60)
            .max(1);
        let mut current = CONFIG_STORE
            .get_host(&host_id)
            .and_then(|h| h.guardrails)
            .unwrap_or_default();
        let (editing_index, editing_original) = match self.viewport_draw.as_ref().map(|d| &d.target) {
            Some(ViewportDrawTarget::ProtectedZone {
                editing_index,
                editing_original,
            }) => (*editing_index, editing_original.clone()),
            _ => (None, None),
        };
        let resolved_idx = match validate_protected_zone_commit(
            &current.protected_zones,
            editing_index,
            editing_original.as_ref(),
            &name,
        ) {
            Ok(ix) => ix,
            Err(msg) => {
                self.show_toast(msg, "warning", cx);
                return;
            }
        };
        let zone = ProtectedZone {
            name: name.clone(),
            x,
            y,
            width,
            height,
        };
        if let Some(idx) = resolved_idx {
            current.protected_zones[idx] = zone;
        } else {
            current.protected_zones.push(zone);
        }
        let _ = CONFIG_STORE.update_host_guardrails(&host_id, None, Some(current.protected_zones));
        self.control_inputs
            .zone_name
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        if matches!(
            self.viewport_draw.as_ref().map(|d| &d.target),
            Some(ViewportDrawTarget::ProtectedZone { .. })
        ) {
            self.viewport_draw = None;
        }
        self.hovered_overlay = None;
        self.refresh_all_snapshots(cx);
        self.show_toast(format!("Protected zone \"{name}\" saved"), "info", cx);
    }

    pub fn remove_protected_zone(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let mut cur = CONFIG_STORE
            .get_host(&s.host.id)
            .and_then(|h| h.guardrails)
            .unwrap_or_default();
        if index < cur.protected_zones.len() {
            cur.protected_zones.remove(index);
            if let Some(ref mut draw) = self.viewport_draw
                && let ViewportDrawTarget::ProtectedZone {
                    editing_index: Some(edit_ix),
                    ..
                } = &mut draw.target
            {
                if *edit_ix == index {
                    self.viewport_draw = None;
                } else if *edit_ix > index {
                    *edit_ix -= 1;
                }
            }
            if matches!(
                self.hovered_overlay,
                Some(OverlayHighlightTarget::ProtectedZone(_))
            ) {
                self.hovered_overlay = None;
            }
            let _ = CONFIG_STORE.update_host_guardrails(&s.host.id, None, Some(cur.protected_zones));
            self.refresh_all_snapshots(cx);
        }
    }

    pub fn add_blocked_hotkey(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            self.show_toast("Connect to a Windows target first", "warning", cx);
            return;
        };
        let hk = self
            .control_inputs
            .blocked_hotkey
            .read(cx)
            .value()
            .trim()
            .to_string();
        let norm = normalize_hotkey_signature(hk.as_str());
        if norm.is_empty() {
            self.show_toast("Enter a hotkey combo (e.g. win+x)", "warning", cx);
            return;
        }
        let mut current = CONFIG_STORE
            .get_host(&s.host.id)
            .and_then(|h| h.guardrails)
            .unwrap_or_default();
        if !current
            .blocked_hotkeys
            .iter()
            .any(|k| normalize_hotkey_signature(k.as_str()) == norm)
        {
            current.blocked_hotkeys.push(norm.clone());
        }
        let _ = CONFIG_STORE.update_host_guardrails(&s.host.id, Some(current.blocked_hotkeys), None);
        self.control_inputs
            .blocked_hotkey
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.refresh_all_snapshots(cx);
        self.show_toast(format!("Blocked hotkey \"{norm}\""), "info", cx);
    }

    /// Persists the current draft inputs for `provider` into `CONFIG_STORE` without switching
    /// the active engine (used by both `Test` and `Save & Use`).
    pub fn persist_provider_draft(
        &mut self,
        provider: ProviderId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let get = |ent: &Entity<InputState>, cx: &App| ent.read(cx).value().to_string();
        match provider {
            ProviderId::Anthropic => {
                let key = get(&self.provider_inputs.anthropic_key, cx).trim().to_string();
                let mut patch = json!({
                    "baseUrl": get(&self.provider_inputs.anthropic_base_url, cx).trim(),
                    "model": get(&self.provider_inputs.anthropic_model, cx).trim(),
                    "maxTokens": get(&self.provider_inputs.anthropic_max_tokens, cx).trim().parse::<u32>().unwrap_or(4096),
                    "thinkingBudget": get(&self.provider_inputs.anthropic_thinking, cx).trim().parse::<u32>().unwrap_or(0),
                });
                if !key.is_empty() {
                    patch["apiKey"] = json!(key);
                    self.provider_inputs
                        .anthropic_key
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                }
                CONFIG_STORE.update_provider_config(ProviderId::Anthropic, patch)?;
            }
            ProviderId::OpenAISub => {
                let key = get(&self.provider_inputs.openai_api_key, cx).trim().to_string();
                let oauth_tok = get(&self.provider_inputs.openai_oauth_token, cx)
                    .trim()
                    .to_string();
                let mut patch = json!({
                    "mode": self.openai_mode_draft,
                    "model": get(&self.provider_inputs.openai_model, cx).trim(),
                    "baseUrl": get(&self.provider_inputs.openai_base_url, cx).trim(),
                    "codexBaseUrl": get(&self.provider_inputs.openai_codex_base_url, cx).trim(),
                });
                if !key.is_empty() {
                    patch["apiKey"] = json!(key);
                    self.provider_inputs
                        .openai_api_key
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                }
                if !oauth_tok.is_empty() {
                    patch["oauthAccessToken"] = json!(oauth_tok);
                    self.provider_inputs
                        .openai_oauth_token
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                }
                CONFIG_STORE.update_provider_config(ProviderId::OpenAISub, patch)?;
            }
            ProviderId::Gemini => {
                let key = get(&self.provider_inputs.gemini_key, cx).trim().to_string();
                let raw_url = get(&self.provider_inputs.gemini_base_url, cx);
                let normalized_url = gemini::normalize_gemini_base_url(&raw_url)?;
                let mut patch = json!({
                    "baseUrl": normalized_url,
                    "model": get(&self.provider_inputs.gemini_model, cx).trim(),
                    "maxTokens": get(&self.provider_inputs.gemini_max_tokens, cx).trim().parse::<u32>().unwrap_or(4096),
                    "thinkingBudget": get(&self.provider_inputs.gemini_thinking, cx).trim().parse::<u32>().unwrap_or(0),
                });
                if !key.is_empty() {
                    patch["apiKey"] = json!(key);
                }
                CONFIG_STORE.update_provider_config(ProviderId::Gemini, patch)?;
                self.provider_inputs
                    .gemini_base_url
                    .update(cx, |st, cx| st.set_value(normalized_url, window, cx));
                if !key.is_empty() {
                    self.provider_inputs
                        .gemini_key
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                }
            }
            ProviderId::OpenAICompat => {
                let key = get(&self.provider_inputs.openai_compat_key, cx)
                    .trim()
                    .to_string();
                let ver = get(&self.provider_inputs.openai_compat_api_version, cx)
                    .trim()
                    .to_string();
                let mut patch = json!({
                    "preset": self.openai_compat_preset_draft,
                    "authStyle": self.openai_compat_auth_draft,
                    "baseUrl": get(&self.provider_inputs.openai_compat_base_url, cx).trim(),
                    "model": get(&self.provider_inputs.openai_compat_model, cx).trim(),
                    "apiVersion": if ver.is_empty() { serde_json::Value::Null } else { json!(ver) },
                    "maxTokens": get(&self.provider_inputs.openai_compat_max_tokens, cx).trim().parse::<u32>().unwrap_or(2048),
                    "supportsTools": self.openai_compat_supports_tools_draft,
                });
                if !key.is_empty() {
                    patch["apiKey"] = json!(key);
                }
                CONFIG_STORE.update_provider_config(ProviderId::OpenAICompat, patch)?;
                if !key.is_empty() {
                    self.provider_inputs
                        .openai_compat_key
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                }
            }
            ProviderId::LocalHarness => {
                let raw_mins = get(&self.provider_inputs.harness_custom_mins, cx);
                if let Ok(mins) = raw_mins.trim().parse::<u64>() {
                    self.harness_timeout_ms_draft = if mins == 0 {
                        0
                    } else {
                        mins.saturating_mul(60_000).min(2_147_000_000)
                    };
                }
                if self.harness_preset_draft.is_mcp_only() {
                    self.harness_mode_draft = HarnessMode::Mcp;
                }
                let patch = json!({
                    "harness": self.harness_preset_draft,
                    "mode": self.harness_mode_draft,
                    "binaryPath": get(&self.provider_inputs.harness_binary, cx).trim(),
                    "model": get(&self.provider_inputs.harness_model, cx).trim(),
                    "extraArgs": get(&self.provider_inputs.harness_extra_args, cx).trim(),
                    "customCommandTemplate": get(&self.provider_inputs.harness_custom_cmd, cx).trim(),
                    "timeoutMs": self.harness_timeout_ms_draft,
                });
                CONFIG_STORE.update_provider_config(ProviderId::LocalHarness, patch)?;
            }
            ProviderId::Ollama => {
                let raw_url = get(&self.provider_inputs.ollama_base_url, cx);
                let normalized = normalize_ollama_base_url(Some(&raw_url));
                self.provider_inputs
                    .ollama_base_url
                    .update(cx, |st, cx| st.set_value(normalized.clone(), window, cx));
                let patch = json!({
                    "baseUrl": normalized,
                    "model": get(&self.provider_inputs.ollama_model, cx).trim(),
                    "numCtx": get(&self.provider_inputs.ollama_num_ctx, cx).trim().parse::<u32>().unwrap_or(16384),
                    "keepAlive": get(&self.provider_inputs.ollama_keep_alive, cx).trim(),
                });
                CONFIG_STORE.update_provider_config(ProviderId::Ollama, patch)?;
            }
        }
        Ok(())
    }

    pub fn save_provider_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (provider, msg) = match self.providers_subtab {
            ProvidersSubTab::Anthropic => (
                ProviderId::Anthropic,
                "Anthropic settings saved and set active.",
            ),
            ProvidersSubTab::OpenAISub => (
                ProviderId::OpenAISub,
                "OpenAI Sub settings saved and set active.",
            ),
            ProvidersSubTab::Gemini => (
                ProviderId::Gemini,
                "Google Gemini settings saved and set active.",
            ),
            ProvidersSubTab::OpenAICompat => (
                ProviderId::OpenAICompat,
                "OpenAI-Compatible settings saved and set active.",
            ),
            ProvidersSubTab::LocalHarness => (
                ProviderId::LocalHarness,
                "Local Harness settings saved and set active.",
            ),
            ProvidersSubTab::Ollama => (
                ProviderId::Ollama,
                "Local Ollama settings saved and set active.",
            ),
        };
        if let Err(err) = self.persist_provider_draft(provider, window, cx) {
            self.provider_banner = Some((BannerKind::Error, err));
            cx.notify();
            return;
        }
        let _ = CONFIG_STORE.update_agent_defaults(json!({ "activeProvider": provider }));

        self.provider_banner = Some((BannerKind::Success, msg.to_string()));
        self.refresh_all_snapshots(cx);
        self.trigger_discovery(cx);
        if provider == ProviderId::OpenAICompat {
            self.refresh_openai_compat_models(false, cx);
        }
    }

    /// Safely opens a validated external `http://` / `https://` URL in the default browser via
    /// GPUI's native ShellExecuteW / OS opener (avoids `cmd.exe /c start` truncating OAuth query
    /// parameters at `&`).
    pub fn open_system_url(&self, url: &str, cx: &mut App) {
        if let Some(safe_url) = updater::sanitize_external_url(url) {
            cx.open_url(&safe_url);
        } else {
            tracing::warn!(url = %url.trim(), "Blocked unsafe external URL");
        }
    }

    // ==================== Client Update Lifecycle ====================

    pub fn is_version_skipped(&self, version: &str) -> bool {
        let Some(ref skipped) = self.sanitized_config.updates.skipped_version else {
            return false;
        };
        let norm_skipped = skipped.trim().trim_start_matches(['v', 'V']);
        let norm_ver = version.trim().trim_start_matches(['v', 'V']);
        !norm_skipped.is_empty() && norm_skipped.eq_ignore_ascii_case(norm_ver)
    }

    /// Returns `true` when the Help (`?`) toolbar icon should show the subtle emerald dot.
    pub fn has_visible_update_indicator(&self) -> bool {
        match &self.update_state {
            UpdateUiState::Available { release } => !self.is_version_skipped(&release.version),
            UpdateUiState::ReadyToInstall { .. } => true,
            _ => false,
        }
    }

    /// Returns a human-readable warning when remote sessions, concurrent AI runs, or Fleet dispatches are active.
    pub fn active_work_warning_summary(&self) -> Option<String> {
        let session_count = self
            .sessions
            .len()
            .max(usize::from(self.active_session.is_some()));
        let active_agent_count = self
            .active_runs
            .iter()
            .filter(|r| r.status.is_live())
            .count();
        let active_fleet_count = self
            .fleet_runs
            .iter()
            .filter(|f| f.status == FleetDispatchStatus::Running)
            .count();

        let mut parts = Vec::new();
        if session_count > 0 {
            parts.push(format!(
                "{session_count} active remote session{}",
                if session_count == 1 { "" } else { "s" }
            ));
        }
        if active_agent_count > 0 {
            parts.push(format!(
                "{active_agent_count} active AI agent run{}",
                if active_agent_count == 1 { "" } else { "s" }
            ));
        }
        if active_fleet_count > 0 {
            parts.push(format!(
                "{active_fleet_count} Fleet Playbook dispatch{}",
                if active_fleet_count == 1 { "" } else { "es" }
            ));
        }
        if parts.is_empty() {
            None
        } else {
            let joined = match parts.len() {
                1 => parts.remove(0),
                2 => format!("{} and {}", parts[0], parts[1]),
                _ => format!("{}, {}, and {}", parts[0], parts[1], parts[2]),
            };
            Some(format!("{joined} in progress."))
        }
    }

    pub fn refresh_install_eligibility_async(&self, cx: &mut Context<Self>) {
        let weak_elig = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let eligibility = cx
                .background_executor()
                .spawn(async move { updater::current_install_eligibility() })
                .await;
            let _ = weak_elig.update(cx, |this, cx| {
                if this.install_eligibility.as_ref() != Some(&eligibility) {
                    this.install_eligibility = Some(eligibility);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_update_modal_from_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.disarm_keyboard_grab_and_release(cx);
        self.close_topbar_popovers();
        self.release_held_modifiers(cx);
        self.update_modal_open = true;
        self.sync_keyboard_grab_arming(window);
        self.refresh_install_eligibility_async(cx);

        let should_check = match &self.update_state {
            UpdateUiState::Checking
            | UpdateUiState::Downloading { .. }
            | UpdateUiState::ReadyToInstall { .. }
            | UpdateUiState::Installing { .. } => false,
            UpdateUiState::Available { release } => self.is_version_skipped(&release.version),
            UpdateUiState::Idle
            | UpdateUiState::UpToDate { .. }
            | UpdateUiState::Error { .. } => true,
        };

        if should_check {
            self.check_for_updates(true, cx);
        } else {
            cx.notify();
        }
    }

    pub fn close_update_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.update_state, UpdateUiState::Installing { .. }) {
            return;
        }
        self.update_modal_open = false;
        if self.active_session.is_some() && !self.has_active_overlay() {
            window.focus(&self.viewport_focus, cx);
        }
        cx.notify();
    }

    /// Queries GitHub Releases (or `VERSYXDESK_UPDATE_URL` in isolated tests) for updates.
    ///
    /// - `manual == false`: quiet launch check that never opens the modal, never displays error
    ///   toasts, and never starts downloads.
    /// - `manual == true`: user-initiated check that opens the update modal and displays updates
    ///   even if the discovered version was previously skipped.
    pub fn check_for_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        if matches!(
            self.update_state,
            UpdateUiState::Downloading { .. } | UpdateUiState::Installing { .. }
        ) {
            if manual {
                self.update_modal_open = true;
                cx.notify();
            }
            return;
        }
        if !manual && !matches!(self.update_state, UpdateUiState::Idle) {
            return;
        }

        self.update_check_generation = self.update_check_generation.wrapping_add(1);
        let check_gen = self.update_check_generation;
        if manual {
            self.update_modal_open = true;
        }
        self.update_state = UpdateUiState::Checking;
        cx.notify();

        let rt = self.tokio_rt.clone();
        let current_ver = versyxdesk_core::core_version().to_string();
        let cached_etag = self.update_etag.clone();
        let cached_release = self.update_cached_release.clone();
        let weak = cx.entity().downgrade();

        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move {
                    updater::check_for_update(
                        UpdateTarget::Client,
                        &current_ver,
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
                    UpdateUiState::Downloading { .. }
                        | UpdateUiState::ReadyToInstall { .. }
                        | UpdateUiState::Installing { .. }
                ) {
                    return;
                }
                match res {
                    Ok(check_res) => {
                        this.update_etag = check_res.etag;
                        match check_res.outcome {
                            UpdateCheckOutcome::UpToDate { latest_version, .. } => {
                                this.update_cached_release = None;
                                this.update_state = UpdateUiState::UpToDate { latest_version };
                            }
                            UpdateCheckOutcome::UpdateAvailable(release) => {
                                this.update_cached_release = Some(release.clone());
                                this.update_state = UpdateUiState::Available { release };
                            }
                        }
                        cx.notify();
                    }
                    Err(err) => {
                        if manual || this.update_modal_open {
                            this.update_state = UpdateUiState::Error {
                                message: err,
                                release: None,
                            };
                        } else {
                            tracing::debug!("Silent startup update check failed: {err}");
                            this.update_state = UpdateUiState::Idle;
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn start_update_download(&mut self, save_only: bool, cx: &mut Context<Self>) {
        let release = match &self.update_state {
            UpdateUiState::Available { release } => release.clone(),
            UpdateUiState::Error {
                release: Some(release),
                ..
            } => release.clone(),
            _ => match self.update_cached_release.clone() {
                Some(r) => r,
                None => return,
            },
        };

        if let Some(prev_abort) = self.update_download_abort.take() {
            prev_abort.abort();
        }
        self.update_download_generation = self.update_download_generation.wrapping_add(1);
        let dl_gen = self.update_download_generation;

        let initial_progress = DownloadProgress {
            downloaded_bytes: 0,
            total_bytes: (release.asset_size > 0).then_some(release.asset_size),
            stage: DownloadStage::FetchingChecksums,
        };
        self.update_state = UpdateUiState::Downloading {
            release: release.clone(),
            progress: initial_progress,
            save_only,
        };
        cx.notify();

        let (progress_tx, mut progress_rx) = tokio::sync::watch::channel(initial_progress);
        let rt = self.tokio_rt.clone();
        let release_for_dl = release.clone();
        let join_handle = rt.spawn(async move {
            updater::download_and_verify_update(
                &release_for_dl,
                UpdateTarget::Client,
                move |p| {
                    progress_tx.send_replace(p);
                },
            )
            .await
        });
        self.update_download_abort = Some(join_handle.abort_handle());

        // Stream download/verification progress onto the UI thread without blocking rendering.
        let weak_prog = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            while progress_rx.changed().await.is_ok() {
                let next = *progress_rx.borrow_and_update();
                let keep_going = weak_prog
                    .update(cx, |this, cx| {
                        if this.update_download_generation != dl_gen {
                            return false;
                        }
                        if let UpdateUiState::Downloading { progress, .. } = &mut this.update_state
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
                        this.update_state = UpdateUiState::ReadyToInstall {
                            release: release_for_done,
                            staged,
                        };
                        cx.notify();
                    }
                    Ok(Err(err)) => {
                        this.update_state = UpdateUiState::Error {
                            message: err,
                            release: Some(release_for_done),
                        };
                        cx.notify();
                    }
                    Err(join_err) if join_err.is_cancelled() => {
                        // Cancelled explicitly by `cancel_update_download`.
                    }
                    Err(join_err) => {
                        this.update_state = UpdateUiState::Error {
                            message: format!("Update download task failed: {join_err}"),
                            release: Some(release_for_done),
                        };
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn cancel_update_download(&mut self, cx: &mut Context<Self>) {
        self.update_download_generation = self.update_download_generation.wrapping_add(1);
        if let Some(abort) = self.update_download_abort.take() {
            abort.abort();
        }
        let release = match &self.update_state {
            UpdateUiState::Downloading { release, .. } => Some(release.clone()),
            _ => self.update_cached_release.clone(),
        };
        if let Some(release) = release {
            self.update_state = UpdateUiState::Available { release };
        } else {
            self.update_state = UpdateUiState::Idle;
        }
        cx.notify();
    }

    pub fn retry_from_update_error(&mut self, cx: &mut Context<Self>) {
        let failed_release = match &self.update_state {
            UpdateUiState::Error { release, .. } => release.clone(),
            _ => None,
        };
        if failed_release.is_some() {
            let save_only = !self
                .install_eligibility
                .as_ref()
                .is_some_and(InstallEligibility::is_supported);
            self.start_update_download(save_only, cx);
        } else {
            self.check_for_updates(true, cx);
        }
    }

    pub fn save_verified_update_as(&mut self, cx: &mut Context<Self>) {
        let UpdateUiState::ReadyToInstall { release, staged } = &self.update_state else {
            return;
        };
        let staged = staged.clone();
        let default_name = format!("VersyxDesk-v{}.exe", release.version);
        let default_dir = std::env::var_os("USERPROFILE")
            .map(|p| {
                let base = std::path::PathBuf::from(p);
                let downloads = base.join("Downloads");
                if downloads.is_dir() {
                    downloads
                } else {
                    base.join("Desktop")
                }
            })
            .filter(|p| p.is_dir())
            .unwrap_or_default();
        // Use GPUI's native Windows STA foreground Save dialog.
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
                    "success",
                    cx,
                ),
                Err(err) => this.show_toast(err, "error", cx),
            });
        })
        .detach();
    }

    pub fn skip_available_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let version = match &self.update_state {
            UpdateUiState::Available { release }
            | UpdateUiState::ReadyToInstall { release, .. } => release.version.clone(),
            _ => return,
        };
        CONFIG_STORE.set_skipped_update_version(Some(version.clone()));
        self.sanitized_config = CONFIG_STORE.get_sanitized_config();
        self.update_modal_open = false;
        if self.active_session.is_some() && !self.has_active_overlay() {
            window.focus(&self.viewport_focus, cx);
        }
        self.show_toast(
            format!("Skipped v{version} — open Help menu anytime to check again"),
            "info",
            cx,
        );
        cx.notify();
    }

    pub fn open_help_drawer(
        &mut self,
        tab: HelpDrawerTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.disarm_keyboard_grab_and_release(cx);
        self.close_topbar_popovers();
        self.help_drawer_open = true;
        self.sync_keyboard_grab_arming(window);
        if !self.dvr_ffmpeg_available {
            self.refresh_ffmpeg_availability_async(cx);
        }
        self.select_help_drawer_tab(tab, cx);
    }

    pub fn select_help_drawer_tab(&mut self, tab: HelpDrawerTab, cx: &mut Context<Self>) {
        self.help_drawer_tab = tab;
        if tab == HelpDrawerTab::McpSetup && matches!(self.mcp_verify_state, McpVerifyState::Idle) {
            self.verify_mcp_engine(cx);
        } else if tab == HelpDrawerTab::Diagnostics {
            self.refresh_diagnostics_preview();
        }
        cx.notify();
    }

    pub fn refresh_diagnostics_preview(&mut self) {
        let env = detect_runtime_environment_with_ffmpeg(
            &self.server_bind_host,
            self.server_port,
            self.dvr_ffmpeg_available,
        );
        self.diagnostics_preview_bundle = Some(build_diagnostics_bundle(
            &env,
            &self.sanitized_config,
            &self.hosts,
            &self.sessions,
            &self.playbooks,
            DiagnosticsOptions {
                mask_hosts: self.diagnostics_mask_hosts,
            },
        ));
    }

    pub fn close_help_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.help_drawer_open {
            self.help_drawer_open = false;
            self.restore_viewport_focus_if_unblocked(window, cx);
            cx.notify();
        }
    }

    // ==================== Security Vault & Lock ====================

    pub fn note_user_activity(&mut self) {
        if self.last_user_activity.elapsed() >= Duration::from_secs(1) {
            self.last_user_activity = Instant::now();
        }
    }

    pub fn open_vault_modal(
        &mut self,
        tab: VaultModalTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.disarm_keyboard_grab_and_release(cx);
        self.close_topbar_popovers();
        self.command_palette_open = false;
        self.command_palette_selected = 0;
        self.help_drawer_open = false;
        self.vault_status = CONFIG_STORE.get_vault_status();
        self.vault_draft_mode = self.vault_status.mode;
        self.vault_draft_hello_quick_unlock = self.vault_status.allow_windows_hello_unlock;
        self.vault_draft_auto_lock_minutes = self.vault_status.auto_lock_minutes;
        self.vault_draft_disconnect_on_lock = self.vault_status.disconnect_sessions_on_lock;
        self.vault_config_error = None;
        self.backup_export_error = None;
        self.backup_import_error = None;
        self.vault_new_passphrase_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.vault_confirm_passphrase_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.vault_modal_tab = tab;
        self.vault_modal_open = true;
        self.sync_keyboard_grab_arming(window);
        self.probe_windows_hello_async(cx);
        cx.notify();
    }

    pub fn close_vault_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault_modal_open {
            self.vault_modal_open = false;
            self.vault_config_error = None;
            self.backup_export_error = None;
            self.backup_import_error = None;
            self.backup_import_preview = None;
            self.backup_import_path = None;
            self.vault_new_passphrase_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
            self.vault_confirm_passphrase_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
            self.backup_export_passphrase_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
            self.backup_export_confirm_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
            self.backup_import_passphrase_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
            self.restore_viewport_focus_if_unblocked(window, cx);
            cx.notify();
        }
    }

    fn probe_windows_hello_async(&mut self, cx: &mut Context<Self>) {
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let avail = rt
                .spawn_blocking(check_windows_hello_availability)
                .await
                .unwrap_or(WindowsHelloAvailability::Unsupported);
            let _ = weak.update(cx, |this, cx| {
                this.vault_hello_availability = Some(avail);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn lock_vault_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.vault_unlock_passphrase_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.vault_new_passphrase_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.vault_confirm_passphrase_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.backup_export_passphrase_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.backup_export_confirm_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.backup_import_passphrase_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.command_palette_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.mc_search_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.support_chat_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.file_browser_filter_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.file_browser_new_folder_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.file_browser_rename_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.cancel_edit_key_deck_entry(window, cx);
        self.clear_session_coop_inputs(window, cx);
        self.set_agent_composer_value_programmatic(String::new(), window, cx);
        self.thread_rename_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.backup_import_preview = None;
        self.backup_import_path = None;
        self.backup_export_error = None;
        self.backup_import_error = None;
        self.backup_action_gen = self.backup_action_gen.wrapping_add(1);
        self.lock_vault_headless(cx);
        self.pending_clear_command_palette_input = false;
        self.pending_clear_support_chat_input = false;
        self.pending_clear_file_browser_inputs = false;
        self.pending_clear_key_deck_inputs = false;
        self.pending_clear_agent_inputs = false;
        if self.vault_status.locked && self.vault_status.mode == VaultLockMode::Passphrase {
            let focus_h = self.vault_unlock_passphrase_input.focus_handle(cx);
            window.focus(&focus_h, cx);
        }
    }

    pub fn lock_vault_headless(&mut self, cx: &mut Context<Self>) {
        if self.vault_status.mode == VaultLockMode::DpapiOnly || self.vault_status.locked {
            return;
        }
        self.disable_keyboard_grab(cx);
        self.cancel_active_pinch();
        self.relative_mouse.unlock_all();
        self.pen_input.clear_all();
        crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
        // Always close secondary pop-out monitor windows on lock so no live remote screen
        // remains exposed while the workbench is locked (re-opening is 1 click after unlock).
        self.close_all_popout_windows(cx);
        self.close_topbar_popovers();
        self.command_palette_open = false;
        self.command_palette_selected = 0;
        self.mc_selected_tag = None;
        self.pending_clear_command_palette_input = true;
        self.reachability_probe_gen = self.reachability_probe_gen.wrapping_add(1);
        if let Some(abort) = self.reachability_probe_abort.take() {
            abort.abort();
        }
        self.reachability_probing = false;
        self.host_reachability.clear();
        self.help_drawer_open = false;
        self.vault_modal_open = false;
        self.host_modal_open = false;
        self.update_modal_open = false;
        self.dvr_zoom_open = false;
        self.viewport_draw = None;
        self.playbook_recording = None;
        self.fleet_drawer = None;
        self.watcher_form_open = false;
        self.watcher_draft_region = None;
        self.watcher_draft_region_name = None;
        self.watcher_draft_playbook_id = None;
        self.watcher_form_error = None;
        self.key_deck_edit_open = false;
        self.key_deck_scope = KeyDeckScope::Global;
        self.key_deck_editing_id = None;
        self.key_deck_error = None;
        self.pending_clear_key_deck_inputs = true;
        self.exit_annotation_mode_silent(cx);
        self.support_chat_open = false;
        self.support_chat_messages.clear();
        self.support_chat_unread.clear();
        self.support_chat_seen_ids.clear();
        self.own_support_chat_msg_ids.clear();
        self.own_support_chat_msg_order.clear();
        self.pending_clear_support_chat_input = true;
        // Close live remote ConPTY shells on the host BEFORE clearing local shell maps so locking
        // the vault with `disconnect_sessions_on_lock == false` never orphans remote shells.
        for (sid, st) in &self.remote_shells {
            if let Some(sess) = SESSION_MANAGER.get_session(sid) {
                for tab in &st.tabs {
                    if tab.status.is_live() {
                        let _ = sess.close_remote_shell(tab.shell_id);
                    }
                }
            }
        }
        self.shell_drawer_open = false;
        self.shell_surface_bounds.set(None);
        self.remote_shells.clear();
        self.shell_watcher_tasks.clear();
        self.rdp_drive_activity.clear();
        self.last_seen_rdp_drive_rev = 0;
        self.rdp_drive_activity_sid = None;
        self.rdp_monitor_layout_by_session.clear();
        self.reset_file_browser_state();
        self.pending_clear_file_browser_inputs = true;
        self.desktop_notifier.clear_last_session();

        // Lock the vault FIRST so `is_vault_locked()` flips fail-closed and cancels in-flight
        // Fleet dispatches & concurrent agent runs BEFORE disposing open sessions (eliminating
        // any race where an in-flight fleet worker connects a new session after `dispose_all`).
        match CONFIG_STORE.lock_vault() {
            Ok(status) => {
                if status.disconnect_sessions_on_lock {
                    SESSION_MANAGER.dispose_all_nonblocking();
                    self.active_session = None;
                    self.active_session_id = None;
                    self.active_host_cache_id = None;
                    self.sessions.clear();
                }
                self.recording_busy.clear();
                self.vault_status = status;
                self.vault_unlock_error = None;
                self.hosts.clear();
                self.playbooks.clear();
                self.active_host_regions.clear();
                self.active_run = None;
                self.active_runs.clear();
                self.threads_loaded = false;
                self.last_seen_threads_rev = 0;
                self.threads_hydrate_gen = self.threads_hydrate_gen.wrapping_add(1);
                self.threads_cache.clear();
                self.active_thread_by_host.clear();
                self.mission_control_thread_host_id = None;
                self.viewing_other_host_thread_id = None;
                self.thread_drafts.clear();
                self.thread_scroll_offsets.clear();
                self.agent_chat_context_message_id = None;
                self.agent_chat_context_run_id = None;
                self.highlighted_message_id = None;
                self.activity_filter_run_id = None;
                self.expanded_activity_ids.clear();
                self.board_last_seen_rev.clear();
                self.composer_last_programmatic_val = None;
                self.chat_has_unread_below = false;
                self.pending_chat_scroll_bottom = false;
                self.pending_chat_restore_offset = None;
                self.pending_chat_scroll_item = None;
                self.pending_delete_thread = None;
                self.pending_clear_agent_inputs = true;
                self.close_agent_popovers();
                self.reply_target = None;
                self.composer_target_agent = None;
                self.clear_session_coop_ui_state();
                self.pending_clear_coop_inputs = true;
                self.all_pending_approvals.clear();
                self.fleet_runs = FLEET_DISPATCHER.list_dispatches();
                self.all_watchers.clear();
                self.watcher_alerts.clear();
                self.seen_toast_alert_ids.clear();
                self.last_seen_agent_rev = AGENT_RUNNER.revision();
                self.last_seen_approvals_rev = SESSION_MANAGER.approvals_revision();
                self.last_seen_fleet_rev = FLEET_DISPATCHER.revision();
                self.last_seen_watchers_rev = REGION_WATCHER_MANAGER.revision();
                cx.notify();
            }
            Err(err) => {
                self.show_toast(err, "warning", cx);
            }
        }
    }

    fn finish_vault_unlock(
        &mut self,
        status: VaultPublicStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vault_status = status;
        self.vault_unlock_busy = false;
        self.vault_unlock_error = None;
        self.last_user_activity = Instant::now();
        self.hydrate_threads_async(cx);
        if self.pending_clear_coop_inputs {
            self.clear_session_coop_inputs(window, cx);
        }
        if self.pending_clear_key_deck_inputs {
            self.pending_clear_key_deck_inputs = false;
            self.cancel_edit_key_deck_entry(window, cx);
        }
        if self.pending_clear_command_palette_input {
            self.pending_clear_command_palette_input = false;
            self.command_palette_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
            self.mc_search_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
        }
        if self.pending_clear_support_chat_input {
            self.pending_clear_support_chat_input = false;
            self.support_chat_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
        }
        if self.pending_clear_agent_inputs {
            self.pending_clear_agent_inputs = false;
            self.set_agent_composer_value_programmatic(String::new(), window, cx);
            self.thread_rename_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
        }
        self.hosts = CONFIG_STORE.list_public_hosts();
        self.sync_provider_inputs_from_config(window, cx);
        self.playbooks = CONFIG_STORE.list_playbooks(None);
        let unlocked_ui = CONFIG_STORE.get_ui_preferences();
        self.apply_language_state(unlocked_ui.language, window, cx);
        self.refresh_all_snapshots(cx);
        if self.probe_host_reachability && self.active_session.is_none() {
            self.refresh_host_reachability_async(false, cx);
        }
        self.trigger_discovery(cx);
        self.show_toast("Security vault unlocked", "success", cx);
        cx.notify();
    }

    pub fn trigger_vault_unlock_hello(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault_unlock_busy {
            return;
        }
        self.vault_unlock_busy = true;
        self.vault_unlock_error = None;
        self.vault_action_gen = self.vault_action_gen.wrapping_add(1);
        let my_gen = self.vault_action_gen;
        let hwnd = (self.window_hwnd != 0).then_some(self.window_hwnd);
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        let win_handle = window.window_handle();
        cx.notify();

        cx.spawn(async move |_, cx| {
            let outcome = rt
                .spawn_blocking(move || {
                    verify_windows_hello(hwnd, "Unlock VersyxDesk Security Vault")?;
                    CONFIG_STORE.unlock_vault_after_windows_hello()
                })
                .await
                .unwrap_or_else(|e| Err(format!("Unlock task failed: {e}")));

            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.vault_action_gen != my_gen {
                        return;
                    }
                    match outcome {
                        Ok(status) => this.finish_vault_unlock(status, window, cx),
                        Err(err) => {
                            this.vault_unlock_busy = false;
                            this.vault_unlock_error = Some(err);
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    pub fn trigger_vault_unlock_passphrase(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vault_unlock_busy {
            return;
        }
        let pass = zeroize::Zeroizing::new(
            self.vault_unlock_passphrase_input
                .read(cx)
                .value()
                .to_string(),
        );
        if pass.is_empty() {
            self.vault_unlock_error = Some("Enter your Master Passphrase to unlock.".into());
            cx.notify();
            return;
        }
        self.vault_unlock_passphrase_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.vault_unlock_busy = true;
        self.vault_unlock_error = None;
        self.vault_action_gen = self.vault_action_gen.wrapping_add(1);
        let my_gen = self.vault_action_gen;
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        let win_handle = window.window_handle();
        cx.notify();

        cx.spawn(async move |_, cx| {
            let outcome = rt
                .spawn_blocking(move || CONFIG_STORE.unlock_vault_with_passphrase(&pass))
                .await
                .unwrap_or_else(|e| Err(format!("Unlock task failed: {e}")));

            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.vault_action_gen != my_gen {
                        return;
                    }
                    match outcome {
                        Ok(status) => this.finish_vault_unlock(status, window, cx),
                        Err(err) => {
                            this.vault_unlock_busy = false;
                            this.vault_unlock_error = Some(err);
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    pub fn save_vault_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault_save_busy {
            return;
        }
        let target_mode = self.vault_draft_mode;
        let auto_lock = self.vault_draft_auto_lock_minutes;
        let disconnect_on_lock = self.vault_draft_disconnect_on_lock;
        let hello_quick = self.vault_draft_hello_quick_unlock;
        let new_pass = zeroize::Zeroizing::new(
            self.vault_new_passphrase_input
                .read(cx)
                .value()
                .to_string(),
        );
        let confirm_pass = zeroize::Zeroizing::new(
            self.vault_confirm_passphrase_input
                .read(cx)
                .value()
                .to_string(),
        );

        if target_mode == VaultLockMode::Passphrase {
            let keeping_existing = self.vault_status.mode == VaultLockMode::Passphrase
                && new_pass.is_empty()
                && confirm_pass.is_empty();
            if !keeping_existing {
                if let Err(err) = validate_new_passphrase(&new_pass) {
                    self.vault_config_error = Some(err);
                    cx.notify();
                    return;
                }
                if *new_pass != *confirm_pass {
                    self.vault_config_error = Some("Passphrases do not match.".into());
                    cx.notify();
                    return;
                }
            }
        }
        drop(confirm_pass);

        // Clear sensitive inputs before spawning background crypto/Hello work
        self.vault_new_passphrase_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.vault_confirm_passphrase_input
            .update(cx, |inp, cx| inp.set_value("", window, cx));
        self.vault_save_busy = true;
        self.vault_config_error = None;
        self.vault_action_gen = self.vault_action_gen.wrapping_add(1);
        let my_gen = self.vault_action_gen;
        let hwnd = (self.window_hwnd != 0).then_some(self.window_hwnd);
        let already_hello = self.vault_status.mode == VaultLockMode::WindowsHello;
        let already_hello_quick = self.vault_status.allow_windows_hello_unlock;
        let already_pass = self.vault_status.mode == VaultLockMode::Passphrase;
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.notify();

        cx.spawn(async move |_, cx| {
            let outcome = rt
                .spawn_blocking(move || match target_mode {
                    VaultLockMode::DpapiOnly => CONFIG_STORE.configure_vault_dpapi_only(),
                    VaultLockMode::WindowsHello => {
                        if !already_hello {
                            verify_windows_hello(
                                hwnd,
                                "Confirm Windows Hello to enable VersyxDesk Vault Lock",
                            )?;
                        }
                        CONFIG_STORE.configure_vault_windows_hello(auto_lock, disconnect_on_lock)
                    }
                    VaultLockMode::Passphrase => {
                        if hello_quick && !already_hello_quick {
                            verify_windows_hello(
                                hwnd,
                                "Confirm Windows Hello quick-unlock for VersyxDesk Vault",
                            )?;
                        }
                        if already_pass && new_pass.is_empty() {
                            CONFIG_STORE.update_vault_preferences(
                                auto_lock,
                                disconnect_on_lock,
                                Some(hello_quick),
                            )
                        } else {
                            CONFIG_STORE.configure_vault_passphrase(
                                &new_pass,
                                hello_quick,
                                auto_lock,
                                disconnect_on_lock,
                            )
                        }
                    }
                })
                .await
                .unwrap_or_else(|e| Err(format!("Vault configuration failed: {e}")));

            let _ = weak.update(cx, |this, cx| {
                if this.vault_action_gen != my_gen {
                    return;
                }
                this.vault_save_busy = false;
                match outcome {
                    Ok(status) => {
                        this.vault_status = status;
                        this.vault_draft_mode = this.vault_status.mode;
                        this.vault_draft_hello_quick_unlock =
                            this.vault_status.allow_windows_hello_unlock;
                        this.vault_draft_auto_lock_minutes = this.vault_status.auto_lock_minutes;
                        this.vault_draft_disconnect_on_lock =
                            this.vault_status.disconnect_sessions_on_lock;
                        this.last_user_activity = Instant::now();
                        this.show_toast("Security Vault settings saved", "success", cx);
                    }
                    Err(err) => {
                        this.vault_config_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ==================== Encrypted .vxdbackup Export & Restore ====================

    pub fn export_encrypted_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.backup_export_busy {
            return;
        }
        let pass = zeroize::Zeroizing::new(
            self.backup_export_passphrase_input
                .read(cx)
                .value()
                .to_string(),
        );
        let confirm = zeroize::Zeroizing::new(
            self.backup_export_confirm_input
                .read(cx)
                .value()
                .to_string(),
        );
        if let Err(err) = validate_new_passphrase(pass.as_str()) {
            self.backup_export_error = Some(err);
            cx.notify();
            return;
        }
        if *pass != *confirm {
            self.backup_export_error = Some("Backup passphrases do not match.".into());
            cx.notify();
            return;
        }
        drop(confirm);

        let options = BackupExportOptions {
            include_host_secrets: self.backup_export_include_host_secrets,
            include_ai_providers: self.backup_export_include_ai_providers,
            include_playbooks: self.backup_export_include_playbooks,
            include_preferences: self.backup_export_include_preferences,
        };
        let default_dir = std::env::var_os("USERPROFILE")
            .map(std::path::PathBuf::from)
            .map(|home| {
                let docs = home.join("Documents");
                if docs.is_dir() { docs } else { home }
            })
            .filter(|p| p.is_dir())
            .unwrap_or_default();
        let default_name = format!(
            "versyxdesk-backup-{}.vxdbackup",
            chrono::Local::now().format("%Y%m%d")
        );

        self.backup_export_error = None;
        self.backup_export_busy = true;
        self.backup_action_gen = self.backup_action_gen.wrapping_add(1);
        let my_gen = self.backup_action_gen;
        let prompt_rx = cx.prompt_for_new_path(&default_dir, Some(&default_name));
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        let win_handle = window.window_handle();
        cx.notify();

        cx.spawn(async move |_, cx| {
            let chosen = match prompt_rx.await {
                Ok(Ok(Some(mut path))) => {
                    if path.extension().is_none() {
                        path.set_extension("vxdbackup");
                    }
                    Some(path)
                }
                _ => None,
            };
            let Some(dest_path) = chosen else {
                let _ = weak.update(cx, |this, cx| {
                    if this.backup_action_gen == my_gen {
                        this.backup_export_busy = false;
                        cx.notify();
                    }
                });
                return;
            };
            let dest_write = dest_path.clone();
            let res = rt
                .spawn_blocking(move || {
                    let bytes = export_backup_bytes(&CONFIG_STORE, &options, pass.as_str())?;
                    write_backup_file_safe(&dest_write, &bytes)?;
                    Ok::<usize, String>(bytes.len())
                })
                .await
                .unwrap_or_else(|e| Err(format!("Backup export worker failed: {e}")));

            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.backup_action_gen != my_gen {
                        return;
                    }
                    this.backup_export_busy = false;
                    match res {
                        Ok(size_bytes) => {
                            this.backup_export_passphrase_input
                                .update(cx, |inp, cx| inp.set_value("", window, cx));
                            this.backup_export_confirm_input
                                .update(cx, |inp, cx| inp.set_value("", window, cx));
                            let fname = dest_path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| dest_path.display().to_string());
                            this.show_toast(
                                format!(
                                    "Exported encrypted backup {} ({:.1} KB)",
                                    fname,
                                    (size_bytes as f64) / 1024.0
                                ),
                                "success",
                                cx,
                            );
                        }
                        Err(err) => {
                            this.backup_export_error = Some(err);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub fn choose_backup_import_file(&mut self, cx: &mut Context<Self>) {
        if self.backup_import_busy {
            return;
        }
        let prompt_rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select .vxdbackup Archive".into()),
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = prompt_rx.await else {
                return;
            };
            let Some(first) = paths.into_iter().next() else {
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                this.backup_import_path = Some(first);
                this.backup_import_preview = None;
                this.backup_import_error = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn preview_encrypted_backup(&mut self, cx: &mut Context<Self>) {
        if self.backup_import_busy {
            return;
        }
        let Some(path) = self.backup_import_path.clone() else {
            self.backup_import_error = Some("Choose a .vxdbackup file first.".into());
            cx.notify();
            return;
        };
        let pass = zeroize::Zeroizing::new(
            self.backup_import_passphrase_input
                .read(cx)
                .value()
                .to_string(),
        );
        if pass.is_empty() {
            self.backup_import_error = Some("Enter the backup passphrase.".into());
            cx.notify();
            return;
        }

        self.backup_import_busy = true;
        self.backup_import_error = None;
        self.backup_import_preview = None;
        self.backup_action_gen = self.backup_action_gen.wrapping_add(1);
        let my_gen = self.backup_action_gen;
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.notify();

        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn_blocking(move || {
                    let raw = read_backup_file_safe(&path)?;
                    let dec = decrypt_and_preview_backup(&CONFIG_STORE, &raw, pass.as_str())?;
                    Ok::<BackupPreviewSummary, String>(dec.summary)
                })
                .await
                .unwrap_or_else(|e| Err(format!("Backup preview worker failed: {e}")));

            let _ = weak.update(cx, |this, cx| {
                if this.backup_action_gen != my_gen {
                    return;
                }
                this.backup_import_busy = false;
                match res {
                    Ok(summary) => {
                        this.backup_import_preview = Some(summary);
                    }
                    Err(err) => {
                        this.backup_import_error = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn apply_encrypted_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.backup_import_busy {
            return;
        }
        let Some(path) = self.backup_import_path.clone() else {
            self.backup_import_error = Some("Choose a .vxdbackup file first.".into());
            cx.notify();
            return;
        };
        let pass = zeroize::Zeroizing::new(
            self.backup_import_passphrase_input
                .read(cx)
                .value()
                .to_string(),
        );
        if pass.is_empty() {
            self.backup_import_error = Some("Enter the backup passphrase.".into());
            cx.notify();
            return;
        }

        let mode = self.backup_import_mode;
        self.backup_import_busy = true;
        self.backup_import_error = None;
        self.backup_action_gen = self.backup_action_gen.wrapping_add(1);
        let my_gen = self.backup_action_gen;
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        let win_handle = window.window_handle();
        cx.notify();

        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn_blocking(move || {
                    let raw = read_backup_file_safe(&path)?;
                    let dec = decrypt_and_preview_backup(&CONFIG_STORE, &raw, pass.as_str())?;
                    CONFIG_STORE.apply_backup(dec.payload, mode)
                })
                .await
                .unwrap_or_else(|e| Err(format!("Backup restore worker failed: {e}")));

            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.backup_action_gen != my_gen {
                        return;
                    }
                    this.backup_import_busy = false;
                    match res {
                        Ok(applied) => {
                            this.backup_import_passphrase_input
                                .update(cx, |inp, cx| inp.set_value("", window, cx));
                            this.backup_import_preview = None;
                            this.backup_import_path = None;
                            this.vault_status = CONFIG_STORE.get_vault_status();
                            if applied.ai_providers_imported {
                                this.sync_provider_inputs_from_config(window, cx);
                                this.trigger_discovery(cx);
                            }
                            if applied.preferences_imported {
                                let ui_prefs = CONFIG_STORE.get_ui_preferences();
                                this.show_overlays = ui_prefs.show_overlays;
                                this.probe_host_reachability = ui_prefs.probe_host_reachability;
                                this.mc_group_by_tag = ui_prefs.mission_control_group_by_tag;
                                this.clipboard_auto_sync = ui_prefs.clipboard_auto_sync;
                                this.clipboard_watcher
                                    .set_auto_sync(ui_prefs.clipboard_auto_sync);
                                this.audio_muted = ui_prefs.audio_muted;
                                this.audio_volume_percent = ui_prefs.audio_volume_percent;
                                this.audio_player
                                    .set_volume_percent(ui_prefs.audio_volume_percent);
                                this.audio_player.set_muted(ui_prefs.audio_muted);
                                this.apply_language_state(ui_prefs.language, window, cx);
                            }
                            this.refresh_all_snapshots(cx);
                            if !this.probe_host_reachability {
                                this.reachability_probe_gen =
                                    this.reachability_probe_gen.wrapping_add(1);
                                if let Some(abort) = this.reachability_probe_abort.take() {
                                    abort.abort();
                                }
                                this.reachability_probing = false;
                                this.host_reachability.clear();
                            } else if this.active_session.is_none() {
                                this.refresh_host_reachability_async(false, cx);
                            }
                            this.show_toast(
                                format!(
                                    "Restored {} host{} & {} playbook{} (re-sealed to Vault)",
                                    applied.hosts_imported,
                                    if applied.hosts_imported == 1 { "" } else { "s" },
                                    applied.playbooks_imported,
                                    if applied.playbooks_imported == 1 { "" } else { "s" },
                                ),
                                "success",
                                cx,
                            );
                        }
                        Err(err) => {
                            this.backup_import_error = Some(err);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Probes the local embedded HTTP/MCP server (`/api/health` + `/mcp`) off the UI thread
    /// without ever exposing or logging `VERSYXDESK_API_TOKEN`.
    pub fn verify_mcp_engine(&mut self, cx: &mut Context<Self>) {
        self.mcp_verify_gen = self.mcp_verify_gen.wrapping_add(1);
        let my_gen = self.mcp_verify_gen;
        self.mcp_verify_state = McpVerifyState::Checking;
        cx.notify();

        let bind_host = self.server_bind_host.clone();
        let port = self.server_port;
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let outcome = rt
                .spawn(async move { probe_local_mcp_engine(&bind_host, port).await })
                .await
                .unwrap_or_else(|e| Err(format!("Verify task failed: {e}")));

            let _ = weak.update(cx, |this, cx| {
                if this.mcp_verify_gen != my_gen {
                    return;
                }
                this.mcp_verify_state = match outcome {
                    Ok(probe) => McpVerifyState::Healthy {
                        version: probe.version,
                        tools: probe.tools,
                        sse: probe.sse_enabled,
                    },
                    Err(err) => McpVerifyState::Error(err),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub fn copy_diagnostics_bundle(&mut self, cx: &mut Context<Self>) {
        let env = detect_runtime_environment_with_ffmpeg(
            &self.server_bind_host,
            self.server_port,
            self.dvr_ffmpeg_available,
        );
        let bundle = build_diagnostics_bundle(
            &env,
            &self.sanitized_config,
            &self.hosts,
            &self.sessions,
            &self.playbooks,
            DiagnosticsOptions {
                mask_hosts: self.diagnostics_mask_hosts,
            },
        );
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(bundle.markdown));
        self.show_toast("Copied sanitized diagnostics bundle", "info", cx);
    }

    pub fn export_diagnostics_bundle(&mut self, cx: &mut Context<Self>) {
        let env = detect_runtime_environment_with_ffmpeg(
            &self.server_bind_host,
            self.server_port,
            self.dvr_ffmpeg_available,
        );
        let bundle = build_diagnostics_bundle(
            &env,
            &self.sanitized_config,
            &self.hosts,
            &self.sessions,
            &self.playbooks,
            DiagnosticsOptions {
                mask_hosts: self.diagnostics_mask_hosts,
            },
        );
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { export_diagnostics_bundle_atomic(&bundle, None) })
                .await;
            let _ = weak.update(cx, |this, cx| match res {
                Ok(path) => {
                    let fname = path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| "diagnostics.md".into());
                    this.last_diagnostics_export = Some(path);
                    this.show_toast(format!("Exported {fname}"), "success", cx);
                    cx.notify();
                }
                Err(err) => {
                    this.show_toast(err, "warning", cx);
                }
            });
        })
        .detach();
    }

    pub fn copy_license_notices(&mut self, cx: &mut Context<Self>) {
        let bundle = versyxdesk_core::licenses::combined_license_bundle();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(bundle));
        self.show_toast("Copied complete license & third-party notices", "info", cx);
    }

    pub fn export_license_notices(&mut self, cx: &mut Context<Self>) {
        if self.licenses_exporting {
            return;
        }
        self.licenses_exporting = true;
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { versyxdesk_core::licenses::export_licenses_bundle_atomic(None) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.licenses_exporting = false;
                match res {
                    Ok(path) => {
                        let fname = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| "VersyxDesk-Licenses.txt".into());
                        this.last_licenses_export = Some(path);
                        this.show_toast(format!("Exported {fname}"), "success", cx);
                        cx.notify();
                    }
                    Err(err) => {
                        this.show_toast(err, "warning", cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn install_staged_update_and_restart(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let UpdateUiState::ReadyToInstall { release, staged } = &self.update_state else {
            return;
        };
        let release = release.clone();
        let staged = staged.clone();

        self.update_state = UpdateUiState::Installing {
            release: release.clone(),
        };
        cx.notify();

        let weak = cx.entity().downgrade();
        let win_handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            // Pre-flight install eligibility and staged PE/SHA-256 verification before stopping
            // any active AI run or closing open remote sessions, so a missing/quarantined file
            // or read-only directory never destroys active work.
            let preflight_staged = staged.clone();
            let preflight_res = cx
                .background_executor()
                .spawn(async move { updater::preflight_staged_update(&preflight_staged) })
                .await;
            if let Err(err) = preflight_res {
                let _ = weak.update(cx, |this, cx| {
                    this.update_state = UpdateUiState::Error {
                        message: err,
                        release: Some(release),
                    };
                    cx.notify();
                });
                return;
            }

            // Pre-flight passed — cleanly stop all active AI runs, fleet dispatches, and open sessions before swap/relaunch.
            let teardown_ok = cx
                .update_window(win_handle, |_, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        REGION_WATCHER_MANAGER.clear_all();
                        FLEET_DISPATCHER.cancel_all();
                        AGENT_RUNNER.stop_all_runs();
                        this.desktop_notifier.shutdown();
                        let all_session_ids: Vec<String> = SESSION_MANAGER
                            .list_sessions()
                            .into_iter()
                            .map(|s| s.id)
                            .collect();
                        this.close_all_popout_windows(cx);
                        if this.active_session.is_some() {
                            this.detach_session(window, cx);
                        }
                        for sid in all_session_ids {
                            SESSION_MANAGER.delete_session(&sid);
                        }
                        this.sessions = SESSION_MANAGER.list_sessions();
                        this.active_run = None;
                        this.active_runs.clear();
                        this.clear_session_coop_ui_state();
                        this.all_pending_approvals.clear();
                        this.fleet_runs = FLEET_DISPATCHER.list_dispatches();
                        this.playbook_recording = None;
                        this.all_watchers.clear();
                        this.watcher_alerts.clear();
                        this.seen_toast_alert_ids.clear();
                        this.last_seen_watchers_rev = REGION_WATCHER_MANAGER.revision();
                        cx.notify();
                    });
                })
                .is_ok();
            if !teardown_ok {
                return;
            }

            let res = cx
                .background_executor()
                .spawn(async move { updater::apply_staged_update_and_relaunch(&staged) })
                .await;
            match res {
                Ok(()) => {
                    cx.update(|app| app.quit());
                }
                Err(err) => {
                    let _ = weak.update(cx, |this, cx| {
                        this.update_state = UpdateUiState::Error {
                            message: err,
                            release: Some(release),
                        };
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }
}

/// Formats a file transfer byte limit consistently across controls copy and toasts (`2 GB`, `25 MB`).
pub fn format_transfer_byte_limit(bytes: u64) -> String {
    const GIB: u64 = 1024 * 1024 * 1024;
    const MIB: u64 = 1024 * 1024;
    if bytes >= GIB {
        if bytes.is_multiple_of(GIB) {
            format!("{} GB", bytes / GIB)
        } else {
            format!("{:.1} GB", bytes as f64 / GIB as f64)
        }
    } else if bytes >= MIB {
        if bytes.is_multiple_of(MIB) {
            format!("{} MB", bytes / MIB)
        } else {
            format!("{:.1} MB", bytes as f64 / MIB as f64)
        }
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// Strips Windows extended-length verbatim prefixes (`\\?\UNC\` -> `\\`, `\\?\X:\` -> `X:\`) so
/// Windows Explorer accepts the path cleanly without falling back to Documents.
#[cfg(target_os = "windows")]
fn strip_verbatim_explorer_prefix(path: &std::path::Path) -> std::path::PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    const VERBATIM: &[u16] = &[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    if let Some(rest) = wide.strip_prefix(VERBATIM) {
        if rest.len() >= 4
            && matches!(rest[0], 0x55 | 0x75)
            && matches!(rest[1], 0x4E | 0x6E)
            && matches!(rest[2], 0x43 | 0x63)
            && rest[3] == b'\\' as u16
        {
            let mut unc = Vec::with_capacity(2 + rest.len() - 4);
            unc.push(b'\\' as u16);
            unc.push(b'\\' as u16);
            unc.extend_from_slice(&rest[4..]);
            return std::path::PathBuf::from(OsString::from_wide(&unc));
        }
        if rest.len() >= 3
            && u8::try_from(rest[0]).is_ok_and(|b| b.is_ascii_alphabetic())
            && rest[1] == b':' as u16
            && rest[2] == b'\\' as u16
        {
            return std::path::PathBuf::from(OsString::from_wide(rest));
        }
    }
    path.to_path_buf()
}

#[cfg(target_os = "windows")]
fn normalize_explorer_path(path: &std::path::Path) -> std::path::PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    if path.as_os_str().is_empty() {
        return std::path::PathBuf::new();
    }
    let slashed_wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c })
        .collect();
    let slashed = std::path::PathBuf::from(OsString::from_wide(&slashed_wide));
    let unprefixed = strip_verbatim_explorer_prefix(&slashed);
    let resolved = std::path::absolute(&unprefixed).unwrap_or(unprefixed);
    let cleaned = strip_verbatim_explorer_prefix(&resolved);
    let wide: Vec<u16> = cleaned
        .as_os_str()
        .encode_wide()
        .map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c })
        .collect();
    std::path::PathBuf::from(OsString::from_wide(&wide))
}

#[cfg(target_os = "windows")]
fn resolve_explorer_binary() -> std::path::PathBuf {
    if let Some(root) = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        let candidate = root.join("explorer.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    std::path::PathBuf::from("explorer.exe")
}

#[cfg(target_os = "windows")]
fn explorer_select_raw_arg(path: &std::path::Path) -> String {
    let normalized = normalize_explorer_path(path);
    let mut sanitized = normalized.to_string_lossy().replace('"', "");
    while sanitized.ends_with('\\') && sanitized.len() > 3 && !sanitized.ends_with(r":\") {
        sanitized.pop();
    }
    if sanitized.ends_with('\\') {
        let trailing = sanitized.bytes().rev().take_while(|&b| b == b'\\').count();
        for _ in 0..trailing {
            sanitized.push('\\');
        }
    }
    format!("/select,\"{sanitized}\"")
}

/// Opens a directory or reveals a specific file in Windows Explorer (blocking helper — always call
/// from a background executor, never synchronously inside a GPUI `cx.update` borrow).
fn open_path_in_explorer_sync(path: &std::path::Path, select_file: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let explorer = resolve_explorer_binary();
        if select_file && path.is_file() {
            let raw_arg = explorer_select_raw_arg(path);
            std::process::Command::new(explorer)
                .raw_arg(raw_arg)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("Could not open Explorer: {e}"))
        } else {
            let target_dir = if select_file {
                path.parent().unwrap_or(path)
            } else {
                path
            };
            if !target_dir.exists() {
                let _ = std::fs::create_dir_all(target_dir);
            }
            let normalized = normalize_explorer_path(target_dir);
            std::process::Command::new(explorer)
                .arg(&normalized)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("Could not open folder: {e}"))
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (path, select_file);
        Ok(())
    }
}

fn host_edit_needs_channel_reconnect(
    prev_host: Option<&versyxdesk_core::types::HostConfig>,
    saved: &versyxdesk_core::types::HostConfig,
    cur_info: &SessionInfo,
) -> bool {
    use versyxdesk_core::types::ActiveTransportKind;
    if !cur_info.connected {
        return false;
    }
    match saved.protocol {
        HostProtocol::Native => {
            let prev_mode = prev_host
                .and_then(|h| h.transport_mode)
                .unwrap_or_default();
            let next_mode = saved.transport_mode.unwrap_or_default();
            match cur_info.active_transport {
                Some(ActiveTransportKind::Quic) => next_mode == NativeTransportMode::Tcp,
                Some(ActiveTransportKind::Tcp) => {
                    next_mode != NativeTransportMode::Tcp && prev_mode != next_mode
                }
                Some(ActiveTransportKind::SshTcp) => false,
                None => prev_mode != next_mode,
            }
        }
        HostProtocol::Rdp => {
            let next_enabled = saved.rdp_drive_redirection.unwrap_or(false);
            if cur_info.rdp_drive_enabled != next_enabled {
                return true;
            }
            if !next_enabled {
                return false;
            }
            let next_ro = saved.rdp_drive_read_only.unwrap_or(false);
            if cur_info.rdp_drive_read_only != next_ro {
                return true;
            }
            fn norm_dir(opt: Option<&str>) -> Option<&str> {
                opt.map(str::trim).filter(|s| !s.is_empty())
            }
            let prev_dir = prev_host.and_then(|h| norm_dir(h.rdp_shared_dir.as_deref()));
            let next_dir = norm_dir(saved.rdp_shared_dir.as_deref());
            prev_dir != next_dir
        }
        _ => false,
    }
}

pub(crate) fn extract_remote_parent_dir(remote_path: &str) -> Option<String> {
    remote_path
        .rsplit_once(['\\', '/'])
        .map(|(dir, _)| dir.trim())
        .filter(|dir| !dir.is_empty())
        .map(str::to_string)
}

/// Infers the host's default `VersyxDesk Transfers` folder from a transfer progress record ONLY
/// when that transfer targeted the default transfers root (not an arbitrary Remote File Browser
/// folder via `remote_dir` and not a nested subfolder via `relative_path`).
pub(crate) fn infer_default_remote_transfers_dir(
    transfer: &FileTransferProgressInfo,
) -> Option<String> {
    if transfer
        .remote_dir
        .as_deref()
        .is_some_and(|d| !d.trim().is_empty())
    {
        return None;
    }
    if transfer
        .relative_path
        .as_deref()
        .is_some_and(|r| r.contains('/') || r.contains('\\'))
    {
        return None;
    }
    transfer
        .remote_path
        .as_deref()
        .and_then(extract_remote_parent_dir)
}

pub(crate) fn apply_transfer_progress_update(
    transfers: &mut Vec<FileTransferProgressInfo>,
    mut transfer: FileTransferProgressInfo,
) {
    if let Some(ref bid) = transfer.batch_id {
        let max_done = transfers
            .iter()
            .filter(|t| t.batch_id.as_deref() == Some(bid.as_str()))
            .map(|t| t.batch_files_done)
            .max()
            .unwrap_or(0)
            .max(transfer.batch_files_done);
        transfer.batch_files_done = max_done;
        for t in transfers.iter_mut() {
            if t.batch_id.as_deref() == Some(bid.as_str()) && t.batch_files_done < max_done {
                t.batch_files_done = max_done;
            }
        }
    }
    if let Some(existing) = transfers
        .iter_mut()
        .find(|t| t.transfer_id == transfer.transfer_id)
    {
        *existing = transfer;
    } else {
        transfers.insert(0, transfer);
        // Evict ONLY the oldest terminal entries so active/paused transfers during large
        // recursive folder batches never vanish from UI controls.
        while transfers.len() > 32 {
            if let Some(pos) = transfers.iter().rposition(|t| t.status.is_terminal()) {
                transfers.remove(pos);
            } else {
                break;
            }
        }
    }
}

pub(crate) fn apply_transfers_cleared(
    transfers: &mut Vec<FileTransferProgressInfo>,
    transfer_ids: &[u64],
) -> bool {
    let before = transfers.len();
    transfers.retain(|t| !t.status.is_terminal() || !transfer_ids.contains(&t.transfer_id));
    transfers.len() != before
}

#[cfg(test)]
mod cursor_tests {
    use super::standard_cursor_to_gpui;
    use gpui::CursorStyle;
    use versyxdesk_core::desktop::native_proto::StandardCursorKind;

    #[test]
    fn standard_cursor_mapping_matches_native_os_capability_set() {
        assert_eq!(
            standard_cursor_to_gpui(StandardCursorKind::Arrow),
            Some(CursorStyle::Arrow)
        );
        assert_eq!(
            standard_cursor_to_gpui(StandardCursorKind::IBeam),
            Some(CursorStyle::IBeam)
        );
        assert_eq!(
            standard_cursor_to_gpui(StandardCursorKind::PointingHand),
            Some(CursorStyle::PointingHand)
        );
        assert_eq!(
            standard_cursor_to_gpui(StandardCursorKind::Crosshair),
            Some(CursorStyle::Crosshair)
        );
        assert_eq!(
            standard_cursor_to_gpui(StandardCursorKind::ResizeWe),
            Some(CursorStyle::ResizeLeftRight)
        );
        assert_eq!(
            standard_cursor_to_gpui(StandardCursorKind::ResizeNs),
            Some(CursorStyle::ResizeUpDown)
        );
        assert_eq!(
            standard_cursor_to_gpui(StandardCursorKind::NotAllowed),
            Some(CursorStyle::OperationNotAllowed)
        );
        assert_eq!(
            standard_cursor_to_gpui(StandardCursorKind::ResizeNwse),
            Some(CursorStyle::ResizeUpLeftDownRight)
        );
        assert_eq!(
            standard_cursor_to_gpui(StandardCursorKind::ResizeNesw),
            Some(CursorStyle::ResizeUpRightDownLeft)
        );
        // Extended & custom shapes return None so they render via RemoteCursorView custom bitmap
        assert_eq!(standard_cursor_to_gpui(StandardCursorKind::ResizeAll), None);
        assert_eq!(standard_cursor_to_gpui(StandardCursorKind::Wait), None);
        assert_eq!(standard_cursor_to_gpui(StandardCursorKind::Custom), None);
        assert_eq!(standard_cursor_to_gpui(StandardCursorKind::Hidden), None);
    }

    #[test]
    fn sort_monitors_by_layout_orders_left_to_right_then_top_to_bottom() {
        use super::sort_monitors_by_layout;
        use versyxdesk_core::types::MonitorInfo;

        let monitors = vec![
            MonitorInfo {
                index: 2,
                name: "Right".into(),
                width: 1920,
                height: 1080,
                x: 1920,
                y: 0,
                primary: false,
                hdr: false,
            },
            MonitorInfo {
                index: 0,
                name: "Center".into(),
                width: 1920,
                height: 1080,
                x: 0,
                y: 0,
                primary: true,
                hdr: false,
            },
            MonitorInfo {
                index: 1,
                name: "Left".into(),
                width: 1920,
                height: 1080,
                x: -1920,
                y: 0,
                primary: false,
                hdr: false,
            },
            MonitorInfo {
                index: 3,
                name: "TopCenter".into(),
                width: 1920,
                height: 1080,
                x: 0,
                y: -1080,
                primary: false,
                hdr: false,
            },
        ];
        let ordered: Vec<u32> = sort_monitors_by_layout(&monitors)
            .into_iter()
            .map(|m| m.index)
            .collect();
        assert_eq!(ordered, vec![1, 3, 0, 2]);
    }

    #[test]
    fn select_side_by_side_monitors_preserves_active_and_open_popouts_within_cap() {
        use super::select_side_by_side_monitors;
        use versyxdesk_core::desktop::native_proto::MAX_SUBSCRIBED_MONITORS;
        use versyxdesk_core::types::MonitorInfo;

        let five_mons: Vec<MonitorInfo> = (0..5)
            .map(|idx| MonitorInfo {
                index: idx,
                name: format!("Display {}", idx + 1),
                width: 1920,
                height: 1080,
                x: (idx as i32) * 1920,
                y: 0,
                primary: idx == 0,
                hdr: false,
            })
            .collect();

        // Active is 5th monitor (index 4), no pop-outs -> includes 4 + first 3 layout monitors
        let sbs1 = select_side_by_side_monitors(&five_mons, 4, &[]);
        assert_eq!(sbs1, vec![0, 1, 2, 4]);
        assert!(sbs1.len() <= MAX_SUBSCRIBED_MONITORS);

        // Active is 0, pop-out open on 4 -> keeps 0 and 4, fills remaining 2 slots cleanly
        let sbs2 = select_side_by_side_monitors(&five_mons, 0, &[4]);
        assert_eq!(sbs2, vec![0, 1, 2, 4]);

        // Active is 0, 3 pop-outs open on [2, 3, 4] -> zero pop-outs evicted, exact 4 cap
        let sbs3 = select_side_by_side_monitors(&five_mons, 0, &[4, 2, 3]);
        assert_eq!(sbs3, vec![0, 2, 3, 4]);
    }

    #[test]
    fn compute_desired_monitor_subscriptions_stays_empty_in_single_monitor_and_filters_unplugged() {
        use super::compute_desired_monitor_subscriptions;
        use versyxdesk_core::types::MonitorInfo;

        let two_mons: Vec<MonitorInfo> = (0..2)
            .map(|idx| MonitorInfo {
                index: idx,
                name: format!("Display {}", idx + 1),
                width: 1920,
                height: 1080,
                x: (idx as i32) * 1920,
                y: 0,
                primary: idx == 0,
                hdr: false,
            })
            .collect();

        // Single-monitor mode (even on `--monitor 1` hosts or pre-Ready empty list) must stay empty!
        assert!(compute_desired_monitor_subscriptions(&[], 0, &[], &[]).is_empty());
        assert!(compute_desired_monitor_subscriptions(&two_mons, 1, &[], &[]).is_empty());

        // Pop-out on Display 0 while active is Display 1 -> subscribes [1, 0]
        assert_eq!(
            compute_desired_monitor_subscriptions(&two_mons, 1, &[0], &[]),
            vec![1, 0]
        );

        // Hot-unplugged pop-out (Display 4 not in `two_mons`) is ignored -> returns empty!
        assert!(compute_desired_monitor_subscriptions(&two_mons, 0, &[4], &[]).is_empty());

        // Side-by-Side active -> includes primary + layout tiles
        assert_eq!(
            compute_desired_monitor_subscriptions(&two_mons, 0, &[], &[0, 1]),
            vec![0, 1]
        );
    }

    #[test]
    fn rgba_frame_to_thumbnail_downscales_preserves_aspect_and_rejects_empty() {
        use crate::theme::rgba_frame_to_thumbnail_render_image;
        use std::sync::Arc;
        use versyxdesk_core::types::RgbaFrame;

        let empty = RgbaFrame {
            width: 0,
            height: 0,
            seq: 1,
            data: Arc::new(Vec::new()),
        };
        assert!(rgba_frame_to_thumbnail_render_image(&empty, 320, 180).is_none());

        // 1920x1080 solid RGBA frame -> fits cleanly into 320x180
        let mut rgba = vec![0u8; 640 * 360 * 4];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[0] = 40;
            px[1] = 180;
            px[2] = 90;
            px[3] = 255;
        }
        let frame = RgbaFrame {
            width: 640,
            height: 360,
            seq: 5,
            data: Arc::new(rgba),
        };
        let img = rgba_frame_to_thumbnail_render_image(&frame, 320, 180).expect("valid thumb");
        let sz = img.size(0);
        assert_eq!((sz.width.0, sz.height.0), (320, 180));

        // Vertical portrait 360x640 -> aspect-preserved 101x180 (never exceeds max bounds)
        let portrait = RgbaFrame {
            width: 360,
            height: 640,
            seq: 6,
            data: frame.data.clone(),
        };
        let p_img =
            rgba_frame_to_thumbnail_render_image(&portrait, 320, 180).expect("valid portrait");
        let psz = p_img.size(0);
        assert!(psz.width.0 <= 320 && psz.height.0 == 180);
        assert!((psz.width.0 - 101).abs() <= 1);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn explorer_select_arg_sanitizes_verbatim_spaces_and_quotes() {
        use super::{explorer_select_raw_arg, normalize_explorer_path};
        use std::path::Path;

        let norm = normalize_explorer_path(Path::new(r"\\?\C:\Users\demo\Downloads\VersyxDesk\report (1).pdf"));
        assert_eq!(
            norm.to_string_lossy(),
            r"C:\Users\demo\Downloads\VersyxDesk\report (1).pdf"
        );
        let arg = explorer_select_raw_arg(Path::new(r"\\?\C:\Users\demo\Downloads\VersyxDesk\my file.zip"));
        assert_eq!(
            arg,
            r#"/select,"C:\Users\demo\Downloads\VersyxDesk\my file.zip""#
        );
    }

    #[test]
    fn multi_agent_cursor_map_keys_caps_and_prunes_ttl() {
        use super::{
            CursorOverlay, MAX_AGENT_CURSORS, cursor_overlay_key, prune_expired_cursors,
            upsert_cursor_overlay,
        };
        use std::collections::HashMap;
        use std::time::{Duration, Instant};

        assert_eq!(
            cursor_overlay_key(Some("run-1"), Some("Agent 1")),
            "run-1"
        );
        assert_eq!(
            cursor_overlay_key(None, Some("Claude\u{202E} Sub")),
            "mcp:Claude Sub"
        );
        assert_eq!(cursor_overlay_key(None, None), "default");

        let mut map = HashMap::new();
        let now = Instant::now();
        for i in 0..(MAX_AGENT_CURSORS + 3) {
            upsert_cursor_overlay(
                &mut map,
                CursorOverlay {
                    x: i as i32 * 10,
                    y: 20,
                    action: "click".into(),
                    label: format!("Click {i}"),
                    from_x: None,
                    from_y: None,
                    run_id: Some(format!("run-{i}")),
                    agent_label: Some(format!("Agent {}", i + 1)),
                    agent_color: Some("#22c55e".into()),
                    expires_at: now + Duration::from_secs((i as u64) + 1),
                },
            );
        }
        assert_eq!(map.len(), MAX_AGENT_CURSORS);
        // Earliest 3 entries (run-0..run-2) must have been evicted
        assert!(!map.contains_key("run-0"));
        assert!(!map.contains_key("run-2"));
        assert!(map.contains_key("run-3"));
        assert!(map.contains_key(&format!("run-{}", MAX_AGENT_CURSORS + 2)));

        // Pruning at now + 5s drops run-3 and run-4 (expires at +4s and +5s)
        assert!(prune_expired_cursors(&mut map, now + Duration::from_secs(5)));
        assert!(!map.contains_key("run-3"));
        assert!(!map.contains_key("run-4"));
        assert!(map.contains_key("run-5"));
        assert!(!prune_expired_cursors(&mut map, now + Duration::from_secs(5)));
    }

    #[test]
    fn pick_active_run_for_session_prefers_selected_then_awaiting_then_live() {
        use super::pick_active_run_for_session;
        use versyxdesk_core::types::{AgentRunState, AgentRunStatus, AutonomyMode, ProviderId};

        let mk_run = |id: &str, sid: &str, status: AgentRunStatus| AgentRunState {
            run_id: id.into(),
            session_id: sid.into(),
            goal: id.into(),
            provider: ProviderId::Anthropic,
            model: "claude".into(),
            autonomy_mode: AutonomyMode::Confirm,
            status,
            started_at: "2026-12-24T00:00:00Z".into(),
            ended_at: None,
            max_steps: 20,
            steps: vec![],
            pending_approval_step_id: None,
            final_summary: None,
            error: None,
            parent_run_id: None,
            agent_label: Some(id.into()),
            agent_color: Some("#22c55e".into()),
            workspace_region: None,
            workspace_region_name: None,
            target_window: None,
            stale_retries: 0,
            thread_id: None,
            user_message_id: None,
            assistant_message_id: None,
            reply_to_message_id: None,
            tool_call_count: 0,
        };

        let runs = vec![
            mk_run("r-other", "sess-b", AgentRunStatus::AwaitingApproval),
            mk_run("r-1", "sess-a", AgentRunStatus::Running),
            mk_run("r-2", "sess-a", AgentRunStatus::AwaitingApproval),
            mk_run("r-done", "sess-a", AgentRunStatus::Completed),
        ];

        // Selected live run wins
        assert_eq!(
            pick_active_run_for_session(&runs, "sess-a", Some("r-1")).map(|r| r.run_id.as_str()),
            Some("r-1")
        );
        // Selected completed run falls back to awaiting approval on sess-a
        assert_eq!(
            pick_active_run_for_session(&runs, "sess-a", Some("r-done")).map(|r| r.run_id.as_str()),
            Some("r-2")
        );
        // No selection prefers awaiting approval over running
        assert_eq!(
            pick_active_run_for_session(&runs, "sess-a", None).map(|r| r.run_id.as_str()),
            Some("r-2")
        );
    }

    #[test]
    fn viewport_pen_exclusion_rects_cover_shell_drawer_and_stacked_support_chat() {
        use super::compute_viewport_pen_exclusion_rects;
        use gpui::{Bounds, point, px, size};

        let vb = Bounds::new(point(px(0.0), px(40.0)), size(px(1000.0), px(800.0)));
        let rects = compute_viewport_pen_exclusion_rects(
            vb, false, false, false, false, false, true, false, true, false,
        );
        let chat = rects[2].expect("stacked support chat rect");
        let shell = rects[4].expect("remote shell drawer rect");

        // Shell drawer sits at bottom 12px margin spanning [12..988], height 264px -> [564..828]
        assert_eq!(shell.0, 12.0);
        assert_eq!(shell.2, 988.0);
        assert_eq!(shell.3, 828.0);
        assert!((shell.3 - shell.1 - 264.0).abs() < 0.5);

        // Support Chat sits cleanly above the shell drawer without overlapping it or top edge
        assert!(chat.3 <= shell.1, "chat bottom {} must sit above shell top {}", chat.3, shell.1);
        assert!(chat.1 >= 40.0, "chat top {} must stay inside stage", chat.1);
    }

    #[test]
    fn host_edit_needs_channel_reconnect_handles_legacy_defaults_and_post_reconnect_toggles() {
        use super::host_edit_needs_channel_reconnect;
        use versyxdesk_core::types::{
            ActiveTransportKind, ControlMode, HostConfig, HostProtocol, McpApprovalMode,
            MonitorPreset, NativeTransportMode, SessionInfo,
        };

        let mk_host = |protocol: HostProtocol| HostConfig {
            id: "h1".into(),
            name: "Host".into(),
            description: None,
            protocol,
            hostname: "198.51.100.10".into(),
            port: if protocol == HostProtocol::Native { 4685 } else { 3389 },
            username: None,
            password: None,
            domain: None,
            security: None,
            ignore_cert: Some(true),
            pinned_cert_sha256: None,
            width: None,
            height: None,
            dpi: None,
            resize_method: None,
            monitor_preset: None,
            enable_wallpaper: None,
            enable_font_smoothing: None,
            enable_desktop_composition: None,
            enable_audio: None,
            color_depth: None,
            tags: None,
            mac_address: None,
            wol_broadcast: None,
            ssh_tunnel: None,
            transport_mode: None,
            rdp_monitor_layout: None,
            rdp_drive_redirection: None,
            rdp_shared_dir: None,
            rdp_drive_read_only: None,
            saved_regions: None,
            guardrails: None,
            key_deck: None,
            created_at: "2026-12-26T00:00:00Z".into(),
            updated_at: "2026-12-26T00:00:00Z".into(),
        };

        let mk_info = |protocol: HostProtocol| SessionInfo {
            id: "s1".into(),
            host_id: "h1".into(),
            host_name: "Host".into(),
            host_version: None,
            protocol,
            control_mode: ControlMode::Human,
            mcp_approval_mode: McpApprovalMode::Auto,
            width: 1920,
            height: 1080,
            monitor_preset: MonitorPreset::Primary,
            remote_monitors: vec![],
            active_monitor_index: 0,
            connected: true,
            browser_attached: false,
            headless_ready: true,
            created_at: "2026-12-26T00:00:00Z".into(),
            last_activity_at: "2026-12-26T00:00:00Z".into(),
            clipboard_text: String::new(),
            recorded_action_count: 0,
            timeline_count: 0,
            audio_supported: false,
            audio_allowed: false,
            audio_active: false,
            audio_streaming: false,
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
            ssh_jump_via: None,
            active_transport: None,
            rdp_drive_enabled: false,
            rdp_drive_read_only: false,
            rdp_shared_dir: None,
            remote_update_supported: false,
            remote_update_allowed: false,
            host_install_mode: None,
            cursor_shape_supported: false,
            multi_monitor_supported: false,
            subscribed_monitors: vec![],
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
            remote_update: None,
            reconnect: None,
            video_recording: None,
        };

        // 1. Legacy Native host (None -> Some(Auto)) editing only Name does NOT trigger hint.
        let prev_native = mk_host(HostProtocol::Native);
        let mut saved_native = prev_native.clone();
        saved_native.transport_mode = Some(NativeTransportMode::Auto);
        let mut info_native = mk_info(HostProtocol::Native);
        info_native.active_transport = Some(ActiveTransportKind::Quic);
        assert!(!host_edit_needs_channel_reconnect(
            Some(&prev_native),
            &saved_native,
            &info_native
        ));

        // 2. Live QUIC session changed to Tcp triggers hint; Auto->Quic while already QUIC does not.
        let mut saved_tcp = saved_native.clone();
        saved_tcp.transport_mode = Some(NativeTransportMode::Tcp);
        assert!(host_edit_needs_channel_reconnect(
            Some(&saved_native),
            &saved_tcp,
            &info_native
        ));
        let mut saved_quic = saved_native.clone();
        saved_quic.transport_mode = Some(NativeTransportMode::Quic);
        assert!(!host_edit_needs_channel_reconnect(
            Some(&saved_native),
            &saved_quic,
            &info_native
        ));

        // 3. Live TCP session (after reconnect with Tcp) editing Name does not trigger;
        //    switching back Tcp -> Auto triggers.
        info_native.active_transport = Some(ActiveTransportKind::Tcp);
        assert!(!host_edit_needs_channel_reconnect(
            Some(&saved_tcp),
            &saved_tcp,
            &info_native
        ));
        assert!(host_edit_needs_channel_reconnect(
            Some(&saved_tcp),
            &saved_native,
            &info_native
        ));

        // 4. Legacy RDP host (None -> Some(false)) editing only Name does NOT trigger hint.
        let prev_rdp = mk_host(HostProtocol::Rdp);
        let mut saved_rdp = prev_rdp.clone();
        saved_rdp.rdp_drive_redirection = Some(false);
        saved_rdp.rdp_drive_read_only = Some(false);
        let mut info_rdp = mk_info(HostProtocol::Rdp);
        assert!(!host_edit_needs_channel_reconnect(
            Some(&prev_rdp),
            &saved_rdp,
            &info_rdp
        ));

        // 5. Changing hidden rdp_shared_dir / read_only while drive stays disabled does NOT trigger.
        let mut saved_rdp_hidden = saved_rdp.clone();
        saved_rdp_hidden.rdp_drive_read_only = Some(true);
        saved_rdp_hidden.rdp_shared_dir = Some(r"C:\Share".into());
        assert!(!host_edit_needs_channel_reconnect(
            Some(&saved_rdp),
            &saved_rdp_hidden,
            &info_rdp
        ));

        // 6. Enabling drive while live session has it off triggers hint.
        let mut saved_rdp_on = saved_rdp.clone();
        saved_rdp_on.rdp_drive_redirection = Some(true);
        assert!(host_edit_needs_channel_reconnect(
            Some(&saved_rdp),
            &saved_rdp_on,
            &info_rdp
        ));

        // 7. After reconnecting with drive ON: editing Name does NOT trigger, turning drive OFF
        //    DOES trigger, toggling read-only DOES trigger, changing folder DOES trigger.
        info_rdp.rdp_drive_enabled = true;
        info_rdp.rdp_drive_read_only = false;
        assert!(!host_edit_needs_channel_reconnect(
            Some(&saved_rdp_on),
            &saved_rdp_on,
            &info_rdp
        ));
        assert!(host_edit_needs_channel_reconnect(
            Some(&saved_rdp_on),
            &saved_rdp,
            &info_rdp
        ));
        let mut saved_rdp_ro = saved_rdp_on.clone();
        saved_rdp_ro.rdp_drive_read_only = Some(true);
        assert!(host_edit_needs_channel_reconnect(
            Some(&saved_rdp_on),
            &saved_rdp_ro,
            &info_rdp
        ));
        let mut saved_rdp_dir = saved_rdp_on.clone();
        saved_rdp_dir.rdp_shared_dir = Some(r"C:\CustomShare".into());
        assert!(host_edit_needs_channel_reconnect(
            Some(&saved_rdp_on),
            &saved_rdp_dir,
            &info_rdp
        ));
    }

    #[test]
    fn agent_composer_slash_mention_and_sticky_scroll_helpers() {
        use super::{
            extract_leading_live_agent_mention, is_scroll_near_bottom,
            parse_composer_mention_query, parse_composer_slash_query,
        };

        // `/` Playbook query parsing
        assert_eq!(parse_composer_slash_query("/"), Some(String::new()));
        assert_eq!(
            parse_composer_slash_query("  /wsl"),
            Some("wsl".to_string())
        );
        assert_eq!(parse_composer_slash_query("/line1\nline2"), None);
        assert_eq!(parse_composer_slash_query("check /etc/hosts"), None);

        // `@` Co-agent mention parsing
        assert_eq!(
            parse_composer_mention_query("@"),
            Some((0, String::new()))
        );
        assert_eq!(
            parse_composer_mention_query("please check @Ag"),
            Some((13, "Ag".to_string()))
        );
        assert_eq!(parse_composer_mention_query("user@example.com"), None);
        assert_eq!(parse_composer_mention_query("@Agent1 done"), None);

        // Leading live-agent mention prefers longest match and handles non-ASCII labels
        let labels = ["Agent 1", "Agent 10", "Form Filler", "Agent É"];
        assert_eq!(
            extract_leading_live_agent_mention("@Agent 10: focus terminal", &labels),
            Some(("Agent 10".to_string(), "focus terminal"))
        );
        assert_eq!(
            extract_leading_live_agent_mention("@form filler check totals", &labels),
            Some(("Form Filler".to_string(), "check totals"))
        );
        assert_eq!(
            extract_leading_live_agent_mention("@Agent É: check logs", &labels),
            Some(("Agent É".to_string(), "check logs"))
        );
        assert_eq!(
            extract_leading_live_agent_mention("@Unknown hello", &labels),
            None
        );

        // Sticky-bottom scroll math (`offset_y <= 0.0`, `max_offset_y >= 0.0`)
        assert!(is_scroll_near_bottom(0.0, 0.0, 48.0));
        assert!(is_scroll_near_bottom(-500.0, 500.0, 48.0));
        assert!(is_scroll_near_bottom(-460.0, 500.0, 48.0));
        assert!(is_scroll_near_bottom(-452.0, 500.0, 48.0));
        assert!(!is_scroll_near_bottom(-451.9, 500.0, 48.0));
        assert!(!is_scroll_near_bottom(-400.0, 500.0, 48.0));
        assert!(!is_scroll_near_bottom(0.0, 500.0, 48.0));
        assert!(is_scroll_near_bottom(f32::NAN, 500.0, 48.0));

        // Tab close next-selection policy (Spec v1.0 §05: right neighbor -> left neighbor -> Home)
        let ids = vec!["s1".to_string(), "s2".to_string(), "s3".to_string()];
        assert_eq!(super::pick_next_tab_after_close(&ids, "s1").as_deref(), Some("s2"));
        assert_eq!(super::pick_next_tab_after_close(&ids, "s2").as_deref(), Some("s3"));
        assert_eq!(super::pick_next_tab_after_close(&ids, "s3").as_deref(), Some("s2"));
        assert_eq!(
            super::pick_next_tab_after_close(&["only".to_string()], "only"),
            None
        );

        // Rolling QUIC packet-loss delta tracker
        let t0 = std::time::Instant::now();
        let mut tracker = super::QuicLossTracker {
            window_started: t0,
            baseline_lost: 10,
            recent_delta: 0,
        };
        assert_eq!(tracker.update(13, t0 + std::time::Duration::from_secs(2)), 3);
        assert_eq!(tracker.update(16, t0 + std::time::Duration::from_secs(4)), 6);
        assert_eq!(tracker.update(16, t0 + std::time::Duration::from_secs(6)), 0);
    }

    #[test]
    fn transfer_progress_and_clear_helpers_preserve_batch_progress_and_active_rows() {
        use versyxdesk_core::desktop::native_proto::FileTransferDirection;
        use versyxdesk_core::types::{FileTransferProgressInfo, FileTransferState};

        assert_eq!(
            super::extract_remote_parent_dir(
                r"C:\Users\Demo\Desktop\VersyxDesk Transfers\report.bin"
            )
            .as_deref(),
            Some(r"C:\Users\Demo\Desktop\VersyxDesk Transfers")
        );
        assert_eq!(
            super::extract_remote_parent_dir(r"C:\Users\Demo\Desktop/report.bin").as_deref(),
            Some(r"C:\Users\Demo\Desktop")
        );
        assert_eq!(super::extract_remote_parent_dir("bare.bin"), None);
        assert_eq!(super::extract_remote_parent_dir("\\root.bin"), None);

        let mk = |id: u64, status: FileTransferState, batch: Option<&str>, done: u32| {
            FileTransferProgressInfo {
                transfer_id: id,
                direction: FileTransferDirection::Upload,
                filename: format!("f{id}.bin"),
                bytes_transferred: 512,
                total_bytes: 1024,
                speed_bytes_per_sec: 0,
                status,
                local_path: None,
                remote_path: Some(format!(
                    r"C:\Users\Demo\Desktop\VersyxDesk Transfers\f{id}.bin"
                )),
                sha256: None,
                error: None,
                relative_path: None,
                remote_dir: None,
                batch_id: batch.map(str::to_string),
                batch_label: batch.map(|_| "Docs".into()),
                batch_files_done: done,
                batch_files_total: if batch.is_some() { 3 } else { 0 },
                resumed_from_bytes: 0,
                can_resume: status == FileTransferState::Paused,
                updated_at_ms: id as i64,
            }
        };

        // Default-root transfer infers the transfers directory; custom `remote_dir` and nested
        // `relative_path` transfers must NOT overwrite `remote_transfers_dir`.
        let default_up = mk(50, FileTransferState::Completed, None, 0);
        assert_eq!(
            super::infer_default_remote_transfers_dir(&default_up).as_deref(),
            Some(r"C:\Users\Demo\Desktop\VersyxDesk Transfers")
        );
        let mut custom_dir_up = default_up.clone();
        custom_dir_up.remote_dir = Some(r"C:\Projects\App".into());
        custom_dir_up.remote_path = Some(r"C:\Projects\App\f50.bin".into());
        assert_eq!(super::infer_default_remote_transfers_dir(&custom_dir_up), None);

        let mut nested_folder_up = default_up.clone();
        nested_folder_up.relative_path = Some("Docs/sub/f50.bin".into());
        nested_folder_up.remote_path =
            Some(r"C:\Users\Demo\Desktop\VersyxDesk Transfers\Docs\sub\f50.bin".into());
        assert_eq!(
            super::infer_default_remote_transfers_dir(&nested_folder_up),
            None
        );

        let mut list = Vec::new();
        super::apply_transfer_progress_update(
            &mut list,
            mk(1, FileTransferState::InProgress, Some("b1"), 0),
        );
        super::apply_transfer_progress_update(
            &mut list,
            mk(2, FileTransferState::Completed, Some("b1"), 1),
        );
        super::apply_transfer_progress_update(
            &mut list,
            mk(3, FileTransferState::Paused, None, 0),
        );
        super::apply_transfer_progress_update(
            &mut list,
            mk(4, FileTransferState::Failed, None, 0),
        );

        // Active sibling #1 received propagated `batch_files_done == 1`.
        assert_eq!(
            list.iter().find(|t| t.transfer_id == 1).unwrap().batch_files_done,
            1
        );

        // Clearing [1, 2, 3, 4] only removes terminal rows (2, 4) and preserves active/paused (1, 3).
        assert!(super::apply_transfers_cleared(&mut list, &[1, 2, 3, 4]));
        let mut remaining: Vec<u64> = list.iter().map(|t| t.transfer_id).collect();
        remaining.sort_unstable();
        assert_eq!(remaining, vec![1, 3]);
        assert!(!super::apply_transfers_cleared(&mut list, &[1, 3]));

        // Even after completed sibling #2 is cleared, a subsequent stale `done = 0` progress
        // update on active sibling #1 keeps monotonic `batch_files_done == 1`.
        super::apply_transfer_progress_update(
            &mut list,
            mk(1, FileTransferState::InProgress, Some("b1"), 0),
        );
        assert_eq!(
            list.iter().find(|t| t.transfer_id == 1).unwrap().batch_files_done,
            1
        );
    }
}
