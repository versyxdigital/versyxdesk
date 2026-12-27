use crate::desktop::clipboard_image::{sha256_hex, validate_clipboard_png_payload};
use crate::desktop::audio::SessionAudioPacket;
use crate::desktop::coop::{
    AutoModeTracker, InputLeaseGuard, LeaseAcquireRequest, LeaseBroadcastFn, LeaseCursorTag,
    POST_ACTION_FRAME_SETTLE_MS, SessionCoopState, check_action_workspace_bounds,
    post_action_frame_settle,
};
use crate::desktop::direct_native::{
    AudioSinkSlot, CursorSinkSlot, DirectNativeEvent, DirectNativeHandle, FileTransferWireMessage,
    RemoteShellUpdate, ShellSinkSlot, connect_direct_native_full,
};
use crate::desktop::session_recorder::{
    ActiveSessionRecorder, RecordingTapSlot, resolve_default_recordings_dir,
    spawn_tracked_recording_finalizer, wait_for_pending_recording_finalizers,
};
use crate::desktop::native_proto::{
    AnnotationEventPayload, DisplayModeErrorCode, DisplayModeOp, DisplayModeResponsePayload,
    FILE_CHUNK_SIZE, FileBrowserOp, FileBrowserResponsePayload, FileChunkPayload,
    FileListResponsePayload, FileTransferBeginPayload, FileTransferDirection, FileTransferPhase,
    HeadlessDisplayStatus, HostInstallMode, HostUpdatePhase, HostUpdateRequestPayload,
    HostUpdateStatusPayload, MAX_CHUNKED_FILE_BYTES, MAX_CONCURRENT_FILE_TRANSFERS,
    MAX_RELATIVE_PATH_DEPTH, MAX_SUPPORT_CHAT_HISTORY, MAX_WALK_FOLDER_FILES,
    MAX_WALK_FOLDER_PAGE_ENTRIES, MAX_WALK_FOLDER_TOTAL_BYTES, NativeClipboardImage,
    PowerActionKind, PowerActionResultPayload, RESUME_PART_FILE_PREFIX, RESUME_PART_FILE_SUFFIX,
    RemoteCursorShape, RemoteShellKind, RemoteWalkFileEntry, ShellControlPayload,
    SupportChatEventPayload, SupportChatMessagePayload, TokenRole, WindowControlAction,
    WindowControlRequestPayload, align_resume_offset, cleanup_stale_files_with_affix,
    cleanup_stale_part_files, compute_download_resume_key, compute_upload_resume_key,
    constant_time_hex_eq, is_disallowed_reparse_path, is_reserved_transfer_temp_name,
    move_file_no_replace, resume_part_filename,
    sanitize_native_filename, sanitize_native_relative_path, sanitize_remote_browse_path,
    validate_dir_chain_no_disallowed_reparse, validate_opened_regular_file_under_base_dir,
    validate_strict_windows_segment,
};
use crate::desktop::ocr::run_local_windows_ocr;
use crate::desktop::direct_rdp::{
    DirectRdpEvent, DirectRdpHandle, connect_direct_rdp_with_audio,
};
use crate::desktop::rdp_drive::{
    RDP_DRIVE_SHARE_NAME, copy_local_file_to_rdp_shared_dir, display_rdp_shared_dir,
};
use crate::desktop::direct_vnc::{DirectVncEvent, DirectVncHandle, connect_direct_vnc};
use crate::desktop::dvr_cache::{
    CachedFrameFile, DVR_HIGH_RES_JPEG_QUALITY, DVR_HIGH_RES_MAX_HEIGHT, DVR_HIGH_RES_MAX_WIDTH,
    DVR_THUMBNAIL_JPEG_QUALITY, DVR_THUMBNAIL_MAX_WIDTH, DvrSessionCache, cleanup_stale_dvr_caches,
};
use crate::desktop::dvr_export::DvrExportSnapshot;
use crate::desktop::framebuffer::{
    encode_dvr_frame_pair, encode_rgba_as_jpeg, encode_rgba_as_png, render_screenshot_from_rgba,
};
use crate::desktop::guardrails::check_action_guardrails;
use crate::desktop::keysyms::{hotkey_to_key_events, keysym, resolve_keysym, text_to_key_events};
use crate::desktop::protocol::{InstructionParser, encode_image_stream, encode_instruction_owned};
use crate::desktop::sandbox::{SandboxDesktopSession, SandboxEvent};
use crate::desktop::ui_tree::{
    ApprovedTargetIdentity, CachedUiNodeContext, DEFAULT_UI_MAX_DEPTH, DEFAULT_UI_MAX_NODES,
    MAX_UI_DEPTH, MAX_UI_NODES, OcrFallbackMode, ResolvedUiTarget, UiElementSelector,
    UiInspectOptions, UiInspectResult, UiInspectScope, UiTreeRequestPayload, filter_ocr_lines,
    filter_ui_nodes, is_selector_password_sensitive, is_sparse_ui_tree,
    match_ui_element_from_result, rebind_cached_node_in_result, selector_allows_ocr_fallback,
    verify_approved_target_in_result,
};
use crate::desktop::visual_diff::{
    FrameDiffOptions, PartialRegion, compare_frame_samples, extract_region_sample_from_rgba,
    normalize_region, offset_bounds_to_desktop,
};
use crate::store::config::CONFIG_STORE;
use crate::agent::tools::{classify_submit_action, parse_strict_sequence_action};
use crate::types::{
    ActionSequenceResult, ActionSequenceStatus, ActionSequenceStepInput, ActionSequenceStepResult,
    ActionSource, ApprovalPendingStatus, CapturedScreenshot, ClipboardImageMeta, ControlMode,
    CoopBoardKind, DesktopAction, FileTransferProgressInfo, FileTransferState, HostConfig,
    HostProtocol, McpActivityRecord, McpActivityStatus, McpApprovalMode, MonitorInfo,
    MonitorPreset, MouseButton, NewlineMode, RdpDriveActivityEntry, RdpMonitorLayoutPreset,
    ReconnectStatus, RecordedAction, RemoteWindowInfo,
    RgbaFrame, ScreenRegion, SequenceStepStatus, SessionInfo, SessionRecordingOptions,
    SessionRecordingStatus, SessionStreamEvent, SessionTelemetry, TimelineActionHighlight,
    TimelineFrame, TransferredFileInfo, TypeMethod, VideoCodecStatusPayload, VisualWaitMode,
    VisualWaitOptions, VisualWaitResult,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::Utc;
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

static MCP_APPROVALS_REVISION: AtomicU64 = AtomicU64::new(1);
use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Notify, Semaphore, broadcast, mpsc, oneshot, watch};

const MAX_AUTO_RESUME_ATTEMPTS: u32 = 5;
const MAX_WALK_FOLDER_PAGES: usize = 64;
const MAX_LOCAL_WALK_DIRS: usize = 4_096;
const MAX_RESUMABLE_TRANSFERS: usize = 64;
const MAX_RDP_DRIVE_ACTIVITY: usize = 50;

/// Brief confirmation window after which completed chunked uploads automatically clear
/// from the session transfer list (completed downloads, cancelled, and failed transfers
/// remain visible until manually dismissed).
pub const COMPLETED_UPLOAD_AUTO_CLEAR_DELAY: Duration = Duration::from_secs(5);

/// Outcome of attempting to dismiss a single tracked file transfer from a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DismissTransferResult {
    Dismissed,
    NotTerminal,
    NotFound,
}

/// Aggregated result of a paginated recursive `WalkFolder` query (`0x3D` / `0x4B`).
#[derive(Debug, Clone)]
pub struct RemoteFolderWalkResult {
    pub base_dir: String,
    pub files: Vec<RemoteWalkFileEntry>,
    pub empty_dirs: Vec<String>,
    pub total_bytes: u64,
    pub truncated: bool,
}

/// Summary returned immediately when starting a recursive folder upload or download batch.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderBatchStartInfo {
    pub batch_id: String,
    pub label: String,
    pub direction: FileTransferDirection,
    pub files_total: u32,
    pub empty_dirs_total: u32,
    pub total_bytes: u64,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
}

#[derive(Debug, Clone)]
enum ResumableTransferKind {
    Upload {
        source_path: PathBuf,
        relative_path: Option<String>,
        remote_dir: Option<String>,
    },
    Download {
        filename: String,
        relative_path: Option<String>,
        local_relative_path: Option<String>,
        remote_dir: Option<String>,
        dest_dir: PathBuf,
        part_path: PathBuf,
        collision_safe: bool,
        resume_key: String,
    },
}

#[derive(Debug, Clone)]
struct ResumableTransferSpec {
    transfer_id: u64,
    kind: ResumableTransferKind,
    batch_id: Option<String>,
    batch_label: Option<String>,
    batch_done: Option<Arc<AtomicU32>>,
    batch_failed: Option<Arc<AtomicU32>>,
    batch_files_total: u32,
    auto_resume_attempts: u32,
    paused: bool,
}

#[derive(Clone)]
struct TransferBatchContext {
    batch_id: String,
    batch_label: String,
    files_done: Arc<AtomicU32>,
    files_failed: Arc<AtomicU32>,
    files_total: u32,
}

enum TransferTaskOutcome {
    Completed,
    Paused,
    Cancelled,
    Failed(String),
}

enum TransferStartError {
    SlotFull,
    Other(String),
}

impl TransferStartError {
    fn into_message(self) -> String {
        match self {
            Self::SlotFull => format!(
                "At most {MAX_CONCURRENT_FILE_TRANSFERS} concurrent file transfers are allowed per session."
            ),
            Self::Other(msg) => msg,
        }
    }
}

const MAX_TIMELINE_FRAMES: usize = 120;
const MAX_TRANSFER_BYTES: usize = 25 * 1024 * 1024;
pub const MAX_CONCURRENT_SESSIONS: usize = 16;
const MAX_SESSION_CLIPBOARD_BYTES: usize = 1024 * 1024;
const MAX_DESKTOP_WIDTH: u32 = 7680;
const MAX_DESKTOP_HEIGHT: u32 = 4320;
const BROWSER_TUNNEL_CHANNEL_CAPACITY: usize = 256;
/// Maximum exponential-backoff auto-reconnect attempts (~5 minutes total retry window:
/// 1s + 2s + 4s + 8s + 18 × 15s = 285s) so sessions recover automatically across Windows reboots.
pub const AUTO_RECONNECT_MAX_ATTEMPTS: u32 = 22;

/// Computes exponential backoff delay (ms) with ±15% jitter (`jitter_unit` in `0.0..=1.0`).
/// Schedule: 1s → 2s → 4s → 8s → 15s (capped at 15s).
pub fn compute_reconnect_backoff_ms(attempt: u32, jitter_unit: f64) -> u64 {
    let base_ms: u64 = match attempt {
        0 | 1 => 1_000,
        2 => 2_000,
        3 => 4_000,
        4 => 8_000,
        _ => 15_000,
    };
    let clamped_jitter = if jitter_unit.is_finite() {
        jitter_unit.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let factor = 0.85 + 0.30 * clamped_jitter;
    ((base_ms as f64) * factor).round().clamp(500.0, 18_000.0) as u64
}

/// Classifies terminal auth/security/configuration disconnect errors that MUST NOT auto-reconnect
/// (prevents triggering host IP brute-force lockouts or bypassing MITM certificate warnings).
pub fn is_non_recoverable_disconnect_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    [
        "invalid versyxdesk host access token",
        "invalid access token",
        "access token expired",
        "guest access token expired",
        "token has expired",
        "usage limit reached",
        "access token revoked",
        "token has been revoked",
        "was rotated",
        "rotated or revoked",
        "rotated, revoked, or expired",
        "authentication rejected",
        "authentication failed",
        "authentication failure",
        "too many authentication failures",
        "check access token",
        "temporarily locked out",
        "locked out",
        "too many failed",
        "blacklisted",
        "mutual tls certificate authentication",
        "presented no tls certificate",
        "possible mitm",
        "certificate mismatch",
        "fingerprint mismatch",
        "invalid pinned tls certificate",
        "quic (udp) transport cannot be used over an ssh jump host",
        "invalid peer certificate",
        "certificate verify",
        "certificate chain",
        "not trusted",
        "target principal",
        "certificate has expired",
        "cn name",
        "cert_e_",
        "sec_e_",
        "rdp authentication/finalization failed",
        "incompatible versyxdesk native protocol version",
        "mutual auth required",
        "access token / password is required",
        "password is required",
        "wrong password",
        "wrong_password",
        "invalid password",
        "bad password",
        "invalid credentials",
        "invalid_credentials",
        "password expired",
        "password_expired",
        "logon failure",
        "logon_failure",
        "status_logon_failure",
        "sec_e_logon_denied",
        "credssp",
        "legacy standard rdp security",
        "access denied",
        "account_locked",
        "status_account_locked_out",
        "account disabled",
        "account_expired",
        "account_restriction",
        "vnc auth",
        "vncauth",
        "security type",
        "securitytype::none",
        "refusing silent downgrade",
        "refusing unauthenticated fallback",
        "unsupported tight auth",
        "reached maximum of",
        "max authenticated clients",
        "disconnected by host",
        "connection denied by host",
        "approval timed out",
        "requires interactive approval",
        "approval queue is full",
        "already pending approval",
        "ssh host key mismatch",
        "unknown ssh host key",
        "ssh host key verification failed",
        "ssh authentication failed",
        "ssh private key",
        "invalid ssh",
        "invalid ssh host key pin",
        "marked @revoked in ~/.ssh/known_hosts",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn random_hex(bytes_len: usize) -> String {
    let mut buf = vec![0u8; bytes_len];
    rand::rng().fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

type PendingScreenshotMap = Mutex<HashMap<String, oneshot::Sender<Result<Vec<u8>, String>>>>;

#[derive(Clone)]
enum TransportHandle {
    Native(Box<DirectNativeHandle>),
    Vnc(DirectVncHandle),
    Rdp(DirectRdpHandle),
}

impl TransportHandle {
    fn send_mouse(&self, x: i32, y: i32, mask: u32) {
        match self {
            TransportHandle::Native(h) => h.send_mouse(x, y, mask),
            TransportHandle::Vnc(h) => h.send_mouse(x, y, mask),
            TransportHandle::Rdp(h) => h.send_mouse(x, y, mask),
        }
    }

    fn send_wheel(&self, x: i32, y: i32, mask: u32, delta_y: i16, delta_x: i16) -> bool {
        match self {
            TransportHandle::Native(h) => {
                h.send_wheel(x, y, mask, delta_y, delta_x);
                true
            }
            _ => false,
        }
    }

    fn send_key(&self, keysym_val: u32, pressed: bool) {
        match self {
            TransportHandle::Native(h) => h.send_key(keysym_val, pressed),
            TransportHandle::Vnc(h) => h.send_key(keysym_val, pressed),
            TransportHandle::Rdp(h) => h.send_key(keysym_val, pressed),
        }
    }

    fn send_clipboard(&self, text: &str) {
        match self {
            TransportHandle::Native(h) => h.send_clipboard(text),
            TransportHandle::Vnc(h) => h.send_clipboard(text),
            TransportHandle::Rdp(h) => h.send_clipboard(text),
        }
    }

    fn send_clipboard_image(&self, img: Arc<NativeClipboardImage>) -> bool {
        match self {
            TransportHandle::Native(h) => {
                h.send_clipboard_image(img);
                true
            }
            TransportHandle::Rdp(h) => {
                h.send_clipboard_image(img);
                true
            }
            _ => false,
        }
    }

    fn send_resize(&self, width: u32, height: u32) {
        match self {
            TransportHandle::Native(_) => {}
            TransportHandle::Vnc(h) => h.send_resize(width, height),
            TransportHandle::Rdp(h) => h.send_resize(width, height),
        }
    }

    fn select_monitor(&self, monitor_index: u32) -> bool {
        match self {
            TransportHandle::Native(h) => {
                h.select_monitor(monitor_index);
                true
            }
            TransportHandle::Rdp(h) => {
                h.select_monitor(monitor_index);
                true
            }
            _ => false,
        }
    }

    fn subscribe_monitors(&self, monitors: Vec<u32>) -> bool {
        match self {
            TransportHandle::Native(h) => {
                h.subscribe_monitors(monitors);
                true
            }
            TransportHandle::Rdp(h) => {
                h.subscribe_monitors(monitors);
                true
            }
            _ => false,
        }
    }

    fn set_rdp_monitor_layout(&self, preset: RdpMonitorLayoutPreset) -> bool {
        match self {
            TransportHandle::Rdp(h) => {
                h.set_monitor_layout(preset);
                true
            }
            _ => false,
        }
    }

    fn send_monitor_mouse(
        &self,
        monitor_index: u32,
        x: i32,
        y: i32,
        mask: u32,
        delta_y: i16,
        delta_x: i16,
    ) -> bool {
        match self {
            TransportHandle::Native(h) => {
                h.send_monitor_mouse(monitor_index, x, y, mask, delta_y, delta_x);
                true
            }
            TransportHandle::Rdp(h) => {
                h.send_monitor_mouse(monitor_index, x, y, mask, delta_y, delta_x);
                true
            }
            _ => false,
        }
    }

    fn send_relative_mouse(
        &self,
        dx: i32,
        dy: i32,
        button_mask: u8,
        delta_y: i16,
        delta_x: i16,
    ) -> bool {
        match self {
            TransportHandle::Native(h) => {
                h.send_relative_mouse(dx, dy, button_mask, delta_y, delta_x)
            }
            _ => false,
        }
    }

    fn send_pen_event(&self, event: crate::types::NativePenEvent) -> bool {
        match self {
            TransportHandle::Native(h) => h.send_pen_event(event),
            _ => false,
        }
    }

    fn send_pinch_gesture(&self, event: crate::types::NativePinchGestureEvent) -> bool {
        match self {
            TransportHandle::Native(h) => h.send_pinch_gesture(event),
            _ => false,
        }
    }

    fn send_file(&self, filename: String, data: Vec<u8>) -> bool {
        match self {
            TransportHandle::Native(h) => {
                h.send_file(filename, data);
                true
            }
            _ => false,
        }
    }

    fn set_audio_enabled(&self, enabled: bool) -> bool {
        match self {
            TransportHandle::Native(h) => {
                h.set_audio_enabled(enabled);
                true
            }
            TransportHandle::Rdp(h) => h.set_audio_enabled(enabled),
            _ => false,
        }
    }

    fn request_host_update(&self, target_version: Option<String>) -> Result<(), String> {
        match self {
            TransportHandle::Native(h) => h.request_host_update(target_version),
            _ => Err("Remote host self-update is only supported for Versyx Native sessions.".into()),
        }
    }

    fn send_raw_instruction(&self, raw: &str) {
        let mut parser = InstructionParser::new();
        for instr in parser.receive(raw) {
            match instr.opcode.as_str() {
                "mouse" => {
                    let x = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                    let y = instr.args.get(1).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                    let m = instr.args.get(2).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                    self.send_mouse(x, y, m);
                }
                "key" => {
                    let ks = instr.args.first().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                    let p = instr.args.get(1).map(|s| s == "1").unwrap_or(false);
                    self.send_key(ks, p);
                }
                "size" => {
                    let w = instr.args.first().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                    let h = instr.args.get(1).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                    if w >= 320 && h >= 240 {
                        self.send_resize(w, h);
                    }
                }
                _ => {}
            }
        }
    }

    fn close(&self) {
        match self {
            TransportHandle::Native(h) => h.close(),
            TransportHandle::Vnc(h) => h.close(),
            TransportHandle::Rdp(h) => h.close(),
        }
    }

    fn wait_closed_blocking(&self, timeout: Duration) {
        if let TransportHandle::Native(h) = self {
            let _ = h.wait_closed_blocking(timeout);
        }
    }

    async fn wait_closed_async(&self, timeout: Duration) {
        if let TransportHandle::Native(h) = self {
            let _ = h.wait_closed_async(timeout).await;
        }
    }
}

fn extract_action_highlight(action: &DesktopAction) -> Option<TimelineActionHighlight> {
    match action {
        DesktopAction::Click { x, y, button } => {
            let kind = match button {
                Some(MouseButton::Right) => "right_click",
                _ => "click",
            };
            Some(TimelineActionHighlight {
                kind: kind.to_string(),
                x: *x,
                y: *y,
                from_x: None,
                from_y: None,
            })
        }
        DesktopAction::DoubleClick { x, y } => Some(TimelineActionHighlight {
            kind: "double_click".to_string(),
            x: *x,
            y: *y,
            from_x: None,
            from_y: None,
        }),
        DesktopAction::RightClick { x, y } => Some(TimelineActionHighlight {
            kind: "right_click".to_string(),
            x: *x,
            y: *y,
            from_x: None,
            from_y: None,
        }),
        DesktopAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        } => Some(TimelineActionHighlight {
            kind: "drag".to_string(),
            x: *to_x,
            y: *to_y,
            from_x: Some(*from_x),
            from_y: Some(*from_y),
        }),
        DesktopAction::Scroll { x, y, .. } => Some(TimelineActionHighlight {
            kind: "scroll".to_string(),
            x: *x,
            y: *y,
            from_x: None,
            from_y: None,
        }),
        DesktopAction::ClickElement {
            button,
            double_click,
            resolved_x: Some(x),
            resolved_y: Some(y),
            ..
        } => {
            let kind = if double_click.unwrap_or(false) {
                "double_click"
            } else if *button == Some(MouseButton::Right) {
                "right_click"
            } else {
                "click"
            };
            Some(TimelineActionHighlight {
                kind: kind.to_string(),
                x: *x,
                y: *y,
                from_x: None,
                from_y: None,
            })
        }
        DesktopAction::TypeElement {
            resolved_x: Some(x),
            resolved_y: Some(y),
            ..
        } => Some(TimelineActionHighlight {
            kind: "click".to_string(),
            x: *x,
            y: *y,
            from_x: None,
            from_y: None,
        }),
        _ => None,
    }
}

struct PendingTimelineJob {
    frame: Arc<RgbaFrame>,
    expected_gen: u64,
    source: ActionSource,
    action_type: String,
    label: String,
    highlight: Option<TimelineActionHighlight>,
}

/// Typed error returned by `DesktopSession::trigger_remote_host_update` so REST and UI callers
/// can map policy/conflict/validation failures cleanly without fragile substring matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerHostUpdateError {
    SessionClosed,
    UnsupportedProtocol,
    NotConnected,
    UnsupportedHost,
    DisabledOnHost,
    AlreadyInProgress,
    InvalidRequest(String),
    TransportFailed(String),
}

impl std::fmt::Display for TriggerHostUpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SessionClosed => f.write_str("Session is closed."),
            Self::UnsupportedProtocol => {
                f.write_str("Remote host self-update is only supported for Versyx Native sessions.")
            }
            Self::NotConnected => {
                f.write_str("Session is not currently connected to a remote host.")
            }
            Self::UnsupportedHost => f.write_str(
                "Remote host does not support 1-click remote updates (upgrade VersyxDesk-Host to v0.1.10+).",
            ),
            Self::DisabledOnHost => f.write_str(
                "Remote host updates are disabled on the target PC. Enable \"Allow remote updates\" in the Host Card Settings menu.",
            ),
            Self::AlreadyInProgress => {
                f.write_str("A remote host update is already in progress.")
            }
            Self::InvalidRequest(msg) | Self::TransportFailed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for TriggerHostUpdateError {}

enum RecorderSlotState {
    Idle,
    Starting,
    Active(ActiveSessionRecorder),
}

pub struct DesktopSession {
    pub id: String,
    pub host: HostConfig,
    pub created_at: String,

    state: Mutex<SessionMutableState>,
    sandbox: Option<Arc<Mutex<SandboxDesktopSession>>>,
    /// Lock ordering invariant: never acquire `transport_handle` while holding `state`.
    /// Tagged with `conn_id` so stale close/cancel paths can never clobber a newer transport.
    transport_handle: Arc<Mutex<Option<(u64, TransportHandle)>>>,
    /// Cooperative multi-agent input lease, epoch tracking, and human-preemption state.
    coop: Arc<SessionCoopState>,

    pending_screenshots: PendingScreenshotMap,
    pending_mcp_approvals: Mutex<HashMap<String, oneshot::Sender<bool>>>,
    next_transfer_id: AtomicU64,
    /// Maps UI `transfer_id` -> `(wire_transfer_id, cancel_tx)`.
    transfer_cancels: Mutex<HashMap<u64, (u64, watch::Sender<bool>)>>,
    transfer_slot_notify: Arc<Notify>,
    resumable_transfers: Mutex<HashMap<u64, ResumableTransferSpec>>,
    batch_cancels: Mutex<HashMap<String, watch::Sender<bool>>>,
    next_shell_id: AtomicU32,
    shell_events_tx: broadcast::Sender<RemoteShellUpdate>,
    shell_sink: ShellSinkSlot,

    browser_stream_tx: Mutex<Option<(u64, mpsc::Sender<String>)>>,
    next_tunnel_id: AtomicU64,
    browser_attached_count: AtomicUsize,
    event_tx: broadcast::Sender<SessionStreamEvent>,
    frame_tx: watch::Sender<Arc<RgbaFrame>>,
    monitor_frames: Mutex<HashMap<u32, watch::Sender<Arc<RgbaFrame>>>>,
    cursor_tx: watch::Sender<Option<Arc<RemoteCursorShape>>>,
    cursor_sink: CursorSinkSlot,
    audio_sink: AudioSinkSlot,
    recording_tap: RecordingTapSlot,
    active_recorder: Mutex<RecorderSlotState>,
    recording_stop_epoch: AtomicU64,
    last_recording_status: Arc<Mutex<Option<SessionRecordingStatus>>>,
    playback_audio_wanted: AtomicBool,
    transport_audio_streaming: AtomicBool,
    audio_streaming: AtomicBool,
    timeline_slot: Mutex<Option<PendingTimelineJob>>,
    timeline_notify: Arc<Notify>,
    timeline_gen: AtomicU64,
    dvr_cache: Arc<DvrSessionCache>,
    rdp_drive_activity_rev: AtomicU64,
    has_frame: AtomicBool,
    width_atomic: AtomicU32,
    height_atomic: AtomicU32,
    control_mode_atomic: AtomicU8,
    connected_atomic: AtomicBool,
    input_allowed_atomic: AtomicBool,
    relative_mouse_supported_atomic: AtomicBool,
    pen_input_supported_atomic: AtomicBool,
    precision_gesture_supported_atomic: AtomicBool,
    last_activity_ms: AtomicI64,
    active_conn_id: Arc<AtomicU64>,
    ever_connected: AtomicBool,
    reconnect_cancelled: AtomicBool,
    reconnect_gen: Arc<AtomicU64>,
    reconnect_notify: Arc<Notify>,
    reconnect_backoff_override_ms: Mutex<Option<u64>>,
    disposed: AtomicBool,
}

fn control_mode_to_u8(m: ControlMode) -> u8 {
    match m {
        ControlMode::Human => 0,
        ControlMode::Copilot => 1,
        ControlMode::Autonomous => 2,
        ControlMode::Watch => 3,
    }
}

fn control_mode_from_u8(v: u8) -> ControlMode {
    match v {
        1 => ControlMode::Copilot,
        2 => ControlMode::Autonomous,
        3 => ControlMode::Watch,
        _ => ControlMode::Human,
    }
}

const MAX_CACHED_UI_SNAPSHOTS: usize = 3;
const UI_SNAPSHOT_TTL: Duration = Duration::from_secs(120);

struct CachedUiSnapshot {
    scope: UiInspectScope,
    max_depth: u8,
    max_nodes: u16,
    result: UiInspectResult,
    captured_at: Instant,
}

/// A pre-resolved semantic action paired with its exact [`ApprovedTargetIdentity`] so `Auto` mode
/// executes in a single UIA/OCR pass while post-approval execution verifies the exact approved
/// control fail-closed without polluting `ui_snapshots`.
/// Structured error returned by freshness-checked desktop execution helpers so MCP & REST
/// callers can distinguish stale-frame rejection (`staleFrame: true`) from general action errors.
#[derive(Debug, Clone)]
pub enum ActionExecError {
    StaleFrame {
        expected_epoch: u64,
        current_epoch: u64,
        current_frame_seq: u64,
    },
    Other(String),
}

impl std::fmt::Display for ActionExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StaleFrame {
                expected_epoch,
                current_epoch,
                ..
            } => write!(
                f,
                "Desktop state changed since expectedInputEpoch ({expected_epoch} -> {current_epoch}). Call desktop_screenshot to re-ground before retrying."
            ),
            Self::Other(msg) => f.write_str(msg),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PreparedSemanticAction {
    pub action: DesktopAction,
    pub target: Option<ApprovedTargetIdentity>,
}

struct SessionMutableState {
    pub last_activity_at: String,
    pub width: u32,
    pub height: u32,
    pub connected: bool,
    pub connecting: bool,
    pub last_error: Option<String>,
    pub control_mode: ControlMode,
    pub mcp_approval_mode: McpApprovalMode,
    pub monitor_preset: MonitorPreset,
    pub host_version: Option<String>,
    pub remote_monitors: Vec<MonitorInfo>,
    pub active_monitor_index: u32,
    pub audio_supported: bool,
    pub audio_allowed: bool,
    pub audio_active: bool,
    pub audio_status_message: Option<String>,
    pub clipboard_text: String,
    /// SHA-256 hex hashes of recently sent secret-parameter clipboard payloads (never plaintext)
    /// whose remote echo must be dropped until the deadline expires.
    pub suppressed_secret_clipboard_hashes: Vec<(String, Instant)>,
    pub clipboard_image_supported: bool,
    pub clipboard_image: Option<Arc<NativeClipboardImage>>,
    pub clipboard_image_meta: Option<ClipboardImageMeta>,
    pub telemetry_supported: bool,
    pub telemetry: Option<SessionTelemetry>,
    pub ui_automation_supported: bool,
    pub ui_automation_allowed: bool,
    pub window_control_supported: bool,
    pub relative_mouse_supported: bool,
    pub pen_input_supported: bool,
    pub precision_gesture_supported: bool,
    pub annotations_supported: bool,
    pub annotations_allowed: bool,
    pub annotations_active: bool,
    pub annotations_captured_in_video: bool,
    pub support_chat_supported: bool,
    pub support_chat_allowed: bool,
    pub support_chat_messages: VecDeque<SupportChatEventPayload>,
    pub remote_shell_supported: bool,
    pub remote_shell_allowed: bool,
    pub file_browser_supported: bool,
    pub file_browser_allowed: bool,
    pub active_transport: Option<crate::types::ActiveTransportKind>,
    pub rdp_drive_enabled: bool,
    pub rdp_drive_read_only: bool,
    pub rdp_shared_dir: Option<String>,
    pub rdp_drive_activity: VecDeque<RdpDriveActivityEntry>,
    pub remote_update_supported: bool,
    pub remote_update_allowed: bool,
    pub host_install_mode: Option<HostInstallMode>,
    pub cursor_shape_supported: bool,
    pub multi_monitor_supported: bool,
    pub file_transfer_v2_supported: bool,
    pub max_chunked_file_bytes: u64,
    pub power_actions_supported: bool,
    pub power_actions_allowed: bool,
    pub host_mac_address: Option<String>,
    pub display_resize_supported: bool,
    pub display_resize_allowed: bool,
    pub headless_display: Option<HeadlessDisplayStatus>,
    pub display_mode_modified: bool,
    pub display_mode_state_seq: u64,
    pub privacy_curtain_supported: bool,
    pub privacy_curtain_allowed: bool,
    pub privacy_curtain_active: bool,
    pub privacy_curtain_local_input_locked: bool,
    pub approval_pending: Option<ApprovalPendingStatus>,
    pub video_codec_supported: bool,
    pub video_codec: Option<VideoCodecStatusPayload>,
    pub video_decoder_diag: Option<String>,
    pub token_label: Option<String>,
    pub token_role: Option<crate::types::TokenRole>,
    pub token_expires_at: Option<String>,
    pub input_allowed: bool,
    pub clipboard_allowed: bool,
    pub files_allowed: bool,
    pub subscribed_monitors: Vec<u32>,
    pub remote_update: Option<HostUpdateStatusPayload>,
    pub transfers: Vec<FileTransferProgressInfo>,
    pub fps_window_start: Instant,
    pub fps_window_frames: u32,
    pub last_frame_at: Option<Instant>,
    pub reconnect: Option<ReconnectStatus>,
    pub reconnect_attempt: u32,
    pub recorded_actions: Vec<RecordedAction>,
    pub mcp_activities: Vec<McpActivityRecord>,
    pub timeline_frames: Vec<TimelineFrame>,
    pub dvr_frame_files: HashMap<String, Arc<CachedFrameFile>>,
    pub remote_file_paths: HashMap<String, String>,
    pub last_mouse_x: i32,
    pub last_mouse_y: i32,
    pub last_timeline_capture_at: Option<Instant>,
    pub ui_snapshots: VecDeque<CachedUiSnapshot>,
    pub auto_mode_tracker: AutoModeTracker,
}

impl DesktopSession {
    pub fn new(host: HostConfig, width: Option<u32>, height: Option<u32>) -> Arc<Self> {
        let id = format!("sess-{}", random_hex(4));
        let w = width.or(host.width).unwrap_or(1280).clamp(1, MAX_DESKTOP_WIDTH);
        let h = height.or(host.height).unwrap_or(720).clamp(1, MAX_DESKTOP_HEIGHT);
        let monitor_preset = host.monitor_preset.unwrap_or(MonitorPreset::Primary);
        let now = Utc::now().to_rfc3339();

        let (event_tx, _) = broadcast::channel(512);

        let is_sandbox = host.protocol == HostProtocol::Sandbox;
        let sandbox = if is_sandbox {
            let mut sb = SandboxDesktopSession::new(w, h);
            // Only encode & emit wire PNGs when a browser /ws/stream tunnel is attached
            sb.set_wire_stream_enabled(false);
            Some(Arc::new(Mutex::new(sb)))
        } else {
            None
        };

        let initial_frame = if let Some(ref sb) = sandbox {
            sb.lock().unwrap().latest_rgba_frame()
        } else {
            // Lightweight 1x1 placeholder until the first real remote frame arrives (saves 16-66 MB per session)
            Arc::new(RgbaFrame {
                width: 1,
                height: 1,
                data: Arc::new(vec![0, 0, 0, 255]),
                seq: 0,
            })
        };
        let (frame_tx, _) = watch::channel(initial_frame);
        let (cursor_tx, _) = watch::channel::<Option<Arc<RemoteCursorShape>>>(None);
        let cursor_sink = CursorSinkSlot::new(cursor_tx.clone());
        let (shell_events_tx, _) = broadcast::channel(1024);
        let shell_sink = ShellSinkSlot::new(shell_events_tx.clone());

        let dvr_cache = Arc::new(DvrSessionCache::new(id.clone()));
        let session = Arc::new(Self {
            id,
            host: host.clone(),
            created_at: now.clone(),
            state: Mutex::new(SessionMutableState {
                last_activity_at: now,
                width: w,
                height: h,
                connected: is_sandbox,
                connecting: !is_sandbox,
                last_error: None,
                control_mode: ControlMode::Human,
                mcp_approval_mode: McpApprovalMode::Auto,
                monitor_preset,
                host_version: None,
                remote_monitors: Vec::new(),
                active_monitor_index: 0,
                audio_supported: false,
                audio_allowed: false,
                audio_active: false,
                audio_status_message: None,
                clipboard_text: String::new(),
                suppressed_secret_clipboard_hashes: Vec::new(),
                clipboard_image_supported: false,
                clipboard_image: None,
                clipboard_image_meta: None,
                telemetry_supported: false,
                telemetry: None,
                ui_automation_supported: is_sandbox,
                ui_automation_allowed: is_sandbox,
                window_control_supported: is_sandbox,
                relative_mouse_supported: false,
                pen_input_supported: false,
                precision_gesture_supported: false,
                annotations_supported: false,
                annotations_allowed: false,
                annotations_active: false,
                annotations_captured_in_video: false,
                support_chat_supported: false,
                support_chat_allowed: false,
                support_chat_messages: VecDeque::new(),
                remote_shell_supported: false,
                remote_shell_allowed: false,
                file_browser_supported: false,
                file_browser_allowed: false,
                active_transport: None,
                rdp_drive_enabled: false,
                rdp_drive_read_only: false,
                rdp_shared_dir: None,
                rdp_drive_activity: VecDeque::new(),
                remote_update_supported: false,
                remote_update_allowed: false,
                host_install_mode: None,
                cursor_shape_supported: false,
                multi_monitor_supported: false,
                file_transfer_v2_supported: false,
                max_chunked_file_bytes: 0,
                power_actions_supported: false,
                power_actions_allowed: false,
                host_mac_address: None,
                display_resize_supported: false,
                display_resize_allowed: false,
                headless_display: None,
                display_mode_modified: false,
                display_mode_state_seq: 0,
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
                subscribed_monitors: Vec::new(),
                remote_update: None,
                transfers: Vec::new(),
                fps_window_start: Instant::now(),
                fps_window_frames: 0,
                last_frame_at: None,
                reconnect: None,
                reconnect_attempt: 0,
                recorded_actions: Vec::new(),
                mcp_activities: Vec::new(),
                timeline_frames: Vec::new(),
                dvr_frame_files: HashMap::new(),
                remote_file_paths: HashMap::new(),
                last_mouse_x: 0,
                last_mouse_y: 0,
                last_timeline_capture_at: None,
                ui_snapshots: VecDeque::new(),
                auto_mode_tracker: AutoModeTracker::default(),
            }),
            sandbox,
            transport_handle: Arc::new(Mutex::new(None)),
            coop: Arc::new(SessionCoopState::new()),
            pending_screenshots: Mutex::new(HashMap::new()),
            pending_mcp_approvals: Mutex::new(HashMap::new()),
            next_transfer_id: AtomicU64::new(1),
            transfer_cancels: Mutex::new(HashMap::new()),
            transfer_slot_notify: Arc::new(Notify::new()),
            resumable_transfers: Mutex::new(HashMap::new()),
            batch_cancels: Mutex::new(HashMap::new()),
            next_shell_id: AtomicU32::new(1),
            shell_events_tx,
            shell_sink,
            browser_stream_tx: Mutex::new(None),
            next_tunnel_id: AtomicU64::new(0),
            browser_attached_count: AtomicUsize::new(0),
            event_tx,
            frame_tx,
            monitor_frames: Mutex::new(HashMap::new()),
            cursor_tx,
            cursor_sink,
            audio_sink: AudioSinkSlot::new(),
            recording_tap: RecordingTapSlot::new(),
            active_recorder: Mutex::new(RecorderSlotState::Idle),
            recording_stop_epoch: AtomicU64::new(0),
            last_recording_status: Arc::new(Mutex::new(None)),
            playback_audio_wanted: AtomicBool::new(false),
            transport_audio_streaming: AtomicBool::new(false),
            audio_streaming: AtomicBool::new(false),
            timeline_slot: Mutex::new(None),
            timeline_notify: Arc::new(Notify::new()),
            timeline_gen: AtomicU64::new(0),
            dvr_cache,
            rdp_drive_activity_rev: AtomicU64::new(0),
            has_frame: AtomicBool::new(is_sandbox),
            width_atomic: AtomicU32::new(w),
            height_atomic: AtomicU32::new(h),
            control_mode_atomic: AtomicU8::new(control_mode_to_u8(ControlMode::Human)),
            connected_atomic: AtomicBool::new(is_sandbox),
            input_allowed_atomic: AtomicBool::new(true),
            relative_mouse_supported_atomic: AtomicBool::new(false),
            pen_input_supported_atomic: AtomicBool::new(false),
            precision_gesture_supported_atomic: AtomicBool::new(false),
            last_activity_ms: AtomicI64::new(Utc::now().timestamp_millis()),
            active_conn_id: Arc::new(AtomicU64::new(0)),
            ever_connected: AtomicBool::new(is_sandbox),
            reconnect_cancelled: AtomicBool::new(false),
            reconnect_gen: Arc::new(AtomicU64::new(0)),
            reconnect_notify: Arc::new(Notify::new()),
            reconnect_backoff_override_ms: Mutex::new(None),
            disposed: AtomicBool::new(false),
        });

        session.start_keepalive_loop();
        session.start_timeline_worker();
        if is_sandbox {
            session.wire_sandbox_events();
        } else {
            session.ensure_remote_connection();
        }

        session
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<SessionStreamEvent> {
        self.event_tx.subscribe()
    }

    pub fn subscribe_frames(&self) -> watch::Receiver<Arc<RgbaFrame>> {
        self.frame_tx.subscribe()
    }

    pub fn is_disposed(&self) -> bool {
        self.disposed.load(Ordering::Acquire)
    }

    pub fn coop(&self) -> &Arc<SessionCoopState> {
        &self.coop
    }

    pub fn input_epoch(&self) -> u64 {
        self.coop.input_epoch()
    }

    pub fn latest_frame_seq(&self) -> u64 {
        self.frame_tx.borrow().seq
    }

    /// Runs the bounded post-action frame-settle barrier inside an acquired `input_lease` so the
    /// next queued agent observes the newly rendered frame (`RgbaFrame.seq > pre_seq`). Returns
    /// immediately (0 ms) when the session has no active framebuffer yet (`has_frame == false`).
    pub async fn wait_for_post_action_frame_settle(
        &self,
        pre_seq: u64,
        frame_rx: &mut watch::Receiver<Arc<RgbaFrame>>,
        abort_rx: Option<watch::Receiver<bool>>,
    ) -> u64 {
        if !self.has_frame.load(Ordering::Acquire) {
            return pre_seq;
        }
        post_action_frame_settle(
            frame_rx,
            pre_seq,
            Duration::from_millis(POST_ACTION_FRAME_SETTLE_MS),
            abort_rx,
        )
        .await
    }

    pub fn lease_broadcast_fn(&self) -> LeaseBroadcastFn {
        let tx = self.event_tx.clone();
        let session_id = self.id.clone();
        Arc::new(move |lease| {
            let _ = tx.send(SessionStreamEvent::AgentLeaseUpdate {
                session_id: session_id.clone(),
                lease,
            });
        })
    }

    /// Atomically enters ref-counted `ControlMode::Autonomous` under `self.state` (zero
    /// cross-lock TOCTOU between reading `control_mode`, incrementing refcount, and switching).
    pub fn enter_autonomous_control_mode(&self) {
        let info_opt = {
            let mut st = self.state.lock().unwrap();
            let cur_mode = st.control_mode;
            if st.auto_mode_tracker.acquire(cur_mode) {
                st.control_mode = ControlMode::Autonomous;
                self.control_mode_atomic
                    .store(control_mode_to_u8(ControlMode::Autonomous), Ordering::Release);
                Some(self.build_session_info_locked(&st))
            } else {
                None
            }
        };
        if let Some(info) = info_opt {
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: Box::new(info),
            });
        }
    }

    /// Atomically leaves ref-counted `ControlMode::Autonomous` under `self.state`, restoring the
    /// operator's prior mode ONLY when the last autonomous run exits and the session is still in
    /// `ControlMode::Autonomous`.
    pub fn leave_autonomous_control_mode(&self) {
        let info_opt = {
            let mut st = self.state.lock().unwrap();
            let cur_mode = st.control_mode;
            if let Some(prev) = st.auto_mode_tracker.release(cur_mode) {
                st.control_mode = prev;
                self.control_mode_atomic
                    .store(control_mode_to_u8(prev), Ordering::Release);
                Some(self.build_session_info_locked(&st))
            } else {
                None
            }
        };
        if let Some(info) = info_opt {
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: Box::new(info),
            });
        }
    }

    const MODIFIER_KEYSYMS: [u32; 9] = [
        keysym::SHIFT,
        keysym::SHIFT_RIGHT,
        keysym::CTRL,
        keysym::CTRL_RIGHT,
        keysym::ALT,
        keysym::ALT_RIGHT,
        keysym::ALT_GR,
        keysym::WIN,
        keysym::SUPER_RIGHT,
    ];

    /// Sends key-up events for all standard modifier keys (including AltGr) so an interrupted or
    /// failed keyboard action never leaves modifiers stuck down for peers or the human operator.
    pub fn release_modifier_keys_to_target(&self) {
        for ks in Self::MODIFIER_KEYSYMS {
            self.send_key_to_target(ks, false);
        }
    }

    /// Returns a standalone `'static` modifier-release closure safe to install on
    /// `InputLeaseGuard::set_modifier_cleanup(...)` without capturing `Arc<DesktopSession>`.
    pub fn modifier_cleanup_fn(&self) -> impl FnOnce() + Send + 'static {
        let sandbox = self.sandbox.clone();
        let transport_handle = self.transport_handle.clone();
        move || {
            if let Some(ref sb) = sandbox {
                if let Ok(mut guard) = sb.lock() {
                    for ks in Self::MODIFIER_KEYSYMS {
                        guard.receive_from_client(&encode_instruction_owned(
                            "key",
                            [ks.to_string(), "0".to_string()],
                        ));
                    }
                }
            } else if let Some((_, handle)) = transport_handle
                .lock()
                .ok()
                .and_then(|th| th.clone())
            {
                for ks in Self::MODIFIER_KEYSYMS {
                    handle.send_key(ks, false);
                }
            }
        }
    }

    /// Returns `(connected, connecting, last_error)` atomically from session state.
    pub fn connection_status(&self) -> (bool, bool, Option<String>) {
        let st = self.state.lock().unwrap();
        (st.connected, st.connecting, st.last_error.clone())
    }

    /// Returns `(SessionInfo, connecting, last_error)` under a single `state` lock to prevent
    /// torn snapshots during initial connection transitions.
    pub fn info_with_connection_status(&self) -> (SessionInfo, bool, Option<String>) {
        let st = self.state.lock().unwrap();
        (
            self.build_session_info_locked(&st),
            st.connecting,
            st.last_error.clone(),
        )
    }

    /// Subscribes to live 60 FPS frames for a specific remote `monitor_index`.
    /// Secondary monitor channels are created lazily and pruned immediately upon unsubscribe.
    pub fn subscribe_monitor_frames(&self, monitor_index: u32) -> watch::Receiver<Arc<RgbaFrame>> {
        let active_mon = self.state.lock().unwrap().active_monitor_index;
        let mut map = self.monitor_frames.lock().unwrap();
        if let Some(tx) = map.get(&monitor_index) {
            return tx.subscribe();
        }
        let seed = if monitor_index == active_mon {
            self.frame_tx.borrow().clone()
        } else {
            Arc::new(RgbaFrame {
                width: 1,
                height: 1,
                data: Arc::new(vec![0, 0, 0, 255]),
                seq: 0,
            })
        };
        let (tx, rx) = watch::channel(seed);
        map.insert(monitor_index, tx);
        rx
    }

    /// Sets the simultaneous multi-monitor subscription list (`0x2B SubscribeMonitors`) for this
    /// session (deduplicated and capped at `MAX_SUBSCRIBED_MONITORS = 4`). Drops unreferenced
    /// secondary monitor watch channels immediately and resets still-watched unsubscribed senders
    /// to a 1×1 placeholder so multi-MB RGBA buffers are freed without killing mounted UI watchers.
    pub fn set_subscribed_monitors(&self, monitors: Vec<u32>) {
        use crate::desktop::native_proto::SubscribeMonitorsPayload;
        let clean = SubscribeMonitorsPayload::new(monitors).monitors;
        let (should_send, info_opt) = {
            let mut st = self.state.lock().unwrap();
            let changed = st.subscribed_monitors != clean;
            if changed {
                st.subscribed_monitors = clean.clone();
            }
            let should_send = changed && st.multi_monitor_supported && st.connected;
            let info_opt = changed.then(|| self.build_session_info_locked(&st));
            (should_send, info_opt)
        };
        {
            let mut map = self.monitor_frames.lock().unwrap();
            map.retain(|idx, tx| {
                if clean.contains(idx) {
                    true
                } else if tx.receiver_count() > 0 {
                    // Release multi-MB RGBA buffer immediately while keeping active `watch::Receiver`s alive.
                    tx.send_replace(Arc::new(RgbaFrame {
                        width: 1,
                        height: 1,
                        data: Arc::new(vec![0, 0, 0, 255]),
                        seq: 0,
                    }));
                    true
                } else {
                    false
                }
            });
        }
        if should_send {
            let handle_opt = self.transport_handle.lock().unwrap().clone();
            if let Some((_, handle)) = handle_opt {
                handle.subscribe_monitors(clean);
            }
        }
        if let Some(info) = info_opt {
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: Box::new(info),
            });
        }
    }

    pub fn subscribe_cursor(&self) -> watch::Receiver<Option<Arc<RemoteCursorShape>>> {
        self.cursor_tx.subscribe()
    }

    pub fn latest_cursor_shape(&self) -> Option<Arc<RemoteCursorShape>> {
        self.cursor_tx.borrow().clone()
    }

    /// Wait-free read of the latest rendered RGBA frame (never stalls GPUI behind `framebuffer.lock()`!).
    pub fn latest_rgba_frame(&self) -> Arc<RgbaFrame> {
        self.frame_tx.borrow().clone()
    }

    fn build_session_info_locked(&self, st: &SessionMutableState) -> SessionInfo {
        let fb_ready = self.has_frame.load(Ordering::Acquire);
        let last_ms = self.last_activity_ms.load(Ordering::Relaxed);
        let last_activity_at = chrono::DateTime::from_timestamp_millis(last_ms)
            .map(|dt| dt.to_rfc3339())
            .unwrap_or_else(|| st.last_activity_at.clone());
        SessionInfo {
            id: self.id.clone(),
            host_id: self.host.id.clone(),
            host_name: self.host.name.clone(),
            host_version: st.host_version.clone(),
            protocol: self.host.protocol,
            width: st.width,
            height: st.height,
            connected: st.connected,
            browser_attached: self.browser_attached_count.load(Ordering::Relaxed) > 0,
            headless_ready: self.sandbox.is_some() || fb_ready,
            control_mode: st.control_mode,
            mcp_approval_mode: st.mcp_approval_mode,
            monitor_preset: st.monitor_preset,
            remote_monitors: st.remote_monitors.clone(),
            active_monitor_index: st.active_monitor_index,
            audio_supported: st.audio_supported,
            audio_allowed: st.audio_allowed,
            audio_active: st.audio_active,
            audio_streaming: self.audio_streaming.load(Ordering::Relaxed),
            audio_status_message: st.audio_status_message.clone(),
            clipboard_image_supported: st.clipboard_image_supported,
            clipboard_image: st.clipboard_image_meta.clone(),
            telemetry_supported: st.telemetry_supported,
            telemetry: st.telemetry,
            ui_automation_supported: st.ui_automation_supported,
            ui_automation_allowed: st.ui_automation_allowed,
            window_control_supported: st.window_control_supported,
            relative_mouse_supported: st.relative_mouse_supported,
            pen_input_supported: st.pen_input_supported,
            precision_gesture_supported: st.precision_gesture_supported,
            remote_update_supported: st.remote_update_supported,
            remote_update_allowed: st.remote_update_allowed,
            host_install_mode: st.host_install_mode,
            cursor_shape_supported: st.cursor_shape_supported,
            multi_monitor_supported: st.multi_monitor_supported,
            file_transfer_v2_supported: st.file_transfer_v2_supported,
            max_chunked_file_bytes: st.max_chunked_file_bytes,
            power_actions_supported: st.power_actions_supported,
            power_actions_allowed: st.power_actions_allowed,
            host_mac_address: st.host_mac_address.clone(),
            display_resize_supported: st.display_resize_supported,
            display_resize_allowed: st.display_resize_allowed,
            headless_display: st.headless_display.clone(),
            display_mode_modified: st.display_mode_modified,
            privacy_curtain_supported: st.privacy_curtain_supported,
            privacy_curtain_allowed: st.privacy_curtain_allowed,
            privacy_curtain_active: st.privacy_curtain_active,
            privacy_curtain_local_input_locked: st.privacy_curtain_local_input_locked,
            approval_pending: st.approval_pending.clone(),
            video_codec_supported: st.video_codec_supported,
            video_codec: st.video_codec.clone(),
            video_decoder_diag: st.video_decoder_diag.clone(),
            subscribed_monitors: st.subscribed_monitors.clone(),
            remote_update: st.remote_update.clone().map(Box::new),
            reconnect: st.reconnect.clone(),
            token_label: st.token_label.clone(),
            token_role: st.token_role,
            token_expires_at: st.token_expires_at.clone(),
            input_allowed: st.input_allowed,
            clipboard_allowed: st.clipboard_allowed,
            files_allowed: st.files_allowed,
            ssh_jump_via: crate::desktop::ssh_tunnel::format_ssh_jump_via(&self.host),
            video_recording: self
                .last_recording_status
                .lock()
                .ok()
                .and_then(|g| g.clone()),
            annotations_supported: st.annotations_supported,
            annotations_allowed: st.annotations_allowed,
            annotations_active: st.annotations_active,
            annotations_captured_in_video: st.annotations_captured_in_video,
            support_chat_supported: st.support_chat_supported,
            support_chat_allowed: st.support_chat_allowed,
            support_chat_count: st.support_chat_messages.len(),
            support_chat_last_id: st
                .support_chat_messages
                .iter()
                .rev()
                .find(|m| m.id != 0)
                .map(|m| m.id)
                .unwrap_or(0),
            remote_shell_supported: st.remote_shell_supported,
            remote_shell_allowed: st.remote_shell_allowed,
            file_browser_supported: st.file_browser_supported,
            file_browser_allowed: st.file_browser_allowed,
            active_transport: st.active_transport,
            rdp_drive_enabled: st.rdp_drive_enabled,
            rdp_drive_read_only: st.rdp_drive_read_only,
            rdp_shared_dir: st.rdp_shared_dir.clone(),
            created_at: self.created_at.clone(),
            last_activity_at,
            clipboard_text: st.clipboard_text.clone(),
            recorded_action_count: st.recorded_actions.len(),
            timeline_count: st.timeline_frames.len(),
        }
    }

    fn try_get_info(&self) -> Result<SessionInfo, ()> {
        let st = self.state.lock().map_err(|_| ())?;
        Ok(self.build_session_info_locked(&st))
    }

    pub fn broadcast_coop_board_update(&self) {
        self.broadcast_event(SessionStreamEvent::CoopBoardUpdate {
            session_id: self.id.clone(),
            board: self.coop.board_snapshot(),
        });
    }

    /// Lists visible top-level windows on this remote session (Windows Sandbox or Versyx Native
    /// Host `v0.1.24+`). Returns an informative error on legacy hosts / RDP / VNC.
    pub async fn list_remote_windows(&self) -> Result<Vec<RemoteWindowInfo>, String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is disposed.".into());
        }
        if let Some(ref sb) = self.sandbox {
            let guard = sb.lock().unwrap_or_else(|e| e.into_inner());
            return Ok(guard.list_windows());
        }
        let native_handle = {
            let th = self.transport_handle.lock().unwrap();
            match th.as_ref().map(|(_, h)| h) {
                Some(TransportHandle::Native(h)) => Some((**h).clone()),
                _ => None,
            }
        };
        let Some(handle) = native_handle else {
            return Err(
                "Remote window listing requires Windows Sandbox or a connected Versyx Native v0.1.24+ host."
                    .into(),
            );
        };
        let resp = handle
            .request_window_control(
                WindowControlRequestPayload {
                    request_id: 0,
                    action: WindowControlAction::List,
                },
                Duration::from_millis(3_500),
            )
            .await?;
        if !resp.ok {
            return Err(resp
                .error
                .unwrap_or_else(|| "Remote host rejected window listing request.".into()));
        }
        Ok(resp.windows)
    }

    /// Restores and brings a remote top-level window (`hwnd`) to the foreground. Callers MUST
    /// already hold this session's Cooperative Input Lease (or be human-initiated).
    pub async fn focus_remote_window_under_lease(
        &self,
        hwnd: u64,
    ) -> Result<RemoteWindowInfo, String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is disposed.".into());
        }
        if hwnd == 0 {
            return Err("Window focus requires a non-zero hwnd.".into());
        }
        let input_allowed = self.state.lock().unwrap().input_allowed;
        if !input_allowed {
            return Err("Focusing windows is not permitted for this read-only access token.".into());
        }
        if let Some(ref sb) = self.sandbox {
            let mut guard = sb.lock().unwrap_or_else(|e| e.into_inner());
            return guard.focus_window_by_hwnd(hwnd);
        }
        let native_handle = {
            let th = self.transport_handle.lock().unwrap();
            match th.as_ref().map(|(_, h)| h) {
                Some(TransportHandle::Native(h)) => Some((**h).clone()),
                _ => None,
            }
        };
        let Some(handle) = native_handle else {
            return Err(
                "Remote window focus requires Windows Sandbox or a connected Versyx Native v0.1.24+ host."
                    .into(),
            );
        };
        let resp = handle
            .request_window_control(
                WindowControlRequestPayload {
                    request_id: 0,
                    action: WindowControlAction::Focus { hwnd },
                },
                Duration::from_millis(3_500),
            )
            .await?;
        if !resp.ok {
            return Err(resp
                .error
                .unwrap_or_else(|| "Remote host rejected window focus request.".into()));
        }
        let (dw, dh) = self.dimensions();
        let win = resp.windows.into_iter().next().unwrap_or(RemoteWindowInfo {
            hwnd: resp.focused_hwnd.unwrap_or(hwnd),
            title: format!("Window #{hwnd}"),
            process_name: None,
            rect: ScreenRegion {
                x: 0,
                y: 0,
                width: dw.max(1),
                height: dh.max(1),
            },
            focused: true,
            minimized: false,
        });
        if !win.focused || win.minimized {
            return Err(format!(
                "Remote host did not bring target window \"{}\" (hwnd {}) to the foreground.",
                win.title, win.hwnd
            ));
        }
        Ok(win)
    }

    /// Cooperative freshness-checked wrapper for focusing a remote window (`desktop_focus_window`):
    /// acquires FIFO `input_lease` (for non-human sources), atomically checks `expected_input_epoch`,
    /// focuses `hwnd`, bumps `input_epoch`, records peer action on the coordination board, and
    /// runs the bounded post-action frame-settle barrier inside the lease.
    pub async fn focus_remote_window_with_coop(
        &self,
        hwnd: u64,
        source: ActionSource,
        expected_input_epoch: Option<u64>,
        cursor_tag: Option<LeaseCursorTag>,
    ) -> Result<(RemoteWindowInfo, u64), ActionExecError> {
        if hwnd == 0 {
            return Err(ActionExecError::Other(
                "Window focus requires a non-zero hwnd.".into(),
            ));
        }
        let lease_guard = if source != ActionSource::Human {
            let summary = format!("Focus window #{hwnd}");
            let req = if let Some(ref tag) = cursor_tag {
                LeaseAcquireRequest::for_agent(
                    &tag.run_id,
                    &tag.agent_label,
                    &tag.agent_color,
                    summary,
                )
            } else {
                let source_label = match source {
                    ActionSource::Mcp => "MCP",
                    ActionSource::Agent => "Agent",
                    ActionSource::Api => "API",
                    ActionSource::Human => "Human",
                };
                LeaseAcquireRequest::for_source(
                    format!("src-{source_label}"),
                    source_label,
                    summary,
                )
            };
            let g = self
                .coop
                .acquire_lease(req, None, Some(self.lease_broadcast_fn()))
                .await
                .map_err(ActionExecError::Other)?;
            Some(g)
        } else {
            None
        };

        if let Some(expected) = expected_input_epoch {
            let current_epoch = self.coop.input_epoch();
            if current_epoch != expected {
                drop(lease_guard);
                return Err(ActionExecError::StaleFrame {
                    expected_epoch: expected,
                    current_epoch,
                    current_frame_seq: self.latest_frame_seq(),
                });
            }
        }

        let mut settle_rx = self.subscribe_frames();
        let pre_seq = settle_rx.borrow_and_update().seq;
        let win = match self.focus_remote_window_under_lease(hwnd).await {
            Ok(w) => w,
            Err(e) => {
                drop(lease_guard);
                return Err(ActionExecError::Other(e));
            }
        };
        let now_ms = Utc::now().timestamp_millis();
        self.last_activity_ms.store(now_ms, Ordering::Relaxed);
        let new_epoch = if source == ActionSource::Human {
            self.coop.record_human_input();
            self.coop.input_epoch()
        } else {
            self.coop.bump_input_epoch()
        };
        let focus_label = if win.title.is_empty() {
            format!("Focus window #{}", win.hwnd)
        } else {
            format!("Focus window \"{}\"", win.title)
        };
        self.broadcast_event(SessionStreamEvent::AgentHud {
            text: focus_label.clone(),
            kind: "info".into(),
            timestamp: now_ms,
        });
        let record = RecordedAction {
            id: format!("act-{}", random_hex(4)),
            timestamp: Utc::now().to_rfc3339(),
            source,
            action: DesktopAction::FocusWindow {
                hwnd: win.hwnd,
                title: (!win.title.is_empty()).then(|| win.title.clone()),
            },
            label: focus_label.clone(),
        };
        {
            let mut st = self.state.lock().unwrap();
            st.last_activity_at = record.timestamp.clone();
            st.recorded_actions.push(record.clone());
            if st.recorded_actions.len() > 500 {
                let drain = st.recorded_actions.len() - 500;
                st.recorded_actions.drain(0..drain);
            }
        }
        self.broadcast_event(SessionStreamEvent::RecordedAction { record });
        if source != ActionSource::Human {
            let author = cursor_tag
                .as_ref()
                .map(|t| t.agent_label.as_str())
                .unwrap_or(match source {
                    ActionSource::Mcp => "MCP",
                    ActionSource::Agent => "Agent",
                    ActionSource::Api => "API",
                    ActionSource::Human => "Human",
                });
            self.coop.record_peer_action(author, &focus_label, false);
            self.broadcast_coop_board_update();
        }
        if lease_guard.is_some() {
            self.wait_for_post_action_frame_settle(pre_seq, &mut settle_rx, None)
                .await;
        }
        drop(lease_guard);
        Ok((win, new_epoch))
    }

    pub fn get_info(&self) -> SessionInfo {
        let st = self.state.lock().unwrap();
        self.build_session_info_locked(&st)
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (
            self.width_atomic.load(Ordering::Relaxed).max(1),
            self.height_atomic.load(Ordering::Relaxed).max(1),
        )
    }

    pub fn is_sandbox(&self) -> bool {
        self.sandbox.is_some()
    }

    pub fn ui_automation_ready(&self) -> bool {
        let st = self.state.lock().unwrap();
        st.connected && st.ui_automation_supported && st.ui_automation_allowed
    }

    fn sync_ui_automation_allowed(&self, conn_id: u64, allowed: bool) {
        let changed = {
            let mut st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || self.active_conn_id.load(Ordering::SeqCst) != conn_id
                || !st.connected
                || !st.ui_automation_supported
            {
                None
            } else if st.ui_automation_allowed != allowed {
                st.ui_automation_allowed = allowed;
                Some(self.build_session_info_locked(&st))
            } else {
                None
            }
        };
        if let Some(session) = changed {
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: Box::new(session),
            });
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.state.lock().unwrap().last_error.clone()
    }

    pub fn is_connecting(&self) -> bool {
        self.state.lock().unwrap().connecting
    }

    pub fn reconnect(self: &Arc<Self>) {
        self.initiate_connection_attempt(None);
    }

    /// Cancels any active exponential-backoff auto-reconnect timer (and any in-flight reconnect
    /// attempt if disconnected), returning the session to manual disconnected state.
    pub fn cancel_auto_reconnect(&self) {
        let cancel_transition = {
            let mut st = self.state.lock().unwrap();
            if st.connected {
                // Already connected: never poison `reconnect_cancelled` or kill the live transport.
                st.reconnect = None;
                st.reconnect_attempt = 0;
                None
            } else {
                self.reconnect_cancelled.store(true, Ordering::SeqCst);
                self.reconnect_gen.fetch_add(1, Ordering::SeqCst);
                let cancel_conn_id = self.active_conn_id.fetch_add(1, Ordering::SeqCst) + 1;
                st.reconnect = None;
                st.reconnect_attempt = 0;
                st.connecting = false;
                st.remote_update = None;
                st.approval_pending = None;
                Some((cancel_conn_id, self.build_session_info_locked(&st)))
            }
        };
        let Some((cancel_conn_id, info)) = cancel_transition else {
            return;
        };
        self.cursor_tx.send_replace(None);
        self.reconnect_notify.notify_waiters();
        let prev = {
            let mut th = self.transport_handle.lock().unwrap();
            if th.as_ref().is_some_and(|(id, _)| *id < cancel_conn_id) {
                th.take()
            } else {
                None
            }
        };
        if let Some((_, handle)) = prev {
            handle.close();
        }
        self.broadcast_event(SessionStreamEvent::SessionUpdate { session: Box::new(info) });
    }

    /// Overrides backoff delay for deterministic integration tests (clamped `>= 10 ms`).
    #[doc(hidden)]
    pub fn set_reconnect_backoff_override_ms(&self, ms: Option<u64>) {
        *self.reconnect_backoff_override_ms.lock().unwrap() = ms.map(|v| v.max(10));
    }

    fn next_reconnect_delay_ms(&self, attempt: u32) -> u64 {
        if let Some(ms) = *self.reconnect_backoff_override_ms.lock().unwrap() {
            return ms;
        }
        let jitter = (rand::rng().next_u32() as f64) / (u32::MAX as f64);
        compute_reconnect_backoff_ms(attempt, jitter)
    }

    fn initiate_connection_attempt(self: &Arc<Self>, expected_auto_gen: Option<u64>) {
        if self.disposed.load(Ordering::Acquire) {
            return;
        }
        if self.sandbox.is_some() {
            let info = {
                let mut st = self.state.lock().unwrap();
                st.connected = true;
                st.connecting = false;
                st.last_error = None;
                st.reconnect = None;
                st.reconnect_attempt = 0;
                self.build_session_info_locked(&st)
            };
            if let Some(ref sb) = self.sandbox {
                sb.lock().unwrap().start();
            }
            self.broadcast_event(SessionStreamEvent::SessionUpdate { session: Box::new(info) });
            return;
        }
        let is_auto = expected_auto_gen.is_some();
        let (conn_id, info, cleared_chat, was_connected) = {
            let mut st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire) {
                return;
            }
            if let Some(expected_gen) = expected_auto_gen {
                if self.reconnect_cancelled.load(Ordering::Acquire)
                    || self.reconnect_gen.load(Ordering::SeqCst) != expected_gen
                    || st.connected
                {
                    return;
                }
            } else {
                self.reconnect_cancelled.store(false, Ordering::SeqCst);
                self.reconnect_gen.fetch_add(1, Ordering::SeqCst);
            }
            // Invalidate the previous connection ID under `state.lock()` BEFORE resetting state
            // so no late Ready/Error/Closed/Frame from the old transport can race past this point.
            let was_connected = st.connected;
            let conn_id = self.active_conn_id.fetch_add(1, Ordering::SeqCst) + 1;
            self.has_frame.store(false, Ordering::SeqCst);
            self.connected_atomic.store(false, Ordering::Release);
            self.input_allowed_atomic.store(true, Ordering::Release);
            self.relative_mouse_supported_atomic
                .store(false, Ordering::Release);
            self.pen_input_supported_atomic
                .store(false, Ordering::Release);
            self.precision_gesture_supported_atomic
                .store(false, Ordering::Release);
            st.connected = false;
            st.connecting = true;
            if !is_auto {
                st.last_error = None;
                st.reconnect = None;
                st.reconnect_attempt = 0;
            }
            st.host_version = None;
            st.audio_supported = false;
            st.audio_allowed = false;
            st.audio_active = false;
            st.audio_status_message = None;
            st.clipboard_image_supported = false;
            st.telemetry_supported = false;
            st.telemetry = None;
            st.ui_automation_supported = false;
            st.ui_automation_allowed = false;
            st.window_control_supported = false;
            st.relative_mouse_supported = false;
            st.pen_input_supported = false;
            st.precision_gesture_supported = false;
            st.annotations_supported = false;
            st.annotations_allowed = false;
            st.annotations_active = false;
            st.annotations_captured_in_video = false;
            st.support_chat_supported = false;
            st.support_chat_allowed = false;
            let cleared_chat = !st.support_chat_messages.is_empty();
            st.support_chat_messages.clear();
            st.remote_shell_supported = false;
            st.remote_shell_allowed = false;
            st.file_browser_supported = false;
            st.file_browser_allowed = false;
            st.active_transport = None;
            st.rdp_drive_enabled = false;
            st.rdp_drive_read_only = false;
            st.rdp_shared_dir = None;
            self.clear_rdp_drive_activity_locked(&mut st);
            st.remote_update_supported = false;
            st.remote_update_allowed = false;
            st.host_install_mode = None;
            st.cursor_shape_supported = false;
            st.multi_monitor_supported = false;
            st.file_transfer_v2_supported = false;
            st.max_chunked_file_bytes = 0;
            st.power_actions_supported = false;
            st.power_actions_allowed = false;
            st.host_mac_address = None;
            st.display_resize_supported = false;
            st.display_resize_allowed = false;
            st.headless_display = None;
            st.display_mode_modified = false;
            st.display_mode_state_seq = 0;
            st.privacy_curtain_supported = false;
            st.privacy_curtain_allowed = false;
            st.privacy_curtain_active = false;
            st.privacy_curtain_local_input_locked = false;
            st.approval_pending = None;
            st.video_codec_supported = false;
            st.video_codec = None;
            st.video_decoder_diag = None;
            st.token_label = None;
            st.token_role = None;
            st.token_expires_at = None;
            st.input_allowed = true;
            st.clipboard_allowed = true;
            st.files_allowed = true;
            self.cursor_tx.send_replace(None);
            if !is_auto
                || !st
                    .remote_update
                    .as_ref()
                    .is_some_and(|u| matches!(u.phase, HostUpdatePhase::Installing | HostUpdatePhase::Restarting))
            {
                st.remote_update = None;
            }
            st.fps_window_start = Instant::now();
            st.fps_window_frames = 0;
            st.last_frame_at = None;
            (conn_id, self.build_session_info_locked(&st), cleared_chat, was_connected)
        };
        if !is_auto {
            self.reconnect_notify.notify_waiters();
        }
        if was_connected {
            let _ = self.shell_events_tx.send(RemoteShellUpdate::SessionDisconnected {
                reason: "Reconnecting remote session.".into(),
            });
        }
        // Finalize any active recording strictly AFTER invalidating `active_conn_id` and clearing
        // `connected_atomic` (and BEFORE opening the replacement transport) so a concurrent
        // `start_video_recording()` can never race across connections and mix frames.
        self.finalize_video_recording_async();
        if cleared_chat {
            self.broadcast_event(SessionStreamEvent::SupportChatCleared);
        }
        self.broadcast_event(SessionStreamEvent::SessionUpdate { session: Box::new(info) });
        self.start_remote_transport(conn_id);
    }

    fn handle_transport_closed(self: &Arc<Self>, conn_id: u64) {
        if self.disposed.load(Ordering::Acquire)
            || self.active_conn_id.load(Ordering::SeqCst) != conn_id
        {
            return;
        }
        {
            let mut th = self.transport_handle.lock().unwrap();
            if th.as_ref().is_some_and(|(id, _)| *id == conn_id) {
                *th = None;
            }
        }

        let Some((info, schedule, cleared_chat)) = ({
            let mut st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || self.active_conn_id.load(Ordering::SeqCst) != conn_id
            {
                None
            } else {
                self.connected_atomic.store(false, Ordering::Release);
                self.input_allowed_atomic.store(true, Ordering::Release);
                self.relative_mouse_supported_atomic
                    .store(false, Ordering::Release);
                self.pen_input_supported_atomic
                    .store(false, Ordering::Release);
                self.precision_gesture_supported_atomic
                    .store(false, Ordering::Release);
                st.connected = false;
                st.connecting = false;
                st.audio_supported = false;
                st.audio_allowed = false;
                st.audio_active = false;
                st.audio_status_message = None;
                st.clipboard_image_supported = false;
                st.telemetry_supported = false;
                st.telemetry = None;
                st.ui_automation_supported = false;
                st.ui_automation_allowed = false;
                st.window_control_supported = false;
                st.relative_mouse_supported = false;
                st.pen_input_supported = false;
                st.precision_gesture_supported = false;
                st.annotations_supported = false;
                st.annotations_allowed = false;
                st.annotations_active = false;
                st.annotations_captured_in_video = false;
                st.support_chat_supported = false;
                st.support_chat_allowed = false;
                let cleared_chat = !st.support_chat_messages.is_empty();
                st.support_chat_messages.clear();
                st.remote_shell_supported = false;
                st.remote_shell_allowed = false;
                st.file_browser_supported = false;
                st.file_browser_allowed = false;
                st.active_transport = None;
                st.rdp_drive_enabled = false;
                st.rdp_drive_read_only = false;
                st.rdp_shared_dir = None;
                self.clear_rdp_drive_activity_locked(&mut st);
                st.remote_update_supported = false;
                st.remote_update_allowed = false;
                st.host_install_mode = None;
                st.cursor_shape_supported = false;
                st.multi_monitor_supported = false;
                st.file_transfer_v2_supported = false;
                st.max_chunked_file_bytes = 0;
                st.power_actions_supported = false;
                st.power_actions_allowed = false;
                st.host_mac_address = None;
                st.display_resize_supported = false;
                st.display_resize_allowed = false;
                st.headless_display = None;
                st.display_mode_modified = false;
                st.display_mode_state_seq = 0;
                st.privacy_curtain_supported = false;
                st.privacy_curtain_allowed = false;
                st.privacy_curtain_active = false;
                st.privacy_curtain_local_input_locked = false;
                st.approval_pending = None;
                st.video_codec_supported = false;
                st.video_codec = None;
                st.video_decoder_diag = None;
                st.token_label = None;
                st.token_role = None;
                st.token_expires_at = None;
                st.input_allowed = true;
                st.clipboard_allowed = true;
                st.files_allowed = true;
                st.last_frame_at = None;
                // Invalidate `conn_id` BEFORE clearing `cursor_tx` so a dying reader task passing
                // `CursorSinkSlot`'s `send_if_modified` lock can never re-publish a stale cursor!
                self.active_conn_id.fetch_add(1, Ordering::SeqCst);
                self.cursor_tx.send_replace(None);
                if let Ok(mut btx) = self.browser_stream_tx.lock() {
                    *btx = None;
                }

                let non_recoverable = st
                    .last_error
                    .as_deref()
                    .is_some_and(is_non_recoverable_disconnect_error);
                let can_auto_retry = self.host.protocol != HostProtocol::Sandbox
                    && self.ever_connected.load(Ordering::Acquire)
                    && !self.reconnect_cancelled.load(Ordering::Acquire)
                    && !non_recoverable
                    && st.reconnect_attempt < AUTO_RECONNECT_MAX_ATTEMPTS;

                if !can_auto_retry
                    || !st.remote_update.as_ref().is_some_and(|u| {
                        matches!(
                            u.phase,
                            HostUpdatePhase::Installing | HostUpdatePhase::Restarting
                        )
                    })
                {
                    st.remote_update = None;
                }

                let sched = if can_auto_retry {
                    st.reconnect_attempt = st.reconnect_attempt.saturating_add(1);
                    let attempt = st.reconnect_attempt;
                    let delay_ms = self.next_reconnect_delay_ms(attempt);
                    let next_retry_at_ms = Utc::now()
                        .timestamp_millis()
                        .saturating_add(delay_ms as i64);
                    st.reconnect = Some(ReconnectStatus {
                        attempt,
                        max_attempts: AUTO_RECONNECT_MAX_ATTEMPTS,
                        next_retry_at_ms,
                        last_error: st.last_error.clone(),
                    });
                    let expected_gen = self.reconnect_gen.fetch_add(1, Ordering::SeqCst) + 1;
                    Some((Duration::from_millis(delay_ms), expected_gen))
                } else {
                    st.reconnect = None;
                    st.reconnect_attempt = 0;
                    None
                };
                Some((self.build_session_info_locked(&st), sched, cleared_chat))
            }
        }) else {
            return;
        };
        if cleared_chat {
            self.broadcast_event(SessionStreamEvent::SupportChatCleared);
        }

        // Finalize any active recording strictly AFTER `active_conn_id` was incremented and
        // `connected_atomic` was cleared above so no concurrent `start_video_recording()` can win.
        self.finalize_video_recording_async();
        let _ = self.shell_events_tx.send(RemoteShellUpdate::SessionDisconnected {
            reason: "Remote session disconnected.".into(),
        });
        self.transfer_slot_notify.notify_waiters();
        self.broadcast_event(SessionStreamEvent::SessionUpdate { session: Box::new(info) });

        if let Some((delay, expected_gen)) = schedule {
            let notify = self.reconnect_notify.clone();
            let weak = Arc::downgrade(self);
            tokio::spawn(async move {
                let notified = notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if let Some(sess) = weak.upgrade() {
                    if sess.disposed.load(Ordering::Acquire)
                        || sess.reconnect_gen.load(Ordering::SeqCst) != expected_gen
                        || sess.reconnect_cancelled.load(Ordering::Acquire)
                    {
                        return;
                    }
                } else {
                    return;
                }
                tokio::select! {
                    _ = tokio::time::sleep(delay) => {}
                    _ = &mut notified => return,
                }
                let Some(sess) = weak.upgrade() else { return };
                if sess.disposed.load(Ordering::Acquire)
                    || sess.reconnect_gen.load(Ordering::SeqCst) != expected_gen
                    || sess.reconnect_cancelled.load(Ordering::Acquire)
                {
                    return;
                }
                sess.initiate_connection_attempt(Some(expected_gen));
            });
        }
    }

    /// Attaches a local audio playback sink to this session and updates remote audio streaming state.
    /// Headless or detached sessions leave the sink empty and keep remote audio off (0% host overhead).
    pub fn attach_audio_sink(
        &self,
        tx: mpsc::Sender<SessionAudioPacket>,
        stream_enabled: bool,
    ) {
        self.attach_audio_sink_with_depth(tx, None, stream_enabled);
    }

    pub fn attach_audio_sink_with_depth(
        &self,
        tx: mpsc::Sender<SessionAudioPacket>,
        queued_ms: Option<Arc<AtomicU32>>,
        stream_enabled: bool,
    ) {
        if self.disposed.load(Ordering::Acquire) {
            self.audio_sink.detach();
            self.playback_audio_wanted.store(false, Ordering::SeqCst);
            self.transport_audio_streaming.store(false, Ordering::SeqCst);
            self.audio_streaming.store(false, Ordering::SeqCst);
            return;
        }
        self.audio_sink.attach_with_depth(tx, queued_ms);
        self.set_audio_streaming(stream_enabled);
    }

    /// Detaches any local audio playback sink and tells the remote host to stop streaming audio.
    pub fn detach_audio_sink(&self) {
        self.audio_sink.detach();
        self.set_audio_streaming(false);
    }

    /// Enables or disables live remote audio playback streaming for this session.
    /// The underlying transport audio stream remains active whenever either local playback OR
    /// an active audio-enabled session video recording requires Opus packets, while
    /// `is_audio_streaming()` / `SessionInfo.audio_streaming` strictly reflect local playback.
    pub fn set_audio_streaming(&self, enabled: bool) {
        if self.disposed.load(Ordering::Acquire) {
            self.audio_sink.detach();
            self.playback_audio_wanted.store(false, Ordering::SeqCst);
            self.transport_audio_streaming.store(false, Ordering::SeqCst);
            self.audio_streaming.store(false, Ordering::SeqCst);
            return;
        }
        self.playback_audio_wanted.store(enabled, Ordering::SeqCst);
        self.reconcile_audio_streaming();
    }

    fn reconcile_audio_streaming(&self) {
        // Acquire `transport_handle` FIRST (strictly matching `transport_handle -> state` lock
        // ordering) so concurrent `set_audio_streaming`, `start_video_recording`, worker exit, and
        // `dispose_inner` can never interleave and apply stale `SetAudio` / atomic state.
        let (prev_playback, applied_playback) = {
            let th = self.transport_handle.lock().unwrap();
            if self.disposed.load(Ordering::Acquire) {
                self.audio_sink.detach();
                self.playback_audio_wanted.store(false, Ordering::SeqCst);
                self.transport_audio_streaming
                    .store(false, Ordering::SeqCst);
                self.audio_streaming.store(false, Ordering::SeqCst);
                return;
            }
            let playback_wanted = self.playback_audio_wanted.load(Ordering::SeqCst);
            let recording_wants_audio = self.recording_tap.wants_audio();
            let transport_wanted = playback_wanted || recording_wants_audio;
            let connected_without_audio = {
                let st = self.state.lock().unwrap();
                st.connected
                    && (!st.audio_supported
                        || (self.host.protocol == HostProtocol::Rdp && !st.audio_allowed))
            };
            let protocol_supports_audio =
                matches!(self.host.protocol, HostProtocol::Native | HostProtocol::Rdp);
            let effective_transport =
                transport_wanted && protocol_supports_audio && !connected_without_audio;
            let applied_transport = match *th {
                Some((_, ref handle)) if effective_transport => handle.set_audio_enabled(true),
                Some((_, ref handle)) => {
                    handle.set_audio_enabled(false);
                    false
                }
                None => effective_transport,
            };
            self.transport_audio_streaming
                .store(applied_transport, Ordering::SeqCst);
            let applied_playback = playback_wanted && applied_transport;
            let prev_playback = self.audio_streaming.swap(applied_playback, Ordering::SeqCst);
            (prev_playback, applied_playback)
        };
        if prev_playback != applied_playback {
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: Box::new(self.get_info()),
            });
        }
    }

    pub fn is_audio_streaming(&self) -> bool {
        self.audio_streaming.load(Ordering::Relaxed)
    }

    /// Initiates a 1-click remote `versyxdesk-host` self-update (`0x2A HostUpdateRequest`) on the
    /// active Versyx Native session. Never sends client URLs or digests; the host independently
    /// checks and verifies the pinned official GitHub Release.
    pub fn trigger_remote_host_update(
        &self,
        target_version: Option<String>,
    ) -> Result<SessionInfo, TriggerHostUpdateError> {
        if self.disposed.load(Ordering::Acquire) {
            return Err(TriggerHostUpdateError::SessionClosed);
        }
        if self.host.protocol != HostProtocol::Native {
            return Err(TriggerHostUpdateError::UnsupportedProtocol);
        }
        let validated = HostUpdateRequestPayload { target_version }
            .validated()
            .map_err(TriggerHostUpdateError::InvalidRequest)?;

        // Respect lock ordering invariant: read `transport_handle` BEFORE acquiring `state`.
        let (handle_conn_id, handle) = {
            let th = self.transport_handle.lock().unwrap();
            th.clone().ok_or(TriggerHostUpdateError::NotConnected)?
        };

        let pending_status = HostUpdateStatusPayload {
            phase: HostUpdatePhase::Checking,
            target_version: validated.target_version.clone(),
            downloaded_bytes: 0,
            total_bytes: None,
            message: Some("Requesting remote host update check…".into()),
            error: None,
        };

        let info = {
            let mut st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || !st.connected
                || self.active_conn_id.load(Ordering::SeqCst) != handle_conn_id
            {
                return Err(TriggerHostUpdateError::NotConnected);
            }
            if !st.remote_update_supported {
                return Err(TriggerHostUpdateError::UnsupportedHost);
            }
            if !st.remote_update_allowed {
                return Err(TriggerHostUpdateError::DisabledOnHost);
            }
            if st
                .remote_update
                .as_ref()
                .is_some_and(|u| u.phase.is_in_progress())
            {
                return Err(TriggerHostUpdateError::AlreadyInProgress);
            }
            st.remote_update = Some(pending_status.clone());
            self.build_session_info_locked(&st)
        };

        // Broadcast optimistic `Checking` BEFORE sending `0x2A` on the wire so a fast host reply
        // (`UpToDate` / `Failed`) can never be overwritten out-of-order by a late `Checking` event.
        self.broadcast_event(SessionStreamEvent::HostUpdateStatus {
            status: pending_status,
        });
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: Box::new(info.clone()),
        });

        if let Err(err) = handle.request_host_update(validated.target_version) {
            let rollback_info = {
                let mut st = self.state.lock().unwrap();
                if self.active_conn_id.load(Ordering::SeqCst) == handle_conn_id {
                    st.remote_update = None;
                    Some(self.build_session_info_locked(&st))
                } else {
                    None
                }
            };
            if let Some(session) = rollback_info {
                self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: Box::new(session),
            });
            }
            return Err(TriggerHostUpdateError::TransportFailed(err));
        }

        Ok(info)
    }

    pub fn clipboard_text(&self) -> String {
        self.state.lock().unwrap().clipboard_text.clone()
    }

    pub fn recorded_actions(&self) -> Vec<RecordedAction> {
        self.state.lock().unwrap().recorded_actions.clone()
    }

    pub fn clear_recorded_actions(&self) {
        self.state.lock().unwrap().recorded_actions.clear();
    }

    pub fn mcp_activities(&self) -> Vec<McpActivityRecord> {
        self.state.lock().unwrap().mcp_activities.clone()
    }

    pub fn timeline_frames(&self) -> Vec<TimelineFrame> {
        self.state.lock().unwrap().timeline_frames.clone()
    }

    /// Reads the cached high-resolution JPEG bytes for `frame_id` if still present in the
    /// session's ephemeral disk cache. Never holds the session mutex across disk I/O.
    pub fn read_dvr_frame_jpeg(&self, frame_id: &str) -> Option<Vec<u8>> {
        let cached = self
            .state
            .lock()
            .unwrap()
            .dvr_frame_files
            .get(frame_id)
            .cloned()?;
        cached.read_bytes().ok()
    }

    pub fn dvr_export_snapshot(&self) -> DvrExportSnapshot {
        let st = self.state.lock().unwrap();
        DvrExportSnapshot {
            session_id: self.id.clone(),
            host_name: self.host.name.clone(),
            protocol: self.host.protocol,
            desktop_width: st.width.max(1),
            desktop_height: st.height.max(1),
            frames: st.timeline_frames.clone(),
            actions: st.recorded_actions.clone(),
            high_res_frames: st.dvr_frame_files.clone(),
        }
    }

    pub fn set_control_mode(&self, mode: ControlMode) {
        let info = {
            let mut st = self.state.lock().unwrap();
            let effective = if !st.input_allowed {
                ControlMode::Watch
            } else {
                mode
            };
            st.control_mode = effective;
            self.control_mode_atomic
                .store(control_mode_to_u8(effective), Ordering::Release);
            self.build_session_info_locked(&st)
        };
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: Box::new(info),
        });
    }

    pub fn set_mcp_approval_mode(&self, mode: McpApprovalMode) {
        self.state.lock().unwrap().mcp_approval_mode = mode;
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: Box::new(self.get_info()),
        });
    }

    pub fn set_monitor_preset(&self, preset: MonitorPreset) {
        self.state.lock().unwrap().monitor_preset = preset;
        CONFIG_STORE.set_host_monitor_preset(&self.host.id, preset);
        self.broadcast_event(SessionStreamEvent::AgentHud {
            text: format!("Display target: {}", serde_json::to_string(&preset).unwrap_or_default().trim_matches('"')),
            kind: "info".into(),
            timestamp: Utc::now().timestamp_millis(),
        });
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: Box::new(self.get_info()),
        });
    }

    pub fn select_monitor(&self, monitor_index: u32) -> bool {
        if self.host.protocol == HostProtocol::Rdp {
            let valid = self
                .state
                .lock()
                .unwrap()
                .remote_monitors
                .iter()
                .any(|m| m.index == monitor_index);
            if !valid {
                return false;
            }
        }
        let sent = self
            .transport_handle
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, h)| h.select_monitor(monitor_index))
            .unwrap_or(false);
        if sent {
            let label = {
                let mut st = self.state.lock().unwrap();
                st.active_monitor_index = monitor_index;
                st.remote_monitors
                    .iter()
                    .find(|m| m.index == monitor_index)
                    .map(|m| format!("{} ({}×{})", m.name, m.width, m.height))
                    .unwrap_or_else(|| format!("Monitor {}", monitor_index + 1))
            };
            self.broadcast_event(SessionStreamEvent::AgentHud {
                text: format!("Switching display: {label}"),
                kind: "info".into(),
                timestamp: Utc::now().timestamp_millis(),
            });
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: Box::new(self.get_info()),
            });
        }
        sent
    }

    /// Requests a runtime Direct RDP multi-monitor layout change via `MS-RDPEDISP`.
    /// Returns `true` if queued on an active Direct RDP connection.
    pub fn set_rdp_monitor_layout(&self, preset: RdpMonitorLayoutPreset) -> bool {
        if self.disposed.load(Ordering::Acquire) || self.host.protocol != HostProtocol::Rdp {
            return false;
        }
        let sent = self
            .transport_handle
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, h)| h.set_rdp_monitor_layout(preset))
            .unwrap_or(false);
        if sent {
            let label = match preset {
                RdpMonitorLayoutPreset::Single => "Single",
                RdpMonitorLayoutPreset::MatchLocal => "Match Local",
                RdpMonitorLayoutPreset::Dual1080p => "Dual 1080p",
                RdpMonitorLayoutPreset::Dual1440p => "Dual 1440p",
            };
            self.broadcast_event(SessionStreamEvent::AgentHud {
                text: format!(
                    "Requested {label} RDP layout (requires server Display Control)…"
                ),
                kind: "info".into(),
                timestamp: Utc::now().timestamp_millis(),
            });
        }
        sent
    }

    /// Monotonic revision counter bumped whenever `rdp_drive_activity` changes so UI ticks can
    /// detect live remote RDP Shared Drive reads/writes in O(1) without locking `state`.
    pub fn rdp_drive_activity_revision(&self) -> u64 {
        self.rdp_drive_activity_rev.load(Ordering::Acquire)
    }

    /// Returns recent Direct RDP Shared Drive (`\\tsclient\VersyxDesk`) file operations
    /// (chronological order, bounded to the last 50 events).
    pub fn rdp_drive_activity(&self) -> Vec<RdpDriveActivityEntry> {
        self.state
            .lock()
            .unwrap()
            .rdp_drive_activity
            .iter()
            .cloned()
            .collect()
    }

    fn push_rdp_drive_activity(
        &self,
        st: &mut SessionMutableState,
        entry: RdpDriveActivityEntry,
    ) {
        Self::push_rdp_drive_activity_locked(st, entry);
        self.rdp_drive_activity_rev.fetch_add(1, Ordering::Release);
    }

    fn clear_rdp_drive_activity_locked(&self, st: &mut SessionMutableState) {
        if !st.rdp_drive_activity.is_empty() {
            st.rdp_drive_activity.clear();
            self.rdp_drive_activity_rev.fetch_add(1, Ordering::Release);
        }
    }

    fn push_rdp_drive_activity_locked(
        st: &mut SessionMutableState,
        entry: RdpDriveActivityEntry,
    ) {
        st.rdp_drive_activity.push_back(entry);
        while st.rdp_drive_activity.len() > MAX_RDP_DRIVE_ACTIVITY {
            st.rdp_drive_activity.pop_front();
        }
    }

    pub fn request_resize(&self, width: u32, height: u32) -> (u32, u32) {
        let next_w = width.clamp(640, 3840);
        let next_h = height.clamp(480, 2160);
        if let Some(ref sb) = self.sandbox {
            let (actual_w, actual_h) = {
                let mut guard = sb.lock().unwrap();
                guard.receive_from_client(&encode_instruction_owned(
                    "size",
                    [next_w.to_string(), next_h.to_string()],
                ));
                guard.get_dimensions()
            };
            self.width_atomic.store(actual_w, Ordering::Relaxed);
            self.height_atomic.store(actual_h, Ordering::Relaxed);
            {
                let mut st = self.state.lock().unwrap();
                st.width = actual_w;
                st.height = actual_h;
            }
            self.broadcast_event(SessionStreamEvent::AgentHud {
                text: format!("Display resized: {actual_w}×{actual_h}"),
                kind: "info".into(),
                timestamp: Utc::now().timestamp_millis(),
            });
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: Box::new(self.get_info()),
            });
            return (actual_w, actual_h);
        }

        // For Direct VNC / Direct RDP, do NOT mutate width/height eagerly — wait for the remote
        // server's Resize event or Frame dimension update so mouse/screenshot coords stay exact!
        if let Some((_, ref handle)) = *self.transport_handle.lock().unwrap() {
            handle.send_resize(next_w, next_h);
        }
        self.broadcast_event(SessionStreamEvent::AgentHud {
            text: format!("Display resize requested: {next_w}×{next_h}"),
            kind: "info".into(),
            timestamp: Utc::now().timestamp_millis(),
        });
        (next_w, next_h)
    }

    pub fn broadcast_event(&self, event: SessionStreamEvent) {
        let _ = self.event_tx.send(event);
    }

    pub fn send_to_browser(&self, raw: &str) {
        if let Some((_, ref tx)) = *self.browser_stream_tx.lock().unwrap() {
            let _ = tx.try_send(raw.to_string());
        }
    }

    fn start_keepalive_loop(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let start = tokio::time::Instant::now() + Duration::from_secs(2);
            let mut interval = tokio::time::interval_at(start, Duration::from_secs(2));
            let mut ticks: u64 = 0;
            loop {
                interval.tick().await;
                ticks = ticks.wrapping_add(1);
                let Some(sess) = weak.upgrade() else {
                    break;
                };
                if sess.disposed.load(Ordering::Relaxed) {
                    break;
                }
                // Decay idle VNC/RDP FPS to 0.0 when no new frames arrive for >= 2 seconds.
                if matches!(sess.host.protocol, HostProtocol::Vnc | HostProtocol::Rdp) {
                    let decayed = {
                        let mut st = sess.state.lock().unwrap();
                        if st.connected
                            && st.telemetry.is_some_and(|t| t.fps > 0.0)
                            && st
                                .last_frame_at
                                .is_some_and(|at| at.elapsed() >= Duration::from_secs(2))
                        {
                            let mut tel = st.telemetry.unwrap_or_default();
                            tel.fps = 0.0;
                            st.telemetry = Some(tel);
                            st.fps_window_start = Instant::now();
                            st.fps_window_frames = 0;
                            Some(tel)
                        } else {
                            None
                        }
                    };
                    if let Some(telemetry) = decayed {
                        sess.broadcast_event(SessionStreamEvent::TelemetryUpdate { telemetry });
                    }
                }
                if ticks.is_multiple_of(3)
                    && let Some((_, ref tx)) = *sess.browser_stream_tx.lock().unwrap()
                {
                    let _ = tx.try_send(encode_instruction_owned("nop", [""; 0]));
                }
            }
        });
    }

    fn start_timeline_worker(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let notify = self.timeline_notify.clone();
        tokio::spawn(async move {
            loop {
                notify.notified().await;
                let Some(sess) = weak.upgrade() else {
                    break;
                };
                if sess.disposed.load(Ordering::Acquire) {
                    break;
                }
                let job = sess.timeline_slot.lock().unwrap().take();
                let Some(job) = job else {
                    continue;
                };
                let frame_rgba = job.frame;
                let desk_w = frame_rgba.width;
                let desk_h = frame_rgba.height;
                let expected_gen = job.expected_gen;
                let frame_id = format!("dvr-{}", random_hex(6));
                let frame_id_bg = frame_id.clone();
                let dvr_cache = sess.dvr_cache.clone();
                let encode_res = tokio::task::spawn_blocking(move || {
                    let (high_jpeg, thumb_jpeg) = encode_dvr_frame_pair(
                        &frame_rgba,
                        DVR_HIGH_RES_MAX_WIDTH,
                        DVR_HIGH_RES_MAX_HEIGHT,
                        DVR_HIGH_RES_JPEG_QUALITY,
                        DVR_THUMBNAIL_MAX_WIDTH,
                        DVR_THUMBNAIL_JPEG_QUALITY,
                    )?;
                    let cached_file = match dvr_cache.write_frame(&frame_id_bg, &high_jpeg) {
                        Ok(f) => Some(f),
                        Err(err) => {
                            tracing::debug!(
                                frame_id = %frame_id_bg,
                                error = %err,
                                "High-res DVR cache write skipped; keeping thumbnail fallback"
                            );
                            None
                        }
                    };
                    Ok::<_, String>((thumb_jpeg, cached_file))
                })
                .await;
                if sess.disposed.load(Ordering::Acquire) {
                    if let Ok(Ok((_, Some(f)))) = encode_res {
                        drop_dvr_files_off_thread(vec![f], None);
                    }
                    break;
                }
                if let Ok(Ok((thumb_jpeg, cached_file))) = encode_res {
                    let _ = sess.push_timeline_frame(
                        frame_id,
                        expected_gen,
                        job.source,
                        &job.action_type,
                        &job.label,
                        thumb_jpeg,
                        cached_file,
                        desk_w,
                        desk_h,
                        job.highlight,
                    );
                }
            }
        });
    }

    fn wire_sandbox_events(self: &Arc<Self>) {
        let Some(ref sb) = self.sandbox else {
            return;
        };
        let mut frame_rx = sb.lock().unwrap().subscribe_frames();
        let mut ev_rx = sb.lock().unwrap().subscribe_events();
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while frame_rx.changed().await.is_ok() {
                let Some(sess) = weak.upgrade() else {
                    break;
                };
                if sess.disposed.load(Ordering::Relaxed) {
                    break;
                }
                let frame = frame_rx.borrow().clone();
                sess.frame_tx.send_replace(frame);
            }
        });
        let weak2 = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                match ev_rx.recv().await {
                    Ok(SandboxEvent::Instruction(raw)) => {
                        let Some(sess) = weak2.upgrade() else { break };
                        let tx_opt = sess.browser_stream_tx.lock().unwrap().as_ref().map(|(_, tx)| tx.clone());
                        if let Some(tx) = tx_opt {
                            let _ = tx.try_send(raw);
                        }
                    }
                    Ok(SandboxEvent::Clipboard(text)) => {
                        let Some(sess) = weak2.upgrade() else { break };
                        let _ = sess.ingest_remote_clipboard_text(None, text);
                    }
                    Ok(SandboxEvent::Closed) | Err(broadcast::error::RecvError::Closed) => {
                        if let Some(sess) = weak2.upgrade() {
                            sess.state.lock().unwrap().connected = false;
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: Box::new(sess.get_info()),
                            });
                        }
                        break;
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                }
            }
        });
    }

    fn ensure_remote_connection(self: &Arc<Self>) {
        if self.disposed.load(Ordering::Acquire) {
            return;
        }
        if self.transport_handle.lock().unwrap().is_some() {
            return;
        }
        let conn_id = {
            let mut st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire) || st.connected {
                return;
            }
            st.connecting = true;
            self.active_conn_id.fetch_add(1, Ordering::SeqCst) + 1
        };
        self.start_remote_transport(conn_id);
    }

    fn start_remote_transport(self: &Arc<Self>, conn_id: u64) {
        if self.disposed.load(Ordering::Acquire) {
            return;
        }
        match self.host.protocol {
            HostProtocol::Native => self.connect_direct_native_transport(conn_id),
            HostProtocol::Vnc => self.connect_direct_vnc_transport(conn_id),
            HostProtocol::Rdp => self.connect_direct_rdp_transport(conn_id),
            HostProtocol::Sandbox => {}
        }
    }

    fn connect_direct_native_transport(self: &Arc<Self>, conn_id: u64) {
        // Always pull latest saved credentials/hostname/port so editing a host + clicking Reconnect works immediately!
        let latest_host = CONFIG_STORE
            .get_host(&self.host.id)
            .filter(|h| h.protocol == HostProtocol::Native)
            .unwrap_or_else(|| self.host.clone());
        let (mut ev_rx, prev_handle) = {
            // Hold `transport_handle` while snapshotting `audio_streaming` and publishing the handle
            // so concurrent `attach_audio_sink` / `detach_audio_sink` / `set_audio_streaming` calls
            // can never race between reading `initial_audio` and registering `handle`.
            let mut th = self.transport_handle.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || self.active_conn_id.load(Ordering::SeqCst) != conn_id
            {
                return;
            }
            let prev = th.take();
            let initial_audio = self.transport_audio_streaming.load(Ordering::SeqCst);
            let scoped_sink = self.audio_sink.scoped(self.active_conn_id.clone(), conn_id);
            let scoped_cursor = self.cursor_sink.scoped(self.active_conn_id.clone(), conn_id);
            let scoped_rec = self.recording_tap.scoped(self.active_conn_id.clone(), conn_id);
            let scoped_shell = self.shell_sink.scoped(self.active_conn_id.clone(), conn_id);
            let (handle, ev_rx) = connect_direct_native_full(
                latest_host,
                initial_audio,
                Some(scoped_sink),
                Some(scoped_cursor),
                Some(scoped_rec),
                Some(scoped_shell),
            );
            *th = Some((conn_id, TransportHandle::Native(Box::new(handle))));
            (ev_rx, prev)
        };
        if let Some((_, prev)) = prev_handle {
            prev.close();
        }

        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(ev) = ev_rx.recv().await {
                let Some(sess) = weak.upgrade() else { break };
                if sess.disposed.load(Ordering::Acquire)
                    || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                {
                    break;
                }
                match ev {
                    DirectNativeEvent::ApprovalPending { timeout_secs } => {
                        let info_opt = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                None
                            } else {
                                let clamped = timeout_secs.clamp(5, 120);
                                let expires_at_ms = Utc::now().timestamp_millis()
                                    + i64::from(clamped) * 1000;
                                st.approval_pending = Some(ApprovalPendingStatus {
                                    timeout_secs: clamped,
                                    expires_at_ms,
                                });
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        if let Some(info) = info_opt {
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: Box::new(info),
                            });
                        }
                    }
                    DirectNativeEvent::Ready {
                        width,
                        height,
                        host_version,
                        monitors,
                        active_monitor,
                        audio_supported,
                        audio_allowed,
                        clipboard_image_supported,
                        telemetry_supported,
                        ui_automation_supported,
                        ui_automation_allowed,
                        remote_update_supported,
                        remote_update_allowed,
                        host_install_mode,
                        cursor_shape_supported,
                        multi_monitor_supported,
                        file_transfer_v2_supported,
                        max_chunked_file_bytes,
                        power_actions_supported,
                        power_actions_allowed,
                        host_mac_address,
                        display_resize_supported,
                        display_resize_allowed,
                        headless_display,
                        privacy_curtain_supported,
                        privacy_curtain_allowed,
                        privacy_curtain_active,
                        privacy_curtain_local_input_locked,
                        video_h264_supported,
                        video_hevc_supported,
                        video_encoder_name,
                        token_label,
                        token_role,
                        token_expires_at,
                        input_allowed,
                        clipboard_allowed,
                        files_allowed,
                        window_control_supported,
                        relative_mouse_supported,
                        pen_input_supported,
                        precision_gesture_supported,
                        annotations_supported,
                        annotations_allowed,
                        support_chat_supported,
                        support_chat_allowed,
                        remote_shell_supported,
                        remote_shell_allowed,
                        file_browser_supported,
                        file_browser_allowed,
                        active_transport,
                        ..
                    } => {
                        let width = width.clamp(1, MAX_DESKTOP_WIDTH);
                        let height = height.clamp(1, MAX_DESKTOP_HEIGHT);
                        let Some((info, resubscribe)) = ({
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                None
                            } else {
                                sess.width_atomic.store(width, Ordering::Relaxed);
                                sess.height_atomic.store(height, Ordering::Relaxed);
                                sess.ever_connected.store(true, Ordering::Release);
                                sess.reconnect_cancelled.store(false, Ordering::Release);
                                sess.reconnect_gen.fetch_add(1, Ordering::SeqCst);
                                st.width = width;
                                st.height = height;
                                st.host_version = host_version;
                                st.remote_monitors = monitors;
                                st.active_monitor_index = active_monitor;
                                st.audio_supported = audio_supported;
                                st.audio_allowed = audio_allowed;
                                // Wait for the host's authoritative post-auth `0x16 AudioStatus` before
                                // marking capture active so headless/starting hosts never flash live.
                                st.audio_active = false;
                                st.audio_status_message = None;
                                st.clipboard_image_supported = clipboard_image_supported;
                                st.telemetry_supported = telemetry_supported;
                                st.telemetry = None;
                                st.ui_automation_supported = ui_automation_supported;
                                st.ui_automation_allowed =
                                    ui_automation_supported && ui_automation_allowed;
                                st.window_control_supported = window_control_supported;
                                st.relative_mouse_supported = relative_mouse_supported;
                                st.pen_input_supported = pen_input_supported;
                                st.precision_gesture_supported = precision_gesture_supported;
                                st.annotations_supported = annotations_supported;
                                st.annotations_allowed =
                                    annotations_supported && annotations_allowed;
                                st.annotations_active = false;
                                st.annotations_captured_in_video = false;
                                st.support_chat_supported = support_chat_supported;
                                st.support_chat_allowed =
                                    support_chat_supported && support_chat_allowed;
                                let is_owner_token =
                                    !matches!(token_role, Some(role) if role != TokenRole::Owner);
                                st.remote_shell_supported = remote_shell_supported;
                                st.remote_shell_allowed =
                                    remote_shell_supported && remote_shell_allowed && is_owner_token;
                                st.file_browser_supported = file_browser_supported;
                                st.file_browser_allowed =
                                    file_browser_supported && file_browser_allowed && is_owner_token;
                                st.active_transport = Some(active_transport);
                                st.remote_update_supported = remote_update_supported;
                                st.remote_update_allowed =
                                    remote_update_supported && remote_update_allowed;
                                st.host_install_mode = host_install_mode;
                                st.cursor_shape_supported = cursor_shape_supported;
                                st.multi_monitor_supported = multi_monitor_supported;
                                st.file_transfer_v2_supported = file_transfer_v2_supported;
                                st.max_chunked_file_bytes = max_chunked_file_bytes;
                                st.power_actions_supported = power_actions_supported;
                                st.power_actions_allowed =
                                    power_actions_supported && power_actions_allowed;
                                st.host_mac_address = host_mac_address;
                                st.display_resize_supported = display_resize_supported;
                                st.display_resize_allowed =
                                    display_resize_supported && display_resize_allowed;
                                st.headless_display = headless_display;
                                st.display_mode_modified = false;
                                st.display_mode_state_seq = 0;
                                st.privacy_curtain_supported = privacy_curtain_supported;
                                st.privacy_curtain_allowed =
                                    privacy_curtain_supported && privacy_curtain_allowed;
                                st.privacy_curtain_active =
                                    privacy_curtain_supported && privacy_curtain_active;
                                st.privacy_curtain_local_input_locked =
                                    st.privacy_curtain_active && privacy_curtain_local_input_locked;
                                st.approval_pending = None;
                                st.video_codec_supported =
                                    video_h264_supported || video_hevc_supported;
                                st.video_decoder_diag = None;
                                st.token_label = token_label;
                                st.token_role = token_role;
                                st.token_expires_at = token_expires_at;
                                st.input_allowed = input_allowed;
                                st.clipboard_allowed = clipboard_allowed;
                                st.files_allowed = files_allowed;
                                if !input_allowed {
                                    st.control_mode = ControlMode::Watch;
                                    sess.control_mode_atomic.store(
                                        control_mode_to_u8(ControlMode::Watch),
                                        Ordering::Release,
                                    );
                                }
                                sess.input_allowed_atomic
                                    .store(input_allowed, Ordering::Release);
                                sess.relative_mouse_supported_atomic
                                    .store(relative_mouse_supported, Ordering::Release);
                                sess.pen_input_supported_atomic
                                    .store(pen_input_supported, Ordering::Release);
                                sess.precision_gesture_supported_atomic
                                    .store(precision_gesture_supported, Ordering::Release);
                                let initial_hdr_active = st
                                    .remote_monitors
                                    .iter()
                                    .find(|m| m.index == active_monitor)
                                    .is_some_and(|m| m.hdr);
                                st.video_codec = if st.video_codec_supported {
                                    Some(VideoCodecStatusPayload {
                                        active_codec: crate::desktop::native_proto::ActiveVideoCodec::Tiles,
                                        hardware_accelerated: false,
                                        encoder_name: video_encoder_name,
                                        target_bitrate_kbps: 0,
                                        lossless_text_refinement: true,
                                        h264_supported: video_h264_supported,
                                        hevc_supported: video_hevc_supported,
                                        hdr_active: initial_hdr_active,
                                        ..Default::default()
                                    })
                                } else {
                                    None
                                };
                                if !multi_monitor_supported {
                                    st.subscribed_monitors.clear();
                                }
                                let resub = if multi_monitor_supported
                                    && !st.subscribed_monitors.is_empty()
                                {
                                    Some(st.subscribed_monitors.clone())
                                } else {
                                    None
                                };
                                st.remote_update = None;
                                st.connected = true;
                                sess.connected_atomic.store(true, Ordering::Release);
                                st.connecting = false;
                                st.last_error = None;
                                st.reconnect = None;
                                st.reconnect_attempt = 0;
                                if !audio_supported {
                                    sess.transport_audio_streaming.store(false, Ordering::SeqCst);
                                    sess.audio_streaming.store(false, Ordering::SeqCst);
                                }
                                Some((sess.build_session_info_locked(&st), resub))
                            }
                        }) else {
                            break;
                        };
                        if let Some(subs) = resubscribe {
                            let handle_opt = sess.transport_handle.lock().unwrap().clone();
                            if let Some((cid, handle)) = handle_opt
                                && cid == conn_id
                            {
                                handle.subscribe_monitors(subs);
                            }
                        }
                        sess.reconnect_notify.notify_waiters();
                        sess.transfer_slot_notify.notify_waiters();
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate { session: Box::new(info) });
                        sess.trigger_auto_resume_paused_transfers();
                    }
                    DirectNativeEvent::Frame(frame) => {
                        sess.ingest_direct_frame(frame);
                    }
                    DirectNativeEvent::MonitorFrame {
                        monitor_index,
                        frame,
                    } => {
                        sess.ingest_monitor_frame(monitor_index, frame);
                    }
                    DirectNativeEvent::MonitorsChanged {
                        monitors,
                        active_monitor,
                        width,
                        height,
                    } => {
                        let width = width.clamp(1, MAX_DESKTOP_WIDTH);
                        let height = height.clamp(1, MAX_DESKTOP_HEIGHT);
                        sess.width_atomic.store(width, Ordering::Relaxed);
                        sess.height_atomic.store(height, Ordering::Relaxed);
                        let label = monitors
                            .iter()
                            .find(|m| m.index == active_monitor)
                            .map(|m| format!("{} ({}×{})", m.name, m.width, m.height))
                            .unwrap_or_else(|| format!("Monitor {} ({}×{})", active_monitor + 1, width, height));
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.width = width;
                            st.height = height;
                            st.remote_monitors = monitors;
                            st.active_monitor_index = active_monitor;
                        }
                        sess.broadcast_event(SessionStreamEvent::AgentHud {
                            text: format!("Active display: {label}"),
                            kind: "info".into(),
                            timestamp: Utc::now().timestamp_millis(),
                        });
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: Box::new(sess.get_info()),
                        });
                    }
                    DirectNativeEvent::Clipboard(text) => {
                        if !sess.ingest_remote_clipboard_text(Some(conn_id), text) {
                            break;
                        }
                    }
                    DirectNativeEvent::ClipboardImage(img) => {
                        let meta = ClipboardImageMeta {
                            width: img.width,
                            height: img.height,
                            bytes_len: img.png_bytes.len(),
                            sha256_hex: sha256_hex(&img.png_bytes),
                            updated_at: Utc::now().to_rfc3339(),
                        };
                        let accepted = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                false
                            } else {
                                st.clipboard_image = Some(Arc::new(img));
                                st.clipboard_image_meta = Some(meta.clone());
                                true
                            }
                        };
                        if !accepted {
                            break;
                        }
                        sess.broadcast_event(SessionStreamEvent::ClipboardImageUpdate {
                            meta,
                            from_remote: true,
                        });
                    }
                    DirectNativeEvent::Telemetry(tel) => {
                        let accepted = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                false
                            } else {
                                st.telemetry = Some(tel);
                                true
                            }
                        };
                        if !accepted {
                            break;
                        }
                        sess.broadcast_event(SessionStreamEvent::TelemetryUpdate { telemetry: tel });
                    }
                    DirectNativeEvent::HostUpdateStatus(status) => {
                        let info_opt = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                                || !st.remote_update_supported
                            {
                                None
                            } else {
                                st.remote_update = Some(status.clone());
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        let Some(info) = info_opt else {
                            continue;
                        };
                        if let Some((hud_text, hud_kind)) = match status.phase {
                            HostUpdatePhase::Restarting => Some((
                                status
                                    .message
                                    .clone()
                                    .unwrap_or_else(|| "Remote host is restarting to finish update…".into()),
                                "info",
                            )),
                            HostUpdatePhase::UpToDate => Some((
                                status
                                    .message
                                    .clone()
                                    .unwrap_or_else(|| "Remote host is already up to date.".into()),
                                "info",
                            )),
                            HostUpdatePhase::Failed => Some((
                                status
                                    .error
                                    .clone()
                                    .or_else(|| status.message.clone())
                                    .unwrap_or_else(|| "Remote host update failed.".into()),
                                "warning",
                            )),
                            _ => None,
                        } {
                            sess.broadcast_event(SessionStreamEvent::AgentHud {
                                text: hud_text,
                                kind: hud_kind.into(),
                                timestamp: Utc::now().timestamp_millis(),
                            });
                        }
                        sess.broadcast_event(SessionStreamEvent::HostUpdateStatus { status });
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate { session: Box::new(info) });
                    }
                    DirectNativeEvent::FileTransferAck {
                        filename,
                        ok,
                        saved_path,
                        error,
                    } => {
                        let (text, kind) = if ok {
                            let dest = saved_path
                                .as_deref()
                                .filter(|s| !s.is_empty())
                                .unwrap_or("Desktop\\VersyxDesk Transfers");
                            if let Some(ref sp) = saved_path
                                && !sp.is_empty()
                            {
                                sess.state
                                    .lock()
                                    .unwrap()
                                    .remote_file_paths
                                    .insert(filename.clone(), sp.clone());
                            }
                            let local_path = sess.get_transfers_dir().join(&filename);
                            let size = fs::symlink_metadata(&local_path)
                                .map(|m| m.len())
                                .unwrap_or(0);
                            sess.broadcast_event(SessionStreamEvent::FileTransferred {
                                file: TransferredFileInfo {
                                    name: filename.clone(),
                                    size,
                                    updated_at: Utc::now().to_rfc3339(),
                                    path: local_path.to_string_lossy().to_string(),
                                    remote_path: saved_path.clone(),
                                },
                            });
                            (format!("Delivered to remote PC: {dest}"), "info")
                        } else {
                            (
                                format!(
                                    "Remote file delivery failed ({filename}): {}",
                                    error.as_deref().unwrap_or("unknown error")
                                ),
                                "warning",
                            )
                        };
                        sess.broadcast_event(SessionStreamEvent::AgentHud {
                            text,
                            kind: kind.into(),
                            timestamp: Utc::now().timestamp_millis(),
                        });
                    }
                    DirectNativeEvent::AudioStatus {
                        allowed,
                        active,
                        message,
                    } => {
                        {
                            let mut st = sess.state.lock().unwrap();
                            if !st.audio_supported {
                                continue;
                            }
                            st.audio_allowed = allowed;
                            st.audio_active = active;
                            st.audio_status_message = message;
                        }
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: Box::new(sess.get_info()),
                        });
                    }
                    DirectNativeEvent::DisplayModeUpdate { seq, response: resp } => {
                        let info_opt = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                                || !st.display_resize_supported
                            {
                                None
                            } else {
                                if seq > st.display_mode_state_seq {
                                    st.display_mode_state_seq = seq;
                                    // Never let fast errors (`!resp.ok`) or policy-only notices
                                    // clobber `display_mode_modified = true`.
                                    let is_policy_only = resp.request_id == 0
                                        && resp.current_mode.is_none()
                                        && resp.supported_modes.is_empty();
                                    if resp.ok && !is_policy_only {
                                        st.display_mode_modified = resp.modified;
                                    } else if is_policy_only && resp.modified {
                                        st.display_mode_modified = true;
                                    }
                                    if let Some(allowed) = resp.resize_allowed {
                                        st.display_resize_allowed = allowed;
                                    } else if resp.code == Some(DisplayModeErrorCode::PolicyDisabled)
                                    {
                                        st.display_resize_allowed = false;
                                    }
                                    if let Some(ref headless) = resp.headless_status {
                                        st.headless_display = Some(headless.clone());
                                    }
                                }
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        if let Some(info) = info_opt {
                            if let Some(ref msg) = resp.message
                                && !msg.is_empty()
                            {
                                sess.broadcast_event(SessionStreamEvent::AgentHud {
                                    text: msg.clone(),
                                    kind: "info".into(),
                                    timestamp: Utc::now().timestamp_millis(),
                                });
                            }
                            sess.broadcast_event(SessionStreamEvent::DisplayModeUpdate {
                                response: Box::new(resp),
                            });
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: Box::new(info),
                            });
                        }
                    }
                    DirectNativeEvent::PrivacyCurtainStatus(status) => {
                        let info_opt = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                                || !st.privacy_curtain_supported
                            {
                                None
                            } else {
                                st.privacy_curtain_allowed = status.allowed;
                                st.privacy_curtain_active = status.active;
                                st.privacy_curtain_local_input_locked =
                                    status.active && status.local_input_locked;
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        if let Some(info) = info_opt {
                            sess.broadcast_event(SessionStreamEvent::PrivacyCurtainStatus {
                                status,
                            });
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: Box::new(info),
                            });
                        }
                    }
                    DirectNativeEvent::AnnotationStatus(status) => {
                        let info_opt = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                                || !st.annotations_supported
                            {
                                None
                            } else {
                                st.annotations_allowed = status.allowed;
                                st.annotations_active = status.active;
                                st.annotations_captured_in_video = status.captured_in_video;
                                if st.support_chat_supported {
                                    st.support_chat_allowed = status.allowed;
                                }
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        if let Some(info) = info_opt {
                            sess.broadcast_event(SessionStreamEvent::AnnotationStatus { status });
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: Box::new(info),
                            });
                        }
                    }
                    DirectNativeEvent::SupportChatEvent(ev) => {
                        let clean = ev.sanitized();
                        let accepted = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                                || !st.support_chat_supported
                                || (clean.id != 0
                                    && st.support_chat_messages.iter().any(|m| m.id == clean.id))
                            {
                                None
                            } else {
                                while st.support_chat_messages.len() >= MAX_SUPPORT_CHAT_HISTORY {
                                    st.support_chat_messages.pop_front();
                                }
                                st.support_chat_messages.push_back(clean.clone());
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        if let Some(info) = accepted {
                            sess.broadcast_event(SessionStreamEvent::SupportChatMessage {
                                message: Box::new(clean),
                            });
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: Box::new(info),
                            });
                        }
                    }
                    DirectNativeEvent::PowerActionsPolicy(allowed) => {
                        let info_opt = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                                || !st.power_actions_supported
                            {
                                None
                            } else {
                                st.power_actions_allowed = allowed;
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        if let Some(info) = info_opt {
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: Box::new(info),
                            });
                        }
                    }
                    DirectNativeEvent::RemoteShellPolicy { allowed, message } => {
                        let info_opt = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                                || !st.remote_shell_supported
                            {
                                None
                            } else {
                                let is_owner = !matches!(
                                    st.token_role,
                                    Some(role) if role != TokenRole::Owner
                                );
                                st.remote_shell_allowed = allowed && is_owner;
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        if let Some(info) = info_opt {
                            if let Some(msg) = message
                                && !msg.is_empty()
                            {
                                sess.broadcast_event(SessionStreamEvent::AgentHud {
                                    text: msg,
                                    kind: if info.remote_shell_allowed { "info" } else { "warning" }.into(),
                                    timestamp: Utc::now().timestamp_millis(),
                                });
                            }
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: Box::new(info),
                            });
                        }
                    }
                    DirectNativeEvent::FileBrowserPolicy(allowed) => {
                        let info_opt = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                                || !st.file_browser_supported
                            {
                                None
                            } else {
                                let is_owner = !matches!(
                                    st.token_role,
                                    Some(role) if role != TokenRole::Owner
                                );
                                st.file_browser_allowed = allowed && is_owner;
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        if let Some(info) = info_opt {
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: Box::new(info),
                            });
                        }
                    }
                    DirectNativeEvent::VideoCodecStatus(status) => {
                        let info_opt = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                                || !st.video_codec_supported
                            {
                                None
                            } else {
                                if status.active_codec
                                    == crate::desktop::native_proto::ActiveVideoCodec::Tiles
                                {
                                    st.video_decoder_diag = None;
                                }
                                st.video_codec = Some(status.clone());
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        if let Some(info) = info_opt {
                            let fell_back_to_tiles = status.active_codec
                                == crate::desktop::native_proto::ActiveVideoCodec::Tiles;
                            sess.broadcast_event(SessionStreamEvent::VideoCodecStatus { status });
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: Box::new(info),
                            });
                            // If a live recording already captured H.264/HEVC frames and the host
                            // switched/degraded to Tiles mode, finalize cleanly rather than stalling.
                            if fell_back_to_tiles {
                                sess.finalize_video_recording_if_started_async(
                                    "Recording finalized cleanly: remote stream switched to Tiles mode."
                                        .into(),
                                );
                            }
                        }
                    }
                    DirectNativeEvent::DecoderDiag(diag) => {
                        let info_opt = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                                || !st.video_codec_supported
                            {
                                None
                            } else if st.video_decoder_diag.as_deref() != Some(diag.as_str()) {
                                st.video_decoder_diag = Some(diag);
                                Some(sess.build_session_info_locked(&st))
                            } else {
                                None
                            }
                        };
                        if let Some(info) = info_opt {
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: Box::new(info),
                            });
                        }
                    }
                    DirectNativeEvent::Error(err) => {
                        tracing::warn!("Direct Native session {} error: {err}", sess.id);
                        let (maybe_info, cleared_chat) = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                break;
                            }
                            sess.connected_atomic.store(false, Ordering::Release);
                            sess.relative_mouse_supported_atomic
                                .store(false, Ordering::Release);
                            sess.pen_input_supported_atomic
                                .store(false, Ordering::Release);
                            sess.precision_gesture_supported_atomic
                                .store(false, Ordering::Release);
                            st.connected = false;
                            st.connecting = false;
                            st.relative_mouse_supported = false;
                            st.pen_input_supported = false;
                            st.precision_gesture_supported = false;
                            st.annotations_supported = false;
                            st.annotations_allowed = false;
                            st.annotations_active = false;
                            st.annotations_captured_in_video = false;
                            st.support_chat_supported = false;
                            st.support_chat_allowed = false;
                            let cleared_chat = !st.support_chat_messages.is_empty();
                            st.support_chat_messages.clear();
                            st.remote_shell_supported = false;
                            st.remote_shell_allowed = false;
                            st.file_browser_supported = false;
                            st.file_browser_allowed = false;
                            st.active_transport = None;
                            st.rdp_drive_enabled = false;
                            st.rdp_drive_read_only = false;
                            st.rdp_shared_dir = None;
                            st.approval_pending = None;
                            st.last_error = Some(err.clone());
                            let will_auto_reconnect = sess.ever_connected.load(Ordering::Acquire)
                                && !sess.reconnect_cancelled.load(Ordering::Acquire)
                                && !is_non_recoverable_disconnect_error(&err)
                                && st.reconnect_attempt < AUTO_RECONNECT_MAX_ATTEMPTS;
                            if will_auto_reconnect {
                                (None, cleared_chat)
                            } else {
                                st.reconnect = None;
                                st.remote_update = None;
                                (Some(sess.build_session_info_locked(&st)), cleared_chat)
                            }
                        };
                        if cleared_chat {
                            sess.broadcast_event(SessionStreamEvent::SupportChatCleared);
                        }
                        if let Some(info) = maybe_info {
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate { session: Box::new(info) });
                        }
                        sess.finalize_video_recording_async();
                    }
                    DirectNativeEvent::Closed => {
                        sess.handle_transport_closed(conn_id);
                        break;
                    }
                }
            }
        });
    }

    fn ingest_direct_frame(&self, frame: Arc<RgbaFrame>) {
        let fw = frame.width.clamp(1, MAX_DESKTOP_WIDTH);
        let fh = frame.height.clamp(1, MAX_DESKTOP_HEIGHT);
        let prev_w = self.width_atomic.swap(fw, Ordering::Relaxed);
        let prev_h = self.height_atomic.swap(fh, Ordering::Relaxed);
        let dims_changed = prev_w != fw || prev_h != fh;
        let mut telemetry_updated: Option<SessionTelemetry> = None;
        let track_non_native_fps = matches!(self.host.protocol, HostProtocol::Vnc | HostProtocol::Rdp);
        if dims_changed || track_non_native_fps {
            let mut st = self.state.lock().unwrap();
            if dims_changed {
                st.width = fw;
                st.height = fh;
            }
            if track_non_native_fps {
                let now = Instant::now();
                st.last_frame_at = Some(now);
                st.fps_window_frames = st.fps_window_frames.saturating_add(1);
                let elapsed = now.saturating_duration_since(st.fps_window_start);
                if elapsed >= Duration::from_secs(1) {
                    let fps = ((st.fps_window_frames as f64 / elapsed.as_secs_f64()) * 10.0)
                        .round() as f32
                        / 10.0;
                    st.fps_window_start = now;
                    st.fps_window_frames = 0;
                    let mut tel = st.telemetry.unwrap_or_default();
                    tel.fps = fps;
                    st.telemetry = Some(tel);
                    telemetry_updated = Some(tel);
                }
            }
        }
        let first = !self.has_frame.swap(true, Ordering::Release);
        self.frame_tx.send_replace(frame.clone());
        // Mirror primary monitor frames to any per-monitor tile/pop-out watcher subscribed to it
        // without nesting `monitor_frames` and `state` locks (reaping closed 0-receiver entries so
        // single-monitor 60fps returns to the zero-`state`-lock fast path once pop-outs close).
        let has_mon_watchers = self
            .monitor_frames
            .lock()
            .map(|mut m| {
                m.retain(|_, tx| tx.receiver_count() > 0);
                !m.is_empty()
            })
            .unwrap_or(false);
        if has_mon_watchers {
            let active_idx = self.state.lock().unwrap().active_monitor_index;
            if let Ok(map) = self.monitor_frames.lock()
                && let Some(tx) = map.get(&active_idx)
            {
                tx.send_replace(frame);
            }
        }
        if first || dims_changed {
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: Box::new(self.get_info()),
            });
        } else if let Some(telemetry) = telemetry_updated {
            self.broadcast_event(SessionStreamEvent::TelemetryUpdate { telemetry });
        }
    }

    fn connect_direct_vnc_transport(self: &Arc<Self>, conn_id: u64) {
        let latest_host = CONFIG_STORE
            .get_host(&self.host.id)
            .filter(|h| h.protocol == HostProtocol::Vnc)
            .unwrap_or_else(|| self.host.clone());
        let (mut ev_rx, prev_handle) = {
            let mut th = self.transport_handle.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || self.active_conn_id.load(Ordering::SeqCst) != conn_id
            {
                return;
            }
            let prev = th.take();
            let (handle, ev_rx) = connect_direct_vnc(latest_host);
            *th = Some((conn_id, TransportHandle::Vnc(handle)));
            (ev_rx, prev)
        };
        if let Some((_, prev)) = prev_handle {
            prev.close();
        }

        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(ev) = ev_rx.recv().await {
                let Some(sess) = weak.upgrade() else { break };
                if sess.disposed.load(Ordering::Acquire)
                    || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                {
                    break;
                }
                match ev {
                    DirectVncEvent::Ready { width, height, .. } => {
                        let Some(info) = ({
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                None
                            } else {
                                sess.width_atomic.store(width, Ordering::Relaxed);
                                sess.height_atomic.store(height, Ordering::Relaxed);
                                sess.ever_connected.store(true, Ordering::Release);
                                sess.reconnect_cancelled.store(false, Ordering::Release);
                                sess.reconnect_gen.fetch_add(1, Ordering::SeqCst);
                                st.width = width;
                                st.height = height;
                                st.connected = true;
                                sess.connected_atomic.store(true, Ordering::Release);
                                st.connecting = false;
                                st.last_error = None;
                                st.reconnect = None;
                                st.reconnect_attempt = 0;
                                st.telemetry = None;
                                st.fps_window_start = Instant::now();
                                st.fps_window_frames = 0;
                                st.last_frame_at = None;
                                Some(sess.build_session_info_locked(&st))
                            }
                        }) else {
                            break;
                        };
                        sess.reconnect_notify.notify_waiters();
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate { session: Box::new(info) });
                    }
                    DirectVncEvent::Frame(frame) => {
                        sess.ingest_direct_frame(frame);
                    }
                    DirectVncEvent::Resize { width, height } => {
                        sess.width_atomic.store(width, Ordering::Relaxed);
                        sess.height_atomic.store(height, Ordering::Relaxed);
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.width = width;
                            st.height = height;
                        }
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: Box::new(sess.get_info()),
                        });
                    }
                    DirectVncEvent::Clipboard(text) => {
                        if !sess.ingest_remote_clipboard_text(Some(conn_id), text) {
                            break;
                        }
                    }
                    DirectVncEvent::Error(err) => {
                        tracing::warn!("Direct VNC session {} error: {err}", sess.id);
                        let maybe_info = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                break;
                            }
                            sess.connected_atomic.store(false, Ordering::Release);
                            sess.relative_mouse_supported_atomic
                                .store(false, Ordering::Release);
                            sess.pen_input_supported_atomic
                                .store(false, Ordering::Release);
                            sess.precision_gesture_supported_atomic
                                .store(false, Ordering::Release);
                            st.connected = false;
                            st.connecting = false;
                            st.relative_mouse_supported = false;
                            st.pen_input_supported = false;
                            st.precision_gesture_supported = false;
                            st.annotations_supported = false;
                            st.annotations_allowed = false;
                            st.annotations_active = false;
                            st.annotations_captured_in_video = false;
                            st.support_chat_supported = false;
                            st.support_chat_allowed = false;
                            st.remote_shell_supported = false;
                            st.remote_shell_allowed = false;
                            st.file_browser_supported = false;
                            st.file_browser_allowed = false;
                            st.active_transport = None;
                            st.rdp_drive_enabled = false;
                            st.rdp_drive_read_only = false;
                            st.rdp_shared_dir = None;
                            st.approval_pending = None;
                            st.last_error = Some(err.clone());
                            let will_auto_reconnect = sess.ever_connected.load(Ordering::Acquire)
                                && !sess.reconnect_cancelled.load(Ordering::Acquire)
                                && !is_non_recoverable_disconnect_error(&err)
                                && st.reconnect_attempt < AUTO_RECONNECT_MAX_ATTEMPTS;
                            if will_auto_reconnect {
                                None
                            } else {
                                st.reconnect = None;
                                st.remote_update = None;
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        if let Some(info) = maybe_info {
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate { session: Box::new(info) });
                        }
                    }
                    DirectVncEvent::Closed => {
                        sess.handle_transport_closed(conn_id);
                        break;
                    }
                }
            }
        });
    }

    fn connect_direct_rdp_transport(self: &Arc<Self>, conn_id: u64) {
        let mut rdp_host = CONFIG_STORE
            .get_host(&self.host.id)
            .filter(|h| h.protocol == HostProtocol::Rdp)
            .unwrap_or_else(|| self.host.clone());
        let (w, h) = self.dimensions();
        rdp_host.width = Some(w);
        rdp_host.height = Some(h);
        let (mut ev_rx, prev_handle) = {
            let mut th = self.transport_handle.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || self.active_conn_id.load(Ordering::SeqCst) != conn_id
            {
                return;
            }
            let prev = th.take();
            let initial_audio = self.transport_audio_streaming.load(Ordering::SeqCst);
            let scoped_sink = self.audio_sink.scoped(self.active_conn_id.clone(), conn_id);
            let (handle, ev_rx) =
                connect_direct_rdp_with_audio(rdp_host, initial_audio, Some(scoped_sink));
            *th = Some((conn_id, TransportHandle::Rdp(handle)));
            (ev_rx, prev)
        };
        if let Some((_, prev)) = prev_handle {
            prev.close();
        }

        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(ev) = ev_rx.recv().await {
                let Some(sess) = weak.upgrade() else { break };
                if sess.disposed.load(Ordering::Acquire)
                    || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                {
                    break;
                }
                match ev {
                    DirectRdpEvent::Ready {
                        width,
                        height,
                        monitors,
                        active_monitor,
                        multi_monitor_supported,
                        audio_supported,
                        audio_allowed,
                        clipboard_image_supported,
                        rdp_drive_enabled,
                        rdp_drive_read_only,
                        rdp_shared_dir,
                        active_transport,
                        ..
                    } => {
                        let width = width.clamp(1, MAX_DESKTOP_WIDTH);
                        let height = height.clamp(1, MAX_DESKTOP_HEIGHT);
                        let Some((info, resubscribe)) = ({
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                None
                            } else {
                                sess.width_atomic.store(width, Ordering::Relaxed);
                                sess.height_atomic.store(height, Ordering::Relaxed);
                                sess.ever_connected.store(true, Ordering::Release);
                                sess.reconnect_cancelled.store(false, Ordering::Release);
                                sess.reconnect_gen.fetch_add(1, Ordering::SeqCst);
                                st.width = width;
                                st.height = height;
                                st.remote_monitors = monitors;
                                st.active_monitor_index = active_monitor;
                                st.multi_monitor_supported = multi_monitor_supported;
                                st.clipboard_image_supported = clipboard_image_supported;
                                st.rdp_drive_enabled = rdp_drive_enabled;
                                st.rdp_drive_read_only = rdp_drive_read_only;
                                st.rdp_shared_dir = rdp_shared_dir;
                                st.active_transport = Some(active_transport);
                                if !multi_monitor_supported {
                                    st.subscribed_monitors.clear();
                                }
                                let resub = if multi_monitor_supported
                                    && !st.subscribed_monitors.is_empty()
                                {
                                    Some(st.subscribed_monitors.clone())
                                } else {
                                    None
                                };
                                st.connected = true;
                                sess.connected_atomic.store(true, Ordering::Release);
                                st.connecting = false;
                                st.audio_supported = audio_supported;
                                st.audio_allowed = audio_allowed;
                                st.audio_active = false;
                                st.audio_status_message = if !audio_allowed {
                                    Some(
                                        "Audio disabled in RDP host settings. Enable Audio in Edit Host and reconnect."
                                            .into(),
                                    )
                                } else {
                                    None
                                };
                                if !audio_allowed {
                                    sess.transport_audio_streaming.store(false, Ordering::SeqCst);
                                    sess.audio_streaming.store(false, Ordering::SeqCst);
                                }
                                st.last_error = None;
                                st.reconnect = None;
                                st.reconnect_attempt = 0;
                                st.telemetry = None;
                                st.fps_window_start = Instant::now();
                                st.fps_window_frames = 0;
                                st.last_frame_at = None;
                                Some((sess.build_session_info_locked(&st), resub))
                            }
                        }) else {
                            break;
                        };
                        if let Some(subs) = resubscribe {
                            let handle_opt = sess.transport_handle.lock().unwrap().clone();
                            if let Some((cid, handle)) = handle_opt
                                && cid == conn_id
                            {
                                handle.subscribe_monitors(subs);
                            }
                        }
                        sess.reconnect_notify.notify_waiters();
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate { session: Box::new(info) });
                    }
                    DirectRdpEvent::Frame(frame) => {
                        sess.ingest_direct_frame(frame);
                    }
                    DirectRdpEvent::MonitorFrame {
                        monitor_index,
                        frame,
                    } => {
                        sess.ingest_monitor_frame(monitor_index, frame);
                    }
                    DirectRdpEvent::MonitorsChanged {
                        monitors,
                        active_monitor,
                        width,
                        height,
                    } => {
                        let width = width.clamp(1, MAX_DESKTOP_WIDTH);
                        let height = height.clamp(1, MAX_DESKTOP_HEIGHT);
                        let valid_indices: HashSet<u32> =
                            monitors.iter().map(|m| m.index).collect();
                        let label = monitors
                            .iter()
                            .find(|m| m.index == active_monitor)
                            .map(|m| format!("{} ({}×{})", m.name, m.width, m.height))
                            .unwrap_or_else(|| {
                                format!("Monitor {} ({}×{})", active_monitor + 1, width, height)
                            });
                        let Some(info) = ({
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                None
                            } else {
                                sess.width_atomic.store(width, Ordering::Relaxed);
                                sess.height_atomic.store(height, Ordering::Relaxed);
                                st.width = width;
                                st.height = height;
                                st.remote_monitors = monitors;
                                st.active_monitor_index = active_monitor;
                                // Preserve `st.multi_monitor_supported` (transport capability set
                                // at Ready) so single-monitor Pop-Out remains available; prune any
                                // subscribed monitor indices that no longer exist.
                                if valid_indices.len() <= 1 {
                                    st.subscribed_monitors.clear();
                                } else {
                                    st.subscribed_monitors
                                        .retain(|idx| valid_indices.contains(idx));
                                }
                                Some(sess.build_session_info_locked(&st))
                            }
                        }) else {
                            break;
                        };
                        if let Ok(mut map) = sess.monitor_frames.lock() {
                            map.retain(|idx, tx| {
                                if valid_indices.contains(idx) {
                                    true
                                } else if tx.receiver_count() > 0 {
                                    tx.send_replace(Arc::new(RgbaFrame {
                                        width: 1,
                                        height: 1,
                                        data: Arc::new(vec![0, 0, 0, 255]),
                                        seq: 0,
                                    }));
                                    true
                                } else {
                                    false
                                }
                            });
                        }
                        sess.broadcast_event(SessionStreamEvent::AgentHud {
                            text: format!("Active display: {label}"),
                            kind: "info".into(),
                            timestamp: Utc::now().timestamp_millis(),
                        });
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: Box::new(info),
                        });
                    }
                    DirectRdpEvent::Resize { width, height } => {
                        let width = width.clamp(1, MAX_DESKTOP_WIDTH);
                        let height = height.clamp(1, MAX_DESKTOP_HEIGHT);
                        let Some(info) = ({
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                None
                            } else {
                                sess.width_atomic.store(width, Ordering::Relaxed);
                                sess.height_atomic.store(height, Ordering::Relaxed);
                                st.width = width;
                                st.height = height;
                                Some(sess.build_session_info_locked(&st))
                            }
                        }) else {
                            break;
                        };
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: Box::new(info),
                        });
                    }
                    DirectRdpEvent::Clipboard(text) => {
                        if !sess.ingest_remote_clipboard_text(Some(conn_id), text) {
                            break;
                        }
                    }
                    DirectRdpEvent::ClipboardImage(img) => {
                        let meta = ClipboardImageMeta {
                            width: img.width,
                            height: img.height,
                            bytes_len: img.png_bytes.len(),
                            sha256_hex: sha256_hex(&img.png_bytes),
                            updated_at: Utc::now().to_rfc3339(),
                        };
                        let accepted = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                false
                            } else {
                                st.clipboard_image = Some(Arc::new(img));
                                st.clipboard_image_meta = Some(meta.clone());
                                true
                            }
                        };
                        if !accepted {
                            break;
                        }
                        sess.broadcast_event(SessionStreamEvent::ClipboardImageUpdate {
                            meta,
                            from_remote: true,
                        });
                    }
                    DirectRdpEvent::DriveActivity(entry) => {
                        let mut st = sess.state.lock().unwrap();
                        if sess.disposed.load(Ordering::Acquire)
                            || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                        {
                            break;
                        }
                        sess.push_rdp_drive_activity(&mut st, entry);
                    }
                    DirectRdpEvent::AudioStatus {
                        supported,
                        allowed,
                        active,
                        message,
                    } => {
                        // Only force-disable `audio_streaming` when RDP audio is explicitly
                        // disallowed by config (`supported && !allowed`); keep user streaming
                        // intent intact across transient dual-channel `Incompatible` so a fallback
                        // from DVC -> static SVC resumes audio automatically without staying muted.
                        let disable_audio = supported && !allowed;
                        let maybe_info = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                None
                            } else {
                                st.audio_supported = supported;
                                st.audio_allowed = allowed;
                                st.audio_active = active;
                                st.audio_status_message = message;
                                if disable_audio {
                                    sess.transport_audio_streaming.store(false, Ordering::SeqCst);
                                    sess.audio_streaming.store(false, Ordering::SeqCst);
                                }
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        if disable_audio {
                            let th = sess.transport_handle.lock().unwrap();
                            if let Some((cid, ref handle)) = *th
                                && cid == conn_id
                            {
                                handle.set_audio_enabled(false);
                            }
                        }
                        if let Some(info) = maybe_info {
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: Box::new(info),
                            });
                        }
                    }
                    DirectRdpEvent::Error(err) => {
                        tracing::warn!("Direct RDP session {} error: {err}", sess.id);
                        let maybe_info = {
                            let mut st = sess.state.lock().unwrap();
                            if sess.disposed.load(Ordering::Acquire)
                                || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                            {
                                break;
                            }
                            sess.connected_atomic.store(false, Ordering::Release);
                            sess.relative_mouse_supported_atomic
                                .store(false, Ordering::Release);
                            sess.pen_input_supported_atomic
                                .store(false, Ordering::Release);
                            sess.precision_gesture_supported_atomic
                                .store(false, Ordering::Release);
                            st.connected = false;
                            st.connecting = false;
                            st.relative_mouse_supported = false;
                            st.pen_input_supported = false;
                            st.precision_gesture_supported = false;
                            st.annotations_supported = false;
                            st.annotations_allowed = false;
                            st.annotations_active = false;
                            st.annotations_captured_in_video = false;
                            st.support_chat_supported = false;
                            st.support_chat_allowed = false;
                            st.remote_shell_supported = false;
                            st.remote_shell_allowed = false;
                            st.file_browser_supported = false;
                            st.file_browser_allowed = false;
                            st.active_transport = None;
                            st.rdp_drive_enabled = false;
                            st.rdp_drive_read_only = false;
                            st.rdp_shared_dir = None;
                            sess.clear_rdp_drive_activity_locked(&mut st);
                            st.approval_pending = None;
                            st.last_error = Some(err.clone());
                            let will_auto_reconnect = sess.ever_connected.load(Ordering::Acquire)
                                && !sess.reconnect_cancelled.load(Ordering::Acquire)
                                && !is_non_recoverable_disconnect_error(&err)
                                && st.reconnect_attempt < AUTO_RECONNECT_MAX_ATTEMPTS;
                            if will_auto_reconnect {
                                None
                            } else {
                                st.reconnect = None;
                                st.remote_update = None;
                                Some(sess.build_session_info_locked(&st))
                            }
                        };
                        if let Some(info) = maybe_info {
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate { session: Box::new(info) });
                        }
                    }
                    DirectRdpEvent::Closed => {
                        sess.handle_transport_closed(conn_id);
                        break;
                    }
                }
            }
        });
    }

    pub fn forward_raw_to_target(&self, raw: &str) {
        if let Some(ref sb) = self.sandbox {
            sb.lock().unwrap().receive_from_client(raw);
        } else if let Some((_, ref handle)) = *self.transport_handle.lock().unwrap() {
            handle.send_raw_instruction(raw);
        }
    }

    /// Direct target mouse dispatch bypassing wire string encode+parse on Direct VNC/RDP.
    pub fn send_mouse_to_target(&self, x: i32, y: i32, mask: i32) {
        if let Some(ref sb) = self.sandbox {
            sb.lock().unwrap().receive_from_client(&encode_instruction_owned(
                "mouse",
                [x.to_string(), y.to_string(), mask.to_string()],
            ));
        } else if let Some((_, ref handle)) = *self.transport_handle.lock().unwrap() {
            handle.send_mouse(x, y, mask.max(0) as u32);
        }
    }

    /// Direct target key dispatch bypassing wire string encode+parse on Direct VNC/RDP.
    pub fn send_key_to_target(&self, keysym_val: u32, pressed: bool) {
        if let Some(ref sb) = self.sandbox {
            sb.lock().unwrap().receive_from_client(&encode_instruction_owned(
                "key",
                [
                    keysym_val.to_string(),
                    (if pressed { "1" } else { "0" }).to_string(),
                ],
            ));
        } else if let Some((_, ref handle)) = *self.transport_handle.lock().unwrap() {
            handle.send_key(keysym_val, pressed);
        }
    }

    fn ingest_monitor_frame(&self, monitor_index: u32, frame: Arc<RgbaFrame>) {
        if let Ok(map) = self.monitor_frames.lock()
            && let Some(tx) = map.get(&monitor_index)
        {
            tx.send_replace(frame);
        }
    }

    /// Lock-free (on `self.state`) human mouse forwarding for GPUI viewport (respects Watch/Autonomous lock).
    pub fn send_human_mouse(&self, x: i32, y: i32, mask: i32) {
        self.last_activity_ms
            .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        let mode = control_mode_from_u8(self.control_mode_atomic.load(Ordering::Relaxed));
        if matches!(mode, ControlMode::Watch | ControlMode::Autonomous) {
            return;
        }
        self.coop.record_human_mouse(mask);
        let (w, h) = self.dimensions();
        let max_x = w.clamp(1, i32::MAX as u32) as i32 - 1;
        let max_y = h.clamp(1, i32::MAX as u32) as i32 - 1;
        let cx = x.clamp(0, max_x);
        let cy = y.clamp(0, max_y);
        self.send_mouse_to_target(cx, cy, mask);
    }

    /// Lock-free (on `self.state`) human mouse wheel forwarding for GPUI viewport.
    /// `delta_y` uses Win32 `MOUSEEVENTF_WHEEL` sign convention (`+120` = scroll up, `-120` = scroll down).
    pub fn send_human_wheel(&self, x: i32, y: i32, mask: i32, delta_y: i16, delta_x: i16) {
        self.last_activity_ms
            .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        let mode = control_mode_from_u8(self.control_mode_atomic.load(Ordering::Relaxed));
        if matches!(mode, ControlMode::Watch | ControlMode::Autonomous) {
            return;
        }
        if delta_y != 0 || delta_x != 0 {
            self.coop.record_human_input();
        } else {
            self.coop.record_human_mouse(mask);
        }
        let (w, h) = self.dimensions();
        let max_x = w.clamp(1, i32::MAX as u32) as i32 - 1;
        let max_y = h.clamp(1, i32::MAX as u32) as i32 - 1;
        let cx = x.clamp(0, max_x);
        let cy = y.clamp(0, max_y);
        let handled = self
            .transport_handle
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, h)| h.send_wheel(cx, cy, mask.max(0) as u32, delta_y, delta_x))
            .unwrap_or(false);
        if !handled && delta_y != 0 {
            let wheel_bit = if delta_y > 0 { 8 } else { 16 };
            let ticks = (delta_y.unsigned_abs() / 120).clamp(1, 5);
            for _ in 0..ticks {
                self.send_mouse_to_target(cx, cy, mask | wheel_bit);
                self.send_mouse_to_target(cx, cy, mask);
            }
        }
    }

    /// Per-monitor mouse forwarding (`0x2C MonitorMouseEvent`) for Side-by-Side & Pop-Out views.
    /// Falls back cleanly to primary `send_human_mouse` on legacy hosts for the active monitor.
    pub fn send_human_mouse_on_monitor(&self, monitor_index: u32, x: i32, y: i32, mask: i32) {
        self.last_activity_ms
            .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        let mode = control_mode_from_u8(self.control_mode_atomic.load(Ordering::Relaxed));
        if matches!(mode, ControlMode::Watch | ControlMode::Autonomous) {
            return;
        }
        self.coop.record_human_mouse(mask);
        let (multi_supported, active_idx, mon_dims) = {
            let st = self.state.lock().unwrap();
            let dims = st
                .remote_monitors
                .iter()
                .find(|m| m.index == monitor_index)
                .map(|m| (m.width, m.height));
            (st.multi_monitor_supported, st.active_monitor_index, dims)
        };
        let (w, h) = mon_dims.unwrap_or_else(|| self.dimensions());
        let max_x = w.clamp(1, i32::MAX as u32) as i32 - 1;
        let max_y = h.clamp(1, i32::MAX as u32) as i32 - 1;
        let cx = x.clamp(0, max_x);
        let cy = y.clamp(0, max_y);
        if multi_supported {
            let handle_opt = self.transport_handle.lock().unwrap().clone();
            if let Some((_, handle)) = handle_opt {
                handle.send_monitor_mouse(monitor_index, cx, cy, mask.max(0) as u32, 0, 0);
            }
        } else if monitor_index == active_idx {
            self.send_mouse_to_target(cx, cy, mask);
        }
    }

    /// Per-monitor wheel forwarding (`0x2C MonitorMouseEvent`) for Side-by-Side & Pop-Out views.
    pub fn send_human_wheel_on_monitor(
        &self,
        monitor_index: u32,
        x: i32,
        y: i32,
        mask: i32,
        delta_y: i16,
        delta_x: i16,
    ) {
        self.last_activity_ms
            .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        let mode = control_mode_from_u8(self.control_mode_atomic.load(Ordering::Relaxed));
        if matches!(mode, ControlMode::Watch | ControlMode::Autonomous) {
            return;
        }
        if delta_y != 0 || delta_x != 0 {
            self.coop.record_human_input();
        } else {
            self.coop.record_human_mouse(mask);
        }
        let (multi_supported, active_idx, mon_dims) = {
            let st = self.state.lock().unwrap();
            let dims = st
                .remote_monitors
                .iter()
                .find(|m| m.index == monitor_index)
                .map(|m| (m.width, m.height));
            (st.multi_monitor_supported, st.active_monitor_index, dims)
        };
        let (w, h) = mon_dims.unwrap_or_else(|| self.dimensions());
        let max_x = w.clamp(1, i32::MAX as u32) as i32 - 1;
        let max_y = h.clamp(1, i32::MAX as u32) as i32 - 1;
        let cx = x.clamp(0, max_x);
        let cy = y.clamp(0, max_y);
        if multi_supported {
            let handle_opt = self.transport_handle.lock().unwrap().clone();
            if let Some((_, handle)) = handle_opt {
                handle.send_monitor_mouse(
                    monitor_index,
                    cx,
                    cy,
                    mask.max(0) as u32,
                    delta_y,
                    delta_x,
                );
            }
        } else if monitor_index == active_idx {
            self.send_human_wheel(cx, cy, mask, delta_y, delta_x);
        }
    }

    /// Lock-free (on `self.state`) human-only raw relative mouse forwarding (`0x36 RelativeMouseEvent`).
    /// Strictly gated on human input mode, live connection, host `input_allowed`, and negotiated
    /// `relative_mouse_supported`. Never exposed via MCP or autonomous AI Co-Pilot.
    pub fn send_human_relative_mouse(
        &self,
        dx: i32,
        dy: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    ) -> bool {
        if self.disposed.load(Ordering::Acquire)
            || !self.connected_atomic.load(Ordering::Acquire)
            || !self.input_allowed_atomic.load(Ordering::Acquire)
            || !self.relative_mouse_supported_atomic.load(Ordering::Acquire)
        {
            return false;
        }
        let mode = control_mode_from_u8(self.control_mode_atomic.load(Ordering::Acquire));
        if matches!(mode, ControlMode::Watch | ControlMode::Autonomous) {
            return false;
        }
        self.last_activity_ms
            .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        let clean_mask = button_mask & crate::desktop::native_proto::RELATIVE_MOUSE_BUTTON_MASK;
        if clean_mask != 0 {
            self.coop.record_human_mouse(i32::from(clean_mask));
        } else {
            self.coop.record_human_mouse(0);
            if dx != 0 || dy != 0 || wheel_delta_y != 0 || wheel_delta_x != 0 {
                self.coop.record_human_input();
            }
        }
        self.transport_handle
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, h)| h.send_relative_mouse(dx, dy, clean_mask, wheel_delta_y, wheel_delta_x))
            .unwrap_or(false)
    }

    /// Releases any held relative-mouse buttons (including X1/X2) by sending a zero-delta,
    /// zero-button `0x36 RelativeMouseEvent`. Intentionally permitted immediately after a mode
    /// transition into `Watch` or `Autonomous` so async unlock teardown never leaves host buttons
    /// stuck pressed.
    pub fn release_human_relative_mouse_buttons(&self) -> bool {
        if self.disposed.load(Ordering::Acquire)
            || !self.connected_atomic.load(Ordering::Acquire)
            || !self.input_allowed_atomic.load(Ordering::Acquire)
            || !self.relative_mouse_supported_atomic.load(Ordering::Acquire)
        {
            return false;
        }
        self.coop.record_human_mouse(0);
        self.transport_handle
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, h)| h.send_relative_mouse(0, 0, 0, 0, 0))
            .unwrap_or(false)
    }

    /// Lock-free (on `self.state`) human-only stylus pen forwarding (`0x37 PenEvent`).
    /// Strictly gated on human input mode, live connection, host `input_allowed`, and negotiated
    /// `pen_input_supported`. Never exposed via MCP or autonomous AI Co-Pilot.
    pub fn send_human_pen(&self, event: crate::types::NativePenEvent) -> bool {
        if self.disposed.load(Ordering::Acquire)
            || !self.connected_atomic.load(Ordering::Acquire)
            || !self.input_allowed_atomic.load(Ordering::Acquire)
            || !self.pen_input_supported_atomic.load(Ordering::Acquire)
        {
            return false;
        }
        let mode = control_mode_from_u8(self.control_mode_atomic.load(Ordering::Acquire));
        if matches!(mode, ControlMode::Watch | ControlMode::Autonomous) {
            return false;
        }
        let clean = event.sanitized();
        self.last_activity_ms
            .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        if clean.phase.is_contact_mutation() {
            self.coop.record_human_input();
        }
        self.transport_handle
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, h)| h.send_pen_event(clean))
            .unwrap_or(false)
    }

    /// Cancels/lifts an active remote pen contact even right after switching into `Watch` or
    /// `Autonomous` mode so async subclass teardown never leaves a stylus stroke stuck down.
    pub fn release_human_pen(&self, monitor_index: u32, x: i32, y: i32) -> bool {
        if self.disposed.load(Ordering::Acquire)
            || !self.connected_atomic.load(Ordering::Acquire)
            || !self.input_allowed_atomic.load(Ordering::Acquire)
            || !self.pen_input_supported_atomic.load(Ordering::Acquire)
        {
            return false;
        }
        self.transport_handle
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, h)| {
                h.send_pen_event(crate::types::NativePenEvent {
                    monitor_index,
                    x,
                    y,
                    phase: crate::types::PenPhase::Cancel,
                    pen_flags: 0,
                    pressure: 0,
                    tilt_x: 0,
                    tilt_y: 0,
                    rotation: 0,
                })
            })
            .unwrap_or(false)
    }

    /// Lock-free (on `self.state`) human-only trackpad pinch-to-zoom forwarding (`0x38`).
    /// Strictly gated on human input mode, live connection, host `input_allowed`, and negotiated
    /// `precision_gesture_supported`. Never exposed via MCP or autonomous AI Co-Pilot.
    pub fn send_human_pinch(&self, event: crate::types::NativePinchGestureEvent) -> bool {
        if self.disposed.load(Ordering::Acquire)
            || !self.connected_atomic.load(Ordering::Acquire)
            || !self.input_allowed_atomic.load(Ordering::Acquire)
            || !self.precision_gesture_supported_atomic.load(Ordering::Acquire)
        {
            return false;
        }
        let mode = control_mode_from_u8(self.control_mode_atomic.load(Ordering::Acquire));
        if matches!(mode, ControlMode::Watch | ControlMode::Autonomous) {
            return false;
        }
        let clean = event.sanitized();
        self.last_activity_ms
            .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        self.coop.record_human_input();
        self.transport_handle
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, h)| h.send_pinch_gesture(clean))
            .unwrap_or(false)
    }

    /// Terminates an in-flight pinch gesture (`PinchPhase::Cancel`) even right after switching
    /// into `Watch` or `Autonomous` mode so synthetic touch contacts or virtual `Ctrl` never stick.
    pub fn release_human_pinch(&self, monitor_index: u32, x: i32, y: i32, flags: u8) -> bool {
        if self.disposed.load(Ordering::Acquire)
            || !self.connected_atomic.load(Ordering::Acquire)
            || !self.input_allowed_atomic.load(Ordering::Acquire)
            || !self.precision_gesture_supported_atomic.load(Ordering::Acquire)
        {
            return false;
        }
        self.transport_handle
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, h)| {
                h.send_pinch_gesture(crate::types::NativePinchGestureEvent {
                    monitor_index,
                    x,
                    y,
                    phase: crate::types::PinchPhase::Cancel,
                    flags,
                    scale_delta_ppm: 0,
                })
            })
            .unwrap_or(false)
    }

    /// Lock-free (on `self.state`) human key forwarding for GPUI viewport (respects Watch/Autonomous lock).
    pub fn send_human_key(&self, pressed: bool, keysym_val: u32) {
        self.last_activity_ms
            .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        let mode = control_mode_from_u8(self.control_mode_atomic.load(Ordering::Relaxed));
        if matches!(mode, ControlMode::Watch | ControlMode::Autonomous) {
            return;
        }
        self.coop.record_human_input();
        self.send_key_to_target(keysym_val, pressed);
    }

    /// Unconditionally releases a human-pressed modifier/key (strictly `pressed = false`) during
    /// teardown (such as legacy pinch `Ctrl` release on mode transition into `Watch` / `Autonomous`).
    /// Still fails closed when disposed, disconnected, or `!input_allowed`.
    pub fn release_human_key(&self, keysym_val: u32) -> bool {
        if self.disposed.load(Ordering::Acquire)
            || !self.connected_atomic.load(Ordering::Acquire)
            || !self.input_allowed_atomic.load(Ordering::Acquire)
        {
            return false;
        }
        self.send_key_to_target(keysym_val, false);
        true
    }

    pub fn attach_stream_tunnel(
        self: &Arc<Self>,
    ) -> (mpsc::Receiver<String>, mpsc::Sender<String>, TunnelDropGuard) {
        let (out_tx, out_rx) = mpsc::channel::<String>(BROWSER_TUNNEL_CHANNEL_CAPACITY);
        let (in_tx, mut in_rx) = mpsc::channel::<String>(BROWSER_TUNNEL_CHANNEL_CAPACITY);
        let tunnel_id = self.next_tunnel_id.fetch_add(1, Ordering::Relaxed) + 1;

        *self.browser_stream_tx.lock().unwrap() = Some((tunnel_id, out_tx.clone()));
        self.browser_attached_count.fetch_add(1, Ordering::SeqCst);

        let _ = out_tx.try_send(encode_instruction_owned("", [self.id.as_str()]));

        if let Some(ref sb) = self.sandbox {
            self.state.lock().unwrap().connected = true;
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: Box::new(self.get_info()),
            });
            let mut sb_guard = sb.lock().unwrap();
            sb_guard.set_wire_stream_enabled(true);
            sb_guard.start();
        } else {
            let should_connect = {
                let st = self.state.lock().unwrap();
                !self.disposed.load(Ordering::Acquire)
                    && !self.reconnect_cancelled.load(Ordering::Acquire)
                    && st.reconnect.is_none()
                    && !st.connected
                    && !st.connecting
            };
            if should_connect {
                self.ensure_remote_connection();
            }
            // Single-flight coalescing JPEG frame pusher for browser /ws/stream with deadline pacing
            let weak_push = Arc::downgrade(self);
            let push_tx = out_tx.clone();
            let host_name = self.host.name.clone();
            let mut frame_rx = self.frame_tx.subscribe();
            tokio::spawn(async move {
                if push_tx
                    .send(encode_instruction_owned("name", [host_name.as_str()]))
                    .await
                    .is_err()
                {
                    return;
                }
                let mut stream_seq: i32 = 8000;
                let mut last_dims: (u32, u32) = (0, 0);
                let mut last_pushed_seq: u64 = 0;

                loop {
                    let Some(sess) = weak_push.upgrade() else {
                        break;
                    };
                    if sess.disposed.load(Ordering::Acquire) || push_tx.is_closed() {
                        break;
                    }
                    let is_current_tunnel = sess
                        .browser_stream_tx
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|(id, _)| *id == tunnel_id))
                        .unwrap_or(false);
                    if !is_current_tunnel {
                        break;
                    }

                    let frame = frame_rx.borrow_and_update().clone();
                    if sess.has_frame.load(Ordering::Acquire) && frame.seq != last_pushed_seq {
                        let frame_start = Instant::now();
                        last_pushed_seq = frame.seq;
                        let fw = frame.width;
                        let fh = frame.height;
                        let jpeg_res = tokio::task::spawn_blocking(move || {
                            encode_rgba_as_jpeg(frame.width, frame.height, &frame.data, 78)
                        })
                        .await;
                        if push_tx.is_closed() || sess.disposed.load(Ordering::Acquire) {
                            break;
                        }
                        if let Ok(Ok(jpeg)) = jpeg_res {
                            if last_dims != (fw, fh) {
                                last_dims = (fw, fh);
                                if push_tx
                                    .send(encode_instruction_owned(
                                        "size",
                                        ["0".to_string(), fw.to_string(), fh.to_string()],
                                    ))
                                    .await
                                    .is_err()
                                {
                                    return;
                                }
                            }
                            let idx = stream_seq;
                            stream_seq = stream_seq.wrapping_add(1);
                            if stream_seq < 8000 {
                                stream_seq = 8000;
                            }
                            for raw in encode_image_stream(idx, 0, "image/jpeg", 0, 0, &jpeg, 6048) {
                                if push_tx.send(raw).await.is_err() {
                                    return;
                                }
                            }
                            if push_tx
                                .send(encode_instruction_owned(
                                    "sync",
                                    [Utc::now().timestamp_millis().to_string()],
                                ))
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                        // Deadline-based ~30 FPS pacing so slow JPEG encodes don't double-penalize latency
                        let remaining_pace =
                            Duration::from_millis(33).saturating_sub(frame_start.elapsed());
                        if !remaining_pace.is_zero() {
                            tokio::time::sleep(remaining_pace).await;
                        }
                        if frame_rx.borrow().seq != last_pushed_seq {
                            continue;
                        }
                    }

                    if frame_rx.changed().await.is_err() {
                        break;
                    }
                }
            });
        }

        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: Box::new(self.get_info()),
        });

        let weak = Arc::downgrade(self);
        let out_tx_clone = out_tx.clone();
        tokio::spawn(async move {
            let mut parser = InstructionParser::new();
            while let Some(raw) = in_rx.recv().await {
                let Some(sess) = weak.upgrade() else { break };
                sess.last_activity_ms
                    .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
                for instr in parser.receive(&raw) {
                    if instr.opcode.is_empty() {
                        if instr.args.first().map(|s| s.as_str()) == Some("ping") {
                            let ts = instr
                                .args
                                .get(1)
                                .cloned()
                                .unwrap_or_else(|| Utc::now().timestamp_millis().to_string());
                            let _ = out_tx_clone.try_send(encode_instruction_owned("", ["ping", &ts]));
                        }
                        continue;
                    }
                    let is_human_input = instr.opcode == "mouse" || instr.opcode == "key";
                    let mode = control_mode_from_u8(sess.control_mode_atomic.load(Ordering::Relaxed));
                    if is_human_input && matches!(mode, ControlMode::Watch | ControlMode::Autonomous) {
                        continue;
                    }
                    match instr.opcode.as_str() {
                        "mouse" => {
                            if let (Some(Ok(x)), Some(Ok(y)), Some(Ok(m))) = (
                                instr.args.first().map(|s| s.parse::<i32>()),
                                instr.args.get(1).map(|s| s.parse::<i32>()),
                                instr.args.get(2).map(|s| s.parse::<i32>()),
                            ) {
                                sess.coop.record_human_mouse(m);
                                sess.send_mouse_to_target(x, y, m);
                            }
                        }
                        "key" => {
                            if let (Some(Ok(ks)), Some(p)) = (
                                instr.args.first().map(|s| s.parse::<u32>()),
                                instr.args.get(1).map(|s| s == "1"),
                            ) {
                                sess.coop.record_human_input();
                                sess.send_key_to_target(ks, p);
                            }
                        }
                        "size" => {
                            if let (Some(Ok(w)), Some(Ok(h))) = (
                                instr.args.first().map(|s| s.parse::<u32>()),
                                instr.args.get(1).map(|s| s.parse::<u32>()),
                            ) && w >= 640
                                && h >= 480
                            {
                                sess.request_resize(w, h);
                            }
                        }
                        _ => {
                            sess.forward_raw_to_target(&instr.raw);
                        }
                    }
                }
            }
        });

        let guard = TunnelDropGuard {
            session: Arc::downgrade(self),
            tunnel_id,
        };
        (out_rx, in_tx, guard)
    }

    pub fn handle_event_client_message(&self, msg: &serde_json::Value) {
        let Some(kind) = msg.get("type").and_then(|v| v.as_str()) else {
            return;
        };
        match kind {
            "screenshot_response" => {
                if let Some(req_id) = msg.get("requestId").and_then(|v| v.as_str())
                    && let Some(tx) = self.pending_screenshots.lock().unwrap().remove(req_id) {
                        if let Some(data_url) = msg.get("dataUrl").and_then(|v| v.as_str())
                            && let Some((_, b64)) = data_url.split_once(',')
                                && let Ok(bytes) = STANDARD.decode(b64) {
                                    let _ = tx.send(Ok(bytes));
                                    return;
                                }
                        let _ = tx.send(Err("Invalid screenshot payload from browser".into()));
                    }
            }
            "set_control_mode" => {
                if let Some(mode_val) = msg.get("mode")
                    && let Ok(mode) = serde_json::from_value::<ControlMode>(mode_val.clone()) {
                        self.set_control_mode(mode);
                    }
            }
            "set_mcp_approval_mode" => {
                if let Some(mode_val) = msg.get("mode")
                    && let Ok(mode) = serde_json::from_value::<McpApprovalMode>(mode_val.clone()) {
                        self.set_mcp_approval_mode(mode);
                    }
            }
            _ => {}
        }
    }

    // ==================== Programmatic Agent Control ====================

    pub fn resolve_region(
        &self,
        region: Option<ScreenRegion>,
        region_name: Option<&str>,
    ) -> Result<Option<ScreenRegion>, String> {
        if let Some(r) = region {
            return Ok(Some(r));
        }
        let Some(name) = region_name.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let latest_host = CONFIG_STORE
            .get_host(&self.host.id)
            .unwrap_or_else(|| self.host.clone());
        let saved = latest_host.saved_regions.unwrap_or_default();
        let target_lower = name.to_lowercase();
        if let Some(m) = saved.iter().find(|r| r.name.to_lowercase() == target_lower) {
            return Ok(Some(ScreenRegion {
                x: m.x,
                y: m.y,
                width: m.width,
                height: m.height,
            }));
        }
        let avail: Vec<String> = saved.into_iter().map(|r| r.name).collect();
        let hint = if avail.is_empty() {
            " Save a region first via desktop_regions or Controls.".to_string()
        } else {
            format!(" Available: {}", avail.join(", "))
        };
        Err(format!(
            "Saved region \"{name}\" not found on host \"{}\".{hint}",
            latest_host.name
        ))
    }

    pub async fn capture_raw_rgba(&self) -> Result<Arc<RgbaFrame>, String> {
        if self.sandbox.is_some() || self.has_frame.load(Ordering::Acquire) {
            return Ok(self.frame_tx.borrow().clone());
        }
        let has_transport = self.transport_handle.lock().unwrap().is_some();
        if has_transport {
            let mut rx = self.frame_tx.subscribe();
            let deadline = tokio::time::Instant::now() + Duration::from_millis(3500);
            while !self.disposed.load(Ordering::Acquire) {
                if self.has_frame.load(Ordering::Acquire) {
                    return Ok(self.frame_tx.borrow().clone());
                }
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    break;
                }
                match tokio::time::timeout(deadline - now, rx.changed()).await {
                    Ok(Ok(())) => {
                        if self.has_frame.load(Ordering::Acquire) {
                            return Ok(rx.borrow_and_update().clone());
                        }
                    }
                    _ => break,
                }
            }
        }
        Err("No live framebuffer available yet for this session.".to_string())
    }

    pub async fn capture_raw_png(&self) -> Result<Vec<u8>, String> {
        let frame = self.capture_raw_rgba().await?;
        tokio::task::spawn_blocking(move || {
            encode_rgba_as_png(frame.width, frame.height, &frame.data)
        })
        .await
        .map_err(|e| format!("PNG encode task failed: {e}"))?
    }

    pub async fn capture_screenshot(
        &self,
        with_grid: bool,
        max_width: Option<u32>,
        region: Option<ScreenRegion>,
        region_name: Option<&str>,
        grid_step: Option<u32>,
    ) -> Result<CapturedScreenshot, String> {
        self.capture_screenshot_with_frame(with_grid, max_width, region, region_name, grid_step)
            .await
            .map(|(shot, _, _)| shot)
    }

    /// Captures a PNG screenshot paired with the EXACT `Arc<RgbaFrame>` that was encoded and the
    /// pre-capture `input_epoch` read immediately before snapshotting `frame_tx`, guaranteeing zero
    /// mismatch between the LLM/MCP image, `frameSeq`, `inputEpoch`, and region pixel diffs.
    pub async fn capture_screenshot_with_frame(
        &self,
        with_grid: bool,
        max_width: Option<u32>,
        region: Option<ScreenRegion>,
        region_name: Option<&str>,
        grid_step: Option<u32>,
    ) -> Result<(CapturedScreenshot, Arc<RgbaFrame>, u64), String> {
        let resolved_region = self.resolve_region(region, region_name)?;
        let input_epoch = self.coop.input_epoch();
        let frame = self.capture_raw_rgba().await?;
        let frame_for_encode = frame.clone();
        let (dw, dh) = self.dimensions();
        let shot = tokio::task::spawn_blocking(move || {
            render_screenshot_from_rgba(
                &frame_for_encode,
                dw,
                dh,
                resolved_region,
                with_grid,
                max_width,
                grid_step,
            )
        })
        .await
        .map_err(|e| format!("Screenshot encode task failed: {e}"))??;
        Ok((shot, frame, input_epoch))
    }

    /// Inspects the remote desktop's semantic UI tree (Win32 `IUIAutomation` on Versyx Native
    /// hosts, structured widget tree on Sandbox) and optionally enriches or falls back with local
    /// offline Windows OCR (`Windows.Media.Ocr.OcrEngine`) against the live in-memory framebuffer.
    pub async fn inspect_ui(&self, opts: UiInspectOptions) -> Result<UiInspectResult, String> {
        self.inspect_ui_internal(opts, true).await
    }

    async fn inspect_ui_internal(
        &self,
        opts: UiInspectOptions,
        cache_snapshot: bool,
    ) -> Result<UiInspectResult, String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is disposed.".into());
        }
        let started_at = Instant::now();
        let (dw, dh) = self.dimensions();
        let resolved_region = self.resolve_region(opts.region, opts.region_name.as_deref())?;
        let resolved_region = match resolved_region {
            Some(r) => Some(normalize_region(
                PartialRegion {
                    x: r.x as f64,
                    y: r.y as f64,
                    width: r.width as f64,
                    height: r.height as f64,
                },
                dw,
                dh,
            )?),
            None => None,
        };

        let (point_x, point_y) = if opts.scope == UiInspectScope::Point {
            let px = opts
                .point_x
                .ok_or_else(|| "scope \"point\" requires pointX and pointY coordinates.".to_string())?;
            let py = opts
                .point_y
                .ok_or_else(|| "scope \"point\" requires pointX and pointY coordinates.".to_string())?;
            let max_x = dw.clamp(1, i32::MAX as u32) as i32 - 1;
            let max_y = dh.clamp(1, i32::MAX as u32) as i32 - 1;
            (Some(px.clamp(0, max_x)), Some(py.clamp(0, max_y)))
        } else {
            (None, None)
        };

        let max_depth = opts
            .max_depth
            .unwrap_or(DEFAULT_UI_MAX_DEPTH)
            .clamp(1, MAX_UI_DEPTH);
        let max_nodes = opts
            .max_nodes
            .unwrap_or(DEFAULT_UI_MAX_NODES)
            .clamp(1, MAX_UI_NODES);
        let uia_req = UiTreeRequestPayload {
            request_id: 0,
            scope: opts.scope,
            max_depth,
            max_nodes,
            include_offscreen: opts.include_offscreen,
            point_x,
            point_y,
            region: resolved_region,
        }
        .sanitized();

        let mut uia_source: Option<&'static str> = None;
        let mut desktop_name: Option<String> = None;
        let mut window_title: Option<String> = None;
        let mut process_name: Option<String> = None;
        let mut focused_node_id: Option<String> = None;
        let mut truncated = false;
        let mut raw_nodes = Vec::new();
        let mut uia_error: Option<String> = None;

        if let Some(ref sb) = self.sandbox {
            let resp = sb.lock().unwrap().inspect_ui_tree(&uia_req).sanitized();
            uia_source = Some("sandbox");
            desktop_name = resp.desktop_name;
            window_title = resp.window_title;
            process_name = resp.process_name;
            focused_node_id = resp.focused_node_id;
            truncated = resp.truncated;
            raw_nodes = resp.nodes;
        } else if self.host.protocol == HostProtocol::Native {
            let native_handle = self
                .transport_handle
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|(cid, h)| match h {
                    TransportHandle::Native(nh) => Some((*cid, (**nh).clone())),
                    _ => None,
                });
            let (connected, supported) = {
                let st = self.state.lock().unwrap();
                (st.connected, st.ui_automation_supported)
            };
            if !connected || native_handle.is_none() {
                uia_error = Some("Versyx Native session is not connected.".into());
            } else if !supported {
                uia_error = Some(
                    "Remote host does not support native UI Automation (upgrade VersyxDesk-Host to v0.1.9+)."
                        .into(),
                );
            } else if let Some((conn_id, handle)) = native_handle {
                match handle
                    .inspect_ui(uia_req, Duration::from_millis(3_500))
                    .await
                {
                    Ok(resp) => {
                        let resp = resp.sanitized();
                        desktop_name = resp.desktop_name;
                        if resp.ok {
                            self.sync_ui_automation_allowed(conn_id, true);
                            uia_source = Some("uia");
                            window_title = resp.window_title;
                            process_name = resp.process_name;
                            focused_node_id = resp.focused_node_id;
                            truncated = resp.truncated;
                            raw_nodes = resp.nodes;
                        } else {
                            let err_msg = resp
                                .error
                                .unwrap_or_else(|| "Remote host UI inspection failed.".into());
                            let lower = err_msg.to_ascii_lowercase();
                            if lower.contains("disabled")
                                && (lower.contains("host") || lower.contains("permission"))
                            {
                                self.sync_ui_automation_allowed(conn_id, false);
                            }
                            uia_error = Some(err_msg);
                        }
                    }
                    Err(err) => {
                        uia_error = Some(err);
                    }
                }
            }
        } else {
            uia_error = Some(
                "Native UI Automation requires a Versyx Native host (using local Windows OCR fallback)."
                    .into(),
            );
        }

        // Check sparsity against region-scoped nodes (before text/role filtering) so zooming into a
        // canvas/WebGL region inside a UIA-rich window still triggers Auto OCR without running OCR
        // spuriously when a text query simply matches zero buttons in a native dialog.
        // For `scope: "point"`, a successful UIA hit returns 1-3 elements by design, so treat it as
        // non-sparse whenever at least one informative element matched at the target point.
        let region_nodes = if resolved_region.is_some() {
            filter_ui_nodes(raw_nodes, resolved_region.as_ref(), None, None)
        } else {
            raw_nodes
        };
        let uia_sparse = if uia_source.is_none() {
            true
        } else if opts.scope == UiInspectScope::Point {
            !region_nodes.iter().any(|n| {
                !matches!(
                    n.role.as_str(),
                    "window" | "pane" | "group" | "titlebar" | "scrollbar" | "separator"
                ) && (!n.name.is_empty()
                    || n.value.is_some()
                    || n.focused
                    || matches!(
                        n.role.as_str(),
                        "button" | "edit" | "checkbox" | "radio" | "combobox" | "hyperlink" | "menuitem"
                    ))
            })
        } else {
            is_sparse_ui_tree(&region_nodes)
        };
        let nodes = filter_ui_nodes(
            region_nodes,
            None,
            opts.filter_text.as_deref(),
            opts.roles.as_deref(),
        );
        if let Some(ref fid) = focused_node_id
            && !nodes.iter().any(|n| n.id == *fid)
        {
            focused_node_id = None;
        }

        // When the host explicitly paused screen capture (privacy shield), do not run Auto OCR
        // against a stale pre-pause framebuffer (still honor explicit `OcrFallbackMode::Always`).
        let host_screen_paused = uia_error
            .as_deref()
            .is_some_and(|e| e.to_ascii_lowercase().contains("screen capture is paused"));
        let should_run_ocr = match opts.ocr_fallback {
            OcrFallbackMode::Always => true,
            OcrFallbackMode::Off => false,
            OcrFallbackMode::Auto => uia_sparse && !host_screen_paused,
        };

        let mut ocr_lines = Vec::new();
        let mut ocr_language = None;
        let mut ocr_error = None;
        let mut ocr_succeeded = false;

        if should_run_ocr {
            let can_grab_frame = self.sandbox.is_some()
                || self.has_frame.load(Ordering::Acquire)
                || self.state.lock().unwrap().connected;
            if !can_grab_frame {
                ocr_error = Some("No live framebuffer available for local OCR.".into());
            } else {
                match self.capture_raw_rgba().await {
                    Ok(frame) => {
                        let include_words = opts.ocr_include_words;
                        // For `scope: "point"` without an explicit `region`, crop a local
                        // neighborhood around `(pointX, pointY)` so OCR stays fast and focused
                        // instead of dumping every line on the entire desktop.
                        let crop = resolved_region.or_else(|| {
                            if opts.scope == UiInspectScope::Point
                                && let (Some(px), Some(py)) = (point_x, point_y)
                            {
                                let half_w = 240i32;
                                let half_h = 100i32;
                                let x0 = px.saturating_sub(half_w).max(0) as u32;
                                let y0 = py.saturating_sub(half_h).max(0) as u32;
                                let x1 = px
                                    .saturating_add(half_w)
                                    .min(frame.width.saturating_sub(1) as i32)
                                    .max(x0 as i32) as u32;
                                let y1 = py
                                    .saturating_add(half_h)
                                    .min(frame.height.saturating_sub(1) as i32)
                                    .max(y0 as i32) as u32;
                                Some(ScreenRegion {
                                    x: x0,
                                    y: y0,
                                    width: x1.saturating_sub(x0).saturating_add(1),
                                    height: y1.saturating_sub(y0).saturating_add(1),
                                })
                            } else {
                                None
                            }
                        });
                        match tokio::task::spawn_blocking(move || {
                            run_local_windows_ocr(&frame, crop, include_words)
                        })
                        .await
                        {
                            Ok(Ok(out)) => {
                                ocr_succeeded = true;
                                ocr_language = Some(out.language);
                                let mut lines = filter_ocr_lines(
                                    out.lines,
                                    opts.filter_text.as_deref(),
                                );
                                if opts.scope == UiInspectScope::Point
                                    && resolved_region.is_none()
                                    && let (Some(px), Some(py)) = (point_x, point_y)
                                {
                                    let pt_region = ScreenRegion {
                                        x: px.max(0) as u32,
                                        y: py.max(0) as u32,
                                        width: 1,
                                        height: 1,
                                    };
                                    let exact: Vec<_> = lines
                                        .iter()
                                        .filter(|l| l.rect.intersects_region(&pt_region))
                                        .cloned()
                                        .collect();
                                    if !exact.is_empty() {
                                        lines = exact;
                                    }
                                }
                                ocr_lines = lines;
                            }
                            Ok(Err(err)) => {
                                ocr_error = Some(err);
                            }
                            Err(err) => {
                                ocr_error = Some(format!("Local Windows OCR task failed: {err}"));
                            }
                        }
                    }
                    Err(err) => {
                        ocr_error = Some(err);
                    }
                }
            }
        }

        let source = match (uia_source, ocr_succeeded) {
            (Some("sandbox"), true) => "sandbox+ocr",
            (Some("sandbox"), false) => "sandbox",
            (Some(_), true) => "uia+ocr",
            (Some(_), false) => "uia",
            (None, true) => "ocr",
            (None, false) => "unavailable",
        }
        .to_string();

        let (final_dw, final_dh) = self.dimensions();
        let result = UiInspectResult {
            source,
            desktop_width: final_dw,
            desktop_height: final_dh,
            desktop_name,
            window_title,
            process_name,
            focused_node_id,
            node_count: nodes.len(),
            truncated,
            elapsed_ms: started_at.elapsed().as_millis() as u64,
            nodes,
            ocr_lines,
            ocr_language,
            uia_error,
            ocr_error,
        };
        if cache_snapshot && !result.nodes.is_empty() && opts.scope != UiInspectScope::Point {
            let mut st = self.state.lock().unwrap();
            st.ui_snapshots.push_front(CachedUiSnapshot {
                scope: opts.scope,
                max_depth,
                max_nodes,
                result: result.clone(),
                captured_at: Instant::now(),
            });
            while st.ui_snapshots.len() > MAX_CACHED_UI_SNAPSHOTS {
                st.ui_snapshots.pop_back();
            }
        }
        Ok(result)
    }

    /// Resolves a semantic [`UiElementSelector`] right before clicking or typing by querying the
    /// live UI Automation tree (and optional local Windows OCR fallback) without polluting
    /// `st.ui_snapshots`.
    pub async fn resolve_semantic_target(
        &self,
        selector: &UiElementSelector,
    ) -> Result<ResolvedUiTarget, String> {
        self.resolve_semantic_target_with_context(selector)
            .await
            .map(|id| id.resolved)
    }

    async fn resolve_semantic_target_with_context(
        &self,
        selector: &UiElementSelector,
    ) -> Result<ApprovedTargetIdentity, String> {
        let sel = selector.clone().sanitized();
        if !sel.has_semantic_criteria() && !sel.has_coordinate_fallback() {
            return Err(
                "Semantic selector requires nodeId, role, name, automationId, or explicit fallback coordinates."
                    .into(),
            );
        }
        let (dw, dh) = self.dimensions();
        let max_x = dw.clamp(1, i32::MAX as u32) as i32 - 1;
        let max_y = dh.clamp(1, i32::MAX as u32) as i32 - 1;

        if !sel.has_semantic_criteria()
            && let (Some(fx), Some(fy)) = (sel.fallback_x, sel.fallback_y)
        {
            let cx = fx.clamp(0, max_x);
            let cy = fy.clamp(0, max_y);
            let is_pwd = is_selector_password_sensitive(&sel, None);
            return Ok(ApprovedTargetIdentity {
                resolved: ResolvedUiTarget {
                    source: "coordinate_fallback".into(),
                    x: cx,
                    y: cy,
                    rect: None,
                    node_id: None,
                    role: None,
                    name: None,
                    automation_id: None,
                    is_password: is_pwd,
                    display_label: format!("({cx}, {cy})"),
                },
                scope: sel.scope.unwrap_or(UiInspectScope::Foreground),
                desktop_name: None,
                process_name: None,
            });
        }

        // If `nodeId` was provided, look up its cached semantic identity + snapshot context before
        // fresh re-resolution (respecting explicit `sel.scope` when supplied).
        let cached_lookup = if let Some(ref want_id) = sel.node_id {
            let now = Instant::now();
            let st = self.state.lock().unwrap();
            let mut found = None;
            for snap in &st.ui_snapshots {
                if now.duration_since(snap.captured_at) > UI_SNAPSHOT_TTL {
                    continue;
                }
                if let Some(req_scope) = sel.scope
                    && snap.scope != req_scope
                {
                    continue;
                }
                if let Some(node) = snap.result.nodes.iter().find(|n| n.id == *want_id) {
                    found = Some((
                        snap.scope,
                        snap.max_depth,
                        snap.max_nodes,
                        snap.result.desktop_name.clone(),
                        snap.result.process_name.clone(),
                        node.clone(),
                    ));
                    break;
                }
            }
            if found.is_none()
                && sel.role.is_none()
                && sel.name.is_none()
                && sel.automation_id.is_none()
                && !sel.has_coordinate_fallback()
            {
                return Err(format!(
                    "Unknown or expired UI nodeId \"{want_id}\". Call desktop_inspect_ui first to obtain fresh node IDs."
                ));
            }
            found
        } else {
            None
        };

        let query_scope = sel
            .scope
            .or_else(|| cached_lookup.as_ref().map(|(sc, ..)| *sc))
            .unwrap_or(UiInspectScope::Foreground);
        let (query_max_depth, query_max_nodes) = if let Some((_, sd, sn, _, _, ref node)) = cached_lookup {
            (
                sd.max(node.depth.saturating_add(2)).clamp(8, MAX_UI_DEPTH),
                sn.clamp(DEFAULT_UI_MAX_NODES, MAX_UI_NODES),
            )
        } else {
            (MAX_UI_DEPTH.min(8), DEFAULT_UI_MAX_NODES)
        };
        let resolved_region = self.resolve_region(sel.region, sel.region_name.as_deref())?;
        let normalized_region = match resolved_region {
            Some(r) => Some(normalize_region(
                PartialRegion {
                    x: r.x as f64,
                    y: r.y as f64,
                    width: r.width as f64,
                    height: r.height as f64,
                },
                dw,
                dh,
            )?),
            None => None,
        };

        let inspect_opts = UiInspectOptions {
            scope: query_scope,
            max_depth: Some(query_max_depth),
            max_nodes: Some(query_max_nodes),
            include_offscreen: false,
            point_x: None,
            point_y: None,
            region: normalized_region,
            region_name: None,
            ocr_fallback: sel.ocr_fallback.unwrap_or(OcrFallbackMode::Auto),
            ocr_include_words: false,
            filter_text: None,
            roles: None,
        };
        let mut live = self.inspect_ui_internal(inspect_opts, false).await?;

        let mut resolved = if let Some((
            snap_scope,
            _,
            _,
            ref snap_desktop,
            ref snap_process,
            ref cached_node,
        )) = cached_lookup
        {
            let ctx = CachedUiNodeContext {
                scope: snap_scope,
                desktop_name: snap_desktop.as_deref(),
                process_name: snap_process.as_deref(),
            };
            if let Some(rebound) = rebind_cached_node_in_result(
                cached_node,
                &ctx,
                Some(&sel),
                normalized_region.as_ref(),
                &live,
            ) {
                rebound
            } else if sel.role.is_some()
                || sel.name.is_some()
                || sel.automation_id.is_some()
                || sel.has_coordinate_fallback()
            {
                self.match_with_targeted_auto_ocr(&sel, &mut live, normalized_region, dw, dh)
                    .await?
            } else {
                return Err(format!(
                    "UI element #{} ([{}] \"{}\") is no longer present in the live window (or active window/desktop changed). Call desktop_inspect_ui to refresh.",
                    cached_node.id, cached_node.role, cached_node.name
                ));
            }
        } else {
            self.match_with_targeted_auto_ocr(&sel, &mut live, normalized_region, dw, dh)
                .await?
        };

        resolved.x = resolved.x.clamp(0, max_x);
        resolved.y = resolved.y.clamp(0, max_y);
        Ok(ApprovedTargetIdentity {
            resolved,
            scope: query_scope,
            desktop_name: live.desktop_name,
            process_name: live.process_name,
        })
    }

    /// Checks both selector hints and any cached UI snapshot node referenced by `nodeId` so even
    /// a `nodeId`-only password `TypeElement` whose dialog closed before resolution stays redacted.
    pub fn is_action_password_sensitive_for_session(&self, action: &DesktopAction) -> bool {
        if is_action_password_sensitive(action) {
            return true;
        }
        if let DesktopAction::TypeElement { target, .. } = action
            && let Some(ref want_id) = target.node_id
        {
            let now = Instant::now();
            let st = self.state.lock().unwrap();
            for snap in &st.ui_snapshots {
                if now.duration_since(snap.captured_at) > UI_SNAPSHOT_TTL {
                    continue;
                }
                if let Some(req_scope) = target.scope
                    && snap.scope != req_scope
                {
                    continue;
                }
                if let Some(node) = snap.result.nodes.iter().find(|n| n.id == *want_id) {
                    return node.is_password;
                }
            }
        }
        false
    }

    async fn match_with_targeted_auto_ocr(
        &self,
        sel: &UiElementSelector,
        live: &mut UiInspectResult,
        normalized_region: Option<ScreenRegion>,
        dw: u32,
        dh: u32,
    ) -> Result<ResolvedUiTarget, String> {
        // First try matching with the full selector intact (preserving `fallback_x`/`fallback_y`
        // for UIA proximity tie-breaking across duplicate controls). Return immediately whenever
        // UIA or already-collected OCR matched; only proceed to targeted Auto OCR if the first
        // pass missed or degraded to `coordinate_fallback`.
        let initial = match_ui_element_from_result(sel, live, dw, dh);
        if let Ok(ref found) = initial
            && found.source != "coordinate_fallback"
        {
            return Ok(found.clone());
        }

        let host_screen_paused = live
            .uia_error
            .as_deref()
            .is_some_and(|e| e.to_ascii_lowercase().contains("screen capture is paused"));
        let should_try_targeted_ocr = sel.ocr_fallback.unwrap_or(OcrFallbackMode::Auto)
            == OcrFallbackMode::Auto
            && live.ocr_lines.is_empty()
            && !host_screen_paused
            && selector_allows_ocr_fallback(sel);

        if should_try_targeted_ocr {
            let can_grab_frame = self.sandbox.is_some()
                || self.has_frame.load(Ordering::Acquire)
                || self.state.lock().unwrap().connected;
            if can_grab_frame
                && let Ok(frame) = self.capture_raw_rgba().await
                && let Ok(Ok(out)) = tokio::task::spawn_blocking(move || {
                    run_local_windows_ocr(&frame, normalized_region, false)
                })
                .await
            {
                live.ocr_language = Some(out.language);
                live.ocr_lines = out.lines;
                return match_ui_element_from_result(sel, live, dw, dh);
            }
        }

        initial
    }

    /// Pre-resolves `DesktopAction::ClickElement` / `TypeElement` against the live UI tree and
    /// retains exact [`ApprovedTargetIdentity`] for single-pass (`Auto`) or fail-closed
    /// post-approval verification (`Confirm` / `ConfirmAll` / `ConfirmSubmit`).
    pub async fn prepare_semantic_action_with_identity(
        &self,
        action: DesktopAction,
    ) -> Result<PreparedSemanticAction, String> {
        let (dw, dh) = self.dimensions();
        match action {
            DesktopAction::ClickElement {
                target,
                button,
                double_click,
                ..
            } => {
                let identity = self.resolve_semantic_target_with_context(&target).await?;
                let enriched = DesktopAction::ClickElement {
                    target,
                    button,
                    double_click,
                    resolved_x: Some(identity.resolved.x),
                    resolved_y: Some(identity.resolved.y),
                    resolved_rect: identity.resolved.rect,
                    resolved_label: Some(identity.resolved.display_label.clone()),
                }
                .clamp_to_desktop(dw, dh);
                Ok(PreparedSemanticAction {
                    action: enriched,
                    target: Some(identity),
                })
            }
            DesktopAction::TypeElement {
                target,
                text,
                clear_first,
                submit,
                newline_mode,
                method,
                restore_clipboard,
                ..
            } => {
                let identity = self.resolve_semantic_target_with_context(&target).await?;
                let is_pwd = identity.resolved.is_password
                    || is_selector_password_sensitive(&target, None);
                let enriched = DesktopAction::TypeElement {
                    target,
                    text,
                    clear_first,
                    submit,
                    newline_mode,
                    method,
                    restore_clipboard,
                    resolved_x: Some(identity.resolved.x),
                    resolved_y: Some(identity.resolved.y),
                    resolved_rect: identity.resolved.rect,
                    resolved_label: Some(identity.resolved.display_label.clone()),
                    resolved_is_password: is_pwd.then_some(true),
                }
                .clamp_to_desktop(dw, dh);
                Ok(PreparedSemanticAction {
                    action: enriched,
                    target: Some(identity),
                })
            }
            other => Ok(PreparedSemanticAction {
                action: other.clamp_to_desktop(dw, dh),
                target: None,
            }),
        }
    }

    /// Pre-resolves `DesktopAction::ClickElement` / `TypeElement` against the live UI tree and
    /// attaches `resolved_x`, `resolved_y`, `resolved_rect`, `resolved_label` (and
    /// `resolved_is_password`) so Ghost Action Previews and approval banners display exact target
    /// geometry and Protected Zone diagnostics before the operator approves.
    pub async fn prepare_semantic_action(
        &self,
        action: DesktopAction,
    ) -> Result<(DesktopAction, Option<ResolvedUiTarget>), String> {
        let prep = self.prepare_semantic_action_with_identity(action).await?;
        Ok((prep.action, prep.target.map(|id| id.resolved)))
    }

    pub async fn wait_for_visual_change(
        &self,
        opts: VisualWaitOptions,
    ) -> Result<VisualWaitResult, String> {
        let mode = opts.mode.unwrap_or(VisualWaitMode::Change);
        let (mut dw, mut dh) = self.dimensions();
        let resolved_region = self.resolve_region(opts.region, opts.region_name.as_deref())?;
        let normalize_watch = |w: u32, h: u32| -> Result<ScreenRegion, String> {
            match resolved_region {
                Some(r) => normalize_region(
                    PartialRegion {
                        x: r.x as f64,
                        y: r.y as f64,
                        width: r.width as f64,
                        height: r.height as f64,
                    },
                    w,
                    h,
                ),
                None => Ok(ScreenRegion {
                    x: 0,
                    y: 0,
                    width: w,
                    height: h,
                }),
            }
        };
        let mut watch_region = normalize_watch(dw, dh)?;

        let timeout_ms = opts.timeout_ms.unwrap_or(15_000).clamp(500, 60_000);
        let settle_ms = opts.settle_ms.unwrap_or(1_500).clamp(200, 15_000);
        let poll_interval_ms = opts.poll_interval_ms.unwrap_or(400).clamp(150, 2_000);
        let with_grid = opts.with_grid.unwrap_or(true);
        let screenshot_scope = opts.screenshot_scope.unwrap_or(if resolved_region.is_some() {
            crate::types::ScreenshotScope::Region
        } else {
            crate::types::ScreenshotScope::Full
        });

        let diff_opts = FrameDiffOptions {
            pixel_delta_threshold: opts.pixel_delta_threshold.unwrap_or(18),
            min_changed_pixels: opts.min_changed_pixels.unwrap_or(80),
            min_change_percent: opts.min_change_percent.unwrap_or(0.05),
            ignore_caret: opts.ignore_caret.unwrap_or(true),
        };

        let started_at = Instant::now();
        let mut frame_rx = self.frame_tx.subscribe();
        let mut latest_frame_epoch = self.coop.input_epoch();
        let mut latest_frame = self.capture_raw_rgba().await?;
        let mut last_seq = latest_frame.seq;
        // Mark current watch value as seen so `frame_rx.changed()` wakes on the next real frame.
        let _ = frame_rx.borrow_and_update();
        let baseline_frame = latest_frame.clone();
        let baseline_sample = Arc::new(
            tokio::task::spawn_blocking(move || {
                extract_region_sample_from_rgba(&baseline_frame, dw, dh, watch_region)
            })
            .await
            .map_err(|e| format!("Baseline frame extract failed: {e}"))?,
        );
        let mut prev_sample = baseline_sample.clone();

        let mut status = "timeout";
        let mut changed = false;
        let mut settled = false;
        let mut stable_since = Instant::now();
        let mut last_diff_at = Instant::now();
        let mut frames_checked: u32 = 0;
        let mut peak_change_percent = 0.0_f64;
        let mut last_change_percent = 0.0_f64;
        let mut last_changed_pixels = 0_u64;
        let mut last_changed_bounds: Option<ScreenRegion> = None;

        loop {
            let elapsed = started_at.elapsed().as_millis() as u64;
            if elapsed >= timeout_ms {
                break;
            }
            let remaining = timeout_ms - elapsed;
            let timer_ms = if mode == VisualWaitMode::ChangeThenSettle && changed {
                let settle_elapsed = stable_since.elapsed().as_millis() as u64;
                settle_ms
                    .saturating_sub(settle_elapsed)
                    .max(10)
                    .min(poll_interval_ms)
                    .min(remaining)
            } else {
                poll_interval_ms.min(remaining)
            };

            // Wake reactively when a new frame arrives, or on timer for settle/disconnect checks.
            if frame_rx.borrow().seq == last_seq {
                tokio::select! {
                    _ = frame_rx.changed() => {}
                    _ = tokio::time::sleep(Duration::from_millis(timer_ms)) => {}
                }
            }
            // Under continuous 60 FPS video, pace diffs to `poll_interval_ms` after the first reactive check.
            if frames_checked > 0 && frame_rx.borrow().seq != last_seq {
                let since_diff = last_diff_at.elapsed().as_millis() as u64;
                if since_diff < poll_interval_ms {
                    let rem_now = timeout_ms.saturating_sub(started_at.elapsed().as_millis() as u64);
                    let pace = (poll_interval_ms - since_diff).min(rem_now);
                    if pace > 0 {
                        tokio::time::sleep(Duration::from_millis(pace)).await;
                    }
                }
            }

            if self.disposed.load(Ordering::Acquire) {
                return Err("Session disposed while waiting for visual change.".into());
            }
            if !self.state.lock().unwrap().connected && self.sandbox.is_none() {
                return Err("Session disconnected while waiting for visual change.".into());
            }

            let (cur_dw, cur_dh) = self.dimensions();
            let dims_changed = cur_dw != dw || cur_dh != dh;
            if dims_changed {
                dw = cur_dw;
                dh = cur_dh;
                watch_region = normalize_watch(dw, dh)?;
            }

            let candidate_epoch = self.coop.input_epoch();
            let candidate_frame = frame_rx.borrow_and_update().clone();

            // Short-circuit when the frame sequence number hasn't advanced and dimensions didn't change
            // (preserving `latest_frame_epoch` paired with the actual `latest_frame` snapshot).
            if candidate_frame.seq == last_seq && !dims_changed {
                if mode == VisualWaitMode::ChangeThenSettle
                    && changed
                    && stable_since.elapsed().as_millis() as u64 >= settle_ms
                {
                    settled = true;
                    status = "settled";
                    break;
                }
                continue;
            }
            latest_frame = candidate_frame;
            latest_frame_epoch = candidate_epoch;
            last_seq = latest_frame.seq;
            last_diff_at = Instant::now();

            let need_prev_diff = mode == VisualWaitMode::ChangeThenSettle && changed;
            let frame_for_diff = latest_frame.clone();
            let base_ref = baseline_sample.clone();
            let prev_ref = prev_sample.clone();
            let opts_clone = diff_opts.clone();
            let (current_sample, diff_from_baseline, diff_from_prev) =
                tokio::task::spawn_blocking(move || {
                    let current =
                        extract_region_sample_from_rgba(&frame_for_diff, dw, dh, watch_region);
                    let diff_base = compare_frame_samples(&base_ref, &current, &opts_clone);
                    let diff_prev = if need_prev_diff {
                        Some(compare_frame_samples(&prev_ref, &current, &opts_clone))
                    } else {
                        None
                    };
                    (Arc::new(current), diff_base, diff_prev)
                })
                .await
                .map_err(|e| format!("Visual diff task failed: {e}"))?;

            frames_checked += 1;
            prev_sample = current_sample;

            if diff_from_baseline.changed_percent > peak_change_percent {
                peak_change_percent = diff_from_baseline.changed_percent;
            }
            last_change_percent = diff_from_baseline.changed_percent;
            last_changed_pixels = diff_from_baseline.changed_pixels;
            last_changed_bounds =
                offset_bounds_to_desktop(diff_from_baseline.changed_bounds, watch_region);

            if mode == VisualWaitMode::Change {
                if diff_from_baseline.significant {
                    changed = true;
                    status = "changed";
                    break;
                }
            } else if !changed {
                if diff_from_baseline.significant {
                    changed = true;
                    stable_since = Instant::now();
                }
            } else if diff_from_prev.as_ref().is_some_and(|d| d.significant) {
                stable_since = Instant::now();
            } else if stable_since.elapsed().as_millis() as u64 >= settle_ms {
                settled = true;
                status = "settled";
                break;
            }
        }

        let screenshot_region = match screenshot_scope {
            crate::types::ScreenshotScope::Region => Some(watch_region),
            crate::types::ScreenshotScope::Full => None,
        };
        let default_mw = if screenshot_region.is_some() { None } else { Some(1280) };
        let final_mw = opts.max_width.or(default_mw);
        let final_input_epoch = latest_frame_epoch;
        let final_frame = latest_frame.clone();
        let final_frame_seq = final_frame.seq;
        let screenshot = tokio::task::spawn_blocking(move || {
            render_screenshot_from_rgba(
                &final_frame,
                dw,
                dh,
                screenshot_region,
                with_grid,
                final_mw,
                None,
            )
        })
        .await
        .map_err(|e| format!("Visual wait screenshot encode failed: {e}"))??;

        Ok(VisualWaitResult {
            status,
            mode,
            changed,
            settled,
            elapsed_ms: started_at.elapsed().as_millis() as u64,
            frames_checked,
            peak_change_percent,
            last_change_percent,
            changed_pixels: last_changed_pixels,
            changed_bounds: last_changed_bounds,
            region: watch_region,
            desktop_width: dw,
            desktop_height: dh,
            input_epoch: final_input_epoch,
            frame_seq: final_frame_seq,
            screenshot,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn execute_action_sequence(
        &self,
        steps: Vec<ActionSequenceStepInput>,
        source: ActionSource,
        pause_before_submit: bool,
        settle_ms: Option<u64>,
        checkpoint_with_grid: bool,
        checkpoint_region: Option<ScreenRegion>,
        checkpoint_region_name: Option<&str>,
        checkpoint_max_width: Option<u32>,
        use_mcp_approver: bool,
    ) -> Result<ActionSequenceResult, String> {
        self.execute_action_sequence_with_redaction(
            steps,
            source,
            pause_before_submit,
            settle_ms,
            checkpoint_with_grid,
            checkpoint_region,
            checkpoint_region_name,
            checkpoint_max_width,
            use_mcp_approver,
            false,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn execute_action_sequence_with_redaction(
        &self,
        steps: Vec<ActionSequenceStepInput>,
        source: ActionSource,
        pause_before_submit: bool,
        settle_ms: Option<u64>,
        checkpoint_with_grid: bool,
        checkpoint_region: Option<ScreenRegion>,
        checkpoint_region_name: Option<&str>,
        checkpoint_max_width: Option<u32>,
        use_mcp_approver: bool,
        redact_text_telemetry: bool,
    ) -> Result<ActionSequenceResult, String> {
        self.execute_action_sequence_with_redaction_and_limit(
            steps,
            source,
            pause_before_submit,
            settle_ms,
            checkpoint_with_grid,
            checkpoint_region,
            checkpoint_region_name,
            checkpoint_max_width,
            use_mcp_approver,
            false,
            redact_text_telemetry,
            crate::playbooks::MAX_SINGLE_TURN_SEQUENCE_STEPS,
            None,
            None,
            None,
            None,
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Cooperative variant of `execute_action_sequence` supporting atomic `expected_input_epoch`
    /// verification inside the acquired FIFO input lease, optional `workspace_region` enforcement
    /// on every step, and custom subagent cursor/approval tagging.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_action_sequence_with_coop(
        &self,
        steps: Vec<ActionSequenceStepInput>,
        source: ActionSource,
        pause_before_submit: bool,
        settle_ms: Option<u64>,
        checkpoint_with_grid: bool,
        checkpoint_region: Option<ScreenRegion>,
        checkpoint_region_name: Option<&str>,
        checkpoint_max_width: Option<u32>,
        use_mcp_approver: bool,
        expected_input_epoch: Option<u64>,
        cursor_tag: Option<LeaseCursorTag>,
        workspace_region: Option<ScreenRegion>,
    ) -> Result<ActionSequenceResult, ActionExecError> {
        self.execute_action_sequence_with_coop_policy(
            steps,
            source,
            pause_before_submit,
            settle_ms,
            checkpoint_with_grid,
            checkpoint_region,
            checkpoint_region_name,
            checkpoint_max_width,
            use_mcp_approver,
            false,
            false,
            expected_input_epoch,
            cursor_tag,
            workspace_region,
            None,
        )
        .await
    }

    /// Policy-enforced cooperative variant of `execute_action_sequence` allowing per-run harness
    /// grants to force Co-Pilot human approval (`Confirm` autonomy mode regardless of session
    /// `McpApprovalMode`), redact secret-goal telemetry, and enforce `target_window_hwnd` focus.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_action_sequence_with_coop_policy(
        &self,
        steps: Vec<ActionSequenceStepInput>,
        source: ActionSource,
        pause_before_submit: bool,
        settle_ms: Option<u64>,
        checkpoint_with_grid: bool,
        checkpoint_region: Option<ScreenRegion>,
        checkpoint_region_name: Option<&str>,
        checkpoint_max_width: Option<u32>,
        use_mcp_approver: bool,
        force_approval: bool,
        redact_text_telemetry: bool,
        expected_input_epoch: Option<u64>,
        cursor_tag: Option<LeaseCursorTag>,
        workspace_region: Option<ScreenRegion>,
        target_window_hwnd: Option<u64>,
    ) -> Result<ActionSequenceResult, ActionExecError> {
        self.execute_action_sequence_with_redaction_and_limit(
            steps,
            source,
            pause_before_submit,
            settle_ms,
            checkpoint_with_grid,
            checkpoint_region,
            checkpoint_region_name,
            checkpoint_max_width,
            use_mcp_approver,
            force_approval,
            redact_text_telemetry,
            crate::playbooks::MAX_SINGLE_TURN_SEQUENCE_STEPS,
            expected_input_epoch,
            cursor_tag,
            workspace_region,
            target_window_hwnd,
        )
        .await
    }

    /// Executes a saved or recorded `ActionSequence` Playbook (up to `MAX_PLAYBOOK_STEPS = 24`
    /// steps) while preserving per-step host guardrails and secret parameter telemetry redaction.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_playbook_action_sequence(
        &self,
        steps: Vec<ActionSequenceStepInput>,
        source: ActionSource,
        pause_before_submit: bool,
        settle_ms: Option<u64>,
        use_mcp_approver: bool,
        redact_text_telemetry: bool,
    ) -> Result<ActionSequenceResult, String> {
        self.execute_action_sequence_with_redaction_and_limit(
            steps,
            source,
            pause_before_submit,
            settle_ms,
            false,
            None,
            None,
            None,
            use_mcp_approver,
            false,
            redact_text_telemetry,
            crate::playbooks::MAX_PLAYBOOK_STEPS,
            None,
            None,
            None,
            None,
        )
        .await
        .map_err(|e| e.to_string())
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_action_sequence_with_redaction_and_limit(
        &self,
        steps: Vec<ActionSequenceStepInput>,
        source: ActionSource,
        pause_before_submit: bool,
        settle_ms: Option<u64>,
        checkpoint_with_grid: bool,
        checkpoint_region: Option<ScreenRegion>,
        checkpoint_region_name: Option<&str>,
        checkpoint_max_width: Option<u32>,
        use_mcp_approver: bool,
        force_approval: bool,
        redact_text_telemetry: bool,
        max_steps: usize,
        expected_input_epoch: Option<u64>,
        cursor_tag: Option<LeaseCursorTag>,
        workspace_region: Option<ScreenRegion>,
        target_window_hwnd: Option<u64>,
    ) -> Result<ActionSequenceResult, ActionExecError> {
        let max_steps = max_steps.clamp(1, crate::playbooks::MAX_PLAYBOOK_STEPS);
        if steps.is_empty() {
            return Err(ActionExecError::Other(
                "Action sequence requires at least 1 step.".into(),
            ));
        }
        if steps.len() > max_steps {
            return Err(ActionExecError::Other(format!(
                "Action sequence supports at most {max_steps} steps per call."
            )));
        }

        let (dw, dh) = self.dimensions();
        let settle = settle_ms.unwrap_or(200).min(5_000);
        let resolved_cp_region = self
            .resolve_region(checkpoint_region, checkpoint_region_name)
            .map_err(ActionExecError::Other)?;
        let cp_region = match resolved_cp_region {
            Some(r) => Some(
                normalize_region(
                    PartialRegion {
                        x: r.x as f64,
                        y: r.y as f64,
                        width: r.width as f64,
                        height: r.height as f64,
                    },
                    dw,
                    dh,
                )
                .map_err(ActionExecError::Other)?,
            ),
            None => None,
        };

        let mut results = Vec::new();
        let mut completed_steps = 0usize;
        let mut paused_before_submit = false;
        let mut failed = false;

        // Lazily acquire ONE continuous atomic Cooperative Input Lease across consecutive
        // non-approval mutating steps (Playbook / API / MCP Auto / MCP ConfirmSubmit pre-submit),
        // dropping it before any `request_mcp_human_approval(...)` wait so peers are never blocked
        // while awaiting human confirmation, and arming modifier cleanup ONLY if a keyboard step
        // actually runs.
        let mut seq_lease_guard: Option<InputLeaseGuard> = None;
        let mut seq_modifier_cleanup_armed = false;
        let mut seq_expected_epoch = expected_input_epoch;
        let mut seq_last_pre_action_seq: Option<u64> = None;
        let mut seq_settle_rx = self.subscribe_frames();
        let seq_source_label = match source {
            ActionSource::Mcp => "MCP Sequence",
            ActionSource::Agent => "Agent Sequence",
            ActionSource::Api => "Playbook Sequence",
            ActionSource::Human => "Human",
        };

        let mark_remaining_skipped = |results: &mut Vec<ActionSequenceStepResult>, from_idx: usize, reason: &str, all_steps: &[ActionSequenceStepInput]| {
            for (j, s) in all_steps.iter().enumerate().skip(from_idx) {
                results.push(ActionSequenceStepResult {
                    index: j,
                    requested_action: s.action.clone(),
                    status: SequenceStepStatus::Skipped,
                    label: format!("Skipped ({})", s.action),
                    duration_ms: 0,
                    note: Some(reason.to_string()),
                    error: None,
                });
            }
        };

        for (i, raw_step) in steps.iter().enumerate() {
            let requested_action = if raw_step.action.trim().is_empty() {
                raw_step.tool.clone().unwrap_or_default()
            } else {
                raw_step.action.clone()
            };

            // Fail closed immediately on session disposal or Security Vault lock between steps
            // (protects REST/MCP/Fleet/Watcher sequences even when disconnect_sessions_on_lock=false).
            if self.disposed.load(Ordering::Acquire) {
                failed = true;
                let reason = "Session disposed".to_string();
                results.push(ActionSequenceStepResult {
                    index: i,
                    requested_action: requested_action.clone(),
                    status: SequenceStepStatus::Error,
                    label: format!("Aborted: {requested_action}"),
                    duration_ms: 0,
                    note: None,
                    error: Some(reason.clone()),
                });
                mark_remaining_skipped(&mut results, i + 1, &reason, &steps);
                break;
            }
            if source != ActionSource::Human && CONFIG_STORE.is_vault_locked() {
                failed = true;
                let reason = "Security Vault locked".to_string();
                results.push(ActionSequenceStepResult {
                    index: i,
                    requested_action: requested_action.clone(),
                    status: SequenceStepStatus::Error,
                    label: format!("Aborted: {requested_action}"),
                    duration_ms: 0,
                    note: None,
                    error: Some(reason.clone()),
                });
                mark_remaining_skipped(&mut results, i + 1, &reason, &steps);
                break;
            }
            let step_args_val = if let Some(ref map) = raw_step.args {
                serde_json::to_value(map).unwrap_or(serde_json::Value::Null)
            } else if let Some(ref map) = raw_step.arguments {
                serde_json::to_value(map).unwrap_or(serde_json::Value::Null)
            } else {
                serde_json::to_value(&raw_step.extra).unwrap_or(serde_json::Value::Null)
            };

            let step_start = Instant::now();
            let action = match parse_strict_sequence_action(&requested_action, &step_args_val, dw, dh) {
                Ok(a) => a,
                Err(msg) => {
                    failed = true;
                    results.push(ActionSequenceStepResult {
                        index: i,
                        requested_action: requested_action.clone(),
                        status: SequenceStepStatus::Error,
                        label: format!("Invalid step: {requested_action}"),
                        duration_ms: step_start.elapsed().as_millis() as u64,
                        note: None,
                        error: Some(msg),
                    });
                    mark_remaining_skipped(&mut results, i + 1, &format!("Stopped after error at step {}", i + 1), &steps);
                    break;
                }
            };

            let submit_kind = classify_submit_action(&action);
            let is_embedded_newline_submit = matches!(
                &action,
                DesktopAction::TypeText {
                    text,
                    newline_mode,
                    method,
                    ..
                } | DesktopAction::TypeElement {
                    text,
                    newline_mode,
                    method,
                    ..
                } if (text.contains('\n') || text.contains('\r'))
                    && (*newline_mode == Some(NewlineMode::Enter)
                        || *method == Some(TypeMethod::Paste))
            );
            if pause_before_submit
                && (matches!(
                    submit_kind,
                    Some(
                        crate::agent::tools::SubmitKind::KeySubmit
                            | crate::agent::tools::SubmitKind::HotkeySubmit
                    )
                ) || is_embedded_newline_submit)
            {
                paused_before_submit = true;
                let pause_redact =
                    redact_text_telemetry || self.is_action_password_sensitive_for_session(&action);
                results.push(ActionSequenceStepResult {
                    index: i,
                    requested_action,
                    status: SequenceStepStatus::PausedBeforeSubmit,
                    label: format_action_label_redacted(&action, pause_redact),
                    duration_ms: step_start.elapsed().as_millis() as u64,
                    note: Some("Paused before submit action so you can inspect the checkpoint screenshot first.".into()),
                    error: None,
                });
                mark_remaining_skipped(&mut results, i + 1, "Paused before submit for visual checkpoint", &steps);
                break;
            }

            let action_to_run = if pause_before_submit
                && submit_kind == Some(crate::agent::tools::SubmitKind::TypeSubmit)
            {
                match action {
                    DesktopAction::TypeText {
                        text,
                        newline_mode,
                        method,
                        restore_clipboard,
                        ..
                    } => DesktopAction::TypeText {
                        text,
                        submit: Some(false),
                        newline_mode,
                        method,
                        restore_clipboard,
                    },
                    DesktopAction::TypeElement {
                        target,
                        text,
                        clear_first,
                        newline_mode,
                        method,
                        restore_clipboard,
                        resolved_x,
                        resolved_y,
                        resolved_rect,
                        resolved_label,
                        resolved_is_password,
                        ..
                    } => DesktopAction::TypeElement {
                        target,
                        text,
                        clear_first,
                        submit: Some(false),
                        newline_mode,
                        method,
                        restore_clipboard,
                        resolved_x,
                        resolved_y,
                        resolved_rect,
                        resolved_label,
                        resolved_is_password,
                    },
                    other => other,
                }
            } else {
                action
            };

            let step_needs_approval = use_mcp_approver
                && (force_approval || self.needs_mcp_approval(Some(&action_to_run), true));
            if step_needs_approval {
                // Settle any prior non-approval visual step before releasing the sequence lease
                // ahead of pre-approval UIA inspection and human approval waits.
                if seq_lease_guard.is_some()
                    && completed_steps > 0
                    && let Some(pre_seq) = seq_last_pre_action_seq.take()
                {
                    self.wait_for_post_action_frame_settle(pre_seq, &mut seq_settle_rx, None)
                        .await;
                }
                if seq_lease_guard.is_some() && expected_input_epoch.is_some() {
                    seq_expected_epoch = Some(self.coop.input_epoch());
                }
                drop(seq_lease_guard.take());
                seq_modifier_cleanup_armed = false;
            }

            let mut prepared_semantic: Option<PreparedSemanticAction> = None;
            let action_to_run = if step_needs_approval
                && matches!(
                    action_to_run,
                    DesktopAction::ClickElement { .. } | DesktopAction::TypeElement { .. }
                )
            {
                match self
                    .prepare_semantic_action_with_identity(action_to_run.clone())
                    .await
                {
                    Ok(prepared) => {
                        let act = prepared.action.clone();
                        prepared_semantic = Some(prepared);
                        act
                    }
                    Err(msg) => {
                        let err_redact = redact_text_telemetry
                            || self.is_action_password_sensitive_for_session(&action_to_run);
                        failed = true;
                        results.push(ActionSequenceStepResult {
                            index: i,
                            requested_action,
                            status: SequenceStepStatus::Error,
                            label: format_action_label_redacted(&action_to_run, err_redact),
                            duration_ms: step_start.elapsed().as_millis() as u64,
                            note: None,
                            error: Some(msg),
                        });
                        mark_remaining_skipped(
                            &mut results,
                            i + 1,
                            &format!("Stopped after error at step {}", i + 1),
                            &steps,
                        );
                        break;
                    }
                }
            } else {
                action_to_run
            };

            let step_redact = redact_text_telemetry
                || self.is_action_password_sensitive_for_session(&action_to_run);
            if let Some(ws_region) = workspace_region {
                let clamped_check = action_to_run.clamp_to_desktop(dw, dh);
                if let Some(bounds_err) = check_action_workspace_bounds(&clamped_check, ws_region) {
                    failed = true;
                    results.push(ActionSequenceStepResult {
                        index: i,
                        requested_action,
                        status: SequenceStepStatus::Error,
                        label: format_action_label_redacted(&action_to_run, step_redact),
                        duration_ms: step_start.elapsed().as_millis() as u64,
                        note: None,
                        error: Some(bounds_err),
                    });
                    mark_remaining_skipped(
                        &mut results,
                        i + 1,
                        &format!("Stopped after error at step {}", i + 1),
                        &steps,
                    );
                    break;
                }
            }
            let mut tracked_mcp_act: Option<(McpActivityRecord, Instant)> = None;
            let mut approved_by_human = false;
            if step_needs_approval {
                let act_started = Instant::now();
                let mcp_preview_act = if step_redact {
                    redact_action_text_payload(&action_to_run)
                } else {
                    action_to_run.clone()
                };
                let (preview_action, preview_meta) = mcp_preview_act.prepare_for_preview();
                let mut act = McpActivityRecord {
                    id: format!("mcp-{}", random_hex(4)),
                    tool: "desktop_action_sequence".into(),
                    label: format!(
                        "Step {}: {}",
                        i + 1,
                        format_action_label_redacted(&action_to_run, step_redact)
                    ),
                    args_summary: serde_json::to_string(&preview_action)
                        .unwrap_or_default()
                        .chars()
                        .take(120)
                        .collect(),
                    status: McpActivityStatus::AwaitingApproval,
                    timestamp: Utc::now().to_rfc3339(),
                    duration_ms: None,
                    error: None,
                    action: Some(preview_action),
                    action_meta: Some(preview_meta),
                    agent_label: cursor_tag.as_ref().map(|t| t.agent_label.clone()),
                    agent_color: cursor_tag.as_ref().map(|t| t.agent_color.clone()),
                    run_id: cursor_tag
                        .as_ref()
                        .map(|t| t.run_id.clone())
                        .filter(|id| !id.starts_with("mcp:")),
                    result_summary: None,
                };
                let approved = self
                    .request_mcp_human_approval(
                        &mut act,
                        Some(&mcp_preview_act),
                        cursor_tag.as_ref(),
                    )
                    .await;
                if !approved {
                    act.status = McpActivityStatus::Denied;
                    act.duration_ms = Some(act_started.elapsed().as_millis() as u64);
                    act.error = Some("Denied by human operator".into());
                    self.upsert_mcp_activity(act);
                    failed = true;
                    results.push(ActionSequenceStepResult {
                        index: i,
                        requested_action,
                        status: SequenceStepStatus::Denied,
                        label: format_action_label_redacted(&action_to_run, step_redact),
                        duration_ms: step_start.elapsed().as_millis() as u64,
                        note: None,
                        error: Some("Step denied by approval policy.".into()),
                    });
                    mark_remaining_skipped(&mut results, i + 1, &format!("Stopped after step {} was denied", i + 1), &steps);
                    break;
                }
                approved_by_human = true;
                act.status = McpActivityStatus::Running;
                self.upsert_mcp_activity(act.clone());
                tracked_mcp_act = Some((act, act_started));
            }

            if source != ActionSource::Human && is_mutating_desktop_action(&action_to_run) {
                if seq_lease_guard.is_none() {
                    let req = if let Some(ref tag) = cursor_tag {
                        LeaseAcquireRequest::for_agent(
                            &tag.run_id,
                            &tag.agent_label,
                            &tag.agent_color,
                            format!("Action sequence ({} steps)", steps.len()),
                        )
                    } else {
                        LeaseAcquireRequest::for_source(
                            format!("seq-{seq_source_label}"),
                            seq_source_label,
                            format!("Action sequence ({} steps)", steps.len()),
                        )
                    };
                    let g = match self
                        .coop
                        .acquire_lease(req, None, Some(self.lease_broadcast_fn()))
                        .await
                    {
                        Ok(g) => g,
                        Err(e) => {
                            if let Some((mut act, act_started)) = tracked_mcp_act.take() {
                                act.status = McpActivityStatus::Error;
                                act.duration_ms = Some(act_started.elapsed().as_millis() as u64);
                                act.error = Some(e.clone());
                                self.upsert_mcp_activity(act);
                            }
                            return Err(ActionExecError::Other(e));
                        }
                    };
                    seq_lease_guard = Some(g);
                    seq_modifier_cleanup_armed = false;
                }
                if let Some(expected) = seq_expected_epoch.take() {
                    let current_epoch = self.coop.input_epoch();
                    if current_epoch != expected {
                        drop(seq_lease_guard.take());
                        let err = ActionExecError::StaleFrame {
                            expected_epoch: expected,
                            current_epoch,
                            current_frame_seq: self.latest_frame_seq(),
                        };
                        if let Some((mut act, act_started)) = tracked_mcp_act.take() {
                            act.status = McpActivityStatus::Error;
                            act.duration_ms = Some(act_started.elapsed().as_millis() as u64);
                            act.error = Some(err.to_string());
                            self.upsert_mcp_activity(act);
                        }
                        return Err(err);
                    }
                }
                if !seq_modifier_cleanup_armed
                    && action_uses_keyboard(&action_to_run)
                    && let Some(ref mut g) = seq_lease_guard
                {
                    g.set_modifier_cleanup(self.modifier_cleanup_fn());
                    seq_modifier_cleanup_armed = true;
                }
            }

            let prepared_to_exec = if let Some(prepared) = prepared_semantic.take() {
                Ok(prepared)
            } else if matches!(
                action_to_run,
                DesktopAction::ClickElement { .. } | DesktopAction::TypeElement { .. }
            ) {
                self.prepare_semantic_action_with_identity(action_to_run.clone())
                    .await
            } else {
                Ok(PreparedSemanticAction {
                    action: action_to_run.clone(),
                    target: None,
                })
            };

            let expects_visual = action_expects_visual_frame(&action_to_run);
            let exec_res = match prepared_to_exec {
                Ok(prepared) => self
                    .execute_prepared_semantic_action_under_lease(
                        prepared,
                        source,
                        step_redact,
                        approved_by_human,
                        cursor_tag.as_ref(),
                        workspace_region,
                        target_window_hwnd,
                        expects_visual.then_some(&mut seq_settle_rx),
                    )
                    .await
                    .map(|(label, _, commit_pre_seq)| {
                        if let Some(ps) = commit_pre_seq {
                            seq_last_pre_action_seq = Some(ps);
                        }
                        label
                    }),
                Err(msg) => Err(msg),
            };
            if approved_by_human {
                if exec_res.is_ok()
                    && let Some(pre_seq) = seq_last_pre_action_seq.take()
                {
                    self.wait_for_post_action_frame_settle(pre_seq, &mut seq_settle_rx, None)
                        .await;
                }
                if exec_res.is_ok() && expected_input_epoch.is_some() {
                    seq_expected_epoch = Some(self.coop.input_epoch());
                }
                // Release immediately after an individually approved step so the next step can
                // cleanly enter approval (or finish) without retaining the lease.
                drop(seq_lease_guard.take());
                seq_modifier_cleanup_armed = false;
            }

            match exec_res {
                Ok(label) => {
                    if let Some((mut act, act_started)) = tracked_mcp_act.take() {
                        act.status = McpActivityStatus::Completed;
                        act.duration_ms = Some(act_started.elapsed().as_millis() as u64);
                        self.upsert_mcp_activity(act);
                    }
                    completed_steps += 1;
                    if pause_before_submit
                        && submit_kind == Some(crate::agent::tools::SubmitKind::TypeSubmit)
                    {
                        paused_before_submit = true;
                        results.push(ActionSequenceStepResult {
                            index: i,
                            requested_action,
                            status: SequenceStepStatus::PausedBeforeSubmit,
                            label,
                            duration_ms: step_start.elapsed().as_millis() as u64,
                            note: Some("Typed draft text without pressing Enter (pauseBeforeSubmit=true). Inspect the checkpoint screenshot before submitting.".into()),
                            error: None,
                        });
                        mark_remaining_skipped(&mut results, i + 1, "Paused before submit for visual checkpoint", &steps);
                        break;
                    }
                    results.push(ActionSequenceStepResult {
                        index: i,
                        requested_action,
                        status: SequenceStepStatus::Ok,
                        label,
                        duration_ms: step_start.elapsed().as_millis() as u64,
                        note: None,
                        error: None,
                    });
                    if i + 1 < steps.len() {
                        let delay_ms = raw_step.delay_after_ms.unwrap_or(120).min(5_000);
                        if delay_ms > 0 {
                            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        }
                    }
                }
                Err(msg) => {
                    if let Some((mut act, act_started)) = tracked_mcp_act.take() {
                        act.status = McpActivityStatus::Error;
                        act.duration_ms = Some(act_started.elapsed().as_millis() as u64);
                        act.error = Some(msg.clone());
                        self.upsert_mcp_activity(act);
                    }
                    failed = true;
                    results.push(ActionSequenceStepResult {
                        index: i,
                        requested_action,
                        status: SequenceStepStatus::Error,
                        label: format_action_label_redacted(&action_to_run, step_redact),
                        duration_ms: step_start.elapsed().as_millis() as u64,
                        note: None,
                        error: Some(msg),
                    });
                    mark_remaining_skipped(&mut results, i + 1, &format!("Stopped after error at step {}", i + 1), &steps);
                    break;
                }
            }
        }

        if seq_lease_guard.is_some()
            && completed_steps > 0
            && let Some(pre_seq) = seq_last_pre_action_seq.take()
        {
            self.wait_for_post_action_frame_settle(pre_seq, &mut seq_settle_rx, None)
                .await;
        }
        drop(seq_lease_guard.take());

        if completed_steps > 0
            && settle > 0
            && !self.disposed.load(Ordering::Acquire)
            && !(source != ActionSource::Human && CONFIG_STORE.is_vault_locked())
        {
            tokio::time::sleep(Duration::from_millis(settle)).await;
        }

        let default_mw = if cp_region.is_some() { None } else { Some(1280) };
        let (checkpoint, checkpoint_error, checkpoint_input_epoch, checkpoint_frame_seq) =
            match self
                .capture_screenshot_with_frame(
                    checkpoint_with_grid,
                    checkpoint_max_width.or(default_mw),
                    cp_region,
                    None,
                    None,
                )
                .await
            {
                Ok((shot, frame, ep)) => (Some(shot), None, ep, frame.seq),
                Err(e) => (
                    None,
                    Some(e),
                    self.coop.input_epoch(),
                    self.latest_frame_seq(),
                ),
            };

        let status = if failed {
            ActionSequenceStatus::Error
        } else if paused_before_submit {
            ActionSequenceStatus::PausedBeforeSubmit
        } else {
            ActionSequenceStatus::Completed
        };

        let status_label = match status {
            ActionSequenceStatus::Completed => "completed",
            ActionSequenceStatus::PausedBeforeSubmit => "paused_before_submit",
            ActionSequenceStatus::Error => "error",
        };
        let _ = self
            .record_timeline_snapshot(
                source,
                "sequence",
                &format!("Sequence ({completed_steps}/{} steps, {status_label})", steps.len()),
                true,
            )
            .await;

        Ok(ActionSequenceResult {
            ok: !failed,
            status,
            paused_before_submit,
            completed_steps,
            total_steps: steps.len(),
            steps: results,
            checkpoint,
            checkpoint_error,
            checkpoint_input_epoch,
            checkpoint_frame_seq,
        })
    }

    pub async fn execute_action(
        &self,
        action: DesktopAction,
        source: ActionSource,
    ) -> Result<String, String> {
        self.execute_action_with_redaction(action, source, false)
            .await
    }

    pub async fn execute_action_with_redaction(
        &self,
        action: DesktopAction,
        source: ActionSource,
        redact_text_telemetry: bool,
    ) -> Result<String, String> {
        self.execute_action_returning_resolved(action, source, redact_text_telemetry)
            .await
            .map(|(label, _)| label)
    }

    pub async fn execute_action_returning_resolved(
        &self,
        action: DesktopAction,
        source: ActionSource,
        redact_text_telemetry: bool,
    ) -> Result<(String, Option<ResolvedUiTarget>), String> {
        let prepared = match action {
            DesktopAction::ClickElement { .. } | DesktopAction::TypeElement { .. } => {
                self.prepare_semantic_action_with_identity(action).await?
            }
            other => PreparedSemanticAction {
                action: other,
                target: None,
            },
        };
        self.execute_prepared_semantic_action(prepared, source, redact_text_telemetry, false)
            .await
    }

    /// Executes a [`PreparedSemanticAction`] in a single UIA/OCR pass when `reverify_after_approval`
    /// is `false` (`Auto` / `Autonomous` modes), or performs fail-closed live verification against
    /// the exact approved control identity when `reverify_after_approval` is `true` (after human
    /// Co-Pilot / MCP approval) — never polluting `ui_snapshots` and never jumping to another control.
    ///
    /// Automatically acquires this session's fair FIFO Cooperative Input Lease for non-human
    /// mutating actions (and releases stuck modifiers on drop). Callers that ALREADY hold
    /// `self.coop().acquire_lease(...)` MUST call `execute_prepared_semantic_action_under_lease`.
    pub async fn execute_prepared_semantic_action(
        &self,
        prepared: PreparedSemanticAction,
        source: ActionSource,
        redact_text_telemetry: bool,
        reverify_after_approval: bool,
    ) -> Result<(String, Option<ResolvedUiTarget>), String> {
        self.execute_prepared_semantic_action_with_coop(
            prepared,
            source,
            redact_text_telemetry,
            reverify_after_approval,
            None,
            None,
            None,
        )
        .await
        .map(|(lbl, target, _)| (lbl, target))
        .map_err(|e| e.to_string())
    }

    /// Cooperative freshness-checked execution wrapper used by external MCP tools and standalone
    /// automated actions: acquires the fair FIFO input lease, atomically checks
    /// `expected_input_epoch` inside the lease (failing closed with `ActionExecError::StaleFrame`
    /// without injecting input or synthetic modifier key-ups), enforces optional `workspace_region`
    /// (including post-`reverify_after_approval` coordinates), executes with optional cursor
    /// tagging, runs the bounded post-action frame-settle barrier inside the lease for visual
    /// actions, and returns `(label, resolved_target, new_input_epoch)`.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_prepared_semantic_action_with_coop(
        &self,
        prepared: PreparedSemanticAction,
        source: ActionSource,
        redact_text_telemetry: bool,
        reverify_after_approval: bool,
        expected_input_epoch: Option<u64>,
        cursor_tag: Option<LeaseCursorTag>,
        workspace_region: Option<ScreenRegion>,
    ) -> Result<(String, Option<ResolvedUiTarget>, u64), ActionExecError> {
        self.execute_prepared_semantic_action_with_coop_and_window(
            prepared,
            source,
            redact_text_telemetry,
            reverify_after_approval,
            expected_input_epoch,
            cursor_tag,
            workspace_region,
            None,
        )
        .await
    }

    /// Cooperative freshness-checked execution wrapper with optional server-side `target_window_hwnd`
    /// focus enforcement (bringing the assigned co-agent window to the foreground under the lease
    /// before injecting clicks/typing/hotkeys).
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_prepared_semantic_action_with_coop_and_window(
        &self,
        prepared: PreparedSemanticAction,
        source: ActionSource,
        redact_text_telemetry: bool,
        reverify_after_approval: bool,
        expected_input_epoch: Option<u64>,
        cursor_tag: Option<LeaseCursorTag>,
        workspace_region: Option<ScreenRegion>,
        target_window_hwnd: Option<u64>,
    ) -> Result<(String, Option<ResolvedUiTarget>, u64), ActionExecError> {
        let mutating = is_mutating_desktop_action(&prepared.action);
        let expects_visual = action_expects_visual_frame(&prepared.action);
        let uses_kbd = action_uses_keyboard(&prepared.action);
        let mut lease_guard = if source != ActionSource::Human && mutating {
            let summary = format_action_label_redacted(&prepared.action, redact_text_telemetry);
            let req = if let Some(ref tag) = cursor_tag {
                LeaseAcquireRequest::for_agent(
                    &tag.run_id,
                    &tag.agent_label,
                    &tag.agent_color,
                    summary,
                )
            } else {
                let source_label = match source {
                    ActionSource::Mcp => "MCP",
                    ActionSource::Agent => "Agent",
                    ActionSource::Api => "API",
                    ActionSource::Human => "Human",
                };
                LeaseAcquireRequest::for_source(
                    format!("src-{source_label}"),
                    source_label,
                    summary,
                )
            };
            let guard = self
                .coop
                .acquire_lease(req, None, Some(self.lease_broadcast_fn()))
                .await
                .map_err(ActionExecError::Other)?;
            Some(guard)
        } else {
            None
        };

        // Check `expected_input_epoch` BEFORE arming `modifier_cleanup_fn` so stale-rejected
        // keyboard actions drop the lease cleanly without transmitting synthetic modifier key-ups.
        if let Some(expected) = expected_input_epoch {
            let current_epoch = self.coop.input_epoch();
            if current_epoch != expected {
                drop(lease_guard);
                return Err(ActionExecError::StaleFrame {
                    expected_epoch: expected,
                    current_epoch,
                    current_frame_seq: self.latest_frame_seq(),
                });
            }
        }

        if uses_kbd && let Some(ref mut g) = lease_guard {
            g.set_modifier_cleanup(self.modifier_cleanup_fn());
        }

        let mut settle_rx = self.subscribe_frames();
        let res = self
            .execute_prepared_semantic_action_under_lease(
                prepared,
                source,
                redact_text_telemetry,
                reverify_after_approval,
                cursor_tag.as_ref(),
                workspace_region,
                target_window_hwnd,
                (lease_guard.is_some() && expects_visual).then_some(&mut settle_rx),
            )
            .await
            .map_err(ActionExecError::Other);
        if let Ok((_, _, Some(commit_pre_seq))) = &res
            && lease_guard.is_some()
        {
            self.wait_for_post_action_frame_settle(*commit_pre_seq, &mut settle_rx, None)
                .await;
        }
        let new_epoch = self.coop.input_epoch();
        drop(lease_guard);
        res.map(|(lbl, target, _)| (lbl, target, new_epoch))
    }

    /// Inner execution core for callers that already hold the session's Cooperative Input Lease
    /// (or for strictly human-initiated actions that preempt agent leases).
    /// When `settle_rx` is `Some`, snapshots `commit_pre_seq` atomically from `settle_rx` right
    /// AFTER `reverify_after_approval`, guardrails, and `workspace_region` checks (immediately
    /// before dispatching wire input) so post-action frame settle never finishes prematurely on
    /// pre-action frames.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_prepared_semantic_action_under_lease(
        &self,
        prepared: PreparedSemanticAction,
        source: ActionSource,
        redact_text_telemetry: bool,
        reverify_after_approval: bool,
        cursor_tag: Option<&LeaseCursorTag>,
        workspace_region: Option<ScreenRegion>,
        focus_window_hwnd: Option<u64>,
        settle_rx: Option<&mut watch::Receiver<Arc<RgbaFrame>>>,
    ) -> Result<(String, Option<ResolvedUiTarget>, Option<u64>), String> {
        let (mut action, mut resolved_target) = match prepared.target {
            Some(identity) => {
                let skip_live_verify = identity.resolved.source == "coordinate_fallback"
                    && identity.desktop_name.is_none()
                    && identity.process_name.is_none();
                if reverify_after_approval && !skip_live_verify {
                    let (dw, dh) = self.dimensions();
                    let verify_ocr = if identity.resolved.source == "ocr" {
                        OcrFallbackMode::Always
                    } else {
                        OcrFallbackMode::Off
                    };
                    let verify_region = match &prepared.action {
                        DesktopAction::ClickElement { target, .. }
                        | DesktopAction::TypeElement { target, .. } => {
                            self.resolve_region(target.region, target.region_name.as_deref())?
                        }
                        _ => None,
                    };
                    let live = self
                        .inspect_ui_internal(
                            UiInspectOptions {
                                scope: identity.scope,
                                max_depth: Some(MAX_UI_DEPTH),
                                max_nodes: Some(MAX_UI_NODES),
                                include_offscreen: false,
                                point_x: None,
                                point_y: None,
                                region: verify_region,
                                region_name: None,
                                ocr_fallback: verify_ocr,
                                ocr_include_words: false,
                                filter_text: None,
                                roles: None,
                            },
                            false,
                        )
                        .await?;
                    let verified = verify_approved_target_in_result(&identity, &live, dw, dh)?;
                    let updated_action = match prepared.action {
                        DesktopAction::ClickElement {
                            target,
                            button,
                            double_click,
                            ..
                        } => DesktopAction::ClickElement {
                            target,
                            button,
                            double_click,
                            resolved_x: Some(verified.x),
                            resolved_y: Some(verified.y),
                            resolved_rect: verified.rect,
                            resolved_label: Some(verified.display_label.clone()),
                        },
                        DesktopAction::TypeElement {
                            target,
                            text,
                            clear_first,
                            submit,
                            newline_mode,
                            method,
                            restore_clipboard,
                            ..
                        } => {
                            let is_pwd = verified.is_password
                                || is_selector_password_sensitive(&target, None);
                            DesktopAction::TypeElement {
                                target,
                                text,
                                clear_first,
                                submit,
                                newline_mode,
                                method,
                                restore_clipboard,
                                resolved_x: Some(verified.x),
                                resolved_y: Some(verified.y),
                                resolved_rect: verified.rect,
                                resolved_label: Some(verified.display_label.clone()),
                                resolved_is_password: is_pwd.then_some(true),
                            }
                        }
                        other => other,
                    };
                    (updated_action, Some(verified))
                } else {
                    (prepared.action, Some(identity.resolved))
                }
            }
            None => (prepared.action, None),
        };

        let now_iso = Utc::now().to_rfc3339();
        let (dw, dh) = {
            let mut st = self.state.lock().unwrap();
            st.last_activity_at = now_iso.clone();
            (st.width, st.height)
        };
        let max_x = dw.clamp(1, i32::MAX as u32) as i32 - 1;
        let max_y = dh.clamp(1, i32::MAX as u32) as i32 - 1;
        let clamp_x = |n: i32| n.clamp(0, max_x);
        let clamp_y = |n: i32| n.clamp(0, max_y);

        // Clamp action coordinates BEFORE guardrail evaluation so out-of-bounds clicks/drags
        // cannot bypass protected zones along screen edges.
        action = action.clamp_to_desktop(dw, dh);
        if let Some(ref mut rt) = resolved_target {
            rt.x = clamp_x(rt.x);
            rt.y = clamp_y(rt.y);
        }
        let effective_redact = redact_text_telemetry
            || resolved_target.as_ref().is_some_and(|r| r.is_password)
            || is_action_password_sensitive(&action);
        let recorded_action = if effective_redact {
            redact_action_text_payload(&action)
        } else {
            action.clone()
        };
        let label = format_action_label(&recorded_action);

        if source != ActionSource::Human {
            if let Some(ws_region) = workspace_region
                && let Some(bounds_err) = check_action_workspace_bounds(&action, ws_region)
            {
                return Err(bounds_err);
            }
            let latest_host = CONFIG_STORE
                .get_host(&self.host.id)
                .unwrap_or_else(|| self.host.clone());
            if let Some(violation) = check_action_guardrails(&action, latest_host.guardrails.as_ref()) {
                self.broadcast_event(SessionStreamEvent::AgentHud {
                    text: violation.clone(),
                    kind: "warning".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
                return Err(violation);
            }
        }

        // For window-scoped runs, restore & focus the target window AFTER guardrails and
        // `workspace_region` pass (so blocked actions never alter remote focus) and immediately
        // bump `input_epoch` on focus success so peers never see stale foreground state even if
        // the subsequent action errors out.
        if let Some(target_hwnd) = focus_window_hwnd
            && is_mutating_desktop_action(&action)
            && !matches!(
                action,
                DesktopAction::ClipboardSet { .. } | DesktopAction::FocusWindow { .. }
            )
        {
            self.focus_remote_window_under_lease(target_hwnd).await?;
            if source == ActionSource::Human {
                self.coop.record_human_input();
            } else {
                self.coop.bump_input_epoch();
            }
        }

        // Snapshot frame seq atomically from `settle_rx` right before wire input starts (after
        // `reverify_after_approval`, guardrails, `workspace_region`, and window focus) so
        // post-action settle only waits for frames produced by this action.
        let commit_pre_seq = settle_rx.map(|rx| rx.borrow_and_update().seq);

        match &action {
            DesktopAction::MoveMouse { x, y } => {
                let cx = clamp_x(*x);
                let cy = clamp_y(*y);
                {
                    let mut st = self.state.lock().unwrap();
                    st.last_mouse_x = cx;
                    st.last_mouse_y = cy;
                }
                self.broadcast_cursor_tagged(cx, cy, "move", &label, cursor_tag);
                self.send_mouse_to_target(cx, cy, 0);
            }
            DesktopAction::Click { x, y, button } => {
                let cx = clamp_x(*x);
                let cy = clamp_y(*y);
                let mask = match button {
                    Some(MouseButton::Right) => 4,
                    Some(MouseButton::Middle) => 2,
                    _ => 1,
                };
                {
                    let mut st = self.state.lock().unwrap();
                    st.last_mouse_x = cx;
                    st.last_mouse_y = cy;
                }
                self.broadcast_cursor_tagged(
                    cx,
                    cy,
                    if mask == 4 { "right_click" } else { "click" },
                    &label,
                    cursor_tag,
                );
                self.send_mouse_to_target(cx, cy, 0);
                tokio::time::sleep(Duration::from_millis(30)).await;
                self.send_mouse_to_target(cx, cy, mask);
                tokio::time::sleep(Duration::from_millis(45)).await;
                self.send_mouse_to_target(cx, cy, 0);
            }
            DesktopAction::DoubleClick { x, y } => {
                let cx = clamp_x(*x);
                let cy = clamp_y(*y);
                {
                    let mut st = self.state.lock().unwrap();
                    st.last_mouse_x = cx;
                    st.last_mouse_y = cy;
                }
                self.broadcast_cursor_tagged(cx, cy, "double_click", &label, cursor_tag);
                self.send_mouse_to_target(cx, cy, 0);
                tokio::time::sleep(Duration::from_millis(25)).await;
                self.send_mouse_to_target(cx, cy, 1);
                tokio::time::sleep(Duration::from_millis(35)).await;
                self.send_mouse_to_target(cx, cy, 0);
                tokio::time::sleep(Duration::from_millis(75)).await;
                self.send_mouse_to_target(cx, cy, 1);
                tokio::time::sleep(Duration::from_millis(35)).await;
                self.send_mouse_to_target(cx, cy, 0);
            }
            DesktopAction::RightClick { x, y } => {
                let cx = clamp_x(*x);
                let cy = clamp_y(*y);
                {
                    let mut st = self.state.lock().unwrap();
                    st.last_mouse_x = cx;
                    st.last_mouse_y = cy;
                }
                self.broadcast_cursor_tagged(cx, cy, "right_click", &label, cursor_tag);
                self.send_mouse_to_target(cx, cy, 0);
                tokio::time::sleep(Duration::from_millis(25)).await;
                self.send_mouse_to_target(cx, cy, 4);
                tokio::time::sleep(Duration::from_millis(45)).await;
                self.send_mouse_to_target(cx, cy, 0);
            }
            DesktopAction::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
            } => {
                let fx = clamp_x(*from_x);
                let fy = clamp_y(*from_y);
                let tx = clamp_x(*to_x);
                let ty = clamp_y(*to_y);
                self.broadcast_event(SessionStreamEvent::AgentCursor {
                    x: tx,
                    y: ty,
                    action: "drag".into(),
                    label: Some(label.clone()),
                    from_x: Some(fx),
                    from_y: Some(fy),
                    run_id: cursor_tag.map(|t| t.run_id.clone()),
                    agent_label: cursor_tag.map(|t| t.agent_label.clone()),
                    agent_color: cursor_tag.map(|t| t.agent_color.clone()),
                    timestamp: Utc::now().timestamp_millis(),
                });
                self.send_mouse_to_target(fx, fy, 0);
                tokio::time::sleep(Duration::from_millis(30)).await;
                self.send_mouse_to_target(fx, fy, 1);
                for i in 1..=10 {
                    let ix = fx + ((tx - fx) * i) / 10;
                    let iy = fy + ((ty - fy) * i) / 10;
                    self.send_mouse_to_target(ix, iy, 1);
                    tokio::time::sleep(Duration::from_millis(18)).await;
                }
                self.send_mouse_to_target(tx, ty, 0);
                let mut st = self.state.lock().unwrap();
                st.last_mouse_x = tx;
                st.last_mouse_y = ty;
            }
            DesktopAction::Scroll { x, y, delta_y } => {
                let cx = clamp_x(*x);
                let cy = clamp_y(*y);
                let raw_ticks = (delta_y.unsigned_abs() as f64 / 100.0).round() as u32;
                let ticks = if raw_ticks == 0 { 3 } else { raw_ticks }.clamp(1, 10);
                self.broadcast_cursor_tagged(cx, cy, "scroll", &label, cursor_tag);
                let native_wheel_delta = if *delta_y < 0 {
                    (ticks as i16).saturating_mul(120)
                } else {
                    -(ticks as i16).saturating_mul(120)
                };
                let sent_native = self
                    .transport_handle
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|(_, h)| h.send_wheel(cx, cy, 0, native_wheel_delta, 0))
                    .unwrap_or(false);
                if !sent_native {
                    let mask = if *delta_y < 0 { 8 } else { 16 };
                    for _ in 0..ticks {
                        self.send_mouse_to_target(cx, cy, mask);
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        self.send_mouse_to_target(cx, cy, 0);
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                }
            }
            DesktopAction::TypeText {
                text,
                submit,
                newline_mode,
                method,
                restore_clipboard,
            } => {
                if *method == Some(TypeMethod::Paste) {
                    let prev_clip = self.clipboard_text();
                    let is_rdp = self.host.protocol == HostProtocol::Rdp;
                    let paste_hud = if redact_text_telemetry {
                        format!(
                            "Paste (secret){}",
                            if submit.unwrap_or(false) { " + Enter" } else { "" }
                        )
                    } else {
                        format!(
                            "Paste ({} chars){}",
                            text.chars().count(),
                            if submit.unwrap_or(false) { " + Enter" } else { "" }
                        )
                    };
                    self.broadcast_event(SessionStreamEvent::AgentHud {
                        text: paste_hud,
                        kind: "type".into(),
                        timestamp: Utc::now().timestamp_millis(),
                    });
                    if redact_text_telemetry {
                        self.send_clipboard_text_wire_only(text, true);
                    } else {
                        self.set_clipboard(text);
                    }
                    // RDP pull-based clipboard (FormatList -> FormatDataRequest) needs slightly more settle time
                    tokio::time::sleep(Duration::from_millis(if is_rdp { 140 } else { 90 })).await;
                    for ev in hotkey_to_key_events(&["ctrl", "v"]) {
                        self.send_key_to_target(ev.keysym, ev.pressed == 1);
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                    if submit.unwrap_or(false) {
                        tokio::time::sleep(Duration::from_millis(70)).await;
                        self.send_key_to_target(keysym::ENTER, true);
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        self.send_key_to_target(keysym::ENTER, false);
                    }
                    if restore_clipboard.unwrap_or(false) {
                        tokio::time::sleep(Duration::from_millis(if is_rdp { 450 } else { 180 })).await;
                        if redact_text_telemetry {
                            self.send_clipboard_text_wire_only(&prev_clip, false);
                        } else {
                            self.set_clipboard(&prev_clip);
                        }
                    }
                } else {
                    let hud_text = if redact_text_telemetry {
                        "Type: ••••".to_string()
                    } else {
                        let preview = text.replace("\r\n", "↵").replace('\n', "↵");
                        let short: String = preview.chars().take(48).collect();
                        let ellipsis = if preview.chars().count() > 48 { "…" } else { "" };
                        format!("Type: {short}{ellipsis}")
                    };
                    self.broadcast_event(SessionStreamEvent::AgentHud {
                        text: hud_text,
                        kind: "type".into(),
                        timestamp: Utc::now().timestamp_millis(),
                    });
                    let events = text_to_key_events(text, newline_mode.unwrap_or(NewlineMode::ShiftEnter));
                    for ev in events {
                        self.send_key_to_target(ev.keysym, ev.pressed == 1);
                        let delay = if ev.keysym == keysym::ENTER { 20 } else { 10 };
                        tokio::time::sleep(Duration::from_millis(delay)).await;
                    }
                    if submit.unwrap_or(false) {
                        self.send_key_to_target(keysym::ENTER, true);
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        self.send_key_to_target(keysym::ENTER, false);
                    }
                }
            }
            DesktopAction::PressKey { key } => {
                let ks = resolve_keysym(key)
                    .ok_or_else(|| format!("Unknown key name: \"{key}\""))?;
                self.broadcast_event(SessionStreamEvent::AgentHud {
                    text: format!("Key: {key}"),
                    kind: "key".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
                self.send_key_to_target(ks, true);
                tokio::time::sleep(Duration::from_millis(35)).await;
                self.send_key_to_target(ks, false);
            }
            DesktopAction::Hotkey { keys } => {
                let events = hotkey_to_key_events(keys);
                if events.is_empty() {
                    return Err(format!("No valid keys in hotkey: {}", keys.join("+")));
                }
                self.broadcast_event(SessionStreamEvent::AgentHud {
                    text: format!("Hotkey: {}", keys.join(" + ")),
                    kind: "key".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
                for ev in events {
                    self.send_key_to_target(ev.keysym, ev.pressed == 1);
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
            }
            DesktopAction::ClipboardSet { text } => {
                if redact_text_telemetry {
                    self.send_clipboard_text_wire_only(text, true);
                } else {
                    self.set_clipboard(text);
                }
                let hud_text = if redact_text_telemetry {
                    "Clipboard synced (secret)".to_string()
                } else {
                    format!("Clipboard synced ({} chars)", text.chars().count())
                };
                self.broadcast_event(SessionStreamEvent::AgentHud {
                    text: hud_text,
                    kind: "info".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
            }
            DesktopAction::ClickElement {
                button,
                double_click,
                resolved_x,
                resolved_y,
                ..
            } => {
                let (Some(raw_x), Some(raw_y)) = (*resolved_x, *resolved_y) else {
                    return Err("Semantic click_element target failed to resolve coordinates.".into());
                };
                let cx = clamp_x(raw_x);
                let cy = clamp_y(raw_y);
                {
                    let mut st = self.state.lock().unwrap();
                    st.last_mouse_x = cx;
                    st.last_mouse_y = cy;
                }
                if double_click.unwrap_or(false) {
                    self.broadcast_cursor_tagged(cx, cy, "double_click", &label, cursor_tag);
                    self.send_mouse_to_target(cx, cy, 0);
                    tokio::time::sleep(Duration::from_millis(25)).await;
                    self.send_mouse_to_target(cx, cy, 1);
                    tokio::time::sleep(Duration::from_millis(35)).await;
                    self.send_mouse_to_target(cx, cy, 0);
                    tokio::time::sleep(Duration::from_millis(75)).await;
                    self.send_mouse_to_target(cx, cy, 1);
                    tokio::time::sleep(Duration::from_millis(35)).await;
                    self.send_mouse_to_target(cx, cy, 0);
                } else {
                    let mask = match button {
                        Some(MouseButton::Right) => 4,
                        Some(MouseButton::Middle) => 2,
                        _ => 1,
                    };
                    self.broadcast_cursor_tagged(
                        cx,
                        cy,
                        if mask == 4 { "right_click" } else { "click" },
                        &label,
                        cursor_tag,
                    );
                    self.send_mouse_to_target(cx, cy, 0);
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    self.send_mouse_to_target(cx, cy, mask);
                    tokio::time::sleep(Duration::from_millis(45)).await;
                    self.send_mouse_to_target(cx, cy, 0);
                }
            }
            DesktopAction::TypeElement {
                text,
                clear_first,
                submit,
                newline_mode,
                method,
                restore_clipboard,
                resolved_x,
                resolved_y,
                ..
            } => {
                let (Some(raw_x), Some(raw_y)) = (*resolved_x, *resolved_y) else {
                    return Err("Semantic type_element target failed to resolve coordinates.".into());
                };
                let cx = clamp_x(raw_x);
                let cy = clamp_y(raw_y);
                {
                    let mut st = self.state.lock().unwrap();
                    st.last_mouse_x = cx;
                    st.last_mouse_y = cy;
                }
                self.broadcast_cursor_tagged(cx, cy, "click", &label, cursor_tag);
                self.send_mouse_to_target(cx, cy, 0);
                tokio::time::sleep(Duration::from_millis(25)).await;
                self.send_mouse_to_target(cx, cy, 1);
                tokio::time::sleep(Duration::from_millis(40)).await;
                self.send_mouse_to_target(cx, cy, 0);
                tokio::time::sleep(Duration::from_millis(60)).await;

                if clear_first.unwrap_or(false) {
                    for ev in hotkey_to_key_events(&["ctrl", "a"]) {
                        self.send_key_to_target(ev.keysym, ev.pressed == 1);
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    self.send_key_to_target(keysym::BACKSPACE, true);
                    tokio::time::sleep(Duration::from_millis(25)).await;
                    self.send_key_to_target(keysym::BACKSPACE, false);
                    tokio::time::sleep(Duration::from_millis(35)).await;
                }

                if *method == Some(TypeMethod::Paste) {
                    let prev_clip = self.clipboard_text();
                    let is_rdp = self.host.protocol == HostProtocol::Rdp;
                    let paste_hud = if effective_redact {
                        format!(
                            "Paste into control (secret){}",
                            if submit.unwrap_or(false) { " + Enter" } else { "" }
                        )
                    } else {
                        format!(
                            "Paste into control ({} chars){}",
                            text.chars().count(),
                            if submit.unwrap_or(false) { " + Enter" } else { "" }
                        )
                    };
                    self.broadcast_event(SessionStreamEvent::AgentHud {
                        text: paste_hud,
                        kind: "type".into(),
                        timestamp: Utc::now().timestamp_millis(),
                    });
                    if effective_redact {
                        self.send_clipboard_text_wire_only(text, true);
                    } else {
                        self.set_clipboard(text);
                    }
                    tokio::time::sleep(Duration::from_millis(if is_rdp { 140 } else { 90 })).await;
                    for ev in hotkey_to_key_events(&["ctrl", "v"]) {
                        self.send_key_to_target(ev.keysym, ev.pressed == 1);
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                    if submit.unwrap_or(false) {
                        tokio::time::sleep(Duration::from_millis(70)).await;
                        self.send_key_to_target(keysym::ENTER, true);
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        self.send_key_to_target(keysym::ENTER, false);
                    }
                    if restore_clipboard.unwrap_or(false) {
                        tokio::time::sleep(Duration::from_millis(if is_rdp { 450 } else { 180 })).await;
                        if effective_redact {
                            self.send_clipboard_text_wire_only(&prev_clip, false);
                        } else {
                            self.set_clipboard(&prev_clip);
                        }
                    }
                } else {
                    let hud_text = if effective_redact {
                        "Type: ••••".to_string()
                    } else {
                        let preview = text.replace("\r\n", "↵").replace('\n', "↵");
                        let short: String = preview.chars().take(48).collect();
                        let ellipsis = if preview.chars().count() > 48 { "…" } else { "" };
                        format!("Type: {short}{ellipsis}")
                    };
                    self.broadcast_event(SessionStreamEvent::AgentHud {
                        text: hud_text,
                        kind: "type".into(),
                        timestamp: Utc::now().timestamp_millis(),
                    });
                    let events =
                        text_to_key_events(text, newline_mode.unwrap_or(NewlineMode::ShiftEnter));
                    for ev in events {
                        self.send_key_to_target(ev.keysym, ev.pressed == 1);
                        let delay = if ev.keysym == keysym::ENTER { 20 } else { 10 };
                        tokio::time::sleep(Duration::from_millis(delay)).await;
                    }
                    if submit.unwrap_or(false) {
                        self.send_key_to_target(keysym::ENTER, true);
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        self.send_key_to_target(keysym::ENTER, false);
                    }
                }
            }
            DesktopAction::FocusWindow { hwnd, .. } => {
                let win = self.focus_remote_window_under_lease(*hwnd).await?;
                self.broadcast_event(SessionStreamEvent::AgentHud {
                    text: format!("Focus window: {}", win.title),
                    kind: "info".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
            }
            DesktopAction::Wait { ms } => {
                let dur = (*ms).clamp(100, 10_000);
                tokio::time::sleep(Duration::from_millis(dur)).await;
            }
            DesktopAction::Screenshot
            | DesktopAction::InspectUi { .. }
            | DesktopAction::PostNote { .. }
            | DesktopAction::SpawnAgents { .. }
            | DesktopAction::Finish { .. } => {}
        }

        if is_mutating_desktop_action(&action) {
            if source == ActionSource::Human {
                self.coop.record_human_input();
            } else {
                self.coop.bump_input_epoch();
                let author = cursor_tag
                    .map(|t| t.agent_label.as_str())
                    .unwrap_or(match source {
                        ActionSource::Mcp => "MCP",
                        ActionSource::Agent => "Agent",
                        ActionSource::Api => "API",
                        ActionSource::Human => "Human",
                    });
                self.coop
                    .record_peer_action(author, &label, effective_redact);
                self.broadcast_coop_board_update();
            }
        }

        if !matches!(
            action,
            DesktopAction::Screenshot
                | DesktopAction::InspectUi { .. }
                | DesktopAction::PostNote { .. }
                | DesktopAction::SpawnAgents { .. }
                | DesktopAction::Finish { .. }
        ) {
            let record = RecordedAction {
                id: format!("act-{}", random_hex(4)),
                timestamp: Utc::now().to_rfc3339(),
                source,
                action: recorded_action.clone(),
                label: label.clone(),
            };
            {
                let mut st = self.state.lock().unwrap();
                st.recorded_actions.push(record.clone());
                if st.recorded_actions.len() > 500 {
                    let drain = st.recorded_actions.len() - 500;
                    st.recorded_actions.drain(0..drain);
                }
            }
            self.broadcast_event(SessionStreamEvent::RecordedAction { record });
            if !matches!(action, DesktopAction::Wait { .. } | DesktopAction::MoveMouse { .. }) {
                let action_type = serde_json::to_value(&action)
                    .ok()
                    .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(String::from))
                    .unwrap_or_else(|| "action".into());
                let highlight = extract_action_highlight(&action);
                let _ = self
                    .record_timeline_snapshot_with_highlight(
                        source,
                        &action_type,
                        &label,
                        highlight,
                        false,
                    )
                    .await;
            }
        }

        Ok((label, resolved_target, commit_pre_seq))
    }

    // ==================== Live MCP Feed & Co-Pilot Approval Gate ====================

    fn upsert_mcp_activity(&self, activity: McpActivityRecord) {
        {
            let mut st = self.state.lock().unwrap();
            if let Some(existing) = st.mcp_activities.iter_mut().find(|a| a.id == activity.id) {
                *existing = activity.clone();
            } else {
                st.mcp_activities.push(activity.clone());
                if st.mcp_activities.len() > 250 {
                    let drain = st.mcp_activities.len() - 250;
                    st.mcp_activities.drain(0..drain);
                }
            }
        }
        self.broadcast_event(SessionStreamEvent::McpActivity { activity });
    }

    pub fn resolve_mcp_approval(&self, activity_id: &str, approved: bool) -> bool {
        if let Some(tx) = self.pending_mcp_approvals.lock().unwrap().remove(activity_id) {
            MCP_APPROVALS_REVISION.fetch_add(1, Ordering::Release);
            let _ = tx.send(approved);
            true
        } else {
            false
        }
    }

    /// Returns all currently pending MCP Co-Pilot approval requests on this session in a
    /// unified cross-session format (lock-order safe: reads pending IDs first, then snapshots
    /// matching activity records without nesting mutexes).
    pub fn pending_mcp_approval_items(&self) -> Vec<crate::types::PendingApprovalItem> {
        let pending_ids: std::collections::HashSet<String> = self
            .pending_mcp_approvals
            .lock()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        if pending_ids.is_empty() {
            return Vec::new();
        }
        let st = self.state.lock().unwrap();
        st.mcp_activities
            .iter()
            .filter(|a| {
                a.status == McpActivityStatus::AwaitingApproval && pending_ids.contains(&a.id)
            })
            .map(|a| crate::types::PendingApprovalItem {
                kind: crate::types::PendingApprovalKind::McpCall,
                session_id: self.id.clone(),
                host_id: self.host.id.clone(),
                host_name: self.host.name.clone(),
                item_id: a.id.clone(),
                run_id: a
                    .run_id
                    .clone()
                    .filter(|id| !id.starts_with("mcp:")),
                label: format!("MCP · {}", a.tool),
                action_summary: a.label.clone(),
                agent_label: a.agent_label.clone(),
                agent_color: a.agent_color.clone(),
                timestamp: a.timestamp.clone(),
            })
            .collect()
    }

    async fn request_mcp_human_approval(
        &self,
        activity: &mut McpActivityRecord,
        action: Option<&DesktopAction>,
        cursor_tag: Option<&LeaseCursorTag>,
    ) -> bool {
        activity.status = McpActivityStatus::AwaitingApproval;
        self.upsert_mcp_activity(activity.clone());

        match action {
            Some(
                DesktopAction::Click { x, y, .. }
                | DesktopAction::DoubleClick { x, y }
                | DesktopAction::RightClick { x, y }
                | DesktopAction::MoveMouse { x, y }
                | DesktopAction::Scroll { x, y, .. },
            ) => {
                self.broadcast_cursor_tagged(
                    *x,
                    *y,
                    "preview",
                    &format!("Approve MCP: {}", activity.label),
                    cursor_tag,
                );
            }
            Some(
                DesktopAction::ClickElement {
                    resolved_x: Some(x),
                    resolved_y: Some(y),
                    ..
                }
                | DesktopAction::TypeElement {
                    resolved_x: Some(x),
                    resolved_y: Some(y),
                    ..
                },
            ) => {
                self.broadcast_cursor_tagged(
                    *x,
                    *y,
                    "preview",
                    &format!("Approve MCP: {}", activity.label),
                    cursor_tag,
                );
            }
            Some(DesktopAction::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
            }) => {
                self.broadcast_event(SessionStreamEvent::AgentCursor {
                    x: *to_x,
                    y: *to_y,
                    action: "preview".into(),
                    label: Some(format!("Approve MCP: {}", activity.label)),
                    from_x: Some(*from_x),
                    from_y: Some(*from_y),
                    run_id: cursor_tag.map(|t| t.run_id.clone()),
                    agent_label: cursor_tag.map(|t| t.agent_label.clone()),
                    agent_color: cursor_tag.map(|t| t.agent_color.clone()),
                    timestamp: Utc::now().timestamp_millis(),
                });
            }
            _ => {}
        }

        self.broadcast_event(SessionStreamEvent::AgentHud {
            text: format!("MCP approval needed: {}", activity.label),
            kind: "warning".into(),
            timestamp: Utc::now().timestamp_millis(),
        });

        let (tx, rx) = oneshot::channel();
        self.pending_mcp_approvals
            .lock()
            .unwrap()
            .insert(activity.id.clone(), tx);
        MCP_APPROVALS_REVISION.fetch_add(1, Ordering::Release);

        match tokio::time::timeout(Duration::from_secs(300), rx).await {
            Ok(Ok(approved)) => approved,
            _ => {
                if self
                    .pending_mcp_approvals
                    .lock()
                    .unwrap()
                    .remove(&activity.id)
                    .is_some()
                {
                    MCP_APPROVALS_REVISION.fetch_add(1, Ordering::Release);
                }
                false
            }
        }
    }

    pub fn record_mcp_error(
        &self,
        tool: &str,
        label: &str,
        args_summary: &str,
        error: &str,
    ) {
        self.record_mcp_error_tagged(tool, label, args_summary, error, None);
    }

    pub fn record_mcp_error_tagged(
        &self,
        tool: &str,
        label: &str,
        args_summary: &str,
        error: &str,
        cursor_tag: Option<&LeaseCursorTag>,
    ) {
        let linked_run_id = cursor_tag
            .map(|t| t.run_id.clone())
            .filter(|id| !id.starts_with("mcp:"));
        let activity = McpActivityRecord {
            id: format!("mcp-{}", random_hex(4)),
            tool: tool.to_string(),
            label: label.to_string(),
            args_summary: args_summary.to_string(),
            status: McpActivityStatus::Error,
            timestamp: Utc::now().to_rfc3339(),
            duration_ms: Some(0),
            error: Some(error.to_string()),
            action: None,
            action_meta: None,
            agent_label: cursor_tag.map(|t| t.agent_label.clone()),
            agent_color: cursor_tag.map(|t| t.agent_color.clone()),
            run_id: linked_run_id.clone(),
            result_summary: None,
        };
        if let Some(ref rid) = linked_run_id {
            crate::agent::runner::AGENT_RUNNER.increment_run_tool_calls(rid);
        }
        self.upsert_mcp_activity(activity);
    }

    pub fn needs_mcp_approval(&self, action: Option<&DesktopAction>, is_mutating: bool) -> bool {
        if !is_mutating {
            return false;
        }
        let mode = self.state.lock().unwrap().mcp_approval_mode;
        match mode {
            McpApprovalMode::Auto => false,
            McpApprovalMode::ConfirmAll => true,
            McpApprovalMode::ConfirmSubmit => {
                action.and_then(classify_submit_action).is_some()
            }
        }
    }

    pub async fn track_mcp_call<T, F, Fut>(
        &self,
        tool: &str,
        label: &str,
        args_summary: &str,
        action: Option<&DesktopAction>,
        mutating: bool,
        run: F,
    ) -> Result<T, String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<T, String>>,
    {
        self.track_mcp_call_with_approval(tool, label, args_summary, action, mutating, |_| run())
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn track_mcp_call_tagged<T, F, Fut>(
        &self,
        tool: &str,
        label: &str,
        args_summary: &str,
        action: Option<&DesktopAction>,
        mutating: bool,
        cursor_tag: Option<&LeaseCursorTag>,
        run: F,
    ) -> Result<T, String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<T, String>>,
    {
        self.track_mcp_call_with_coop(
            tool,
            label,
            args_summary,
            action,
            mutating,
            cursor_tag,
            |_| async move { run().await.map_err(ActionExecError::Other) },
        )
        .await
        .map_err(|e| e.to_string())
    }

    pub async fn track_mcp_call_with_approval<T, F, Fut>(
        &self,
        tool: &str,
        label: &str,
        args_summary: &str,
        action: Option<&DesktopAction>,
        mutating: bool,
        run: F,
    ) -> Result<T, String>
    where
        F: FnOnce(bool) -> Fut,
        Fut: std::future::Future<Output = Result<T, String>>,
    {
        self.track_mcp_call_with_coop(
            tool,
            label,
            args_summary,
            action,
            mutating,
            None,
            |waited| async move { run(waited).await.map_err(ActionExecError::Other) },
        )
        .await
        .map_err(|e| e.to_string())
    }

    /// Cooperative MCP call tracker supporting `ActionExecError::StaleFrame` (always recorded as
    /// `McpActivityStatus::Error`, never falsely marked `Completed`) and subagent `cursor_tag`
    /// identity propagation onto approval previews and the Unified Approvals Queue.
    #[allow(clippy::too_many_arguments)]
    pub async fn track_mcp_call_with_coop<T, F, Fut>(
        &self,
        tool: &str,
        label: &str,
        args_summary: &str,
        action: Option<&DesktopAction>,
        mutating: bool,
        cursor_tag: Option<&LeaseCursorTag>,
        run: F,
    ) -> Result<T, ActionExecError>
    where
        F: FnOnce(bool) -> Fut,
        Fut: std::future::Future<Output = Result<T, ActionExecError>>,
    {
        self.track_mcp_call_with_coop_policy(
            tool,
            label,
            args_summary,
            action,
            mutating,
            false,
            cursor_tag,
            run,
        )
        .await
    }

    /// Policy-enforced cooperative MCP call tracker. When `mutating && force_approval` is `true`
    /// (e.g. a `Confirm`-mode Local Harness grant), requires human Co-Pilot approval regardless of
    /// the session's `McpApprovalMode`.
    #[allow(clippy::too_many_arguments)]
    pub async fn track_mcp_call_with_coop_policy<T, F, Fut>(
        &self,
        tool: &str,
        label: &str,
        args_summary: &str,
        action: Option<&DesktopAction>,
        mutating: bool,
        force_approval: bool,
        cursor_tag: Option<&LeaseCursorTag>,
        run: F,
    ) -> Result<T, ActionExecError>
    where
        F: FnOnce(bool) -> Fut,
        Fut: std::future::Future<Output = Result<T, ActionExecError>>,
    {
        let started = Instant::now();
        let (preview_action, preview_meta) = match action {
            Some(act) => {
                let (p, m) = act.prepare_for_preview();
                (Some(p), Some(m))
            }
            None => (None, None),
        };
        let run_id_for_count = cursor_tag
            .map(|t| t.run_id.clone())
            .filter(|id| !id.starts_with("mcp:"));
        let mut activity = McpActivityRecord {
            id: format!("mcp-{}", random_hex(4)),
            tool: tool.to_string(),
            label: label.to_string(),
            args_summary: args_summary.to_string(),
            status: McpActivityStatus::Running,
            timestamp: Utc::now().to_rfc3339(),
            duration_ms: None,
            error: None,
            action: preview_action,
            action_meta: preview_meta,
            agent_label: cursor_tag.map(|t| t.agent_label.clone()),
            agent_color: cursor_tag.map(|t| t.agent_color.clone()),
            run_id: run_id_for_count.clone(),
            result_summary: None,
        };

        if let Some(ref rid) = run_id_for_count {
            crate::agent::runner::AGENT_RUNNER.increment_run_tool_calls(rid);
        }

        let mut waited_for_approval = false;
        if (mutating && force_approval) || self.needs_mcp_approval(action, mutating) {
            let approved = self
                .request_mcp_human_approval(&mut activity, action, cursor_tag)
                .await;
            if !approved {
                activity.status = McpActivityStatus::Denied;
                activity.duration_ms = Some(started.elapsed().as_millis() as u64);
                let err = "Denied by human operator in VersyxDesk MCP Co-Pilot gate.".to_string();
                activity.error = Some(err.clone());
                self.upsert_mcp_activity(activity);
                return Err(ActionExecError::Other(err));
            }
            waited_for_approval = true;
            activity.status = McpActivityStatus::Running;
        }

        self.upsert_mcp_activity(activity.clone());
        match run(waited_for_approval).await {
            Ok(val) => {
                activity.status = McpActivityStatus::Completed;
                activity.duration_ms = Some(started.elapsed().as_millis() as u64);
                self.upsert_mcp_activity(activity);
                Ok(val)
            }
            Err(err) => {
                activity.status = McpActivityStatus::Error;
                activity.duration_ms = Some(started.elapsed().as_millis() as u64);
                activity.error = Some(err.to_string());
                self.upsert_mcp_activity(activity);
                Err(err)
            }
        }
    }

    // ==================== Session DVR / Visual Timeline ====================

    #[allow(clippy::too_many_arguments)]
    fn push_timeline_frame(
        &self,
        frame_id: String,
        expected_gen: u64,
        source: ActionSource,
        action_type: &str,
        label: &str,
        thumb_jpeg: Vec<u8>,
        high_res_file: Option<Arc<CachedFrameFile>>,
        desktop_width: u32,
        desktop_height: u32,
        highlight: Option<TimelineActionHighlight>,
    ) -> Option<TimelineFrame> {
        let frame = TimelineFrame {
            id: frame_id,
            timestamp: Utc::now().to_rfc3339(),
            source,
            action_type: action_type.to_string(),
            label: label.to_string(),
            thumbnail_data_url: format!("data:image/jpeg;base64,{}", STANDARD.encode(thumb_jpeg)),
            desktop_width: (desktop_width > 0).then_some(desktop_width),
            desktop_height: (desktop_height > 0).then_some(desktop_height),
            highlight,
        };

        let mut evicted_files: Vec<Arc<CachedFrameFile>> = Vec::new();
        {
            let mut st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || self.timeline_gen.load(Ordering::Acquire) != expected_gen
            {
                drop(st);
                if let Some(f) = high_res_file {
                    drop_dvr_files_off_thread(vec![f], None);
                }
                return None;
            }
            if let Some(cached) = high_res_file {
                st.dvr_frame_files.insert(frame.id.clone(), cached);
            }
            st.timeline_frames.push(frame.clone());
            if st.timeline_frames.len() > MAX_TIMELINE_FRAMES {
                let drain = st.timeline_frames.len() - MAX_TIMELINE_FRAMES;
                let removed: Vec<TimelineFrame> = st.timeline_frames.drain(0..drain).collect();
                for old in removed {
                    if let Some(f) = st.dvr_frame_files.remove(&old.id) {
                        evicted_files.push(f);
                    }
                }
            }
        }
        // Offload evicted RAII file unlinks off async Tokio / UI threads.
        if !evicted_files.is_empty() {
            drop_dvr_files_off_thread(evicted_files, None);
        }
        self.broadcast_event(SessionStreamEvent::TimelineFrame {
            frame: frame.clone(),
        });
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: Box::new(self.get_info()),
        });
        Some(frame)
    }

    pub async fn record_timeline_snapshot(
        &self,
        source: ActionSource,
        action_type: &str,
        label: &str,
        force: bool,
    ) -> Option<TimelineFrame> {
        self.record_timeline_snapshot_with_highlight(source, action_type, label, None, force)
            .await
    }

    pub async fn record_timeline_snapshot_with_highlight(
        &self,
        source: ActionSource,
        action_type: &str,
        label: &str,
        highlight: Option<TimelineActionHighlight>,
        force: bool,
    ) -> Option<TimelineFrame> {
        if self.disposed.load(Ordering::Acquire) {
            return None;
        }
        {
            let mut st = self.state.lock().unwrap();
            let now = Instant::now();
            if !force
                && let Some(prev) = st.last_timeline_capture_at
                && now.duration_since(prev).as_millis() < 1200
            {
                return None;
            }
            st.last_timeline_capture_at = Some(now);
        }

        if !force {
            if self.sandbox.is_none() && !self.has_frame.load(Ordering::Acquire) {
                return None;
            }
            let expected_gen = self.timeline_gen.load(Ordering::Acquire);
            let frame_rgba = self.frame_tx.borrow().clone();
            *self.timeline_slot.lock().unwrap() = Some(PendingTimelineJob {
                frame: frame_rgba,
                expected_gen,
                source,
                action_type: action_type.to_string(),
                label: label.to_string(),
                highlight,
            });
            self.timeline_notify.notify_one();
            return None;
        }

        let expected_gen = self.timeline_gen.load(Ordering::Acquire);
        let frame_rgba = self.capture_raw_rgba().await.ok()?;
        let desk_w = frame_rgba.width;
        let desk_h = frame_rgba.height;
        let frame_id = format!("dvr-{}", random_hex(6));
        let frame_id_bg = frame_id.clone();
        let dvr_cache = self.dvr_cache.clone();
        let (thumb_jpeg, cached_file) = tokio::task::spawn_blocking(move || {
            let (high_jpeg, thumb_jpeg) = encode_dvr_frame_pair(
                &frame_rgba,
                DVR_HIGH_RES_MAX_WIDTH,
                DVR_HIGH_RES_MAX_HEIGHT,
                DVR_HIGH_RES_JPEG_QUALITY,
                DVR_THUMBNAIL_MAX_WIDTH,
                DVR_THUMBNAIL_JPEG_QUALITY,
            )?;
            let cached_file = match dvr_cache.write_frame(&frame_id_bg, &high_jpeg) {
                Ok(f) => Some(f),
                Err(err) => {
                    tracing::debug!(
                        frame_id = %frame_id_bg,
                        error = %err,
                        "High-res DVR cache write skipped; keeping thumbnail fallback"
                    );
                    None
                }
            };
            Ok::<_, String>((thumb_jpeg, cached_file))
        })
        .await
        .ok()?
        .ok()?;
        if self.disposed.load(Ordering::Acquire) {
            if let Some(f) = cached_file {
                drop_dvr_files_off_thread(vec![f], None);
            }
            return None;
        }
        self.push_timeline_frame(
            frame_id,
            expected_gen,
            source,
            action_type,
            label,
            thumb_jpeg,
            cached_file,
            desk_w,
            desk_h,
            highlight,
        )
    }

    pub fn clear_timeline(&self) {
        self.timeline_gen.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut slot) = self.timeline_slot.lock() {
            *slot = None;
        }
        let cleared_files: Vec<Arc<CachedFrameFile>> = {
            let mut st = self.state.lock().unwrap();
            st.timeline_frames.clear();
            st.dvr_frame_files.drain().map(|(_, f)| f).collect()
        };
        if !cleared_files.is_empty() {
            drop_dvr_files_off_thread(cleared_files, None);
        }
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: Box::new(self.get_info()),
        });
    }

    // ==================== Drag-and-Drop File Transfer ====================

    pub fn get_transfers_dir(&self) -> PathBuf {
        CONFIG_STORE.get_transfers_dir(&self.host.id)
    }

    fn finish_transferred_file_info(
        &self,
        clean: String,
        target_path: PathBuf,
        meta: fs::Metadata,
    ) -> TransferredFileInfo {
        let modified: chrono::DateTime<Utc> = meta
            .modified()
            .unwrap_or_else(|_| std::time::SystemTime::now())
            .into();

        let remote_path = self
            .state
            .lock()
            .unwrap()
            .remote_file_paths
            .get(&clean)
            .cloned();
        let info = TransferredFileInfo {
            name: clean.clone(),
            size: meta.len(),
            updated_at: modified.to_rfc3339(),
            path: target_path.to_string_lossy().to_string(),
            remote_path,
        };
        self.broadcast_event(SessionStreamEvent::FileTransferred { file: info.clone() });
        let hud_msg = if self.host.protocol == HostProtocol::Native {
            format!(
                "Sending {} ({} KB) to remote PC…",
                clean,
                (meta.len() / 1024).max(1)
            )
        } else {
            format!(
                "Staged file: {} ({} KB)",
                clean,
                (meta.len() / 1024).max(1)
            )
        };
        self.broadcast_event(SessionStreamEvent::AgentHud {
            text: hud_msg,
            kind: "info".into(),
            timestamp: Utc::now().timestamp_millis(),
        });
        info
    }

    pub fn save_transferred_file(
        &self,
        raw_filename: &str,
        content: &[u8],
    ) -> Result<TransferredFileInfo, String> {
        if content.len() > MAX_TRANSFER_BYTES {
            return Err(format!(
                "File exceeds maximum transfer size of {} MB.",
                MAX_TRANSFER_BYTES / (1024 * 1024)
            ));
        }
        let clean = sanitize_transfer_filename(raw_filename)?;
        let dir = self.get_transfers_dir();
        let target_path = dir.join(&clean);
        ensure_safe_transfer_target(&dir, &target_path)?;
        fs::write(&target_path, content).map_err(|e| format!("Failed writing file: {e}"))?;
        let meta = fs::symlink_metadata(&target_path).map_err(|e| format!("Stat failed: {e}"))?;
        if let Some((_, ref handle)) = *self.transport_handle.lock().unwrap() {
            let _ = handle.send_file(clean.clone(), content.to_vec());
        }
        Ok(self.finish_transferred_file_info(clean, target_path, meta))
    }

    pub async fn save_transferred_file_async(
        &self,
        raw_filename: &str,
        content: Vec<u8>,
    ) -> Result<TransferredFileInfo, String> {
        if content.len() > MAX_TRANSFER_BYTES {
            return Err(format!(
                "File exceeds maximum transfer size of {} MB.",
                MAX_TRANSFER_BYTES / (1024 * 1024)
            ));
        }
        let clean = sanitize_transfer_filename(raw_filename)?;
        let dir = self.get_transfers_dir();
        let target_path = dir.join(&clean);
        ensure_safe_transfer_target(&dir, &target_path)?;
        tokio::fs::write(&target_path, &content)
            .await
            .map_err(|e| format!("Failed writing file: {e}"))?;
        let meta = tokio::fs::symlink_metadata(&target_path)
            .await
            .map_err(|e| format!("Stat failed: {e}"))?;
        if let Some((_, ref handle)) = *self.transport_handle.lock().unwrap() {
            let _ = handle.send_file(clean.clone(), content);
        }
        Ok(self.finish_transferred_file_info(clean, target_path, meta))
    }

    pub fn list_transferred_files(&self) -> Vec<TransferredFileInfo> {
        let dir = self.get_transfers_dir();
        if validate_dir_chain_no_disallowed_reparse(&dir).is_err() {
            return vec![];
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            return vec![];
        };
        let remote_map = self.state.lock().unwrap().remote_file_paths.clone();
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if is_disallowed_reparse_path(&path).unwrap_or(true) {
                continue;
            }
            if let Ok(meta) = fs::symlink_metadata(&path)
                && !meta.file_type().is_symlink()
                && meta.is_file()
            {
                let modified: chrono::DateTime<Utc> = meta
                    .modified()
                    .unwrap_or_else(|_| std::time::SystemTime::now())
                    .into();
                let name = entry.file_name().to_string_lossy().to_string();
                let remote_path = remote_map.get(&name).cloned();
                out.push(TransferredFileInfo {
                    name,
                    size: meta.len(),
                    updated_at: modified.to_rfc3339(),
                    path: path.to_string_lossy().to_string(),
                    remote_path,
                });
            }
        }
        out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        out
    }

    pub fn get_transferred_file_path(&self, raw_filename: &str) -> Option<PathBuf> {
        if raw_filename.contains('/')
            || raw_filename.contains('\\')
            || raw_filename.contains(':')
            || raw_filename.contains('\0')
        {
            return None;
        }
        let base = std::path::Path::new(raw_filename)
            .file_name()
            .and_then(|s| s.to_str())?;
        if base.is_empty()
            || base != raw_filename
            || base == "."
            || base == ".."
            || base.ends_with('.')
            || base.ends_with(' ')
            || is_windows_reserved_device_name(base)
        {
            return None;
        }
        let dir = self.get_transfers_dir();
        validate_dir_chain_no_disallowed_reparse(&dir).ok()?;
        let full = dir.join(base);
        if is_disallowed_reparse_path(&full).unwrap_or(true) {
            return None;
        }
        let meta = fs::symlink_metadata(&full).ok()?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return None;
        }
        let canon_dir = fs::canonicalize(&dir).ok()?;
        let canon_file = fs::canonicalize(&full).ok()?;
        if !canon_file.starts_with(&canon_dir) {
            return None;
        }
        Some(full)
    }

    /// Lists active and recent chunked bidirectional file transfers for this session (newest first).
    pub fn list_transfers(&self) -> Vec<FileTransferProgressInfo> {
        self.state.lock().unwrap().transfers.clone()
    }

    /// Sends a human-confirmed remote power action (`Lock` / `Sleep` / `Restart`) to a connected
    /// Versyx Native `v0.1.16+` host. Strictly excluded from MCP and AI Co-Pilot tools.
    pub async fn trigger_remote_power_action(
        &self,
        action: PowerActionKind,
    ) -> Result<PowerActionResultPayload, TriggerPowerActionError> {
        if self.disposed.load(Ordering::Acquire) {
            return Err(TriggerPowerActionError::SessionClosed);
        }
        if self.host.protocol != HostProtocol::Native {
            return Err(TriggerPowerActionError::UnsupportedProtocol);
        }
        // Respect lock ordering invariant: read `transport_handle` BEFORE `state`.
        let (handle_conn_id, handle) = {
            let th = self.transport_handle.lock().unwrap();
            match th.as_ref() {
                Some((cid, TransportHandle::Native(h))) => (*cid, (**h).clone()),
                _ => return Err(TriggerPowerActionError::NotConnected),
            }
        };
        {
            let st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || !st.connected
                || self.active_conn_id.load(Ordering::SeqCst) != handle_conn_id
            {
                return Err(TriggerPowerActionError::NotConnected);
            }
            if !st.power_actions_supported {
                return Err(TriggerPowerActionError::UnsupportedHost);
            }
            if !st.power_actions_allowed {
                return Err(TriggerPowerActionError::DisabledOnHost);
            }
        }
        let res = handle
            .request_power_action(action, Duration::from_secs(10))
            .await
            .map_err(|e| {
                if e.to_ascii_lowercase().contains("already in progress") {
                    TriggerPowerActionError::AlreadyInProgress
                } else {
                    TriggerPowerActionError::Transport(e)
                }
            })?;
        if let Some(allowed) = res.power_actions_allowed
            && self.active_conn_id.load(Ordering::SeqCst) == handle_conn_id
        {
            let changed = if let Ok(mut st) = self.state.lock() {
                let prev = st.power_actions_allowed;
                st.power_actions_allowed = allowed;
                prev != allowed
            } else {
                false
            };
            if changed {
                self.broadcast_event(SessionStreamEvent::SessionUpdate {
                    session: Box::new(self.get_info()),
                });
            }
        }
        if res.ok {
            let msg = if res.message.is_empty() {
                format!("Remote {} triggered on {}", action.label(), self.host.name)
            } else {
                res.message.clone()
            };
            self.broadcast_event(SessionStreamEvent::AgentHud {
                text: msg,
                kind: "info".into(),
                timestamp: Utc::now().timestamp_millis(),
            });
            Ok(res)
        } else {
            let err = res
                .error
                .clone()
                .unwrap_or_else(|| format!("Host rejected remote {} request.", action.label()));
            let is_policy_disabled = res.code
                == Some(crate::desktop::native_proto::PowerActionErrorCode::PolicyDisabled)
                || (res.code.is_none()
                    && err
                        .to_ascii_lowercase()
                        .contains("remote power actions are disabled on this host"));
            if is_policy_disabled {
                if self.active_conn_id.load(Ordering::SeqCst) == handle_conn_id {
                    if let Ok(mut st) = self.state.lock() {
                        st.power_actions_allowed = false;
                    }
                    self.broadcast_event(SessionStreamEvent::SessionUpdate {
                        session: Box::new(self.get_info()),
                    });
                }
                return Err(TriggerPowerActionError::DisabledOnHost);
            }
            if res.code == Some(crate::desktop::native_proto::PowerActionErrorCode::Busy)
                || (res.code.is_none()
                    && err
                        .to_ascii_lowercase()
                        .contains("already in progress"))
            {
                return Err(TriggerPowerActionError::AlreadyInProgress);
            }
            Err(TriggerPowerActionError::Rejected(err))
        }
    }

    async fn send_display_mode_request(
        &self,
        op: DisplayModeOp,
        timeout: Duration,
    ) -> Result<DisplayModeResponsePayload, String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is closed.".into());
        }
        if self.host.protocol != HostProtocol::Native {
            return Err(
                "Dynamic display resolution matching is only supported for Versyx Native sessions."
                    .into(),
            );
        }
        // Respect lock ordering invariant: read `transport_handle` BEFORE `state`.
        let (handle_conn_id, handle) = {
            let th = self.transport_handle.lock().unwrap();
            match th.as_ref() {
                Some((cid, TransportHandle::Native(h))) => (*cid, (**h).clone()),
                _ => return Err("Session is not currently connected to a remote host.".into()),
            }
        };
        {
            let st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || !st.connected
                || self.active_conn_id.load(Ordering::SeqCst) != handle_conn_id
            {
                return Err("Session is not currently connected to a remote host.".into());
            }
            if !st.display_resize_supported {
                return Err(
                    "Remote host does not support dynamic display resizing (upgrade VersyxDesk Host to v0.1.17+)."
                        .into(),
                );
            }
        }
        let (wire_seq, resp_raw) = handle.request_display_mode(op, timeout).await?;
        let mut resp = resp_raw.sanitized();
        let info_opt = {
            let mut st = self.state.lock().unwrap();
            if !self.disposed.load(Ordering::Acquire)
                && self.active_conn_id.load(Ordering::SeqCst) == handle_conn_id
            {
                if wire_seq > st.display_mode_state_seq {
                    st.display_mode_state_seq = wire_seq;
                    // Only update `display_mode_modified` from authoritative successful replies
                    // (or replies that returned actual monitor state); fast errors (`Busy`,
                    // `PolicyDisabled`, `MonitorNotFound`) carry `modified: false` and must not
                    // erase an active modified-display banner.
                    if resp.ok || resp.current_mode.is_some() {
                        st.display_mode_modified = resp.modified;
                    }
                    if let Some(allowed) = resp.resize_allowed {
                        st.display_resize_allowed = allowed;
                    } else if resp.code == Some(DisplayModeErrorCode::PolicyDisabled) {
                        st.display_resize_allowed = false;
                    }
                    if let Some(ref headless) = resp.headless_status {
                        st.headless_display = Some(headless.clone());
                    }
                    Some(self.build_session_info_locked(&st))
                } else {
                    // A newer unsolicited host event (e.g. rollback/restore) already superseded
                    // this reply on the TLS stream; reflect authoritative newer state without
                    // regressing `SessionState` or popping a stale Keep/Revert banner.
                    resp.modified = st.display_mode_modified;
                    resp.awaiting_confirm = false;
                    None
                }
            } else {
                None
            }
        };
        if let Some(info) = info_opt {
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: Box::new(info),
            });
        }
        Ok(resp)
    }

    /// Queries supported resolutions, active DPI scale, and headless/VDD status for a remote monitor.
    /// Strictly human-only — never exposed as an MCP tool.
    pub async fn query_display_modes(
        &self,
        monitor_index: u32,
    ) -> Result<DisplayModeResponsePayload, String> {
        self.send_display_mode_request(
            DisplayModeOp::QueryModes { monitor_index },
            Duration::from_secs(6),
        )
        .await
    }

    /// Applies a dynamic non-registry display resolution and/or DPI scale on the remote Native host
    /// with a 15-second confirmation window and optional auto-restore on disconnect.
    /// Strictly human-only — never exposed as an MCP tool.
    pub async fn apply_display_mode(
        &self,
        monitor_index: u32,
        width: u32,
        height: u32,
        refresh_hz: Option<u32>,
        dpi_scale_pct: Option<u32>,
        auto_restore_on_disconnect: bool,
    ) -> Result<DisplayModeResponsePayload, String> {
        self.send_display_mode_request(
            DisplayModeOp::ApplyMode {
                monitor_index,
                width,
                height,
                refresh_hz,
                dpi_scale_pct,
                auto_restore_on_disconnect,
            },
            Duration::from_secs(10),
        )
        .await
    }

    /// Confirms the most recently applied remote display resolution/DPI mode (cancels 15s rollback).
    /// Strictly human-only — never exposed as an MCP tool.
    pub async fn confirm_display_mode(
        &self,
        monitor_index: u32,
    ) -> Result<DisplayModeResponsePayload, String> {
        self.send_display_mode_request(
            DisplayModeOp::ConfirmMode { monitor_index },
            Duration::from_secs(6),
        )
        .await
    }

    /// Reverts ONLY the currently unconfirmed pending display mode back to the last confirmed mode
    /// (preserving any earlier confirmed pre-session baseline). Falls back to restoring the
    /// baseline if the pending change was the first resize of the session.
    /// Strictly human-only — never exposed as an MCP tool.
    pub async fn revert_pending_display_mode(
        &self,
        monitor_index: u32,
    ) -> Result<DisplayModeResponsePayload, String> {
        self.send_display_mode_request(
            DisplayModeOp::RevertPending { monitor_index },
            Duration::from_secs(10),
        )
        .await
    }

    /// Restores the remote monitor's pre-session original resolution and DPI scale.
    /// Strictly human-only — never exposed as an MCP tool.
    pub async fn restore_display_mode(
        &self,
        monitor_index: u32,
    ) -> Result<DisplayModeResponsePayload, String> {
        self.send_display_mode_request(
            DisplayModeOp::RestoreOriginal { monitor_index },
            Duration::from_secs(10),
        )
        .await
    }

    /// Toggles Privacy Curtain Mode (`0x33`) on a connected Versyx Native `v0.1.17+` host.
    /// Strictly human-only — never exposed as an MCP tool.
    pub fn set_privacy_curtain(
        &self,
        enabled: bool,
        lock_local_input: bool,
    ) -> Result<(), String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is closed.".into());
        }
        if self.host.protocol != HostProtocol::Native {
            return Err(
                "Privacy Curtain Mode is only supported for Versyx Native sessions.".into(),
            );
        }
        // Respect lock ordering invariant: read `transport_handle` BEFORE `state`.
        let (handle_conn_id, handle) = {
            let th = self.transport_handle.lock().unwrap();
            match th.as_ref() {
                Some((cid, TransportHandle::Native(h))) => (*cid, (**h).clone()),
                _ => return Err("Session is not currently connected to a remote host.".into()),
            }
        };
        {
            let st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || !st.connected
                || self.active_conn_id.load(Ordering::SeqCst) != handle_conn_id
            {
                return Err("Session is not currently connected to a remote host.".into());
            }
            if !st.privacy_curtain_supported {
                return Err(
                    "Remote host does not support Privacy Curtain Mode (upgrade VersyxDesk Host to v0.1.17+)."
                        .into(),
                );
            }
            if enabled && !st.privacy_curtain_allowed {
                return Err(
                    "Privacy Curtain is disabled on this host. Enable \"Privacy Curtain\" in Host Card Settings."
                        .into(),
                );
            }
        }
        handle.set_privacy_curtain(enabled, lock_local_input)
    }

    /// Updates adaptive video codec mode, bitrate ceiling, and lossless text polish (`0x34`).
    pub fn set_video_codec_config(
        &self,
        config: crate::desktop::native_proto::VideoCodecConfigPayload,
    ) -> Result<(), String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is closed.".into());
        }
        if self.host.protocol != HostProtocol::Native {
            return Err(
                "Adaptive video codec selection is only supported for Versyx Native sessions."
                    .into(),
            );
        }
        // Lock ordering invariant: read `transport_handle` BEFORE `state`.
        let (handle_conn_id, handle) = {
            let th = self.transport_handle.lock().unwrap();
            match th.as_ref() {
                Some((cid, TransportHandle::Native(h))) => (*cid, (**h).clone()),
                _ => return Err("Session is not currently connected to a remote host.".into()),
            }
        };
        {
            let st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || !st.connected
                || self.active_conn_id.load(Ordering::SeqCst) != handle_conn_id
            {
                return Err("Session is not currently connected to a remote host.".into());
            }
            if !st.video_codec_supported {
                return Err(
                    "Remote host does not support adaptive H.264/HEVC video streaming (upgrade VersyxDesk Host to v0.1.17+)."
                        .into(),
                );
            }
        }
        handle.set_video_codec_config(config)
    }

    /// Returns the latest zero-re-encode session video recording status (if started or completed).
    pub fn video_recording_status(&self) -> Option<SessionRecordingStatus> {
        self.last_recording_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    #[cfg(test)]
    pub(crate) fn set_test_recording_status(&self, status: Option<SessionRecordingStatus>) {
        if let Ok(mut g) = self.last_recording_status.lock() {
            *g = status;
        }
    }

    /// Starts zero-re-encode H.264/HEVC + Opus session recording into `%USERPROFILE%\Videos\VersyxDesk`
    /// (or an explicit validated `output_dir` override for tests).
    pub fn start_video_recording(
        self: &Arc<Self>,
        options: SessionRecordingOptions,
        output_dir_override: Option<&Path>,
    ) -> Result<SessionRecordingStatus, SessionRecordingError> {
        if self.disposed.load(Ordering::Acquire) {
            return Err(SessionRecordingError::Conflict("Session is closed.".into()));
        }
        if CONFIG_STORE.is_vault_locked() {
            return Err(SessionRecordingError::Conflict(
                "Vault is locked; unlock the vault before recording sessions.".into(),
            ));
        }
        if self.host.protocol != HostProtocol::Native {
            return Err(SessionRecordingError::Unsupported(
                "Zero-re-encode session recording requires a Versyx Native H.264/HEVC video stream (use DVR Export for RDP/VNC/Sandbox sessions).".into(),
            ));
        }

        // Lock ordering: read `transport_handle` BEFORE `state`.
        let (handle_conn_id, handle) = {
            let th = self.transport_handle.lock().unwrap();
            match th.as_ref() {
                Some((cid, TransportHandle::Native(h))) => (*cid, (**h).clone()),
                _ => {
                    return Err(SessionRecordingError::Conflict(
                        "Session is not currently connected to a remote host.".into(),
                    ));
                }
            }
        };
        let (switched_from_tiles, current_vcodec_cfg) = {
            let st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || !st.connected
                || self.active_conn_id.load(Ordering::SeqCst) != handle_conn_id
            {
                return Err(SessionRecordingError::Conflict(
                    "Session is not currently connected to a remote host.".into(),
                ));
            }
            if !st.video_codec_supported {
                return Err(SessionRecordingError::Unsupported(
                    "Remote host does not support H.264/HEVC video streaming (upgrade VersyxDesk Host to v0.1.17+)."
                        .into(),
                ));
            }
            let in_tiles = st.video_codec.as_ref().is_none_or(|vc| {
                vc.active_codec == crate::desktop::native_proto::ActiveVideoCodec::Tiles
            });
            let cur_cfg = st.video_codec.as_ref().map(|vc| {
                crate::desktop::native_proto::VideoCodecConfigPayload {
                    mode: crate::desktop::native_proto::VideoCodecMode::Auto,
                    max_bitrate_kbps: vc.target_bitrate_kbps,
                    lossless_text_refinement: vc.lossless_text_refinement,
                    hdr_tone_map: vc.hdr_tone_map,
                }
            });
            (in_tiles, cur_cfg)
        };

        // Atomically claim the `Starting` reservation and snapshot `recording_stop_epoch` so
        // concurrent `start_video_recording`, `reconnect`, `lock_vault`, or `dispose` calls can
        // never race across `Starting -> Active`.
        let (prev_finished, start_epoch) = {
            let mut rec_guard = self.active_recorder.lock().unwrap();
            if self.disposed.load(Ordering::Acquire) || CONFIG_STORE.is_vault_locked() {
                return Err(SessionRecordingError::Conflict(
                    "Session closed or vault locked.".into(),
                ));
            }
            let epoch = self.recording_stop_epoch.load(Ordering::SeqCst);
            let old = match &*rec_guard {
                RecorderSlotState::Starting => {
                    return Err(SessionRecordingError::Conflict(
                        "Session recording is already starting.".into(),
                    ));
                }
                RecorderSlotState::Active(existing) if existing.snapshot().recording => {
                    return Err(SessionRecordingError::Conflict(
                        "Session recording is already in progress.".into(),
                    ));
                }
                RecorderSlotState::Active(_) => {
                    let old = std::mem::replace(&mut *rec_guard, RecorderSlotState::Starting);
                    match old {
                        RecorderSlotState::Active(r) => Some(r),
                        _ => None,
                    }
                }
                RecorderSlotState::Idle => {
                    *rec_guard = RecorderSlotState::Starting;
                    None
                }
            };
            (old, epoch)
        };

        struct StartingSlotGuard<'a> {
            slot: &'a Mutex<RecorderSlotState>,
            armed: bool,
        }
        impl Drop for StartingSlotGuard<'_> {
            fn drop(&mut self) {
                if self.armed
                    && let Ok(mut g) = self.slot.lock()
                    && matches!(*g, RecorderSlotState::Starting)
                {
                    *g = RecorderSlotState::Idle;
                }
            }
        }
        let mut slot_guard = StartingSlotGuard {
            slot: &self.active_recorder,
            armed: true,
        };

        if let Some(old) = prev_finished {
            let _ = old.stop_and_finalize();
        }

        let target_dir = output_dir_override
            .map(Path::to_path_buf)
            .unwrap_or_else(resolve_default_recordings_dir);
        let initial_notice = switched_from_tiles
            .then(|| "Switched stream to Auto video codec for recording.".to_string());

        let status_slot = self.last_recording_status.clone();
        let event_tx = self.event_tx.clone();
        let weak_sess = Arc::downgrade(self);
        let on_status: crate::desktop::session_recorder::RecordingStatusCallback =
            Arc::new(move |snap| {
                let ended = !snap.recording;
                if let Ok(mut g) = status_slot.lock() {
                    *g = Some(snap.clone());
                }
                let _ = event_tx.send(SessionStreamEvent::RecordingStatus {
                    status: Box::new(snap),
                });
                if ended
                    && let Some(sess) = weak_sess.upgrade()
                {
                    sess.reconcile_audio_streaming();
                }
            });

        let (recorder, initial_status) = ActiveSessionRecorder::start(
            self.recording_tap.clone(),
            &target_dir,
            &self.host.name,
            options,
            initial_notice,
            on_status,
        )
        .map_err(SessionRecordingError::Failed)?;

        // Atomically re-verify liveness, vault unlock, connection ID, and stop epoch UNDER
        // `active_recorder.lock()` before committing `Starting -> Active`.
        let aborted_recorder = {
            let mut rec_guard = self.active_recorder.lock().unwrap();
            let can_commit = matches!(*rec_guard, RecorderSlotState::Starting)
                && !self.disposed.load(Ordering::Acquire)
                && !CONFIG_STORE.is_vault_locked()
                && self.connected_atomic.load(Ordering::Acquire)
                && self.active_conn_id.load(Ordering::SeqCst) == handle_conn_id
                && self.recording_stop_epoch.load(Ordering::SeqCst) == start_epoch;
            if can_commit {
                *rec_guard = RecorderSlotState::Active(recorder);
                slot_guard.armed = false;
                None
            } else {
                if matches!(*rec_guard, RecorderSlotState::Starting) {
                    *rec_guard = RecorderSlotState::Idle;
                }
                slot_guard.armed = false;
                Some(recorder)
            }
        };
        if let Some(aborted) = aborted_recorder {
            let _ = aborted.stop_and_finalize();
            self.reconcile_audio_streaming();
            return Err(SessionRecordingError::Conflict(
                "Session disconnected or vault locked while starting recording.".into(),
            ));
        }

        // Ensure host sends Opus audio while recording with `include_audio: true` (even if local
        // speakers are muted or headless via REST API).
        if options.include_audio {
            self.reconcile_audio_streaming();
        }

        // If stream is currently in Tiles mode, switch to Auto video mode, and ALWAYS request
        // an immediate IDR keyframe so recording begins within ~16 ms.
        if switched_from_tiles {
            let cfg = current_vcodec_cfg.unwrap_or_default();
            let _ = handle.set_video_codec_config(cfg);
        }
        handle.request_keyframe();

        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: Box::new(self.get_info()),
        });
        Ok(initial_status)
    }

    /// Requests an immediate IDR keyframe / full refresh on a connected Versyx Native session.
    pub fn request_keyframe(&self) -> bool {
        let th = self
            .transport_handle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some((_, TransportHandle::Native(h))) = th.as_ref() {
            h.request_keyframe();
            true
        } else {
            false
        }
    }

    /// Stops an active zero-re-encode session recording and blocks until the container
    /// (`moov` / `Cues`) is fully flushed and finalized on disk. Always call off Tokio workers.
    pub fn stop_video_recording(&self) -> Result<SessionRecordingStatus, SessionRecordingError> {
        let (recorder, was_active) = {
            let mut rec_guard = self.active_recorder.lock().unwrap();
            match &*rec_guard {
                RecorderSlotState::Starting => {
                    return Err(SessionRecordingError::Conflict(
                        "Session recording is currently starting; retry in a moment.".into(),
                    ));
                }
                RecorderSlotState::Idle => (None, false),
                RecorderSlotState::Active(existing) => {
                    let is_active = existing.snapshot().recording;
                    let taken = match std::mem::replace(&mut *rec_guard, RecorderSlotState::Idle) {
                        RecorderSlotState::Active(r) => Some(r),
                        _ => None,
                    };
                    (taken, is_active)
                }
            }
        };
        let Some(rec) = recorder else {
            return Err(SessionRecordingError::Conflict(
                "No session recording is currently active.".into(),
            ));
        };
        if !was_active {
            // Reap the already auto-stopped handle cleanly, then report Conflict since no active
            // recording was running when stop was requested.
            let _ = rec.stop_and_finalize();
            self.reconcile_audio_streaming();
            return Err(SessionRecordingError::Conflict(
                "No session recording is currently active.".into(),
            ));
        }
        // `stop_and_finalize()` emits the final `RecordingStatus` + updates `last_recording_status`
        // + reconciles audio streaming inside `on_status`.
        let final_status = rec.stop_and_finalize();
        self.reconcile_audio_streaming();
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: Box::new(self.get_info()),
        });
        Ok(final_status)
    }

    /// Sends an attended support laser pointer or freehand annotation event (`0x39`) to the
    /// remote Native host. Strictly human-only (never exposed via MCP or AI Co-Pilot).
    pub fn send_annotation_event(&self, ev: AnnotationEventPayload) -> Result<(), String> {
        if self.disposed.load(Ordering::Acquire) || CONFIG_STORE.is_vault_locked() {
            return Err("Session closed or vault locked.".into());
        }
        if self.host.protocol != HostProtocol::Native {
            return Err("On-screen annotations require a Versyx Native session.".into());
        }
        let handle = {
            let th = self.transport_handle.lock().unwrap();
            match th.as_ref() {
                Some((_, TransportHandle::Native(h))) => (**h).clone(),
                _ => return Err("Session is not currently connected.".into()),
            }
        };
        {
            let st = self.state.lock().unwrap();
            if !st.connected {
                return Err("Session is not currently connected.".into());
            }
            if !st.annotations_supported {
                return Err(
                    "Remote host does not support on-screen annotations (upgrade VersyxDesk Host to v0.1.27+)."
                        .into(),
                );
            }
            if !st.annotations_allowed {
                return Err(
                    "On-screen annotations are disabled on this remote host or token scope.".into(),
                );
            }
        }
        if handle.send_annotation_event(ev.sanitized()) {
            Ok(())
        } else {
            Err("Failed sending annotation event to remote host.".into())
        }
    }

    /// Sends `0x39 ClearAll` directly to a connected Native host during Vault Lock teardown
    /// (after `CONFIG_STORE.is_vault_locked()` has already flipped fail-closed so no concurrent
    /// callers can race new annotations in).
    pub(crate) fn clear_annotations_internal(&self) {
        if self.disposed.load(Ordering::Acquire) || self.host.protocol != HostProtocol::Native {
            return;
        }
        let handle = {
            let th = self
                .transport_handle
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            match th.as_ref() {
                Some((_, TransportHandle::Native(h))) => (**h).clone(),
                _ => return,
            }
        };
        let allowed = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.connected && st.annotations_supported && st.annotations_allowed
        };
        if allowed {
            let _ = handle.send_annotation_event(AnnotationEventPayload::ClearAll);
        }
    }

    /// Returns a snapshot of ephemeral Host ↔ Client support chat messages for this session.
    pub fn support_chat_messages(&self) -> Vec<SupportChatEventPayload> {
        self.state
            .lock()
            .map(|st| st.support_chat_messages.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Clears the local ephemeral support chat buffer for this session (e.g. on Vault Lock).
    pub fn clear_support_chat_local(&self) {
        let info_opt = {
            let mut st = self.state.lock().unwrap();
            if st.support_chat_messages.is_empty() {
                None
            } else {
                st.support_chat_messages.clear();
                Some(self.build_session_info_locked(&st))
            }
        };
        if let Some(info) = info_opt {
            self.broadcast_event(SessionStreamEvent::SupportChatCleared);
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: Box::new(info),
            });
        }
    }

    /// Sends an attended support chat message (`0x3A`) to the remote Versyx Native host.
    /// Strictly human-only (never exposed via MCP or AI Co-Pilot).
    pub fn send_support_chat(
        &self,
        text: String,
        client_msg_id: Option<String>,
    ) -> Result<SupportChatMessagePayload, SupportChatError> {
        if self.disposed.load(Ordering::Acquire) || CONFIG_STORE.is_vault_locked() {
            return Err(SupportChatError::Conflict(
                "Session closed or vault locked.".into(),
            ));
        }
        let validated = SupportChatMessagePayload {
            text,
            client_msg_id,
            sender_name: None,
        }
        .validated()
        .map_err(SupportChatError::Invalid)?;

        if self.host.protocol != HostProtocol::Native {
            return Err(SupportChatError::Unsupported(
                "Host ↔ Client support chat requires a Versyx Native session.".into(),
            ));
        }
        let handle = {
            let th = self.transport_handle.lock().unwrap();
            match th.as_ref() {
                Some((_, TransportHandle::Native(h))) => (**h).clone(),
                _ => {
                    return Err(SupportChatError::Conflict(
                        "Session is not currently connected.".into(),
                    ));
                }
            }
        };
        {
            let st = self.state.lock().unwrap();
            if !st.connected {
                return Err(SupportChatError::Conflict(
                    "Session is not currently connected.".into(),
                ));
            }
            if !st.support_chat_supported {
                return Err(SupportChatError::Unsupported(
                    "Remote host does not support Host ↔ Client chat (upgrade VersyxDesk Host to v0.1.27+)."
                        .into(),
                ));
            }
            if !st.support_chat_allowed {
                return Err(SupportChatError::Forbidden(
                    "Attended support chat is disabled on this remote host or token scope.".into(),
                ));
            }
        }
        handle
            .send_support_chat(validated.clone())
            .map_err(SupportChatError::Conflict)?;
        Ok(validated)
    }

    /// Non-blocking disconnect/reconnect/Vault-lock cleanup: detaches the tap immediately and
    /// finalizes the container file on a tracked background thread so Tokio & UI never stall.
    pub fn finalize_video_recording_async(&self) {
        self.finalize_video_recording_internal(None, false);
    }

    fn finalize_video_recording_if_started_async(&self, notice: String) {
        self.finalize_video_recording_internal(Some(notice), true);
    }

    fn finalize_video_recording_internal(&self, notice: Option<String>, only_if_frames_started: bool) {
        let recorder = {
            let mut rec_guard = self
                .active_recorder
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if !only_if_frames_started {
                // Bump epoch under `active_recorder.lock()` so any concurrent in-flight
                // `start_video_recording()` fails its commit check and rolls back immediately.
                self.recording_stop_epoch.fetch_add(1, Ordering::SeqCst);
            }
            match &*rec_guard {
                RecorderSlotState::Active(r) => {
                    if only_if_frames_started {
                        let snap = r.snapshot();
                        if !snap.recording || snap.awaiting_keyframe {
                            return;
                        }
                    }
                    match std::mem::replace(&mut *rec_guard, RecorderSlotState::Idle) {
                        RecorderSlotState::Active(rec) => Some(rec),
                        _ => None,
                    }
                }
                _ => None,
            }
        };
        let Some(rec) = recorder else {
            if !only_if_frames_started {
                self.recording_tap.detach_any();
            }
            return;
        };
        if let Some(msg) = notice {
            rec.signal_stop_with_notice(msg);
        } else {
            rec.signal_stop();
        }
        self.reconcile_audio_streaming();
        spawn_tracked_recording_finalizer("versyxdesk-rec-finalize", move || {
            let _ = rec.stop_and_finalize();
        });
    }

    /// Cancels an active or `Paused` chunked upload/download, notifies the remote host (`0x30`)
    /// when live, and cleans up any local `.vxd-resume-*.part` file for paused downloads.
    pub fn cancel_transfer(&self, transfer_id: u64) -> bool {
        // Strict lock order: `resumable_transfers` -> `transfer_cancels` so there is zero race
        // window between inspecting `transfer_cancels` and removing `resumable_transfers`.
        let (active_wire, removed_resumable) = {
            let mut resumables = self.resumable_transfers.lock().unwrap();
            let cancels = self.transfer_cancels.lock().unwrap();
            let active_wire = cancels.get(&transfer_id).map(|(wire_id, tx)| {
                let _ = tx.send(true);
                *wire_id
            });
            let removed = resumables.remove(&transfer_id);
            (active_wire, removed)
        };

        if let Some(wire_id) = active_wire {
            if let Some(handle) = self.native_handle() {
                let _ = handle.send_file_transfer_cancel(
                    wire_id,
                    Some("Cancelled by user.".into()),
                );
            }
            return true;
        }

        if let Some(spec) = removed_resumable {
            if let ResumableTransferKind::Download { part_path, .. } = &spec.kind {
                remove_part_file_async(part_path.clone());
            }
            let cancelled_label = {
                let mut st = self.state.lock().unwrap();
                st.transfers
                    .iter_mut()
                    .find(|t| t.transfer_id == transfer_id)
                    .map(|t| {
                        t.status = FileTransferState::Cancelled;
                        t.can_resume = false;
                        t.error = Some("Cancelled by user.".into());
                        t.updated_at_ms = Utc::now().timestamp_millis();
                        let updated = t.clone();
                        let label = updated.filename.clone();
                        // Broadcast while holding `state` so terminal progress cannot be
                        // reordered after a concurrent `FileTransfersCleared`.
                        self.broadcast_event(SessionStreamEvent::FileTransferProgress {
                            transfer: Box::new(updated),
                        });
                        label
                    })
            };
            if let Some(label) = cancelled_label {
                self.broadcast_event(SessionStreamEvent::AgentHud {
                    text: format!("Transfer cancelled: {label}"),
                    kind: "warning".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
            }
            self.transfer_slot_notify.notify_waiters();
            return true;
        }

        false
    }

    /// Cancels an active recursive folder transfer batch and every active or paused file belonging
    /// to `batch_id`.
    pub fn cancel_transfer_batch(&self, batch_id: &str) -> bool {
        let mut any = false;
        if let Some(tx) = self.batch_cancels.lock().unwrap().get(batch_id) {
            let _ = tx.send(true);
            any = true;
        }
        let mut ids: Vec<u64> = Vec::new();
        {
            let map = self.resumable_transfers.lock().unwrap();
            for (&tid, spec) in map.iter() {
                if spec.batch_id.as_deref() == Some(batch_id) {
                    ids.push(tid);
                }
            }
        }
        {
            let st = self.state.lock().unwrap();
            for t in &st.transfers {
                if t.batch_id.as_deref() == Some(batch_id)
                    && !t.status.is_terminal()
                    && !ids.contains(&t.transfer_id)
                {
                    ids.push(t.transfer_id);
                }
            }
        }
        for tid in ids {
            if self.cancel_transfer(tid) {
                any = true;
            }
        }
        any
    }

    /// Dismisses a single terminal (`Completed`, `Cancelled`, or `Failed`) file transfer from
    /// this session's tracked transfer list. Active and paused transfers are never removed.
    pub fn dismiss_transfer(&self, transfer_id: u64) -> DismissTransferResult {
        let mut st = self.state.lock().unwrap();
        match st
            .transfers
            .iter()
            .position(|t| t.transfer_id == transfer_id)
        {
            Some(idx) if st.transfers[idx].status.is_terminal() => {
                st.transfers.remove(idx);
                // Broadcast while holding `state` so `FileTransfersCleared` is strictly
                // ordered after the terminal `FileTransferProgress` on `event_tx`.
                self.broadcast_event(SessionStreamEvent::FileTransfersCleared {
                    transfer_ids: vec![transfer_id],
                });
                DismissTransferResult::Dismissed
            }
            Some(_) => DismissTransferResult::NotTerminal,
            None => DismissTransferResult::NotFound,
        }
    }

    /// Removes all terminal (`Completed`, `Cancelled`, or `Failed`) file transfers from this
    /// session's tracked transfer list while keeping active and paused transfers intact.
    pub fn clear_finished_transfers(&self) -> usize {
        let mut st = self.state.lock().unwrap();
        let mut removed_ids = Vec::new();
        st.transfers.retain(|t| {
            if t.status.is_terminal() {
                removed_ids.push(t.transfer_id);
                false
            } else {
                true
            }
        });
        let count = removed_ids.len();
        if !removed_ids.is_empty() {
            // Broadcast while holding `state` so `FileTransfersCleared` stays strictly ordered
            // after every terminal `FileTransferProgress`.
            self.broadcast_event(SessionStreamEvent::FileTransfersCleared {
                transfer_ids: removed_ids,
            });
        }
        count
    }

    /// Automatically dismisses a completed chunked upload after a brief confirmation window so
    /// finished uploads do not stay stuck in the transfer list. Uses a weak session reference so
    /// disposed sessions are never kept alive and manual dismissal beforehand is a clean no-op.
    fn schedule_completed_upload_auto_clear(
        self: &Arc<Self>,
        transfer_id: u64,
        delay: Duration,
    ) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            let Some(sess) = weak.upgrade() else {
                return;
            };
            if sess.disposed.load(Ordering::Acquire) {
                return;
            }
            let mut st = sess.state.lock().unwrap();
            if let Some(idx) = st.transfers.iter().position(|t| {
                t.transfer_id == transfer_id
                    && t.direction == FileTransferDirection::Upload
                    && t.status == FileTransferState::Completed
            }) {
                st.transfers.remove(idx);
                sess.broadcast_event(SessionStreamEvent::FileTransfersCleared {
                    transfer_ids: vec![transfer_id],
                });
            }
        });
    }

    /// Subscribes to this session's dedicated low-latency ConPTY Remote Shell event stream
    /// (`Opened -> Output* -> Exited`, `PolicyChanged`, `Error`, `SessionDisconnected`).
    /// Strictly separate from `/ws/events` JSON and never exposed via MCP.
    pub fn subscribe_shell_events(&self) -> broadcast::Receiver<RemoteShellUpdate> {
        self.shell_events_tx.subscribe()
    }

    /// Opens an opt-in interactive Windows ConPTY shell (`0x3B ShellControl::Open`) on a
    /// Versyx Native `v0.1.28+` host. Strictly human-only and Owner-scoped; never exposed via MCP.
    pub fn open_remote_shell(
        &self,
        kind: RemoteShellKind,
        cols: u16,
        rows: u16,
        initial_cwd: Option<String>,
    ) -> Result<u32, String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is closed.".into());
        }
        if self.host.protocol != HostProtocol::Native {
            return Err("Remote shell is only supported on Versyx Native sessions.".into());
        }
        // Respect lock ordering invariant: read `transport_handle` BEFORE `state`.
        let (handle_conn_id, handle) = {
            let th = self.transport_handle.lock().unwrap();
            match th.as_ref() {
                Some((cid, TransportHandle::Native(h))) => (*cid, (**h).clone()),
                _ => return Err("Session is not currently connected.".into()),
            }
        };
        {
            let st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire)
                || !st.connected
                || self.active_conn_id.load(Ordering::SeqCst) != handle_conn_id
            {
                return Err("Session is not currently connected.".into());
            }
            if !st.remote_shell_supported {
                return Err(
                    "Remote host does not support Integrated Remote Shell (upgrade VersyxDesk Host to v0.1.28+)."
                        .into(),
                );
            }
            if matches!(st.token_role, Some(role) if role != TokenRole::Owner) {
                return Err("Remote shell requires the primary Owner access token.".into());
            }
            if !st.remote_shell_allowed {
                return Err(
                    "Remote shell is disabled on this host. Enable \"Allow remote shell\" in Host Card Settings."
                        .into(),
                );
            }
        }
        let mut shell_id = self.next_shell_id.fetch_add(1, Ordering::Relaxed);
        if shell_id == 0 {
            shell_id = self.next_shell_id.fetch_add(1, Ordering::Relaxed).max(1);
        }
        handle.send_shell_control(ShellControlPayload::Open {
            shell_id,
            kind,
            cols,
            rows,
            initial_cwd,
        })?;
        Ok(shell_id)
    }

    /// Sends interactive VT/UTF-8 stdin bytes (`0x3C ShellInput`) to an open remote ConPTY shell.
    pub fn send_shell_input(&self, shell_id: u32, data: Vec<u8>) -> Result<(), String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is closed.".into());
        }
        let handle = self
            .native_handle()
            .ok_or_else(|| "Session is not currently connected.".to_string())?;
        handle.send_shell_input(shell_id, data)
    }

    /// Sends multi-chunk clipboard paste bytes (`0x3C ShellInput`) with async backpressure.
    pub async fn send_shell_input_async(&self, shell_id: u32, data: Vec<u8>) -> Result<(), String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is closed.".into());
        }
        let handle = self
            .native_handle()
            .ok_or_else(|| "Session is not currently connected.".to_string())?;
        handle.send_shell_input_async(shell_id, data).await
    }

    /// Resizes an open remote ConPTY shell (`0x3B ShellControl::Resize`).
    pub fn resize_remote_shell(&self, shell_id: u32, cols: u16, rows: u16) -> Result<(), String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is closed.".into());
        }
        let handle = self
            .native_handle()
            .ok_or_else(|| "Session is not currently connected.".to_string())?;
        handle.send_shell_control(ShellControlPayload::Resize {
            shell_id,
            cols,
            rows,
        })
    }

    /// Terminates an open remote ConPTY shell (`0x3B ShellControl::Close`).
    pub fn close_remote_shell(&self, shell_id: u32) -> Result<(), String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is closed.".into());
        }
        let handle = self
            .native_handle()
            .ok_or_else(|| "Session is not currently connected.".to_string())?;
        handle.send_shell_control(ShellControlPayload::Close { shell_id })
    }

    fn require_file_browser_handle(&self, require_policy_enabled: bool) -> Result<DirectNativeHandle, String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is closed.".into());
        }
        if self.host.protocol != HostProtocol::Native {
            return Err("Remote File Browser is only supported on Versyx Native sessions.".into());
        }
        // Respect lock ordering invariant: read `transport_handle` BEFORE `state`.
        let (handle_conn_id, handle) = {
            let th = self.transport_handle.lock().unwrap();
            match th.as_ref() {
                Some((cid, TransportHandle::Native(h))) => (*cid, (**h).clone()),
                _ => return Err("Session is not currently connected.".into()),
            }
        };
        let st = self.state.lock().unwrap();
        if self.disposed.load(Ordering::Acquire)
            || !st.connected
            || self.active_conn_id.load(Ordering::SeqCst) != handle_conn_id
        {
            return Err("Session is not currently connected.".into());
        }
        if !st.file_browser_supported || !handle.file_browser_supported() {
            return Err(
                "Remote host does not support Remote File Browser / recursive folders (upgrade VersyxDesk Host to v0.1.28+)."
                    .into(),
            );
        }
        if require_policy_enabled {
            if matches!(st.token_role, Some(role) if role != TokenRole::Owner) {
                return Err("Remote File Browser requires the primary Owner access token.".into());
            }
            if !st.file_browser_allowed {
                return Err(
                    "Remote File Browser is disabled on this host. Enable \"Allow remote file browser\" in Host Card Settings."
                        .into(),
                );
            }
        }
        Ok(handle)
    }

    /// Lists interactive-user quick places and local drives on a `v0.1.28+` host (`0x3D`/`0x4B`).
    /// Strictly human-only and opt-in; never exposed via MCP.
    pub async fn browse_remote_roots(&self) -> Result<FileBrowserResponsePayload, String> {
        let handle = self.require_file_browser_handle(true)?;
        let resp = handle
            .request_file_browser(FileBrowserOp::ListRoots, Duration::from_secs(10))
            .await?;
        if !resp.ok {
            return Err(resp
                .error
                .unwrap_or_else(|| "Remote host rejected file browser request.".into()));
        }
        Ok(resp)
    }

    /// Lists entries inside a validated Windows directory on a `v0.1.28+` host (`0x3D`/`0x4B`).
    pub async fn browse_remote_dir(&self, path: &str) -> Result<FileBrowserResponsePayload, String> {
        let clean = sanitize_remote_browse_path(path)?;
        let handle = self.require_file_browser_handle(true)?;
        let resp = handle
            .request_file_browser(
                FileBrowserOp::ListDir { path: clean },
                Duration::from_secs(12),
            )
            .await?;
        if !resp.ok {
            return Err(resp
                .error
                .unwrap_or_else(|| "Remote host rejected directory listing.".into()));
        }
        Ok(resp)
    }

    /// Creates a new subdirectory inside a browsed remote folder (`0x3D`/`0x4B`).
    pub async fn create_remote_dir(
        &self,
        parent_path: &str,
        name: &str,
    ) -> Result<FileBrowserResponsePayload, String> {
        let clean_parent = sanitize_remote_browse_path(parent_path)?;
        let clean_name = validate_strict_windows_segment(name)?;
        let handle = self.require_file_browser_handle(true)?;
        let resp = handle
            .request_file_browser(
                FileBrowserOp::CreateDir {
                    parent_path: clean_parent,
                    name: clean_name,
                },
                Duration::from_secs(10),
            )
            .await?;
        if !resp.ok {
            return Err(resp
                .error
                .unwrap_or_else(|| "Remote host rejected folder creation.".into()));
        }
        Ok(resp)
    }

    /// Renames a remote file or folder (`0x3D`/`0x4B`).
    pub async fn rename_remote_entry(
        &self,
        path: &str,
        new_name: &str,
    ) -> Result<FileBrowserResponsePayload, String> {
        let clean_path = sanitize_remote_browse_path(path)?;
        let clean_name = validate_strict_windows_segment(new_name)?;
        let handle = self.require_file_browser_handle(true)?;
        let resp = handle
            .request_file_browser(
                FileBrowserOp::Rename {
                    path: clean_path,
                    new_name: clean_name,
                },
                Duration::from_secs(10),
            )
            .await?;
        if !resp.ok {
            return Err(resp
                .error
                .unwrap_or_else(|| "Remote host rejected rename request.".into()));
        }
        Ok(resp)
    }

    /// Deletes a remote regular file or empty folder (`0x3D`/`0x4B`, non-recursive).
    pub async fn delete_remote_entry(
        &self,
        path: &str,
    ) -> Result<FileBrowserResponsePayload, String> {
        let clean_path = sanitize_remote_browse_path(path)?;
        let handle = self.require_file_browser_handle(true)?;
        let resp = handle
            .request_file_browser(
                FileBrowserOp::Delete { path: clean_path },
                Duration::from_secs(10),
            )
            .await?;
        if !resp.ok {
            return Err(resp
                .error
                .unwrap_or_else(|| "Remote host rejected delete request.".into()));
        }
        Ok(resp)
    }

    /// Paginates `FileBrowserOp::WalkFolder` across up to `MAX_WALK_FOLDER_PAGES` pages with
    /// strict monotonic-cursor anti-loop validation.
    pub async fn walk_remote_folder_all(
        &self,
        base_dir: Option<String>,
        folder_name: &str,
    ) -> Result<RemoteFolderWalkResult, String> {
        let clean_base = match base_dir {
            Some(ref s) if !s.trim().is_empty() => Some(sanitize_remote_browse_path(s)?),
            _ => None,
        };
        let clean_folder = validate_strict_windows_segment(folder_name)?;
        let handle = self.require_file_browser_handle(clean_base.is_some())?;

        let mut files: Vec<RemoteWalkFileEntry> = Vec::new();
        let mut empty_dirs: Vec<String> = Vec::new();
        let mut seen_files: HashSet<String> = HashSet::new();
        let mut seen_dirs: HashSet<String> = HashSet::new();
        let mut total_bytes: u64 = 0;
        let mut truncated = false;
        let mut resolved_base_dir = clean_base.clone().unwrap_or_default();
        let mut cursor: u32 = 0;

        for page in 0..MAX_WALK_FOLDER_PAGES {
            let resp = handle
                .request_file_browser(
                    FileBrowserOp::WalkFolder {
                        base_dir: clean_base.clone(),
                        folder_name: clean_folder.clone(),
                        cursor,
                        max_entries: MAX_WALK_FOLDER_PAGE_ENTRIES as u16,
                    },
                    Duration::from_secs(15),
                )
                .await?;
            if !resp.ok {
                return Err(resp
                    .error
                    .unwrap_or_else(|| "Remote host rejected folder scan.".into()));
            }
            if let Some(ref cur) = resp.current_path
                && !cur.is_empty()
            {
                resolved_base_dir = cur.clone();
            }
            if resp.truncated {
                truncated = true;
            }
            for wf in resp.walk_files {
                let Ok(segs) = sanitize_native_relative_path(&wf.relative_path) else {
                    continue;
                };
                if segs.len() < 2
                    || segs.first().map(String::as_str) != Some(clean_folder.as_str())
                    || segs.iter().any(|s| is_reserved_transfer_temp_segment(s))
                {
                    continue;
                }
                let norm = segs.join("/");
                let lower = norm.to_ascii_lowercase();
                if !seen_files.insert(lower) {
                    continue;
                }
                if files.len() >= MAX_WALK_FOLDER_FILES
                    || total_bytes.saturating_add(wf.size) > MAX_WALK_FOLDER_TOTAL_BYTES
                {
                    truncated = true;
                    break;
                }
                total_bytes = total_bytes.saturating_add(wf.size);
                files.push(RemoteWalkFileEntry {
                    relative_path: norm,
                    size: wf.size,
                    modified_ms: wf.modified_ms,
                });
            }
            for dir in resp.walk_empty_dirs {
                let Ok(segs) = sanitize_native_relative_path(&dir) else {
                    continue;
                };
                if segs.first().map(String::as_str) != Some(clean_folder.as_str())
                    || segs.iter().any(|s| is_reserved_transfer_temp_segment(s))
                {
                    continue;
                }
                let norm = segs.join("/");
                let lower = norm.to_ascii_lowercase();
                if seen_dirs.insert(lower) && empty_dirs.len() < MAX_WALK_FOLDER_FILES {
                    empty_dirs.push(norm);
                }
            }

            match resp.next_cursor {
                None => break,
                Some(next) => {
                    if next <= cursor {
                        return Err(
                            "Remote host returned a non-monotonic folder scan cursor.".into(),
                        );
                    }
                    if page + 1 >= MAX_WALK_FOLDER_PAGES
                        || files.len() >= MAX_WALK_FOLDER_FILES
                        || total_bytes >= MAX_WALK_FOLDER_TOTAL_BYTES
                    {
                        truncated = true;
                        break;
                    }
                    cursor = next;
                }
            }
        }

        Ok(RemoteFolderWalkResult {
            base_dir: resolved_base_dir,
            files,
            empty_dirs,
            total_bytes,
            truncated,
        })
    }

    fn native_handle(&self) -> Option<DirectNativeHandle> {
        let guard = self.transport_handle.lock().unwrap();
        match guard.as_ref() {
            Some((_, TransportHandle::Native(h))) => Some((**h).clone()),
            _ => None,
        }
    }

    fn upsert_transfer_progress_locked(
        st: &mut SessionMutableState,
        mut info: FileTransferProgressInfo,
    ) -> FileTransferProgressInfo {
        const MAX_TRACKED_TRANSFERS: usize = 32;
        if let Some(ref bid) = info.batch_id {
            let max_done = st
                .transfers
                .iter()
                .filter(|t| t.batch_id.as_deref() == Some(bid.as_str()))
                .map(|t| t.batch_files_done)
                .max()
                .unwrap_or(0)
                .max(info.batch_files_done);
            info.batch_files_done = max_done;
            for t in &mut st.transfers {
                if t.batch_id.as_deref() == Some(bid.as_str()) && t.batch_files_done < max_done {
                    t.batch_files_done = max_done;
                }
            }
        }
        if let Some(existing) = st
            .transfers
            .iter_mut()
            .find(|t| t.transfer_id == info.transfer_id)
        {
            *existing = info.clone();
        } else {
            st.transfers.insert(0, info.clone());
            while st.transfers.len() > MAX_TRACKED_TRANSFERS {
                if let Some(pos) = st.transfers.iter().rposition(|t| t.status.is_terminal()) {
                    st.transfers.remove(pos);
                } else {
                    break;
                }
            }
        }
        info
    }

    fn upsert_transfer_progress(&self, info: FileTransferProgressInfo, broadcast: bool) {
        let mut st = self.state.lock().unwrap();
        let updated = Self::upsert_transfer_progress_locked(&mut st, info);
        if broadcast {
            // Broadcast while holding `state` so a concurrent `dismiss_transfer` /
            // `clear_finished_transfers` cannot emit `FileTransfersCleared` ahead of this update.
            self.broadcast_event(SessionStreamEvent::FileTransferProgress {
                transfer: Box::new(updated),
            });
        }
    }

    /// Lists regular files currently present in the remote host's `VersyxDesk Transfers` directory.
    pub async fn list_remote_files(&self) -> Result<FileListResponsePayload, String> {
        let handle = self
            .native_handle()
            .ok_or_else(|| "Remote transfer browsing is only available on Versyx Native sessions.".to_string())?;
        handle.list_remote_files(Duration::from_secs(10)).await
    }

    /// Uploads a local file to the session, automatically streaming via Versyx Native v2 chunked
    /// transfers (up to 2 GiB, O(1) RAM) when supported and falling back to legacy `<= 25 MiB`
    /// single-packet upload on `<= v0.1.15` hosts or non-Native protocols.
    pub async fn upload_file_from_path(
        self: &Arc<Self>,
        source_path: PathBuf,
    ) -> Result<UploadPathOutcome, String> {
        self.upload_file_from_path_to_dir(source_path, None).await
    }

    fn insert_resumable_spec_locked(
        map: &mut HashMap<u64, ResumableTransferSpec>,
        spec: ResumableTransferSpec,
    ) -> (Vec<u64>, Vec<PathBuf>) {
        let mut evicted_ids: Vec<u64> = Vec::new();
        let mut evicted_parts: Vec<PathBuf> = Vec::new();
        map.insert(spec.transfer_id, spec);
        while map.len() > MAX_RESUMABLE_TRANSFERS {
            let oldest_paused = map
                .iter()
                .filter(|(_, v)| v.paused)
                .map(|(&k, _)| k)
                .min();
            let Some(evict_id) = oldest_paused else {
                break;
            };
            if let Some(evicted) = map.remove(&evict_id) {
                evicted_ids.push(evict_id);
                if let Some(ref bf) = evicted.batch_failed {
                    bf.fetch_add(1, Ordering::AcqRel);
                }
                if let ResumableTransferKind::Download { part_path, .. } = evicted.kind {
                    evicted_parts.push(part_path);
                }
            }
        }
        (evicted_ids, evicted_parts)
    }

    fn finalize_evicted_resumables(&self, evicted_ids: Vec<u64>, evicted_parts: Vec<PathBuf>) {
        for part_path in evicted_parts {
            remove_part_file_async(part_path);
        }
        if evicted_ids.is_empty() {
            return;
        }
        {
            let mut st = self.state.lock().unwrap();
            let now = Utc::now().timestamp_millis();
            for tid in evicted_ids {
                if let Some(t) = st.transfers.iter_mut().find(|t| t.transfer_id == tid)
                    && !t.status.is_terminal()
                {
                    t.status = FileTransferState::Failed;
                    t.can_resume = false;
                    t.error = Some("Paused transfer evicted after queue limit.".into());
                    t.updated_at_ms = now;
                    self.broadcast_event(SessionStreamEvent::FileTransferProgress {
                        transfer: Box::new(t.clone()),
                    });
                }
            }
        }
        self.transfer_slot_notify.notify_waiters();
    }

    fn seed_resume_progress_from_existing(&self, existing_ui_id: Option<u64>) -> (u64, u64, u64) {
        let Some(tid) = existing_ui_id else {
            return (0, 0, 0);
        };
        self.state
            .lock()
            .unwrap()
            .transfers
            .iter()
            .find(|t| t.transfer_id == tid)
            .map(|t| (t.bytes_transferred, t.total_bytes, t.resumed_from_bytes))
            .unwrap_or((0, 0, 0))
    }

    async fn wait_for_batch_paused_settlement(
        &self,
        batch_id: &str,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> u32 {
        loop {
            if *cancel_rx.borrow() || self.disposed.load(Ordering::Acquire) {
                break;
            }
            let notified = self.transfer_slot_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let (paused_or_active_in_batch, can_still_progress) = {
                let st = self.state.lock().unwrap();
                let count = st
                    .transfers
                    .iter()
                    .filter(|t| {
                        t.batch_id.as_deref() == Some(batch_id) && !t.status.is_terminal()
                    })
                    .count() as u32;
                let can_prog = st.connected || st.connecting || st.reconnect.is_some();
                (count, can_prog)
            };
            if paused_or_active_in_batch == 0 || !can_still_progress {
                return paused_or_active_in_batch;
            }
            // Also exit if every remaining batch transfer is paused with exhausted auto-resume.
            let any_auto_resuming = {
                let resumables = self.resumable_transfers.lock().unwrap();
                let cancels = self.transfer_cancels.lock().unwrap();
                resumables.values().any(|s| {
                    s.batch_id.as_deref() == Some(batch_id)
                        && (!s.paused
                            || s.auto_resume_attempts < MAX_AUTO_RESUME_ATTEMPTS
                            || cancels.contains_key(&s.transfer_id))
                })
            };
            if !any_auto_resuming {
                return paused_or_active_in_batch;
            }
            tokio::select! {
                biased;
                _ = wait_cancelled(cancel_rx) => break,
                _ = &mut notified => {}
                _ = tokio::time::sleep(Duration::from_millis(250)) => {}
            }
        }
        self.state
            .lock()
            .unwrap()
            .transfers
            .iter()
            .filter(|t| t.batch_id.as_deref() == Some(batch_id) && t.status.is_paused())
            .count() as u32
    }

    /// Copies a local regular file into this Direct RDP session's active sandboxed Shared Drive
    /// (`\\tsclient\VersyxDesk`). Human-only (never exposed via MCP or autonomous AI tools) and
    /// executes all filesystem I/O off the Tokio runtime via `spawn_blocking`.
    pub async fn copy_file_to_rdp_shared_drive(
        &self,
        source_path: PathBuf,
    ) -> Result<TransferredFileInfo, String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is disposed.".into());
        }
        if self.host.protocol != HostProtocol::Rdp {
            return Err(
                "RDP Shared Drive copy is only supported for Direct RDP sessions.".into(),
            );
        }
        let shared_dir = {
            let st = self.state.lock().unwrap();
            if !st.rdp_drive_enabled {
                return Err(
                    "RDP Drive Redirection is disabled on this session. Enable Drive Redirection in Edit Host and reconnect."
                        .into(),
                );
            }
            st.rdp_shared_dir
                .clone()
                .ok_or_else(|| "RDP shared folder path is unavailable.".to_string())?
        };
        let shared_dir_path = PathBuf::from(shared_dir);
        let (dest_path, dest_name, copied) = tokio::task::spawn_blocking(move || {
            copy_local_file_to_rdp_shared_dir(&shared_dir_path, &source_path)
        })
        .await
        .map_err(|e| format!("RDP Shared Drive copy worker failed: {e}"))??;

        let now = Utc::now();
        let remote_path = format!(r"\\tsclient\{RDP_DRIVE_SHARE_NAME}\{dest_name}");
        let info = TransferredFileInfo {
            name: dest_name.clone(),
            size: copied,
            updated_at: now.to_rfc3339(),
            path: display_rdp_shared_dir(&dest_path),
            remote_path: Some(remote_path),
        };
        {
            let mut st = self.state.lock().unwrap();
            self.push_rdp_drive_activity(
                &mut st,
                RdpDriveActivityEntry {
                    action: "local_copy".to_string(),
                    path: format!("\\{dest_name}"),
                    bytes: copied,
                    timestamp_ms: now.timestamp_millis(),
                },
            );
        }
        self.broadcast_event(SessionStreamEvent::FileTransferred { file: info.clone() });
        self.broadcast_event(SessionStreamEvent::AgentHud {
            text: format!(
                "Copied {dest_name} to RDP Shared Drive (\\\\tsclient\\{RDP_DRIVE_SHARE_NAME})"
            ),
            kind: "info".into(),
            timestamp: now.timestamp_millis(),
        });
        Ok(info)
    }

    /// Uploads a local file to `VersyxDesk Transfers` (`remote_dir == None`) or to a browsed
    /// remote folder (`remote_dir == Some(...)`, requires `v0.1.28+` host with Remote File Browser).
    /// On Direct RDP sessions with Drive Redirection enabled, copies directly into the active
    /// RDP Shared Drive (`\\tsclient\VersyxDesk`).
    pub async fn upload_file_from_path_to_dir(
        self: &Arc<Self>,
        source_path: PathBuf,
        remote_dir: Option<String>,
    ) -> Result<UploadPathOutcome, String> {
        let clean_remote_dir = match remote_dir {
            Some(ref s) if !s.trim().is_empty() => Some(sanitize_remote_browse_path(s)?),
            _ => None,
        };
        if self.host.protocol == HostProtocol::Rdp && clean_remote_dir.is_none() {
            let drive_active = self.state.lock().unwrap().rdp_drive_enabled;
            if drive_active {
                let info = self.copy_file_to_rdp_shared_drive(source_path).await?;
                return Ok(UploadPathOutcome::Legacy(info));
            }
        }
        let meta = tokio::fs::metadata(&source_path)
            .await
            .map_err(|e| format!("Failed reading file metadata: {e}"))?;
        if !meta.is_file() {
            return Err("Folders must be uploaded using Send Folder.".into());
        }
        if let Some(handle) = self.native_handle()
            && handle.file_transfer_v2_capabilities().0
        {
            if clean_remote_dir.is_some() {
                let _ = self.require_file_browser_handle(true)?;
            }
            let info = self
                .start_chunked_upload_internal(
                    source_path,
                    None,
                    clean_remote_dir,
                    None,
                    None,
                    None,
                    0,
                )
                .await
                .map_err(TransferStartError::into_message)?;
            return Ok(UploadPathOutcome::Chunked(info));
        }
        if clean_remote_dir.is_some() {
            return Err(
                "Uploading to a specific remote directory requires a connected Versyx Native v0.1.28+ host."
                    .into(),
            );
        }

        let size = meta.len();
        if size > MAX_TRANSFER_BYTES as u64 {
            let is_native = self.host.protocol == HostProtocol::Native;
            return Err(if is_native {
                format!(
                    "File exceeds {} MB limit on legacy host (upgrade VersyxDesk-Host to v0.1.16+ for files up to 2 GB).",
                    MAX_TRANSFER_BYTES / (1024 * 1024)
                )
            } else {
                format!(
                    "File exceeds maximum transfer size of {} MB.",
                    MAX_TRANSFER_BYTES / (1024 * 1024)
                )
            });
        }
        let raw_name = source_path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| "Invalid file path (missing filename).".to_string())?
            .to_string();
        let bytes = tokio::fs::read(&source_path)
            .await
            .map_err(|e| format!("Failed reading file: {e}"))?;
        let saved = self.save_transferred_file_async(&raw_name, bytes).await?;
        Ok(UploadPathOutcome::Legacy(saved))
    }

    /// Streams a local file to a Versyx Native v2 host in `256 KiB` chunks with SHA-256 verification,
    /// automatic reconnect resume on `v0.1.28+` hosts, and cancellation support.
    pub async fn start_chunked_upload_from_path(
        self: &Arc<Self>,
        source_path: PathBuf,
    ) -> Result<FileTransferProgressInfo, String> {
        self.start_chunked_upload_internal(source_path, None, None, None, None, None, 0)
            .await
            .map_err(TransferStartError::into_message)
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_chunked_upload_internal(
        self: &Arc<Self>,
        source_path: PathBuf,
        relative_path: Option<String>,
        remote_dir: Option<String>,
        existing_ui_transfer_id: Option<u64>,
        batch: Option<TransferBatchContext>,
        completion_tx: Option<oneshot::Sender<TransferTaskOutcome>>,
        auto_resume_attempts: u32,
    ) -> Result<FileTransferProgressInfo, TransferStartError> {
        let meta = tokio::fs::metadata(&source_path)
            .await
            .map_err(|e| TransferStartError::Other(format!("Failed reading source file: {e}")))?;
        if !meta.is_file() {
            return Err(TransferStartError::Other(
                "Only regular files can be uploaded.".into(),
            ));
        }
        let clean_remote_dir = match remote_dir {
            Some(ref s) if !s.trim().is_empty() => {
                Some(sanitize_remote_browse_path(s).map_err(TransferStartError::Other)?)
            }
            _ => None,
        };
        let clean_relative_path = match relative_path {
            Some(ref s) if !s.trim().is_empty() => Some(
                sanitize_native_relative_path(s)
                    .map_err(TransferStartError::Other)?
                    .join("/"),
            ),
            _ => None,
        };
        let raw_name = source_path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| TransferStartError::Other("Invalid source filename.".to_string()))?;
        let is_extended = clean_remote_dir.is_some() || clean_relative_path.is_some();
        let clean_name = if is_extended {
            validate_strict_windows_segment(raw_name).map_err(TransferStartError::Other)?
        } else {
            sanitize_native_filename(raw_name).map_err(TransferStartError::Other)?
        };
        if let Some(ref rel) = clean_relative_path
            && rel.rsplit('/').next() != Some(clean_name.as_str())
        {
            return Err(TransferStartError::Other(
                "Relative upload path leaf segment must match filename.".into(),
            ));
        }
        let total_bytes = meta.len();

        let handle = self.native_handle().ok_or_else(|| {
            TransferStartError::Other(
                "Chunked transfers require an active Versyx Native connection.".to_string(),
            )
        })?;
        let (supported, max_bytes) = handle.file_transfer_v2_capabilities();
        if !supported {
            return Err(TransferStartError::Other(
                "Remote host does not support chunked file transfers (upgrade VersyxDesk-Host to v0.1.16+)."
                    .into(),
            ));
        }
        let m15_supported = handle.file_browser_supported();
        if is_extended && !m15_supported {
            return Err(TransferStartError::Other(
                "Recursive folders and Remote File Browser uploads require VersyxDesk Host v0.1.28+."
                    .into(),
            ));
        }
        if clean_remote_dir.is_some() {
            let _ = self
                .require_file_browser_handle(true)
                .map_err(TransferStartError::Other)?;
        }
        if total_bytes > max_bytes {
            return Err(TransferStartError::Other(format!(
                "File exceeds host chunked transfer limit of {} MiB.",
                max_bytes / (1024 * 1024)
            )));
        }

        let use_resume = m15_supported && total_bytes > 0;
        let (ui_transfer_id, wire_transfer_id) = match existing_ui_transfer_id {
            Some(existing) => (
                existing,
                self.next_transfer_id.fetch_add(1, Ordering::Relaxed),
            ),
            None => {
                let id = self.next_transfer_id.fetch_add(1, Ordering::Relaxed);
                (id, id)
            }
        };
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        // Strict lock order: `resumable_transfers` -> `transfer_cancels`. Atomically verifies
        // resumed transfers were not concurrently cancelled across async preflight `.await`s AND
        // registers `ResumableTransferSpec` upfront before `tokio::spawn`.
        let (evicted_ids, evicted_parts) = {
            let mut resumables = self.resumable_transfers.lock().unwrap();
            let mut cancels = self.transfer_cancels.lock().unwrap();
            if existing_ui_transfer_id.is_some() && !resumables.contains_key(&ui_transfer_id) {
                return Err(TransferStartError::Other(
                    "Transfer was cancelled before resume started.".into(),
                ));
            }
            if cancels.contains_key(&ui_transfer_id) {
                return Err(TransferStartError::Other(
                    "This transfer is already running.".into(),
                ));
            }
            if cancels.len() >= MAX_CONCURRENT_FILE_TRANSFERS {
                return Err(TransferStartError::SlotFull);
            }
            cancels.insert(ui_transfer_id, (wire_transfer_id, cancel_tx.clone()));
            if use_resume {
                Self::insert_resumable_spec_locked(
                    &mut resumables,
                    ResumableTransferSpec {
                        transfer_id: ui_transfer_id,
                        kind: ResumableTransferKind::Upload {
                            source_path: source_path.clone(),
                            relative_path: clean_relative_path.clone(),
                            remote_dir: clean_remote_dir.clone(),
                        },
                        batch_id: batch.as_ref().map(|b| b.batch_id.clone()),
                        batch_label: batch.as_ref().map(|b| b.batch_label.clone()),
                        batch_done: batch.as_ref().map(|b| b.files_done.clone()),
                        batch_failed: batch.as_ref().map(|b| b.files_failed.clone()),
                        batch_files_total: batch.as_ref().map(|b| b.files_total).unwrap_or(0),
                        auto_resume_attempts,
                        paused: false,
                    },
                )
            } else {
                (Vec::new(), Vec::new())
            }
        };
        let mut cancel_guard = TransferCancelGuard {
            session: self.clone(),
            ui_transfer_id,
            wire_transfer_id,
        };

        let (mut wire_rx, mut sink_guard) = match handle.register_transfer_sink(wire_transfer_id) {
            Ok(pair) => pair,
            Err(err) => {
                if use_resume && existing_ui_transfer_id.is_none() {
                    self.resumable_transfers
                        .lock()
                        .unwrap()
                        .remove(&ui_transfer_id);
                }
                self.finalize_evicted_resumables(evicted_ids, evicted_parts);
                return Err(TransferStartError::Other(err));
            }
        };
        self.finalize_evicted_resumables(evicted_ids, evicted_parts);

        let (seed_bytes, _, seed_resumed) =
            self.seed_resume_progress_from_existing(existing_ui_transfer_id);
        let batch_done_now = batch
            .as_ref()
            .map(|b| b.files_done.load(Ordering::Acquire))
            .unwrap_or(0);
        let initial = FileTransferProgressInfo {
            transfer_id: ui_transfer_id,
            direction: FileTransferDirection::Upload,
            filename: clean_name.clone(),
            bytes_transferred: seed_bytes.min(total_bytes),
            total_bytes,
            speed_bytes_per_sec: 0,
            status: FileTransferState::Pending,
            local_path: Some(source_path.to_string_lossy().to_string()),
            remote_path: None,
            sha256: None,
            error: None,
            relative_path: clean_relative_path.clone(),
            remote_dir: clean_remote_dir.clone(),
            batch_id: batch.as_ref().map(|b| b.batch_id.clone()),
            batch_label: batch.as_ref().map(|b| b.batch_label.clone()),
            batch_files_done: batch_done_now,
            batch_files_total: batch.as_ref().map(|b| b.files_total).unwrap_or(0),
            resumed_from_bytes: seed_resumed.min(total_bytes),
            can_resume: false,
            updated_at_ms: Utc::now().timestamp_millis(),
        };
        self.upsert_transfer_progress(initial.clone(), true);

        let sess = self.clone();
        let mut progress = initial.clone();
        let quiet_hud = batch.is_some();

        tokio::spawn(async move {
            let mut active_wire_id = wire_transfer_id;
            let mut completion_tx = completion_tx;

            let finish = |sess: &Arc<DesktopSession>,
                          progress: &mut FileTransferProgressInfo,
                          status: FileTransferState,
                          err: Option<String>,
                          hud: Option<(String, &str)>,
                          completion_tx: &mut Option<oneshot::Sender<TransferTaskOutcome>>| {
                sess.resumable_transfers
                    .lock()
                    .unwrap()
                    .remove(&ui_transfer_id);
                progress.status = status;
                progress.can_resume = false;
                progress.error = err.clone();
                if let Some(ref b) = batch {
                    if status == FileTransferState::Completed {
                        let done = b.files_done.fetch_add(1, Ordering::AcqRel) + 1;
                        progress.batch_files_done = done;
                    } else {
                        if status == FileTransferState::Failed {
                            b.files_failed.fetch_add(1, Ordering::AcqRel);
                        }
                        progress.batch_files_done = b.files_done.load(Ordering::Acquire);
                    }
                }
                progress.updated_at_ms = Utc::now().timestamp_millis();
                sess.upsert_transfer_progress(progress.clone(), true);
                if status == FileTransferState::Completed
                    && progress.direction == FileTransferDirection::Upload
                    && !sess.disposed.load(Ordering::Acquire)
                {
                    sess.schedule_completed_upload_auto_clear(
                        ui_transfer_id,
                        COMPLETED_UPLOAD_AUTO_CLEAR_DELAY,
                    );
                }
                if !quiet_hud
                    && let Some((text, kind)) = hud
                {
                    sess.broadcast_event(SessionStreamEvent::AgentHud {
                        text,
                        kind: kind.into(),
                        timestamp: Utc::now().timestamp_millis(),
                    });
                }
                if let Some(tx) = completion_tx.take() {
                    let outcome = match status {
                        FileTransferState::Completed => TransferTaskOutcome::Completed,
                        FileTransferState::Cancelled => TransferTaskOutcome::Cancelled,
                        _ => TransferTaskOutcome::Failed(
                            err.unwrap_or_else(|| "Transfer failed.".into()),
                        ),
                    };
                    let _ = tx.send(outcome);
                }
            };

            // 0. Open the local source file ONCE and pre-compute SHA-256 before `FileTransferBegin`
            //    so the host verifies exact content integrity BEFORE committing and eliminating
            //    double-open path/symlink TOCTOU.
            let mut file = match tokio::fs::File::open(&source_path).await {
                Ok(f) => f,
                Err(e) => {
                    finish(
                        &sess,
                        &mut progress,
                        FileTransferState::Failed,
                        Some(format!("Failed opening local file: {e}")),
                        Some((format!("Upload failed ({clean_name}): {e}"), "warning")),
                        &mut completion_tx,
                    );
                    drop(sink_guard);
                    drop(cancel_guard);
                    return;
                }
            };
            let expected_sha = {
                let mut pre_hasher = Sha256::new();
                let mut pre_buf = vec![0u8; FILE_CHUNK_SIZE];
                let mut pre_total: u64 = 0;
                loop {
                    if *cancel_rx.borrow() {
                        finish(
                            &sess,
                            &mut progress,
                            FileTransferState::Cancelled,
                            Some("Cancelled by user.".into()),
                            Some((format!("Upload cancelled: {clean_name}"), "warning")),
                            &mut completion_tx,
                        );
                        drop(sink_guard);
                        drop(cancel_guard);
                        return;
                    }
                    let read_res = tokio::select! {
                        biased;
                        _ = wait_cancelled(&mut cancel_rx) => {
                            finish(
                                &sess,
                                &mut progress,
                                FileTransferState::Cancelled,
                                Some("Cancelled by user.".into()),
                                Some((format!("Upload cancelled: {clean_name}"), "warning")),
                                &mut completion_tx,
                            );
                            drop(sink_guard);
                            drop(cancel_guard);
                            return;
                        }
                        r = file.read(&mut pre_buf) => r,
                    };
                    let n = match read_res {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(e) => {
                            finish(
                                &sess,
                                &mut progress,
                                FileTransferState::Failed,
                                Some(format!("Local read error while hashing: {e}")),
                                Some((format!("Upload failed ({clean_name}): {e}"), "warning")),
                                &mut completion_tx,
                            );
                            drop(sink_guard);
                            drop(cancel_guard);
                            return;
                        }
                    };
                    pre_hasher.update(&pre_buf[..n]);
                    pre_total = pre_total.saturating_add(n as u64);
                    if pre_total > total_bytes {
                        finish(
                            &sess,
                            &mut progress,
                            FileTransferState::Failed,
                            Some("Local file grew while preparing upload.".into()),
                            Some((
                                format!("Upload failed ({clean_name}): local file changed"),
                                "warning",
                            )),
                            &mut completion_tx,
                        );
                        drop(sink_guard);
                        drop(cancel_guard);
                        return;
                    }
                }
                if pre_total != total_bytes {
                    finish(
                        &sess,
                        &mut progress,
                        FileTransferState::Failed,
                        Some("Local file size changed while preparing upload.".into()),
                        Some((
                            format!("Upload failed ({clean_name}): local file changed"),
                            "warning",
                        )),
                        &mut completion_tx,
                    );
                    drop(sink_guard);
                    drop(cancel_guard);
                    return;
                }
                if let Err(e) =
                    tokio::io::AsyncSeekExt::seek(&mut file, std::io::SeekFrom::Start(0)).await
                {
                    finish(
                        &sess,
                        &mut progress,
                        FileTransferState::Failed,
                        Some(format!("Local seek error before upload: {e}")),
                        Some((format!("Upload failed ({clean_name}): {e}"), "warning")),
                        &mut completion_tx,
                    );
                    drop(sink_guard);
                    drop(cancel_guard);
                    return;
                }
                hex_encode(&pre_hasher.finalize())
            };

            let resume_key = compute_upload_resume_key(
                clean_remote_dir.as_deref().unwrap_or(""),
                clean_relative_path.as_deref().unwrap_or(&clean_name),
                total_bytes,
                &expected_sha,
            );

            let pause_for_resume = |sess: &Arc<DesktopSession>,
                                    progress: &mut FileTransferProgressInfo,
                                    cancel_rx: &watch::Receiver<bool>,
                                    wire_id: u64,
                                    reason: String,
                                    completion_tx: &mut Option<oneshot::Sender<TransferTaskOutcome>>|
             -> bool {
                // Strict lock order: `resumable_transfers` -> `transfer_cancels` -> `state`.
                // Atomically checks cancel/dispose, marks `paused = true`, releases our slot, AND
                // writes `Paused` into `st.transfers` before releasing locks so a concurrent
                // `cancel_transfer` or fast reconnect auto-resume can never clobber `st.transfers`.
                let paused_snapshot = {
                    let mut resumables = sess.resumable_transfers.lock().unwrap();
                    let mut cancels = sess.transfer_cancels.lock().unwrap();
                    if sess.disposed.load(Ordering::Acquire) || *cancel_rx.borrow() {
                        None
                    } else if let Some(spec) = resumables.get_mut(&ui_transfer_id) {
                        spec.paused = true;
                        if cancels
                            .get(&ui_transfer_id)
                            .is_some_and(|(wid, _)| *wid == wire_id)
                        {
                            cancels.remove(&ui_transfer_id);
                        }
                        progress.status = FileTransferState::Paused;
                        progress.can_resume = true;
                        progress.speed_bytes_per_sec = 0;
                        progress.error = Some(reason);
                        progress.updated_at_ms = Utc::now().timestamp_millis();
                        let mut st = sess.state.lock().unwrap();
                        let snap = DesktopSession::upsert_transfer_progress_locked(
                            &mut st,
                            progress.clone(),
                        );
                        sess.broadcast_event(SessionStreamEvent::FileTransferProgress {
                            transfer: Box::new(snap),
                        });
                        Some(())
                    } else {
                        None
                    }
                };
                if paused_snapshot.is_none() {
                    return false;
                }
                sess.transfer_slot_notify.notify_waiters();
                if let Some(tx) = completion_tx.take() {
                    let _ = tx.send(TransferTaskOutcome::Paused);
                }
                true
            };

            if *cancel_rx.borrow() {
                finish(
                    &sess,
                    &mut progress,
                    FileTransferState::Cancelled,
                    Some("Cancelled by user.".into()),
                    Some((format!("Upload cancelled: {clean_name}"), "warning")),
                    &mut completion_tx,
                );
                drop(sink_guard);
                drop(cancel_guard);
                return;
            }

            // 1. Negotiate `FileTransferBegin` -> `Accepted` (with at most 1 automatic `force_fresh`
            //    restart if the host advertises a partial `.part` whose prefix SHA-256 does not match).
            let mut negotiated: Option<(u64, Sha256)> = None;
            let mut neg_error: Option<(FileTransferState, String, bool)> = None;

            for attempt in 0..2u8 {
                let force_fresh = attempt == 1;
                if force_fresh {
                    if *cancel_rx.borrow() {
                        neg_error = Some((
                            FileTransferState::Cancelled,
                            "Cancelled by user.".into(),
                            false,
                        ));
                        break;
                    }
                    let next_wire = sess.next_transfer_id.fetch_add(1, Ordering::Relaxed);
                    let (new_rx, new_guard) = match handle.register_transfer_sink(next_wire) {
                        Ok(pair) => pair,
                        Err(err) => {
                            neg_error = Some((FileTransferState::Failed, err, false));
                            break;
                        }
                    };
                    drop(sink_guard);
                    wire_rx = new_rx;
                    sink_guard = new_guard;
                    active_wire_id = next_wire;
                    {
                        let mut cancels = sess.transfer_cancels.lock().unwrap();
                        if let Some(entry) = cancels.get_mut(&ui_transfer_id) {
                            entry.0 = next_wire;
                        }
                    }
                    cancel_guard.wire_transfer_id = next_wire;
                    if let Err(e) =
                        tokio::io::AsyncSeekExt::seek(&mut file, std::io::SeekFrom::Start(0)).await
                    {
                        neg_error = Some((
                            FileTransferState::Failed,
                            format!("Local seek error before upload retry: {e}"),
                            false,
                        ));
                        break;
                    }
                }

                if let Err(err) = handle.send_file_transfer_begin(FileTransferBeginPayload {
                    transfer_id: active_wire_id,
                    direction: FileTransferDirection::Upload,
                    filename: clean_name.clone(),
                    total_bytes,
                    sha256: Some(expected_sha.clone()),
                    relative_path: clean_relative_path.clone(),
                    remote_dir: clean_remote_dir.clone(),
                    resume_key: use_resume.then(|| resume_key.clone()),
                    resume_offset: if use_resume && force_fresh {
                        Some(0)
                    } else {
                        None
                    },
                    resume_prefix_sha256: None,
                }) {
                    let disconnected = err.contains("closed");
                    neg_error = Some((FileTransferState::Failed, err, disconnected));
                    break;
                }

                if *cancel_rx.borrow() {
                    let _ = handle.send_file_transfer_cancel(
                        active_wire_id,
                        Some("Cancelled by user.".into()),
                    );
                    neg_error = Some((
                        FileTransferState::Cancelled,
                        "Cancelled by user.".into(),
                        false,
                    ));
                    break;
                }

                let accept_timeout = if use_resume {
                    Duration::from_secs(60)
                } else {
                    Duration::from_secs(15)
                };
                let accepted = tokio::select! {
                    biased;
                    _ = wait_cancelled(&mut cancel_rx) => Err((
                        FileTransferState::Cancelled,
                        "Cancelled by user.".to_string(),
                        false,
                    )),
                    res = tokio::time::timeout(accept_timeout, async {
                        while let Some(msg) = wire_rx.recv().await {
                            if let FileTransferWireMessage::Event(ev) = msg {
                                match ev.phase {
                                    FileTransferPhase::Accepted => return Ok(ev),
                                    FileTransferPhase::Cancelled => {
                                        return Err((
                                            FileTransferState::Cancelled,
                                            ev.error.unwrap_or_else(|| "Cancelled by host.".into()),
                                            false,
                                        ));
                                    }
                                    FileTransferPhase::Failed => {
                                        return Err((
                                            FileTransferState::Failed,
                                            ev.error.unwrap_or_else(|| "Host rejected upload.".into()),
                                            false,
                                        ));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Err((
                            FileTransferState::Failed,
                            "Connection closed before host accepted upload.".into(),
                            true,
                        ))
                    }) => {
                        match res {
                            Ok(inner) => inner,
                            Err(_) => Err((
                                FileTransferState::Failed,
                                "Timed out waiting for host upload acceptance.".into(),
                                false,
                            )),
                        }
                    }
                };

                match accepted {
                    Err((st, err, disconnected)) => {
                        if (st == FileTransferState::Cancelled && *cancel_rx.borrow())
                            || (st != FileTransferState::Cancelled && err.contains("Timed out"))
                        {
                            let _ = handle.send_file_transfer_cancel(active_wire_id, Some(err.clone()));
                        }
                        neg_error = Some((st, err, disconnected));
                        break;
                    }
                    Ok(ev) => {
                        let offered_offset = ev.resume_offset.unwrap_or(0);
                        if !use_resume || offered_offset == 0 {
                            negotiated = Some((0, Sha256::new()));
                            break;
                        }
                        if offered_offset > total_bytes
                            || (offered_offset % FILE_CHUNK_SIZE as u64) != 0
                        {
                            let _ = handle.send_file_transfer_cancel(
                                active_wire_id,
                                Some("Invalid resume offset from host.".into()),
                            );
                            if !force_fresh {
                                if !await_cancel_ack_before_fresh_retry(&mut wire_rx, &mut cancel_rx).await {
                                    neg_error = if *cancel_rx.borrow() {
                                        Some((FileTransferState::Cancelled, "Cancelled by user.".into(), false))
                                    } else {
                                        Some((FileTransferState::Failed, "Connection closed before fresh upload retry.".into(), true))
                                    };
                                    break;
                                }
                                continue;
                            }
                            neg_error = Some((
                                FileTransferState::Failed,
                                "Host returned invalid upload resume offset.".into(),
                                false,
                            ));
                            break;
                        }
                        let Some(ref host_prefix_sha) = ev.resume_prefix_sha256 else {
                            let _ = handle.send_file_transfer_cancel(
                                active_wire_id,
                                Some("Host omitted resume prefix digest.".into()),
                            );
                            if !force_fresh {
                                if !await_cancel_ack_before_fresh_retry(&mut wire_rx, &mut cancel_rx).await {
                                    neg_error = if *cancel_rx.borrow() {
                                        Some((FileTransferState::Cancelled, "Cancelled by user.".into(), false))
                                    } else {
                                        Some((FileTransferState::Failed, "Connection closed before fresh upload retry.".into(), true))
                                    };
                                    break;
                                }
                                continue;
                            }
                            neg_error = Some((
                                FileTransferState::Failed,
                                "Host omitted resume prefix SHA-256.".into(),
                                false,
                            ));
                            break;
                        };
                        // Verify local file bytes `[0..offered_offset]` match the host's partial
                        // `.part` prefix SHA-256 while warming `resume_hasher` in a single pass.
                        let mut resume_hasher = Sha256::new();
                        let mut prefix_buf = vec![0u8; FILE_CHUNK_SIZE];
                        let mut hashed: u64 = 0;
                        let mut read_err: Option<(FileTransferState, String)> = None;
                        while hashed < offered_offset {
                            if *cancel_rx.borrow() {
                                read_err = Some((
                                    FileTransferState::Cancelled,
                                    "Cancelled by user.".into(),
                                ));
                                break;
                            }
                            let want =
                                (offered_offset - hashed).min(FILE_CHUNK_SIZE as u64) as usize;
                            let r = tokio::select! {
                                biased;
                                _ = wait_cancelled(&mut cancel_rx) => {
                                    read_err = Some((
                                        FileTransferState::Cancelled,
                                        "Cancelled by user.".into(),
                                    ));
                                    break;
                                }
                                res = file.read(&mut prefix_buf[..want]) => res,
                            };
                            match r {
                                Ok(0) => {
                                    read_err = Some((
                                        FileTransferState::Failed,
                                        "Local file shrank while verifying upload resume prefix."
                                            .into(),
                                    ));
                                    break;
                                }
                                Ok(n) => {
                                    resume_hasher.update(&prefix_buf[..n]);
                                    hashed += n as u64;
                                }
                                Err(e) => {
                                    read_err = Some((
                                        FileTransferState::Failed,
                                        format!("Local read error verifying resume prefix: {e}"),
                                    ));
                                    break;
                                }
                            }
                        }
                        if let Some((st, msg)) = read_err {
                            let _ = handle.send_file_transfer_cancel(active_wire_id, Some(msg.clone()));
                            neg_error = Some((st, msg, false));
                            break;
                        }
                        let local_prefix_sha = hex_encode(&resume_hasher.clone().finalize());
                        if constant_time_hex_eq(&local_prefix_sha, host_prefix_sha) {
                            negotiated = Some((offered_offset, resume_hasher));
                            break;
                        }
                        // Prefix mismatch: cancel stale partial upload, wait for host to release
                        // its exclusive `.vxd-resume-*.part` handle (`Cancelled` ack), and retry
                        // once with explicit `resume_offset: Some(0)` (`force_fresh`).
                        let _ = handle.send_file_transfer_cancel(
                            active_wire_id,
                            Some("Resume prefix mismatch — restarting fresh.".into()),
                        );
                        if force_fresh {
                            neg_error = Some((
                                FileTransferState::Failed,
                                "Upload resume prefix mismatch persisted after fresh restart.".into(),
                                false,
                            ));
                            break;
                        }
                        if !await_cancel_ack_before_fresh_retry(&mut wire_rx, &mut cancel_rx).await {
                            neg_error = if *cancel_rx.borrow() {
                                Some((
                                    FileTransferState::Cancelled,
                                    "Cancelled by user.".into(),
                                    false,
                                ))
                            } else {
                                Some((
                                    FileTransferState::Failed,
                                    "Connection closed while resetting stale partial upload.".into(),
                                    true,
                                ))
                            };
                            break;
                        }
                    }
                }
            }

            if let Some((st, err, disconnected)) = neg_error {
                if disconnected
                    && use_resume
                    && st != FileTransferState::Cancelled
                    && !*cancel_rx.borrow()
                    && !sess.disposed.load(Ordering::Acquire)
                {
                    let paused_ok = pause_for_resume(
                        &sess,
                        &mut progress,
                        &cancel_rx,
                        active_wire_id,
                        "Connection lost — paused for resume.".into(),
                        &mut completion_tx,
                    );
                    if !paused_ok {
                        finish(
                            &sess,
                            &mut progress,
                            FileTransferState::Cancelled,
                            Some("Cancelled by user.".into()),
                            (!sess.disposed.load(Ordering::Acquire))
                                .then(|| (format!("Upload cancelled: {clean_name}"), "warning")),
                            &mut completion_tx,
                        );
                    }
                    drop(sink_guard);
                    drop(cancel_guard);
                    if paused_ok
                        && sess.connected_atomic.load(Ordering::Acquire)
                        && !sess.disposed.load(Ordering::Acquire)
                    {
                        sess.trigger_auto_resume_paused_transfers();
                    }
                    return;
                }
                let hud = Some((
                    if st == FileTransferState::Cancelled {
                        format!("Upload cancelled: {clean_name}")
                    } else {
                        format!("Upload failed ({clean_name}): {err}")
                    },
                    "warning",
                ));
                finish(&sess, &mut progress, st, Some(err), hud, &mut completion_tx);
                drop(sink_guard);
                drop(cancel_guard);
                return;
            }

            let (start_offset, mut hasher) = negotiated.unwrap_or((0, Sha256::new()));

            // 2. Stream remaining chunks `[start_offset..total_bytes]` onto the bounded bulk queue.
            progress.status = FileTransferState::InProgress;
            progress.resumed_from_bytes = start_offset;
            progress.bytes_transferred = start_offset;
            progress.can_resume = false;
            progress.error = None;
            progress.updated_at_ms = Utc::now().timestamp_millis();
            sess.upsert_transfer_progress(progress.clone(), true);

            let mut buf = vec![0u8; FILE_CHUNK_SIZE];
            let mut offset: u64 = start_offset;
            let mut seq: u32 = (start_offset / FILE_CHUNK_SIZE as u64) as u32;
            let started = Instant::now();
            let mut last_emit: Option<Instant> = None;
            // Tuple: (state, error_msg, notify_host, is_transport_disconnect)
            let mut stream_err: Option<(FileTransferState, String, bool, bool)> = None;

            if offset >= total_bytes {
                // Covers both 0-byte uploads and resumed uploads where host already holds 100% of bytes.
                let chunk = FileChunkPayload {
                    transfer_id: active_wire_id,
                    seq,
                    offset,
                    eof: true,
                    data: Vec::new(),
                };
                let send_fut = handle.send_file_chunk_upload(chunk);
                tokio::pin!(send_fut);
                let send_res: Result<(), (FileTransferState, String, bool, bool)> = loop {
                    tokio::select! {
                        biased;
                        _ = wait_cancelled(&mut cancel_rx) => {
                            break Err((FileTransferState::Cancelled, "Cancelled by user.".to_string(), false, false));
                        }
                        wire_opt = wire_rx.recv() => {
                            match wire_opt {
                                Some(FileTransferWireMessage::Event(ev)) => match ev.phase {
                                    FileTransferPhase::Cancelled => {
                                        break Err((
                                            FileTransferState::Cancelled,
                                            ev.error.unwrap_or_else(|| "Cancelled by host.".into()),
                                            false,
                                            false,
                                        ));
                                    }
                                    FileTransferPhase::Failed => {
                                        break Err((
                                            FileTransferState::Failed,
                                            ev.error.unwrap_or_else(|| "Host aborted upload.".into()),
                                            false,
                                            false,
                                        ));
                                    }
                                    _ => continue,
                                },
                                Some(_) => continue,
                                None => {
                                    break Err((
                                        FileTransferState::Failed,
                                        "Connection closed during upload.".to_string(),
                                        false,
                                        true,
                                    ));
                                }
                            }
                        }
                        res = &mut send_fut => {
                            break res.map_err(|e| {
                                let st = if *cancel_rx.borrow() {
                                    FileTransferState::Cancelled
                                } else {
                                    FileTransferState::Failed
                                };
                                let disc = st == FileTransferState::Failed && e.contains("closed");
                                (st, e, false, disc)
                            });
                        }
                    }
                };
                if let Err(err_tuple) = send_res {
                    stream_err = Some(err_tuple);
                }
            } else {
                while offset < total_bytes {
                    if *cancel_rx.borrow() {
                        stream_err = Some((
                            FileTransferState::Cancelled,
                            "Cancelled by user.".into(),
                            false,
                            false,
                        ));
                        break;
                    }
                    while let Ok(msg) = wire_rx.try_recv() {
                        if let FileTransferWireMessage::Event(ev) = msg {
                            match ev.phase {
                                FileTransferPhase::Cancelled => {
                                    stream_err = Some((
                                        FileTransferState::Cancelled,
                                        ev.error.unwrap_or_else(|| "Cancelled by host.".into()),
                                        false,
                                        false,
                                    ));
                                    break;
                                }
                                FileTransferPhase::Failed => {
                                    stream_err = Some((
                                        FileTransferState::Failed,
                                        ev.error.unwrap_or_else(|| "Host aborted upload.".into()),
                                        false,
                                        false,
                                    ));
                                    break;
                                }
                                _ => {}
                            }
                        }
                    }
                    if stream_err.is_some() {
                        break;
                    }

                    let remaining = (total_bytes - offset).min(FILE_CHUNK_SIZE as u64) as usize;
                    let n = match file.read(&mut buf[..remaining]).await {
                        Ok(0) => {
                            stream_err = Some((
                                FileTransferState::Failed,
                                "Local file shrank during upload.".into(),
                                true,
                                false,
                            ));
                            break;
                        }
                        Ok(n) => n,
                        Err(e) => {
                            stream_err = Some((
                                FileTransferState::Failed,
                                format!("Local read error: {e}"),
                                true,
                                false,
                            ));
                            break;
                        }
                    };
                    let next_offset = offset + n as u64;
                    let eof = next_offset >= total_bytes;
                    if eof {
                        let mut extra = [0u8; 1];
                        match file.read(&mut extra).await {
                            Ok(0) => {}
                            Ok(_) => {
                                stream_err = Some((
                                    FileTransferState::Failed,
                                    "Local file grew during upload.".into(),
                                    true,
                                    false,
                                ));
                                break;
                            }
                            Err(e) => {
                                stream_err = Some((
                                    FileTransferState::Failed,
                                    format!("Local read error at EOF: {e}"),
                                    true,
                                    false,
                                ));
                                break;
                            }
                        }
                    }
                    hasher.update(&buf[..n]);
                    let chunk = FileChunkPayload {
                        transfer_id: active_wire_id,
                        seq,
                        offset,
                        eof,
                        data: buf[..n].to_vec(),
                    };
                    let send_fut = handle.send_file_chunk_upload(chunk);
                    tokio::pin!(send_fut);
                    let send_res: Result<(), (FileTransferState, String, bool, bool)> = loop {
                        tokio::select! {
                            biased;
                            _ = wait_cancelled(&mut cancel_rx) => {
                                break Err((FileTransferState::Cancelled, "Cancelled by user.".to_string(), false, false));
                            }
                            wire_opt = wire_rx.recv() => {
                                match wire_opt {
                                    Some(FileTransferWireMessage::Event(ev)) => match ev.phase {
                                        FileTransferPhase::Cancelled => {
                                            break Err((
                                                FileTransferState::Cancelled,
                                                ev.error.unwrap_or_else(|| "Cancelled by host.".into()),
                                                false,
                                                false,
                                            ));
                                        }
                                        FileTransferPhase::Failed => {
                                            break Err((
                                                FileTransferState::Failed,
                                                ev.error.unwrap_or_else(|| "Host aborted upload.".into()),
                                                false,
                                                false,
                                            ));
                                        }
                                        _ => continue,
                                    },
                                    Some(_) => continue,
                                    None => {
                                        break Err((
                                            FileTransferState::Failed,
                                            "Connection closed during upload.".to_string(),
                                            false,
                                            true,
                                        ));
                                    }
                                }
                            }
                            res = &mut send_fut => {
                                break res.map_err(|e| {
                                    let st = if *cancel_rx.borrow() {
                                        FileTransferState::Cancelled
                                    } else {
                                        FileTransferState::Failed
                                    };
                                    let disc = st == FileTransferState::Failed && e.contains("closed");
                                    (st, e, false, disc)
                                });
                            }
                        }
                    };
                    if let Err(err_tuple) = send_res {
                        stream_err = Some(err_tuple);
                        break;
                    }

                    offset = next_offset;
                    seq = seq.wrapping_add(1);
                    let elapsed = started.elapsed().as_secs_f64().max(0.05);
                    let sent_this_attempt = offset.saturating_sub(start_offset);
                    progress.bytes_transferred = offset;
                    progress.speed_bytes_per_sec =
                        (sent_this_attempt as f64 / elapsed).round() as u64;
                    if eof || last_emit.is_none_or(|t| t.elapsed() >= Duration::from_millis(100)) {
                        progress.updated_at_ms = Utc::now().timestamp_millis();
                        sess.upsert_transfer_progress(progress.clone(), true);
                        last_emit = Some(Instant::now());
                    }
                }
            }

            if let Some((st, msg, notify_host, disconnected)) = stream_err {
                if disconnected
                    && use_resume
                    && st != FileTransferState::Cancelled
                    && !*cancel_rx.borrow()
                    && !sess.disposed.load(Ordering::Acquire)
                {
                    let paused_ok = pause_for_resume(
                        &sess,
                        &mut progress,
                        &cancel_rx,
                        active_wire_id,
                        "Connection interrupted — paused for resume.".into(),
                        &mut completion_tx,
                    );
                    if !paused_ok {
                        finish(
                            &sess,
                            &mut progress,
                            FileTransferState::Cancelled,
                            Some("Cancelled by user.".into()),
                            (!sess.disposed.load(Ordering::Acquire))
                                .then(|| (format!("Upload cancelled: {clean_name}"), "warning")),
                            &mut completion_tx,
                        );
                    }
                    drop(sink_guard);
                    drop(cancel_guard);
                    if paused_ok
                        && sess.connected_atomic.load(Ordering::Acquire)
                        && !sess.disposed.load(Ordering::Acquire)
                    {
                        sess.trigger_auto_resume_paused_transfers();
                    }
                    return;
                }
                if notify_host {
                    let _ = handle.send_file_transfer_cancel(active_wire_id, Some(msg.clone()));
                }
                let hud = Some((
                    if st == FileTransferState::Cancelled {
                        format!("Upload cancelled: {clean_name}")
                    } else {
                        format!("Upload failed ({clean_name}): {msg}")
                    },
                    "warning",
                ));
                finish(&sess, &mut progress, st, Some(msg), hud, &mut completion_tx);
                drop(sink_guard);
                drop(cancel_guard);
                return;
            }

            // 3. Wait for final host commit & SHA-256 verification.
            let local_sha_hex = hex_encode(&hasher.finalize());
            let final_res = if *cancel_rx.borrow() {
                Err((
                    FileTransferState::Cancelled,
                    "Cancelled by user.".to_string(),
                    false,
                ))
            } else {
                tokio::select! {
                    biased;
                    _ = wait_cancelled(&mut cancel_rx) => Err((
                        FileTransferState::Cancelled,
                        "Cancelled by user.".to_string(),
                        false,
                    )),
                    res = tokio::time::timeout(Duration::from_secs(30), async {
                        while let Some(msg) = wire_rx.recv().await {
                            if let FileTransferWireMessage::Event(ev) = msg {
                                match ev.phase {
                                    FileTransferPhase::Completed => return Ok(ev),
                                    FileTransferPhase::Cancelled => {
                                        return Err((
                                            FileTransferState::Cancelled,
                                            ev.error.unwrap_or_else(|| "Cancelled by host.".into()),
                                            false,
                                        ));
                                    }
                                    FileTransferPhase::Failed => {
                                        return Err((
                                            FileTransferState::Failed,
                                            ev.error.unwrap_or_else(|| "Host failed to finalize upload.".into()),
                                            false,
                                        ));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Err((
                            FileTransferState::Failed,
                            "Connection closed before upload confirmation.".into(),
                            true,
                        ))
                    }) => {
                        match res {
                            Ok(inner) => inner,
                            Err(_) => Err((
                                FileTransferState::Failed,
                                "Timed out waiting for host upload confirmation.".into(),
                                false,
                            )),
                        }
                    }
                }
            };

            match final_res {
                Ok(ev) => {
                    let Some(ref host_sha) = ev.sha256 else {
                        finish(
                            &sess,
                            &mut progress,
                            FileTransferState::Failed,
                            Some("Remote host omitted SHA-256 checksum on upload completion.".into()),
                            Some((format!("Upload integrity error: {clean_name}"), "warning")),
                            &mut completion_tx,
                        );
                        drop(sink_guard);
                        drop(cancel_guard);
                        return;
                    };
                    let matched = host_sha.len() == local_sha_hex.len()
                        && bool::from(host_sha.as_bytes().ct_eq(local_sha_hex.as_bytes()));
                    if !matched {
                        finish(
                            &sess,
                            &mut progress,
                            FileTransferState::Failed,
                            Some("SHA-256 checksum mismatch reported by remote host.".into()),
                            Some((format!("Upload integrity error: {clean_name}"), "warning")),
                            &mut completion_tx,
                        );
                        drop(sink_guard);
                        drop(cancel_guard);
                        return;
                    }
                    if let Some(ref sp) = ev.saved_path
                        && !sp.is_empty()
                    {
                        sess.state
                            .lock()
                            .unwrap()
                            .remote_file_paths
                            .insert(clean_name.clone(), sp.clone());
                    }
                    progress.remote_path = ev.saved_path.clone();
                    progress.sha256 = Some(local_sha_hex);
                    progress.bytes_transferred = total_bytes;
                    let dest = ev
                        .saved_path
                        .as_deref()
                        .unwrap_or("Desktop\\VersyxDesk Transfers");
                    finish(
                        &sess,
                        &mut progress,
                        FileTransferState::Completed,
                        None,
                        Some((format!("Uploaded {clean_name} -> {dest}"), "info")),
                        &mut completion_tx,
                    );
                }
                Err((st, err, disconnected)) => {
                    if disconnected
                        && use_resume
                        && st != FileTransferState::Cancelled
                        && !*cancel_rx.borrow()
                        && !sess.disposed.load(Ordering::Acquire)
                    {
                        let paused_ok = pause_for_resume(
                            &sess,
                            &mut progress,
                            &cancel_rx,
                            active_wire_id,
                            "Connection lost awaiting upload confirmation — paused for resume."
                                .into(),
                            &mut completion_tx,
                        );
                        if !paused_ok {
                            finish(
                                &sess,
                                &mut progress,
                                FileTransferState::Cancelled,
                                Some("Cancelled by user.".into()),
                                (!sess.disposed.load(Ordering::Acquire))
                                    .then(|| (format!("Upload cancelled: {clean_name}"), "warning")),
                                &mut completion_tx,
                            );
                        }
                        drop(sink_guard);
                        drop(cancel_guard);
                        if paused_ok
                            && sess.connected_atomic.load(Ordering::Acquire)
                            && !sess.disposed.load(Ordering::Acquire)
                        {
                            sess.trigger_auto_resume_paused_transfers();
                        }
                        return;
                    }
                    if st == FileTransferState::Failed && err.contains("Timed out") {
                        let _ = handle.send_file_transfer_cancel(active_wire_id, Some(err.clone()));
                    }
                    finish(
                        &sess,
                        &mut progress,
                        st,
                        Some(err.clone()),
                        Some((
                            if st == FileTransferState::Cancelled {
                                format!("Upload cancelled: {clean_name}")
                            } else {
                                format!("Upload failed ({clean_name}): {err}")
                            },
                            "warning",
                        )),
                        &mut completion_tx,
                    );
                }
            }
            drop(sink_guard);
            drop(cancel_guard);
        });

        Ok(initial)
    }

    /// Recursively streams a local directory to a `v0.1.28+` Versyx Native host (into
    /// `VersyxDesk Transfers` when `remote_dir` is `None`, or into a browsed folder when
    /// `remote_dir` is `Some(...)`). Skips symlinks/NTFS junctions and respects concurrency caps.
    pub async fn upload_folder_from_path(
        self: &Arc<Self>,
        source_dir: PathBuf,
        remote_dir: Option<String>,
    ) -> Result<FolderBatchStartInfo, String> {
        let clean_remote_dir = match remote_dir {
            Some(ref s) if !s.trim().is_empty() => Some(sanitize_remote_browse_path(s)?),
            _ => None,
        };
        let handle = self.require_file_browser_handle(clean_remote_dir.is_some())?;
        let (supported, max_bytes) = handle.file_transfer_v2_capabilities();
        if !supported {
            return Err("Remote host does not support chunked file transfers.".into());
        }

        let dir_for_walk = source_dir.clone();
        let walk = tokio::task::spawn_blocking(move || {
            walk_local_folder_for_upload(&dir_for_walk, max_bytes)
        })
        .await
        .map_err(|e| format!("Folder scan failed: {e}"))??;

        let can_create_empty = clean_remote_dir.is_some();
        if walk.files.is_empty() && (!can_create_empty || walk.empty_dirs.is_empty()) {
            return Err("Selected folder contains no uploadable regular files.".into());
        }

        let batch_id = format!("batch-{}", random_hex(4));
        let (batch_cancel_tx, mut batch_cancel_rx) = watch::channel(false);
        self.batch_cancels
            .lock()
            .unwrap()
            .insert(batch_id.clone(), batch_cancel_tx);

        let files_total = walk.files.len().min(u32::MAX as usize) as u32;
        let empty_dirs_total = walk.empty_dirs.len().min(u32::MAX as usize) as u32;
        let start_info = FolderBatchStartInfo {
            batch_id: batch_id.clone(),
            label: walk.root_name.clone(),
            direction: FileTransferDirection::Upload,
            files_total,
            empty_dirs_total,
            total_bytes: walk.total_bytes,
            truncated: walk.truncated,
            destination: clean_remote_dir.clone(),
        };

        let sess = self.clone();
        let batch_ctx = TransferBatchContext {
            batch_id: batch_id.clone(),
            batch_label: walk.root_name.clone(),
            files_done: Arc::new(AtomicU32::new(0)),
            files_failed: Arc::new(AtomicU32::new(0)),
            files_total,
        };
        tokio::spawn(async move {
            let _batch_guard = BatchCancelGuard {
                session: sess.clone(),
                batch_id: batch_id.clone(),
            };

            // When uploading into a browsed remote directory, create empty leaf folders upfront
            // while deduplicating shared ancestor paths so we never send redundant `CreateDir` RPCs.
            if let Some(ref base_remote) = clean_remote_dir {
                let mut created_ancestors: HashSet<String> = HashSet::new();
                for empty_rel in &walk.empty_dirs {
                    if *batch_cancel_rx.borrow() || sess.disposed.load(Ordering::Acquire) {
                        return;
                    }
                    let mut cur_parent = base_remote.clone();
                    for seg in empty_rel.split('/') {
                        let next_path = join_windows_browse_path(&cur_parent, seg);
                        let key = next_path.to_ascii_lowercase();
                        if created_ancestors.insert(key) {
                            let _ = sess.create_remote_dir(&cur_parent, seg).await;
                        }
                        cur_parent = next_path;
                    }
                }
            }

            let batch_sem = Arc::new(Semaphore::new(2));
            let mut join_handles: Vec<tokio::task::JoinHandle<()>> = Vec::new();
            let paused_seen = Arc::new(AtomicBool::new(false));

            for item in walk.files {
                if *batch_cancel_rx.borrow() || sess.disposed.load(Ordering::Acquire) {
                    break;
                }
                let permit = tokio::select! {
                    biased;
                    _ = wait_cancelled(&mut batch_cancel_rx) => break,
                    p = batch_sem.clone().acquire_owned() => match p {
                        Ok(p) => p,
                        Err(_) => break,
                    },
                };
                loop {
                    if !sess.wait_for_transfer_slot(&mut batch_cancel_rx).await {
                        drop(permit);
                        break;
                    }
                    let (done_tx, done_rx) = oneshot::channel();
                    match sess
                        .start_chunked_upload_internal(
                            item.local_path.clone(),
                            Some(item.relative_path.clone()),
                            clean_remote_dir.clone(),
                            None,
                            Some(batch_ctx.clone()),
                            Some(done_tx),
                            0,
                        )
                        .await
                    {
                        Ok(_) => {
                            let paused_ref = paused_seen.clone();
                            join_handles.push(tokio::spawn(async move {
                                match done_rx.await {
                                    Ok(TransferTaskOutcome::Failed(err)) => {
                                        tracing::debug!(error = %err, "Folder upload file failed");
                                    }
                                    Ok(TransferTaskOutcome::Paused) => {
                                        paused_ref.store(true, Ordering::Release);
                                    }
                                    _ => {}
                                }
                                drop(permit);
                            }));
                            break;
                        }
                        Err(TransferStartError::SlotFull) => {
                            // Another concurrent transfer or auto-resume claimed the slot; wait and retry cleanly.
                            continue;
                        }
                        Err(TransferStartError::Other(err)) => {
                            drop(permit);
                            batch_ctx.files_failed.fetch_add(1, Ordering::AcqRel);
                            tracing::debug!(error = %err, "Folder upload item skipped/failed to start");
                            break;
                        }
                    }
                }
            }

            for jh in join_handles {
                let _ = jh.await;
            }

            let remaining_paused = if paused_seen.load(Ordering::Acquire) {
                sess.wait_for_batch_paused_settlement(&batch_id, &mut batch_cancel_rx)
                    .await
            } else {
                0
            };

            if !sess.disposed.load(Ordering::Acquire) {
                let done = batch_ctx.files_done.load(Ordering::Acquire);
                let failed = batch_ctx.files_failed.load(Ordering::Acquire);
                let text = if *batch_cancel_rx.borrow() {
                    format!("Folder upload cancelled: {} ({done}/{files_total})", batch_ctx.batch_label)
                } else if remaining_paused > 0 {
                    format!(
                        "Folder upload paused: {} ({done}/{files_total} done, {remaining_paused} paused for resume)",
                        batch_ctx.batch_label
                    )
                } else if failed > 0 {
                    format!(
                        "Uploaded folder {} ({done}/{files_total} files, {failed} failed)",
                        batch_ctx.batch_label
                    )
                } else {
                    format!(
                        "Uploaded folder {} ({done}/{files_total} files)",
                        batch_ctx.batch_label
                    )
                };
                sess.broadcast_event(SessionStreamEvent::AgentHud {
                    text,
                    kind: if failed > 0 || remaining_paused > 0 || *batch_cancel_rx.borrow() {
                        "warning"
                    } else {
                        "info"
                    }
                    .into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
            }
        });

        Ok(start_info)
    }

    /// Pulls a regular file from the remote host's `VersyxDesk Transfers` directory into
    /// `%USERPROFILE%\Downloads\VersyxDesk\` (or `dest_dir_override` for tests) using collision-safe
    /// naming, atomic `.vxd-resume-*.part` / `.vxd-part-*.tmp` staging, and mandatory SHA-256 verification.
    pub async fn start_remote_file_pull(
        self: &Arc<Self>,
        raw_filename: &str,
        dest_dir_override: Option<PathBuf>,
    ) -> Result<FileTransferProgressInfo, String> {
        self.start_remote_file_pull_from_dir(raw_filename, None, dest_dir_override)
            .await
    }

    /// Pulls a regular file from `VersyxDesk Transfers` (`remote_dir == None`) or from a browsed
    /// remote directory (`remote_dir == Some(...)`, requires `v0.1.28+` host with Remote File Browser).
    pub async fn start_remote_file_pull_from_dir(
        self: &Arc<Self>,
        raw_filename: &str,
        remote_dir: Option<String>,
        dest_dir_override: Option<PathBuf>,
    ) -> Result<FileTransferProgressInfo, String> {
        let dest_dir = dest_dir_override.unwrap_or_else(resolve_default_downloads_dir);
        self.start_remote_file_pull_internal(
            raw_filename,
            None,
            None,
            remote_dir,
            dest_dir,
            true,
            None,
            None,
            None,
            None,
            0,
        )
        .await
        .map_err(TransferStartError::into_message)
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_remote_file_pull_internal(
        self: &Arc<Self>,
        raw_filename: &str,
        relative_path: Option<String>,
        local_relative_path: Option<String>,
        remote_dir: Option<String>,
        dest_dir: PathBuf,
        collision_safe: bool,
        existing_ui_transfer_id: Option<u64>,
        existing_resume_key: Option<(String, PathBuf)>,
        batch: Option<TransferBatchContext>,
        completion_tx: Option<oneshot::Sender<TransferTaskOutcome>>,
        auto_resume_attempts: u32,
    ) -> Result<FileTransferProgressInfo, TransferStartError> {
        let clean_remote_dir = match remote_dir {
            Some(ref s) if !s.trim().is_empty() => {
                Some(sanitize_remote_browse_path(s).map_err(TransferStartError::Other)?)
            }
            _ => None,
        };
        let clean_relative_path = match relative_path {
            Some(ref s) if !s.trim().is_empty() => Some(
                sanitize_native_relative_path(s)
                    .map_err(TransferStartError::Other)?
                    .join("/"),
            ),
            _ => None,
        };
        let clean_local_rel = match local_relative_path {
            Some(ref s) if !s.trim().is_empty() => Some(
                sanitize_native_relative_path(s)
                    .map_err(TransferStartError::Other)?
                    .join("/"),
            ),
            _ => None,
        };
        let is_extended = clean_remote_dir.is_some() || clean_relative_path.is_some();
        let clean_name = if is_extended {
            validate_strict_windows_segment(raw_filename).map_err(TransferStartError::Other)?
        } else {
            sanitize_native_filename(raw_filename).map_err(TransferStartError::Other)?
        };
        if let Some(ref rel) = clean_relative_path
            && rel.rsplit('/').next() != Some(clean_name.as_str())
        {
            return Err(TransferStartError::Other(
                "Relative download path leaf segment must match filename.".into(),
            ));
        }

        let handle = self.native_handle().ok_or_else(|| {
            TransferStartError::Other(
                "Remote file pull requires an active Versyx Native connection.".to_string(),
            )
        })?;
        let (supported, max_bytes) = handle.file_transfer_v2_capabilities();
        if !supported {
            return Err(TransferStartError::Other(
                "Remote host does not support pulling files (upgrade VersyxDesk-Host to v0.1.16+)."
                    .into(),
            ));
        }
        let m15_supported = handle.file_browser_supported();
        if is_extended && !m15_supported {
            return Err(TransferStartError::Other(
                "Recursive folders and Remote File Browser pulls require VersyxDesk Host v0.1.28+."
                    .into(),
            ));
        }
        if clean_remote_dir.is_some() {
            let _ = self
                .require_file_browser_handle(true)
                .map_err(TransferStartError::Other)?;
        }

        let dir_check = dest_dir.clone();
        let sweep_stale = batch.is_none();
        tokio::task::spawn_blocking(move || {
            ensure_safe_download_dir(&dir_check)?;
            if sweep_stale {
                // Best-effort sweep of orphaned temp & resume files older than 24h from prior crashes.
                let _ = cleanup_stale_part_files(
                    &dir_check,
                    ".vxd-part-",
                    Duration::from_secs(24 * 60 * 60),
                );
                let _ = cleanup_stale_files_with_affix(
                    &dir_check,
                    RESUME_PART_FILE_PREFIX,
                    RESUME_PART_FILE_SUFFIX,
                    Duration::from_secs(24 * 60 * 60),
                );
            }
            Ok::<(), String>(())
        })
        .await
        .map_err(|e| TransferStartError::Other(format!("Download directory check failed: {e}")))?
        .map_err(TransferStartError::Other)?;

        let (ui_transfer_id, wire_transfer_id) = match existing_ui_transfer_id {
            Some(existing) => (
                existing,
                self.next_transfer_id.fetch_add(1, Ordering::Relaxed),
            ),
            None => {
                let id = self.next_transfer_id.fetch_add(1, Ordering::Relaxed);
                (id, id)
            }
        };

        let (resume_key, part_path) = if let Some((rk, pp)) = existing_resume_key {
            (rk, pp)
        } else if m15_supported {
            let scope = format!(
                "{}|{}|{}",
                self.host.id,
                clean_remote_dir.as_deref().unwrap_or(""),
                dest_dir.to_string_lossy()
            );
            let rk = compute_download_resume_key(
                &scope,
                clean_relative_path.as_deref().unwrap_or(&clean_name),
                0,
                0,
            );
            let fname = resume_part_filename(&rk).map_err(TransferStartError::Other)?;
            (rk, dest_dir.join(fname))
        } else {
            (
                String::new(),
                dest_dir.join(format!(
                    ".vxd-part-{wire_transfer_id}-{}.tmp",
                    random_hex(4)
                )),
            )
        };

        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        // Strict lock order: `resumable_transfers` -> `transfer_cancels`. Atomically verifies
        // resumed transfers were not cancelled across `.await`, checks duplicate download
        // `(resume_key, part_path)` collisions, and registers `ResumableTransferSpec` upfront.
        let (evicted_ids, evicted_parts) = {
            let mut resumables = self.resumable_transfers.lock().unwrap();
            let mut cancels = self.transfer_cancels.lock().unwrap();
            if existing_ui_transfer_id.is_some() && !resumables.contains_key(&ui_transfer_id) {
                return Err(TransferStartError::Other(
                    "Transfer was cancelled before resume started.".into(),
                ));
            }
            if m15_supported {
                let duplicate = resumables.iter().any(|(&tid, spec)| {
                    tid != ui_transfer_id
                        && matches!(
                            &spec.kind,
                            ResumableTransferKind::Download {
                                resume_key: rk,
                                part_path: pp,
                                ..
                            } if rk == &resume_key || pp == &part_path
                        )
                });
                if duplicate {
                    return Err(TransferStartError::Other(
                        "This file download is already in progress or paused (resume or cancel the existing transfer first)."
                            .into(),
                    ));
                }
            }
            if cancels.contains_key(&ui_transfer_id) {
                return Err(TransferStartError::Other(
                    "This transfer is already running.".into(),
                ));
            }
            if cancels.len() >= MAX_CONCURRENT_FILE_TRANSFERS {
                return Err(TransferStartError::SlotFull);
            }
            cancels.insert(ui_transfer_id, (wire_transfer_id, cancel_tx));
            if m15_supported {
                Self::insert_resumable_spec_locked(
                    &mut resumables,
                    ResumableTransferSpec {
                        transfer_id: ui_transfer_id,
                        kind: ResumableTransferKind::Download {
                            filename: clean_name.clone(),
                            relative_path: clean_relative_path.clone(),
                            local_relative_path: clean_local_rel.clone(),
                            remote_dir: clean_remote_dir.clone(),
                            dest_dir: dest_dir.clone(),
                            part_path: part_path.clone(),
                            collision_safe,
                            resume_key: resume_key.clone(),
                        },
                        batch_id: batch.as_ref().map(|b| b.batch_id.clone()),
                        batch_label: batch.as_ref().map(|b| b.batch_label.clone()),
                        batch_done: batch.as_ref().map(|b| b.files_done.clone()),
                        batch_failed: batch.as_ref().map(|b| b.files_failed.clone()),
                        batch_files_total: batch.as_ref().map(|b| b.files_total).unwrap_or(0),
                        auto_resume_attempts,
                        paused: false,
                    },
                )
            } else {
                (Vec::new(), Vec::new())
            }
        };
        let cancel_guard = TransferCancelGuard {
            session: self.clone(),
            ui_transfer_id,
            wire_transfer_id,
        };

        let (mut wire_rx, sink_guard) = match handle.register_transfer_sink(wire_transfer_id) {
            Ok(pair) => pair,
            Err(err) => {
                if m15_supported && existing_ui_transfer_id.is_none() {
                    self.resumable_transfers
                        .lock()
                        .unwrap()
                        .remove(&ui_transfer_id);
                }
                self.finalize_evicted_resumables(evicted_ids, evicted_parts);
                return Err(TransferStartError::Other(err));
            }
        };
        self.finalize_evicted_resumables(evicted_ids, evicted_parts);

        let (seed_bytes, seed_total, seed_resumed) =
            self.seed_resume_progress_from_existing(existing_ui_transfer_id);
        let batch_done_now = batch
            .as_ref()
            .map(|b| b.files_done.load(Ordering::Acquire))
            .unwrap_or(0);
        let initial = FileTransferProgressInfo {
            transfer_id: ui_transfer_id,
            direction: FileTransferDirection::Download,
            filename: clean_name.clone(),
            bytes_transferred: seed_bytes,
            total_bytes: seed_total,
            speed_bytes_per_sec: 0,
            status: FileTransferState::Pending,
            local_path: None,
            remote_path: None,
            sha256: None,
            error: None,
            relative_path: clean_relative_path.clone(),
            remote_dir: clean_remote_dir.clone(),
            batch_id: batch.as_ref().map(|b| b.batch_id.clone()),
            batch_label: batch.as_ref().map(|b| b.batch_label.clone()),
            batch_files_done: batch_done_now,
            batch_files_total: batch.as_ref().map(|b| b.files_total).unwrap_or(0),
            resumed_from_bytes: seed_resumed,
            can_resume: false,
            updated_at_ms: Utc::now().timestamp_millis(),
        };
        self.upsert_transfer_progress(initial.clone(), true);

        let sess = self.clone();
        let mut progress = initial.clone();
        let quiet_hud = batch.is_some();

        tokio::spawn(async move {
            let mut completion_tx = completion_tx;

            let finish = |sess: &Arc<DesktopSession>,
                          progress: &mut FileTransferProgressInfo,
                          status: FileTransferState,
                          err: Option<String>,
                          hud: Option<(String, &str)>,
                          completion_tx: &mut Option<oneshot::Sender<TransferTaskOutcome>>| {
                sess.resumable_transfers
                    .lock()
                    .unwrap()
                    .remove(&ui_transfer_id);
                progress.status = status;
                progress.can_resume = false;
                progress.error = err.clone();
                if let Some(ref b) = batch {
                    if status == FileTransferState::Completed {
                        let done = b.files_done.fetch_add(1, Ordering::AcqRel) + 1;
                        progress.batch_files_done = done;
                    } else {
                        if status == FileTransferState::Failed {
                            b.files_failed.fetch_add(1, Ordering::AcqRel);
                        }
                        progress.batch_files_done = b.files_done.load(Ordering::Acquire);
                    }
                }
                progress.updated_at_ms = Utc::now().timestamp_millis();
                sess.upsert_transfer_progress(progress.clone(), true);
                // Completed downloads intentionally remain visible so operators can click
                // `Open Folder` until manually dismissed or cleared.
                if !quiet_hud
                    && let Some((text, kind)) = hud
                {
                    sess.broadcast_event(SessionStreamEvent::AgentHud {
                        text,
                        kind: kind.into(),
                        timestamp: Utc::now().timestamp_millis(),
                    });
                }
                if let Some(tx) = completion_tx.take() {
                    let outcome = match status {
                        FileTransferState::Completed => TransferTaskOutcome::Completed,
                        FileTransferState::Cancelled => TransferTaskOutcome::Cancelled,
                        _ => TransferTaskOutcome::Failed(
                            err.unwrap_or_else(|| "Download failed.".into()),
                        ),
                    };
                    let _ = tx.send(outcome);
                }
            };

            let pause_for_resume = |sess: &Arc<DesktopSession>,
                                    progress: &mut FileTransferProgressInfo,
                                    cancel_rx: &watch::Receiver<bool>,
                                    reason: String,
                                    completion_tx: &mut Option<oneshot::Sender<TransferTaskOutcome>>|
             -> bool {
                // Strict lock order: `resumable_transfers` -> `transfer_cancels` -> `state`.
                // Atomically checks cancel/dispose, marks `paused = true`, releases our slot, AND
                // writes `Paused` into `st.transfers` before releasing locks so a concurrent
                // `cancel_transfer` or fast reconnect auto-resume can never clobber `st.transfers`.
                let paused_snapshot = {
                    let mut resumables = sess.resumable_transfers.lock().unwrap();
                    let mut cancels = sess.transfer_cancels.lock().unwrap();
                    if sess.disposed.load(Ordering::Acquire) || *cancel_rx.borrow() {
                        None
                    } else if let Some(spec) = resumables.get_mut(&ui_transfer_id) {
                        spec.paused = true;
                        if cancels
                            .get(&ui_transfer_id)
                            .is_some_and(|(wid, _)| *wid == wire_transfer_id)
                        {
                            cancels.remove(&ui_transfer_id);
                        }
                        progress.status = FileTransferState::Paused;
                        progress.can_resume = true;
                        progress.speed_bytes_per_sec = 0;
                        progress.error = Some(reason);
                        progress.updated_at_ms = Utc::now().timestamp_millis();
                        let mut st = sess.state.lock().unwrap();
                        let snap = DesktopSession::upsert_transfer_progress_locked(
                            &mut st,
                            progress.clone(),
                        );
                        sess.broadcast_event(SessionStreamEvent::FileTransferProgress {
                            transfer: Box::new(snap),
                        });
                        Some(())
                    } else {
                        None
                    }
                };
                if paused_snapshot.is_none() {
                    return false;
                }
                sess.transfer_slot_notify.notify_waiters();
                if let Some(tx) = completion_tx.take() {
                    let _ = tx.send(TransferTaskOutcome::Paused);
                }
                true
            };

            // 0. Probe and exclusively lock any existing local `.vxd-resume-*.part` file off the
            //    async worker, holding that exact validated handle across `FileTransferBegin -> Accepted`
            //    so no concurrent mutation/deletion can cause silent zero-fill corruption.
            let (probe_offset, probe_prefix_sha, probe_hasher, locked_part_file) = if m15_supported {
                let p_probe = part_path.clone();
                let d_probe = dest_dir.clone();
                let c_probe = cancel_rx.clone();
                match tokio::task::spawn_blocking(move || {
                    probe_and_lock_local_resume_part(&d_probe, &p_probe, &c_probe)
                })
                .await
                .map_err(|e| format!("Local resume probe failed: {e}"))
                .and_then(|r| r)
                {
                    Ok(v) => v,
                    Err(err) => {
                        let st = if *cancel_rx.borrow() {
                            FileTransferState::Cancelled
                        } else {
                            FileTransferState::Failed
                        };
                        if st == FileTransferState::Cancelled {
                            remove_part_file_async(part_path.clone());
                        }
                        finish(
                            &sess,
                            &mut progress,
                            st,
                            Some(err.clone()),
                            Some((
                                if st == FileTransferState::Cancelled {
                                    format!("Download cancelled: {clean_name}")
                                } else {
                                    format!("Pull failed ({clean_name}): {err}")
                                },
                                "warning",
                            )),
                            &mut completion_tx,
                        );
                        drop(sink_guard);
                        drop(cancel_guard);
                        return;
                    }
                }
            } else {
                (0u64, None, Sha256::new(), None)
            };

            if *cancel_rx.borrow() {
                drop(locked_part_file);
                if m15_supported {
                    remove_part_file_async(part_path.clone());
                }
                finish(
                    &sess,
                    &mut progress,
                    FileTransferState::Cancelled,
                    Some("Cancelled by user.".into()),
                    Some((format!("Download cancelled: {clean_name}"), "warning")),
                    &mut completion_tx,
                );
                drop(sink_guard);
                drop(cancel_guard);
                return;
            }

            if let Err(err) = handle.send_file_transfer_begin(FileTransferBeginPayload {
                transfer_id: wire_transfer_id,
                direction: FileTransferDirection::Download,
                filename: clean_name.clone(),
                total_bytes: 0,
                sha256: None,
                relative_path: clean_relative_path.clone(),
                remote_dir: clean_remote_dir.clone(),
                resume_key: m15_supported.then(|| resume_key.clone()),
                resume_offset: (probe_offset > 0).then_some(probe_offset),
                resume_prefix_sha256: probe_prefix_sha,
            }) {
                drop(locked_part_file);
                let disconnected = err.contains("closed");
                if disconnected
                    && m15_supported
                    && !*cancel_rx.borrow()
                    && !sess.disposed.load(Ordering::Acquire)
                {
                    let paused_ok = pause_for_resume(
                        &sess,
                        &mut progress,
                        &cancel_rx,
                        "Connection lost — paused for resume.".into(),
                        &mut completion_tx,
                    );
                    if !paused_ok {
                        remove_part_file_async(part_path.clone());
                        finish(
                            &sess,
                            &mut progress,
                            FileTransferState::Cancelled,
                            Some("Cancelled by user.".into()),
                            (!sess.disposed.load(Ordering::Acquire))
                                .then(|| (format!("Download cancelled: {clean_name}"), "warning")),
                            &mut completion_tx,
                        );
                    }
                    drop(sink_guard);
                    drop(cancel_guard);
                    if paused_ok
                        && sess.connected_atomic.load(Ordering::Acquire)
                        && !sess.disposed.load(Ordering::Acquire)
                    {
                        sess.trigger_auto_resume_paused_transfers();
                    }
                    return;
                }
                finish(
                    &sess,
                    &mut progress,
                    FileTransferState::Failed,
                    Some(err.clone()),
                    Some((format!("Pull failed ({clean_name}): {err}"), "warning")),
                    &mut completion_tx,
                );
                drop(sink_guard);
                drop(cancel_guard);
                return;
            }

            // Re-check cancel immediately after `FileTransferBegin` in case `cancel_transfer`
            // raced right before `FileTransferBegin` hit the wire (prevents host streaming into a
            // dropped sink and holding a transfer slot).
            if *cancel_rx.borrow() {
                drop(locked_part_file);
                let _ = handle.send_file_transfer_cancel(
                    wire_transfer_id,
                    Some("Cancelled by user.".into()),
                );
                if m15_supported {
                    remove_part_file_async(part_path.clone());
                }
                finish(
                    &sess,
                    &mut progress,
                    FileTransferState::Cancelled,
                    Some("Cancelled by user.".into()),
                    Some((format!("Download cancelled: {clean_name}"), "warning")),
                    &mut completion_tx,
                );
                drop(sink_guard);
                drop(cancel_guard);
                return;
            }

            // 1. Wait for host `Accepted` event carrying authoritative `total_bytes` & `resume_offset`.
            let accept_timeout = if probe_offset > 0 {
                Duration::from_secs(60)
            } else {
                Duration::from_secs(15)
            };
            let accepted_ev = match tokio::select! {
                biased;
                _ = wait_cancelled(&mut cancel_rx) => Err((
                    FileTransferState::Cancelled,
                    "Cancelled by user.".to_string(),
                    false,
                )),
                res = tokio::time::timeout(accept_timeout, async {
                    while let Some(msg) = wire_rx.recv().await {
                        match msg {
                            FileTransferWireMessage::Chunk(_) => {
                                return Err((
                                    FileTransferState::Failed,
                                    "Received file data before host accepted file pull.".into(),
                                    false,
                                ));
                            }
                            FileTransferWireMessage::Event(ev) => match ev.phase {
                                FileTransferPhase::Accepted => {
                                    if ev.total_bytes > max_bytes {
                                        return Err((
                                            FileTransferState::Failed,
                                            "Remote file exceeds maximum transfer size.".into(),
                                            false,
                                        ));
                                    }
                                    return Ok(ev);
                                }
                                FileTransferPhase::Cancelled => {
                                    return Err((
                                        FileTransferState::Cancelled,
                                        ev.error.unwrap_or_else(|| "Cancelled by host.".into()),
                                        false,
                                    ));
                                }
                                FileTransferPhase::Failed => {
                                    return Err((
                                        FileTransferState::Failed,
                                        ev.error.unwrap_or_else(|| "Host rejected file pull.".into()),
                                        false,
                                    ));
                                }
                                _ => {}
                            },
                        }
                    }
                    Err((
                        FileTransferState::Failed,
                        "Connection closed before host accepted file pull.".into(),
                        true,
                    ))
                }) => {
                    match res {
                        Ok(inner) => inner,
                        Err(_) => Err((
                            FileTransferState::Failed,
                            "Timed out waiting for host file pull acceptance.".into(),
                            false,
                        )),
                    }
                }
            } {
                Ok(ev) => ev,
                Err((st, err, disconnected)) => {
                    drop(locked_part_file);
                    if disconnected
                        && m15_supported
                        && st != FileTransferState::Cancelled
                        && !*cancel_rx.borrow()
                        && !sess.disposed.load(Ordering::Acquire)
                    {
                        let paused_ok = pause_for_resume(
                            &sess,
                            &mut progress,
                            &cancel_rx,
                            "Connection lost — paused for resume.".into(),
                            &mut completion_tx,
                        );
                        if !paused_ok {
                            remove_part_file_async(part_path.clone());
                            finish(
                                &sess,
                                &mut progress,
                                FileTransferState::Cancelled,
                                Some("Cancelled by user.".into()),
                                (!sess.disposed.load(Ordering::Acquire))
                                    .then(|| (format!("Download cancelled: {clean_name}"), "warning")),
                                &mut completion_tx,
                            );
                        }
                        drop(sink_guard);
                        drop(cancel_guard);
                        if paused_ok
                            && sess.connected_atomic.load(Ordering::Acquire)
                            && !sess.disposed.load(Ordering::Acquire)
                        {
                            sess.trigger_auto_resume_paused_transfers();
                        }
                        return;
                    }
                    if (st == FileTransferState::Cancelled && *cancel_rx.borrow())
                        || (st == FileTransferState::Failed
                            && (err.contains("Timed out")
                                || err.contains("before host accepted")
                                || err.contains("exceeds maximum")))
                    {
                        let _ = handle.send_file_transfer_cancel(wire_transfer_id, Some(err.clone()));
                    }
                    if st == FileTransferState::Cancelled && m15_supported {
                        remove_part_file_async(part_path.clone());
                    }
                    finish(
                        &sess,
                        &mut progress,
                        st,
                        Some(err.clone()),
                        Some((
                            if st == FileTransferState::Cancelled {
                                format!("Download cancelled: {clean_name}")
                            } else {
                                format!("Pull failed ({clean_name}): {err}")
                            },
                            "warning",
                        )),
                        &mut completion_tx,
                    );
                    drop(sink_guard);
                    drop(cancel_guard);
                    return;
                }
            };

            let total_bytes = accepted_ev.total_bytes;
            let accepted_offset = accepted_ev.resume_offset.unwrap_or(0);
            let (start_offset, mut hasher) = if accepted_offset == 0 {
                (0u64, Sha256::new())
            } else if accepted_offset == probe_offset
                && probe_offset > 0
                && accepted_offset <= total_bytes
            {
                (accepted_offset, probe_hasher)
            } else {
                drop(locked_part_file);
                let err = "Host returned unexpected download resume offset.".to_string();
                let _ = handle.send_file_transfer_cancel(wire_transfer_id, Some(err.clone()));
                finish(
                    &sess,
                    &mut progress,
                    FileTransferState::Failed,
                    Some(err.clone()),
                    Some((format!("Pull failed ({clean_name}): {err}"), "warning")),
                    &mut completion_tx,
                );
                drop(sink_guard);
                drop(cancel_guard);
                return;
            };

            let open_dest = dest_dir.clone();
            let open_part = part_path.clone();
            let std_file = match tokio::task::spawn_blocking(move || {
                prepare_local_resume_part_write(
                    &open_dest,
                    &open_part,
                    locked_part_file,
                    start_offset,
                    m15_supported,
                )
            })
            .await
            .map_err(|e| format!("Local download staging worker failed: {e}"))
            .and_then(|r| r)
            {
                Ok(f) => f,
                Err(e) => {
                    let _ = handle.send_file_transfer_cancel(
                        wire_transfer_id,
                        Some("Local staging error.".into()),
                    );
                    finish(
                        &sess,
                        &mut progress,
                        FileTransferState::Failed,
                        Some(e.clone()),
                        Some((format!("Pull failed ({clean_name}): {e}"), "warning")),
                        &mut completion_tx,
                    );
                    drop(sink_guard);
                    drop(cancel_guard);
                    return;
                }
            };
            // Only arm `TempPartFileGuard` AFTER opening/locking the staging file succeeds so a
            // failed open (e.g. sharing violation) can never delete another transfer's `.part`.
            let mut part_guard = TempPartFileGuard::new(part_path.clone());
            let mut file = tokio::fs::File::from_std(std_file);

            progress.total_bytes = total_bytes;
            progress.remote_path = accepted_ev.saved_path.clone();
            progress.resumed_from_bytes = start_offset;
            progress.bytes_transferred = start_offset;
            progress.status = FileTransferState::InProgress;
            progress.can_resume = false;
            progress.error = None;
            progress.updated_at_ms = Utc::now().timestamp_millis();
            sess.upsert_transfer_progress(progress.clone(), true);

            let mut bytes_written: u64 = start_offset;
            let mut expected_seq: u32 = (start_offset / FILE_CHUNK_SIZE as u64) as u32;
            let mut saw_eof = false;
            let started = Instant::now();
            let mut last_emit: Option<Instant> = None;

            let completed_ev: Result<
                crate::desktop::native_proto::FileTransferEventPayload,
                (FileTransferState, String, bool),
            > = loop {
                if *cancel_rx.borrow() {
                    break Err((
                        FileTransferState::Cancelled,
                        "Cancelled by user.".to_string(),
                        false,
                    ));
                }
                let next_msg = tokio::select! {
                    biased;
                    _ = wait_cancelled(&mut cancel_rx) => {
                        break Err((FileTransferState::Cancelled, "Cancelled by user.".to_string(), false));
                    }
                    res = tokio::time::timeout(Duration::from_secs(30), wire_rx.recv()) => {
                        match res {
                            Ok(Some(m)) => m,
                            Ok(None) => {
                                break Err((
                                    FileTransferState::Failed,
                                    "Connection closed during file download.".into(),
                                    true,
                                ));
                            }
                            Err(_) => {
                                let _ = handle.send_file_transfer_cancel(wire_transfer_id, Some("Download timed out.".into()));
                                break Err((
                                    FileTransferState::Failed,
                                    "Timed out waiting for file data from host.".into(),
                                    false,
                                ));
                            }
                        }
                    }
                };

                match next_msg {
                    FileTransferWireMessage::Chunk(chunk) => {
                        if saw_eof {
                            let _ = handle.send_file_transfer_cancel(
                                wire_transfer_id,
                                Some("Unexpected data after EOF.".into()),
                            );
                            break Err((
                                FileTransferState::Failed,
                                "Received extra file data after EOF.".into(),
                                false,
                            ));
                        }
                        if chunk.data.is_empty() && !chunk.eof {
                            let _ = handle.send_file_transfer_cancel(
                                wire_transfer_id,
                                Some("Empty non-EOF chunk.".into()),
                            );
                            break Err((
                                FileTransferState::Failed,
                                "Received empty non-EOF file chunk from host.".into(),
                                false,
                            ));
                        }
                        if chunk.seq != expected_seq || chunk.offset != bytes_written {
                            let _ = handle.send_file_transfer_cancel(
                                wire_transfer_id,
                                Some("Out-of-order chunk.".into()),
                            );
                            break Err((
                                FileTransferState::Failed,
                                format!(
                                    "Chunk sequence/offset mismatch (expected seq {expected_seq} @ {bytes_written}, got {} @ {}).",
                                    chunk.seq, chunk.offset
                                ),
                                false,
                            ));
                        }
                        let Some(next_total) = bytes_written.checked_add(chunk.data.len() as u64)
                        else {
                            break Err((
                                FileTransferState::Failed,
                                "Download size overflow.".into(),
                                false,
                            ));
                        };
                        if next_total > total_bytes {
                            let _ = handle.send_file_transfer_cancel(
                                wire_transfer_id,
                                Some("Received more bytes than declared.".into()),
                            );
                            break Err((
                                FileTransferState::Failed,
                                "Host sent more bytes than declared.".into(),
                                false,
                            ));
                        }
                        if !chunk.data.is_empty() {
                            if let Err(e) = file.write_all(&chunk.data).await {
                                let _ = handle.send_file_transfer_cancel(
                                    wire_transfer_id,
                                    Some("Local disk write failed.".into()),
                                );
                                break Err((
                                    FileTransferState::Failed,
                                    format!("Failed writing downloaded file: {e}"),
                                    false,
                                ));
                            }
                            hasher.update(&chunk.data);
                        }
                        bytes_written = next_total;
                        expected_seq = expected_seq.wrapping_add(1);
                        if chunk.eof {
                            saw_eof = true;
                        }
                        let elapsed = started.elapsed().as_secs_f64().max(0.05);
                        let recvd_this_attempt = bytes_written.saturating_sub(start_offset);
                        progress.bytes_transferred = bytes_written;
                        progress.speed_bytes_per_sec =
                            (recvd_this_attempt as f64 / elapsed).round() as u64;
                        if chunk.eof
                            || last_emit.is_none_or(|t| t.elapsed() >= Duration::from_millis(100))
                        {
                            progress.updated_at_ms = Utc::now().timestamp_millis();
                            sess.upsert_transfer_progress(progress.clone(), true);
                            last_emit = Some(Instant::now());
                        }
                    }
                    FileTransferWireMessage::Event(ev) => match ev.phase {
                        FileTransferPhase::Completed => break Ok(ev),
                        FileTransferPhase::Cancelled => {
                            break Err((
                                FileTransferState::Cancelled,
                                ev.error.unwrap_or_else(|| "Cancelled by host.".into()),
                                false,
                            ));
                        }
                        FileTransferPhase::Failed => {
                            break Err((
                                FileTransferState::Failed,
                                ev.error
                                    .unwrap_or_else(|| "Host failed during file transfer.".into()),
                                false,
                            ));
                        }
                        _ => {}
                    },
                }
            };

            let flush_res = match file.flush().await {
                Ok(()) => file.sync_data().await,
                Err(e) => Err(e),
            };
            drop(file);

            match completed_ev {
                Ok(ev) => {
                    if let Err(e) = flush_res {
                        finish(
                            &sess,
                            &mut progress,
                            FileTransferState::Failed,
                            Some(format!("Failed flushing downloaded file: {e}")),
                            Some((format!("Pull failed ({clean_name}): {e}"), "warning")),
                            &mut completion_tx,
                        );
                        drop(sink_guard);
                        drop(cancel_guard);
                        return;
                    }
                    if !saw_eof || bytes_written != total_bytes {
                        finish(
                            &sess,
                            &mut progress,
                            FileTransferState::Failed,
                            Some(format!(
                                "Incomplete file download ({bytes_written}/{total_bytes} bytes)."
                            )),
                            Some((format!("Pull incomplete: {clean_name}"), "warning")),
                            &mut completion_tx,
                        );
                        drop(sink_guard);
                        drop(cancel_guard);
                        return;
                    }
                    let local_sha_hex = hex_encode(&hasher.finalize());
                    let Some(ref host_sha) = ev.sha256 else {
                        finish(
                            &sess,
                            &mut progress,
                            FileTransferState::Failed,
                            Some("Host omitted SHA-256 digest on download completion.".into()),
                            Some((format!("Pull integrity error: {clean_name}"), "warning")),
                            &mut completion_tx,
                        );
                        drop(sink_guard);
                        drop(cancel_guard);
                        return;
                    };
                    let matched = host_sha.len() == local_sha_hex.len()
                        && bool::from(host_sha.as_bytes().ct_eq(local_sha_hex.as_bytes()));
                    if !matched {
                        finish(
                            &sess,
                            &mut progress,
                            FileTransferState::Failed,
                            Some("SHA-256 checksum mismatch on downloaded file.".into()),
                            Some((format!("Pull checksum mismatch: {clean_name}"), "warning")),
                            &mut completion_tx,
                        );
                        drop(sink_guard);
                        drop(cancel_guard);
                        return;
                    }
                    let dest_dir_commit = dest_dir.clone();
                    let clean_commit = clean_name.clone();
                    let part_commit = part_path.clone();
                    let local_rel_commit = clean_local_rel.clone();
                    let commit_res = tokio::task::spawn_blocking(move || {
                        if let Some(ref rel) = local_rel_commit {
                            commit_part_file_to_relative_path(&part_commit, &dest_dir_commit, rel)
                        } else if collision_safe {
                            commit_part_file_collision_safe(
                                &part_commit,
                                &dest_dir_commit,
                                &clean_commit,
                            )
                        } else {
                            commit_part_file_to_relative_path(
                                &part_commit,
                                &dest_dir_commit,
                                &clean_commit,
                            )
                        }
                    })
                    .await
                    .map_err(|e| format!("Commit task failed: {e}"))
                    .and_then(|r| r);

                    match commit_res {
                        Ok(final_path) => {
                            part_guard.disarm();
                            let saved_str = final_path.to_string_lossy().to_string();
                            progress.local_path = Some(saved_str);
                            progress.sha256 = Some(local_sha_hex);
                            progress.bytes_transferred = total_bytes;
                            let saved_name = final_path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or(&clean_name);
                            finish(
                                &sess,
                                &mut progress,
                                FileTransferState::Completed,
                                None,
                                Some((
                                    format!("Downloaded {saved_name} -> Downloads\\VersyxDesk"),
                                    "info",
                                )),
                                &mut completion_tx,
                            );
                        }
                        Err(e) => {
                            finish(
                                &sess,
                                &mut progress,
                                FileTransferState::Failed,
                                Some(e.clone()),
                                Some((format!("Pull save failed ({clean_name}): {e}"), "warning")),
                                &mut completion_tx,
                            );
                        }
                    }
                }
                Err((st, err, disconnected)) => {
                    if disconnected
                        && m15_supported
                        && st != FileTransferState::Cancelled
                        && !*cancel_rx.borrow()
                        && !sess.disposed.load(Ordering::Acquire)
                    {
                        let paused_ok = pause_for_resume(
                            &sess,
                            &mut progress,
                            &cancel_rx,
                            "Connection interrupted — paused for resume.".into(),
                            &mut completion_tx,
                        );
                        if paused_ok {
                            // Preserve `.vxd-resume-*.part` on disk ONLY when genuinely paused.
                            part_guard.disarm();
                        } else {
                            finish(
                                &sess,
                                &mut progress,
                                FileTransferState::Cancelled,
                                Some("Cancelled by user.".into()),
                                (!sess.disposed.load(Ordering::Acquire))
                                    .then(|| (format!("Download cancelled: {clean_name}"), "warning")),
                                &mut completion_tx,
                            );
                        }
                        drop(sink_guard);
                        drop(cancel_guard);
                        if paused_ok
                            && sess.connected_atomic.load(Ordering::Acquire)
                            && !sess.disposed.load(Ordering::Acquire)
                        {
                            sess.trigger_auto_resume_paused_transfers();
                        }
                        return;
                    }
                    finish(
                        &sess,
                        &mut progress,
                        st,
                        Some(err.clone()),
                        Some((
                            if st == FileTransferState::Cancelled {
                                format!("Download cancelled: {clean_name}")
                            } else {
                                format!("Pull failed ({clean_name}): {err}")
                            },
                            "warning",
                        )),
                        &mut completion_tx,
                    );
                }
            }
            drop(sink_guard);
            drop(cancel_guard);
        });

        Ok(initial)
    }

    /// Recursively pulls a remote folder from `VersyxDesk Transfers` (`remote_dir == None`) or
    /// a browsed remote folder (`remote_dir == Some(...)`) into a collision-safe local directory
    /// under `%USERPROFILE%\Downloads\VersyxDesk\` (or `dest_dir_override`).
    pub async fn start_remote_folder_pull(
        self: &Arc<Self>,
        remote_dir: Option<String>,
        folder_name: &str,
        dest_dir_override: Option<PathBuf>,
    ) -> Result<FolderBatchStartInfo, String> {
        let clean_remote_dir = match remote_dir {
            Some(ref s) if !s.trim().is_empty() => Some(sanitize_remote_browse_path(s)?),
            _ => None,
        };
        let clean_folder = validate_strict_windows_segment(folder_name)?;
        let walk = self
            .walk_remote_folder_all(clean_remote_dir.clone(), &clean_folder)
            .await?;

        let base_dest = dest_dir_override.unwrap_or_else(resolve_default_downloads_dir);
        let folder_for_dir = clean_folder.clone();
        let empty_dirs_for_create = walk.empty_dirs.clone();
        let local_root = tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
            ensure_safe_download_dir(&base_dest)?;
            let root = create_collision_safe_dir(&base_dest, &folder_for_dir)?;
            for empty_rel in &empty_dirs_for_create {
                if let Some(sub) = strip_leading_folder_segment(empty_rel, &folder_for_dir)
                    && !sub.is_empty()
                {
                    create_relative_subdirs_safe(&root, &sub)?;
                }
            }
            Ok(root)
        })
        .await
        .map_err(|e| format!("Failed preparing local download folder: {e}"))??;

        let batch_id = format!("batch-{}", random_hex(4));
        let files_total = walk.files.len().min(u32::MAX as usize) as u32;
        let empty_dirs_total = walk.empty_dirs.len().min(u32::MAX as usize) as u32;
        let start_info = FolderBatchStartInfo {
            batch_id: batch_id.clone(),
            label: clean_folder.clone(),
            direction: FileTransferDirection::Download,
            files_total,
            empty_dirs_total,
            total_bytes: walk.total_bytes,
            truncated: walk.truncated,
            destination: Some(local_root.to_string_lossy().to_string()),
        };

        if walk.files.is_empty() {
            self.broadcast_event(SessionStreamEvent::AgentHud {
                text: format!(
                    "Downloaded empty folder {} -> {}",
                    clean_folder,
                    local_root.display()
                ),
                kind: "info".into(),
                timestamp: Utc::now().timestamp_millis(),
            });
            return Ok(start_info);
        }

        let (batch_cancel_tx, mut batch_cancel_rx) = watch::channel(false);
        self.batch_cancels
            .lock()
            .unwrap()
            .insert(batch_id.clone(), batch_cancel_tx);

        let sess = self.clone();
        let batch_ctx = TransferBatchContext {
            batch_id: batch_id.clone(),
            batch_label: clean_folder.clone(),
            files_done: Arc::new(AtomicU32::new(0)),
            files_failed: Arc::new(AtomicU32::new(0)),
            files_total,
        };
        tokio::spawn(async move {
            let _batch_guard = BatchCancelGuard {
                session: sess.clone(),
                batch_id: batch_id.clone(),
            };
            let batch_sem = Arc::new(Semaphore::new(2));
            let mut join_handles: Vec<tokio::task::JoinHandle<()>> = Vec::new();
            let paused_seen = Arc::new(AtomicBool::new(false));

            for wf in walk.files {
                if *batch_cancel_rx.borrow() || sess.disposed.load(Ordering::Acquire) {
                    break;
                }
                let Some(local_sub_rel) =
                    strip_leading_folder_segment(&wf.relative_path, &clean_folder)
                else {
                    batch_ctx.files_failed.fetch_add(1, Ordering::AcqRel);
                    continue;
                };
                if local_sub_rel.is_empty() {
                    batch_ctx.files_failed.fetch_add(1, Ordering::AcqRel);
                    continue;
                }
                let leaf = wf
                    .relative_path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&wf.relative_path)
                    .to_string();

                let permit = tokio::select! {
                    biased;
                    _ = wait_cancelled(&mut batch_cancel_rx) => break,
                    p = batch_sem.clone().acquire_owned() => match p {
                        Ok(p) => p,
                        Err(_) => break,
                    },
                };
                loop {
                    if !sess.wait_for_transfer_slot(&mut batch_cancel_rx).await {
                        drop(permit);
                        break;
                    }
                    let (done_tx, done_rx) = oneshot::channel();
                    match sess
                        .start_remote_file_pull_internal(
                            &leaf,
                            Some(wf.relative_path.clone()),
                            Some(local_sub_rel.clone()),
                            clean_remote_dir.clone(),
                            local_root.clone(),
                            false,
                            None,
                            None,
                            Some(batch_ctx.clone()),
                            Some(done_tx),
                            0,
                        )
                        .await
                    {
                        Ok(_) => {
                            let paused_ref = paused_seen.clone();
                            join_handles.push(tokio::spawn(async move {
                                match done_rx.await {
                                    Ok(TransferTaskOutcome::Failed(err)) => {
                                        tracing::debug!(error = %err, "Folder download file failed");
                                    }
                                    Ok(TransferTaskOutcome::Paused) => {
                                        paused_ref.store(true, Ordering::Release);
                                    }
                                    _ => {}
                                }
                                drop(permit);
                            }));
                            break;
                        }
                        Err(TransferStartError::SlotFull) => {
                            continue;
                        }
                        Err(TransferStartError::Other(err)) => {
                            drop(permit);
                            batch_ctx.files_failed.fetch_add(1, Ordering::AcqRel);
                            tracing::debug!(error = %err, "Folder download item failed to start");
                            break;
                        }
                    }
                }
            }

            for jh in join_handles {
                let _ = jh.await;
            }

            let remaining_paused = if paused_seen.load(Ordering::Acquire) {
                sess.wait_for_batch_paused_settlement(&batch_id, &mut batch_cancel_rx)
                    .await
            } else {
                0
            };

            if !sess.disposed.load(Ordering::Acquire) {
                let done = batch_ctx.files_done.load(Ordering::Acquire);
                let failed = batch_ctx.files_failed.load(Ordering::Acquire);
                let text = if *batch_cancel_rx.borrow() {
                    format!(
                        "Folder download cancelled: {} ({done}/{files_total})",
                        batch_ctx.batch_label
                    )
                } else if remaining_paused > 0 {
                    format!(
                        "Folder download paused: {} ({done}/{files_total} done, {remaining_paused} paused for resume)",
                        batch_ctx.batch_label
                    )
                } else if failed > 0 {
                    format!(
                        "Downloaded folder {} ({done}/{files_total} files, {failed} failed)",
                        batch_ctx.batch_label
                    )
                } else {
                    format!(
                        "Downloaded folder {} ({done}/{files_total} files) -> {}",
                        batch_ctx.batch_label,
                        local_root.display()
                    )
                };
                sess.broadcast_event(SessionStreamEvent::AgentHud {
                    text,
                    kind: if failed > 0 || remaining_paused > 0 || *batch_cancel_rx.borrow() {
                        "warning"
                    } else {
                        "info"
                    }
                    .into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
            }
        });

        Ok(start_info)
    }

    async fn wait_for_transfer_slot(&self, cancel_rx: &mut watch::Receiver<bool>) -> bool {
        loop {
            if *cancel_rx.borrow() || self.disposed.load(Ordering::Acquire) {
                return false;
            }
            let notified = self.transfer_slot_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let ready = self.connected_atomic.load(Ordering::Acquire)
                && self.native_handle().is_some()
                && self.transfer_cancels.lock().unwrap().len() < MAX_CONCURRENT_FILE_TRANSFERS;
            if ready {
                return true;
            }
            tokio::select! {
                biased;
                _ = wait_cancelled(cancel_rx) => return false,
                _ = &mut notified => {}
            }
        }
    }

    /// Manually resumes a `Paused` chunked upload or download (resets automatic retry counter).
    pub async fn resume_file_transfer(
        self: &Arc<Self>,
        transfer_id: u64,
    ) -> Result<FileTransferProgressInfo, String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session is closed.".into());
        }
        let spec = {
            let mut map = self.resumable_transfers.lock().unwrap();
            let Some(entry) = map.get_mut(&transfer_id) else {
                return Err("No paused resumable transfer found with that ID.".into());
            };
            if !entry.paused {
                return Err("Transfer is already active.".into());
            }
            entry.paused = false;
            entry.auto_resume_attempts = 0;
            entry.clone()
        };
        let res = self
            .launch_resumed_transfer(spec.clone(), 0)
            .await
            .map_err(TransferStartError::into_message);
        if res.is_err()
            && let Ok(mut map) = self.resumable_transfers.lock()
            && let Some(entry) = map.get_mut(&transfer_id)
        {
            entry.paused = true;
        }
        res
    }

    async fn launch_resumed_transfer(
        self: &Arc<Self>,
        spec: ResumableTransferSpec,
        next_auto_attempts: u32,
    ) -> Result<FileTransferProgressInfo, TransferStartError> {
        let batch = match (spec.batch_id, spec.batch_label, spec.batch_done, spec.batch_failed) {
            (Some(batch_id), Some(batch_label), Some(files_done), Some(files_failed)) => {
                Some(TransferBatchContext {
                    batch_id,
                    batch_label,
                    files_done,
                    files_failed,
                    files_total: spec.batch_files_total,
                })
            }
            _ => None,
        };
        match spec.kind {
            ResumableTransferKind::Upload {
                source_path,
                relative_path,
                remote_dir,
                ..
            } => {
                self.start_chunked_upload_internal(
                    source_path,
                    relative_path,
                    remote_dir,
                    Some(spec.transfer_id),
                    batch,
                    None,
                    next_auto_attempts,
                )
                .await
            }
            ResumableTransferKind::Download {
                filename,
                relative_path,
                local_relative_path,
                remote_dir,
                dest_dir,
                part_path,
                collision_safe,
                resume_key,
            } => {
                self.start_remote_file_pull_internal(
                    &filename,
                    relative_path,
                    local_relative_path,
                    remote_dir,
                    dest_dir,
                    collision_safe,
                    Some(spec.transfer_id),
                    Some((resume_key, part_path)),
                    batch,
                    None,
                    next_auto_attempts,
                )
                .await
            }
        }
    }

    /// Automatically resumes any `Paused` transfers after a Versyx Native session reconnects
    /// (bounded to `MAX_AUTO_RESUME_ATTEMPTS = 5` retries per transfer; waits cleanly for free
    /// concurrent slots via `transfer_slot_notify`).
    fn trigger_auto_resume_paused_transfers(self: &Arc<Self>) {
        if self.disposed.load(Ordering::Acquire) || !self.connected_atomic.load(Ordering::Acquire) {
            return;
        }
        let mut to_resume: Vec<(ResumableTransferSpec, u32)> = Vec::new();
        {
            // Strict lock order: `resumable_transfers` -> `state`.
            let mut map = self.resumable_transfers.lock().unwrap();
            let mut exhausted: Vec<u64> = Vec::new();
            for spec in map.values_mut() {
                if !spec.paused {
                    continue;
                }
                if spec.auto_resume_attempts >= MAX_AUTO_RESUME_ATTEMPTS {
                    exhausted.push(spec.transfer_id);
                    continue;
                }
                spec.paused = false;
                spec.auto_resume_attempts = spec.auto_resume_attempts.saturating_add(1);
                to_resume.push((spec.clone(), spec.auto_resume_attempts));
            }
            if !exhausted.is_empty() {
                let mut st = self.state.lock().unwrap();
                let now = Utc::now().timestamp_millis();
                for tid in exhausted {
                    if let Some(t) = st
                        .transfers
                        .iter_mut()
                        .find(|t| t.transfer_id == tid && t.status.is_paused())
                    {
                        t.can_resume = true;
                        t.error = Some(format!(
                            "Auto-resume paused after {MAX_AUTO_RESUME_ATTEMPTS} attempts — click Resume to retry."
                        ));
                        t.updated_at_ms = now;
                        self.broadcast_event(SessionStreamEvent::FileTransferProgress {
                            transfer: Box::new(t.clone()),
                        });
                    }
                }
            }
        }
        if to_resume.is_empty() {
            return;
        }

        let sess = self.clone();
        tokio::spawn(async move {
            for (spec, attempt) in to_resume {
                let tid = spec.transfer_id;
                // Wait for a free concurrent transfer slot without spinning.
                loop {
                    if sess.disposed.load(Ordering::Acquire) {
                        return;
                    }
                    let notified = sess.transfer_slot_notify.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();
                    if !sess.connected_atomic.load(Ordering::Acquire) || sess.native_handle().is_none() {
                        if let Ok(mut map) = sess.resumable_transfers.lock()
                            && let Some(entry) = map.get_mut(&tid)
                        {
                            entry.paused = true;
                            entry.auto_resume_attempts = entry.auto_resume_attempts.saturating_sub(1);
                        }
                        break;
                    }
                    let has_slot = sess.transfer_cancels.lock().unwrap().len()
                        < MAX_CONCURRENT_FILE_TRANSFERS;
                    if has_slot {
                        // Guard against resurrecting a transfer cancelled while queued for a slot.
                        if !sess.resumable_transfers.lock().unwrap().contains_key(&tid) {
                            break;
                        }
                        match sess.launch_resumed_transfer(spec.clone(), attempt).await {
                            Ok(_) => break,
                            Err(TransferStartError::SlotFull) => {
                                // Lost the slot race to a concurrent transfer; keep waiting cleanly
                                // without burning retry attempts or marking Paused.
                                notified.await;
                                continue;
                            }
                            Err(TransferStartError::Other(err)) => {
                                tracing::debug!(
                                    transfer_id = tid,
                                    error = %err,
                                    "Auto-resume transfer deferred"
                                );
                                // Strict lock order: `resumable_transfers` -> `state` so a
                                // concurrent `cancel_transfer` cannot be overwritten back to Paused.
                                {
                                    let mut map = sess.resumable_transfers.lock().unwrap();
                                    if let Some(entry) = map.get_mut(&tid) {
                                        entry.paused = true;
                                        let mut st = sess.state.lock().unwrap();
                                        if let Some(t) = st
                                            .transfers
                                            .iter_mut()
                                            .find(|t| t.transfer_id == tid && !t.status.is_terminal())
                                        {
                                            t.status = FileTransferState::Paused;
                                            t.can_resume = true;
                                            t.error = Some(err.clone());
                                            t.updated_at_ms = Utc::now().timestamp_millis();
                                            sess.broadcast_event(
                                                SessionStreamEvent::FileTransferProgress {
                                                    transfer: Box::new(t.clone()),
                                                },
                                            );
                                        }
                                    }
                                }
                                break;
                            }
                        }
                    }
                    notified.await;
                }
            }
        });
    }

    fn bound_clipboard_text(text: &str) -> &str {
        if text.len() > MAX_SESSION_CLIPBOARD_BYTES {
            let mut end = MAX_SESSION_CLIPBOARD_BYTES;
            while end > 0 && !text.is_char_boundary(end) {
                end -= 1;
            }
            &text[..end]
        } else {
            text
        }
    }

    fn secret_clipboard_hash(text: &str) -> String {
        if text.contains('\r') {
            let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
            sha256_hex(normalized.as_bytes())
        } else {
            sha256_hex(text.as_bytes())
        }
    }

    fn suppress_secret_clipboard_echo(&self, bounded: &str) {
        const SECRET_CLIPBOARD_ECHO_TTL: Duration = Duration::from_secs(15);
        const MAX_SUPPRESSED_SECRET_HASHES: usize = 8;
        let hash = Self::secret_clipboard_hash(bounded);
        let now = Instant::now();
        let deadline = now + SECRET_CLIPBOARD_ECHO_TTL;
        let mut st = self.state.lock().unwrap();
        st.suppressed_secret_clipboard_hashes
            .retain(|(_, exp)| *exp > now);
        if let Some((_, exp)) = st
            .suppressed_secret_clipboard_hashes
            .iter_mut()
            .find(|(h, _)| h == &hash)
        {
            *exp = deadline;
        } else {
            if st.suppressed_secret_clipboard_hashes.len() >= MAX_SUPPRESSED_SECRET_HASHES {
                st.suppressed_secret_clipboard_hashes.remove(0);
            }
            st.suppressed_secret_clipboard_hashes.push((hash, deadline));
        }
    }

    fn is_suppressed_secret_clipboard_echo(st: &mut SessionMutableState, text: &str) -> bool {
        if st.suppressed_secret_clipboard_hashes.is_empty() {
            return false;
        }
        let now = Instant::now();
        st.suppressed_secret_clipboard_hashes
            .retain(|(_, exp)| *exp > now);
        if st.suppressed_secret_clipboard_hashes.is_empty() {
            return false;
        }
        let hash = Self::secret_clipboard_hash(text);
        st.suppressed_secret_clipboard_hashes
            .iter()
            .any(|(h, _)| h == &hash)
    }

    /// Ingests remote clipboard text from a transport or sandbox. Returns `false` only if
    /// the connection is disposed/stale (caller should break its event loop). Drops echoes of
    /// recently sent secret-parameter clipboard writes without mutating `clipboard_text` or
    /// broadcasting `ClipboardUpdate`.
    fn ingest_remote_clipboard_text(&self, conn_id: Option<u64>, text: String) -> bool {
        let should_broadcast = {
            let mut st = self.state.lock().unwrap();
            if let Some(cid) = conn_id
                && (self.disposed.load(Ordering::Acquire)
                    || self.active_conn_id.load(Ordering::SeqCst) != cid)
            {
                return false;
            }
            if Self::is_suppressed_secret_clipboard_echo(&mut st, &text) {
                false
            } else {
                st.clipboard_text = text.clone();
                true
            }
        };
        if should_broadcast {
            self.broadcast_event(SessionStreamEvent::ClipboardUpdate {
                text,
                from_remote: true,
            });
        }
        true
    }

    /// Dispatches clipboard text directly to the remote transport/sandbox without persisting
    /// plaintext into `SessionState.clipboard_text` or broadcasting `ClipboardUpdate` events.
    /// Used for redacted secret-parameter playbook steps (`Paste` / `ClipboardSet`).
    fn send_clipboard_text_wire_only(&self, text: &str, suppress_echo: bool) {
        let bounded = Self::bound_clipboard_text(text);
        if suppress_echo {
            self.suppress_secret_clipboard_echo(bounded);
        }
        if let Some(ref sb) = self.sandbox {
            let mut guard = sb.lock().unwrap();
            guard.receive_from_client(&encode_instruction_owned("clipboard", ["900", "text/plain"]));
            guard.receive_from_client(&encode_instruction_owned(
                "blob",
                ["900", &STANDARD.encode(bounded.as_bytes())],
            ));
            guard.receive_from_client(&encode_instruction_owned("end", ["900"]));
        } else if let Some((_, ref handle)) = *self.transport_handle.lock().unwrap() {
            handle.send_clipboard(bounded);
        }
    }

    pub fn set_clipboard(&self, text: &str) {
        let bounded = Self::bound_clipboard_text(text);
        {
            let mut st = self.state.lock().unwrap();
            if !st.suppressed_secret_clipboard_hashes.is_empty() {
                let hash = Self::secret_clipboard_hash(bounded);
                st.suppressed_secret_clipboard_hashes
                    .retain(|(h, _)| h != &hash);
            }
            st.clipboard_text = bounded.to_string();
        }
        self.send_clipboard_text_wire_only(bounded, false);
        self.broadcast_event(SessionStreamEvent::ClipboardUpdate {
            text: bounded.to_string(),
            from_remote: false,
        });
    }

    /// Returns the latest synced clipboard image on this session, if any.
    pub fn clipboard_image(&self) -> Option<Arc<NativeClipboardImage>> {
        self.state.lock().unwrap().clipboard_image.clone()
    }

    /// Returns the latest synced clipboard image paired atomically with its precomputed metadata
    /// (allowing O(1) hash matching on the UI thread without re-hashing up to 16 MiB of PNG data).
    pub fn clipboard_image_with_meta(&self) -> Option<(Arc<NativeClipboardImage>, ClipboardImageMeta)> {
        let st = self.state.lock().unwrap();
        Some((st.clipboard_image.clone()?, st.clipboard_image_meta.clone()?))
    }

    /// Validates, stores, and pushes a PNG clipboard image to a Versyx Native host (when supported).
    pub fn set_clipboard_image(
        &self,
        img: NativeClipboardImage,
    ) -> Result<ClipboardImageMeta, String> {
        if self.disposed.load(Ordering::Acquire) {
            return Err("Session disposed".into());
        }
        validate_clipboard_png_payload(img.width, img.height, &img.png_bytes)?;
        let meta = ClipboardImageMeta {
            width: img.width,
            height: img.height,
            bytes_len: img.png_bytes.len(),
            sha256_hex: sha256_hex(&img.png_bytes),
            updated_at: Utc::now().to_rfc3339(),
        };
        let img = Arc::new(img);
        let can_send = {
            let mut st = self.state.lock().unwrap();
            if self.disposed.load(Ordering::Acquire) {
                return Err("Session disposed".into());
            }
            st.clipboard_image = Some(Arc::clone(&img));
            st.clipboard_image_meta = Some(meta.clone());
            st.clipboard_image_supported
        };
        if can_send && let Some((_, ref handle)) = *self.transport_handle.lock().unwrap() {
            handle.send_clipboard_image(img);
        }
        self.broadcast_event(SessionStreamEvent::ClipboardImageUpdate {
            meta: meta.clone(),
            from_remote: false,
        });
        Ok(meta)
    }

    fn broadcast_cursor_tagged(
        &self,
        x: i32,
        y: i32,
        action: &str,
        label: &str,
        tag: Option<&LeaseCursorTag>,
    ) {
        self.broadcast_event(SessionStreamEvent::AgentCursor {
            x,
            y,
            action: action.to_string(),
            label: Some(label.to_string()),
            from_x: None,
            from_y: None,
            run_id: tag.map(|t| t.run_id.clone()),
            agent_label: tag.map(|t| t.agent_label.clone()),
            agent_color: tag.map(|t| t.agent_color.clone()),
            timestamp: Utc::now().timestamp_millis(),
        });
    }

    pub fn dispose(&self) {
        self.dispose_inner(false);
    }

    fn dispose_inner(&self, sync_cleanup: bool) -> Option<TransportHandle> {
        self.disposed.store(true, Ordering::SeqCst);
        self.timeline_gen.fetch_add(1, Ordering::SeqCst);
        self.dvr_cache.mark_closed();
        self.reconnect_cancelled.store(true, Ordering::SeqCst);
        self.reconnect_gen.fetch_add(1, Ordering::SeqCst);
        self.reconnect_notify.notify_waiters();
        self.timeline_notify.notify_waiters();
        if let Ok(mut slot) = self.timeline_slot.lock() {
            *slot = None;
        }
        self.coop.clear_board();
        if let Ok(mut pending) = self.pending_screenshots.lock() {
            for (_, tx) in pending.drain() {
                let _ = tx.send(Err("Session disposed".into()));
            }
        }
        if let Ok(mut approvals) = self.pending_mcp_approvals.lock() {
            let had_approvals = !approvals.is_empty();
            for (_, tx) in approvals.drain() {
                let _ = tx.send(false);
            }
            if had_approvals {
                MCP_APPROVALS_REVISION.fetch_add(1, Ordering::Release);
            }
        }
        if let Ok(mut resumables) = self.resumable_transfers.lock() {
            let cancels_lock = self.transfer_cancels.lock();
            if let Ok(mut cancels) = cancels_lock {
                for (_, (_, tx)) in cancels.drain() {
                    let _ = tx.send(true);
                }
            }
            resumables.clear();
        }
        if let Ok(mut batches) = self.batch_cancels.lock() {
            for (_, tx) in batches.drain() {
                let _ = tx.send(true);
            }
        }
        self.transfer_slot_notify.notify_waiters();
        if let Some(ref sb) = self.sandbox
            && let Ok(mut sb_guard) = sb.lock()
        {
            sb_guard.close();
        }
        // Invalidate `active_conn_id` and close transport BEFORE broadcasting `SessionDisconnected`
        // so no trailing `ShellOutput` from a dying reader task can arrive after `SessionDisconnected`.
        self.active_conn_id.fetch_add(1, Ordering::SeqCst);
        let closed_handle = if let Ok(mut th) = self.transport_handle.lock()
            && let Some((_, handle)) = th.take()
        {
            drop(th);
            handle.close();
            Some(handle)
        } else {
            None
        };
        let _ = self.shell_events_tx.send(RemoteShellUpdate::SessionDisconnected {
            reason: "Session closed.".into(),
        });
        if let Ok(mut btx) = self.browser_stream_tx.lock() {
            *btx = None;
        }
        if let Ok(mut map) = self.monitor_frames.lock() {
            map.clear();
        }
        self.audio_sink.detach();
        self.playback_audio_wanted.store(false, Ordering::SeqCst);
        self.transport_audio_streaming.store(false, Ordering::SeqCst);
        self.audio_streaming.store(false, Ordering::SeqCst);
        self.recording_tap.detach_any();
        if let Ok(mut rec_guard) = self.active_recorder.lock() {
            self.recording_stop_epoch.fetch_add(1, Ordering::SeqCst);
            if let RecorderSlotState::Active(rec) =
                std::mem::replace(&mut *rec_guard, RecorderSlotState::Idle)
            {
                drop(rec_guard);
                if sync_cleanup {
                    let _ = rec.stop_and_finalize();
                } else {
                    rec.signal_stop();
                    spawn_tracked_recording_finalizer("versyxdesk-rec-dispose", move || {
                        let _ = rec.stop_and_finalize();
                    });
                }
            }
        }
        let mut released_dvr_files: Vec<Arc<CachedFrameFile>> = Vec::new();
        if let Ok(mut st) = self.state.lock() {
            self.active_conn_id.fetch_add(1, Ordering::SeqCst);
            self.connected_atomic.store(false, Ordering::Release);
            self.input_allowed_atomic.store(true, Ordering::Release);
            self.relative_mouse_supported_atomic
                .store(false, Ordering::Release);
            self.pen_input_supported_atomic
                .store(false, Ordering::Release);
            self.precision_gesture_supported_atomic
                .store(false, Ordering::Release);
            self.cursor_tx.send_replace(None);
            st.connected = false;
            st.connecting = false;
            st.audio_supported = false;
            st.audio_allowed = false;
            st.audio_active = false;
            st.audio_status_message = None;
            st.clipboard_image_supported = false;
            st.clipboard_image = None;
            st.clipboard_image_meta = None;
            st.telemetry_supported = false;
            st.telemetry = None;
            st.window_control_supported = false;
            st.relative_mouse_supported = false;
            st.pen_input_supported = false;
            st.precision_gesture_supported = false;
            st.annotations_supported = false;
            st.annotations_allowed = false;
            st.annotations_active = false;
            st.annotations_captured_in_video = false;
            st.support_chat_supported = false;
            st.support_chat_allowed = false;
            st.support_chat_messages.clear();
            st.remote_shell_supported = false;
            st.remote_shell_allowed = false;
            st.file_browser_supported = false;
            st.file_browser_allowed = false;
            st.active_transport = None;
            st.rdp_drive_enabled = false;
            st.rdp_drive_read_only = false;
            st.rdp_shared_dir = None;
            self.clear_rdp_drive_activity_locked(&mut st);
            st.cursor_shape_supported = false;
            st.multi_monitor_supported = false;
            st.file_transfer_v2_supported = false;
            st.max_chunked_file_bytes = 0;
            st.power_actions_supported = false;
            st.power_actions_allowed = false;
            st.host_mac_address = None;
            st.display_resize_supported = false;
            st.display_resize_allowed = false;
            st.headless_display = None;
            st.display_mode_modified = false;
            st.display_mode_state_seq = 0;
            st.privacy_curtain_supported = false;
            st.privacy_curtain_allowed = false;
            st.privacy_curtain_active = false;
            st.privacy_curtain_local_input_locked = false;
            st.approval_pending = None;
            st.video_codec_supported = false;
            st.video_codec = None;
            st.video_decoder_diag = None;
            st.token_label = None;
            st.token_role = None;
            st.token_expires_at = None;
            st.input_allowed = true;
            st.clipboard_allowed = true;
            st.files_allowed = true;
            st.subscribed_monitors.clear();
            st.last_frame_at = None;
            st.reconnect = None;
            st.reconnect_attempt = 0;
            released_dvr_files.extend(st.dvr_frame_files.drain().map(|(_, f)| f));
        }
        if sync_cleanup {
            drop(released_dvr_files);
            self.dvr_cache.close();
        } else {
            drop_dvr_files_off_thread(released_dvr_files, Some(self.dvr_cache.clone()));
        }
        closed_handle
    }
}

/// Offloads blocking RAII file/directory unlinks onto Tokio's blocking pool so GPUI main-thread
/// actions and async HTTP handlers never stall on Windows Defender-scanned NTFS unlinks.
fn drop_dvr_files_off_thread(
    files: Vec<Arc<CachedFrameFile>>,
    cache_to_close: Option<Arc<DvrSessionCache>>,
) {
    if files.is_empty() && cache_to_close.is_none() {
        return;
    }
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(move || {
            drop(files);
            if let Some(cache) = cache_to_close {
                cache.close();
            }
        });
    } else {
        drop(files);
        if let Some(cache) = cache_to_close {
            cache.close();
        }
    }
}

impl Drop for DesktopSession {
    fn drop(&mut self) {
        // If `dispose()` / `dispose_all()` already ran, cleanup was either executed synchronously
        // (process shutdown) or already offloaded to the blocking pool — never race `close()` on
        // the dropping UI/async thread.
        if self.disposed.load(Ordering::Acquire) {
            return;
        }
        self.dvr_cache.mark_closed();
        let remaining: Vec<Arc<CachedFrameFile>> = self
            .state
            .get_mut()
            .map(|st| st.dvr_frame_files.drain().map(|(_, f)| f).collect())
            .unwrap_or_default();
        drop_dvr_files_off_thread(remaining, Some(self.dvr_cache.clone()));
    }
}

fn ensure_safe_transfer_target(dir: &std::path::Path, target_path: &std::path::Path) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(target_path)
        && (meta.file_type().is_symlink() || meta.is_dir())
    {
        return Err("Refusing to write over a symlink or directory in transfers folder.".into());
    }
    if let Ok(canon_dir) = fs::canonicalize(dir)
        && let Some(parent) = target_path.parent()
        && let Ok(canon_parent) = fs::canonicalize(parent)
        && canon_parent != canon_dir
    {
        return Err("Transfer target resolved outside transfers folder.".into());
    }
    Ok(())
}

fn is_windows_reserved_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "COM\u{00B9}"
            | "COM\u{00B2}"
            | "COM\u{00B3}"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
            | "LPT\u{00B9}"
            | "LPT\u{00B2}"
            | "LPT\u{00B3}"
    )
}

fn sanitize_transfer_filename(raw_filename: &str) -> Result<String, String> {
    if raw_filename.ends_with('.') || raw_filename.ends_with(' ') {
        return Err("Invalid filename: trailing dots or spaces are not permitted.".into());
    }
    if raw_filename.contains('/')
        || raw_filename.contains('\\')
        || raw_filename.contains(':')
        || raw_filename.contains('\0')
        || raw_filename.contains("..")
    {
        return Err("Invalid filename: path separators, drive/ADS colons, or traversal sequences are not permitted.".into());
    }
    let file_name_part = std::path::Path::new(raw_filename)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if file_name_part.ends_with('.') || file_name_part.ends_with(' ') {
        return Err("Invalid filename: trailing dots or spaces are not permitted.".into());
    }
    let clean: String = file_name_part
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || (c as u32) < 0x20
            {
                '_'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .to_string();

    if clean.is_empty()
        || clean == "."
        || clean == ".."
        || clean.ends_with('.')
        || clean.ends_with(' ')
    {
        return Err("Invalid filename.".into());
    }
    if is_windows_reserved_device_name(&clean) {
        return Err(format!(
            "Invalid filename: \"{clean}\" is a reserved Windows device name."
        ));
    }
    Ok(clean)
}

pub struct TunnelDropGuard {
    session: std::sync::Weak<DesktopSession>,
    tunnel_id: u64,
}

impl Drop for TunnelDropGuard {
    fn drop(&mut self) {
        if let Some(sess) = self.session.upgrade() {
            let prev = sess.browser_attached_count.fetch_sub(1, Ordering::SeqCst);
            let remaining = prev.saturating_sub(1);
            if let Ok(mut guard) = sess.browser_stream_tx.lock()
                && guard.as_ref().is_some_and(|(id, _)| *id == self.tunnel_id)
            {
                *guard = None;
            }
            if remaining == 0
                && let Some(ref sb) = sess.sandbox
                && let Ok(mut sb_guard) = sb.lock()
            {
                sb_guard.set_wire_stream_enabled(false);
            }
            if let Ok(info) = sess.try_get_info() {
                sess.broadcast_event(SessionStreamEvent::SessionUpdate { session: Box::new(info) });
            }
        }
    }
}

/// Returns `true` for desktop actions that mutate remote desktop pointer, keyboard, or clipboard
/// state and therefore must acquire the per-session Cooperative Input Lease.
pub fn is_mutating_desktop_action(action: &DesktopAction) -> bool {
    !matches!(
        action,
        DesktopAction::Screenshot
            | DesktopAction::InspectUi { .. }
            | DesktopAction::PostNote { .. }
            | DesktopAction::Finish { .. }
            | DesktopAction::Wait { .. }
            | DesktopAction::SpawnAgents { .. }
    )
}

/// Returns `true` for mutating desktop actions expected to produce a visual framebuffer change
/// (used to skip the 280 ms post-action frame-settle barrier on non-visual `ClipboardSet`).
pub fn action_expects_visual_frame(action: &DesktopAction) -> bool {
    is_mutating_desktop_action(action) && !matches!(action, DesktopAction::ClipboardSet { .. })
}

/// Returns `true` for desktop actions that inject keyboard or modifier key events (requiring
/// automatic modifier release on lease drop).
pub fn action_uses_keyboard(action: &DesktopAction) -> bool {
    matches!(
        action,
        DesktopAction::TypeText { .. }
            | DesktopAction::TypeElement { .. }
            | DesktopAction::PressKey { .. }
            | DesktopAction::Hotkey { .. }
    )
}

/// Returns `true` when `action` targets a password/PIN field (either via live UIA `is_password`
/// or defense-in-depth selector heuristics) so text payloads stay redacted across all surfaces.
pub fn is_action_password_sensitive(action: &DesktopAction) -> bool {
    match action {
        DesktopAction::TypeElement {
            target,
            resolved_is_password,
            ..
        } => {
            resolved_is_password.unwrap_or(false)
                || is_selector_password_sensitive(target, None)
        }
        _ => false,
    }
}

pub fn redact_action_text_payload(action: &DesktopAction) -> DesktopAction {
    match action {
        DesktopAction::TypeText {
            submit,
            newline_mode,
            method,
            restore_clipboard,
            ..
        } => DesktopAction::TypeText {
            text: "••••".to_string(),
            submit: *submit,
            newline_mode: *newline_mode,
            method: *method,
            restore_clipboard: *restore_clipboard,
        },
        DesktopAction::TypeElement {
            target,
            clear_first,
            submit,
            newline_mode,
            method,
            restore_clipboard,
            resolved_x,
            resolved_y,
            resolved_rect,
            resolved_label,
            resolved_is_password,
            ..
        } => DesktopAction::TypeElement {
            target: target.clone(),
            text: "••••".to_string(),
            clear_first: *clear_first,
            submit: *submit,
            newline_mode: *newline_mode,
            method: *method,
            restore_clipboard: *restore_clipboard,
            resolved_x: *resolved_x,
            resolved_y: *resolved_y,
            resolved_rect: *resolved_rect,
            resolved_label: resolved_label.clone(),
            resolved_is_password: *resolved_is_password,
        },
        DesktopAction::ClipboardSet { .. } => DesktopAction::ClipboardSet {
            text: "••••".to_string(),
        },
        DesktopAction::PostNote { kind, target, .. } => DesktopAction::PostNote {
            kind: *kind,
            target: target.as_ref().map(|_| "••••".to_string()),
            message: "••••".to_string(),
        },
        DesktopAction::SpawnAgents { agents } => DesktopAction::SpawnAgents {
            agents: agents
                .iter()
                .map(|spec| {
                    let mut redacted = spec.clone();
                    redacted.goal = "••••".to_string();
                    redacted
                })
                .collect(),
        },
        other => other.clone(),
    }
}

pub fn format_action_label_redacted(action: &DesktopAction, redact_text_telemetry: bool) -> String {
    if redact_text_telemetry {
        format_action_label(&redact_action_text_payload(action))
    } else {
        format_action_label(action)
    }
}

pub fn format_action_label(action: &DesktopAction) -> String {
    match action {
        DesktopAction::Click { x, y, button } => {
            let verb = if *button == Some(MouseButton::Right) {
                "Right-click"
            } else {
                "Click"
            };
            format!("{verb} ({x}, {y})")
        }
        DesktopAction::DoubleClick { x, y } => format!("Double-click ({x}, {y})"),
        DesktopAction::RightClick { x, y } => format!("Right-click ({x}, {y})"),
        DesktopAction::MoveMouse { x, y } => format!("Move cursor ({x}, {y})"),
        DesktopAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        } => format!("Drag ({from_x}, {from_y}) -> ({to_x}, {to_y})"),
        DesktopAction::Scroll { x, y, delta_y } => format!(
            "Scroll {} at ({x}, {y})",
            if *delta_y < 0 { "up" } else { "down" }
        ),
        DesktopAction::TypeText {
            text,
            submit,
            method,
            ..
        } => {
            let preview = text.replace("\r\n", "↵").replace('\n', "↵");
            let verb = if *method == Some(TypeMethod::Paste) {
                "Paste"
            } else {
                "Type"
            };
            let short: String = preview.chars().take(32).collect();
            let ell = if preview.chars().count() > 32 { "…" } else { "" };
            let ent = if submit.unwrap_or(false) { " + Enter" } else { "" };
            format!("{verb} \"{short}{ell}\"{ent}")
        }
        DesktopAction::PressKey { key } => format!("Press {key}"),
        DesktopAction::Hotkey { keys } => format!("Hotkey {}", keys.join(" + ")),
        DesktopAction::ClipboardSet { text } => format!("Set clipboard ({} chars)", text.chars().count()),
        DesktopAction::Wait { ms } => format!("Wait {ms}ms"),
        DesktopAction::Screenshot => "Inspect screen".into(),
        DesktopAction::InspectUi {
            scope, filter_text, ..
        } => {
            let scope_str = scope.unwrap_or_default().as_str();
            if let Some(q) = filter_text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let short: String = q.chars().take(28).collect();
                let ell = if q.chars().count() > 28 { "…" } else { "" };
                format!("Inspect UI ({scope_str}, \"{short}{ell}\")")
            } else {
                format!("Inspect UI ({scope_str})")
            }
        }
        DesktopAction::ClickElement {
            target,
            button,
            double_click,
            resolved_x,
            resolved_y,
            resolved_label,
            ..
        } => {
            let verb = if double_click.unwrap_or(false) {
                "Double-click"
            } else if *button == Some(MouseButton::Right) {
                "Right-click"
            } else {
                "Click"
            };
            let desc = resolved_label
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| target.describe());
            match (resolved_x, resolved_y) {
                (Some(x), Some(y)) => format!("{verb} {desc} @({x}, {y})"),
                _ => format!("{verb} {desc}"),
            }
        }
        DesktopAction::TypeElement {
            target,
            text,
            submit,
            method,
            resolved_label,
            resolved_is_password,
            ..
        } => {
            let verb = if *method == Some(TypeMethod::Paste) {
                "Paste"
            } else {
                "Type"
            };
            let desc = resolved_label
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| target.describe());
            let ent = if submit.unwrap_or(false) { " + Enter" } else { "" };
            if resolved_is_password.unwrap_or(false)
                || is_selector_password_sensitive(target, None)
            {
                format!("{verb} \"••••\" into {desc}{ent}")
            } else {
                let preview = text.replace("\r\n", "↵").replace('\n', "↵");
                let short: String = preview.chars().take(28).collect();
                let ell = if preview.chars().count() > 28 { "…" } else { "" };
                format!("{verb} \"{short}{ell}\" into {desc}{ent}")
            }
        }
        DesktopAction::FocusWindow { hwnd, title } => {
            if let Some(t) = title.as_deref().filter(|s| !s.trim().is_empty()) {
                format!("Focus window \"{t}\"")
            } else {
                format!("Focus window #{hwnd}")
            }
        }
        DesktopAction::PostNote {
            kind,
            target,
            message,
        } => {
            let verb = match kind {
                CoopBoardKind::Claim => "Claim",
                CoopBoardKind::Done => "Done",
                CoopBoardKind::Operator => "Operator note",
                CoopBoardKind::Note => "Board note",
            };
            if let Some(t) = target.as_deref().filter(|s| !s.trim().is_empty()) {
                format!("{verb} ({t}): {}", message.chars().take(48).collect::<String>())
            } else {
                format!("{verb}: {}", message.chars().take(48).collect::<String>())
            }
        }
        DesktopAction::SpawnAgents { agents } => {
            let count = agents.len();
            format!(
                "Spawn {count} co-agent{}",
                if count == 1 { "" } else { "s" }
            )
        }
        DesktopAction::Finish { summary, .. } => {
            let short: String = summary.chars().take(60).collect();
            format!("Done: {short}")
        }
    }
}

struct SessionRegistry {
    sessions: HashMap<String, Arc<DesktopSession>>,
    latest_session_id: Option<String>,
}

pub struct SessionManager {
    registry: RwLock<SessionRegistry>,
    sessions_revision: watch::Sender<u64>,
}

impl Default for SessionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionManager {
    pub fn new() -> Self {
        let _ = std::thread::Builder::new()
            .name("versyxdesk-dvr-cache-gc".into())
            .spawn(cleanup_stale_dvr_caches);
        let (sessions_revision, _) = watch::channel(0u64);
        Self {
            registry: RwLock::new(SessionRegistry {
                sessions: HashMap::new(),
                latest_session_id: None,
            }),
            sessions_revision,
        }
    }

    /// Subscribes to monotonic revision bumps emitted whenever sessions are created, deleted,
    /// disposed, or switched as active. Used by MCP resource subscriptions (`versyxdesk://sessions`).
    pub fn subscribe_sessions_revision(&self) -> watch::Receiver<u64> {
        self.sessions_revision.subscribe()
    }

    pub fn sessions_revision(&self) -> u64 {
        *self.sessions_revision.borrow()
    }

    pub fn approvals_revision(&self) -> u64 {
        MCP_APPROVALS_REVISION.load(Ordering::Acquire)
    }

    fn bump_sessions_revision(&self) {
        self.sessions_revision
            .send_modify(|rev| *rev = rev.wrapping_add(1));
    }

    pub fn create_session(
        &self,
        host_id: &str,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Result<Arc<DesktopSession>, String> {
        self.create_session_with_options(host_id, width, height, true)
    }

    pub fn create_session_with_options(
        &self,
        host_id: &str,
        width: Option<u32>,
        height: Option<u32>,
        activate: bool,
    ) -> Result<Arc<DesktopSession>, String> {
        if CONFIG_STORE.is_vault_locked() {
            return Err(
                "Security Vault is locked. Unlock the Vault before starting a remote session."
                    .into(),
            );
        }
        {
            let reg = self.registry.read().unwrap();
            if reg.sessions.len() >= MAX_CONCURRENT_SESSIONS {
                return Err(format!(
                    "Maximum concurrent session limit ({MAX_CONCURRENT_SESSIONS}) reached. End an unused session first."
                ));
            }
        }
        let host = CONFIG_STORE
            .get_host(host_id)
            .ok_or_else(|| format!("Host not found: {host_id}"))?;
        let session = DesktopSession::new(host, width, height);
        let id = session.id.clone();
        {
            let mut reg = self.registry.write().unwrap();
            if reg.sessions.len() >= MAX_CONCURRENT_SESSIONS {
                drop(reg);
                session.dispose();
                return Err(format!(
                    "Maximum concurrent session limit ({MAX_CONCURRENT_SESSIONS}) reached. End an unused session first."
                ));
            }
            reg.sessions.insert(id.clone(), session.clone());
            if activate || reg.latest_session_id.is_none() {
                reg.latest_session_id = Some(id);
            }
        }
        self.bump_sessions_revision();
        Ok(session)
    }

    pub fn session_count(&self) -> usize {
        self.registry.read().unwrap().sessions.len()
    }

    pub fn get_session(&self, id: &str) -> Option<Arc<DesktopSession>> {
        self.registry.read().unwrap().sessions.get(id).cloned()
    }

    pub fn active_session_id(&self) -> Option<String> {
        let reg = self.registry.read().unwrap();
        if let Some(ref latest) = reg.latest_session_id
            && reg.sessions.contains_key(latest)
        {
            return Some(latest.clone());
        }
        reg.sessions.keys().next().cloned()
    }

    pub fn set_active_session(&self, id: &str) -> bool {
        let changed = {
            let mut reg = self.registry.write().unwrap();
            if !reg.sessions.contains_key(id) {
                return false;
            }
            let prev = reg.latest_session_id.as_deref() == Some(id);
            reg.latest_session_id = Some(id.to_string());
            !prev
        };
        if changed {
            self.bump_sessions_revision();
        }
        true
    }

    /// Finds an existing live (connected or connecting, non-disposed) session bound to `host_id`,
    /// preferring the currently active session, connected sessions over connecting ones, and
    /// breaking ties deterministically by `(created_at, id)`.
    pub fn find_session_by_host_id(&self, host_id: &str) -> Option<Arc<DesktopSession>> {
        let (active_id, mut candidates): (Option<String>, Vec<Arc<DesktopSession>>) = {
            let reg = self.registry.read().unwrap();
            let list = reg
                .sessions
                .values()
                .filter(|s| s.host.id == host_id && !s.is_disposed())
                .cloned()
                .collect();
            (reg.latest_session_id.clone(), list)
        };
        candidates.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));

        let mut best: Option<(u8, Arc<DesktopSession>)> = None;
        for sess in candidates {
            let (connected, connecting, _) = sess.connection_status();
            if !connected && !connecting {
                continue;
            }
            let mut score = 0u8;
            if connected {
                score += 2;
            }
            if active_id.as_deref() == Some(sess.id.as_str()) {
                score += 1;
            }
            if best.as_ref().is_none_or(|(best_score, _)| score > *best_score) {
                best = Some((score, sess));
            }
        }
        best.map(|(_, s)| s)
    }

    pub fn get_active_session(&self) -> Option<Arc<DesktopSession>> {
        let reg = self.registry.read().unwrap();
        if let Some(ref latest) = reg.latest_session_id
            && let Some(s) = reg.sessions.get(latest)
        {
            return Some(s.clone());
        }
        reg.sessions.values().next().cloned()
    }

    pub fn list_sessions(&self) -> Vec<SessionInfo> {
        let all: Vec<Arc<DesktopSession>> = self
            .registry
            .read()
            .unwrap()
            .sessions
            .values()
            .cloned()
            .collect();
        let mut list: Vec<SessionInfo> = all.into_iter().map(|s| s.get_info()).collect();
        list.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
        list
    }

    /// Returns a map of `session_id -> ActiveInputLease` across all open sessions that currently
    /// have an active cooperative input lease holder (for cross-session & Home takeover alerts).
    pub fn list_coop_lease_holders(
        &self,
    ) -> std::collections::HashMap<String, crate::types::ActiveInputLease> {
        let all: Vec<Arc<DesktopSession>> = self
            .registry
            .read()
            .unwrap()
            .sessions
            .values()
            .cloned()
            .collect();
        let mut holders = std::collections::HashMap::new();
        for sess in all {
            if let Some(active) = sess.coop().snapshot().active {
                holders.insert(sess.id.clone(), active);
            }
        }
        holders
    }

    pub fn list_pending_mcp_approvals(&self) -> Vec<crate::types::PendingApprovalItem> {
        let all: Vec<Arc<DesktopSession>> = self
            .registry
            .read()
            .unwrap()
            .sessions
            .values()
            .cloned()
            .collect();
        let mut items = Vec::new();
        for sess in all {
            items.extend(sess.pending_mcp_approval_items());
        }
        items.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
        items
    }

    pub fn delete_session(&self, id: &str) -> bool {
        // Strict teardown order (zero cross-singleton lock nesting, zero TOCTOU race with start_run):
        // 1. Cancel session watchers so none can fire a new run/playbook.
        // 2. Remove from registry so new lookups fail immediately.
        // 3. Mark session disposed (Release) BEFORE stopping agent runs, pairing with
        //    `AgentRunner::start_run` checking `session.is_disposed()` under `active_runs`.
        crate::desktop::watchers::REGION_WATCHER_MANAGER.remove_session_watchers(id);
        let removed = {
            let mut reg = self.registry.write().unwrap();
            let sess = reg.sessions.remove(id);
            if sess.is_some() && reg.latest_session_id.as_deref() == Some(id) {
                reg.latest_session_id = reg.sessions.keys().next().cloned();
            }
            sess
        };
        if let Some(sess) = removed {
            sess.dispose();
            crate::agent::runner::AGENT_RUNNER.stop_run_for_session(id);
            self.bump_sessions_revision();
            true
        } else {
            crate::agent::runner::AGENT_RUNNER.stop_run_for_session(id);
            false
        }
    }

    pub fn dispose_all(&self) {
        crate::desktop::watchers::REGION_WATCHER_MANAGER.clear_all();
        crate::fleet::FLEET_DISPATCHER.cancel_all();
        crate::agent::runner::AGENT_RUNNER.stop_all_runs();
        let all: Vec<Arc<DesktopSession>> = {
            let mut reg = self.registry.write().unwrap();
            reg.latest_session_id = None;
            reg.sessions.drain().map(|(_, s)| s).collect()
        };
        let had_any = !all.is_empty();
        let mut closed_handles: Vec<TransportHandle> = Vec::with_capacity(all.len());
        for sess in all {
            if let Some(handle) = sess.dispose_inner(true) {
                closed_handles.push(handle);
            }
        }
        // Allow active Native transports to flush TLS `close_notify` / QUIC `CONNECTION_CLOSE`
        // concurrently within a shared bounded budget before process teardown drops Tokio.
        // Skip blocking wait on single-threaded Tokio runtimes (e.g. `#[tokio::test]`) to avoid
        // starving the task being awaited.
        let is_current_thread_rt = tokio::runtime::Handle::try_current()
            .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::CurrentThread);
        if !closed_handles.is_empty() && !is_current_thread_rt {
            let deadline = Instant::now() + Duration::from_millis(350);
            for handle in &closed_handles {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                handle.wait_closed_blocking(remaining);
            }
        }
        wait_for_pending_recording_finalizers();
        if had_any {
            self.bump_sessions_revision();
        }
    }

    /// Async shutdown variant of `dispose_all` for Tokio tasks (e.g. `versyxdesk-server` Ctrl+C):
    /// flushes TLS `close_notify` / QUIC `CONNECTION_CLOSE` without blocking Tokio worker threads.
    pub async fn dispose_all_async(&self) {
        crate::desktop::watchers::REGION_WATCHER_MANAGER.clear_all();
        crate::fleet::FLEET_DISPATCHER.cancel_all();
        crate::agent::runner::AGENT_RUNNER.stop_all_runs();
        let all: Vec<Arc<DesktopSession>> = {
            let mut reg = self.registry.write().unwrap();
            reg.latest_session_id = None;
            reg.sessions.drain().map(|(_, s)| s).collect()
        };
        let had_any = !all.is_empty();
        let mut closed_handles: Vec<TransportHandle> = Vec::with_capacity(all.len());
        let mut dvr_caches: Vec<Arc<DvrSessionCache>> = Vec::with_capacity(all.len());
        for sess in all {
            dvr_caches.push(sess.dvr_cache.clone());
            if let Some(handle) = sess.dispose_inner(false) {
                closed_handles.push(handle);
            }
        }
        if !closed_handles.is_empty() {
            let deadline = tokio::time::Instant::now() + Duration::from_millis(350);
            for handle in &closed_handles {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    break;
                }
                handle.wait_closed_async(remaining).await;
            }
        }
        let _ = tokio::task::spawn_blocking(move || {
            for cache in dvr_caches {
                cache.close();
            }
            wait_for_pending_recording_finalizers();
        })
        .await;
        if had_any {
            self.bump_sessions_revision();
        }
    }

    /// Non-blocking variant of `dispose_all` for UI threads (e.g., Vault Lock): immediately drains
    /// the session registry and closes transports while flushing MP4/MKV footers on tracked
    /// background finalizer threads (always joined before process exit).
    pub fn dispose_all_nonblocking(&self) {
        crate::desktop::watchers::REGION_WATCHER_MANAGER.clear_all();
        crate::fleet::FLEET_DISPATCHER.cancel_all();
        crate::agent::runner::AGENT_RUNNER.stop_all_runs();
        let all: Vec<Arc<DesktopSession>> = {
            let mut reg = self.registry.write().unwrap();
            reg.latest_session_id = None;
            reg.sessions.drain().map(|(_, s)| s).collect()
        };
        let had_any = !all.is_empty();
        for sess in all {
            sess.dispose_inner(false);
        }
        if had_any {
            self.bump_sessions_revision();
        }
    }

    /// Finalizes active session video recordings across all open sessions without closing them
    /// (called on Vault Lock even when `disconnect_sessions_on_lock` is `false`).
    pub fn stop_all_video_recordings_async(&self) {
        let sessions: Vec<Arc<DesktopSession>> = {
            let reg = self.registry.read().unwrap();
            reg.sessions.values().cloned().collect()
        };
        for sess in sessions {
            sess.finalize_video_recording_async();
        }
    }

    /// Wipes every open session's ephemeral Host ↔ Client support chat history (called on Vault Lock).
    pub fn clear_all_support_chats(&self) {
        let sessions: Vec<Arc<DesktopSession>> = {
            let reg = self.registry.read().unwrap();
            reg.sessions.values().cloned().collect()
        };
        for sess in sessions {
            sess.clear_support_chat_local();
        }
    }

    /// Sends `ClearAll` to every connected session that supports remote annotations so no drawn
    /// strokes linger on remote monitors when the Security Vault locks without disconnecting.
    pub fn clear_all_annotations(&self) {
        let sessions: Vec<Arc<DesktopSession>> = {
            let reg = self.registry.read().unwrap_or_else(|e| e.into_inner());
            reg.sessions.values().cloned().collect()
        };
        for sess in sessions {
            sess.clear_annotations_internal();
        }
    }

    /// Wipes every open session's ephemeral Shared Coordination Board (called on Vault Lock even
    /// when `disconnect_sessions_on_lock` is `false`).
    pub fn clear_all_coop_boards(&self) {
        let sessions: Vec<Arc<DesktopSession>> = {
            let reg = self.registry.read().unwrap();
            reg.sessions.values().cloned().collect()
        };
        for sess in sessions {
            sess.coop().clear_board();
            sess.broadcast_coop_board_update();
        }
    }
}

pub static SESSION_MANAGER: LazyLock<SessionManager> = LazyLock::new(SessionManager::new);

/// Outcome returned by [`DesktopSession::upload_file_from_path`].
#[derive(Debug, Clone)]
pub enum UploadPathOutcome {
    Chunked(FileTransferProgressInfo),
    Legacy(TransferredFileInfo),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionRecordingError {
    Unsupported(String),
    Conflict(String),
    Failed(String),
}

impl std::fmt::Display for SessionRecordingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(msg) | Self::Conflict(msg) | Self::Failed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for SessionRecordingError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupportChatError {
    Invalid(String),
    Unsupported(String),
    Forbidden(String),
    Conflict(String),
}

impl std::fmt::Display for SupportChatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(msg)
            | Self::Unsupported(msg)
            | Self::Forbidden(msg)
            | Self::Conflict(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for SupportChatError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerPowerActionError {
    SessionClosed,
    UnsupportedProtocol,
    NotConnected,
    UnsupportedHost,
    DisabledOnHost,
    AlreadyInProgress,
    Rejected(String),
    Transport(String),
}

impl std::fmt::Display for TriggerPowerActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SessionClosed => write!(f, "Session is closed."),
            Self::UnsupportedProtocol => {
                write!(f, "Remote power actions require a Versyx Native session.")
            }
            Self::NotConnected => write!(f, "Session is not currently connected."),
            Self::UnsupportedHost => write!(
                f,
                "Remote host does not support remote power actions (upgrade VersyxDesk-Host to v0.1.16+)."
            ),
            Self::DisabledOnHost => write!(
                f,
                "Remote power actions are disabled on this host. Enable \"Remote power actions\" in Host Card Settings."
            ),
            Self::AlreadyInProgress => {
                write!(f, "Another remote power action is already in progress on this host.")
            }
            Self::Rejected(e) | Self::Transport(e) => write!(f, "{e}"),
        }
    }
}

/// Resolves the default local download folder for host-to-client pulled files
/// (`%USERPROFILE%\Downloads\VersyxDesk`, falling back to `<data_dir>/downloads`).
pub fn resolve_default_downloads_dir() -> PathBuf {
    dirs::download_dir()
        .map(|d| d.join("VersyxDesk"))
        .unwrap_or_else(|| CONFIG_STORE.get_data_dir().join("downloads"))
}

fn ensure_safe_download_dir(dir: &Path) -> Result<(), String> {
    validate_dir_chain_no_disallowed_reparse(dir)?;
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err("Download destination exists as a symlink or non-directory.".into());
        }
    } else {
        fs::create_dir_all(dir)
            .map_err(|e| format!("Failed creating downloads directory: {e}"))?;
        validate_dir_chain_no_disallowed_reparse(dir)?;
    }
    Ok(())
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Generates a collision-safe candidate filename inside `dir` (`name.ext`, `name (1).ext`, ...).
pub fn format_collision_filename(clean_name: &str, suffix_index: u32) -> String {
    if suffix_index == 0 {
        return clean_name.to_string();
    }
    let p = Path::new(clean_name);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(clean_name);
    match p.extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty()) {
        Some(ext) => format!("{stem} ({suffix_index}).{ext}"),
        None => format!("{stem} ({suffix_index})"),
    }
}

/// Atomically commits a verified `.tmp` file into `dir` under a collision-safe name without
/// overwriting existing files or following symlinks/NTFS junctions.
pub fn commit_part_file_collision_safe(
    part_path: &Path,
    dir: &Path,
    raw_name: &str,
) -> Result<PathBuf, String> {
    let clean_name = sanitize_native_filename(raw_name)?;
    ensure_safe_download_dir(dir)?;
    let canon_dir = fs::canonicalize(dir)
        .map_err(|e| format!("Failed resolving downloads directory: {e}"))?;

    for idx in 0..=9999u32 {
        let candidate_name = format_collision_filename(&clean_name, idx);
        let candidate = canon_dir.join(&candidate_name);
        if candidate.parent() != Some(canon_dir.as_path()) {
            return Err("Resolved download path escaped destination directory.".into());
        }
        if fs::symlink_metadata(&candidate).is_ok() {
            continue;
        }
        let display_candidate = dir.join(&candidate_name);
        #[cfg(target_os = "windows")]
        {
            // On Windows, `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING` is natively atomic
            // and collision-safe (unlike `hard_link` + `remove_file`, which can leak `.tmp` if an
            // AV scanner briefly holds a handle on `remove_file`). Retry transient sharing
            // violations (`ERROR_SHARING_VIOLATION = 32`) briefly.
            let mut last_err = None;
            let mut already_exists = false;
            for attempt in 0..4 {
                match move_file_no_replace(part_path, &candidate) {
                    Ok(()) => return Ok(display_candidate),
                    Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                        already_exists = true;
                        break;
                    }
                    Err(err) if err.raw_os_error() == Some(32) && attempt < 3 => {
                        std::thread::sleep(Duration::from_millis(25));
                        last_err = Some(err);
                    }
                    Err(err) => {
                        last_err = Some(err);
                        break;
                    }
                }
            }
            if already_exists {
                continue;
            }
            return Err(format!(
                "Failed committing downloaded file: {}",
                last_err
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "unknown error".into())
            ));
        }
        #[cfg(not(target_os = "windows"))]
        {
            // Prefer hard_link + unlink so collision avoidance is atomic on POSIX; fall back to
            // non-replacing rename only if hard links are unsupported.
            match fs::hard_link(part_path, &candidate) {
                Ok(()) => {
                    let _ = fs::remove_file(part_path);
                    return Ok(display_candidate);
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => match move_file_no_replace(part_path, &candidate) {
                    Ok(()) => return Ok(display_candidate),
                    Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(format!("Failed committing downloaded file: {e}")),
                },
            }
        }
    }
    Err("Too many files with the same name in downloads folder.".into())
}

fn is_reserved_transfer_temp_segment(seg: &str) -> bool {
    is_reserved_transfer_temp_name(seg)
}

fn remove_part_file_async(part_path: PathBuf) {
    if let Ok(rt) = tokio::runtime::Handle::try_current() {
        rt.spawn_blocking(move || {
            if !is_disallowed_reparse_path(&part_path).unwrap_or(true) {
                let _ = fs::remove_file(&part_path);
            }
        });
    } else if !is_disallowed_reparse_path(&part_path).unwrap_or(true) {
        let _ = fs::remove_file(&part_path);
    }
}

/// Drains `wire_rx` after sending `0x30 FileTransferCancel` until the host emits `Cancelled` or
/// `Failed` (proving it has closed its exclusive `share_mode(0)` `.vxd-resume-*.part` handle
/// before we launch a `force_fresh` retry on the same `resume_key`). Returns `false` if cancelled
/// by the user or if the transport closed.
async fn await_cancel_ack_before_fresh_retry(
    wire_rx: &mut mpsc::Receiver<FileTransferWireMessage>,
    cancel_rx: &mut watch::Receiver<bool>,
) -> bool {
    tokio::select! {
        biased;
        _ = wait_cancelled(cancel_rx) => false,
        res = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(msg) = wire_rx.recv().await {
                if let FileTransferWireMessage::Event(ev) = msg
                    && matches!(
                        ev.phase,
                        FileTransferPhase::Cancelled | FileTransferPhase::Failed
                    )
                {
                    return true;
                }
            }
            false
        }) => res.unwrap_or(true),
    }
}

async fn wait_cancelled(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            // Never falsely treat sender drop during teardown as explicit user cancel.
            std::future::pending::<()>().await;
        }
    }
}

struct LocalWalkFile {
    local_path: PathBuf,
    relative_path: String,
}

struct LocalFolderWalk {
    root_name: String,
    files: Vec<LocalWalkFile>,
    empty_dirs: Vec<String>,
    total_bytes: u64,
    truncated: bool,
}

fn walk_local_folder_for_upload(
    source_dir: &Path,
    max_file_bytes: u64,
) -> Result<LocalFolderWalk, String> {
    if is_disallowed_reparse_path(source_dir)? {
        return Err("Refusing to upload a symlink, NTFS junction, or disallowed reparse folder.".into());
    }
    let meta = fs::symlink_metadata(source_dir)
        .map_err(|e| format!("Failed reading folder metadata: {e}"))?;
    if !meta.is_dir() {
        return Err("Selected path is not a folder.".into());
    }
    let raw_root_name = source_dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Selected folder has no valid name (cannot upload drive root).".to_string())?;
    let root_name = validate_strict_windows_segment(raw_root_name)?;
    if is_reserved_transfer_temp_segment(&root_name) {
        return Err("Reserved temporary folder prefix cannot be uploaded.".into());
    }

    let mut files: Vec<LocalWalkFile> = Vec::new();
    let mut empty_dirs: Vec<String> = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut truncated = false;
    let mut visited_dirs: usize = 0;
    let mut stack: Vec<(PathBuf, Vec<String>)> = vec![(source_dir.to_path_buf(), vec![root_name.clone()])];

    'walk: while let Some((dir_path, rel_segs)) = stack.pop() {
        if visited_dirs >= MAX_LOCAL_WALK_DIRS {
            truncated = true;
            break 'walk;
        }
        visited_dirs += 1;
        let Ok(read_dir) = fs::read_dir(&dir_path) else {
            continue;
        };
        let mut children: Vec<(String, PathBuf, fs::Metadata)> = Vec::new();
        for entry in read_dir.flatten() {
            let raw_name = entry.file_name().to_string_lossy().to_string();
            if is_reserved_transfer_temp_segment(&raw_name) {
                continue;
            }
            let Ok(clean) = validate_strict_windows_segment(&raw_name) else {
                continue;
            };
            let child_path = entry.path();
            if is_disallowed_reparse_path(&child_path).unwrap_or(true) {
                continue;
            }
            let Ok(cmeta) = fs::symlink_metadata(&child_path) else {
                continue;
            };
            children.push((clean, child_path, cmeta));
        }
        children.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(&b.0)));

        if children.is_empty() {
            if empty_dirs.len() < MAX_WALK_FOLDER_FILES {
                empty_dirs.push(rel_segs.join("/"));
            } else {
                truncated = true;
            }
            continue;
        }

        let mut subdirs: Vec<(PathBuf, Vec<String>)> = Vec::new();
        for (name, child_path, cmeta) in children {
            let mut next_segs = rel_segs.clone();
            next_segs.push(name);
            if next_segs.len() > MAX_RELATIVE_PATH_DEPTH {
                truncated = true;
                continue;
            }
            if cmeta.is_dir() {
                subdirs.push((child_path, next_segs));
            } else if cmeta.is_file() {
                let sz = cmeta.len();
                if sz > max_file_bytes {
                    truncated = true;
                    continue;
                }
                if files.len() >= MAX_WALK_FOLDER_FILES
                    || total_bytes.saturating_add(sz) > MAX_WALK_FOLDER_TOTAL_BYTES
                {
                    truncated = true;
                    break 'walk;
                }
                let joined = next_segs.join("/");
                if sanitize_native_relative_path(&joined).is_err() {
                    continue;
                }
                total_bytes = total_bytes.saturating_add(sz);
                files.push(LocalWalkFile {
                    local_path: child_path,
                    relative_path: joined,
                });
            }
        }
        for sd in subdirs.into_iter().rev() {
            stack.push(sd);
        }
    }

    Ok(LocalFolderWalk {
        root_name,
        files,
        empty_dirs,
        total_bytes,
        truncated,
    })
}

fn join_windows_browse_path(parent: &str, child: &str) -> String {
    if parent.ends_with('\\') {
        format!("{parent}{child}")
    } else {
        format!("{parent}\\{child}")
    }
}

fn strip_leading_folder_segment(rel: &str, expected_root: &str) -> Option<String> {
    let segs = sanitize_native_relative_path(rel).ok()?;
    if segs.first().map(String::as_str) != Some(expected_root) {
        return None;
    }
    if segs.len() <= 1 {
        Some(String::new())
    } else {
        Some(segs[1..].join("/"))
    }
}

fn create_collision_safe_dir(parent_dir: &Path, clean_name: &str) -> Result<PathBuf, String> {
    let valid_name = validate_strict_windows_segment(clean_name)?;
    ensure_safe_download_dir(parent_dir)?;
    let canon_parent = fs::canonicalize(parent_dir)
        .map_err(|e| format!("Failed resolving download folder parent: {e}"))?;
    for idx in 0..=9999u32 {
        let candidate_name = if idx == 0 {
            valid_name.clone()
        } else {
            format!("{valid_name} ({idx})")
        };
        let candidate = canon_parent.join(&candidate_name);
        if candidate.parent() != Some(canon_parent.as_path()) {
            return Err("Resolved folder path escaped downloads directory.".into());
        }
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(parent_dir.join(&candidate_name)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Failed creating local folder: {e}")),
        }
    }
    Err("Too many folders with the same name in downloads directory.".into())
}

fn create_relative_subdirs_safe(root_dir: &Path, rel_dir: &str) -> Result<PathBuf, String> {
    let segs = sanitize_native_relative_path(rel_dir)?;
    validate_dir_chain_no_disallowed_reparse(root_dir)?;
    let mut cur = fs::canonicalize(root_dir)
        .map_err(|e| format!("Failed resolving local folder root: {e}"))?;
    for seg in segs {
        cur.push(&seg);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if is_disallowed_reparse_path(&cur)? || !meta.is_dir() {
                    return Err("Destination subdirectory exists as a symlink or file.".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                match fs::create_dir(&cur) {
                    Ok(()) => {}
                    Err(ce) if ce.kind() == std::io::ErrorKind::AlreadyExists => {
                        let meta = fs::symlink_metadata(&cur)
                            .map_err(|me| format!("Failed verifying subdirectory: {me}"))?;
                        if is_disallowed_reparse_path(&cur)? || !meta.is_dir() {
                            return Err("Destination subdirectory exists as a symlink or file.".into());
                        }
                    }
                    Err(ce) => return Err(format!("Failed creating local subdirectory: {ce}")),
                }
            }
            Err(e) => return Err(format!("Failed inspecting subdirectory: {e}")),
        }
    }
    Ok(cur)
}

fn commit_part_file_to_relative_path(
    part_path: &Path,
    root_dir: &Path,
    rel_path: &str,
) -> Result<PathBuf, String> {
    let segs = sanitize_native_relative_path(rel_path)?;
    let (leaf, parent_segs) = segs
        .split_last()
        .ok_or_else(|| "Empty relative path.".to_string())?;
    let target_parent = if parent_segs.is_empty() {
        ensure_safe_download_dir(root_dir)?;
        fs::canonicalize(root_dir)
            .map_err(|e| format!("Failed resolving download directory: {e}"))?
    } else {
        create_relative_subdirs_safe(root_dir, &parent_segs.join("/"))?
    };
    let target = target_parent.join(leaf);
    if target.parent() != Some(target_parent.as_path()) {
        return Err("Resolved file path escaped destination directory.".into());
    }
    let mut display_parent = root_dir.to_path_buf();
    for s in parent_segs {
        display_parent.push(s);
    }
    let display_path = display_parent.join(leaf);
    if fs::symlink_metadata(&target).is_ok() {
        return commit_part_file_collision_safe(part_path, &display_parent, leaf);
    }
    let mut last_err = None;
    for attempt in 0..4 {
        match move_file_no_replace(part_path, &target) {
            Ok(()) => return Ok(display_path),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                return commit_part_file_collision_safe(part_path, &display_parent, leaf);
            }
            Err(err) if err.raw_os_error() == Some(32) && attempt < 3 => {
                std::thread::sleep(Duration::from_millis(25));
                last_err = Some(err);
            }
            Err(err) => {
                last_err = Some(err);
                break;
            }
        }
    }
    Err(format!(
        "Failed committing downloaded file: {}",
        last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "unknown error".into())
    ))
}

fn verify_opened_part_file_exact(
    file: &fs::File,
    canon_dest: &Path,
    part_path: &Path,
) -> Result<(), String> {
    let final_path = validate_opened_regular_file_under_base_dir(file, canon_dest)?;
    #[cfg(target_os = "windows")]
    {
        let expected_parent = canon_dest.to_string_lossy().to_lowercase();
        let expected_parent = expected_parent.trim_end_matches('\\');
        let actual_parent = final_path
            .parent()
            .map(|p| p.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let actual_parent = actual_parent.trim_end_matches('\\');
        if actual_parent != expected_parent {
            return Err("Opened resume staging file resolved outside destination directory.".into());
        }
        let expected_name = part_path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let actual_name = final_path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if expected_name.is_empty() || actual_name != expected_name {
            return Err(
                "Opened resume staging file resolved to a different filename (possible symlink swap)."
                    .into(),
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (final_path, part_path);
    }
    Ok(())
}

fn probe_and_lock_local_resume_part(
    dest_dir: &Path,
    part_path: &Path,
    cancel_rx: &watch::Receiver<bool>,
) -> Result<(u64, Option<String>, Sha256, Option<fs::File>), String> {
    use std::io::Read as _;
    ensure_safe_download_dir(dest_dir)?;
    let canon_dest = fs::canonicalize(dest_dir)
        .map_err(|e| format!("Failed resolving downloads directory: {e}"))?;
    let meta = match fs::symlink_metadata(part_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((0, None, Sha256::new(), None));
        }
        Err(e) => return Err(format!("Failed inspecting local resume file: {e}")),
    };
    if is_disallowed_reparse_path(part_path)? || !meta.is_file() {
        return Err("Local resume staging path is a symlink or non-file.".into());
    }
    // Open ONCE with exclusive write lock (`share_mode(0)` + `FILE_FLAG_OPEN_REPARSE_POINT` on
    // Windows) and exact handle-level path/filename verification, then keep this exact handle open
    // across `FileTransferBegin -> Accepted` so external deletion/symlink swaps can never cause
    // silent zero-fill corruption or intra-directory file truncation.
    let mut opts = fs::OpenOptions::new();
    opts.read(true).write(true);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        opts.share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = opts
        .open(part_path)
        .map_err(|e| format!("Failed opening local resume file: {e}"))?;
    verify_opened_part_file_exact(&file, &canon_dest, part_path)?;
    let actual_len = file
        .metadata()
        .map_err(|e| format!("Failed reading locked resume file metadata: {e}"))?
        .len();
    let aligned = align_resume_offset(actual_len.min(MAX_CHUNKED_FILE_BYTES));
    if aligned == 0 {
        return Ok((0, None, Sha256::new(), Some(file)));
    }
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; FILE_CHUNK_SIZE];
    let mut remaining = aligned;
    while remaining > 0 {
        if *cancel_rx.borrow() {
            return Err("Cancelled by user.".into());
        }
        let want = remaining.min(FILE_CHUNK_SIZE as u64) as usize;
        let n = file
            .read(&mut buf[..want])
            .map_err(|e| format!("Failed reading local resume file: {e}"))?;
        if n == 0 {
            return Ok((0, None, Sha256::new(), Some(file)));
        }
        hasher.update(&buf[..n]);
        remaining -= n as u64;
    }
    let prefix_hex = hex_encode(&hasher.clone().finalize());
    Ok((aligned, Some(prefix_hex), hasher, Some(file)))
}

fn prepare_local_resume_part_write(
    dest_dir: &Path,
    part_path: &Path,
    existing_locked: Option<fs::File>,
    start_offset: u64,
    is_resumable: bool,
) -> Result<fs::File, String> {
    use std::io::{Seek as _, SeekFrom};
    let mut file = if let Some(f) = existing_locked {
        f
    } else {
        ensure_safe_download_dir(dest_dir)?;
        let canon_dest = fs::canonicalize(dest_dir)
            .map_err(|e| format!("Failed resolving downloads directory: {e}"))?;
        if fs::symlink_metadata(part_path).is_ok()
            && is_disallowed_reparse_path(part_path)?
        {
            return Err(
                "Refusing to open symlink or NTFS junction as download staging file.".into(),
            );
        }
        let mut opts = fs::OpenOptions::new();
        opts.write(true);
        if is_resumable {
            // Never pass `truncate(true)` before exact handle-level reparse/filename validation!
            opts.create(true);
        } else {
            opts.create_new(true);
        }
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            opts.share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let f = opts
            .open(part_path)
            .map_err(|e| format!("Failed opening download staging file: {e}"))?;
        verify_opened_part_file_exact(&f, &canon_dest, part_path)?;
        f
    };
    if is_resumable {
        if start_offset > 0 {
            let cur_len = file
                .metadata()
                .map_err(|e| format!("Failed verifying download staging length: {e}"))?
                .len();
            if cur_len < start_offset {
                return Err("Local resume staging file shrank before download resume.".into());
            }
        }
        file.set_len(start_offset)
            .map_err(|e| format!("Failed sizing download staging file: {e}"))?;
        file.seek(SeekFrom::Start(start_offset))
            .map_err(|e| format!("Failed seeking download staging file: {e}"))?;
    }
    Ok(file)
}

/// RAII guard ensuring an active chunked transfer slot in `DesktopSession::transfer_cancels` is
/// always released on every normal return, early error return, cancellation, or task panic.
struct TransferCancelGuard {
    session: Arc<DesktopSession>,
    ui_transfer_id: u64,
    wire_transfer_id: u64,
}

impl Drop for TransferCancelGuard {
    fn drop(&mut self) {
        if let Ok(mut cancels) = self.session.transfer_cancels.lock()
            && cancels
                .get(&self.ui_transfer_id)
                .is_some_and(|(wid, _)| *wid == self.wire_transfer_id)
        {
            cancels.remove(&self.ui_transfer_id);
        }
        self.session.transfer_slot_notify.notify_waiters();
    }
}

struct BatchCancelGuard {
    session: Arc<DesktopSession>,
    batch_id: String,
}

impl Drop for BatchCancelGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.session.batch_cancels.lock() {
            map.remove(&self.batch_id);
        }
    }
}

struct TempPartFileGuard {
    path: Option<PathBuf>,
}

impl TempPartFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for TempPartFileGuard {
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            remove_part_file_async(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_clipboard_hash_normalizes_crlf_and_cr_line_endings() {
        let crlf = DesktopSession::secret_clipboard_hash("line1\r\nline2\rline3");
        let lf = DesktopSession::secret_clipboard_hash("line1\nline2\nline3");
        assert_eq!(crlf, lf);
        assert_ne!(
            lf,
            DesktopSession::secret_clipboard_hash("line1\nline2\ndifferent")
        );
    }

    #[test]
    fn walk_local_folder_skips_ntfs_junctions_and_reserved_temp_files() {
        let base = std::env::temp_dir().join(format!(
            "versyxdesk-local-walk-junc-{}",
            random_hex(6)
        ));
        let root = base.join("UploadRoot");
        let secret = base.join("OutsideSecret");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir_all(&secret).unwrap();
        fs::write(root.join("good.txt"), b"ok").unwrap();
        fs::write(root.join("sub").join("nested.txt"), b"nested").unwrap();
        fs::write(root.join(".vxd-part-123.tmp"), b"temp").unwrap();
        fs::write(
            root.join(format!("{RESUME_PART_FILE_PREFIX}0123456789abcdef0123456789abcdef{RESUME_PART_FILE_SUFFIX}")),
            b"resume",
        )
        .unwrap();
        fs::write(secret.join("secret.txt"), b"do-not-upload").unwrap();

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let junc = root.join("evil_junction");
            let status = std::process::Command::new("cmd.exe")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &junc.to_string_lossy(),
                    &secret.to_string_lossy(),
                ])
                .creation_flags(0x0800_0000)
                .status()
                .expect("create NTFS junction");
            assert!(status.success(), "mklink /J must succeed");
        }

        let walk = walk_local_folder_for_upload(&root, MAX_CHUNKED_FILE_BYTES).unwrap();
        let rels: Vec<String> = walk.files.into_iter().map(|f| f.relative_path).collect();
        assert_eq!(rels, vec!["UploadRoot/good.txt", "UploadRoot/sub/nested.txt"]);

        let reserved_root = base.join(".VXD-PART-UPLOAD");
        fs::create_dir_all(&reserved_root).unwrap();
        assert!(
            walk_local_folder_for_upload(&reserved_root, MAX_CHUNKED_FILE_BYTES).is_err(),
            "reserved staging prefix folder root must be rejected upfront"
        );

        #[cfg(target_os = "windows")]
        {
            let _ = fs::remove_dir(root.join("evil_junction"));
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn direct_rdp_shared_drive_copy_activity_and_mcp_isolation() {
        let base = std::env::temp_dir().join(format!(
            "versyxdesk-rdp-sess-share-{}",
            random_hex(6)
        ));
        let shared = base.join("shared");
        let src_dir = base.join("src");
        fs::create_dir_all(&shared).unwrap();
        fs::create_dir_all(&src_dir).unwrap();
        let src_file = src_dir.join("notes.txt");
        fs::write(&src_file, b"hello-rdp-shared-drive").unwrap();

        let host: HostConfig = serde_json::from_value(serde_json::json!({
            "id": format!("rdp-test-{}", random_hex(4)),
            "name": "RDP Share Test",
            "protocol": "rdp",
            "hostname": "192.0.2.42",
            "port": 3389,
            "username": "demo",
            "width": 1280,
            "height": 720,
            "ignoreCert": false,
            "enableAudio": false,
            "rdpDriveRedirection": true,
            "rdpSharedDir": shared.to_string_lossy().to_string(),
            "rdpDriveReadOnly": true,
            "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-01T00:00:00Z"
        }))
        .expect("valid RDP HostConfig");
        let sess = DesktopSession::new(host, Some(1280), Some(720));
        // Cancel initial remote connection attempt to RFC-5737 test IP immediately.
        sess.cancel_auto_reconnect();

        // Fail closed when RDP drive redirection is not active yet.
        assert!(
            sess.copy_file_to_rdp_shared_drive(src_file.clone())
                .await
                .is_err()
        );

        // Simulate active connected Direct RDP session with Drive Redirection enabled.
        {
            let mut st = sess.state.lock().unwrap();
            st.connected = true;
            st.rdp_drive_enabled = true;
            st.rdp_drive_read_only = true;
            st.rdp_shared_dir = Some(shared.to_string_lossy().to_string());
        }

        // 1. Human upload routes straight into RDP Shared Drive with collision-safe naming.
        let out1 = sess
            .upload_file_from_path_to_dir(src_file.clone(), None)
            .await
            .expect("first RDP shared-drive copy");
        let UploadPathOutcome::Legacy(info1) = out1 else {
            panic!("expected Legacy outcome for RDP shared-drive copy");
        };
        assert_eq!(info1.name, "notes.txt");
        assert!(
            !info1.path.starts_with(r"\\?\"),
            "display path must not leak verbatim Windows \\\\?\\ prefix"
        );
        assert_eq!(
            info1.remote_path.as_deref(),
            Some(r"\\tsclient\VersyxDesk\notes.txt")
        );
        assert_eq!(fs::read(shared.join("notes.txt")).unwrap(), b"hello-rdp-shared-drive");

        let info2 = sess
            .copy_file_to_rdp_shared_drive(src_file.clone())
            .await
            .expect("second collision-safe copy");
        assert_eq!(info2.name, "notes (1).txt");
        assert_eq!(
            info2.remote_path.as_deref(),
            Some(r"\\tsclient\VersyxDesk\notes (1).txt")
        );

        // 2. Activity ring captures local copies, bumps monotonic revision, and enforces cap.
        assert_eq!(sess.rdp_drive_activity().len(), 2);
        let rev_after_copies = sess.rdp_drive_activity_revision();
        assert_eq!(rev_after_copies, 2);
        {
            let mut st = sess.state.lock().unwrap();
            for i in 0..80u64 {
                sess.push_rdp_drive_activity(
                    &mut st,
                    RdpDriveActivityEntry {
                        action: "read".into(),
                        path: format!("\\file-{i}.bin"),
                        bytes: i,
                        timestamp_ms: i as i64,
                    },
                );
            }
        }
        assert_eq!(sess.rdp_drive_activity_revision(), rev_after_copies + 80);
        let act = sess.rdp_drive_activity();
        assert_eq!(act.len(), MAX_RDP_DRIVE_ACTIVITY);
        assert_eq!(act.last().unwrap().path, "\\file-79.bin");

        // 3. `save_transferred_file_async` (used by MCP `desktop_files`) MUST stay isolated in
        // session transfers dir, NEVER touch or leak `rdp_shared_dir`, and NEVER inherit
        // `\\tsclient\VersyxDesk\...` remote_path for same-named files in `list_transferred_files`!
        let mcp_info = sess
            .save_transferred_file_async("notes.txt", b"isolated".to_vec())
            .await
            .expect("isolated staging write");
        assert_eq!(
            fs::read(shared.join("notes.txt")).unwrap(),
            b"hello-rdp-shared-drive",
            "MCP/staging writes must NEVER overwrite user's RDP Shared Drive folder!"
        );
        assert!(
            !mcp_info
                .path
                .to_ascii_lowercase()
                .contains(&shared.to_string_lossy().to_ascii_lowercase()),
            "MCP/staging response must NEVER leak rdp_shared_dir path!"
        );
        let listed = sess.list_transferred_files();
        let mcp_listed = listed
            .iter()
            .find(|f| f.name == "notes.txt")
            .expect("listed isolated staging file");
        assert_eq!(
            mcp_listed.remote_path, None,
            "RDP Shared Drive copy must not pollute st.remote_file_paths for isolated staging files!"
        );

        let rev_before_dispose = sess.rdp_drive_activity_revision();
        sess.dispose();
        assert!(sess.rdp_drive_activity().is_empty());
        assert!(sess.rdp_drive_activity_revision() > rev_before_dispose);
        assert!(!sess.set_rdp_monitor_layout(RdpMonitorLayoutPreset::Dual1080p));
        let _ = fs::remove_dir_all(&base);
    }

    fn make_test_transfer(
        transfer_id: u64,
        direction: FileTransferDirection,
        status: FileTransferState,
        batch_id: Option<&str>,
        batch_files_done: u32,
        batch_files_total: u32,
    ) -> FileTransferProgressInfo {
        FileTransferProgressInfo {
            transfer_id,
            direction,
            filename: format!("file-{transfer_id}.bin"),
            bytes_transferred: if status == FileTransferState::Completed {
                1024
            } else {
                256
            },
            total_bytes: 1024,
            speed_bytes_per_sec: 0,
            status,
            local_path: (direction == FileTransferDirection::Download)
                .then(|| format!("C:\\Downloads\\VersyxDesk\\file-{transfer_id}.bin")),
            remote_path: (direction == FileTransferDirection::Upload)
                .then(|| format!("C:\\Users\\Demo\\Desktop\\VersyxDesk Transfers\\file-{transfer_id}.bin")),
            sha256: None,
            error: match status {
                FileTransferState::Cancelled => Some("Cancelled by user.".into()),
                FileTransferState::Failed => Some("Disk full".into()),
                _ => None,
            },
            relative_path: None,
            remote_dir: None,
            batch_id: batch_id.map(str::to_string),
            batch_label: batch_id.map(|_| "Project".to_string()),
            batch_files_done,
            batch_files_total,
            resumed_from_bytes: 0,
            can_resume: status == FileTransferState::Paused,
            updated_at_ms: 1_700_000_000_000 + transfer_id as i64,
        }
    }

    fn make_test_sandbox_session(id: &str) -> Arc<DesktopSession> {
        let host: HostConfig = serde_json::from_value(serde_json::json!({
            "id": id,
            "name": "Transfer Test Host",
            "protocol": "sandbox",
            "hostname": "127.0.0.1",
            "port": 0,
            "width": 640,
            "height": 360,
            "ignoreCert": false,
            "enableAudio": false,
            "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-01T00:00:00Z"
        }))
        .expect("valid Sandbox HostConfig");
        DesktopSession::new(host, Some(640), Some(360))
    }

    #[tokio::test]
    async fn dismiss_and_clear_finished_transfers_preserve_active_paused_and_batch_progress() {
        let sess = make_test_sandbox_session("test-xfer-dismiss");
        let mut rx = sess.subscribe_events();

        // Seed all 6 states plus a 2-file folder batch where file 10 completed and file 11 is active.
        sess.upsert_transfer_progress(
            make_test_transfer(1, FileTransferDirection::Upload, FileTransferState::Pending, None, 0, 0),
            false,
        );
        sess.upsert_transfer_progress(
            make_test_transfer(2, FileTransferDirection::Download, FileTransferState::InProgress, None, 0, 0),
            false,
        );
        sess.upsert_transfer_progress(
            make_test_transfer(3, FileTransferDirection::Upload, FileTransferState::Paused, None, 0, 0),
            false,
        );
        sess.upsert_transfer_progress(
            make_test_transfer(4, FileTransferDirection::Upload, FileTransferState::Completed, None, 0, 0),
            false,
        );
        sess.upsert_transfer_progress(
            make_test_transfer(5, FileTransferDirection::Download, FileTransferState::Completed, None, 0, 0),
            false,
        );
        sess.upsert_transfer_progress(
            make_test_transfer(6, FileTransferDirection::Upload, FileTransferState::Cancelled, None, 0, 0),
            false,
        );
        sess.upsert_transfer_progress(
            make_test_transfer(7, FileTransferDirection::Download, FileTransferState::Failed, None, 0, 0),
            false,
        );
        // Folder batch: active sibling starts at done=0, then sibling #10 completes with done=1.
        sess.upsert_transfer_progress(
            make_test_transfer(11, FileTransferDirection::Upload, FileTransferState::InProgress, Some("batch-a"), 0, 3),
            false,
        );
        sess.upsert_transfer_progress(
            make_test_transfer(10, FileTransferDirection::Upload, FileTransferState::Completed, Some("batch-a"), 1, 3),
            false,
        );

        // Active / paused transfers MUST refuse dismissal.
        for active_id in [1, 2, 3, 11] {
            assert_eq!(
                sess.dismiss_transfer(active_id),
                DismissTransferResult::NotTerminal,
                "active/paused transfer {active_id} must not be dismissible"
            );
        }
        assert_eq!(sess.dismiss_transfer(9999), DismissTransferResult::NotFound);
        assert!(rx.try_recv().is_err(), "rejected dismissals must not emit events");

        // Individual dismissal removes a completed upload and broadcasts exact ID.
        assert_eq!(sess.dismiss_transfer(10), DismissTransferResult::Dismissed);
        match rx.try_recv().expect("expected FileTransfersCleared") {
            SessionStreamEvent::FileTransfersCleared { transfer_ids } => {
                assert_eq!(transfer_ids, vec![10]);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        // Remaining active sibling in batch-a keeps propagated monotonic `batch_files_done == 1`
        // even if its in-flight upload task emits a subsequent progress update carrying stale `0`.
        let sibling = sess
            .list_transfers()
            .into_iter()
            .find(|t| t.transfer_id == 11)
            .expect("active batch sibling remains");
        assert_eq!(sibling.batch_files_done, 1);

        sess.upsert_transfer_progress(
            make_test_transfer(11, FileTransferDirection::Upload, FileTransferState::InProgress, Some("batch-a"), 0, 3),
            true,
        );
        match rx.try_recv().expect("expected propagated FileTransferProgress") {
            SessionStreamEvent::FileTransferProgress { transfer } => {
                assert_eq!(transfer.transfer_id, 11);
                assert_eq!(transfer.batch_files_done, 1);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        let sibling_after = sess
            .list_transfers()
            .into_iter()
            .find(|t| t.transfer_id == 11)
            .expect("active batch sibling remains");
        assert_eq!(sibling_after.batch_files_done, 1);

        // Verify JSON wire schema for `FileTransfersCleared`.
        let wire_json = serde_json::to_value(SessionStreamEvent::FileTransfersCleared {
            transfer_ids: vec![1, 2],
        })
        .expect("serialize FileTransfersCleared");
        assert_eq!(wire_json["type"], "file_transfers_cleared");
        assert_eq!(wire_json["transferIds"], serde_json::json!([1, 2]));

        // Individual dismissal works on Completed download, Cancelled, and Failed too.
        assert_eq!(sess.dismiss_transfer(6), DismissTransferResult::Dismissed);
        match rx.try_recv().expect("expected FileTransfersCleared") {
            SessionStreamEvent::FileTransfersCleared { transfer_ids } => {
                assert_eq!(transfer_ids, vec![6]);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // Batch clear removes remaining terminal rows (4, 5, 7) and preserves active/paused (1, 2, 3, 11).
        let cleared = sess.clear_finished_transfers();
        assert_eq!(cleared, 3);
        match rx.try_recv().expect("expected batch FileTransfersCleared") {
            SessionStreamEvent::FileTransfersCleared { mut transfer_ids } => {
                transfer_ids.sort_unstable();
                assert_eq!(transfer_ids, vec![4, 5, 7]);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        let remaining_ids: Vec<u64> = {
            let mut ids: Vec<u64> = sess.list_transfers().into_iter().map(|t| t.transfer_id).collect();
            ids.sort_unstable();
            ids
        };
        assert_eq!(remaining_ids, vec![1, 2, 3, 11]);

        // Clearing when nothing terminal remains returns 0 and emits no event.
        assert_eq!(sess.clear_finished_transfers(), 0);
        assert!(rx.try_recv().is_err());

        sess.dispose();
    }

    #[tokio::test]
    async fn completed_upload_auto_clears_only_completed_uploads_without_duplicate_events() {
        let sess = make_test_sandbox_session("test-xfer-autoclear");
        let mut rx = sess.subscribe_events();

        sess.upsert_transfer_progress(
            make_test_transfer(100, FileTransferDirection::Upload, FileTransferState::Completed, None, 0, 0),
            false,
        );
        sess.upsert_transfer_progress(
            make_test_transfer(101, FileTransferDirection::Upload, FileTransferState::Completed, None, 0, 0),
            false,
        );
        sess.upsert_transfer_progress(
            make_test_transfer(102, FileTransferDirection::Download, FileTransferState::Completed, None, 0, 0),
            false,
        );
        sess.upsert_transfer_progress(
            make_test_transfer(103, FileTransferDirection::Upload, FileTransferState::Failed, None, 0, 0),
            false,
        );
        sess.upsert_transfer_progress(
            make_test_transfer(104, FileTransferDirection::Upload, FileTransferState::Cancelled, None, 0, 0),
            false,
        );

        let short_delay = Duration::from_millis(35);
        sess.schedule_completed_upload_auto_clear(100, short_delay);
        sess.schedule_completed_upload_auto_clear(101, short_delay);
        // Even if invoked against non-upload-completed IDs, guard must never remove them.
        sess.schedule_completed_upload_auto_clear(102, short_delay);
        sess.schedule_completed_upload_auto_clear(103, short_delay);
        sess.schedule_completed_upload_auto_clear(104, short_delay);

        // Manually dismiss #101 before the timer fires — timer must become a no-op.
        assert_eq!(sess.dismiss_transfer(101), DismissTransferResult::Dismissed);
        match rx.try_recv().expect("manual dismiss event") {
            SessionStreamEvent::FileTransfersCleared { transfer_ids } => {
                assert_eq!(transfer_ids, vec![101]);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // Wait for #100's auto-clear event.
        let ev = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("auto-clear timed out")
            .expect("broadcast recv");
        match ev {
            SessionStreamEvent::FileTransfersCleared { transfer_ids } => {
                assert_eq!(transfer_ids, vec![100]);
            }
            other => panic!("unexpected auto-clear event: {other:?}"),
        }

        // Give any other timers a moment to finish and ensure no extra events or removals occur.
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(rx.try_recv().is_err(), "no duplicate or non-upload auto-clear events");

        let mut remaining: Vec<u64> = sess.list_transfers().into_iter().map(|t| t.transfer_id).collect();
        remaining.sort_unstable();
        assert_eq!(
            remaining,
            vec![102, 103, 104],
            "completed download (102), failed (103), and cancelled (104) must remain until manually dismissed"
        );

        sess.dispose();
    }
}
