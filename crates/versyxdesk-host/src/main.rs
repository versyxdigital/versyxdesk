#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod annotations;
mod assets;
mod audio;
mod audit;
mod capture;
mod clipboard;
mod curtain;
mod d3d11_video;
mod desktop_switch;
mod discovery;
mod display;
mod file_browser;
mod gamepad;
mod hdr_gpu;
mod input;
mod ipc;
mod service;
mod shell;
mod telemetry;
mod tray;
mod ui;
mod ui_automation;
mod update_ui;
mod video_encode;

use crate::audit::{
    AUDIT_HISTORY_FILENAME, AuditLog, SessionAuditEntry, SessionAuditOutcome,
};
use crate::capture::{
    CaptureError, DesktopCapturer, EnumeratedMonitor, enumerate_monitors, polish_max_wire_bytes,
    small_dirty_max_wire_bytes,
};
use crate::clipboard::{HostClipboardChange, HostClipboardSync};
use crate::desktop_switch::{
    ActiveUserImpersonationGuard, InputDesktopTracker, is_input_desktop_secure,
    is_running_as_system, lock_active_console_workstation, resolve_active_user_transfers_dir,
    restart_host_workstation, restrict_service_data_dir, suspend_host_workstation,
};
use crate::input::{InputThreadHandle, enable_per_monitor_dpi_awareness};
use crate::ui_automation::UiAutomationHandle;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore, broadcast, mpsc, oneshot, watch};
use tokio_rustls::TlsAcceptor;
use versyxdesk_core::desktop::audio::{AUDIO_CHANNELS, AUDIO_SAMPLE_RATE};
use versyxdesk_core::desktop::canvas::{RgbaCanvas, TextAlign};
use versyxdesk_core::desktop::native_proto::{
    AnnotationStatusPayload, AudioStatusPayload, AuthPendingPayload, AuthResultPayload, ClientAuthPayload, DISPLAY_MODE_CONFIRM_TIMEOUT_SECS,
    DisconnectNoticePayload, DisplayModeErrorCode, DisplayModeOp, DisplayModeRequestPayload,
    DisplayModeResponsePayload, FILE_CHUNK_SIZE, FileBrowserOp, FileBrowserRequestPayload,
    FileBrowserResponsePayload, FileChunkPayload, FileListRequestPayload,
    FileListResponsePayload, FileTransferAckPayload, FileTransferBeginPayload,
    FileTransferCancelPayload, FileTransferDirection, FileTransferEventPayload, FileTransferPhase,
    GamepadStatusPayload, HeadlessDisplayStatus, HostTelemetryPayload, HostUpdatePhase,
    HostUpdateRequestPayload,
    HostUpdateStatusPayload, IncrementalSha256, KNOCK_APPROVAL_TIMEOUT_SECS,
    MAX_CHUNKED_FILE_BYTES, MAX_CONCURRENT_FILE_TRANSFERS, MAX_FILE_CHUNK_BYTES,
    MAX_PREAUTH_PACKET_BYTES, MAX_REMOTE_FILE_LIST_ENTRIES, MAX_SUPPORT_CHAT_HISTORY,
    MAX_SUPPORT_CHAT_TEXT_CHARS, MonitorsChangedPayload, NATIVE_DEFAULT_PORT,
    NATIVE_PROTOCOL_VERSION, NativeAudioFrame, NativeClipboardImage, NativeFrameUpdate,
    NativeMessage, NativeVideoFrame, PowerActionKind, PowerActionRequestPayload,
    PowerActionResultPayload, PrivacyCurtainRequestPayload, PrivacyCurtainStatusPayload,
    RESUME_PART_FILE_PREFIX, RESUME_PART_FILE_SUFFIX, RemoteFileEntry, ServerHelloPayload,
    ShellControlPayload, ShellEventPayload, StandardCursorKind,
    SupportChatEventPayload, SupportChatMessagePayload, SupportChatSender, TileEncodeScratch,
    TokenPermissions, TokenRole, VideoCodecConfigPayload, WindowControlAction,
    WindowControlRequestPayload, WindowControlResponsePayload, align_resume_offset,
    build_server_tls_config, build_standard_cursor_update, cert_sha256_bytes,
    cleanup_stale_files_with_affix, cleanup_stale_part_files, compute_server_auth_hmac,
    constant_time_hex_eq, encode_dirty_tile_from_bgra_with_scratch, encode_dirty_tile_from_rgba,
    is_disallowed_reparse_path, is_reserved_transfer_temp_name, load_or_generate_host_cert,
    read_native_message_or_eof,
    read_native_message_with_limit, resume_part_filename, sanitize_native_filename,
    sanitize_native_relative_path, sanitize_support_chat_text,
    validate_dir_chain_no_disallowed_reparse, validate_opened_regular_file_in_dir,
    validate_opened_regular_file_under_base_dir, verify_client_auth_hmac, write_native_message,
};
use versyxdesk_core::desktop::quic_transport::{
    AudioDatagramSendResult, Connection as QuicConnection, ConnectionError as QuicConnectionError,
    Endpoint as QuicEndpoint, QUIC_ERR_AUTH_FAILED, QUIC_ERR_DISALLOWED_MESSAGE,
    QUIC_ERR_GRACEFUL_CLOSE, QUIC_ERR_INVALID_LANE, QUIC_ERR_PREAUTH_VIOLATION,
    QUIC_ERR_PROTOCOL_ERROR, QUIC_TAILSCALE_SAFE_MTU_UPPER_BOUND, QuicLaneId,
    RecvStream as QuicRecvStream, SendStream as QuicSendStream, VarInt as QuicVarInt,
    bind_quic_server_endpoint, build_quic_server_config_with_mtu_cap,
    host_outbound_lane_for_message, is_allowed_on_client_to_host_lane, is_tailscale_ip,
    read_lane_header, read_quic_connection_telemetry, try_send_audio_datagram, write_lane_header,
};
use versyxdesk_core::desktop::ui_tree::{UiTreeRequestPayload, UiTreeResponsePayload};
use versyxdesk_core::store::config::restrict_path_to_owner;
use versyxdesk_core::store::vault::{
    HOST_DPAPI_ENTROPY, dpapi_seal_string, dpapi_supported, dpapi_unseal_string, is_dpapi_sealed,
};
use versyxdesk_core::types::{ActiveTransportKind, MonitorInfo};
use versyxdesk_core::updater::{self, POST_UPDATE_WAIT_PID_FLAG, UpdateCheckOutcome, UpdateTarget};

const MAX_PREAUTH_CONCURRENT: usize = 16;
const MAX_AUTHENTICATED_CLIENTS: usize = 4;
const AUTH_MAX_FAILURES: u32 = 5;
const AUTH_FAILURE_WINDOW: Duration = Duration::from_secs(300);
const AUTH_LOCKOUT_DURATION: Duration = Duration::from_secs(60);
const CLIENT_READ_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LOG_FILE_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_SCOPED_TOKENS: usize = 16;
pub const OWNER_TOKEN_ID: &str = "owner";
const MAX_TOKEN_LABEL_CHARS: usize = 48;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedAccessToken {
    pub id: String,
    pub label: String,
    pub token: String,
    pub role: TokenRole,
    pub permissions: TokenPermissions,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_uses: Option<u32>,
    #[serde(default)]
    pub use_count: u32,
    #[serde(default)]
    pub revoked: bool,
}

impl ScopedAccessToken {
    pub fn is_expired_at(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.expires_at
            .as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .is_some_and(|exp| now >= exp.with_timezone(&chrono::Utc))
    }

    pub fn is_exhausted(&self) -> bool {
        self.max_uses.is_some_and(|max| self.use_count >= max)
    }

    pub fn is_active_at(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        !self.revoked && !self.token.is_empty() && !self.is_expired_at(now) && !self.is_exhausted()
    }
}

pub fn sanitize_token_label(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{061C}'
                        | '\u{200E}'
                        | '\u{200F}'
                        | '\u{2028}'
                        | '\u{2029}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        .take(MAX_TOKEN_LABEL_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn generate_scoped_token_id() -> String {
    let mut bytes = [0u8; 4];
    rand::rng().fill_bytes(&mut bytes);
    format!(
        "tok-{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3]
    )
}

pub fn mask_token_preview(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() <= 4 {
        return "VXD-••••".into();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("VXD-••••-{tail}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostAgentConfig {
    bind: String,
    port: u16,
    token: String,
    fps: u32,
    #[serde(default)]
    transfers_dir: Option<String>,
    #[serde(default = "default_true")]
    allow_audio: bool,
    #[serde(default = "default_true")]
    allow_telemetry: bool,
    #[serde(default = "default_true")]
    allow_ui_automation: bool,
    /// Opt-in policy permitting authenticated remote VersyxDesk clients to trigger pinned
    /// GitHub Release self-updates (`0x2A HostUpdateRequest`). Defaults to `false`.
    #[serde(default)]
    allow_remote_update: bool,
    /// Enables zero-idle-CPU LAN mDNS discovery (`_versyxdesk._tcp.local.`) on non-loopback binds.
    /// Defaults to `true` (never advertises tokens or monitors).
    #[serde(default = "default_true")]
    allow_discovery: bool,
    /// Opt-in policy permitting authenticated human operators to trigger Lock / Sleep / Restart
    /// (`0x31 PowerActionRequest`). Defaults to `false`.
    #[serde(default)]
    allow_power_actions: bool,
    /// Opt-in policy permitting authenticated human operators to dynamically adjust display
    /// resolution & DPI scaling (`0x32 DisplayModeRequest`). Defaults to `false`.
    #[serde(default)]
    allow_display_resize: bool,
    /// Opt-in policy permitting authenticated human operators to blank physical monitor(s) via
    /// `WDA_EXCLUDEFROMCAPTURE` Privacy Curtain Mode (`0x33 PrivacyCurtainRequest`). Defaults to `false`.
    #[serde(default)]
    allow_privacy_curtain: bool,
    /// Opt-in Attended "Knock to Connect" policy requiring local Approve/Deny after valid HMAC-SHA256
    /// (`0x41 AuthPending`). Defaults to `false`.
    #[serde(default)]
    require_approval_to_connect: bool,
    /// Policy governing Attended Support tools (click-through laser pointer, freehand annotations,
    /// and ephemeral Host ↔ Client chat). Defaults to `true` (always disabled for `AiAgent` tokens).
    #[serde(default = "default_true")]
    allow_attended_support: bool,
    /// Opt-in policy permitting Owner-authenticated human operators to open interactive ConPTY
    /// PowerShell/CMD terminals over the TLS 1.3 tunnel (`0x3B..0x3C`). Defaults to `false`.
    #[serde(default)]
    allow_remote_shell: bool,
    /// Opt-in policy permitting Owner-authenticated human operators to browse, create folders,
    /// rename, delete, and transfer files anywhere readable/writable by the interactive user
    /// (`0x3D FileBrowserRequest` + `remote_dir`). Defaults to `false`.
    #[serde(default)]
    allow_file_browser: bool,
    /// Opt-in policy permitting primary Owner-authenticated human operators to forward virtual
    /// Xbox 360 gamepad input (`0x3E GamepadEvent` / `0x4C GamepadStatus`) via ViGEmBus.
    /// Strictly human-only (zero MCP exposure). Defaults to `false`.
    #[serde(default)]
    allow_gamepad: bool,
    /// Enables optional QUIC (UDP + TLS 1.3, ALPN `versyxdesk-v2`) streaming on the same port
    /// alongside TCP. Defaults to `true` (falls back gracefully to TCP-only if UDP bind fails).
    #[serde(default = "default_true")]
    allow_quic: bool,
    /// Additional scoped & expiring guest access tokens (DPAPI-sealed on disk).
    #[serde(default)]
    scoped_tokens: Vec<ScopedAccessToken>,
    /// Display language preference persisted in `host.json` (`"system"` or BCP-47 tag).
    #[serde(
        default,
        deserialize_with = "versyxdesk_core::i18n::deserialize_language_preference_or_default"
    )]
    language: versyxdesk_core::i18n::LanguagePreference,
}

#[derive(Debug, Clone)]
pub struct HostLaunchContext {
    pub data_dir: PathBuf,
    pub is_post_update: bool,
    pub relaunch_args: Vec<OsString>,
}

struct CliArgs {
    bind: Option<String>,
    port: Option<u16>,
    token: Option<String>,
    fps: Option<u32>,
    monitor: u32,
    data_dir: Option<PathBuf>,
    transfers_dir: Option<PathBuf>,
    migrate_from: Option<PathBuf>,
    reset_token: bool,
    headless: bool,
    minimized: bool,
    no_audio: bool,
    no_telemetry: bool,
    no_ui_automation: bool,
    allow_remote_update: bool,
    no_remote_update: bool,
    allow_discovery: bool,
    no_discovery: bool,
    allow_power_actions: bool,
    no_power_actions: bool,
    allow_display_resize: bool,
    no_display_resize: bool,
    allow_privacy_curtain: bool,
    no_privacy_curtain: bool,
    require_approval: bool,
    no_require_approval: bool,
    allow_attended_support: bool,
    no_attended_support: bool,
    allow_remote_shell: bool,
    no_remote_shell: bool,
    allow_file_browser: bool,
    no_file_browser: bool,
    allow_gamepad: bool,
    no_gamepad: bool,
    allow_quic: bool,
    no_quic: bool,
    run_service: bool,
    session_worker: bool,
    install_service: bool,
    uninstall_service: bool,
    start_service: bool,
    stop_service: bool,
    service_status: bool,
    check_update: bool,
    update_service: bool,
    target_version: Option<String>,
    staged_path: Option<PathBuf>,
    expected_sha256: Option<String>,
    show_version: bool,
    show_licenses: bool,
    show_help: bool,
}

fn parse_cli_args_from<I, S>(iter: I) -> CliArgs
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut out = CliArgs {
        bind: None,
        port: None,
        token: None,
        fps: None,
        monitor: 0,
        data_dir: None,
        transfers_dir: None,
        migrate_from: None,
        reset_token: false,
        headless: false,
        minimized: false,
        no_audio: false,
        no_telemetry: false,
        no_ui_automation: false,
        allow_remote_update: false,
        no_remote_update: false,
        allow_discovery: false,
        no_discovery: false,
        allow_power_actions: false,
        no_power_actions: false,
        allow_display_resize: false,
        no_display_resize: false,
        allow_privacy_curtain: false,
        no_privacy_curtain: false,
        require_approval: false,
        no_require_approval: false,
        allow_attended_support: false,
        no_attended_support: false,
        allow_remote_shell: false,
        no_remote_shell: false,
        allow_file_browser: false,
        no_file_browser: false,
        allow_gamepad: false,
        no_gamepad: false,
        allow_quic: false,
        no_quic: false,
        run_service: false,
        session_worker: false,
        install_service: false,
        uninstall_service: false,
        start_service: false,
        stop_service: false,
        service_status: false,
        check_update: false,
        update_service: false,
        target_version: None,
        staged_path: None,
        expected_sha256: None,
        show_version: false,
        show_licenses: false,
        show_help: false,
    };
    let args: Vec<String> = iter.into_iter().map(Into::into).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => out.show_help = true,
            "-V" | "--version" => out.show_version = true,
            "--license" | "--licenses" => out.show_licenses = true,
            "--check-update" => out.check_update = true,
            "--update-service" => out.update_service = true,
            "--target-version" => {
                if let Some(v) = args.get(i + 1) {
                    out.target_version = Some(v.clone());
                    i += 1;
                }
            }
            "--staged" => {
                if let Some(v) = args.get(i + 1) {
                    out.staged_path = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            "--expected-sha256" => {
                if let Some(v) = args.get(i + 1) {
                    out.expected_sha256 = Some(v.clone());
                    i += 1;
                }
            }
            flag if flag == POST_UPDATE_WAIT_PID_FLAG => {
                // Handled directly by `updater::handle_startup_update_handoff_in_dir`; skip its PID value here.
                if args.get(i + 1).is_some() {
                    i += 1;
                }
            }
            flag if flag.starts_with(POST_UPDATE_WAIT_PID_FLAG)
                && flag[POST_UPDATE_WAIT_PID_FLAG.len()..].starts_with('=') => {}
            "--reset-token" => out.reset_token = true,
            "--headless" => out.headless = true,
            "--minimized" | "--tray" => out.minimized = true,
            "--no-audio" => out.no_audio = true,
            "--no-telemetry" => out.no_telemetry = true,
            "--no-ui-automation" => out.no_ui_automation = true,
            "--allow-remote-update" => {
                out.allow_remote_update = true;
                out.no_remote_update = false;
            }
            "--no-remote-update" => {
                out.no_remote_update = true;
                out.allow_remote_update = false;
            }
            "--allow-discovery" => {
                out.allow_discovery = true;
                out.no_discovery = false;
            }
            "--no-discovery" => {
                out.no_discovery = true;
                out.allow_discovery = false;
            }
            "--allow-power-actions" => {
                out.allow_power_actions = true;
                out.no_power_actions = false;
            }
            "--no-power-actions" => {
                out.no_power_actions = true;
                out.allow_power_actions = false;
            }
            "--allow-display-resize" => {
                out.allow_display_resize = true;
                out.no_display_resize = false;
            }
            "--no-display-resize" => {
                out.no_display_resize = true;
                out.allow_display_resize = false;
            }
            "--allow-privacy-curtain" => {
                out.allow_privacy_curtain = true;
                out.no_privacy_curtain = false;
            }
            "--no-privacy-curtain" => {
                out.no_privacy_curtain = true;
                out.allow_privacy_curtain = false;
            }
            "--require-approval" => {
                out.require_approval = true;
                out.no_require_approval = false;
            }
            "--no-require-approval" => {
                out.no_require_approval = true;
                out.require_approval = false;
            }
            "--allow-attended-support" => {
                out.allow_attended_support = true;
                out.no_attended_support = false;
            }
            "--no-attended-support" => {
                out.no_attended_support = true;
                out.allow_attended_support = false;
            }
            "--allow-remote-shell" => {
                out.allow_remote_shell = true;
                out.no_remote_shell = false;
            }
            "--no-remote-shell" => {
                out.no_remote_shell = true;
                out.allow_remote_shell = false;
            }
            "--allow-file-browser" => {
                out.allow_file_browser = true;
                out.no_file_browser = false;
            }
            "--no-file-browser" => {
                out.no_file_browser = true;
                out.allow_file_browser = false;
            }
            "--allow-gamepad" => {
                out.allow_gamepad = true;
                out.no_gamepad = false;
            }
            "--no-gamepad" => {
                out.no_gamepad = true;
                out.allow_gamepad = false;
            }
            "--allow-quic" => {
                out.allow_quic = true;
                out.no_quic = false;
            }
            "--no-quic" => {
                out.no_quic = true;
                out.allow_quic = false;
            }
            "--service" => out.run_service = true,
            "--session-worker" => out.session_worker = true,
            "--install-service" => out.install_service = true,
            "--uninstall-service" => out.uninstall_service = true,
            "--start-service" => out.start_service = true,
            "--stop-service" => out.stop_service = true,
            "--service-status" => out.service_status = true,
            "--migrate-from" => {
                if let Some(v) = args.get(i + 1) {
                    out.migrate_from = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            "--bind" => {
                if let Some(v) = args.get(i + 1) {
                    out.bind = Some(v.clone());
                    i += 1;
                }
            }
            "--port" | "-p" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u16>().ok()) {
                    out.port = Some(v);
                    i += 1;
                }
            }
            "--password" | "--token" => {
                if let Some(v) = args.get(i + 1) {
                    out.token = Some(v.clone());
                    i += 1;
                }
            }
            "--fps" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
                    out.fps = Some(v.clamp(5, 120));
                    i += 1;
                }
            }
            "--monitor" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
                    out.monitor = v;
                    i += 1;
                }
            }
            "--data-dir" => {
                if let Some(v) = args.get(i + 1) {
                    out.data_dir = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            "--transfers-dir" => {
                if let Some(v) = args.get(i + 1) {
                    out.transfers_dir = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

fn parse_cli_args() -> CliArgs {
    parse_cli_args_from(std::env::args().skip(1))
}

/// Builds the safe subset of CLI arguments to forward when standalone `VersyxDesk-Host.exe`
/// relaunches itself after an in-place update. Never forwards secrets (`--token`/`--password`) or
/// one-shot flags (`--reset-token`, `--post-update-wait-pid`).
fn build_safe_relaunch_args(cli: &CliArgs) -> Vec<OsString> {
    let mut out = Vec::new();
    if let Some(ref bind) = cli.bind {
        out.push(OsString::from("--bind"));
        out.push(OsString::from(bind));
    }
    if let Some(port) = cli.port {
        out.push(OsString::from("--port"));
        out.push(OsString::from(port.to_string()));
    }
    if let Some(fps) = cli.fps {
        out.push(OsString::from("--fps"));
        out.push(OsString::from(fps.to_string()));
    }
    if cli.monitor != 0 {
        out.push(OsString::from("--monitor"));
        out.push(OsString::from(cli.monitor.to_string()));
    }
    if let Some(ref data_dir) = cli.data_dir {
        out.push(OsString::from("--data-dir"));
        out.push(data_dir.as_os_str().to_os_string());
    }
    if let Some(ref transfers_dir) = cli.transfers_dir {
        out.push(OsString::from("--transfers-dir"));
        out.push(transfers_dir.as_os_str().to_os_string());
    }
    if cli.headless {
        out.push(OsString::from("--headless"));
    }
    if cli.minimized {
        out.push(OsString::from("--minimized"));
    }
    if cli.no_audio {
        out.push(OsString::from("--no-audio"));
    }
    if cli.no_telemetry {
        out.push(OsString::from("--no-telemetry"));
    }
    if cli.no_ui_automation {
        out.push(OsString::from("--no-ui-automation"));
    }
    // Intentionally omit `--allow-remote-update`/`--no-remote-update`/`--allow-discovery`/
    // `--no-discovery`/`--allow-power-actions`/`--no-power-actions` from standalone relaunch args
    // so owner changes persisted in `host.json` via the Host Card Settings menu are never
    // overridden by stale initial CLI flags.
    out
}

fn print_help() {
    println!(
        r#"VersyxDesk Native Host — Lightweight Windows Remote Desktop Streaming Agent
Copyright (c) 2026 Versyx Digital · Apache-2.0 License

USAGE:
  versyxdesk-host [OPTIONS]

OPTIONS:
  --bind <IP>             Interface to listen on (default: 0.0.0.0)
  -p, --port <PORT>       TCP port to listen on (default: {NATIVE_DEFAULT_PORT})
  --token <SECRET>        Access token / password (persisted in host.json; auto-generated on first run)
  --password <SECRET>     Alias for --token
  --reset-token           Generate and save a fresh random access token
  --fps <5..120>          Target capture framerate (default: 60)
  --monitor <INDEX>       Default monitor index to stream (default: 0)
  --data-dir <PATH>       Override host config/cert/log directory (default: %LOCALAPPDATA%\VersyxDesk-Host)
  --transfers-dir <PATH>  Directory where incoming uploaded files are saved
  --minimized, --tray     Start minimized to the Windows system tray
  --no-audio              Start with remote system audio streaming disabled
  --no-telemetry          Disable host CPU/RAM telemetry reporting to remote clients
  --no-ui-automation      Start with remote Windows UI Automation inspection disabled
  --allow-remote-update   Allow authenticated clients to trigger 1-click official self-updates
  --no-remote-update      Block remote client-triggered host self-updates (default)
  --allow-power-actions   Allow authenticated human operators to trigger Lock / Sleep / Restart
  --no-power-actions      Block remote Lock / Sleep / Restart actions (default)
  --allow-display-resize  Allow authenticated human operators to change display resolution & DPI
  --no-display-resize     Block remote display resolution & DPI changes (default)
  --allow-privacy-curtain Allow authenticated human operators to enable Privacy Curtain blackout mode
  --no-privacy-curtain    Block Privacy Curtain blackout mode (default)
  --allow-attended-support Allow authenticated human operators to use laser pointer, annotations & chat (default)
  --no-attended-support   Block on-screen laser pointer, annotations & host chat
  --allow-remote-shell    Allow Owner-authenticated operators to open interactive ConPTY PowerShell/CMD shells
  --no-remote-shell       Block interactive remote ConPTY shells (default)
  --allow-file-browser    Allow Owner-authenticated operators to browse & manage user folders remotely
  --no-file-browser       Block remote file browser outside VersyxDesk Transfers (default)
  --allow-gamepad         Allow Owner-authenticated operators to forward virtual Xbox 360 gamepads (ViGEmBus)
  --no-gamepad            Block virtual gamepad injection (default)
  --allow-quic            Enable optional QUIC (UDP + TLS 1.3) transport on the host port (default)
  --no-quic               Disable QUIC UDP listener (TLS 1.3 over TCP only)
  --require-approval      Require local Host Card Approve/Deny (Knock to Connect) after HMAC auth
  --no-require-approval   Allow unattended connections with valid Access Token (default)
  --allow-discovery       Enable zero-idle-CPU LAN mDNS discovery (_versyxdesk._tcp.local.)
  --no-discovery          Disable LAN mDNS discovery broadcasts
  --headless              Run without the GUI card window or tray icon (CLI/service mode)
  --install-service       Install & start the SYSTEM Windows Service (enables UAC & Lock Screen)
  --uninstall-service     Stop & remove the SYSTEM Windows Service
  --start-service         Start the installed Windows Service
  --stop-service          Stop the installed Windows Service
  --service-status        Print the current Windows Service state
  --check-update          Check GitHub Releases for a newer VersyxDesk-Host version
  --update-service        Download, verify, and atomically update the installed SYSTEM Service
  --licenses              Print VersyxDesk and third-party open-source licenses
  -V, --version           Print VersyxDesk-Host version
  -h, --help              Show this help message
"#
    );
}

fn resolve_host_data_dir(cli_override: Option<&Path>) -> PathBuf {
    if let Some(p) = cli_override {
        return p.to_path_buf();
    }
    for key in ["VERSYXDESK_HOST_DATA_DIR", "VERSYXDESK_DATA_DIR"] {
        if let Ok(explicit) = std::env::var(key) {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    if let Ok(exe_path) = std::env::current_exe() {
        for ancestor in exe_path.ancestors().skip(1).take(5) {
            if ancestor.join("Cargo.toml").is_file() && ancestor.join("crates").is_dir() {
                return ancestor.join(".versyxdesk-host");
            }
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let trimmed = local_app_data.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("VersyxDesk-Host");
        }
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".versyxdesk-host")
}

fn generate_readable_token() -> String {
    // Unambiguous 31-character alphabet (no 0/O/1/I/L) with unbiased rejection sampling (80-bit entropy).
    const ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
    const LIMIT: u8 = (256u16 - (256u16 % ALPHABET.len() as u16)) as u8; // 248 (exact multiple of 31)
    let mut chars = [0u8; 16];
    let mut filled = 0usize;
    let mut rng = rand::rng();
    let mut buf = [0u8; 32];
    while filled < chars.len() {
        rng.fill_bytes(&mut buf);
        for &b in &buf {
            if b < LIMIT {
                chars[filled] = ALPHABET[(b as usize) % ALPHABET.len()];
                filled += 1;
                if filled == chars.len() {
                    break;
                }
            }
        }
    }
    let s = std::str::from_utf8(&chars).unwrap_or("23456789ABCDEFGH");
    format!("VXD-{}-{}-{}-{}", &s[0..4], &s[4..8], &s[8..12], &s[12..16])
}

fn atomic_write_file(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut rand_suffix = [0u8; 6];
    rand::rng().fill_bytes(&mut rand_suffix);
    let suffix_hex: String = rand_suffix.iter().map(|b| format!("{b:02x}")).collect();
    let tmp_name = format!(
        ".{}.{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("versyxdesk"),
        suffix_hex
    );
    let tmp_path = target.with_file_name(tmp_name);
    let write_res = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = replace_file_atomically(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn sanitize_client_name(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        "client".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Serializes `HostAgentConfig` for disk persistence, sealing secret tokens with Windows DPAPI
/// (`vxd-dpapi-v1:<base64>`, domain entropy `HOST_DPAPI_ENTROPY`) while leaving non-secret policy
/// fields readable in `host.json`.
fn serialize_host_config_for_disk(cfg: &HostAgentConfig) -> Result<String, String> {
    let mut disk = cfg.clone();
    if dpapi_supported() {
        if !disk.token.is_empty() && !is_dpapi_sealed(&disk.token) {
            disk.token = dpapi_seal_string(&disk.token, HOST_DPAPI_ENTROPY)?;
        }
        for st in &mut disk.scoped_tokens {
            if !st.token.is_empty() && !is_dpapi_sealed(&st.token) {
                st.token = dpapi_seal_string(&st.token, HOST_DPAPI_ENTROPY)?;
            }
        }
    }
    serde_json::to_string_pretty(&disk).map_err(|e| format!("Serialize error: {e}"))
}

fn load_or_create_host_config(data_dir: &Path, cli: &CliArgs) -> anyhow::Result<HostAgentConfig> {
    fs::create_dir_all(data_dir)?;
    if let Err(err) = restrict_path_to_owner(data_dir) {
        tracing::warn!("Could not lock down NTFS/POSIX ACL on {}: {err}", data_dir.display());
    }
    let cfg_path = data_dir.join("host.json");
    let mut cfg = if cfg_path.is_file() {
        fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|s| serde_json::from_str::<HostAgentConfig>(&s).ok())
            .unwrap_or(HostAgentConfig {
                bind: "0.0.0.0".into(),
                port: NATIVE_DEFAULT_PORT,
                token: String::new(),
                fps: 60,
                transfers_dir: None,
                allow_audio: true,
                allow_telemetry: true,
                allow_ui_automation: true,
                allow_remote_update: false,
                allow_discovery: true,
                allow_power_actions: false,
                allow_display_resize: false,
                allow_privacy_curtain: false,
                require_approval_to_connect: false,
                allow_attended_support: true,
                allow_remote_shell: false,
                allow_file_browser: false,
                allow_gamepad: false,
                allow_quic: true,
                scoped_tokens: Vec::new(),
                language: versyxdesk_core::i18n::LanguagePreference::System,
            })
    } else {
        HostAgentConfig {
            bind: "0.0.0.0".into(),
            port: NATIVE_DEFAULT_PORT,
            token: String::new(),
            fps: 60,
            transfers_dir: None,
            allow_audio: true,
            allow_telemetry: true,
            allow_ui_automation: true,
            allow_remote_update: false,
            allow_discovery: true,
            allow_power_actions: false,
            allow_display_resize: false,
            allow_privacy_curtain: false,
            require_approval_to_connect: false,
            allow_attended_support: true,
            allow_remote_shell: false,
            allow_file_browser: false,
            allow_gamepad: false,
            allow_quic: true,
            scoped_tokens: Vec::new(),
            language: versyxdesk_core::i18n::LanguagePreference::System,
        }
    };

    cfg.language = cfg
        .language
        .normalize_for_runtime(versyxdesk_core::i18n::is_pseudo_locale_allowed());

    let mut dirty = !cfg_path.is_file();
    if !cfg.token.is_empty() {
        if is_dpapi_sealed(&cfg.token) {
            match dpapi_unseal_string(&cfg.token, HOST_DPAPI_ENTROPY) {
                Ok(plain) => {
                    cfg.token = plain;
                }
                Err(err) => {
                    tracing::warn!(
                        "Could not DPAPI-unseal host token in {} ({err}); backing up unreadable host.json and rotating token.",
                        cfg_path.display()
                    );
                    let backup = data_dir.join(format!(
                        "host.json.unreadable.{}",
                        chrono::Utc::now().timestamp_millis()
                    ));
                    let _ = fs::copy(&cfg_path, &backup);
                    cfg.token.clear();
                    dirty = true;
                }
            }
        } else if dpapi_supported() {
            // Legacy plaintext token on disk (or freshly migrated from user account to SYSTEM):
            // re-seal immediately with this account's DPAPI master key.
            dirty = true;
        }
    }
    // Unseal DPAPI-protected scoped access tokens (or re-seal freshly migrated plaintext ones).
    let now_utc = chrono::Utc::now();
    let mut clean_scoped: Vec<ScopedAccessToken> = Vec::new();
    for mut st in cfg.scoped_tokens.drain(..) {
        if st.revoked
            || st.is_expired_at(now_utc)
            || st.is_exhausted()
            || st.role == TokenRole::Owner
            || st.id == OWNER_TOKEN_ID
        {
            dirty = true;
            continue;
        }
        if st.permissions.allow_remote_shell
            || st.permissions.allow_file_browser
            || st.permissions.allow_gamepad
        {
            // Defense-in-depth: never honor hand-edited non-Owner shell/browser/gamepad privileges.
            st.permissions.allow_remote_shell = false;
            st.permissions.allow_file_browser = false;
            st.permissions.allow_gamepad = false;
            dirty = true;
        }
        if !st.token.is_empty() {
            if is_dpapi_sealed(&st.token) {
                match dpapi_unseal_string(&st.token, HOST_DPAPI_ENTROPY) {
                    Ok(plain) => {
                        st.token = plain;
                    }
                    Err(err) => {
                        tracing::warn!(
                            "Could not DPAPI-unseal scoped token '{}' ({err}); dropping unreadable scoped token.",
                            st.id
                        );
                        dirty = true;
                        continue;
                    }
                }
            } else if dpapi_supported() {
                dirty = true;
            }
        } else {
            dirty = true;
            continue;
        }
        st.label = sanitize_token_label(&st.label, st.role.label());
        if clean_scoped.len() < MAX_SCOPED_TOKENS {
            clean_scoped.push(st);
        } else {
            dirty = true;
        }
    }
    cfg.scoped_tokens = clean_scoped;
    if cli.reset_token || cfg.token.trim().is_empty() {
        cfg.token = generate_readable_token();
        dirty = true;
    }
    let env_token_override = std::env::var("VERSYXDESK_HOST_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref token) = cli.token {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            anyhow::bail!("--token / --password cannot be empty or whitespace-only.");
        }
        cfg.token = trimmed.to_string();
        dirty = true;
    }
    if cfg.token.trim().is_empty() {
        anyhow::bail!("Host access token cannot be empty.");
    }
    if let Some(ref bind) = cli.bind {
        cfg.bind = bind.clone();
        dirty = true;
    }
    if let Some(port) = cli.port {
        cfg.port = port;
        dirty = true;
    }
    if let Some(fps) = cli.fps {
        cfg.fps = fps;
        dirty = true;
    }
    if let Some(ref dir) = cli.transfers_dir {
        cfg.transfers_dir = Some(dir.to_string_lossy().to_string());
        dirty = true;
    }
    if cli.no_remote_update {
        if cfg.allow_remote_update {
            cfg.allow_remote_update = false;
            dirty = true;
        }
    } else if cli.allow_remote_update && !cfg.allow_remote_update {
        cfg.allow_remote_update = true;
        dirty = true;
    }
    if cli.no_discovery {
        if cfg.allow_discovery {
            cfg.allow_discovery = false;
            dirty = true;
        }
    } else if cli.allow_discovery && !cfg.allow_discovery {
        cfg.allow_discovery = true;
        dirty = true;
    }
    if cli.no_power_actions {
        if cfg.allow_power_actions {
            cfg.allow_power_actions = false;
            dirty = true;
        }
    } else if cli.allow_power_actions && !cfg.allow_power_actions {
        cfg.allow_power_actions = true;
        dirty = true;
    }
    if cli.no_display_resize {
        if cfg.allow_display_resize {
            cfg.allow_display_resize = false;
            dirty = true;
        }
    } else if cli.allow_display_resize && !cfg.allow_display_resize {
        cfg.allow_display_resize = true;
        dirty = true;
    }
    if cli.no_privacy_curtain {
        if cfg.allow_privacy_curtain {
            cfg.allow_privacy_curtain = false;
            dirty = true;
        }
    } else if cli.allow_privacy_curtain && !cfg.allow_privacy_curtain {
        cfg.allow_privacy_curtain = true;
        dirty = true;
    }
    if cli.no_require_approval {
        if cfg.require_approval_to_connect {
            cfg.require_approval_to_connect = false;
            dirty = true;
        }
    } else if cli.require_approval && !cfg.require_approval_to_connect {
        cfg.require_approval_to_connect = true;
        dirty = true;
    }
    if cli.no_attended_support {
        if cfg.allow_attended_support {
            cfg.allow_attended_support = false;
            dirty = true;
        }
    } else if cli.allow_attended_support && !cfg.allow_attended_support {
        cfg.allow_attended_support = true;
        dirty = true;
    }
    if cli.no_remote_shell {
        if cfg.allow_remote_shell {
            cfg.allow_remote_shell = false;
            dirty = true;
        }
    } else if cli.allow_remote_shell && !cfg.allow_remote_shell {
        cfg.allow_remote_shell = true;
        dirty = true;
    }
    if cli.no_file_browser {
        if cfg.allow_file_browser {
            cfg.allow_file_browser = false;
            dirty = true;
        }
    } else if cli.allow_file_browser && !cfg.allow_file_browser {
        cfg.allow_file_browser = true;
        dirty = true;
    }
    if cli.no_gamepad {
        if cfg.allow_gamepad {
            cfg.allow_gamepad = false;
            dirty = true;
        }
    } else if cli.allow_gamepad && !cfg.allow_gamepad {
        cfg.allow_gamepad = true;
        dirty = true;
    }
    if cli.no_quic {
        if cfg.allow_quic {
            cfg.allow_quic = false;
            dirty = true;
        }
    } else if cli.allow_quic && !cfg.allow_quic {
        cfg.allow_quic = true;
        dirty = true;
    }

    if dirty && let Ok(json) = serialize_host_config_for_disk(&cfg) {
        let running_as_service = cli.session_worker || cli.run_service;
        let res = if running_as_service {
            versyxdesk_core::store::config::atomic_write_bytes_system_admins(
                &cfg_path,
                json.as_bytes(),
            )
        } else {
            versyxdesk_core::store::config::atomic_write_bytes(&cfg_path, json.as_bytes())
        };
        if let Err(err) = res {
            tracing::warn!("Failed persisting initial host.json ({}): {err}", cfg_path.display());
        }
    } else if cfg_path.is_file() && !(cli.session_worker || cli.run_service) {
        let _ = restrict_path_to_owner(&cfg_path);
    }

    // Apply transient `VERSYXDESK_HOST_TOKEN` env override strictly AFTER persisting `host.json`
    // (unless `--token` was explicitly passed) so env overrides never overwrite the saved token.
    if cli.token.is_none()
        && let Some(env_tok) = env_token_override
    {
        cfg.token = env_tok;
    }

    Ok(cfg)
}

/// Detects the best display/pairing IPv4 address for wildcard (`0.0.0.0`) binds.
/// Prefers a private LAN IPv4 via `detect_primary_lan_ipv4()`, and falls back to the OS default
/// route (accepting Tailscale Exit Nodes `100.64/10` or public cloud VM IPv4s) so the Host Card
/// and Copy Pairing Link do not regress to `127.0.0.1` on non-RFC-1918 machines.
/// (LAN mDNS continues to use strict `detect_primary_lan_ipv4()` so non-LAN IPs are never broadcast.)
fn detect_primary_lan_ip() -> Option<String> {
    if let Some(lan) = versyxdesk_core::desktop::discovery::detect_primary_lan_ipv4() {
        return Some(lan.to_string());
    }
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("1.1.1.1:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_unspecified() && !v4.is_multicast() => {
            Some(v4.to_string())
        }
        _ => None,
    }
}

fn compute_remote_update_eligible(running_as_service: bool) -> bool {
    if !cfg!(target_os = "windows") {
        return false;
    }
    if running_as_service {
        return true;
    }
    std::env::current_exe()
        .ok()
        .is_some_and(|exe| updater::check_install_eligibility(&exe).is_supported())
}

fn detect_machine_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Windows-PC".into())
}

fn default_transfers_dir(data_dir: &Path, cfg: &HostAgentConfig) -> PathBuf {
    if let Some(ref custom) = cfg.transfers_dir {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            let _ = fs::create_dir_all(&p);
            return p;
        }
    }
    if let Some(desktop) = dirs::desktop_dir() {
        let p = desktop.join("VersyxDesk Transfers");
        if fs::create_dir_all(&p).is_ok() {
            return p;
        }
    }
    let fallback = data_dir.join("incoming-transfers");
    let _ = fs::create_dir_all(&fallback);
    fallback
}

struct AuthAttemptState {
    failures: u32,
    window_start: Instant,
    locked_until: Option<Instant>,
}

const MAX_AUTH_LIMITER_ENTRIES: usize = 1024;

#[derive(Default)]
struct AuthRateLimiter {
    entries: HashMap<IpAddr, AuthAttemptState>,
}

impl AuthRateLimiter {
    fn check_locked(&mut self, ip: IpAddr) -> Option<Duration> {
        let now = Instant::now();
        if let Some(st) = self.entries.get_mut(&ip)
            && let Some(until) = st.locked_until
        {
            if now < until {
                return Some(until.duration_since(now));
            }
            st.locked_until = None;
            st.failures = 0;
            st.window_start = now;
        }
        None
    }

    fn record_failure(&mut self, ip: IpAddr) -> bool {
        let now = Instant::now();
        if self.entries.len() > 256 {
            self.entries.retain(|_, st| {
                st.locked_until.is_some_and(|u| now < u)
                    || now.duration_since(st.window_start) < AUTH_FAILURE_WINDOW
            });
        }
        // Hard cap so distributed/spoofed IP floods can never cause unbounded memory growth.
        if !self.entries.contains_key(&ip) && self.entries.len() >= MAX_AUTH_LIMITER_ENTRIES {
            let evict_ip = self
                .entries
                .iter()
                .min_by_key(|(_, st)| (st.locked_until.is_some(), st.window_start))
                .map(|(&k, _)| k);
            if let Some(k) = evict_ip {
                self.entries.remove(&k);
            }
        }
        let st = self.entries.entry(ip).or_insert(AuthAttemptState {
            failures: 0,
            window_start: now,
            locked_until: None,
        });
        if now.duration_since(st.window_start) >= AUTH_FAILURE_WINDOW {
            st.failures = 0;
            st.window_start = now;
        }
        st.failures = st.failures.saturating_add(1);
        if st.failures >= AUTH_MAX_FAILURES {
            st.locked_until = Some(now + AUTH_LOCKOUT_DURATION);
            return true;
        }
        false
    }

    fn record_success(&mut self, ip: IpAddr) {
        self.entries.remove(&ip);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisconnectTarget {
    All,
    TokenId(String),
    ClientId(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostDisconnectKind {
    /// Host owner clicked "Disconnect All Clients" or kicked a client — instruct v0.1.8+ clients not to auto-reconnect.
    OwnerKicked,
    /// Host process or Windows service is restarting/shutting down — allow clients to auto-reconnect.
    HostShutdown,
    /// Host workstation is entering sleep mode — instruct clients not to hammer reconnect attempts.
    HostPowerSleep,
    /// Access token was revoked or rotated — instruct client not to auto-reconnect with stale token.
    TokenRevoked,
    /// Expiring guest access token reached its deadline — instruct client not to auto-reconnect.
    TokenExpired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisconnectSignal {
    pub target: DisconnectTarget,
    pub kind: HostDisconnectKind,
}

impl DisconnectSignal {
    pub fn all(kind: HostDisconnectKind) -> Self {
        Self {
            target: DisconnectTarget::All,
            kind,
        }
    }

    pub fn for_token(token_id: impl Into<String>, kind: HostDisconnectKind) -> Self {
        Self {
            target: DisconnectTarget::TokenId(token_id.into()),
            kind,
        }
    }

    pub fn for_client(client_id: u64, kind: HostDisconnectKind) -> Self {
        Self {
            target: DisconnectTarget::ClientId(client_id),
            kind,
        }
    }

    pub fn matches(&self, client_id: u64, token_id: &str) -> bool {
        match &self.target {
            DisconnectTarget::All => true,
            DisconnectTarget::TokenId(tid) => tid == token_id,
            DisconnectTarget::ClientId(cid) => *cid == client_id,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EffectiveClientScope {
    pub token_id: String,
    pub token_label: Option<String>,
    pub token_role: TokenRole,
    pub permissions: TokenPermissions,
    pub expires_at: Option<chrono::DateTime<chrono::Utc>>,
    pub expires_at_iso: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MatchedAuthToken {
    pub matched_secret: String,
    pub owner_epoch: u64,
    pub scope: EffectiveClientScope,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenAuthError {
    InvalidToken,
    Expired,
    MaxUsesReached,
}

const MAX_PENDING_KNOCKS: usize = 3;
const KNOCK_DENY_COOLDOWN: Duration = Duration::from_secs(20);
const KNOCK_CANCEL_WINDOW: Duration = Duration::from_secs(60);
const KNOCK_CANCEL_THRESHOLD: u32 = 3;
const MAX_KNOCK_COOLDOWN_ENTRIES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingKnockEnqueueError {
    QueueFull,
    AlreadyPendingForIp,
    Cooldown(Duration),
    TokenRotated,
}

struct PendingKnockEntry {
    knock_id: u64,
    peer_ip: IpAddr,
    peer: SocketAddr,
    client_name: String,
    token_id: String,
    token_label: Option<String>,
    token_role: TokenRole,
    expires_at: Instant,
    decision_tx: oneshot::Sender<bool>,
}

struct PendingKnockManager {
    next_id: u64,
    entries: Vec<PendingKnockEntry>,
    cooldowns: HashMap<IpAddr, Instant>,
    rapid_cancels: HashMap<IpAddr, (u32, Instant)>,
}

impl Default for PendingKnockManager {
    fn default() -> Self {
        Self {
            next_id: 1,
            entries: Vec::new(),
            cooldowns: HashMap::new(),
            rapid_cancels: HashMap::new(),
        }
    }
}

impl PendingKnockManager {
    fn prune_expired(&mut self, now: Instant) {
        self.entries.retain(|e| e.expires_at > now);
        self.cooldowns.retain(|_, &mut until| until > now);
        self.rapid_cancels
            .retain(|_, (_, started)| now.duration_since(*started) < KNOCK_CANCEL_WINDOW);
    }

    fn set_cooldown(&mut self, ip: IpAddr, until: Instant, now: Instant) {
        if self.cooldowns.len() >= MAX_KNOCK_COOLDOWN_ENTRIES && !self.cooldowns.contains_key(&ip) {
            self.cooldowns.retain(|_, &mut u| u > now);
            if self.cooldowns.len() >= MAX_KNOCK_COOLDOWN_ENTRIES
                && let Some(&oldest) = self.cooldowns.iter().min_by_key(|(_, u)| **u).map(|(k, _)| k)
            {
                self.cooldowns.remove(&oldest);
            }
        }
        self.cooldowns.insert(ip, until);
    }

    fn record_cancel_or_timeout(&mut self, ip: IpAddr) {
        let now = Instant::now();
        self.prune_expired(now);
        if self.rapid_cancels.len() >= MAX_KNOCK_COOLDOWN_ENTRIES
            && !self.rapid_cancels.contains_key(&ip)
            && let Some(&oldest) = self
                .rapid_cancels
                .iter()
                .min_by_key(|(_, (_, ts))| *ts)
                .map(|(k, _)| k)
        {
            self.rapid_cancels.remove(&oldest);
        }
        let entry = self.rapid_cancels.entry(ip).or_insert((0, now));
        if now.duration_since(entry.1) >= KNOCK_CANCEL_WINDOW {
            *entry = (0, now);
        }
        entry.0 = entry.0.saturating_add(1);
        if entry.0 >= KNOCK_CANCEL_THRESHOLD {
            self.rapid_cancels.remove(&ip);
            self.set_cooldown(ip, now + KNOCK_DENY_COOLDOWN, now);
        }
    }

    #[cfg(test)]
    fn enqueue(
        &mut self,
        peer: SocketAddr,
        client_name: String,
        timeout: Duration,
    ) -> Result<(u64, oneshot::Receiver<bool>), PendingKnockEnqueueError> {
        self.enqueue_with_token(
            peer,
            client_name,
            OWNER_TOKEN_ID.to_string(),
            None,
            TokenRole::Owner,
            timeout,
        )
    }

    fn enqueue_with_token(
        &mut self,
        peer: SocketAddr,
        client_name: String,
        token_id: String,
        token_label: Option<String>,
        token_role: TokenRole,
        timeout: Duration,
    ) -> Result<(u64, oneshot::Receiver<bool>), PendingKnockEnqueueError> {
        let now = Instant::now();
        self.prune_expired(now);
        if let Some(&until) = self.cooldowns.get(&peer.ip())
            && until > now
        {
            return Err(PendingKnockEnqueueError::Cooldown(
                until.saturating_duration_since(now),
            ));
        }
        if self.entries.iter().any(|e| e.peer_ip == peer.ip()) {
            return Err(PendingKnockEnqueueError::AlreadyPendingForIp);
        }
        if self.entries.len() >= MAX_PENDING_KNOCKS {
            return Err(PendingKnockEnqueueError::QueueFull);
        }
        let knock_id = self.next_id.max(1);
        self.next_id = knock_id.saturating_add(1);
        let (decision_tx, decision_rx) = oneshot::channel();
        self.entries.push(PendingKnockEntry {
            knock_id,
            peer_ip: peer.ip(),
            peer,
            client_name,
            token_id,
            token_label,
            token_role,
            expires_at: now + timeout,
            decision_tx,
        });
        Ok((knock_id, decision_rx))
    }

    fn respond(&mut self, knock_id: u64, approve: bool) -> bool {
        let now = Instant::now();
        self.prune_expired(now);
        if let Some(pos) = self.entries.iter().position(|e| e.knock_id == knock_id) {
            let entry = self.entries.remove(pos);
            if !approve {
                self.set_cooldown(entry.peer_ip, now + KNOCK_DENY_COOLDOWN, now);
            } else {
                self.rapid_cancels.remove(&entry.peer_ip);
            }
            let _ = entry.decision_tx.send(approve);
            true
        } else {
            false
        }
    }

    fn cancel(&mut self, knock_id: u64) -> bool {
        if let Some(pos) = self.entries.iter().position(|e| e.knock_id == knock_id) {
            self.entries.remove(pos);
            true
        } else {
            false
        }
    }

    fn deny_all(&mut self) {
        for entry in self.entries.drain(..) {
            let _ = entry.decision_tx.send(false);
        }
    }

    fn deny_by_token_id(&mut self, token_id: &str) {
        let mut i = 0;
        while i < self.entries.len() {
            if self.entries[i].token_id == token_id {
                let entry = self.entries.remove(i);
                let _ = entry.decision_tx.send(false);
            } else {
                i += 1;
            }
        }
    }

    fn snapshot(&self) -> Vec<ipc::PendingKnockDto> {
        let now = Instant::now();
        self.entries
            .iter()
            .filter(|e| e.expires_at > now)
            .map(|e| ipc::PendingKnockDto {
                knock_id: e.knock_id,
                client_name: e.client_name.clone(),
                peer: e.peer.to_string(),
                remaining_secs: e.expires_at.saturating_duration_since(now).as_secs().max(1),
                token_label: e.token_label.clone(),
                token_role: Some(e.token_role),
            })
            .collect()
    }
}

struct PendingKnockGuard {
    shared: Arc<SharedHostState>,
    knock_id: Option<u64>,
}

impl Drop for PendingKnockGuard {
    fn drop(&mut self) {
        if let Some(id) = self.knock_id.take() {
            let removed = self
                .shared
                .pending_knocks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .cancel(id);
            if removed {
                self.shared.ui_notify.notify_waiters();
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConnectedClientInfo {
    pub id: u64,
    pub peer: SocketAddr,
    pub client_name: String,
    pub connected_at: Instant,
    pub token_id: String,
    pub token_label: Option<String>,
    pub token_role: TokenRole,
    pub transport: ActiveTransportKind,
}

const SUPPORT_CHAT_RATE_WINDOW: Duration = Duration::from_secs(10);
const SUPPORT_CHAT_MAX_PER_WINDOW: usize = 20;

/// Ephemeral in-memory Host ↔ Client support chat ring (never persisted to disk) with per-client
/// sliding-window rate limiting (`20` messages / `10` seconds).
#[derive(Default)]
struct SupportChatState {
    next_id: u64,
    messages: VecDeque<SupportChatEventPayload>,
    unread_from_clients: u32,
    client_rate_windows: HashMap<u64, VecDeque<Instant>>,
}

impl SupportChatState {
    fn check_and_record_client_rate(&mut self, client_id: u64, now: Instant) -> bool {
        let win = self.client_rate_windows.entry(client_id).or_default();
        while let Some(&front) = win.front() {
            if now.saturating_duration_since(front) >= SUPPORT_CHAT_RATE_WINDOW {
                win.pop_front();
            } else {
                break;
            }
        }
        if win.len() >= SUPPORT_CHAT_MAX_PER_WINDOW {
            return false;
        }
        win.push_back(now);
        true
    }

    fn push_message(
        &mut self,
        sender: SupportChatSender,
        sender_name: String,
        text: String,
        client_msg_id: Option<String>,
    ) -> SupportChatEventPayload {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let ev = SupportChatEventPayload {
            id: self.next_id,
            sender,
            sender_name,
            text,
            timestamp_ms: chrono::Utc::now().timestamp_millis(),
            client_msg_id,
        }
        .sanitized();
        while self.messages.len() >= MAX_SUPPORT_CHAT_HISTORY {
            self.messages.pop_front();
        }
        self.messages.push_back(ev.clone());
        if sender == SupportChatSender::Client {
            self.unread_from_clients = self.unread_from_clients.saturating_add(1);
        }
        ev
    }

    fn remove_client_rate_window(&mut self, client_id: u64) {
        self.client_rate_windows.remove(&client_id);
    }
}

pub struct SharedHostState {
    pub host_name: String,
    connect_ip: RwLock<String>,
    cached_pairing_addresses: Mutex<Option<(Vec<versyxdesk_core::desktop::discovery::PairingAddressOption>, Instant)>>,
    pub listen_port: u16,
    pub listen_addr: SocketAddr,
    pub cert_fp: String,
    pub data_dir: PathBuf,
    pub log_path: PathBuf,
    pub transfers_dir: PathBuf,
    transfers_dir_explicit: bool,
    cached_user_transfers_dir: Mutex<Option<(Option<u32>, PathBuf, Instant)>>,
    pub fps: u32,
    pub monitors: RwLock<Vec<MonitorInfo>>,
    pub running_as_service: bool,
    pub shutdown_privilege_available: bool,
    pub remote_update_eligible: bool,
    pub relaunch_args: Vec<OsString>,
    pub hidden_in_tray: Arc<AtomicBool>,
    pub active_desktop_name: RwLock<String>,
    pub headless_display: RwLock<HeadlessDisplayStatus>,
    pub display_manager: Arc<display::HostDisplayManager>,
    pub display_mode_event_tx: broadcast::Sender<DisplayModeResponsePayload>,
    pub display_reinit_gen: Arc<AtomicU64>,
    pub curtain_manager: Arc<curtain::HostCurtainManager>,
    pub privacy_curtain_status_tx: broadcast::Sender<PrivacyCurtainStatusPayload>,
    privacy_curtain_policy_lock: Mutex<()>,
    pub annotation_manager: Arc<annotations::HostAnnotationManager>,
    pub annotation_status_tx: broadcast::Sender<AnnotationStatusPayload>,
    support_chat: Mutex<SupportChatState>,
    pub support_chat_tx: broadcast::Sender<SupportChatEventPayload>,
    pub power_action_policy_tx: broadcast::Sender<PowerActionResultPayload>,
    pub shell_registry: Arc<shell::HostShellRegistry>,
    pub shell_policy_tx: broadcast::Sender<ShellEventPayload>,
    pub file_browser_policy_tx: broadcast::Sender<bool>,
    pub gamepad_manager: Arc<gamepad::GamepadManager>,
    pub gamepad_worker: GamepadWorkerHandle,
    pub gamepad_status_tx: broadcast::Sender<(Option<u64>, GamepadStatusPayload)>,
    gamepad_policy_lock: Mutex<()>,
    m15_policy_lock: Mutex<()>,
    pending_knocks: Mutex<PendingKnockManager>,

    access_token: RwLock<String>,
    scoped_tokens: RwLock<Vec<ScopedAccessToken>>,
    os_detected_locale: versyxdesk_core::i18n::Locale,
    language: RwLock<versyxdesk_core::i18n::LanguagePreference>,
    token_epoch: AtomicU64,
    config_snapshot: Mutex<HostAgentConfig>,
    persist_config: bool,
    cert_sha256: [u8; 32],
    default_monitor: u32,
    input: InputThreadHandle,
    uia: UiAutomationHandle,
    clipboard: HostClipboardSync,
    clipboard_tx: broadcast::Sender<String>,
    clipboard_image_tx: broadcast::Sender<Arc<NativeClipboardImage>>,
    pub clipboard_image_listeners: Arc<AtomicU64>,
    pub clipboard_wake: Arc<(Mutex<()>, Condvar)>,
    pub audio_tx: broadcast::Sender<Arc<NativeAudioFrame>>,
    pub audio_status_tx: watch::Sender<AudioStatusPayload>,
    pub audio_listeners: Arc<AtomicU64>,
    pub audio_wake: Arc<(Mutex<()>, Condvar)>,
    pub telemetry_tx: watch::Sender<Option<HostTelemetryPayload>>,
    pub telemetry_listeners: Arc<AtomicU64>,
    pub telemetry_wake: Arc<(Mutex<()>, Condvar)>,
    pub remote_update_status_tx: broadcast::Sender<HostUpdateStatusPayload>,
    pub remote_update_in_progress: Arc<AtomicBool>,
    pub power_action_in_progress: Arc<AtomicBool>,
    pub restart_exit_requested: AtomicBool,
    active_clients: AtomicU64,
    next_client_id: AtomicU64,
    connected_clients: Mutex<Vec<ConnectedClientInfo>>,
    preauth_sem: Arc<Semaphore>,
    client_sem: Arc<Semaphore>,
    auth_limiter: Mutex<AuthRateLimiter>,
    audit_log: Mutex<AuditLog>,
    audit_save_lock: Mutex<u64>,
    audit_persist_in_flight: AtomicBool,
    audit_trailing_flush_armed: AtomicBool,

    // Live host-side permissions (toggled instantaneously from the Host Card GUI)
    pub allow_input: Arc<AtomicBool>,
    pub allow_clipboard: Arc<AtomicBool>,
    pub allow_files: AtomicBool,
    pub allow_files_tx: watch::Sender<bool>,
    pub allow_audio: Arc<AtomicBool>,
    pub allow_telemetry: Arc<AtomicBool>,
    pub allow_ui_automation: Arc<AtomicBool>,
    pub allow_remote_update: Arc<AtomicBool>,
    pub allow_discovery: Arc<AtomicBool>,
    pub allow_power_actions: Arc<AtomicBool>,
    pub allow_display_resize: Arc<AtomicBool>,
    pub allow_privacy_curtain: Arc<AtomicBool>,
    pub require_approval_to_connect: Arc<AtomicBool>,
    pub allow_attended_support: Arc<AtomicBool>,
    pub allow_remote_shell: Arc<AtomicBool>,
    pub allow_file_browser: Arc<AtomicBool>,
    pub allow_gamepad: Arc<AtomicBool>,
    pub allow_quic: Arc<AtomicBool>,
    pub quic_active: Arc<AtomicBool>,
    pub pause_screen: Arc<AtomicBool>,

    disconnect_tx: broadcast::Sender<DisconnectSignal>,
    shutdown_tx: watch::Sender<bool>,
    pub discovery_notify: Arc<Notify>,
    pub quic_notify: Arc<Notify>,
    pub ui_notify: Arc<Notify>,
}

impl SharedHostState {
    pub fn current_token(&self) -> String {
        self.access_token
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn current_token_with_epoch(&self) -> (String, u64) {
        // Hold the `access_token` read lock while reading `token_epoch` (paired with holding
        // `access_token.write()` during `token_epoch.fetch_add`) so handshakes can never observe a
        // torn `(old_token, new_epoch)` pair across token rotation.
        let guard = self.access_token.read().unwrap_or_else(|e| e.into_inner());
        let epoch = self.token_epoch.load(Ordering::Acquire);
        (guard.clone(), epoch)
    }

    pub fn monitors_snapshot(&self) -> Vec<MonitorInfo> {
        self.monitors
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn update_monitors(&self, monitors: Vec<MonitorInfo>) {
        if monitors.is_empty() {
            return;
        }
        let mut changed = false;
        if let Ok(mut slot) = self.monitors.write()
            && *slot != monitors
        {
            *slot = monitors;
            changed = true;
        }
        if changed {
            self.ui_notify.notify_waiters();
        }
    }

    pub fn current_transfers_dir(&self) -> PathBuf {
        if self.running_as_service && !self.transfers_dir_explicit {
            let sid = desktop_switch::active_console_session_id();
            let now = Instant::now();
            if let Ok(cache) = self.cached_user_transfers_dir.lock()
                && let Some((cached_sid, ref cached_path, cached_at)) = *cache
                && cached_sid == sid
                && now.duration_since(cached_at) < Duration::from_secs(5)
            {
                return cached_path.clone();
            }
            if let Some(user_dir) = resolve_active_user_transfers_dir() {
                if let Ok(mut cache) = self.cached_user_transfers_dir.lock() {
                    *cache = Some((sid, user_dir.clone(), now));
                }
                return user_dir;
            }
        }
        self.transfers_dir.clone()
    }

    pub fn set_active_desktop_name(&self, name: &str) {
        let mut changed = false;
        if let Ok(mut slot) = self.active_desktop_name.write()
            && *slot != name
        {
            *slot = name.to_string();
            changed = true;
        }
        if changed {
            self.ui_notify.notify_waiters();
        }
    }

    pub fn current_connect_ip(&self) -> String {
        let cur = self
            .connect_ip
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        // Self-heal early-boot SYSTEM services that started before Wi-Fi/DHCP/Tailscale came online.
        if self.listen_addr.ip().is_unspecified()
            && cur == "127.0.0.1"
            && let Some(next) = detect_primary_lan_ip()
        {
            let mut slot = self.connect_ip.write().unwrap_or_else(|e| e.into_inner());
            if *slot == "127.0.0.1" {
                *slot = next.clone();
                drop(slot);
                self.ui_notify.notify_waiters();
                return next;
            }
            return slot.clone();
        }
        cur
    }

    pub fn update_connect_ip_if_unspecified(&self, ip: std::net::Ipv4Addr) {
        if !self.listen_addr.ip().is_unspecified() {
            return;
        }
        let next = ip.to_string();
        let mut changed = false;
        {
            let mut slot = self.connect_ip.write().unwrap_or_else(|e| e.into_inner());
            if *slot != next {
                *slot = next;
                changed = true;
            }
        }
        if changed {
            self.ui_notify.notify_waiters();
        }
    }

    pub fn connect_address(&self) -> String {
        let ip = self.current_connect_ip();
        if ip.contains(':') && !ip.starts_with('[') {
            format!("[{ip}]:{}", self.listen_port)
        } else {
            format!("{ip}:{}", self.listen_port)
        }
    }

    pub fn connected_clients_snapshot(&self) -> Vec<ConnectedClientInfo> {
        self.connected_clients.lock().unwrap().clone()
    }

    pub fn recent_audit_sessions_snapshot(&self, limit: usize) -> Vec<SessionAuditEntry> {
        self.audit_log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot_recent(limit)
    }

    /// Serializes and atomically persists `audit-history.json` with strict ACLs.
    /// Safe to invoke concurrently from background threads: writes are serialized via
    /// `audit_save_lock` and skip redundant writes when a newer revision is already on disk.
    pub fn persist_audit_log_sync(&self) -> Result<(), String> {
        if !self.persist_config {
            return Ok(());
        }
        let mut last_saved_rev = self
            .audit_save_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (rev, bytes) = {
            let log = self.audit_log.lock().unwrap_or_else(|e| e.into_inner());
            if log.revision() <= *last_saved_rev {
                return Ok(());
            }
            log.serialize_for_disk()?
        };
        self.write_audit_bytes_atomic(&bytes)?;
        *last_saved_rev = rev;
        Ok(())
    }

    fn write_audit_bytes_atomic(&self, bytes: &[u8]) -> Result<(), String> {
        validate_dir_chain_no_disallowed_reparse(&self.data_dir)?;
        let audit_path = self.data_dir.join(AUDIT_HISTORY_FILENAME);
        match fs::symlink_metadata(&audit_path) {
            Ok(meta) => {
                if is_disallowed_reparse_path(&audit_path).unwrap_or(true) || !meta.is_file() {
                    return Err(format!(
                        "Refusing to overwrite non-regular or disallowed reparse path: {}",
                        audit_path.display()
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(format!(
                    "Failed inspecting {}: {err}",
                    audit_path.display()
                ));
            }
        }
        if self.running_as_service {
            versyxdesk_core::store::config::atomic_write_bytes_system_admins(&audit_path, bytes)
                .map_err(|e| format!("Failed saving service {AUDIT_HISTORY_FILENAME}: {e}"))?;
        } else {
            versyxdesk_core::store::config::atomic_write_bytes(&audit_path, bytes)
                .map_err(|e| format!("Failed saving {AUDIT_HISTORY_FILENAME}: {e}"))?;
        }
        Ok(())
    }

    fn run_single_flight_audit_persist_loop(&self) {
        struct ReleaseInFlightGuard<'a> {
            flag: &'a AtomicBool,
            armed: bool,
        }
        impl Drop for ReleaseInFlightGuard<'_> {
            fn drop(&mut self) {
                if self.armed {
                    self.flag.store(false, Ordering::Release);
                }
            }
        }
        let mut guard = ReleaseInFlightGuard {
            flag: &self.audit_persist_in_flight,
            armed: true,
        };
        loop {
            if let Err(err) = self.persist_audit_log_sync() {
                tracing::warn!("Failed persisting host session audit history: {err}");
                return;
            }
            // Hold `audit_save_lock` (consistent lock order: `audit_save_lock` -> `audit_log`)
            // to check whether another revision landed while we wrote to disk.
            let last_saved = self
                .audit_save_lock
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let current_rev = self
                .audit_log
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .revision();
            if current_rev <= *last_saved {
                self.audit_persist_in_flight.store(false, Ordering::Release);
                // Re-check once after releasing the flag so a concurrent mutator that bumped
                // `revision` while seeing `in_flight == true` can never be stranded.
                let post_rev = self
                    .audit_log
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .revision();
                if post_rev <= *last_saved {
                    guard.armed = false;
                    return;
                }
                drop(last_saved);
                if self
                    .audit_persist_in_flight
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    guard.armed = false;
                    return;
                }
            }
        }
    }

    /// Schedules a strictly single-flight, coalescing background disk write for `audit-history.json`.
    /// At most one blocking task is ever queued regardless of incoming event burst rate.
    fn schedule_audit_persist(self: &Arc<Self>) {
        if !self.persist_config {
            return;
        }
        if self
            .audit_persist_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let shared = self.clone();
            handle.spawn_blocking(move || {
                shared.run_single_flight_audit_persist_loop();
            });
        } else {
            self.audit_persist_in_flight.store(false, Ordering::Release);
        }
    }

    async fn flush_audit_persist(self: &Arc<Self>) {
        if !self.persist_config {
            return;
        }
        {
            let mut log = self.audit_log.lock().unwrap_or_else(|e| e.into_inner());
            log.promote_throttled_dirty();
        }
        let shared = self.clone();
        match tokio::task::spawn_blocking(move || shared.persist_audit_log_sync()).await {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                tracing::warn!("Failed flushing host session audit history: {err}");
            }
            Err(err) => {
                tracing::warn!("Audit history flush worker panicked: {err}");
            }
        }
    }

    #[cfg(test)]
    pub fn record_audit_session_start(
        self: &Arc<Self>,
        client_name: &str,
        peer_ip: IpAddr,
    ) -> u64 {
        self.record_audit_session_start_with_token(client_name, peer_ip, None, None)
    }

    #[cfg(test)]
    pub fn record_audit_session_start_with_token(
        self: &Arc<Self>,
        client_name: &str,
        peer_ip: IpAddr,
        token_label: Option<&str>,
        token_role: Option<TokenRole>,
    ) -> u64 {
        self.record_audit_session_start_with_token_and_transport(
            client_name,
            peer_ip,
            token_label,
            token_role,
            None,
        )
    }

    pub fn record_audit_session_start_with_token_and_transport(
        self: &Arc<Self>,
        client_name: &str,
        peer_ip: IpAddr,
        token_label: Option<&str>,
        token_role: Option<TokenRole>,
        transport: Option<ActiveTransportKind>,
    ) -> u64 {
        let id = self
            .audit_log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_session_start_with_token_and_transport(
                client_name,
                peer_ip,
                token_label,
                token_role,
                transport,
            );
        self.ui_notify.notify_waiters();
        self.schedule_audit_persist();
        id
    }

    pub fn record_audit_file_received(
        self: &Arc<Self>,
        session_id: u64,
        filename: &str,
        bytes: u64,
    ) {
        let updated = self
            .audit_log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_file_received(session_id, filename, bytes);
        if updated {
            self.ui_notify.notify_waiters();
            self.schedule_audit_persist();
        }
    }

    pub fn record_audit_file_sent(
        self: &Arc<Self>,
        session_id: u64,
        filename: &str,
        bytes: u64,
    ) {
        let updated = self
            .audit_log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_file_sent(session_id, filename, bytes);
        if updated {
            self.ui_notify.notify_waiters();
            self.schedule_audit_persist();
        }
    }

    pub fn record_audit_power_action(self: &Arc<Self>, session_id: u64, action_label: &str) {
        let updated = self
            .audit_log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_power_action(session_id, action_label);
        if updated {
            self.ui_notify.notify_waiters();
            self.schedule_audit_persist();
        }
    }

    pub fn record_audit_shell_started(self: &Arc<Self>, session_id: u64, shell_label: &str) {
        let updated = self
            .audit_log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_shell_started(session_id, shell_label);
        if updated {
            self.ui_notify.notify_waiters();
            self.schedule_audit_persist();
        }
    }

    pub async fn record_audit_power_action_and_flush(
        self: &Arc<Self>,
        session_id: u64,
        action_label: &str,
    ) {
        let updated = self
            .audit_log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_power_action(session_id, action_label);
        if updated {
            self.ui_notify.notify_waiters();
            self.flush_audit_persist().await;
        }
    }

    #[cfg(test)]
    pub fn record_audit_session_end(
        self: &Arc<Self>,
        session_id: u64,
        duration_secs: u64,
        outcome: SessionAuditOutcome,
    ) {
        let updated = self
            .audit_log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_session_end(session_id, duration_secs, outcome);
        if updated {
            self.ui_notify.notify_waiters();
            self.schedule_audit_persist();
        }
    }

    pub async fn record_audit_session_end_and_flush(
        self: &Arc<Self>,
        session_id: u64,
        duration_secs: u64,
        outcome: SessionAuditOutcome,
    ) {
        let updated = self
            .audit_log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_session_end(session_id, duration_secs, outcome);
        if updated {
            self.ui_notify.notify_waiters();
            self.flush_audit_persist().await;
        }
    }

    pub fn record_audit_auth_rejected(
        self: &Arc<Self>,
        peer_ip: IpAddr,
        client_name: &str,
        locked_out: bool,
    ) {
        let should_notify = self
            .audit_log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_auth_rejected(peer_ip, client_name, locked_out);
        if should_notify {
            self.ui_notify.notify_waiters();
            self.schedule_audit_persist();
        } else if let Ok(handle) = tokio::runtime::Handle::try_current()
            && self
                .audit_trailing_flush_armed
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            let shared_bg = self.clone();
            handle.spawn(async move {
                tokio::time::sleep(Duration::from_millis(2500)).await;
                shared_bg
                    .audit_trailing_flush_armed
                    .store(false, Ordering::Release);
                {
                    let mut log = shared_bg
                        .audit_log
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    log.promote_throttled_dirty();
                }
                shared_bg.ui_notify.notify_waiters();
                shared_bg.schedule_audit_persist();
            });
        }
    }

    pub fn record_audit_knock_rejected_with_token(
        self: &Arc<Self>,
        peer_ip: IpAddr,
        client_name: &str,
        timed_out: bool,
        token_label: Option<&str>,
        token_role: Option<TokenRole>,
    ) {
        self.audit_log
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_knock_rejected(peer_ip, client_name, timed_out, token_label, token_role);
        self.ui_notify.notify_waiters();
        self.schedule_audit_persist();
    }

    pub fn pending_knocks_snapshot(&self) -> Vec<ipc::PendingKnockDto> {
        self.pending_knocks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot()
    }

    pub fn respond_to_pending_knock(&self, knock_id: u64, approve: bool) -> bool {
        let handled = self
            .pending_knocks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .respond(knock_id, approve);
        if handled {
            self.ui_notify.notify_waiters();
        }
        handled
    }

    /// Atomically clears completed audit history using write-before-mutate so disk-write errors
    /// never clobber concurrent live sessions, file transfers, power actions, or disconnects.
    pub fn clear_audit_history(&self) -> Result<bool, String> {
        let mut last_saved_rev = self
            .audit_save_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let preview = {
            let mut log = self.audit_log.lock().unwrap_or_else(|e| e.into_inner());
            if !self.persist_config {
                let cleared = log.clear();
                drop(log);
                drop(last_saved_rev);
                if cleared {
                    self.ui_notify.notify_waiters();
                }
                return Ok(cleared);
            }
            match log.serialize_cleared_preview_for_disk()? {
                Some(preview) => preview,
                None => return Ok(false),
            }
        };
        // Persist cleared preview BEFORE mutating in-memory `audit_log`; on I/O failure return
        // immediately without touching any concurrent mutations in memory.
        self.write_audit_bytes_atomic(&preview.bytes)?;

        let (cleared, follow_up) = {
            let mut log = self.audit_log.lock().unwrap_or_else(|e| e.into_inner());
            let pre_clear_rev = log.revision();
            let (cleared, new_rev, has_throttled_dirty) =
                log.clear_completed_ids(&preview.cleared_ids);
            if pre_clear_rev == preview.pre_rev && !has_throttled_dirty {
                *last_saved_rev = new_rev;
                (cleared, None)
            } else {
                (cleared, log.serialize_for_disk().ok())
            }
        };
        if let Some((follow_rev, follow_bytes)) = follow_up {
            match self.write_audit_bytes_atomic(&follow_bytes) {
                Ok(()) => *last_saved_rev = follow_rev,
                Err(err) => {
                    tracing::warn!("Failed persisting post-clear concurrent audit updates: {err}");
                }
            }
        }
        drop(last_saved_rev);
        if cleared {
            self.ui_notify.notify_waiters();
        }
        Ok(cleared)
    }

    pub fn set_allow_input(&self, allow: bool) {
        self.allow_input.store(allow, Ordering::SeqCst);
        if !allow {
            self.input.release_all();
            let unplugged = self.gamepad_manager.unplug_all();
            let status = self.gamepad_manager.build_status_payload(
                false,
                if unplugged > 0 {
                    Some(format!(
                        "Remote input disabled ({unplugged} virtual gamepad(s) disconnected)."
                    ))
                } else {
                    None
                },
                None,
            );
            let _ = self.gamepad_status_tx.send((None, status));
        } else if self.allow_gamepad.load(Ordering::Acquire) {
            let status = self.gamepad_manager.build_status_payload(true, None, None);
            let _ = self.gamepad_status_tx.send((None, status));
        }
    }

    pub fn set_allow_clipboard(&self, allow: bool) {
        if allow {
            // Discard anything copied locally while clipboard sharing was disabled so it is never
            // retroactively broadcast when the user re-enables clipboard sharing.
            self.clipboard.discard_pending_local_change();
        }
        self.allow_clipboard.store(allow, Ordering::SeqCst);
        self.wake_clipboard_watcher();
    }

    pub fn set_allow_files(&self, allow: bool) {
        self.allow_files.store(allow, Ordering::SeqCst);
        let _ = self.allow_files_tx.send(allow);
        let effective_browser = allow && self.allow_file_browser.load(Ordering::Acquire);
        let _ = self.file_browser_policy_tx.send(effective_browser);
    }

    pub fn wake_clipboard_watcher(&self) {
        let (lock, cvar) = &*self.clipboard_wake;
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        cvar.notify_all();
    }

    pub fn wake_audio_capture(&self) {
        let (lock, cvar) = &*self.audio_wake;
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        cvar.notify_all();
    }

    pub fn wake_telemetry_sampler(&self) {
        let (lock, cvar) = &*self.telemetry_wake;
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        cvar.notify_all();
    }

    pub fn set_allow_audio(&self, allow: bool) {
        // Update `allow_audio` inside `audio_status_tx`'s internal lock so `publish_audio_capture_status`
        // can never overwrite a fresh toggle with a stale `allowed` value (eliminating TOCTOU).
        self.audio_status_tx.send_if_modified(|cur| {
            self.allow_audio.store(allow, Ordering::SeqCst);
            let next = AudioStatusPayload {
                allowed: allow,
                active: allow && cur.active,
                message: if allow {
                    None
                } else {
                    Some("System audio blocked on host".into())
                },
            };
            if *cur == next {
                false
            } else {
                *cur = next;
                true
            }
        });
        self.wake_audio_capture();
    }

    pub fn publish_audio_capture_status(&self, active: bool, message: Option<String>) {
        // Read `allow_audio` inside `audio_status_tx`'s lock so status strictly mirrors permission state.
        self.audio_status_tx.send_if_modified(|cur| {
            let allowed = self.allow_audio.load(Ordering::Acquire);
            let next = AudioStatusPayload {
                allowed,
                active: allowed && active,
                message: if allowed {
                    message.clone()
                } else {
                    Some("System audio blocked on host".into())
                },
            };
            if *cur == next {
                false
            } else {
                *cur = next;
                true
            }
        });
    }

    pub fn set_allow_ui_automation(&self, allow: bool) {
        self.allow_ui_automation.store(allow, Ordering::SeqCst);
    }

    pub fn host_install_mode(&self) -> Option<&'static str> {
        if self.running_as_service {
            Some("service")
        } else if self.remote_update_eligible {
            Some("standalone")
        } else {
            None
        }
    }

    pub fn current_language(&self) -> versyxdesk_core::i18n::LanguagePreference {
        *self.language.read().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_language(
        &self,
        language: versyxdesk_core::i18n::LanguagePreference,
    ) -> Result<versyxdesk_core::i18n::LanguagePreference, String> {
        let language = language
            .validate_for_write(versyxdesk_core::i18n::is_pseudo_locale_allowed())
            .map_err(|msg| msg.to_string())?;
        let mut cfg = self
            .config_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let prev = cfg.language;
        cfg.language = language;
        let json = match serialize_host_config_for_disk(&cfg) {
            Ok(j) => j,
            Err(err) => {
                cfg.language = prev;
                return Err(err);
            }
        };
        if let Err(err) = self.persist_config_json(json.as_bytes()) {
            cfg.language = prev;
            return Err(err);
        }
        *self.language.write().unwrap_or_else(|e| e.into_inner()) = language;
        drop(cfg);
        let resolved =
            versyxdesk_core::i18n::resolve_runtime_language(language, self.os_detected_locale);
        self.curtain_manager.set_language(resolved);
        self.ui_notify.notify_waiters();
        Ok(language)
    }

    fn persist_config_json(&self, json: &[u8]) -> Result<(), String> {
        if !self.persist_config {
            return Ok(());
        }
        let cfg_path = self.data_dir.join("host.json");
        if self.running_as_service {
            versyxdesk_core::store::config::atomic_write_bytes_system_admins(&cfg_path, json)
                .map_err(|e| format!("Failed saving service host.json: {e}"))?;
        } else {
            // `atomic_write_bytes` restricts the temp file ACL BEFORE writing the plaintext token
            // and calls `sync_all()` before atomically replacing `host.json`.
            versyxdesk_core::store::config::atomic_write_bytes(&cfg_path, json)
                .map_err(|e| format!("Failed saving host.json: {e}"))?;
        }
        Ok(())
    }

    /// Synchronizes `allowRemoteUpdate` and `allowDiscovery` in `host.json` from the latest
    /// in-memory atomics while holding `config_snapshot` (serializing concurrent disk writes so
    /// out-of-order background saves can never regress a newer toggle).
    pub fn persist_policy_from_atomics(&self) -> Result<(), String> {
        let allow_remote_update = self.allow_remote_update.load(Ordering::Acquire);
        let allow_discovery = self.allow_discovery.load(Ordering::Acquire);
        let allow_power_actions = self.allow_power_actions.load(Ordering::Acquire);
        let allow_display_resize = self.allow_display_resize.load(Ordering::Acquire);
        let allow_privacy_curtain = self.allow_privacy_curtain.load(Ordering::Acquire);
        let require_approval_to_connect = self.require_approval_to_connect.load(Ordering::Acquire);
        let allow_attended_support = self.allow_attended_support.load(Ordering::Acquire);
        let allow_remote_shell = self.allow_remote_shell.load(Ordering::Acquire);
        let allow_file_browser = self.allow_file_browser.load(Ordering::Acquire);
        let allow_gamepad = self.allow_gamepad.load(Ordering::Acquire);
        let allow_quic = self.allow_quic.load(Ordering::Acquire);
        let mut cfg = self
            .config_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        cfg.allow_remote_update = allow_remote_update;
        cfg.allow_discovery = allow_discovery;
        cfg.allow_power_actions = allow_power_actions;
        cfg.allow_display_resize = allow_display_resize;
        cfg.allow_privacy_curtain = allow_privacy_curtain;
        cfg.require_approval_to_connect = require_approval_to_connect;
        cfg.allow_attended_support = allow_attended_support;
        cfg.allow_remote_shell = allow_remote_shell;
        cfg.allow_file_browser = allow_file_browser;
        cfg.allow_gamepad = allow_gamepad;
        cfg.allow_quic = allow_quic;
        let json = serialize_host_config_for_disk(&cfg)?;
        self.persist_config_json(json.as_bytes())
    }

    pub fn set_allow_remote_update(&self, allow: bool) {
        self.allow_remote_update.store(allow, Ordering::SeqCst);
        if let Err(err) = self.persist_policy_from_atomics() {
            tracing::warn!("Failed persisting allowRemoteUpdate={allow}: {err}");
        }
        tracing::info!("Remote host self-update policy set to {allow}");
    }

    pub fn set_allow_discovery(&self, allow: bool) {
        self.allow_discovery.store(allow, Ordering::SeqCst);
        if let Err(err) = self.persist_policy_from_atomics() {
            tracing::warn!("Failed persisting allowDiscovery={allow}: {err}");
        }
        self.discovery_notify.notify_waiters();
        tracing::info!("LAN mDNS discovery policy set to {allow}");
    }

    pub fn broadcast_power_action_policy(&self, allow: bool) {
        let _ = self
            .power_action_policy_tx
            .send(PowerActionResultPayload {
                request_id: 0,
                action: PowerActionKind::Lock,
                ok: true,
                message: String::new(),
                error: None,
                code: None,
                power_actions_allowed: Some(allow),
            });
    }

    pub fn set_allow_power_actions(&self, allow: bool) {
        self.allow_power_actions.store(allow, Ordering::SeqCst);
        if let Err(err) = self.persist_policy_from_atomics() {
            tracing::warn!("Failed persisting allowPowerActions={allow}: {err}");
        }
        self.broadcast_power_action_policy(allow);
        tracing::info!("Remote power actions policy set to {allow}");
    }

    pub fn set_allow_display_resize(&self, allow: bool) {
        self.allow_display_resize.store(allow, Ordering::SeqCst);
        if let Err(err) = self.persist_policy_from_atomics() {
            tracing::warn!("Failed persisting allowDisplayResize={allow}: {err}");
        }
        let notice = self.display_manager.build_policy_update_notice(allow);
        let _ = self.display_mode_event_tx.send(notice);
        tracing::info!("Remote display resize policy set to {allow}");
    }

    /// Synchronizes Privacy Curtain persistence, teardown, and client status broadcast from the
    /// latest `allow_privacy_curtain` atomic under `privacy_curtain_policy_lock` so rapid Host
    /// Card toggles can never apply out-of-order.
    pub fn sync_privacy_curtain_policy_from_atomic(&self) -> Result<(), String> {
        let _guard = self
            .privacy_curtain_policy_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let allow = self.allow_privacy_curtain.load(Ordering::Acquire);
        let persist_res = self.persist_policy_from_atomics();
        let disabled = if !allow {
            self.curtain_manager.disable()
        } else {
            false
        };
        let status = self.curtain_manager.build_status_payload(
            allow,
            if disabled {
                Some("Privacy Curtain disabled by host policy.".into())
            } else {
                None
            },
            None,
        );
        let _ = self.privacy_curtain_status_tx.send(status);
        self.ui_notify.notify_waiters();
        tracing::info!("Privacy Curtain policy set to {allow}");
        persist_res
    }

    pub fn apply_privacy_curtain_policy(&self, allow: bool) -> Result<(), String> {
        self.allow_privacy_curtain.store(allow, Ordering::SeqCst);
        self.sync_privacy_curtain_policy_from_atomic()
    }

    pub fn set_allow_privacy_curtain(&self, allow: bool) {
        if let Err(err) = self.apply_privacy_curtain_policy(allow) {
            tracing::warn!("Failed persisting allowPrivacyCurtain={allow}: {err}");
        }
    }

    pub fn set_require_approval_to_connect(&self, require: bool) {
        self.require_approval_to_connect
            .store(require, Ordering::SeqCst);
        if let Err(err) = self.persist_policy_from_atomics() {
            tracing::warn!("Failed persisting requireApprovalToConnect={require}: {err}");
        }
        self.ui_notify.notify_waiters();
        tracing::info!("Attended Knock-to-Connect policy set to {require}");
    }

    pub fn set_allow_attended_support(&self, allow: bool) {
        self.allow_attended_support.store(allow, Ordering::SeqCst);
        if let Err(err) = self.persist_policy_from_atomics() {
            tracing::warn!("Failed persisting allowAttendedSupport={allow}: {err}");
        }
        let cleared_broadcast = !allow
            && self
                .annotation_manager
                .clear(Some("Attended support disabled by host owner.".into()));
        if !cleared_broadcast {
            let status = self.annotation_manager.snapshot(allow);
            let _ = self.annotation_status_tx.send(status);
            self.ui_notify.notify_waiters();
        }
        tracing::info!("Attended Support (annotations & chat) policy set to {allow}");
    }

    /// Serializes Remote Shell policy persistence, instant kill-all teardown, and live client
    /// policy broadcast from the latest `allow_remote_shell` atomic so rapid Host Card toggles
    /// never apply out of order.
    pub fn sync_remote_shell_policy_from_atomic(&self) -> Result<(), String> {
        let _guard = self
            .m15_policy_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let allow = self.allow_remote_shell.load(Ordering::Acquire);
        let persist_res = self.persist_policy_from_atomics();
        let killed = if !allow {
            self.shell_registry
                .terminate_all("Remote shell disabled by host policy.")
        } else {
            0
        };
        let msg = if allow {
            Some("Remote shell enabled by host owner.".to_string())
        } else if killed > 0 {
            Some(format!(
                "Remote shell disabled by host owner ({killed} active shell(s) terminated)."
            ))
        } else {
            Some("Remote shell disabled by host owner.".to_string())
        };
        let _ = self
            .shell_policy_tx
            .send(ShellEventPayload::PolicyChanged {
                allowed: allow,
                message: msg,
            });
        self.ui_notify.notify_waiters();
        tracing::info!("Remote shell (ConPTY) policy set to {allow} (terminated={killed})");
        persist_res
    }

    pub fn set_allow_remote_shell(&self, allow: bool) {
        self.allow_remote_shell.store(allow, Ordering::SeqCst);
        if let Err(err) = self.sync_remote_shell_policy_from_atomic() {
            tracing::warn!("Failed persisting allowRemoteShell={allow}: {err}");
        }
    }

    /// Serializes Remote File Browser policy persistence and live client policy broadcast from
    /// the latest `allow_file_browser` atomic so rapid Host Card toggles never apply out of order.
    pub fn sync_file_browser_policy_from_atomic(&self) -> Result<(), String> {
        let _guard = self
            .m15_policy_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let allow = self.allow_file_browser.load(Ordering::Acquire);
        let persist_res = self.persist_policy_from_atomics();
        let effective = allow && self.allow_files.load(Ordering::Acquire);
        let _ = self.file_browser_policy_tx.send(effective);
        self.ui_notify.notify_waiters();
        tracing::info!("Remote file browser policy set to {allow}");
        persist_res
    }

    pub fn set_allow_file_browser(&self, allow: bool) {
        self.allow_file_browser.store(allow, Ordering::SeqCst);
        if let Err(err) = self.sync_file_browser_policy_from_atomic() {
            tracing::warn!("Failed persisting allowFileBrowser={allow}: {err}");
        }
    }

    /// Serializes virtual gamepad policy persistence, live ViGEmBus driver re-probe, instant
    /// unplug-all teardown when disabled, and `0x4C GamepadStatus` broadcast so rapid Host Card
    /// toggles never apply out of order.
    pub fn sync_gamepad_policy_from_atomic(&self) -> Result<(), String> {
        let _guard = self
            .gamepad_policy_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let allow = self.allow_gamepad.load(Ordering::Acquire);
        let persist_res = self.persist_policy_from_atomics();
        let unplugged = if !allow {
            self.gamepad_manager.unplug_all()
        } else {
            let _ = self.gamepad_manager.refresh_driver_available();
            0
        };
        let effective = allow && self.allow_input.load(Ordering::Acquire);
        let msg = if allow {
            Some("Virtual gamepad enabled by host owner.".to_string())
        } else if unplugged > 0 {
            Some(format!(
                "Virtual gamepad disabled by host owner ({unplugged} controller(s) disconnected)."
            ))
        } else {
            Some("Virtual gamepad disabled by host owner.".to_string())
        };
        let status = self
            .gamepad_manager
            .build_status_payload(effective, msg, None);
        let _ = self.gamepad_status_tx.send((None, status));
        self.ui_notify.notify_waiters();
        tracing::info!("Virtual gamepad policy set to {allow} (unplugged={unplugged})");
        persist_res
    }

    pub fn set_allow_gamepad(&self, allow: bool) {
        self.allow_gamepad.store(allow, Ordering::SeqCst);
        if let Err(err) = self.sync_gamepad_policy_from_atomic() {
            tracing::warn!("Failed persisting allowGamepad={allow}: {err}");
        }
    }

    /// Returns selectable LAN / Tailscale / loopback IPv4 pairing options for Host Card QR
    /// popovers, cached for 5 seconds so 1 Hz snapshots never re-scan adapters.
    pub fn pairing_addresses_snapshot(
        &self,
    ) -> Vec<versyxdesk_core::desktop::discovery::PairingAddressOption> {
        let now = Instant::now();
        if let Ok(cache) = self.cached_pairing_addresses.lock()
            && let Some((ref list, cached_at)) = *cache
            && now.saturating_duration_since(cached_at) < Duration::from_secs(5)
        {
            return list.clone();
        }
        let fresh =
            versyxdesk_core::desktop::discovery::enumerate_host_pairing_addresses(self.listen_addr);
        if let Ok(mut cache) = self.cached_pairing_addresses.lock() {
            *cache = Some((fresh.clone(), now));
        }
        fresh
    }

    pub fn set_allow_quic(&self, allow: bool) {
        self.allow_quic.store(allow, Ordering::SeqCst);
        if let Err(err) = self.persist_policy_from_atomics() {
            tracing::warn!("Failed persisting allowQuic={allow}: {err}");
        }
        self.quic_notify.notify_waiters();
        self.ui_notify.notify_waiters();
        tracing::info!("QUIC UDP transport policy set to {allow}");
    }

    pub fn clear_annotations_now(&self, reason: Option<String>) -> bool {
        // `annotation_manager.clear(reason)` already invokes the registered status callback
        // (broadcasting `0x47 AnnotationStatus` and waking `ui_notify`) when `was_active == true`.
        let was_active = self.annotation_manager.clear(reason);
        if !was_active {
            self.ui_notify.notify_waiters();
        }
        was_active
    }

    pub fn support_chat_snapshot(&self) -> (Vec<SupportChatEventPayload>, u32) {
        let guard = self.support_chat.lock().unwrap_or_else(|e| e.into_inner());
        (
            guard.messages.iter().cloned().collect(),
            guard.unread_from_clients,
        )
    }

    pub fn mark_support_chat_read(&self) {
        let mut changed = false;
        if let Ok(mut guard) = self.support_chat.lock()
            && guard.unread_from_clients > 0
        {
            guard.unread_from_clients = 0;
            changed = true;
        }
        if changed {
            self.ui_notify.notify_waiters();
        }
    }

    pub fn clear_support_chat(&self) -> bool {
        let mut guard = self.support_chat.lock().unwrap_or_else(|e| e.into_inner());
        let had = !guard.messages.is_empty() || guard.unread_from_clients > 0;
        guard.messages.clear();
        guard.unread_from_clients = 0;
        drop(guard);
        if had {
            self.ui_notify.notify_waiters();
        }
        had
    }

    pub fn send_host_support_chat(&self, raw_text: String) -> Result<SupportChatEventPayload, String> {
        if !self.allow_attended_support.load(Ordering::Acquire) {
            return Err("Attended support chat is disabled in Host Access settings.".into());
        }
        let clean = sanitize_support_chat_text(&raw_text, MAX_SUPPORT_CHAT_TEXT_CHARS);
        if clean.is_empty() {
            return Err("Chat message cannot be empty.".into());
        }
        let ev = {
            let mut guard = self.support_chat.lock().unwrap_or_else(|e| e.into_inner());
            guard.unread_from_clients = 0;
            guard.push_message(SupportChatSender::Host, self.host_name.clone(), clean, None)
        };
        let _ = self.support_chat_tx.send(ev.clone());
        self.ui_notify.notify_waiters();
        Ok(ev)
    }

    fn receive_client_support_chat(
        &self,
        client_id: u64,
        fallback_name: &str,
        msg: SupportChatMessagePayload,
    ) -> Result<SupportChatEventPayload, String> {
        if !self.allow_attended_support.load(Ordering::Acquire) {
            return Err("Attended support chat is disabled on this host.".into());
        }
        let validated = msg.validated()?;
        let sender_name = fallback_name.trim();
        let display_name = if sender_name.is_empty() {
            "Remote Support".to_string()
        } else {
            sender_name.chars().take(48).collect()
        };
        let ev = {
            let mut guard = self.support_chat.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.check_and_record_client_rate(client_id, Instant::now()) {
                return Err("Support chat rate limit exceeded (max 20 messages per 10 seconds).".into());
            }
            guard.push_message(
                SupportChatSender::Client,
                display_name,
                validated.text,
                validated.client_msg_id,
            )
        };
        let _ = self.support_chat_tx.send(ev.clone());
        self.ui_notify.notify_waiters();
        Ok(ev)
    }

    pub fn disable_privacy_curtain_now(&self, reason: &str) -> bool {
        let was_active = self.curtain_manager.disable();
        let allow = self.allow_privacy_curtain.load(Ordering::Acquire);
        if was_active {
            let status = self.curtain_manager.build_status_payload(
                allow,
                Some(reason.to_string()),
                None,
            );
            let _ = self.privacy_curtain_status_tx.send(status);
            self.ui_notify.notify_waiters();
        }
        was_active
    }

    pub fn update_headless_display_status(&self, status: HeadlessDisplayStatus) {
        let clean = status.sanitized();
        let mut changed = false;
        if let Ok(mut slot) = self.headless_display.write()
            && *slot != clean
        {
            *slot = clean;
            changed = true;
        }
        if changed {
            self.ui_notify.notify_waiters();
        }
    }

    pub fn set_pause_screen(&self, paused: bool) {
        self.pause_screen.store(paused, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(crate) fn new_test_fixture() -> Self {
        let (clipboard_tx, _) = broadcast::channel::<String>(4);
        let (clipboard_image_tx, _) = broadcast::channel::<Arc<NativeClipboardImage>>(2);
        let (audio_tx, _) = broadcast::channel::<Arc<NativeAudioFrame>>(4);
        let (audio_status_tx, _) = watch::channel(AudioStatusPayload {
            allowed: true,
            active: false,
            message: None,
        });
        let (telemetry_tx, _) = watch::channel::<Option<HostTelemetryPayload>>(None);
        let (remote_update_status_tx, _) = broadcast::channel::<HostUpdateStatusPayload>(16);
        let (display_mode_event_tx, _) = broadcast::channel::<DisplayModeResponsePayload>(16);
        let (privacy_curtain_status_tx, _) = broadcast::channel::<PrivacyCurtainStatusPayload>(16);
        let (annotation_status_tx, _) = broadcast::channel::<AnnotationStatusPayload>(16);
        let (support_chat_tx, _) = broadcast::channel::<SupportChatEventPayload>(64);
        let (power_action_policy_tx, _) = broadcast::channel::<PowerActionResultPayload>(16);
        let (shell_policy_tx, _) = broadcast::channel::<ShellEventPayload>(16);
        let (file_browser_policy_tx, _) = broadcast::channel::<bool>(16);
        let (gamepad_status_tx, _) =
            broadcast::channel::<(Option<u64>, GamepadStatusPayload)>(32);
        let (disconnect_tx, _) = broadcast::channel::<DisconnectSignal>(32);
        let (shutdown_tx, _) = watch::channel(false);
        let (allow_files_tx, _) = watch::channel(true);
        Self {
            host_name: "TEST-HOST".into(),
            connect_ip: RwLock::new("192.0.2.10".into()),
            cached_pairing_addresses: Mutex::new(None),
            listen_port: 14685,
            listen_addr: SocketAddr::from(([127, 0, 0, 1], 14685)),
            cert_fp: "AA:BB:CC".into(),
            data_dir: std::env::temp_dir(),
            log_path: std::env::temp_dir().join("versyxdesk-test-host.log"),
            transfers_dir: std::env::temp_dir(),
            transfers_dir_explicit: true,
            cached_user_transfers_dir: Mutex::new(None),
            fps: 60,
            monitors: RwLock::new(Vec::new()),
            running_as_service: false,
            shutdown_privilege_available: true,
            remote_update_eligible: false,
            relaunch_args: Vec::new(),
            hidden_in_tray: Arc::new(AtomicBool::new(false)),
            active_desktop_name: RwLock::new("Default".into()),
            headless_display: RwLock::new(HeadlessDisplayStatus::default()),
            display_manager: Arc::new(display::HostDisplayManager::new()),
            display_mode_event_tx,
            display_reinit_gen: Arc::new(AtomicU64::new(0)),
            curtain_manager: Arc::new(curtain::HostCurtainManager::new()),
            privacy_curtain_status_tx,
            privacy_curtain_policy_lock: Mutex::new(()),
            annotation_manager: Arc::new(annotations::HostAnnotationManager::new()),
            annotation_status_tx,
            support_chat: Mutex::new(SupportChatState::default()),
            support_chat_tx,
            power_action_policy_tx,
            shell_registry: Arc::new(shell::HostShellRegistry::new()),
            shell_policy_tx,
            file_browser_policy_tx,
            gamepad_manager: gamepad::GamepadManager::new(),
            gamepad_worker: GamepadWorkerHandle::new(),
            gamepad_status_tx,
            gamepad_policy_lock: Mutex::new(()),
            m15_policy_lock: Mutex::new(()),
            pending_knocks: Mutex::new(PendingKnockManager::default()),
            access_token: RwLock::new("VXD-DEMO-1111-2222-3333".into()),
            scoped_tokens: RwLock::new(Vec::new()),
            os_detected_locale: versyxdesk_core::i18n::Locale::En,
            language: RwLock::new(versyxdesk_core::i18n::LanguagePreference::System),
            token_epoch: AtomicU64::new(1),
            config_snapshot: Mutex::new(HostAgentConfig {
                bind: "127.0.0.1".into(),
                port: 14685,
                token: "VXD-DEMO-1111-2222-3333".into(),
                fps: 60,
                transfers_dir: None,
                allow_audio: true,
                allow_telemetry: true,
                allow_ui_automation: true,
                allow_remote_update: false,
                allow_discovery: true,
                allow_power_actions: false,
                allow_display_resize: false,
                allow_privacy_curtain: false,
                require_approval_to_connect: false,
                allow_attended_support: true,
                allow_remote_shell: false,
                allow_file_browser: false,
                allow_gamepad: false,
                allow_quic: true,
                scoped_tokens: Vec::new(),
                language: versyxdesk_core::i18n::LanguagePreference::System,
            }),
            persist_config: false,
            cert_sha256: [0u8; 32],
            default_monitor: 0,
            input: InputThreadHandle::spawn(false),
            uia: UiAutomationHandle::spawn(),
            clipboard: HostClipboardSync::new_for_tests(),
            clipboard_tx,
            clipboard_image_tx,
            clipboard_image_listeners: Arc::new(AtomicU64::new(0)),
            clipboard_wake: Arc::new((Mutex::new(()), Condvar::new())),
            audio_tx,
            audio_status_tx,
            audio_listeners: Arc::new(AtomicU64::new(0)),
            audio_wake: Arc::new((Mutex::new(()), Condvar::new())),
            telemetry_tx,
            telemetry_listeners: Arc::new(AtomicU64::new(0)),
            telemetry_wake: Arc::new((Mutex::new(()), Condvar::new())),
            remote_update_status_tx,
            remote_update_in_progress: Arc::new(AtomicBool::new(false)),
            power_action_in_progress: Arc::new(AtomicBool::new(false)),
            restart_exit_requested: AtomicBool::new(false),
            active_clients: AtomicU64::new(0),
            next_client_id: AtomicU64::new(1),
            connected_clients: Mutex::new(Vec::new()),
            preauth_sem: Arc::new(Semaphore::new(MAX_PREAUTH_CONCURRENT)),
            client_sem: Arc::new(Semaphore::new(MAX_AUTHENTICATED_CLIENTS)),
            auth_limiter: Mutex::new(AuthRateLimiter::default()),
            audit_log: Mutex::new(AuditLog::default()),
            audit_save_lock: Mutex::new(0),
            audit_persist_in_flight: AtomicBool::new(false),
            audit_trailing_flush_armed: AtomicBool::new(false),
            allow_input: Arc::new(AtomicBool::new(true)),
            allow_clipboard: Arc::new(AtomicBool::new(true)),
            allow_files: AtomicBool::new(true),
            allow_files_tx,
            allow_audio: Arc::new(AtomicBool::new(true)),
            allow_telemetry: Arc::new(AtomicBool::new(true)),
            allow_ui_automation: Arc::new(AtomicBool::new(true)),
            allow_remote_update: Arc::new(AtomicBool::new(false)),
            allow_discovery: Arc::new(AtomicBool::new(true)),
            allow_power_actions: Arc::new(AtomicBool::new(false)),
            allow_display_resize: Arc::new(AtomicBool::new(false)),
            allow_privacy_curtain: Arc::new(AtomicBool::new(false)),
            require_approval_to_connect: Arc::new(AtomicBool::new(false)),
            allow_attended_support: Arc::new(AtomicBool::new(true)),
            allow_remote_shell: Arc::new(AtomicBool::new(false)),
            allow_file_browser: Arc::new(AtomicBool::new(false)),
            allow_gamepad: Arc::new(AtomicBool::new(false)),
            allow_quic: Arc::new(AtomicBool::new(true)),
            quic_active: Arc::new(AtomicBool::new(false)),
            pause_screen: Arc::new(AtomicBool::new(false)),
            disconnect_tx,
            shutdown_tx,
            discovery_notify: Arc::new(Notify::new()),
            quic_notify: Arc::new(Notify::new()),
            ui_notify: Arc::new(Notify::new()),
        }
    }

    pub fn rotate_access_token(&self) -> Result<String, String> {
        self.regenerate_token()
    }

    pub fn regenerate_token(&self) -> Result<String, String> {
        let next = generate_readable_token();
        {
            let mut cfg = self
                .config_snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let prev = std::mem::replace(&mut cfg.token, next.clone());
            let json = match serialize_host_config_for_disk(&cfg) {
                Ok(j) => j,
                Err(e) => {
                    cfg.token = prev;
                    return Err(e);
                }
            };
            if let Err(err) = self.persist_config_json(json.as_bytes()) {
                cfg.token = prev;
                return Err(err);
            }
        }
        {
            let mut tok_guard = self
                .access_token
                .write()
                .unwrap_or_else(|e| e.into_inner());
            *tok_guard = next.clone();
            // Bump `token_epoch` WHILE HOLDING `access_token.write()` and BEFORE denying pending
            // knocks so no in-flight handshake can observe `(old_token, new_epoch)` or approve a
            // Knock after rotation (anti-TOCTOU).
            self.token_epoch.fetch_add(1, Ordering::SeqCst);
        }
        self.pending_knocks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .deny_by_token_id(OWNER_TOKEN_ID);
        // Rotating the primary Owner token disconnects only Owner-authenticated sessions,
        // leaving active scoped/guest tokens untouched until revoked or expired.
        let _ = self.disconnect_tx.send(DisconnectSignal::for_token(
            OWNER_TOKEN_ID,
            HostDisconnectKind::TokenRevoked,
        ));
        self.ui_notify.notify_waiters();
        tracing::info!("Regenerated primary owner access token via Host UI");
        Ok(next)
    }

    pub fn format_pairing_uri_for_token(&self, token: &str) -> Result<String, String> {
        use versyxdesk_core::desktop::discovery::{
            PairingUri, format_pairing_uri, normalize_cert_fingerprint_hex,
        };
        format_pairing_uri(&PairingUri {
            host: self.current_connect_ip(),
            port: self.listen_port,
            name: Some(self.host_name.clone()),
            token: Some(token.to_string()),
            fingerprint: normalize_cert_fingerprint_hex(&self.cert_fp),
            ..Default::default()
        })
    }

    /// Creates a new scoped / expiring guest access token, persists it atomically (DPAPI-sealed)
    /// into `host.json`, and returns `(created_token, pairing_uri)`.
    pub fn create_scoped_token(
        &self,
        label: String,
        role: TokenRole,
        mut permissions: TokenPermissions,
        ttl_minutes: Option<u64>,
        max_uses: Option<u32>,
    ) -> Result<(ScopedAccessToken, String), String> {
        if role == TokenRole::Owner {
            return Err("Primary Owner token cannot be created as a scoped token.".into());
        }
        // Fail-closed invariant: Remote ConPTY Shell, Remote File Browser, and Virtual Gamepad
        // are strictly primary Owner-only and human-only — never grant them to any scoped/guest/AI
        // token regardless of IPC payload.
        permissions.allow_remote_shell = false;
        permissions.allow_file_browser = false;
        permissions.allow_gamepad = false;
        let now = chrono::Utc::now();
        let clean_label = sanitize_token_label(&label, role.label());
        let expires_at = match ttl_minutes {
            Some(0) => return Err("Token expiry must be at least 1 minute.".into()),
            Some(mins) => {
                let clamped = mins.min(525_600);
                Some(
                    (now + chrono::Duration::minutes(clamped as i64))
                        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                )
            }
            None => None,
        };
        let clean_max_uses = match max_uses {
            Some(0) => return Err("Max uses must be at least 1.".into()),
            Some(m) => Some(m.min(10_000)),
            None => None,
        };

        let mut new_id = generate_scoped_token_id();
        let created = {
            let mut cfg = self
                .config_snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let prev_tokens = cfg.scoped_tokens.clone();
            // Prune already-revoked, expired, or exhausted entries so stale links do not block new ones.
            cfg.scoped_tokens.retain(|t| t.is_active_at(now));
            if cfg.scoped_tokens.len() >= MAX_SCOPED_TOKENS {
                cfg.scoped_tokens = prev_tokens;
                return Err(format!(
                    "Maximum of {MAX_SCOPED_TOKENS} active scoped tokens reached. Revoke an unused token first."
                ));
            }
            while cfg.scoped_tokens.iter().any(|t| t.id == new_id) || new_id == OWNER_TOKEN_ID {
                new_id = generate_scoped_token_id();
            }
            let token_secret = generate_readable_token();
            let entry = ScopedAccessToken {
                id: new_id,
                label: clean_label,
                token: token_secret,
                role,
                permissions,
                created_at: now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                expires_at,
                max_uses: clean_max_uses,
                use_count: 0,
                revoked: false,
            };
            cfg.scoped_tokens.push(entry.clone());
            let json = match serialize_host_config_for_disk(&cfg) {
                Ok(j) => j,
                Err(err) => {
                    cfg.scoped_tokens = prev_tokens;
                    return Err(err);
                }
            };
            if let Err(err) = self.persist_config_json(json.as_bytes()) {
                cfg.scoped_tokens = prev_tokens;
                return Err(err);
            }
            let updated_list = cfg.scoped_tokens.clone();
            let mut live = self
                .scoped_tokens
                .write()
                .unwrap_or_else(|e| e.into_inner());
            *live = updated_list;
            entry
        };

        let uri = self.format_pairing_uri_for_token(&created.token)?;
        self.ui_notify.notify_waiters();
        tracing::info!(
            "Created scoped access token {} ({}, role={:?})",
            created.id,
            created.label,
            created.role
        );
        Ok((created, uri))
    }

    /// Revokes a scoped access token by ID, removes it from `host.json`, denies any pending knocks
    /// authenticated with that token, and immediately disconnects only sessions using that token.
    pub fn revoke_scoped_token(&self, token_id: &str) -> Result<bool, String> {
        if token_id == OWNER_TOKEN_ID {
            return Err("Use Rotate Token to replace the primary Owner access token.".into());
        }
        let removed = {
            let mut cfg = self
                .config_snapshot
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let prev_tokens = cfg.scoped_tokens.clone();
            let before = cfg.scoped_tokens.len();
            cfg.scoped_tokens.retain(|t| t.id != token_id);
            let did_remove = cfg.scoped_tokens.len() != before;
            if did_remove {
                let json = match serialize_host_config_for_disk(&cfg) {
                    Ok(j) => j,
                    Err(err) => {
                        cfg.scoped_tokens = prev_tokens;
                        return Err(err);
                    }
                };
                if let Err(err) = self.persist_config_json(json.as_bytes()) {
                    cfg.scoped_tokens = prev_tokens;
                    return Err(err);
                }
                let updated_list = cfg.scoped_tokens.clone();
                let mut live = self
                    .scoped_tokens
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                *live = updated_list;
            }
            did_remove
        };
        if removed {
            self.pending_knocks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .deny_by_token_id(token_id);
            let _ = self.disconnect_tx.send(DisconnectSignal::for_token(
                token_id.to_string(),
                HostDisconnectKind::TokenRevoked,
            ));
            self.ui_notify.notify_waiters();
            tracing::info!("Revoked scoped access token {token_id}");
        }
        Ok(removed)
    }

    /// Returns `(pairing_uri, raw_token)` for an active scoped token on explicit host owner request.
    pub fn scoped_token_pairing_uri(&self, token_id: &str) -> Result<(String, String), String> {
        let now = chrono::Utc::now();
        let token_secret = {
            let live = self
                .scoped_tokens
                .read()
                .unwrap_or_else(|e| e.into_inner());
            live.iter()
                .find(|t| t.id == token_id && t.is_active_at(now))
                .map(|t| t.token.clone())
        };
        let Some(secret) = token_secret else {
            return Err("Scoped access token was not found, expired, or revoked.".into());
        };
        let uri = self.format_pairing_uri_for_token(&secret)?;
        Ok((uri, secret))
    }

    /// Returns non-secret metadata for all currently active scoped tokens (never exposes raw tokens).
    /// Exhausted single-use tokens remain visible only while a session authenticated with them is
    /// still live (so the owner can revoke/kick it), and disappear automatically once disconnected.
    pub fn scoped_tokens_snapshot(&self) -> Vec<ipc::ScopedTokenDto> {
        let now = chrono::Utc::now();
        let clients = self.connected_clients_snapshot();
        let live = self
            .scoped_tokens
            .read()
            .unwrap_or_else(|e| e.into_inner());
        live.iter()
            .filter_map(|t| {
                if t.revoked || t.token.is_empty() || t.is_expired_at(now) {
                    return None;
                }
                let active_clients = clients
                    .iter()
                    .filter(|c| c.token_id == t.id)
                    .count()
                    .min(u32::MAX as usize) as u32;
                if t.is_exhausted() && active_clients == 0 {
                    return None;
                }
                Some(ipc::ScopedTokenDto {
                    id: t.id.clone(),
                    label: t.label.clone(),
                    role: t.role,
                    permissions: t.permissions,
                    token_preview: mask_token_preview(&t.token),
                    created_at: t.created_at.clone(),
                    expires_at: t.expires_at.clone(),
                    max_uses: t.max_uses,
                    use_count: t.use_count,
                    active_clients,
                })
            })
            .collect()
    }

    /// Constant-time multi-token HMAC verification across the primary Owner token and all active
    /// scoped tokens. Always evaluates EVERY candidate without short-circuiting on the first match
    /// so handshake timing cannot reveal token index or count.
    pub fn authenticate_client_token(
        &self,
        server_nonce: &[u8; 32],
        client_nonce: &[u8; 32],
        client_hmac: &[u8; 32],
    ) -> Result<MatchedAuthToken, TokenAuthError> {
        let (owner_token, owner_epoch, candidates) = {
            let tok_guard = self.access_token.read().unwrap_or_else(|e| e.into_inner());
            let epoch = self.token_epoch.load(Ordering::Acquire);
            let scoped_guard = self
                .scoped_tokens
                .read()
                .unwrap_or_else(|e| e.into_inner());
            (tok_guard.clone(), epoch, scoped_guard.clone())
        };

        let mut owner_matched = false;
        let mut matched_scoped_idx: Option<usize> = None;

        if verify_client_auth_hmac(
            &owner_token,
            &self.cert_sha256,
            server_nonce,
            client_nonce,
            client_hmac,
        ) {
            owner_matched = true;
        }

        for (idx, st) in candidates.iter().enumerate() {
            if st.revoked || st.token.is_empty() {
                continue;
            }
            if verify_client_auth_hmac(
                &st.token,
                &self.cert_sha256,
                server_nonce,
                client_nonce,
                client_hmac,
            ) && !owner_matched
                && matched_scoped_idx.is_none()
            {
                matched_scoped_idx = Some(idx);
            }
        }

        if owner_matched {
            return Ok(MatchedAuthToken {
                matched_secret: owner_token,
                owner_epoch,
                scope: EffectiveClientScope {
                    token_id: OWNER_TOKEN_ID.to_string(),
                    token_label: None,
                    token_role: TokenRole::Owner,
                    permissions: TokenPermissions::owner(),
                    expires_at: None,
                    expires_at_iso: None,
                },
            });
        }

        if let Some(idx) = matched_scoped_idx {
            let st = &candidates[idx];
            let now = chrono::Utc::now();
            if st.is_expired_at(now) {
                return Err(TokenAuthError::Expired);
            }
            if st.is_exhausted() {
                return Err(TokenAuthError::MaxUsesReached);
            }
            let expires_at = st
                .expires_at
                .as_deref()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&chrono::Utc));
            let mut clamped_perms = st.permissions;
            clamped_perms.allow_remote_shell = false;
            clamped_perms.allow_file_browser = false;
            clamped_perms.allow_gamepad = false;
            return Ok(MatchedAuthToken {
                matched_secret: st.token.clone(),
                owner_epoch,
                scope: EffectiveClientScope {
                    token_id: st.id.clone(),
                    token_label: Some(st.label.clone()),
                    token_role: st.role,
                    permissions: clamped_perms,
                    expires_at,
                    expires_at_iso: st.expires_at.clone(),
                },
            });
        }

        Err(TokenAuthError::InvalidToken)
    }

    /// Checks whether a previously matched token is still active (anti-TOCTOU before Knock).
    pub fn is_token_currently_valid(&self, token_id: &str, owner_epoch: u64) -> bool {
        if token_id == OWNER_TOKEN_ID {
            return self.token_epoch.load(Ordering::Acquire) == owner_epoch;
        }
        let now = chrono::Utc::now();
        let live = self
            .scoped_tokens
            .read()
            .unwrap_or_else(|e| e.into_inner());
        live.iter()
            .any(|t| t.id == token_id && t.is_active_at(now))
    }

    /// Atomically verifies anti-TOCTOU validity AND increments `use_count` for scoped tokens right
    /// before emitting `AuthResult(ok: true)` (so denied knocks or full-host rejections never burn
    /// a single-use guest link, and concurrent connections cannot race past `max_uses`).
    pub fn consume_token_use_if_valid(
        &self,
        token_id: &str,
        owner_epoch: u64,
    ) -> Result<(), &'static str> {
        if token_id == OWNER_TOKEN_ID {
            if self.token_epoch.load(Ordering::Acquire) != owner_epoch {
                return Err("Host access token was rotated. Update the token and reconnect.");
            }
            return Ok(());
        }
        let now = chrono::Utc::now();
        let mut cfg = self
            .config_snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(pos) = cfg.scoped_tokens.iter().position(|t| t.id == token_id) else {
            return Err("Access token has been revoked.");
        };
        if cfg.scoped_tokens[pos].revoked {
            return Err("Access token has been revoked.");
        }
        if cfg.scoped_tokens[pos].is_expired_at(now) {
            return Err("Guest access token has expired.");
        }
        if cfg.scoped_tokens[pos].is_exhausted() {
            return Err("Access token usage limit reached.");
        }
        cfg.scoped_tokens[pos].use_count = cfg.scoped_tokens[pos].use_count.saturating_add(1);
        if let Ok(json) = serialize_host_config_for_disk(&cfg)
            && let Err(err) = self.persist_config_json(json.as_bytes())
        {
            tracing::warn!("Failed persisting scoped token use_count for {token_id}: {err}");
        }
        let updated_list = cfg.scoped_tokens.clone();
        let mut live = self
            .scoped_tokens
            .write()
            .unwrap_or_else(|e| e.into_inner());
        *live = updated_list;
        Ok(())
    }

    pub fn disconnect_client(&self, client_id: u64) -> bool {
        let found = self
            .connected_clients
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.id == client_id);
        if found {
            tracing::info!("Disconnecting client #{client_id} via Host UI");
            let _ = self.disconnect_tx.send(DisconnectSignal::for_client(
                client_id,
                HostDisconnectKind::OwnerKicked,
            ));
            self.input.release_all();
        }
        found
    }

    pub fn disconnect_all_clients(&self) {
        let count = self.connected_clients.lock().unwrap().len();
        if count > 0 {
            tracing::info!("Disconnecting {count} active client(s) via Host UI");
        }
        let _ = self
            .disconnect_tx
            .send(DisconnectSignal::all(HostDisconnectKind::OwnerKicked));
        let _ = self.disable_privacy_curtain_now("Privacy Curtain disabled on Disconnect All.");
        let _ = self.clear_annotations_now(Some("Annotations cleared on Disconnect All.".into()));
        self.clear_support_chat();
        let _ = self
            .shell_registry
            .terminate_all("Disconnected by host owner.");
        self.input.release_all();
    }

    pub fn clear_host_log(&self) -> Result<(), String> {
        if self.log_path.as_os_str().is_empty() {
            return Err("Host log path is unavailable".into());
        }
        if let Some((active_path, tx)) = HOST_LOG_CONTROL.get()
            && active_path == &self.log_path
        {
            let (reply_tx, reply_rx) = std_mpsc::sync_channel::<Result<(), String>>(1);
            tx.send(HostLogCommand::Clear(reply_tx))
                .map_err(|_| "Host log writer is unavailable".to_string())?;
            return reply_rx
                .recv_timeout(Duration::from_secs(2))
                .map_err(|_| "Timed out waiting for host log writer to clear log".to_string())?;
        }
        truncate_host_log_files_safely(&self.log_path).map(|_| ())
    }

    pub fn request_shutdown(&self) {
        tracing::info!("Shutting down VersyxDesk Native Host...");
        self.pending_knocks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .deny_all();
        // Non-blocking stop signal here so GPUI UI / Tokio threads never block on Win32 thread join;
        // final shutdown in `main()` awaits blocking `curtain_manager.disable()` inside `spawn_blocking`.
        self.curtain_manager.signal_stop();
        self.annotation_manager.clear(None);
        let _ = self.shell_registry.terminate_all("Host shutting down.");
        self.gamepad_worker.shutdown();
        if self.gamepad_manager.active_count() > 0 {
            let gm = self.gamepad_manager.clone();
            std::thread::spawn(move || {
                let _ = gm.unplug_all();
            });
        }
        let _ = self
            .disconnect_tx
            .send(DisconnectSignal::all(HostDisconnectKind::HostShutdown));
        let _ = self.shutdown_tx.send(true);
        self.discovery_notify.notify_waiters();
        self.wake_clipboard_watcher();
        self.wake_audio_capture();
        self.wake_telemetry_sampler();
        self.input.release_all();
    }
}

/// Dedicated bounded lazy OS worker for `0x3E GamepadEvent` ViGEmBus IOCTLs so cold plug-ins
/// and 60–120 Hz controller reports NEVER block Tokio async workers or stall the unified client
/// `reader_task`, while spawning ZERO threads when virtual gamepad forwarding is unused.
pub struct GamepadWorkerHandle {
    state: Mutex<GamepadWorkerState>,
}

struct GamepadWorkerState {
    tx: Option<std_mpsc::SyncSender<GamepadDispatchCmd>>,
    closed: bool,
}

struct GamepadDispatchCmd {
    client_id: u64,
    session_alive: Arc<AtomicBool>,
    allow_gamepad: Arc<AtomicBool>,
    allow_input: Arc<AtomicBool>,
    event: versyxdesk_core::desktop::native_proto::GamepadEventPayload,
    ctrl_tx: mpsc::Sender<NativeMessage>,
    ui_notify: Arc<Notify>,
}

impl GamepadWorkerHandle {
    fn new() -> Self {
        Self {
            state: Mutex::new(GamepadWorkerState {
                tx: None,
                closed: false,
            }),
        }
    }

    fn enqueue(&self, manager: &Arc<gamepad::GamepadManager>, cmd: GamepadDispatchCmd) -> bool {
        let sender = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.closed {
                return false;
            }
            if let Some(ref existing) = st.tx {
                existing.clone()
            } else {
                let (tx, rx) = std_mpsc::sync_channel::<GamepadDispatchCmd>(128);
                let gm = manager.clone();
                let _ = std::thread::Builder::new()
                    .name("versyxdesk-host-gamepad".into())
                    .spawn(move || {
                        while let Ok(item) = rx.recv() {
                            let is_disconnect = !item.event.connected;
                            let prev_count = gm.active_count();
                            if let Some(status) = gm.handle_event(
                                item.client_id,
                                &item.session_alive,
                                &item.allow_gamepad,
                                &item.allow_input,
                                item.event,
                                Instant::now(),
                            ) {
                                let _ = item
                                    .ctrl_tx
                                    .try_send(NativeMessage::GamepadStatus(status));
                            }
                            if is_disconnect || gm.active_count() != prev_count {
                                item.ui_notify.notify_waiters();
                            }
                        }
                    });
                st.tx = Some(tx.clone());
                tx
            }
        };
        sender.try_send(cmd).is_ok()
    }

    fn shutdown(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.closed = true;
        st.tx = None;
    }
}

const AUDIO_LISTENER_IDLE: u8 = 0;
const AUDIO_LISTENER_LISTENING: u8 = 1;
const AUDIO_LISTENER_CLOSED: u8 = 2;

/// Idempotent 3-state (`IDLE` / `LISTENING` / `CLOSED`) RAII tracker for a client's audio subscription.
/// Guarantees `audio_listeners` returns cleanly to zero on disconnect, abort, or panic, and once
/// `close()` runs no late `SetAudio(true)` from a racing reader task can re-wake WASAPI capture.
struct AudioListenerGuard {
    audio_listeners: Arc<AtomicU64>,
    audio_wake: Arc<(Mutex<()>, Condvar)>,
    state: AtomicU8,
}

impl AudioListenerGuard {
    fn new(audio_listeners: Arc<AtomicU64>, audio_wake: Arc<(Mutex<()>, Condvar)>) -> Self {
        Self {
            audio_listeners,
            audio_wake,
            state: AtomicU8::new(AUDIO_LISTENER_IDLE),
        }
    }

    fn is_listening(&self) -> bool {
        self.state.load(Ordering::Acquire) == AUDIO_LISTENER_LISTENING
    }

    fn notify_wake(&self) {
        let (lock, cvar) = &*self.audio_wake;
        let _guard = lock.lock();
        cvar.notify_all();
    }

    fn decrement_saturating(&self) {
        let mut cur = self.audio_listeners.load(Ordering::SeqCst);
        while cur > 0 {
            match self.audio_listeners.compare_exchange_weak(
                cur,
                cur - 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    }

    fn set_listening(&self, enabled: bool) {
        if enabled {
            if self
                .state
                .compare_exchange(
                    AUDIO_LISTENER_IDLE,
                    AUDIO_LISTENER_LISTENING,
                    Ordering::SeqCst,
                    Ordering::Acquire,
                )
                .is_ok()
            {
                self.audio_listeners.fetch_add(1, Ordering::SeqCst);
                self.notify_wake();
            }
        } else if self
            .state
            .compare_exchange(
                AUDIO_LISTENER_LISTENING,
                AUDIO_LISTENER_IDLE,
                Ordering::SeqCst,
                Ordering::Acquire,
            )
            .is_ok()
        {
            self.decrement_saturating();
            self.notify_wake();
        }
    }

    fn close(&self) {
        let prev = self.state.swap(AUDIO_LISTENER_CLOSED, Ordering::SeqCst);
        if prev == AUDIO_LISTENER_LISTENING {
            self.decrement_saturating();
            self.notify_wake();
        }
    }
}

impl Drop for AudioListenerGuard {
    fn drop(&mut self) {
        self.close();
    }
}

fn effective_client_audio_status(
    raw: &AudioStatusPayload,
    listening: bool,
    scope_allow_audio: bool,
) -> AudioStatusPayload {
    if !scope_allow_audio {
        return AudioStatusPayload {
            allowed: false,
            active: false,
            message: Some("System audio is not permitted for this access token".into()),
        };
    }
    AudioStatusPayload {
        allowed: raw.allowed,
        active: raw.active && listening,
        message: if raw.allowed {
            if listening { raw.message.clone() } else { None }
        } else {
            raw.message.clone()
        },
    }
}

/// Per-client async subscriber forwarding shared Opus audio frames and coalesced `AudioStatus`
/// transitions cleanly without dropping status updates on `ctrl_tx` backpressure.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
async fn run_client_audio_task(
    ctrl_tx: mpsc::Sender<NativeMessage>,
    audio_out_tx: mpsc::Sender<NativeMessage>,
    allow_audio: Arc<AtomicBool>,
    guard: Arc<AudioListenerGuard>,
    client_notify: Arc<Notify>,
    shutdown_rx: watch::Receiver<bool>,
    audio_rx: broadcast::Receiver<Arc<NativeAudioFrame>>,
    status_rx: watch::Receiver<AudioStatusPayload>,
) {
    run_client_audio_task_scoped(
        ctrl_tx,
        audio_out_tx,
        allow_audio,
        true,
        guard,
        client_notify,
        shutdown_rx,
        audio_rx,
        status_rx,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn run_client_audio_task_scoped(
    ctrl_tx: mpsc::Sender<NativeMessage>,
    audio_out_tx: mpsc::Sender<NativeMessage>,
    allow_audio: Arc<AtomicBool>,
    scope_allow_audio: bool,
    guard: Arc<AudioListenerGuard>,
    client_notify: Arc<Notify>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut audio_rx: broadcast::Receiver<Arc<NativeAudioFrame>>,
    mut status_rx: watch::Receiver<AudioStatusPayload>,
) {
    let mut last_sent_status: Option<AudioStatusPayload> = None;
    // Always enqueue an initial effective status snapshot so reconnecting or newly connecting
    // clients immediately see current host audio state (e.g. headless no-device or host-blocked).
    let initial_raw = status_rx.borrow_and_update().clone();
    let mut pending_status: Option<AudioStatusPayload> = Some(effective_client_audio_status(
        &initial_raw,
        guard.is_listening(),
        scope_allow_audio,
    ));

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            permit = ctrl_tx.reserve(), if pending_status.is_some() => {
                match permit {
                    Ok(permit) => {
                        if let Some(status) = pending_status.take() {
                            last_sent_status = Some(status.clone());
                            permit.send(NativeMessage::AudioStatus(status));
                        }
                    }
                    Err(_) => break,
                }
            }
            res = status_rx.changed() => {
                if res.is_err() {
                    break;
                }
                let raw = status_rx.borrow_and_update().clone();
                let eff = effective_client_audio_status(&raw, guard.is_listening(), scope_allow_audio);
                if last_sent_status.as_ref() != Some(&eff) {
                    pending_status = Some(eff);
                } else {
                    pending_status = None;
                }
            }
            _ = client_notify.notified() => {
                let raw = status_rx.borrow_and_update().clone();
                let eff = effective_client_audio_status(&raw, guard.is_listening(), scope_allow_audio);
                if last_sent_status.as_ref() != Some(&eff) {
                    pending_status = Some(eff);
                } else {
                    pending_status = None;
                }
            }
            res = audio_rx.recv() => {
                match res {
                    Ok(frame) => {
                        if scope_allow_audio
                            && guard.is_listening()
                            && allow_audio.load(Ordering::Relaxed)
                        {
                            let _ = audio_out_tx.try_send(NativeMessage::AudioFrame((*frame).clone()));
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

/// Commands sent to the dedicated non-blocking host log writer thread.
enum HostLogCommand {
    Write(Vec<u8>),
    Clear(std_mpsc::SyncSender<Result<(), String>>),
}

static HOST_LOG_CONTROL: std::sync::OnceLock<(PathBuf, std_mpsc::SyncSender<HostLogCommand>)> =
    std::sync::OnceLock::new();

/// Truncates `log_path` in place (preserving NTFS ACLs such as `%ProgramData%\VersyxDesk-Host`'s
/// `SYSTEM` + `Administrators` DACL) and removes any rotated `host.log.1`, refusing symlinks or
/// NTFS reparse points. Returns the newly opened writable `File` handle.
fn truncate_host_log_files_safely(log_path: &Path) -> Result<std::fs::File, String> {
    if let Some(parent) = log_path.parent()
        && !parent.as_os_str().is_empty()
    {
        updater::reject_ancestors_reparse_points(parent)?;
        fs::create_dir_all(parent).map_err(|e| format!("Failed creating log directory: {e}"))?;
        updater::reject_symlink_or_reparse_point(parent)?;
    }
    updater::reject_symlink_or_reparse_point(log_path)?;
    let rotated = log_path.with_extension("log.1");
    if updater::reject_symlink_or_reparse_point(&rotated).is_ok()
        && fs::symlink_metadata(&rotated).is_ok_and(|m| m.is_file())
    {
        let _ = fs::remove_file(&rotated);
    }
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(log_path)
        .map_err(|e| format!("Failed truncating host log: {e}"))?;
    Ok(file)
}

/// Non-blocking log writer that forwards log bytes over a bounded channel to a single dedicated
/// background thread which handles BOTH `<data_dir>/host.log` (with 10 MiB rotation) AND stdout.
/// This guarantees neither disk I/O nor Windows Console Quick-Edit selection can ever stall Tokio or DXGI!
#[derive(Clone)]
struct NonBlockingHostLogMakeWriter {
    log_tx: std_mpsc::SyncSender<HostLogCommand>,
}

struct NonBlockingHostLogWriter {
    log_tx: std_mpsc::SyncSender<HostLogCommand>,
}

impl Write for NonBlockingHostLogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = self.log_tx.try_send(HostLogCommand::Write(buf.to_vec()));
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for NonBlockingHostLogMakeWriter {
    type Writer = NonBlockingHostLogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        NonBlockingHostLogWriter {
            log_tx: self.log_tx.clone(),
        }
    }
}

fn init_non_blocking_logging(data_dir: &Path) -> PathBuf {
    let _ = fs::create_dir_all(data_dir);
    let log_path = data_dir.join("host.log");
    let log_path_bg = log_path.clone();
    let (tx, rx) = std_mpsc::sync_channel::<HostLogCommand>(512);
    let _ = HOST_LOG_CONTROL.set((log_path.clone(), tx.clone()));
    std::thread::spawn(move || {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path_bg)
            .ok();
        let mut written_bytes = file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .map(|m| m.len())
            .unwrap_or(0);
        let stdout = std::io::stdout();
        while let Ok(cmd) = rx.recv() {
            match cmd {
                HostLogCommand::Clear(reply_tx) => {
                    drop(file.take());
                    match truncate_host_log_files_safely(&log_path_bg) {
                        Ok(fresh) => {
                            file = Some(fresh);
                            written_bytes = 0;
                            let _ = reply_tx.send(Ok(()));
                        }
                        Err(err) => {
                            // Reopen best-effort so future log entries aren't silently dropped.
                            file = OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(&log_path_bg)
                                .ok();
                            written_bytes = file
                                .as_ref()
                                .and_then(|f| f.metadata().ok())
                                .map(|m| m.len())
                                .unwrap_or(0);
                            let _ = reply_tx.send(Err(err));
                        }
                    }
                }
                HostLogCommand::Write(chunk) => {
                    if written_bytes.saturating_add(chunk.len() as u64) > MAX_LOG_FILE_BYTES {
                        drop(file.take());
                        let rotated = log_path_bg.with_extension("log.1");
                        let _ = fs::remove_file(&rotated);
                        let _ = fs::rename(&log_path_bg, &rotated);
                        file = OpenOptions::new()
                            .create(true)
                            .write(true)
                            .truncate(true)
                            .open(&log_path_bg)
                            .ok();
                        written_bytes = 0;
                    }
                    if let Some(ref mut f) = file
                        && f.write_all(&chunk).is_ok()
                    {
                        written_bytes = written_bytes.saturating_add(chunk.len() as u64);
                    }
                    let mut lock = stdout.lock();
                    let _ = lock.write_all(&chunk);
                    let _ = lock.flush();
                }
            }
        }
    });
    let make_writer = NonBlockingHostLogMakeWriter { log_tx: tx };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new(
                    "info,gpui=warn,gpui_component=warn,blade_graphics=warn,naga=warn,quinn_udp=error",
                )
            }),
        )
        .with_target(false)
        .with_ansi(false)
        .with_writer(make_writer)
        .init();
    log_path
}

fn main() -> anyhow::Result<()> {
    enable_per_monitor_dpi_awareness();

    let cli = parse_cli_args();
    if cli.show_help {
        tray::attach_parent_console();
        print_help();
        return Ok(());
    }
    if cli.show_version {
        tray::attach_parent_console();
        println!("VersyxDesk-Host v{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if cli.show_licenses {
        tray::attach_parent_console();
        versyxdesk_core::licenses::write_licenses_to_stdout();
        return Ok(());
    }
    if cli.service_status {
        tray::attach_parent_console();
        let st = service::query_service_state();
        println!("VersyxDeskHost service status: {}", st.label());
        return Ok(());
    }
    if cli.check_update {
        tray::attach_parent_console();
        let live_svc_ver = ipc::probe_service_ipc()
            .and_then(|s| updater::SemVer::parse(&s.host_version))
            .map(|v| v.to_string());
        let current_ver = live_svc_ver
            .as_deref()
            .unwrap_or(env!("CARGO_PKG_VERSION"));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        match rt.block_on(updater::check_for_update(
            UpdateTarget::Host,
            current_ver,
            None,
            None,
        )) {
            Ok(res) => match res.outcome {
                UpdateCheckOutcome::UpToDate {
                    current_version, ..
                } => {
                    println!("VersyxDesk-Host is up to date (v{current_version}).");
                }
                UpdateCheckOutcome::UpdateAvailable(rel) => {
                    println!(
                        "Update available: v{current_ver} -> v{} ({})",
                        rel.version, rel.html_url
                    );
                    if service::query_service_state() != service::ServiceState::NotInstalled {
                        println!(
                            "Run elevated `VersyxDesk-Host.exe --update-service` to update the SYSTEM service."
                        );
                    }
                }
            },
            Err(err) => anyhow::bail!("Update check failed: {err}"),
        }
        return Ok(());
    }
    if cli.update_service {
        tray::attach_parent_console();
        let req = service::ServiceUpdateRequest {
            target_version: cli.target_version,
            staged_path: cli.staged_path,
            expected_sha256: cli.expected_sha256,
        };
        match service::update_installed_service(req) {
            Ok(msg) => {
                println!("{msg}");
                return Ok(());
            }
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(err.exit_code as i32);
            }
        }
    }
    if cli.install_service {
        tray::attach_parent_console();
        let msg = service::install_and_start_service(cli.migrate_from.as_deref())?;
        println!("{msg}");
        return Ok(());
    }
    if cli.uninstall_service {
        tray::attach_parent_console();
        let msg = service::uninstall_service()?;
        println!("{msg}");
        return Ok(());
    }
    if cli.start_service {
        tray::attach_parent_console();
        let msg = service::start_service()?;
        println!("{msg}");
        return Ok(());
    }
    if cli.stop_service {
        tray::attach_parent_console();
        let msg = service::stop_service()?;
        println!("{msg}");
        return Ok(());
    }
    if cli.run_service {
        let data_dir = cli
            .data_dir
            .clone()
            .unwrap_or_else(service::service_data_dir);
        return service::run_windows_service(data_dir);
    }

    // Complete any post-update PID handoff, `.old` cleanup, and staging prune BEFORE probing IPC
    // or binding TCP port 4685 so relaunched standalone hosts and Host Cards never race locks.
    let handoff_data_dir = resolve_host_data_dir(cli.data_dir.as_deref());
    let user_handoff_dir = update_ui::resolve_user_data_dir(&handoff_data_dir);
    let is_post_update = if !cli.session_worker {
        updater::handle_startup_update_handoff_in_dir(&user_handoff_dir)
    } else {
        false
    };
    let launch_ctx = HostLaunchContext {
        data_dir: handoff_data_dir,
        is_post_update,
        relaunch_args: build_safe_relaunch_args(&cli),
    };

    // Normal desktop GUI launch with no custom port/bind overrides:
    // If the SYSTEM service is already active on the control pipe, attach the Host Card directly
    // to the running service instead of trying to bind port 4685 twice!
    let custom_standalone =
        cli.headless || cli.session_worker || cli.bind.is_some() || cli.port.is_some() || cli.data_dir.is_some();
    if !custom_standalone
        && let Some(snapshot) = ipc::probe_service_ipc()
    {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?,
        );
        ui::run_host_gui_service(snapshot, cli.minimized, rt, launch_ctx);
        return Ok(());
    }

    let is_headless = cli.headless || cli.session_worker;
    if cli.headless {
        tray::attach_parent_console();
    }

    let running_as_service = cli.session_worker || is_running_as_system();
    let data_dir = if cli.session_worker && cli.data_dir.is_none() {
        service::service_data_dir()
    } else {
        resolve_host_data_dir(cli.data_dir.as_deref())
    };
    let _ = fs::create_dir_all(&data_dir);
    if running_as_service {
        let _ = restrict_service_data_dir(&data_dir);
    } else {
        let _ = restrict_path_to_owner(&data_dir);
    }
    let log_path = init_non_blocking_logging(&data_dir);
    let cfg = load_or_create_host_config(&data_dir, &cli)?;
    let transfers_dir_explicit = cfg
        .transfers_dir
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let transfers_dir = if running_as_service && !transfers_dir_explicit {
        resolve_active_user_transfers_dir().unwrap_or_else(|| default_transfers_dir(&data_dir, &cfg))
    } else {
        default_transfers_dir(&data_dir, &cfg)
    };
    let host_name = detect_machine_name();

    let (cert_der, key_der, public_sha256_display) = load_or_generate_host_cert(&data_dir)
        .map_err(|e| anyhow::anyhow!("TLS certificate setup failed: {e}"))?;
    let cert_sha256 = cert_sha256_bytes(&cert_der);
    let quic_cert_der = cert_der.clone();
    let quic_key_der = zeroize::Zeroizing::new(key_der.clone());
    let tls_cfg = build_server_tls_config(cert_der, key_der)
        .map_err(|e| anyhow::anyhow!("TLS server config failed: {e}"))?;
    let acceptor = TlsAcceptor::from(tls_cfg);

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()?,
    );

    let monitors = enumerate_monitors();
    let bind_addr = format!("{}:{}", cfg.bind, cfg.port);
    let listener = if cli.session_worker {
        // Retry briefly if an older standalone host or previous session worker is still releasing the port.
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match rt.block_on(TcpListener::bind(&bind_addr)) {
                Ok(l) => break l,
                Err(err)
                    if err.kind() == std::io::ErrorKind::AddrInUse
                        && Instant::now() < deadline =>
                {
                    tracing::warn!(
                        "Port {bind_addr} busy during service handoff; retrying in 400ms..."
                    );
                    std::thread::sleep(Duration::from_millis(400));
                }
                Err(err) => return Err(err.into()),
            }
        }
    } else if is_post_update {
        // After a standalone in-place update relaunch, retry transiently busy sockets up to ~3s.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match rt.block_on(TcpListener::bind(&bind_addr)) {
                Ok(l) => break l,
                Err(err)
                    if err.kind() == std::io::ErrorKind::AddrInUse
                        && Instant::now() < deadline =>
                {
                    tracing::warn!(
                        "Port {bind_addr} transiently busy during post-update relaunch; retrying..."
                    );
                    std::thread::sleep(Duration::from_millis(150));
                }
                Err(err) => return Err(err.into()),
            }
        }
    } else {
        rt.block_on(TcpListener::bind(&bind_addr))?
    };
    let local_addr = listener.local_addr()?;

    let connect_ip = if local_addr.ip().is_unspecified() {
        detect_primary_lan_ip().unwrap_or_else(|| "127.0.0.1".into())
    } else {
        local_addr.ip().to_string()
    };
    let listen_summary = if local_addr.ip().is_unspecified() {
        format!("{local_addr}  (LAN IP: {connect_ip}:{})", local_addr.port())
    } else {
        local_addr.to_string()
    };

    if cli.headless {
        println!();
        println!("  ┌─────────────────────────────────────────────────────────────────────┐");
        println!("  │  VersyxDesk Native Host  ·  Pure-Rust DXGI Desktop Streaming Agent  │");
        println!("  └─────────────────────────────────────────────────────────────────────┘");
        println!("  Host Name      : {host_name}");
        println!("  Listening On   : {listen_summary}");
        println!("  Access Token   : {}", cfg.token);
        println!("  TLS SHA-256    : {public_sha256_display}");
        println!("  Target FPS     : {} fps  (TLS 1.3 + GPU Dirty-Rects)", cfg.fps);
        println!(
            "  System Audio   : {}",
            if cfg.allow_audio && !cli.no_audio {
                "Allowed (48 kHz Stereo Opus)"
            } else if cli.no_audio {
                "Blocked (--no-audio)"
            } else {
                "Blocked (host.json)"
            }
        );
        println!(
            "  Host Telemetry : {}",
            if cfg.allow_telemetry && !cli.no_telemetry {
                "Allowed (CPU & RAM every 2s)"
            } else if cli.no_telemetry {
                "Disabled (--no-telemetry)"
            } else {
                "Disabled (host.json)"
            }
        );
        println!(
            "  UI Inspection  : {}",
            if cfg.allow_ui_automation && !cli.no_ui_automation {
                "Allowed (Windows UI Automation, on-demand)"
            } else if cli.no_ui_automation {
                "Blocked (--no-ui-automation)"
            } else {
                "Blocked (host.json)"
            }
        );
        let banner_remote_update = if cli.no_remote_update {
            false
        } else if cli.allow_remote_update {
            true
        } else {
            cfg.allow_remote_update
        };
        let banner_discovery = if cli.no_discovery {
            false
        } else if cli.allow_discovery {
            true
        } else {
            cfg.allow_discovery
        };
        let banner_power_actions = if cli.no_power_actions {
            false
        } else if cli.allow_power_actions {
            true
        } else {
            cfg.allow_power_actions
        };
        let banner_display_resize = if cli.no_display_resize {
            false
        } else if cli.allow_display_resize {
            true
        } else {
            cfg.allow_display_resize
        };
        let banner_privacy_curtain = if cli.no_privacy_curtain {
            false
        } else if cli.allow_privacy_curtain {
            true
        } else {
            cfg.allow_privacy_curtain
        };
        let banner_require_approval = if cli.no_require_approval {
            false
        } else if cli.require_approval {
            true
        } else {
            cfg.require_approval_to_connect
        };
        let banner_remote_shell = if cli.no_remote_shell {
            false
        } else if cli.allow_remote_shell {
            true
        } else {
            cfg.allow_remote_shell
        };
        let banner_file_browser = if cli.no_file_browser {
            false
        } else if cli.allow_file_browser {
            true
        } else {
            cfg.allow_file_browser
        };
        let banner_gamepad = if cli.no_gamepad {
            false
        } else if cli.allow_gamepad {
            true
        } else {
            cfg.allow_gamepad
        };
        let banner_quic = if cli.no_quic {
            false
        } else if cli.allow_quic {
            true
        } else {
            cfg.allow_quic
        };
        println!(
            "  Remote Updates : {}",
            if banner_remote_update {
                "Allowed (pinned GitHub Releases + SHA-256)"
            } else {
                "Disabled (opt-in via Settings or --allow-remote-update)"
            }
        );
        println!(
            "  Power Actions  : {}",
            if banner_power_actions {
                "Allowed (Lock / Sleep / Restart — human-confirmed only)"
            } else {
                "Disabled (opt-in via Settings or --allow-power-actions)"
            }
        );
        println!(
            "  Display Resize : {}",
            if banner_display_resize {
                "Allowed (dynamic non-registry resolution & DPI, auto-restore on disconnect)"
            } else {
                "Disabled (opt-in via Settings or --allow-display-resize)"
            }
        );
        println!(
            "  Privacy Curtain: {}",
            if banner_privacy_curtain {
                "Allowed (WDA_EXCLUDEFROMCAPTURE blackout + optional local input lock)"
            } else {
                "Disabled (opt-in via Settings or --allow-privacy-curtain)"
            }
        );
        println!(
            "  Knock Approval : {}",
            if banner_require_approval {
                "Required (post-HMAC interactive Approve/Deny, 30s timeout)"
            } else {
                "Off (unattended Access Token access; opt-in via --require-approval)"
            }
        );
        println!(
            "  Remote Shell   : {}",
            if banner_remote_shell {
                "Allowed (Owner-only ConPTY PowerShell/CMD — zero MCP exposure)"
            } else {
                "Disabled (opt-in via Settings or --allow-remote-shell)"
            }
        );
        println!(
            "  File Browser   : {}",
            if banner_file_browser {
                "Allowed (Owner-only impersonated browse/folder sync — zero MCP exposure)"
            } else {
                "Disabled (opt-in via Settings or --allow-file-browser)"
            }
        );
        println!(
            "  Virtual Gamepad: {}",
            if banner_gamepad {
                "Allowed (Owner-only Xbox 360 via ViGEmBus — zero MCP exposure)"
            } else {
                "Disabled (opt-in via Settings or --allow-gamepad)"
            }
        );
        println!(
            "  QUIC Transport : {}",
            if banner_quic {
                "Enabled (UDP + TLS 1.3 ALPN versyxdesk-v2 alongside TCP)"
            } else {
                "Disabled (--no-quic / host.json — TCP only)"
            }
        );
        println!(
            "  LAN Discovery  : {}",
            if local_addr.ip().is_loopback() {
                "Disabled (loopback bind)"
            } else if banner_discovery {
                "Active (mDNS _versyxdesk._tcp.local., 0% idle CPU)"
            } else {
                "Disabled"
            }
        );
        println!("  Transfers Dir  : {}", transfers_dir.display());
        println!("  Config / Log   : {}  ({})", data_dir.display(), log_path.display());
        println!("  Monitors ({})   :", monitors.len());
        for m in &monitors {
            println!(
                "    [{}] {} — {}×{} at ({}, {})",
                m.info.index, m.info.name, m.info.width, m.info.height, m.info.x, m.info.y
            );
        }
        println!();
        println!("  In VersyxDesk Client -> Add Host -> Protocol: Versyx Native");
        println!("  Enter Host/IP ({connect_ip}), Port ({}), and the Access Token above.", local_addr.port());
        println!("  Press Ctrl+C to stop.");
        println!();
    } else {
        tracing::info!(
            "VersyxDesk Host listening on {} (TLS 1.3 · {} fps · {} display(s){})",
            listen_summary,
            cfg.fps,
            monitors.len(),
            if running_as_service {
                " · SYSTEM Service Worker"
            } else {
                ""
            }
        );
    }

    let initial_allow_audio = cfg.allow_audio && !cli.no_audio;
    let initial_allow_telemetry = cfg.allow_telemetry && !cli.no_telemetry;
    let initial_allow_ui_automation = cfg.allow_ui_automation && !cli.no_ui_automation;
    let initial_allow_remote_update = if cli.no_remote_update {
        false
    } else if cli.allow_remote_update {
        true
    } else {
        cfg.allow_remote_update
    };
    let initial_allow_discovery = if cli.no_discovery {
        false
    } else if cli.allow_discovery {
        true
    } else {
        cfg.allow_discovery
    };
    let initial_allow_power_actions = if cli.no_power_actions {
        false
    } else if cli.allow_power_actions {
        true
    } else {
        cfg.allow_power_actions
    };
    let initial_allow_display_resize = if cli.no_display_resize {
        false
    } else if cli.allow_display_resize {
        true
    } else {
        cfg.allow_display_resize
    };
    let initial_allow_privacy_curtain = if cli.no_privacy_curtain {
        false
    } else if cli.allow_privacy_curtain {
        true
    } else {
        cfg.allow_privacy_curtain
    };
    let initial_require_approval = if cli.no_require_approval {
        false
    } else if cli.require_approval {
        true
    } else {
        cfg.require_approval_to_connect
    };
    let initial_allow_attended_support = if cli.no_attended_support {
        false
    } else if cli.allow_attended_support {
        true
    } else {
        cfg.allow_attended_support
    };
    let initial_allow_remote_shell = if cli.no_remote_shell {
        false
    } else if cli.allow_remote_shell {
        true
    } else {
        cfg.allow_remote_shell
    };
    let initial_allow_file_browser = if cli.no_file_browser {
        false
    } else if cli.allow_file_browser {
        true
    } else {
        cfg.allow_file_browser
    };
    let initial_allow_gamepad = if cli.no_gamepad {
        false
    } else if cli.allow_gamepad {
        true
    } else {
        cfg.allow_gamepad
    };
    let initial_allow_quic = if cli.no_quic {
        false
    } else if cli.allow_quic {
        true
    } else {
        cfg.allow_quic
    };
    let initial_headless_display = display::detect_headless_display_status();
    let remote_update_eligible = compute_remote_update_eligible(running_as_service);
    let (clipboard_tx, _) = broadcast::channel::<String>(16);
    let (clipboard_image_tx, _) = broadcast::channel::<Arc<NativeClipboardImage>>(4);
    let (audio_tx, _) = broadcast::channel::<Arc<NativeAudioFrame>>(16);
    let (audio_status_tx, _) = watch::channel(AudioStatusPayload {
        allowed: initial_allow_audio,
        active: false,
        message: if initial_allow_audio {
            None
        } else {
            Some("System audio blocked on host".into())
        },
    });
    let (telemetry_tx, _) = watch::channel::<Option<HostTelemetryPayload>>(None);
    let (remote_update_status_tx, _) = broadcast::channel::<HostUpdateStatusPayload>(16);
    let (display_mode_event_tx, _) = broadcast::channel::<DisplayModeResponsePayload>(16);
    let (privacy_curtain_status_tx, _) = broadcast::channel::<PrivacyCurtainStatusPayload>(16);
    let (annotation_status_tx, _) = broadcast::channel::<AnnotationStatusPayload>(16);
    let (support_chat_tx, _) = broadcast::channel::<SupportChatEventPayload>(64);
    let (power_action_policy_tx, _) = broadcast::channel::<PowerActionResultPayload>(16);
    let (shell_policy_tx, _) = broadcast::channel::<ShellEventPayload>(16);
    let (file_browser_policy_tx, _) = broadcast::channel::<bool>(16);
    let (gamepad_status_tx, _) = broadcast::channel::<(Option<u64>, GamepadStatusPayload)>(32);
    let (disconnect_tx, _) = broadcast::channel::<DisconnectSignal>(32);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (allow_files_tx, _) = watch::channel(true);
    let shutdown_privilege_available = desktop_switch::has_shutdown_privilege();

    let initial_audit_log = AuditLog::load_from_dir(&data_dir);
    let audit_needs_initial_flush = initial_audit_log.revision() > 0;
    let os_detected_locale = versyxdesk_core::i18n::detect_system_locale();

    let shared = Arc::new(SharedHostState {
        host_name,
        connect_ip: RwLock::new(connect_ip),
        cached_pairing_addresses: Mutex::new(None),
        listen_port: local_addr.port(),
        listen_addr: local_addr,
        cert_fp: public_sha256_display,
        data_dir,
        log_path,
        transfers_dir,
        transfers_dir_explicit,
        cached_user_transfers_dir: Mutex::new(None),
        fps: cfg.fps,
        monitors: RwLock::new(monitors.iter().map(|m| m.info.clone()).collect()),
        running_as_service,
        shutdown_privilege_available,
        remote_update_eligible,
        relaunch_args: launch_ctx.relaunch_args.clone(),
        hidden_in_tray: Arc::new(AtomicBool::new(cli.minimized)),
        active_desktop_name: RwLock::new("Default".to_string()),
        headless_display: RwLock::new(initial_headless_display),
        display_manager: Arc::new(display::HostDisplayManager::new()),
        display_mode_event_tx,
        display_reinit_gen: Arc::new(AtomicU64::new(0)),
        curtain_manager: {
            let cm = Arc::new(curtain::HostCurtainManager::new());
            cm.set_language(versyxdesk_core::i18n::resolve_runtime_language(
                cfg.language,
                os_detected_locale,
            ));
            cm
        },
        privacy_curtain_status_tx,
        privacy_curtain_policy_lock: Mutex::new(()),
        annotation_manager: Arc::new(annotations::HostAnnotationManager::new()),
        annotation_status_tx,
        support_chat: Mutex::new(SupportChatState::default()),
        support_chat_tx,
        power_action_policy_tx,
        shell_registry: Arc::new(shell::HostShellRegistry::new()),
        shell_policy_tx,
        file_browser_policy_tx,
        gamepad_manager: gamepad::GamepadManager::new(),
        gamepad_worker: GamepadWorkerHandle::new(),
        gamepad_status_tx,
        gamepad_policy_lock: Mutex::new(()),
        m15_policy_lock: Mutex::new(()),
        pending_knocks: Mutex::new(PendingKnockManager::default()),
        access_token: RwLock::new(cfg.token.clone()),
        scoped_tokens: RwLock::new(cfg.scoped_tokens.clone()),
        os_detected_locale,
        language: RwLock::new(cfg.language),
        token_epoch: AtomicU64::new(1),
        config_snapshot: Mutex::new(cfg),
        persist_config: true,
        cert_sha256,
        default_monitor: cli.monitor,
        input: InputThreadHandle::spawn(running_as_service),
        uia: UiAutomationHandle::spawn(),
        clipboard: HostClipboardSync::new(),
        clipboard_tx,
        clipboard_image_tx,
        clipboard_image_listeners: Arc::new(AtomicU64::new(0)),
        clipboard_wake: Arc::new((Mutex::new(()), Condvar::new())),
        audio_tx,
        audio_status_tx,
        audio_listeners: Arc::new(AtomicU64::new(0)),
        audio_wake: Arc::new((Mutex::new(()), Condvar::new())),
        telemetry_tx,
        telemetry_listeners: Arc::new(AtomicU64::new(0)),
        telemetry_wake: Arc::new((Mutex::new(()), Condvar::new())),
        remote_update_status_tx,
        remote_update_in_progress: Arc::new(AtomicBool::new(false)),
        power_action_in_progress: Arc::new(AtomicBool::new(false)),
        restart_exit_requested: AtomicBool::new(false),
        active_clients: AtomicU64::new(0),
        next_client_id: AtomicU64::new(1),
        connected_clients: Mutex::new(Vec::new()),
        preauth_sem: Arc::new(Semaphore::new(MAX_PREAUTH_CONCURRENT)),
        client_sem: Arc::new(Semaphore::new(MAX_AUTHENTICATED_CLIENTS)),
        auth_limiter: Mutex::new(AuthRateLimiter::default()),
        audit_log: Mutex::new(initial_audit_log),
        audit_save_lock: Mutex::new(0),
        audit_persist_in_flight: AtomicBool::new(false),
        audit_trailing_flush_armed: AtomicBool::new(false),
        allow_input: Arc::new(AtomicBool::new(true)),
        allow_clipboard: Arc::new(AtomicBool::new(true)),
        allow_files: AtomicBool::new(true),
        allow_files_tx,
        allow_audio: Arc::new(AtomicBool::new(initial_allow_audio)),
        allow_telemetry: Arc::new(AtomicBool::new(initial_allow_telemetry)),
        allow_ui_automation: Arc::new(AtomicBool::new(initial_allow_ui_automation)),
        allow_remote_update: Arc::new(AtomicBool::new(initial_allow_remote_update)),
        allow_discovery: Arc::new(AtomicBool::new(initial_allow_discovery)),
        allow_power_actions: Arc::new(AtomicBool::new(initial_allow_power_actions)),
        allow_display_resize: Arc::new(AtomicBool::new(initial_allow_display_resize)),
        allow_privacy_curtain: Arc::new(AtomicBool::new(initial_allow_privacy_curtain)),
        require_approval_to_connect: Arc::new(AtomicBool::new(initial_require_approval)),
        allow_attended_support: Arc::new(AtomicBool::new(initial_allow_attended_support)),
        allow_remote_shell: Arc::new(AtomicBool::new(initial_allow_remote_shell)),
        allow_file_browser: Arc::new(AtomicBool::new(initial_allow_file_browser)),
        allow_gamepad: Arc::new(AtomicBool::new(initial_allow_gamepad)),
        allow_quic: Arc::new(AtomicBool::new(initial_allow_quic)),
        quic_active: Arc::new(AtomicBool::new(false)),
        pause_screen: Arc::new(AtomicBool::new(false)),
        disconnect_tx,
        shutdown_tx,
        discovery_notify: Arc::new(Notify::new()),
        quic_notify: Arc::new(Notify::new()),
        ui_notify: Arc::new(Notify::new()),
    });

    // Broadcast host annotation overlay transitions (WDA_EXCLUDEFROMCAPTURE status, auto-fade
    // completion, Secure Desktop teardown) to connected attended-support clients and Host Card.
    {
        let cb_shared = Arc::downgrade(&shared);
        shared.annotation_manager.set_status_callback(Arc::new(
            move |active, captured_in_video, message| {
                if let Some(sh) = cb_shared.upgrade() {
                    let allow = sh.allow_attended_support.load(Ordering::Acquire);
                    let _ = sh.annotation_status_tx.send(AnnotationStatusPayload {
                        allowed: allow,
                        active,
                        captured_in_video,
                        message,
                        error: None,
                    });
                    sh.ui_notify.notify_waiters();
                }
            },
        ));
    }

    // Route ViGEmBus XInput rumble/LED feedback callbacks back to the owning client's Control lane.
    {
        let gp_tx = shared.gamepad_status_tx.clone();
        shared.gamepad_manager.set_rumble_sink(Arc::new(move |cid, payload| {
            let _ = gp_tx.send((Some(cid), payload));
        }));
    }

    // Sweep orphaned `.vxd-part-*.tmp` and `.vxd-resume-*.part` staging files older than 24h
    // recursively across `VersyxDesk Transfers` subfolders off the startup thread.
    {
        let sweep_shared = shared.clone();
        rt.spawn_blocking(move || {
            if audit_needs_initial_flush
                && let Err(err) = sweep_shared.persist_audit_log_sync()
            {
                tracing::warn!("Failed persisting recovered session audit history: {err}");
            }
            let dir = sweep_shared.current_transfers_dir();
            if let Ok(_imp) = ActiveUserImpersonationGuard::enter_for_transfers_dir(&dir) {
                let removed = cleanup_stale_transfer_files_recursive(
                    &dir,
                    Duration::from_secs(24 * 60 * 60),
                );
                if removed > 0 {
                    tracing::info!(
                        "Cleaned up {removed} orphaned partial transfer file(s) from {}",
                        dir.display()
                    );
                }
            }
        });
    }

    // Expose the local Named Pipe IPC server & graceful SCM worker-stop event listener when
    // running as the SYSTEM session worker so service stops/updates/session-switches restore
    // displays, disable Privacy Curtain, flush audit logs, and clean up `.vxd-part-*.tmp` cleanly!
    if cli.session_worker {
        ipc::spawn_ipc_server(shared.clone(), shutdown_rx.clone());
        let stop_shared = shared.clone();
        service::spawn_worker_stop_event_listener(move || {
            stop_shared.request_shutdown();
        });
    }

    // Zero-idle-CPU LAN mDNS responder (_versyxdesk._tcp.local., skipped on loopback binds)
    let mdns_task = discovery::spawn_host_mdns_task(&rt, shared.clone(), shutdown_rx.clone());

    // Single shared WASAPI loopback capture thread (sleeps at 0.0% CPU when idle or blocked)
    audio::spawn_host_audio_thread(shared.clone(), shutdown_rx.clone());

    // Single shared host CPU/RAM telemetry thread (parks at 0.0% CPU when idle or disabled)
    telemetry::spawn_host_telemetry_thread(shared.clone(), shutdown_rx.clone());

    // Single shared blocking clipboard watcher so multiple clients all receive local clipboard
    // updates (text + PNG screenshots) without racing `poll_local_change()` and without calling
    // Win32 OpenClipboard on Tokio. Parks on `clipboard_wake` at 0 wakeups/sec when idle or off.
    {
        let clip_shared = shared.clone();
        let clip_shutdown = shutdown_rx.clone();
        std::thread::Builder::new()
            .name("versyxdesk-host-clipboard".into())
            .spawn(move || {
                let mut was_parked = false;
                while !*clip_shutdown.borrow() {
                    let should_run = clip_shared.active_clients.load(Ordering::Acquire) > 0
                        && clip_shared.allow_clipboard.load(Ordering::Acquire);
                    if !should_run {
                        // Advance sequence without opening the clipboard so anything copied while
                        // idle or disabled is never retroactively leaked once sync resumes.
                        clip_shared.clipboard.discard_pending_local_change();
                        was_parked = true;
                        let (lock, cvar) = &*clip_shared.clipboard_wake;
                        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                        drop(cvar.wait_while(guard, |_| {
                            !*clip_shutdown.borrow()
                                && (clip_shared.active_clients.load(Ordering::Acquire) == 0
                                    || !clip_shared.allow_clipboard.load(Ordering::Acquire))
                        }));
                        continue;
                    }
                    if was_parked {
                        clip_shared.clipboard.discard_pending_local_change();
                        was_parked = false;
                    }
                    {
                        let (lock, cvar) = &*clip_shared.clipboard_wake;
                        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = cvar.wait_timeout_while(guard, Duration::from_millis(200), |_| {
                            !*clip_shutdown.borrow()
                                && clip_shared.active_clients.load(Ordering::Acquire) > 0
                                && clip_shared.allow_clipboard.load(Ordering::Acquire)
                        });
                    }
                    if *clip_shutdown.borrow()
                        || clip_shared.active_clients.load(Ordering::Acquire) == 0
                        || !clip_shared.allow_clipboard.load(Ordering::Acquire)
                    {
                        continue;
                    }
                    if is_input_desktop_secure() {
                        clip_shared.clipboard.discard_pending_local_change();
                        continue;
                    }
                    let include_images =
                        clip_shared.clipboard_image_listeners.load(Ordering::Acquire) > 0;
                    if let Some(change) = clip_shared.clipboard.poll_local_change(include_images) {
                        match change {
                            HostClipboardChange::Text(text) => {
                                let _ = clip_shared.clipboard_tx.send(text);
                            }
                            HostClipboardChange::Image(img) => {
                                let _ = clip_shared.clipboard_image_tx.send(Arc::new(img));
                            }
                        }
                    }
                }
            })
            .ok();
    }

    // Background dynamic QUIC (UDP + TLS 1.3) accept loop running on the exact same IP & port as
    // TCP. Parks at 0% idle CPU when disabled via `allow_quic`, degrades softly to TCP-only if UDP
    // port binding fails, and returns the live `Endpoint` on host shutdown so active QUIC clients
    // receive `DisconnectNotice` cleanly during `wait_for_clients_drain` before UDP teardown.
    let quic_shared = shared.clone();
    let quic_shutdown = shutdown_rx.clone();
    let quic_retry_handoff = cli.session_worker || is_post_update;
    let quic_server_task = rt.spawn(run_quic_server_loop(
        local_addr,
        quic_cert_der,
        quic_key_der,
        quic_shared,
        quic_shutdown,
        quic_retry_handoff,
    ));

    // Background TCP accept loop running on our 4-worker Tokio runtime
    let server_shared = shared.clone();
    let mut server_shutdown = shutdown_rx.clone();
    let server_task = rt.spawn(async move {
        let ctrl_c = tokio::signal::ctrl_c();
        tokio::pin!(ctrl_c);

        loop {
            tokio::select! {
                _ = &mut ctrl_c => {
                    server_shared.request_shutdown();
                    break;
                }
                _ = server_shutdown.changed() => {
                    if *server_shutdown.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, peer)) => {
                            let Ok(preauth_permit) = server_shared.preauth_sem.clone().try_acquire_owned() else {
                                tracing::warn!("Dropping {peer}: pre-auth connection limit reached");
                                drop(stream);
                                continue;
                            };
                            let acceptor_c = acceptor.clone();
                            let shared_c = server_shared.clone();
                            tokio::spawn(async move {
                                if let Err(err) = handle_client(stream, peer, acceptor_c, shared_c, preauth_permit).await {
                                    tracing::warn!("Client {peer} disconnected: {err}");
                                }
                            });
                        }
                        Err(err) => {
                            tracing::error!("TCP accept error: {err}");
                        }
                    }
                }
            }
        }
    });

    if is_headless {
        rt.block_on(async {
            let _ = server_task.await;
            let live_quic_ep = quic_server_task.await.ok().flatten();
            if let Some(t) = mdns_task {
                let _ = tokio::time::timeout(Duration::from_millis(400), t).await;
            }
            // Allow active client tasks to flush `0x19 DisconnectNotice(HostShutdown)` and TLS
            // `close_notify` cleanly before closing the QUIC UDP endpoint or Tokio runtime.
            wait_for_clients_drain(&shared, Duration::from_millis(1200)).await;
            if let Some(ep) = live_quic_ep {
                ep.close(
                    QuicVarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE),
                    b"host shutdown",
                );
                let _ = tokio::time::timeout(Duration::from_millis(200), ep.wait_idle()).await;
            }
            let cm = shared.curtain_manager.clone();
            let am = shared.annotation_manager.clone();
            let dm = shared.display_manager.clone();
            let gm = shared.gamepad_manager.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = gm.unplug_all();
                let _ = cm.disable();
                am.shutdown_sync();
                dm.restore_on_disconnect_or_shutdown(true)
            })
            .await;
            shared.flush_audit_persist().await;
        });
    } else {
        ui::run_host_gui_local(shared.clone(), cli.minimized, rt.clone(), launch_ctx);
        shared.request_shutdown();
        rt.block_on(async {
            let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
            let live_quic_ep = tokio::time::timeout(Duration::from_secs(2), quic_server_task)
                .await
                .ok()
                .and_then(|r| r.ok())
                .flatten();
            if let Some(t) = mdns_task {
                let _ = tokio::time::timeout(Duration::from_millis(400), t).await;
            }
            wait_for_clients_drain(&shared, Duration::from_millis(1200)).await;
            if let Some(ep) = live_quic_ep {
                ep.close(
                    QuicVarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE),
                    b"host shutdown",
                );
                let _ = tokio::time::timeout(Duration::from_millis(200), ep.wait_idle()).await;
            }
            let cm = shared.curtain_manager.clone();
            let am = shared.annotation_manager.clone();
            let dm = shared.display_manager.clone();
            let gm = shared.gamepad_manager.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = gm.unplug_all();
                let _ = cm.disable();
                am.shutdown_sync();
                dm.restore_on_disconnect_or_shutdown(true)
            })
            .await;
            shared.flush_audit_persist().await;
        });
    }

    Ok(())
}

/// Waits up to `max_wait` for all active client tasks to finish graceful teardown (flushing
/// `DisconnectNotice` and TLS `close_notify` plus releasing held input keys).
async fn wait_for_clients_drain(shared: &SharedHostState, max_wait: Duration) {
    let deadline = tokio::time::Instant::now() + max_wait;
    loop {
        let notified = shared.ui_notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if shared.active_clients.load(Ordering::Acquire) == 0 {
            break;
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        let _ = tokio::time::timeout(remaining, &mut notified).await;
    }
}

/// Idempotent RAII active-listener counter guard with optional condvar wakeup.
/// Guarantees background listener counts (`clipboard_image_listeners`, `telemetry_listeners`)
/// always return to zero on client disconnect, task abort, or panic.
struct ActiveListenerGuard {
    counter: Arc<AtomicU64>,
    wake: Option<Arc<(Mutex<()>, Condvar)>>,
    active: AtomicBool,
}

impl ActiveListenerGuard {
    fn acquire(counter: Arc<AtomicU64>, wake: Option<Arc<(Mutex<()>, Condvar)>>) -> Self {
        let prev = counter.fetch_add(1, Ordering::SeqCst);
        // Only wake the background condvar on the 0 -> 1 idle-to-active transition so additional
        // clients joining never disturb an active sampling cadence.
        if prev == 0
            && let Some(ref w) = wake
        {
            let (lock, cvar) = &**w;
            let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            cvar.notify_all();
        }
        Self {
            counter,
            wake,
            active: AtomicBool::new(true),
        }
    }

    fn release(&self) {
        if self.active.swap(false, Ordering::SeqCst) {
            let mut transitioned_to_zero = false;
            let mut cur = self.counter.load(Ordering::SeqCst);
            while cur > 0 {
                match self.counter.compare_exchange_weak(
                    cur,
                    cur - 1,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                ) {
                    Ok(_) => {
                        transitioned_to_zero = cur == 1;
                        break;
                    }
                    Err(actual) => cur = actual,
                }
            }
            if transitioned_to_zero
                && let Some(ref w) = self.wake
            {
                let (lock, cvar) = &**w;
                let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                cvar.notify_all();
            }
        }
    }
}

impl Drop for ActiveListenerGuard {
    fn drop(&mut self) {
        self.release();
    }
}

struct NegotiatedClientM2 {
    clipboard_image_capable: bool,
    clipboard_image_rx: Option<broadcast::Receiver<Arc<NativeClipboardImage>>>,
    clipboard_image_guard: Option<ActiveListenerGuard>,
    telemetry_capable: bool,
    telemetry_rx: Option<watch::Receiver<Option<HostTelemetryPayload>>>,
    telemetry_guard: Option<ActiveListenerGuard>,
    supports_disconnect_notice: bool,
}

/// Negotiates Milestone #2 (`v0.1.8+`) per-client capabilities while strictly preserving
/// 4-way backward compatibility with legacy `<= v0.1.7` clients:
/// - Legacy clients (`clipboard_image_capable == false && telemetry_capable == false`) NEVER
///   receive `0x17 ClipboardImageUpdate`, `0x18 HostTelemetry`, or `0x19 DisconnectNotice`, and
///   NEVER wake the host CPU/RAM telemetry sampler.
/// - Subscribes to channels BEFORE incrementing listener counters so early updates cannot be missed.
#[allow(clippy::too_many_arguments)]
fn negotiate_client_m2(
    client_auth: &ClientAuthPayload,
    host_clipboard_image_supported: bool,
    host_telemetry_supported: bool,
    clipboard_image_tx: &broadcast::Sender<Arc<NativeClipboardImage>>,
    clipboard_image_listeners: &Arc<AtomicU64>,
    telemetry_tx: &watch::Sender<Option<HostTelemetryPayload>>,
    telemetry_listeners: &Arc<AtomicU64>,
    telemetry_wake: &Arc<(Mutex<()>, Condvar)>,
) -> NegotiatedClientM2 {
    let clipboard_image_capable =
        client_auth.clipboard_image_capable && host_clipboard_image_supported;
    let clipboard_image_rx = clipboard_image_capable.then(|| clipboard_image_tx.subscribe());
    let clipboard_image_guard = clipboard_image_capable
        .then(|| ActiveListenerGuard::acquire(clipboard_image_listeners.clone(), None));

    let telemetry_capable = client_auth.telemetry_capable && host_telemetry_supported;
    let telemetry_rx = telemetry_capable.then(|| telemetry_tx.subscribe());
    let telemetry_guard = telemetry_capable.then(|| {
        ActiveListenerGuard::acquire(telemetry_listeners.clone(), Some(telemetry_wake.clone()))
    });

    // Any v0.1.8+ client advertises at least one M2 capability flag and understands 0x19.
    let supports_disconnect_notice =
        client_auth.clipboard_image_capable || client_auth.telemetry_capable;

    NegotiatedClientM2 {
        clipboard_image_capable,
        clipboard_image_rx,
        clipboard_image_guard,
        telemetry_capable,
        telemetry_rx,
        telemetry_guard,
        supports_disconnect_notice,
    }
}

/// Dispatches an inbound `0x29 UiTreeRequest` without blocking the client reader loop.
///
/// Enforces:
/// - Strict legacy gating (`client_ui_automation_capable == false` never emits `0x1A`)
/// - Live `allow_ui_automation` permission AND `pause_screen` privacy-shield checks (both before
///   and after query to eliminate TOCTOU, with zero metadata leakage when blocked)
/// - Per-client concurrency cap of 1 in-flight query via `client_uia_sem`
/// - Clean exit on client disconnect or dropped `shutdown_tx`
#[allow(clippy::too_many_arguments)]
fn dispatch_client_ui_tree_request(
    req: UiTreeRequestPayload,
    client_ui_automation_capable: bool,
    allow_ui_automation: &Arc<AtomicBool>,
    pause_screen: &Arc<AtomicBool>,
    uia: &UiAutomationHandle,
    client_uia_sem: &Arc<Semaphore>,
    client_uia_fast_err_sem: &Arc<Semaphore>,
    monitor: MonitorInfo,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
) {
    if !client_ui_automation_capable {
        return;
    }
    let req_id = req.request_id;
    let mon_idx = monitor.index;
    let blocked_msg = |allow_flag: &AtomicBool, pause_flag: &AtomicBool| -> Option<&'static str> {
        if pause_flag.load(Ordering::Acquire) {
            Some("UI inspection is blocked while screen capture is paused by the remote host.")
        } else if !allow_flag.load(Ordering::Acquire) {
            Some("UI inspection is disabled by the remote host.")
        } else {
            None
        }
    };
    let make_err_resp = move |msg: &str| {
        NativeMessage::UiTreeResponse(UiTreeResponsePayload {
            request_id: req_id,
            ok: false,
            error: Some(msg.into()),
            desktop_name: None,
            monitor_index: mon_idx,
            window_title: None,
            process_name: None,
            process_id: None,
            focused_node_id: None,
            truncated: false,
            elapsed_ms: 0,
            nodes: Vec::new(),
        })
    };

    async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
        loop {
            if *rx.borrow() {
                break;
            }
            if rx.changed().await.is_err() {
                break;
            }
        }
    }

    let send_fast_err = |msg: NativeMessage| {
        if let Err(mpsc::error::TrySendError::Full(msg)) = ctrl_tx.try_send(msg)
            && let Ok(fast_permit) = client_uia_fast_err_sem.clone().try_acquire_owned()
        {
            let ctrl_tx = ctrl_tx.clone();
            let mut shutdown_rx = shutdown_rx.clone();
            tokio::spawn(async move {
                let _fast_permit = fast_permit;
                tokio::select! {
                    _ = wait_shutdown(&mut shutdown_rx) => {}
                    _ = tokio::time::timeout(Duration::from_millis(1_500), ctrl_tx.send(msg)) => {}
                }
            });
        }
    };

    if let Some(msg) = blocked_msg(allow_ui_automation, pause_screen) {
        send_fast_err(make_err_resp(msg));
        return;
    }
    let Ok(permit) = client_uia_sem.clone().try_acquire_owned() else {
        send_fast_err(make_err_resp(
            "Another UI inspection request is already in progress.",
        ));
        return;
    };

    let allow = allow_ui_automation.clone();
    let pause = pause_screen.clone();
    let uia = uia.clone();
    let ctrl_tx = ctrl_tx.clone();
    let mut shutdown_rx = shutdown_rx.clone();
    tokio::spawn(async move {
        let _permit = permit;
        let resp = tokio::select! {
            _ = wait_shutdown(&mut shutdown_rx) => return,
            res = uia.inspect(req, monitor, Duration::from_millis(2_200)) => res,
        };
        let final_msg = if let Some(msg) = blocked_msg(&allow, &pause) {
            make_err_resp(msg)
        } else {
            NativeMessage::UiTreeResponse(resp)
        };
        tokio::select! {
            _ = wait_shutdown(&mut shutdown_rx) => {}
            _ = ctrl_tx.send(final_msg) => {}
        }
    });
}

/// Dispatches an inbound `0x35 WindowControlRequest` (List / Focus) off the client reader loop
/// onto the dedicated `"versyxdesk-host-uia"` OS worker thread.
///
/// Enforces:
/// - `pause_screen` privacy-shield checks before AND after worker execution (zero metadata leakage)
/// - `Focus` requires BOTH live host `allow_input` AND scoped token `scope_allow_input`
/// - Per-client concurrency cap of 1 in-flight request via `client_window_sem`
/// - Clean exit on client disconnect or dropped `shutdown_tx`
#[allow(clippy::too_many_arguments)]
fn dispatch_client_window_control_request(
    req: WindowControlRequestPayload,
    host_window_control_supported: bool,
    allow_input_check: Arc<dyn Fn() -> bool + Send + Sync>,
    scope_allow_input: bool,
    pause_screen: &Arc<AtomicBool>,
    uia: &UiAutomationHandle,
    client_window_sem: &Arc<Semaphore>,
    client_window_fast_err_sem: &Arc<Semaphore>,
    monitor: MonitorInfo,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
) {
    if !host_window_control_supported {
        return;
    }
    let req_id = req.request_id;
    let is_focus = matches!(req.action, WindowControlAction::Focus { .. });
    let blocked_msg =
        move |input_check: &dyn Fn() -> bool, pause_flag: &AtomicBool| -> Option<&'static str> {
            if pause_flag.load(Ordering::Acquire) {
                Some("Window control is blocked while screen capture is paused by the remote host.")
            } else if is_focus && !scope_allow_input {
                Some("Focusing windows is not permitted for this access token.")
            } else if is_focus && !input_check() {
                Some("Focusing windows is disabled because remote input is disabled on the host.")
            } else {
                None
            }
        };
    let make_err_resp = move |msg: &str| {
        NativeMessage::WindowControlResponse(WindowControlResponsePayload {
            request_id: req_id,
            ok: false,
            windows: Vec::new(),
            focused_hwnd: None,
            error: Some(msg.into()),
        })
    };

    async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
        loop {
            if *rx.borrow() {
                break;
            }
            if rx.changed().await.is_err() {
                break;
            }
        }
    }

    let send_fast_err = |msg: NativeMessage| {
        if let Err(mpsc::error::TrySendError::Full(msg)) = ctrl_tx.try_send(msg)
            && let Ok(fast_permit) = client_window_fast_err_sem.clone().try_acquire_owned()
        {
            let ctrl_tx = ctrl_tx.clone();
            let mut shutdown_rx = shutdown_rx.clone();
            tokio::spawn(async move {
                let _fast_permit = fast_permit;
                tokio::select! {
                    _ = wait_shutdown(&mut shutdown_rx) => {}
                    _ = tokio::time::timeout(Duration::from_millis(1_500), ctrl_tx.send(msg)) => {}
                }
            });
        }
    };

    if let Some(msg) = blocked_msg(allow_input_check.as_ref(), pause_screen) {
        send_fast_err(make_err_resp(msg));
        return;
    }
    let Ok(permit) = client_window_sem.clone().try_acquire_owned() else {
        send_fast_err(make_err_resp(
            "Another window control request is already in progress.",
        ));
        return;
    };

    let pause = pause_screen.clone();
    let uia = uia.clone();
    let ctrl_tx = ctrl_tx.clone();
    let mut shutdown_rx = shutdown_rx.clone();
    let pre_exec_input = allow_input_check.clone();
    let pre_exec_pause = pause.clone();
    let pre_exec_check: Arc<dyn Fn() -> Option<&'static str> + Send + Sync> =
        Arc::new(move || blocked_msg(pre_exec_input.as_ref(), &pre_exec_pause));
    tokio::spawn(async move {
        let _permit = permit;
        let resp = tokio::select! {
            _ = wait_shutdown(&mut shutdown_rx) => return,
            res = uia.window_control(req, monitor, Some(pre_exec_check), Duration::from_millis(2_200)) => res,
        };
        let final_msg = if let Some(msg) = blocked_msg(allow_input_check.as_ref(), &pause) {
            make_err_resp(msg)
        } else {
            NativeMessage::WindowControlResponse(resp)
        };
        tokio::select! {
            _ = wait_shutdown(&mut shutdown_rx) => {}
            _ = ctrl_tx.send(final_msg) => {}
        }
    });
}

/// Per-client clipboard broadcaster forwarding UTF-8 text on `ctrl_tx` and coalescing rich PNG
/// screenshots onto the dedicated lower-priority `clip_img_tx` tier so large images never stall
/// `Pong` keepalives or 48 kHz Opus audio.
async fn run_client_clipboard_task(
    ctrl_tx: mpsc::Sender<NativeMessage>,
    clip_img_tx: mpsc::Sender<NativeMessage>,
    allow_clipboard: Arc<AtomicBool>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut clip_rx: broadcast::Receiver<String>,
    mut clip_img_rx: Option<broadcast::Receiver<Arc<NativeClipboardImage>>>,
) {
    let mut pending_img: Option<Arc<NativeClipboardImage>> = None;

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            permit = clip_img_tx.reserve(), if pending_img.is_some() => {
                match permit {
                    Ok(permit) => {
                        if let Some(img) = pending_img.take()
                            && allow_clipboard.load(Ordering::Acquire)
                        {
                            permit.send(NativeMessage::ClipboardImageUpdate((*img).clone()));
                        }
                    }
                    Err(_) => break,
                }
            }
            res = clip_rx.recv() => {
                match res {
                    Ok(text) => {
                        if allow_clipboard.load(Ordering::Acquire) {
                            // Newer plain text supersedes any older backpressured clipboard image.
                            pending_img = None;
                            let _ = ctrl_tx.try_send(NativeMessage::ClipboardUpdate(text));
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            res = async {
                match clip_img_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            }, if clip_img_rx.is_some() => {
                match res {
                    Ok(img) => {
                        if allow_clipboard.load(Ordering::Acquire) {
                            pending_img = Some(img);
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => {
                        clip_img_rx = None;
                    }
                }
            }
        }
    }
}

/// Per-client coalescing subscriber forwarding `0x18 HostTelemetry` snapshots on `ctrl_tx`.
async fn run_client_telemetry_task(
    ctrl_tx: mpsc::Sender<NativeMessage>,
    allow_telemetry: Arc<AtomicBool>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut telemetry_rx: watch::Receiver<Option<HostTelemetryPayload>>,
) {
    let mut pending_tel: Option<HostTelemetryPayload> = if allow_telemetry.load(Ordering::Acquire) {
        *telemetry_rx.borrow_and_update()
    } else {
        None
    };

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            permit = ctrl_tx.reserve(), if pending_tel.is_some() => {
                match permit {
                    Ok(permit) => {
                        if let Some(tel) = pending_tel.take()
                            && allow_telemetry.load(Ordering::Acquire)
                        {
                            permit.send(NativeMessage::HostTelemetry(tel));
                        }
                    }
                    Err(_) => break,
                }
            }
            res = telemetry_rx.changed() => {
                if res.is_err() {
                    break;
                }
                if allow_telemetry.load(Ordering::Acquire) {
                    pending_tel = *telemetry_rx.borrow_and_update();
                } else {
                    pending_tel = None;
                }
            }
        }
    }
}

/// RAII lock guard ensuring `SharedHostState::remote_update_in_progress` is always cleared on
/// early return or panic unless explicitly disarmed right before process/service handoff.
pub(crate) struct RemoteUpdateInFlightGuard {
    flag: Arc<AtomicBool>,
    armed: bool,
}

impl RemoteUpdateInFlightGuard {
    pub(crate) fn try_acquire(flag: Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::Acquire)
            .ok()
            .map(|_| Self { flag, armed: true })
    }

    pub(crate) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for RemoteUpdateInFlightGuard {
    fn drop(&mut self) {
        if self.armed {
            self.flag.store(false, Ordering::Release);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RemoteUpdateDecision {
    Proceed,
    AlreadyUpToDate(String),
    Rejected(String),
}

/// Validates an official GitHub Release version against the host's running version and optional
/// client-requested target version. Enforces strict stable SemVer and anti-downgrade policy.
fn evaluate_remote_update_release(
    current_ver: &str,
    requested: Option<&str>,
    official_release_ver: &str,
) -> RemoteUpdateDecision {
    let Some(cur_sv) = updater::SemVer::parse(current_ver) else {
        return RemoteUpdateDecision::Rejected(format!(
            "Current host version \"{current_ver}\" is not valid SemVer."
        ));
    };
    let Some(rel_sv) = updater::SemVer::parse(official_release_ver) else {
        return RemoteUpdateDecision::Rejected(format!(
            "Official release version \"{official_release_ver}\" is not valid SemVer."
        ));
    };
    if rel_sv.is_prerelease() {
        return RemoteUpdateDecision::Rejected(
            "Refusing prerelease version for remote host self-update.".into(),
        );
    }
    if rel_sv <= cur_sv {
        return RemoteUpdateDecision::AlreadyUpToDate(format!(
            "VersyxDesk-Host is already up to date (v{cur_sv})."
        ));
    }
    if let Some(req_raw) = requested {
        let Some(req_sv) = updater::SemVer::parse(req_raw) else {
            return RemoteUpdateDecision::Rejected(format!(
                "Invalid requested target version \"{req_raw}\"."
            ));
        };
        if req_sv.is_prerelease() {
            return RemoteUpdateDecision::Rejected(
                "Refusing prerelease target version for remote host self-update.".into(),
            );
        }
        if req_sv <= cur_sv {
            return RemoteUpdateDecision::AlreadyUpToDate(format!(
                "VersyxDesk-Host is already at or above v{req_sv} (running v{cur_sv})."
            ));
        }
        if req_sv > rel_sv {
            return RemoteUpdateDecision::Rejected(format!(
                "Requested version v{req_sv} is not published on official GitHub Releases yet (latest is v{rel_sv})."
            ));
        }
    }
    RemoteUpdateDecision::Proceed
}

/// Per-client subscriber forwarding host-wide `0x1B HostUpdateStatus` broadcasts cleanly to
/// `remote_update_capable` clients only (legacy `<= v0.1.9` clients NEVER receive `0x1B`).
async fn run_client_remote_update_status_task(
    ctrl_tx: mpsc::Sender<NativeMessage>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut status_rx: broadcast::Receiver<HostUpdateStatusPayload>,
) {
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            res = status_rx.recv() => {
                match res {
                    Ok(status) => {
                        if ctrl_tx.send(NativeMessage::HostUpdateStatus(status)).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

/// Classifies an `UpdateCheckOutcome::UpToDate` response so in-progress release publishing
/// (`latest_version > current_version`) or an unpublished client-requested `target_version`
/// surfaces a clear `Failed` message rather than falsely claiming the host is up to date.
fn classify_up_to_date_outcome(
    current_version: &str,
    latest_version: Option<&str>,
    requested_target: Option<&str>,
) -> HostUpdateStatusPayload {
    let cur_sv = updater::SemVer::parse(current_version);
    if let (Some(cur), Some(latest)) = (cur_sv.as_ref(), latest_version)
        && let Some(lat_sv) = updater::SemVer::parse(latest)
        && lat_sv > *cur
    {
        return HostUpdateStatusPayload {
            phase: HostUpdatePhase::Failed,
            target_version: Some(latest.to_string()),
            downloaded_bytes: 0,
            total_bytes: None,
            message: None,
            error: Some(format!(
                "Release v{latest} is still publishing its Windows Host binary — please retry in a moment."
            )),
        };
    }
    if let (Some(cur), Some(req_ver)) = (cur_sv.as_ref(), requested_target)
        && let Some(req_sv) = updater::SemVer::parse(req_ver)
        && req_sv > *cur
    {
        return HostUpdateStatusPayload {
            phase: HostUpdatePhase::Failed,
            target_version: Some(req_ver.to_string()),
            downloaded_bytes: 0,
            total_bytes: None,
            message: None,
            error: Some(format!(
                "Requested version v{req_ver} is not available on official GitHub Releases yet (latest published is v{current_version})."
            )),
        };
    }
    HostUpdateStatusPayload {
        phase: HostUpdatePhase::UpToDate,
        target_version: Some(current_version.to_string()),
        downloaded_bytes: 0,
        total_bytes: None,
        message: Some(format!(
            "VersyxDesk-Host is already up to date (v{current_version})."
        )),
        error: None,
    }
}

fn dispatch_client_remote_update_request(
    req: HostUpdateRequestPayload,
    client_remote_update_capable: bool,
    shared: &Arc<SharedHostState>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    client_update_fast_err_sem: &Arc<Semaphore>,
    shutdown_rx: &watch::Receiver<bool>,
) {
    // Legacy `<= v0.1.9` clients MUST NEVER receive `0x1B HostUpdateStatus`.
    if !client_remote_update_capable {
        return;
    }

    async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
        loop {
            if *rx.borrow() {
                break;
            }
            if rx.changed().await.is_err() {
                break;
            }
        }
    }

    let send_fast_status = |status: HostUpdateStatusPayload| {
        let msg = NativeMessage::HostUpdateStatus(status.sanitized());
        if let Err(mpsc::error::TrySendError::Full(msg)) = ctrl_tx.try_send(msg)
            && let Ok(fast_permit) = client_update_fast_err_sem.clone().try_acquire_owned()
        {
            let ctrl_tx = ctrl_tx.clone();
            let mut shutdown_rx = shutdown_rx.clone();
            tokio::spawn(async move {
                let _fast_permit = fast_permit;
                tokio::select! {
                    _ = wait_shutdown(&mut shutdown_rx) => {}
                    _ = tokio::time::timeout(Duration::from_millis(1_500), ctrl_tx.send(msg)) => {}
                }
            });
        }
    };

    if !shared.remote_update_eligible {
        send_fast_status(HostUpdateStatusPayload {
            phase: HostUpdatePhase::Failed,
            target_version: req.target_version,
            downloaded_bytes: 0,
            total_bytes: None,
            message: None,
            error: Some(
                "This host installation does not support in-place remote updates (run as SYSTEM service or writable portable EXE)."
                    .into(),
            ),
        });
        return;
    }
    let validated = match req.validated() {
        Ok(v) => v,
        Err(err) => {
            send_fast_status(HostUpdateStatusPayload {
                phase: HostUpdatePhase::Failed,
                target_version: None,
                downloaded_bytes: 0,
                total_bytes: None,
                message: None,
                error: Some(err),
            });
            return;
        }
    };
    if !shared.allow_remote_update.load(Ordering::Acquire) {
        send_fast_status(HostUpdateStatusPayload {
            phase: HostUpdatePhase::Failed,
            target_version: validated.target_version,
            downloaded_bytes: 0,
            total_bytes: None,
            message: None,
            error: Some(
                "Remote host updates are disabled on this PC. Enable \"Allow remote updates\" in the Host Card Settings menu."
                    .into(),
            ),
        });
        return;
    }
    let Some(guard) = RemoteUpdateInFlightGuard::try_acquire(shared.remote_update_in_progress.clone())
    else {
        send_fast_status(HostUpdateStatusPayload {
            phase: HostUpdatePhase::Failed,
            target_version: validated.target_version,
            downloaded_bytes: 0,
            total_bytes: None,
            message: None,
            error: Some("A remote host update is already in progress.".into()),
        });
        return;
    };

    let shared_c = shared.clone();
    tokio::spawn(async move {
        run_remote_host_update_task(shared_c, validated, guard).await;
    });
}

async fn run_remote_host_update_task(
    shared: Arc<SharedHostState>,
    req: HostUpdateRequestPayload,
    mut guard: RemoteUpdateInFlightGuard,
) {
    let mut host_shutdown_rx = shared.shutdown_tx.subscribe();
    let emit = |status: HostUpdateStatusPayload| {
        let _ = shared.remote_update_status_tx.send(status.sanitized());
    };
    let current_ver = env!("CARGO_PKG_VERSION");

    async fn wait_host_shutdown(rx: &mut watch::Receiver<bool>) {
        loop {
            if *rx.borrow() {
                break;
            }
            if rx.changed().await.is_err() {
                break;
            }
        }
    }

    if *host_shutdown_rx.borrow() {
        return;
    }

    emit(HostUpdateStatusPayload {
        phase: HostUpdatePhase::Checking,
        target_version: req.target_version.clone(),
        downloaded_bytes: 0,
        total_bytes: None,
        message: Some(format!(
            "Checking official GitHub Releases (current v{current_ver})…"
        )),
        error: None,
    });

    // Always query pinned official GitHub Releases HTTPS (never client-supplied URLs or env overrides).
    let check_res = tokio::select! {
        _ = wait_host_shutdown(&mut host_shutdown_rx) => {
            tracing::info!("Aborted remote host update check due to host shutdown");
            return;
        }
        res = updater::check_for_official_update(UpdateTarget::Host, current_ver) => res,
    };
    let check = match check_res {
        Ok(res) => res,
        Err(err) => {
            tracing::warn!("Remote host update check failed: {err}");
            emit(HostUpdateStatusPayload {
                phase: HostUpdatePhase::Failed,
                target_version: req.target_version,
                downloaded_bytes: 0,
                total_bytes: None,
                message: None,
                error: Some(format!("Update check failed: {err}")),
            });
            return;
        }
    };

    let release = match check.outcome {
        UpdateCheckOutcome::UpToDate {
            current_version,
            latest_version,
        } => {
            emit(classify_up_to_date_outcome(
                &current_version,
                latest_version.as_deref(),
                req.target_version.as_deref(),
            ));
            return;
        }
        UpdateCheckOutcome::UpdateAvailable(rel) => rel,
    };

    match evaluate_remote_update_release(
        current_ver,
        req.target_version.as_deref(),
        &release.version,
    ) {
        RemoteUpdateDecision::Proceed => {}
        RemoteUpdateDecision::AlreadyUpToDate(msg) => {
            emit(HostUpdateStatusPayload {
                phase: HostUpdatePhase::UpToDate,
                target_version: Some(current_ver.to_string()),
                downloaded_bytes: 0,
                total_bytes: None,
                message: Some(msg),
                error: None,
            });
            return;
        }
        RemoteUpdateDecision::Rejected(err) => {
            emit(HostUpdateStatusPayload {
                phase: HostUpdatePhase::Failed,
                target_version: Some(release.version),
                downloaded_bytes: 0,
                total_bytes: None,
                message: None,
                error: Some(err),
            });
            return;
        }
    }

    let target_ver = release.version.clone();
    emit(HostUpdateStatusPayload {
        phase: HostUpdatePhase::Downloading,
        target_version: Some(target_ver.clone()),
        downloaded_bytes: 0,
        total_bytes: (release.asset_size > 0).then_some(release.asset_size),
        message: Some(format!("Downloading VersyxDesk-Host v{target_ver}…")),
        error: None,
    });

    let staging_root = if shared.running_as_service {
        shared.data_dir.clone()
    } else {
        update_ui::resolve_user_data_dir(&shared.data_dir)
    };

    let status_tx_prog = shared.remote_update_status_tx.clone();
    let target_ver_prog = target_ver.clone();
    let last_emit = Mutex::new((Instant::now() - Duration::from_secs(1), None::<updater::DownloadStage>));
    let on_progress = move |prog: updater::DownloadProgress| {
        let mut st = last_emit.lock().unwrap_or_else(|e| e.into_inner());
        let stage_changed = st.1 != Some(prog.stage);
        if !stage_changed && st.0.elapsed() < Duration::from_millis(250) {
            return;
        }
        st.0 = Instant::now();
        st.1 = Some(prog.stage);
        let (phase, msg) = match prog.stage {
            updater::DownloadStage::FetchingChecksums => (
                HostUpdatePhase::Checking,
                format!("Fetching SHA256SUMS.txt for v{target_ver_prog}…"),
            ),
            updater::DownloadStage::DownloadingBinary => (
                HostUpdatePhase::Downloading,
                format!("Downloading VersyxDesk-Host v{target_ver_prog}…"),
            ),
            updater::DownloadStage::VerifyingChecksum | updater::DownloadStage::ReadyToInstall => (
                HostUpdatePhase::Verifying,
                format!("Verifying SHA-256 & PE signature for v{target_ver_prog}…"),
            ),
        };
        let _ = status_tx_prog.send(
            HostUpdateStatusPayload {
                phase,
                target_version: Some(target_ver_prog.clone()),
                downloaded_bytes: prog.downloaded_bytes,
                total_bytes: prog.total_bytes,
                message: Some(msg),
                error: None,
            }
            .sanitized(),
        );
    };

    // Always pin strictly to official GitHub HTTPS (`allow_loopback_http = false`), while choosing
    // the correct staging ACL policy: `SystemAdminsOnly` for SYSTEM service `%ProgramData%` and
    // `OwnerOnly` for unelevated standalone `%LOCALAPPDATA%` so the interactive user is never
    // locked out of their own staging directory.
    let download_fut = async {
        if shared.running_as_service {
            updater::download_and_verify_official_update_to_dir(
                &release,
                UpdateTarget::Host,
                &staging_root,
                on_progress,
            )
            .await
        } else {
            updater::download_and_verify_update_to_dir(
                &release,
                UpdateTarget::Host,
                &staging_root,
                false,
                on_progress,
            )
            .await
        }
    };
    let download_res = tokio::select! {
        _ = wait_host_shutdown(&mut host_shutdown_rx) => {
            tracing::info!("Aborted remote host update download due to host shutdown");
            return;
        }
        res = download_fut => res,
    };

    let staged = match download_res {
        Ok(s) => s,
        Err(err) => {
            let cleanup_staging = staging_root.clone();
            let cleanup_data_dir = shared.data_dir.clone();
            let is_service = shared.running_as_service;
            let _ = tokio::task::spawn_blocking(move || {
                updater::prune_stale_staging_dirs(&cleanup_staging, is_service, current_ver);
                if is_service {
                    let _ = restrict_service_data_dir(&cleanup_data_dir);
                }
            })
            .await;
            tracing::warn!("Remote host update v{target_ver} download/verify failed: {err}");
            emit(HostUpdateStatusPayload {
                phase: HostUpdatePhase::Failed,
                target_version: Some(target_ver),
                downloaded_bytes: 0,
                total_bytes: None,
                message: None,
                error: Some(format!("Download/verification failed: {err}")),
            });
            return;
        }
    };

    if *host_shutdown_rx.borrow() {
        tracing::info!("Skipping remote host update install because host is shutting down");
        return;
    }

    if shared.running_as_service {
        let lock_dir = shared.data_dir.clone();
        let acl_res = tokio::task::spawn_blocking(move || restrict_service_data_dir(&lock_dir))
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(format!("ACL hardening task failed: {e}"))));
        if let Err(err) = acl_res {
            tracing::warn!("Failed re-locking service data dir after remote update staging: {err}");
            emit(HostUpdateStatusPayload {
                phase: HostUpdatePhase::Failed,
                target_version: Some(target_ver),
                downloaded_bytes: 0,
                total_bytes: None,
                message: None,
                error: Some(format!("Service directory ACL hardening failed: {err}")),
            });
            return;
        }
    }

    // Re-check host owner policy right before committing the binary swap.
    if !shared.allow_remote_update.load(Ordering::Acquire) {
        emit(HostUpdateStatusPayload {
            phase: HostUpdatePhase::Failed,
            target_version: Some(target_ver),
            downloaded_bytes: 0,
            total_bytes: None,
            message: None,
            error: Some("Remote host updates were disabled on the host before installation.".into()),
        });
        return;
    }

    emit(HostUpdateStatusPayload {
        phase: HostUpdatePhase::Installing,
        target_version: Some(target_ver.clone()),
        downloaded_bytes: staged.size_bytes,
        total_bytes: Some(staged.size_bytes),
        message: Some(format!("Applying verified update v{target_ver}…")),
        error: None,
    });

    if shared.running_as_service {
        emit(HostUpdateStatusPayload {
            phase: HostUpdatePhase::Restarting,
            target_version: Some(target_ver.clone()),
            downloaded_bytes: staged.size_bytes,
            total_bytes: Some(staged.size_bytes),
            message: Some(format!(
                "Restarting VersyxDeskHost SYSTEM service into v{target_ver}…"
            )),
            error: None,
        });
        // Give connected clients ~150ms to receive `0x1B Restarting` before spawning the detached
        // breakaway `--update-service` helper. Keep `guard` armed and monitor the helper process
        // so that if `--update-service` fails before stopping SCM (e.g., GitHub 429 or disk full),
        // `remote_update_in_progress` is released and connected clients receive `HostUpdatePhase::Failed`.
        tokio::select! {
            _ = wait_host_shutdown(&mut host_shutdown_rx) => return,
            _ = tokio::time::sleep(Duration::from_millis(150)) => {}
        }

        let ver_arg = target_ver.clone();
        let staged_path = staged.staged_path.clone();
        let sha_arg = staged.sha256_hex.clone();
        let spawn_res = tokio::task::spawn_blocking(move || {
            service::spawn_detached_service_updater(&ver_arg, &staged_path, &sha_arg)
        })
        .await
        .unwrap_or_else(|e| Err(format!("Updater spawn task failed: {e}")));

        match spawn_res {
            Ok(child) => {
                tracing::info!(
                    "Spawned detached breakaway --update-service helper for remote update to v{target_ver}"
                );
                let shared_mon = shared.clone();
                let ver_mon = target_ver.clone();
                tokio::spawn(async move {
                    let _guard = guard;
                    let wait_res = tokio::task::spawn_blocking(move || child.wait_for_exit())
                        .await
                        .unwrap_or_else(|e| Err(format!("Updater wait task failed: {e}")));
                    if *shared_mon.shutdown_tx.borrow() {
                        return;
                    }
                    let err_msg = match wait_res {
                        Ok(0) => {
                            // Unexpected for `--update-service` to return 0 without stopping this worker.
                            format!(
                                "Service updater exited unexpectedly while v{current_ver} was still running."
                            )
                        }
                        Ok(code) => {
                            let desc = service::update_exit::describe(code);
                            format!("Service update to v{ver_mon} failed ({desc}, exit code {code}).")
                        }
                        Err(err) => {
                            format!("Failed monitoring detached service updater for v{ver_mon}: {err}")
                        }
                    };
                    tracing::warn!("{err_msg}");
                    let _ = shared_mon.remote_update_status_tx.send(
                        HostUpdateStatusPayload {
                            phase: HostUpdatePhase::Failed,
                            target_version: Some(ver_mon),
                            downloaded_bytes: 0,
                            total_bytes: None,
                            message: None,
                            error: Some(err_msg),
                        }
                        .sanitized(),
                    );
                });
            }
            Err(err) => {
                tracing::warn!("Failed spawning detached service updater for v{target_ver}: {err}");
                emit(HostUpdateStatusPayload {
                    phase: HostUpdatePhase::Failed,
                    target_version: Some(target_ver),
                    downloaded_bytes: 0,
                    total_bytes: None,
                    message: None,
                    error: Some(err),
                });
            }
        }
        return;
    }

    // Standalone writable executable path: preflight, swap + relaunch, then request clean shutdown.
    let preflight_staged = staged.clone();
    let preflight_res =
        tokio::task::spawn_blocking(move || updater::preflight_staged_update(&preflight_staged))
            .await
            .unwrap_or_else(|e| Err(format!("Update preflight failed: {e}")));
    if let Err(err) = preflight_res {
        emit(HostUpdateStatusPayload {
            phase: HostUpdatePhase::Failed,
            target_version: Some(target_ver),
            downloaded_bytes: 0,
            total_bytes: None,
            message: None,
            error: Some(err),
        });
        return;
    }

    if *host_shutdown_rx.borrow() {
        return;
    }

    emit(HostUpdateStatusPayload {
        phase: HostUpdatePhase::Restarting,
        target_version: Some(target_ver.clone()),
        downloaded_bytes: staged.size_bytes,
        total_bytes: Some(staged.size_bytes),
        message: Some(format!(
            "Replacing VersyxDesk-Host binary and restarting into v{target_ver}…"
        )),
        error: None,
    });
    tokio::select! {
        _ = wait_host_shutdown(&mut host_shutdown_rx) => return,
        _ = tokio::time::sleep(Duration::from_millis(150)) => {}
    }

    let relaunch_args = update_ui::build_relaunch_args(
        &shared.relaunch_args,
        shared.hidden_in_tray.load(Ordering::Relaxed),
    );
    let swap_res = tokio::task::spawn_blocking(move || {
        updater::apply_staged_update_and_relaunch_with_args(&staged, &relaunch_args)
    })
    .await
    .unwrap_or_else(|e| Err(format!("Update swap task failed: {e}")));

    match swap_res {
        Ok(()) => {
            tracing::info!(
                "Swapped standalone VersyxDesk-Host to v{target_ver} and spawned replacement; shutting down current process"
            );
            guard.disarm();
            shared.restart_exit_requested.store(true, Ordering::SeqCst);
            shared.request_shutdown();
            shared.ui_notify.notify_waiters();
        }
        Err(err) => {
            tracing::warn!("Standalone remote host update swap failed: {err}");
            emit(HostUpdateStatusPayload {
                phase: HostUpdatePhase::Failed,
                target_version: Some(target_ver),
                downloaded_bytes: 0,
                total_bytes: None,
                message: None,
                error: Some(err),
            });
        }
    }
}

fn disconnect_notice_for_kind(kind: HostDisconnectKind) -> DisconnectNoticePayload {
    match kind {
        HostDisconnectKind::OwnerKicked => DisconnectNoticePayload {
            reason: "Disconnected by host owner.".into(),
            allow_reconnect: false,
        },
        HostDisconnectKind::HostShutdown => DisconnectNoticePayload {
            reason: "Host is shutting down or restarting.".into(),
            allow_reconnect: true,
        },
        HostDisconnectKind::HostPowerSleep => DisconnectNoticePayload {
            reason: "Remote PC is entering sleep mode.".into(),
            allow_reconnect: false,
        },
        HostDisconnectKind::TokenRevoked => DisconnectNoticePayload {
            reason: "Access token revoked by host owner.".into(),
            allow_reconnect: false,
        },
        HostDisconnectKind::TokenExpired => DisconnectNoticePayload {
            reason: "Guest access token expired.".into(),
            allow_reconnect: false,
        },
    }
}

async fn wait_matching_disconnect(
    rx: &mut broadcast::Receiver<DisconnectSignal>,
    client_id: u64,
    token_id: &str,
) -> HostDisconnectKind {
    loop {
        match rx.recv().await {
            Ok(sig) => {
                if sig.matches(client_id, token_id) {
                    return sig.kind;
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => return HostDisconnectKind::OwnerKicked,
            Err(broadcast::error::RecvError::Closed) => return HostDisconnectKind::HostShutdown,
        }
    }
}

struct NegotiatedClientAudio {
    capable: bool,
    rx: Option<broadcast::Receiver<Arc<NativeAudioFrame>>>,
    status_rx: Option<watch::Receiver<AudioStatusPayload>>,
}

/// Negotiates native remote cursor shape streaming (`0x1C CursorShapeUpdate`) from `ClientAuth`.
/// Legacy clients (`v0.1.13` and older) omit `cursorShapeCapable` (defaults to `false`) so the
/// host never emits unknown tag `0x1C` on legacy connections.
fn negotiate_client_cursor_shape(
    client_auth: &ClientAuthPayload,
    host_cursor_shape_supported: bool,
) -> bool {
    client_auth.cursor_shape_capable && host_cursor_shape_supported
}

/// Negotiates single-TLS simultaneous multi-monitor streaming (`0x2B` / `0x2C`) from `ClientAuth`.
/// Legacy clients (`v0.1.13` and older) omit `multiMonitorCapable` (defaults to `false`).
fn negotiate_client_multi_monitor(
    client_auth: &ClientAuthPayload,
    host_multi_monitor_supported: bool,
) -> bool {
    client_auth.multi_monitor_capable && host_multi_monitor_supported
}

/// Negotiates bidirectional chunked file transfers (`0x1D..=0x1F`, `0x2D..=0x30`) from `ClientAuth`.
/// Legacy clients (`v0.1.15` and older) omit `fileTransferV2Capable` (defaults to `false`) so the
/// host never emits unknown v2 transfer tags on legacy connections.
fn negotiate_client_file_transfer_v2(
    client_auth: &ClientAuthPayload,
    host_file_transfer_v2_supported: bool,
) -> bool {
    client_auth.file_transfer_v2_capable && host_file_transfer_v2_supported
}

/// Negotiates safe human-confirmed remote power actions (`0x31`/`0x40`) from `ClientAuth`.
/// Legacy clients (`v0.1.15` and older) omit `powerActionsCapable` (defaults to `false`) so the
/// host never emits unknown tag `0x40` on legacy connections.
fn negotiate_client_power_actions(
    client_auth: &ClientAuthPayload,
    host_power_actions_supported: bool,
) -> bool {
    client_auth.power_actions_capable && host_power_actions_supported
}

/// Negotiates dynamic display resolution/DPI mode control (`0x32`/`0x42`) from `ClientAuth`.
/// Legacy clients (`<= v0.1.16`) omit `displayModeCapable` (defaults to `false`) so the host
/// never emits unknown tag `0x42` on legacy connections.
fn negotiate_client_display_mode(
    client_auth: &ClientAuthPayload,
    host_display_resize_supported: bool,
) -> bool {
    client_auth.display_mode_capable && host_display_resize_supported
}

/// Negotiates Privacy Curtain Mode (`0x33`/`0x43`) from `ClientAuth`.
/// Legacy clients (`<= v0.1.16`) omit `privacyCurtainCapable` (defaults to `false`) so the host
/// never emits unknown tag `0x43` on legacy connections.
fn negotiate_client_privacy_curtain(
    client_auth: &ClientAuthPayload,
    host_privacy_curtain_supported: bool,
) -> bool {
    client_auth.privacy_curtain_capable && host_privacy_curtain_supported
}

fn negotiate_client_multi_monitor_video(
    client_auth: &ClientAuthPayload,
    host_multi_monitor_video_supported: bool,
) -> bool {
    client_auth.multi_monitor_video_capable && host_multi_monitor_video_supported
}

fn negotiate_client_relative_mouse(
    client_auth: &ClientAuthPayload,
    host_relative_mouse_supported: bool,
) -> bool {
    client_auth.relative_mouse_capable && host_relative_mouse_supported
}

fn negotiate_client_pen_input(
    client_auth: &ClientAuthPayload,
    host_pen_input_supported: bool,
) -> bool {
    client_auth.pen_input_capable && host_pen_input_supported
}

fn negotiate_client_precision_gesture(
    client_auth: &ClientAuthPayload,
    host_precision_gesture_supported: bool,
) -> bool {
    client_auth.precision_gesture_capable && host_precision_gesture_supported
}

/// Builds a sanitized rejected `AuthResultPayload` guaranteed to leak ZERO post-auth metadata.
fn rejected_auth_result(message: String) -> AuthResultPayload {
    AuthResultPayload {
        ok: false,
        message,
        server_hmac: [0u8; 32],
        host_name: String::new(),
        host_version: String::new(),
        monitors: Vec::new(),
        active_monitor: 0,
        width: 0,
        height: 0,
        audio_supported: false,
        audio_allowed: false,
        audio_sample_rate: 0,
        audio_channels: 0,
        clipboard_image_supported: false,
        telemetry_supported: false,
        ui_automation_supported: false,
        ui_automation_allowed: false,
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
        privacy_curtain_supported: false,
        privacy_curtain_allowed: false,
        privacy_curtain_active: false,
        privacy_curtain_local_input_locked: false,
        video_h264_supported: false,
        video_hevc_supported: false,
        multi_monitor_video_supported: false,
        video_encoder_name: None,
        token_label: None,
        token_role: None,
        token_expires_at: None,
        input_allowed: None,
        clipboard_allowed: None,
        files_allowed: None,
        window_control_supported: false,
        relative_mouse_supported: false,
        pen_input_supported: false,
        precision_gesture_supported: false,
        annotations_supported: false,
        annotations_allowed: false,
        support_chat_supported: false,
        support_chat_allowed: false,
        remote_shell_supported: false,
        remote_shell_allowed: false,
        file_browser_supported: false,
        file_browser_allowed: false,
        touch_input_supported: false,
        gamepad_supported: false,
        gamepad_allowed: false,
        gamepad_driver_available: false,
        mobile_abr_supported: false,
    }
}

/// Negotiates per-client audio subscriptions from `ClientAuthPayload` while strictly preserving
/// backward compatibility with legacy `<= v0.1.6` clients (`audio_capable == false`):
/// - Legacy clients NEVER subscribe to `audio_tx` / `audio_status_tx` and NEVER wake WASAPI.
/// - Capable clients subscribe BEFORE waking WASAPI via `set_listening(true)` so early status
///   updates cannot be missed.
fn negotiate_client_audio(
    client_auth: &ClientAuthPayload,
    host_audio_supported: bool,
    audio_tx: &broadcast::Sender<Arc<NativeAudioFrame>>,
    audio_status_tx: &watch::Sender<AudioStatusPayload>,
    audio_listener_guard: &AudioListenerGuard,
) -> NegotiatedClientAudio {
    let capable = client_auth.audio_capable && host_audio_supported;
    let rx = capable.then(|| audio_tx.subscribe());
    let status_rx = capable.then(|| audio_status_tx.subscribe());
    if capable && client_auth.enable_audio {
        audio_listener_guard.set_listening(true);
    }
    NegotiatedClientAudio {
        capable,
        rx,
        status_rx,
    }
}

struct AbortOnDropGuard {
    handles: Vec<tokio::task::JoinHandle<()>>,
}

impl AbortOnDropGuard {
    fn new() -> Self {
        Self {
            handles: Vec::new(),
        }
    }

    fn push(&mut self, handle: tokio::task::JoinHandle<()>) {
        self.handles.push(handle);
    }

    async fn abort_and_wait(&mut self) {
        for h in self.handles.drain(..) {
            h.abort();
            let _ = h.await;
        }
    }

    /// Waits up to `grace` total for tasks to exit cleanly (e.g. flushing stream FINs), then aborts
    /// and awaits any remaining unfinished tasks without detaching handles on timeout.
    async fn finish_or_abort(&mut self, grace: Duration) {
        let deadline = tokio::time::Instant::now() + grace;
        while !self.handles.is_empty() {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            if rem.is_zero() {
                break;
            }
            if tokio::time::timeout(rem, &mut self.handles[0]).await.is_ok() {
                self.handles.swap_remove(0);
            } else {
                break;
            }
        }
        self.abort_and_wait().await;
    }
}

impl Drop for AbortOnDropGuard {
    fn drop(&mut self) {
        for h in self.handles.drain(..) {
            h.abort();
        }
    }
}

/// Resolves once a boolean `watch::Receiver` becomes `true` OR its `Sender` is dropped.
async fn wait_watch_true_or_closed(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow() || rx.changed().await.is_err() {
            return;
        }
    }
}

fn is_watch_true_or_closed(rx: &watch::Receiver<bool>) -> bool {
    *rx.borrow() || rx.has_changed().is_err()
}

/// Dynamic QUIC (UDP + TLS 1.3, ALPN `versyxdesk-v2`) accept loop running alongside the host's TCP
/// listener on the exact same `local_addr`. Parks at 0% idle CPU when disabled via `allow_quic`,
/// degrades softly to TCP-only if UDP port binding fails, and returns any live `QuicEndpoint` on
/// host shutdown so active QUIC clients can flush `DisconnectNotice` before UDP teardown.
async fn run_quic_server_loop(
    local_addr: SocketAddr,
    cert_der: Vec<u8>,
    key_der: zeroize::Zeroizing<Vec<u8>>,
    shared: Arc<SharedHostState>,
    mut shutdown_rx: watch::Receiver<bool>,
    retry_on_startup: bool,
) -> Option<QuicEndpoint> {
    let mut logged_bind_err = false;
    let mut first_bind = true;

    while !is_watch_true_or_closed(&shutdown_rx) {
        if !shared.allow_quic.load(Ordering::Acquire) {
            if shared.quic_active.swap(false, Ordering::AcqRel) {
                shared.discovery_notify.notify_waiters();
                shared.ui_notify.notify_waiters();
            }
            let notified = shared.quic_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if is_watch_true_or_closed(&shutdown_rx) || shared.allow_quic.load(Ordering::Acquire) {
                continue;
            }
            tokio::select! {
                _ = wait_watch_true_or_closed(&mut shutdown_rx) => {}
                _ = &mut notified => {}
            }
            continue;
        }

        let endpoint = {
            let mut bound = None;
            // Retry transiently busy UDP ports on startup handoff (3s) AND on live disable->enable
            // toggles (1.5s) while Windows finishes releasing the previous Endpoint's UDP handle.
            let retry_window = if first_bind && retry_on_startup {
                Duration::from_secs(3)
            } else {
                Duration::from_millis(1500)
            };
            let retry_deadline = Instant::now() + retry_window;
            first_bind = false;
            loop {
                match bind_quic_server_endpoint(local_addr, cert_der.clone(), (*key_der).clone()) {
                    Ok(ep) => {
                        bound = Some(ep);
                        break;
                    }
                    Err(err) => {
                        if Instant::now() < retry_deadline
                            && !is_watch_true_or_closed(&shutdown_rx)
                            && shared.allow_quic.load(Ordering::Acquire)
                        {
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            continue;
                        }
                        if !logged_bind_err {
                            tracing::warn!(
                                "QUIC UDP listener unavailable on {local_addr} (continuing TCP-only): {err}"
                            );
                            logged_bind_err = true;
                        }
                        break;
                    }
                }
            }
            bound
        };

        let Some(endpoint) = endpoint else {
            if shared.quic_active.swap(false, Ordering::AcqRel) {
                shared.discovery_notify.notify_waiters();
                shared.ui_notify.notify_waiters();
            }
            let notified = shared.quic_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if is_watch_true_or_closed(&shutdown_rx) || !shared.allow_quic.load(Ordering::Acquire) {
                continue;
            }
            tokio::select! {
                _ = wait_watch_true_or_closed(&mut shutdown_rx) => {}
                _ = &mut notified => {}
                _ = tokio::time::sleep(Duration::from_secs(15)) => {}
            }
            continue;
        };

        let tailscale_server_cfg = match build_quic_server_config_with_mtu_cap(
            cert_der.clone(),
            (*key_der).clone(),
            Some(QUIC_TAILSCALE_SAFE_MTU_UPPER_BOUND),
        ) {
            Ok(cfg) => Some(Arc::new(cfg)),
            Err(err) => {
                tracing::warn!(
                    "Failed building Tailscale MTU-capped QUIC ServerConfig (falling back to default MTU): {err}"
                );
                None
            }
        };
        let local_is_tailscale = is_tailscale_ip(local_addr.ip());

        logged_bind_err = false;
        shared.quic_active.store(true, Ordering::Release);
        shared.discovery_notify.notify_waiters();
        shared.ui_notify.notify_waiters();
        tracing::info!("QUIC (UDP + TLS 1.3) listener active on {local_addr}");

        let mut shutdown_exit = false;
        loop {
            let notified = shared.quic_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            if is_watch_true_or_closed(&shutdown_rx) {
                shutdown_exit = true;
                break;
            }
            if !shared.allow_quic.load(Ordering::Acquire) {
                break;
            }

            tokio::select! {
                _ = wait_watch_true_or_closed(&mut shutdown_rx) => {
                    shutdown_exit = true;
                    break;
                }
                _ = &mut notified => {
                    if !shared.allow_quic.load(Ordering::Acquire) {
                        break;
                    }
                }
                incoming_opt = endpoint.accept() => {
                    let Some(incoming) = incoming_opt else {
                        break;
                    };
                    let peer = incoming.remote_address();
                    if let Some(remaining) = shared
                        .auth_limiter
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .check_locked(peer.ip())
                    {
                        // Do NOT append to `audit_log` on every unauthenticated UDP Initial from an
                        // already-locked-out IP (the lockout itself was audited on the 5th failure);
                        // prevents spoofed UDP floods from evicting legitimate audit history.
                        tracing::debug!(
                            "Refusing QUIC incoming from locked-out {peer} ({}s remaining)",
                            remaining.as_secs().max(1)
                        );
                        incoming.refuse();
                        continue;
                    }
                    let Ok(preauth_permit) = shared.preauth_sem.clone().try_acquire_owned() else {
                        tracing::warn!("Dropping QUIC {peer}: pre-auth connection limit reached");
                        incoming.refuse();
                        continue;
                    };
                    let shared_c = shared.clone();
                    let ts_cfg_opt = if local_is_tailscale || is_tailscale_ip(peer.ip()) {
                        tailscale_server_cfg.clone()
                    } else {
                        None
                    };
                    tokio::spawn(async move {
                        let connecting = match ts_cfg_opt {
                            Some(ts_cfg) => match incoming.accept_with(ts_cfg) {
                                Ok(c) => c,
                                Err(err) => {
                                    tracing::debug!("QUIC accept_with failed from {peer}: {err}");
                                    return;
                                }
                            },
                            None => match incoming.accept() {
                                Ok(c) => c,
                                Err(err) => {
                                    tracing::debug!("QUIC accept failed from {peer}: {err}");
                                    return;
                                }
                            },
                        };
                        let conn = match tokio::time::timeout(Duration::from_secs(10), connecting).await {
                            Ok(Ok(c)) => c,
                            Ok(Err(err)) => {
                                tracing::debug!("QUIC handshake failed from {peer}: {err}");
                                return;
                            }
                            Err(_) => {
                                tracing::debug!("QUIC handshake timed out from {peer}");
                                return;
                            }
                        };
                        if let Err(err) =
                            handle_client_quic(conn, peer, shared_c, preauth_permit).await
                        {
                            tracing::warn!("QUIC client {peer} disconnected: {err}");
                        }
                    });
                }
            }
        }

        if shared.quic_active.swap(false, Ordering::AcqRel) {
            shared.discovery_notify.notify_waiters();
            shared.ui_notify.notify_waiters();
        }
        if shutdown_exit {
            return Some(endpoint);
        }
        // Toggled off while host remains running: stop accepting, let Quinn drain/close the UDP
        // socket cleanly so an immediate toggle back ON does not hit `WSAEADDRINUSE`.
        endpoint.close(
            QuicVarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE),
            b"quic disabled",
        );
        let _ = tokio::time::timeout(Duration::from_millis(250), endpoint.wait_idle()).await;
        tracing::info!("QUIC (UDP + TLS 1.3) listener stopped on {local_addr}");
    }
    None
}

fn is_graceful_quic_close(conn: &QuicConnection) -> bool {
    matches!(
        conn.close_reason(),
        Some(QuicConnectionError::ApplicationClosed(ref frame))
            if frame.error_code == QuicVarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE)
    )
}

enum ClientTransport {
    TcpTls {
        stream: TcpStream,
        acceptor: TlsAcceptor,
    },
    Quic {
        conn: QuicConnection,
    },
}

enum ControlReadHalf {
    Tcp(BufReader<tokio::io::ReadHalf<tokio_rustls::server::TlsStream<TcpStream>>>),
    Quic(BufReader<QuicRecvStream>),
}

impl ControlReadHalf {
    async fn read_msg_with_limit(&mut self, max_bytes: usize) -> Result<NativeMessage, String> {
        match self {
            Self::Tcp(r) => read_native_message_with_limit(r, max_bytes).await,
            Self::Quic(r) => read_native_message_with_limit(r, max_bytes).await,
        }
    }

    /// Cancel-safe wait used during Knock-to-Connect approval: resolves as soon as the peer closes
    /// the connection (EOF), errors, or sends any unexpected pre-auth bytes (without consuming
    /// partial bytes if cancelled when the owner clicks Approve).
    async fn wait_eof_or_unexpected_bytes(&mut self) {
        match self {
            Self::Tcp(r) => {
                let _ = r.fill_buf().await;
            }
            Self::Quic(r) => {
                let _ = r.fill_buf().await;
            }
        }
    }
}

enum ControlWriteHalf {
    Tcp(tokio::io::WriteHalf<tokio_rustls::server::TlsStream<TcpStream>>),
    Quic(QuicSendStream),
}

impl ControlWriteHalf {
    async fn write_msg(&mut self, msg: &NativeMessage) -> Result<(), String> {
        match self {
            Self::Tcp(w) => write_native_message(w, msg).await,
            Self::Quic(w) => write_native_message(w, msg).await,
        }
    }

    async fn send_rejection_and_close(
        &mut self,
        message: String,
        quic_conn: Option<&QuicConnection>,
    ) {
        let _ = self
            .write_msg(&NativeMessage::AuthResult(rejected_auth_result(message)))
            .await;
        match self {
            Self::Tcp(w) => {
                let _ = tokio::time::timeout(Duration::from_millis(250), w.shutdown()).await;
            }
            Self::Quic(w) => {
                let _ = w.finish();
                let _ = tokio::time::timeout(Duration::from_millis(400), w.stopped()).await;
                if let Some(conn) = quic_conn {
                    conn.close(
                        QuicVarInt::from_u32(QUIC_ERR_AUTH_FAILED),
                        b"authentication rejected",
                    );
                }
            }
        }
    }
}

enum HostInboundSource {
    Tcp(BufReader<tokio::io::ReadHalf<tokio_rustls::server::TlsStream<TcpStream>>>),
    Quic {
        ctrl_rx: mpsc::Receiver<NativeMessage>,
        input_rx: mpsc::Receiver<NativeMessage>,
        shell_rx: mpsc::Receiver<NativeMessage>,
        bulk_rx: mpsc::Receiver<NativeMessage>,
        lane_err_rx: mpsc::Receiver<String>,
        pending_lane_err: Option<String>,
        ctrl_closed: bool,
        input_closed: bool,
        shell_closed: bool,
        bulk_closed: bool,
        lane_err_closed: bool,
        _lane_tasks: AbortOnDropGuard,
    },
}

impl HostInboundSource {
    async fn next_message(&mut self) -> Result<Option<NativeMessage>, String> {
        match self {
            Self::Tcp(reader) => read_native_message_or_eof(reader).await,
            Self::Quic {
                ctrl_rx,
                input_rx,
                shell_rx,
                bulk_rx,
                lane_err_rx,
                pending_lane_err,
                ctrl_closed,
                input_closed,
                shell_closed,
                bulk_closed,
                lane_err_closed,
                ..
            } => loop {
                // Always drain already-buffered Control or Input messages before surfacing
                // auxiliary lane errors or yielding to lower-priority Shell / Bulk streams.
                if !*ctrl_closed
                    && let Ok(msg) = ctrl_rx.try_recv()
                {
                    return Ok(Some(msg));
                }
                if !*input_closed
                    && let Ok(msg) = input_rx.try_recv()
                {
                    return Ok(Some(msg));
                }
                if let Some(err) = pending_lane_err.take() {
                    return Err(err);
                }
                if *ctrl_closed {
                    if !*lane_err_closed {
                        if let Ok(err) = lane_err_rx.try_recv() {
                            return Err(err);
                        }
                        if let Ok(Some(err)) =
                            tokio::time::timeout(Duration::from_millis(50), lane_err_rx.recv())
                                .await
                        {
                            return Err(err);
                        }
                        *lane_err_closed = true;
                    }
                    return Ok(None);
                }
                tokio::select! {
                    biased;
                    ctrl_opt = ctrl_rx.recv() => {
                        match ctrl_opt {
                            Some(m) => return Ok(Some(m)),
                            None => *ctrl_closed = true,
                        }
                    }
                    err_opt = lane_err_rx.recv(), if !*lane_err_closed => {
                        match err_opt {
                            Some(err) => {
                                if !*ctrl_closed
                                    && let Ok(msg) = ctrl_rx.try_recv()
                                {
                                    *pending_lane_err = Some(err);
                                    return Ok(Some(msg));
                                }
                                return Err(err);
                            }
                            None => *lane_err_closed = true,
                        }
                    }
                    input_opt = input_rx.recv(), if !*input_closed => {
                        match input_opt {
                            Some(m) => return Ok(Some(m)),
                            None => *input_closed = true,
                        }
                    }
                    shell_opt = shell_rx.recv(), if !*shell_closed => {
                        match shell_opt {
                            Some(m) => return Ok(Some(m)),
                            None => *shell_closed = true,
                        }
                    }
                    bulk_opt = bulk_rx.recv(), if !*bulk_closed => {
                        match bulk_opt {
                            Some(m) => return Ok(Some(m)),
                            None => *bulk_closed = true,
                        }
                    }
                }
            },
        }
    }
}

async fn handle_client(
    stream: TcpStream,
    peer: SocketAddr,
    acceptor: TlsAcceptor,
    shared: Arc<SharedHostState>,
    preauth_permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<(), String> {
    handle_client_transport(
        ClientTransport::TcpTls { stream, acceptor },
        peer,
        shared,
        preauth_permit,
    )
    .await
}

async fn handle_client_quic(
    conn: QuicConnection,
    peer: SocketAddr,
    shared: Arc<SharedHostState>,
    preauth_permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<(), String> {
    handle_client_transport(
        ClientTransport::Quic { conn },
        peer,
        shared,
        preauth_permit,
    )
    .await
}

async fn handle_client_transport(
    transport: ClientTransport,
    peer: SocketAddr,
    shared: Arc<SharedHostState>,
    preauth_permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<(), String> {
    if let Some(remaining) = shared
        .auth_limiter
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .check_locked(peer.ip())
    {
        shared.record_audit_auth_rejected(peer.ip(), "Locked-out client", true);
        if let ClientTransport::Quic { conn } = transport {
            conn.close(
                QuicVarInt::from_u32(QUIC_ERR_AUTH_FAILED),
                b"rate limited",
            );
        }
        return Err(format!(
            "Rate limited after repeated auth failures ({}s remaining)",
            remaining.as_secs().max(1)
        ));
    }

    let mut preauth_quic_guard = AbortOnDropGuard::new();
    let (active_transport_kind, quic_conn, mut reader, mut writer) = match transport {
        ClientTransport::TcpTls { stream, acceptor } => {
            let _ = stream.set_nodelay(true);
            let tls_stream = match tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream)).await {
                Ok(Ok(s)) => s,
                Ok(Err(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    // Mission Control TCP reachability probes and cancelled `Auto` transport races
                    // connect TCP and drop before sending TLS ClientHello; keep at DEBUG like QUIC.
                    tracing::debug!(
                        "Pre-auth TCP connection from {peer} closed before TLS handshake ({e})"
                    );
                    return Ok(());
                }
                Ok(Err(e)) => return Err(format!("TLS handshake failed: {e}")),
                Err(_) => return Err("TLS handshake timed out".to_string()),
            };
            let (read_half, write_half) = tokio::io::split(tls_stream);
            (
                ActiveTransportKind::Tcp,
                None,
                ControlReadHalf::Tcp(BufReader::with_capacity(64 * 1024, read_half)),
                ControlWriteHalf::Tcp(write_half),
            )
        }
        ClientTransport::Quic { conn } => {
            // Pre-auth strict stream/datagram gate: accept ONLY the initial Control bidi stream
            // (`0x01`); any unsolicited uni stream or datagram before Control opens immediately
            // terminates the connection with `QUIC_ERR_PREAUTH_VIOLATION`.
            let (ctrl_send, mut ctrl_recv) = tokio::time::timeout(Duration::from_secs(10), async {
                tokio::select! {
                    biased;
                    bi = conn.accept_bi() => {
                        bi.map_err(|e| format!("QUIC control stream accept failed: {e}"))
                    }
                    uni = conn.accept_uni() => {
                        match uni {
                            Ok(_) => {
                                conn.close(
                                    QuicVarInt::from_u32(QUIC_ERR_PREAUTH_VIOLATION),
                                    b"pre-auth uni stream rejected",
                                );
                                Err("Rejected unsolicited pre-auth QUIC unidirectional stream".to_string())
                            }
                            Err(e) => Err(format!("QUIC connection closed before control stream: {e}")),
                        }
                    }
                    dg = conn.read_datagram() => {
                        match dg {
                            Ok(_) => {
                                conn.close(
                                    QuicVarInt::from_u32(QUIC_ERR_PREAUTH_VIOLATION),
                                    b"pre-auth datagram rejected",
                                );
                                Err("Rejected unsolicited pre-auth QUIC datagram".to_string())
                            }
                            Err(e) => Err(format!("QUIC connection closed before control stream: {e}")),
                        }
                    }
                }
            })
            .await
            .map_err(|_| {
                conn.close(
                    QuicVarInt::from_u32(QUIC_ERR_PREAUTH_VIOLATION),
                    b"control stream timeout",
                );
                "Timed out waiting for QUIC control stream".to_string()
            })??;

            let lane = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::select! {
                    biased;
                    res = read_lane_header(&mut ctrl_recv) => {
                        if res.is_err() && !is_graceful_quic_close(&conn) {
                            conn.close(
                                QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                                b"invalid control lane header",
                            );
                        }
                        res
                    },
                    bi = conn.accept_bi() => {
                        match bi {
                            Ok(_) => {
                                conn.close(
                                    QuicVarInt::from_u32(QUIC_ERR_PREAUTH_VIOLATION),
                                    b"pre-auth extra bidi stream rejected",
                                );
                                Err("Rejected pre-auth extra QUIC bidirectional stream".to_string())
                            }
                            Err(e) => Err(format!("QUIC connection closed while reading lane header: {e}")),
                        }
                    }
                    uni = conn.accept_uni() => {
                        match uni {
                            Ok(_) => {
                                conn.close(
                                    QuicVarInt::from_u32(QUIC_ERR_PREAUTH_VIOLATION),
                                    b"pre-auth uni stream rejected",
                                );
                                Err("Rejected pre-auth QUIC unidirectional stream".to_string())
                            }
                            Err(e) => Err(format!("QUIC connection closed while reading lane header: {e}")),
                        }
                    }
                    dg = conn.read_datagram() => {
                        match dg {
                            Ok(_) => {
                                conn.close(
                                    QuicVarInt::from_u32(QUIC_ERR_PREAUTH_VIOLATION),
                                    b"pre-auth datagram rejected",
                                );
                                Err("Rejected pre-auth QUIC datagram".to_string())
                            }
                            Err(e) => Err(format!("QUIC connection closed while reading lane header: {e}")),
                        }
                    }
                }
            })
            .await
            .map_err(|_| {
                conn.close(
                    QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                    b"lane header timeout",
                );
                "Timed out reading QUIC control lane header".to_string()
            })??;

            if lane != QuicLaneId::Control {
                conn.close(
                    QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                    b"expected control lane",
                );
                return Err(format!(
                    "Expected QUIC Control lane (0x01) as first stream, got {lane:?}"
                ));
            }
            let _ = ctrl_send.set_priority(QuicLaneId::Control.priority());

            // Keep rejecting ANY extra bidi/uni stream or datagram throughout ClientAuth and
            // Knock-to-Connect wait; aborted & awaited strictly BEFORE writing AuthResult(ok:true).
            let guard_conn = conn.clone();
            preauth_quic_guard.push(tokio::spawn(async move {
                tokio::select! {
                    bi = guard_conn.accept_bi() => {
                        if bi.is_ok() {
                            guard_conn.close(
                                QuicVarInt::from_u32(QUIC_ERR_PREAUTH_VIOLATION),
                                b"pre-auth extra bidi stream rejected",
                            );
                        }
                    }
                    uni = guard_conn.accept_uni() => {
                        if uni.is_ok() {
                            guard_conn.close(
                                QuicVarInt::from_u32(QUIC_ERR_PREAUTH_VIOLATION),
                                b"pre-auth uni stream rejected",
                            );
                        }
                    }
                    dg = guard_conn.read_datagram() => {
                        if dg.is_ok() {
                            guard_conn.close(
                                QuicVarInt::from_u32(QUIC_ERR_PREAUTH_VIOLATION),
                                b"pre-auth datagram rejected",
                            );
                        }
                    }
                }
            }));

            (
                ActiveTransportKind::Quic,
                Some(conn),
                ControlReadHalf::Quic(BufReader::with_capacity(64 * 1024, ctrl_recv)),
                ControlWriteHalf::Quic(ctrl_send),
            )
        }
    };

    // Generate 32-byte per-connection random challenge nonce.
    // Do NOT enumerate monitors or disclose host_name/resolutions before authentication!
    let mut nonce = [0u8; 32];
    rand::rng().fill_bytes(&mut nonce);

    // 1. Send minimal pre-auth ServerHello (protocol version + challenge nonce only)
    writer
        .write_msg(&NativeMessage::ServerHello(ServerHelloPayload {
            version: NATIVE_PROTOCOL_VERSION,
            host_name: String::new(),
            nonce,
            monitors: Vec::new(),
            active_monitor: 0,
            width: 0,
            height: 0,
        }))
        .await?;

    // 2. Read ClientAuth with strict 8 KiB pre-auth cap & verify channel-bound V2 HMAC-SHA256
    let auth_msg = match tokio::time::timeout(
        Duration::from_secs(10),
        reader.read_msg_with_limit(MAX_PREAUTH_PACKET_BYTES),
    )
    .await
    {
        Ok(Ok(msg)) => msg,
        Ok(Err(err)) => {
            if let Some(ref conn) = quic_conn {
                conn.close(
                    QuicVarInt::from_u32(QUIC_ERR_PROTOCOL_ERROR),
                    b"invalid pre-auth packet",
                );
            }
            return Err(err);
        }
        Err(_) => {
            if let Some(ref conn) = quic_conn {
                conn.close(
                    QuicVarInt::from_u32(QUIC_ERR_PROTOCOL_ERROR),
                    b"client auth timeout",
                );
            }
            return Err("Timed out waiting for ClientAuth".to_string());
        }
    };

    let client_auth = match auth_msg {
        NativeMessage::ClientAuth(c) => c,
        other => {
            if let Some(ref conn) = quic_conn {
                conn.close(
                    QuicVarInt::from_u32(QUIC_ERR_PREAUTH_VIOLATION),
                    b"expected client auth",
                );
            }
            return Err(format!("Expected ClientAuth, got {other:?}"));
        }
    };
    let safe_client_name = sanitize_client_name(&client_auth.client_name);

    if client_auth.client_nonce == [0u8; 32] {
        let locked = shared
            .auth_limiter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_failure(peer.ip());
        shared.record_audit_auth_rejected(peer.ip(), &safe_client_name, locked);
        tracing::warn!(
            "Rejected client {peer} ({safe_client_name}): missing or zero client_nonce (v{NATIVE_PROTOCOL_VERSION} mutual auth required)"
        );
        writer
            .send_rejection_and_close(
                format!(
                    "VersyxDesk Native v{NATIVE_PROTOCOL_VERSION} mutual auth required. Update your VersyxDesk client."
                ),
                quic_conn.as_ref(),
            )
            .await;
        return Err("Missing or invalid client nonce".into());
    }

    let matched_auth = match shared.authenticate_client_token(
        &nonce,
        &client_auth.client_nonce,
        &client_auth.hmac_sha256,
    ) {
        Ok(m) => m,
        Err(TokenAuthError::InvalidToken) => {
            let locked = shared
                .auth_limiter
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record_failure(peer.ip());
            shared.record_audit_auth_rejected(peer.ip(), &safe_client_name, locked);
            tracing::warn!(
                "Rejected client {peer} ({safe_client_name}): invalid access token{}",
                if locked { " (IP temporarily locked out)" } else { "" }
            );
            tokio::time::sleep(Duration::from_millis(350)).await;
            writer
                .send_rejection_and_close(
                    "Invalid VersyxDesk host access token/password.".into(),
                    quic_conn.as_ref(),
                )
                .await;
            return Err("Authentication failed".into());
        }
        Err(TokenAuthError::Expired) => {
            shared.record_audit_auth_rejected(peer.ip(), &safe_client_name, false);
            tracing::warn!("Rejected client {peer} ({safe_client_name}): guest access token expired");
            tokio::time::sleep(Duration::from_millis(150)).await;
            writer
                .send_rejection_and_close(
                    "Guest access token expired.".into(),
                    quic_conn.as_ref(),
                )
                .await;
            return Err("Guest access token expired".into());
        }
        Err(TokenAuthError::MaxUsesReached) => {
            shared.record_audit_auth_rejected(peer.ip(), &safe_client_name, false);
            tracing::warn!("Rejected client {peer} ({safe_client_name}): access token usage limit reached");
            tokio::time::sleep(Duration::from_millis(150)).await;
            writer
                .send_rejection_and_close(
                    "Access token usage limit reached (single-use link already consumed).".into(),
                    quic_conn.as_ref(),
                )
                .await;
            return Err("Access token usage limit reached".into());
        }
    };

    let current_token = zeroize::Zeroizing::new(matched_auth.matched_secret);
    let auth_token_epoch = matched_auth.owner_epoch;
    let client_scope = matched_auth.scope;

    shared
        .auth_limiter
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .record_success(peer.ip());

    // Early capacity check BEFORE prompting the host owner with a Knock popup if already full.
    if shared.client_sem.available_permits() == 0 {
        writer
            .send_rejection_and_close(
                format!(
                    "Host reached maximum of {MAX_AUTHENTICATED_CLIENTS} concurrent clients."
                ),
                quic_conn.as_ref(),
            )
            .await;
        return Err("Max authenticated clients reached".into());
    }

    // 3. Post-HMAC Attended "Knock to Connect" gate (when enabled globally OR required by this scoped token).
    // Strictly runs AFTER valid HMAC-SHA256 verification so unauthenticated LAN scanners can NEVER
    // spam approval cards, and `0x41 AuthPending` carries ZERO host metadata until approved!
    if shared.require_approval_to_connect.load(Ordering::Acquire)
        || client_scope.permissions.require_approval
    {
        if !client_auth.auth_pending_capable {
            writer
                .send_rejection_and_close(
                    "Host requires interactive approval (Knock to Connect). Upgrade VersyxDesk client to v0.1.17+."
                        .into(),
                    quic_conn.as_ref(),
                )
                .await;
            return Err("Legacy client lacks Knock-to-Connect approval support".into());
        }

        let knock_timeout = Duration::from_secs(u64::from(KNOCK_APPROVAL_TIMEOUT_SECS));
        let enqueue_res = {
            let mut knocks = shared
                .pending_knocks
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if !shared.is_token_currently_valid(&client_scope.token_id, auth_token_epoch) {
                Err(PendingKnockEnqueueError::TokenRotated)
            } else {
                knocks.enqueue_with_token(
                    peer,
                    safe_client_name.clone(),
                    client_scope.token_id.clone(),
                    client_scope.token_label.clone(),
                    client_scope.token_role,
                    knock_timeout,
                )
            }
        };
        let (knock_id, mut decision_rx) = match enqueue_res {
            Ok(pair) => pair,
            Err(PendingKnockEnqueueError::TokenRotated) => {
                writer
                    .send_rejection_and_close(
                        "Access token was rotated or revoked. Update the token and reconnect."
                            .into(),
                        quic_conn.as_ref(),
                    )
                    .await;
                return Err("Access token rotated or revoked before approval".into());
            }
            Err(PendingKnockEnqueueError::Cooldown(rem)) => {
                let secs = rem.as_secs().max(1);
                writer
                    .send_rejection_and_close(
                        format!(
                            "Connection approval temporarily cooled down ({secs}s remaining)."
                        ),
                        quic_conn.as_ref(),
                    )
                    .await;
                return Err(format!("Knock cooldown active ({secs}s remaining)"));
            }
            Err(PendingKnockEnqueueError::QueueFull) => {
                writer
                    .send_rejection_and_close(
                        "Host approval queue is full. Try again shortly.".into(),
                        quic_conn.as_ref(),
                    )
                    .await;
                return Err("Host approval queue is full".into());
            }
            Err(PendingKnockEnqueueError::AlreadyPendingForIp) => {
                writer
                    .send_rejection_and_close(
                        "A connection from this address is already pending approval on the host."
                            .into(),
                        quic_conn.as_ref(),
                    )
                    .await;
                return Err("Connection already pending approval from this IP".into());
            }
        };

        let _knock_guard = PendingKnockGuard {
            shared: shared.clone(),
            knock_id: Some(knock_id),
        };
        shared.ui_notify.notify_waiters();
        tracing::info!(
            "Pending Knock-to-Connect approval #{knock_id} for {peer} ({safe_client_name}, role={:?}) [timeout: {KNOCK_APPROVAL_TIMEOUT_SECS}s]",
            client_scope.token_role
        );

        writer
            .write_msg(&NativeMessage::AuthPending(AuthPendingPayload {
                timeout_secs: KNOCK_APPROVAL_TIMEOUT_SECS,
                pending_id: knock_id,
            }))
            .await?;

        let mut host_shutdown_rx = shared.shutdown_tx.subscribe();
        enum KnockOutcome {
            Approved,
            Denied,
            TimedOut,
            ClientCancelled,
            HostShutdown,
        }

        let outcome = tokio::select! {
            res = &mut decision_rx => match res {
                Ok(true) => KnockOutcome::Approved,
                Ok(false) | Err(_) => KnockOutcome::Denied,
            },
            _ = tokio::time::sleep(knock_timeout) => KnockOutcome::TimedOut,
            _ = reader.wait_eof_or_unexpected_bytes() => {
                KnockOutcome::ClientCancelled
            }
            _ = wait_watch_true_or_closed(&mut host_shutdown_rx) => KnockOutcome::HostShutdown,
        };

        drop(_knock_guard);
        match outcome {
            KnockOutcome::Approved => {
                if !shared.is_token_currently_valid(&client_scope.token_id, auth_token_epoch) {
                    writer
                        .send_rejection_and_close(
                            "Access token was rotated, revoked, or expired. Reconnect with a valid token."
                                .into(),
                            quic_conn.as_ref(),
                        )
                        .await;
                    return Err("Access token invalidated during approval".into());
                }
                tracing::info!("Approved Knock-to-Connect #{knock_id} for {peer} ({safe_client_name})");
            }
            KnockOutcome::Denied => {
                shared.record_audit_knock_rejected_with_token(
                    peer.ip(),
                    &safe_client_name,
                    false,
                    client_scope.token_label.as_deref(),
                    Some(client_scope.token_role),
                );
                tracing::info!("Denied Knock-to-Connect #{knock_id} for {peer} ({safe_client_name})");
                writer
                    .send_rejection_and_close(
                        "Connection denied by host owner.".into(),
                        quic_conn.as_ref(),
                    )
                    .await;
                return Err("Connection denied by host owner".into());
            }
            KnockOutcome::TimedOut => {
                shared
                    .pending_knocks
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .record_cancel_or_timeout(peer.ip());
                shared.record_audit_knock_rejected_with_token(
                    peer.ip(),
                    &safe_client_name,
                    true,
                    client_scope.token_label.as_deref(),
                    Some(client_scope.token_role),
                );
                tracing::info!(
                    "Knock-to-Connect #{knock_id} timed out for {peer} ({safe_client_name})"
                );
                writer
                    .send_rejection_and_close(
                        "Connection approval timed out on host.".into(),
                        quic_conn.as_ref(),
                    )
                    .await;
                return Err("Connection approval timed out".into());
            }
            KnockOutcome::ClientCancelled => {
                shared
                    .pending_knocks
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .record_cancel_or_timeout(peer.ip());
                if let Some(ref conn) = quic_conn {
                    conn.close(
                        QuicVarInt::from_u32(QUIC_ERR_PREAUTH_VIOLATION),
                        b"knock cancelled or unexpected pre-auth bytes",
                    );
                }
                tracing::info!(
                    "Client {peer} ({safe_client_name}) cancelled while waiting for Knock #{knock_id}"
                );
                return Err("Client cancelled while waiting for approval".into());
            }
            KnockOutcome::HostShutdown => {
                writer
                    .send_rejection_and_close(
                        "Host is shutting down.".into(),
                        quic_conn.as_ref(),
                    )
                    .await;
                return Err("Host shutting down during approval wait".into());
            }
        }
    }

    // Acquire authenticated client slot before consuming a scoped token's usage counter.
    let _client_permit = match shared.client_sem.clone().try_acquire_owned() {
        Ok(p) => p,
        Err(_) => {
            writer
                .send_rejection_and_close(
                    format!(
                        "Host reached maximum of {MAX_AUTHENTICATED_CLIENTS} concurrent clients."
                    ),
                    quic_conn.as_ref(),
                )
                .await;
            return Err("Max authenticated clients reached".into());
        }
    };

    // Final atomic anti-TOCTOU validation + `use_count` increment off the Tokio worker thread
    // (because `consume_token_use_if_valid` atomically persists `host.json` for scoped tokens).
    let consume_shared = shared.clone();
    let consume_tid = client_scope.token_id.clone();
    let consume_res = tokio::task::spawn_blocking(move || {
        consume_shared.consume_token_use_if_valid(&consume_tid, auth_token_epoch)
    })
    .await
    .map_err(|_| "Token verification worker failed.")
    .and_then(|r| r);
    if let Err(reason) = consume_res {
        writer
            .send_rejection_and_close(reason.into(), quic_conn.as_ref())
            .await;
        return Err(reason.into());
    }
    drop(preauth_permit);

    // Post-auth only: enumerate monitors, primary LAN MAC, headless/VDD status, and Media
    // Foundation encoder MFTs off the async runtime so pre-auth handshakes never leak host
    // topology or stall Tokio (MFTEnumEx result is cached lazily per process — 0% idle overhead).
    let (initial_monitors, live_host_mac, live_headless_display, host_video_caps) =
        tokio::task::spawn_blocking(|| {
            (
                enumerate_monitors(),
                versyxdesk_core::desktop::power::detect_primary_lan_mac(),
                display::detect_headless_display_status(),
                versyxdesk_core::desktop::video_codec::probe_host_video_capabilities().clone(),
            )
        })
        .await
        .ok()
        .unwrap_or_else(|| {
            (
                Vec::new(),
                None,
                HeadlessDisplayStatus::default(),
                Default::default(),
            )
        });
    let initial_monitors = if initial_monitors.is_empty() {
        vec![pick_monitor(&[], shared.default_monitor)]
    } else {
        shared.update_monitors(initial_monitors.iter().map(|m| m.info.clone()).collect());
        initial_monitors
    };
    let initial_idx = (shared.default_monitor as usize).min(initial_monitors.len().saturating_sub(1));
    let initial_mon = initial_monitors[initial_idx].clone();

    let server_hmac = compute_server_auth_hmac(
        current_token.as_str(),
        &shared.cert_sha256,
        &nonce,
        &client_auth.client_nonce,
    );
    drop(current_token);
    let host_audio_supported = cfg!(target_os = "windows");
    let host_clipboard_image_supported = true;
    let host_telemetry_supported =
        cfg!(target_os = "windows") && shared.allow_telemetry.load(Ordering::Acquire);
    let host_ui_automation_supported = cfg!(target_os = "windows");
    let host_cursor_shape_supported = cfg!(target_os = "windows");
    let host_multi_monitor_supported = cfg!(target_os = "windows");
    let host_file_transfer_v2_supported = true;
    let host_power_actions_supported = cfg!(target_os = "windows");
    let host_display_resize_supported = cfg!(target_os = "windows");
    let host_privacy_curtain_supported = cfg!(target_os = "windows");
    let host_window_control_supported = cfg!(target_os = "windows");
    let host_relative_mouse_supported = cfg!(target_os = "windows");
    let host_pen_input_supported = cfg!(target_os = "windows");
    let host_precision_gesture_supported = cfg!(target_os = "windows");
    let host_remote_shell_supported = cfg!(target_os = "windows");
    let host_file_browser_supported = cfg!(target_os = "windows");
    let host_touch_input_supported = cfg!(target_os = "windows");
    let host_gamepad_supported = cfg!(target_os = "windows");
    let curtain_snap = shared.curtain_manager.snapshot();
    let host_video_h264_supported = host_video_caps.h264_supported();
    let host_video_hevc_supported = host_video_caps.hevc_supported();
    let host_mobile_abr_supported = host_video_h264_supported || host_video_hevc_supported;
    let host_multi_monitor_video_supported =
        host_multi_monitor_supported && (host_video_h264_supported || host_video_hevc_supported);
    let host_video_encoder_name = host_video_caps.preferred_encoder_name();
    shared.update_headless_display_status(live_headless_display.clone());
    let scope_perms = client_scope.permissions;
    let is_primary_owner =
        client_scope.token_id == OWNER_TOKEN_ID && client_scope.token_role == TokenRole::Owner;
    let scope_allow_remote_shell = is_primary_owner && scope_perms.allow_remote_shell;
    let scope_allow_file_browser = is_primary_owner && scope_perms.allow_file_browser;
    let scope_allow_gamepad = is_primary_owner && scope_perms.allow_gamepad;
    let client_remote_shell_capable =
        client_auth.remote_shell_capable && host_remote_shell_supported;
    let client_file_browser_capable =
        client_auth.file_browser_capable && host_file_browser_supported;
    let client_touch_input_capable = client_auth.touch_input_capable
        && host_touch_input_supported
        && client_scope.token_role != TokenRole::AiAgent;
    let client_gamepad_capable =
        client_auth.gamepad_capable && host_gamepad_supported && scope_allow_gamepad;
    // Disarm the QUIC pre-auth stream/datagram guard STRICTLY BEFORE writing `AuthResult(ok:true)`
    // so legitimate post-auth client streams opened on the very next RTT can never race it.
    preauth_quic_guard.abort_and_wait().await;

    writer
        .write_msg(&NativeMessage::AuthResult(AuthResultPayload {
            ok: true,
            message: "Authenticated".into(),
            server_hmac,
            host_name: shared.host_name.clone(),
            host_version: env!("CARGO_PKG_VERSION").to_string(),
            monitors: initial_monitors.iter().map(|m| m.info.clone()).collect(),
            active_monitor: initial_mon.info.index,
            width: initial_mon.info.width,
            height: initial_mon.info.height,
            audio_supported: host_audio_supported,
            audio_allowed: host_audio_supported
                && shared.allow_audio.load(Ordering::Acquire)
                && scope_perms.allow_audio,
            audio_sample_rate: if host_audio_supported {
                AUDIO_SAMPLE_RATE
            } else {
                0
            },
            audio_channels: if host_audio_supported {
                AUDIO_CHANNELS
            } else {
                0
            },
            clipboard_image_supported: host_clipboard_image_supported && scope_perms.allow_clipboard,
            telemetry_supported: host_telemetry_supported,
            ui_automation_supported: host_ui_automation_supported,
            ui_automation_allowed: host_ui_automation_supported
                && shared.allow_ui_automation.load(Ordering::Acquire)
                && scope_perms.allow_ui_automation,
            remote_update_supported: shared.remote_update_eligible,
            remote_update_allowed: shared.remote_update_eligible
                && shared.allow_remote_update.load(Ordering::Acquire)
                && scope_perms.allow_remote_update,
            host_install_mode: shared.host_install_mode().map(String::from),
            cursor_shape_supported: host_cursor_shape_supported,
            multi_monitor_supported: host_multi_monitor_supported,
            file_transfer_v2_supported: host_file_transfer_v2_supported,
            max_chunked_file_bytes: MAX_CHUNKED_FILE_BYTES,
            power_actions_supported: host_power_actions_supported,
            power_actions_allowed: host_power_actions_supported
                && shared.allow_power_actions.load(Ordering::Acquire)
                && scope_perms.allow_power_actions,
            host_mac_address: if scope_perms.allow_power_actions {
                live_host_mac
            } else {
                None
            },
            display_resize_supported: host_display_resize_supported,
            display_resize_allowed: host_display_resize_supported
                && shared.allow_display_resize.load(Ordering::Acquire)
                && scope_perms.allow_display_resize,
            headless_display: Some(live_headless_display),
            privacy_curtain_supported: host_privacy_curtain_supported,
            privacy_curtain_allowed: host_privacy_curtain_supported
                && shared.allow_privacy_curtain.load(Ordering::Acquire)
                && scope_perms.allow_privacy_curtain,
            privacy_curtain_active: curtain_snap.active,
            privacy_curtain_local_input_locked: curtain_snap.local_input_locked,
            video_h264_supported: host_video_h264_supported,
            video_hevc_supported: host_video_hevc_supported,
            multi_monitor_video_supported: host_multi_monitor_video_supported,
            video_encoder_name: host_video_encoder_name,
            token_label: client_scope.token_label.clone(),
            token_role: Some(client_scope.token_role),
            token_expires_at: client_scope.expires_at_iso.clone(),
            input_allowed: Some(shared.allow_input.load(Ordering::Acquire) && scope_perms.allow_input),
            clipboard_allowed: Some(
                shared.allow_clipboard.load(Ordering::Acquire) && scope_perms.allow_clipboard,
            ),
            files_allowed: Some(shared.allow_files.load(Ordering::Acquire) && scope_perms.allow_files),
            window_control_supported: host_window_control_supported,
            relative_mouse_supported: host_relative_mouse_supported,
            pen_input_supported: host_pen_input_supported,
            precision_gesture_supported: host_precision_gesture_supported,
            annotations_supported: client_auth.attended_support_capable
                && client_scope.token_role != TokenRole::AiAgent,
            annotations_allowed: client_auth.attended_support_capable
                && client_scope.token_role != TokenRole::AiAgent
                && shared.allow_attended_support.load(Ordering::Acquire),
            support_chat_supported: client_auth.attended_support_capable
                && client_scope.token_role != TokenRole::AiAgent,
            support_chat_allowed: client_auth.attended_support_capable
                && client_scope.token_role != TokenRole::AiAgent
                && shared.allow_attended_support.load(Ordering::Acquire),
            remote_shell_supported: client_remote_shell_capable && scope_allow_remote_shell,
            remote_shell_allowed: client_remote_shell_capable
                && scope_allow_remote_shell
                && shared.allow_remote_shell.load(Ordering::Acquire),
            file_browser_supported: client_file_browser_capable && scope_perms.allow_files,
            file_browser_allowed: client_file_browser_capable
                && scope_perms.allow_files
                && scope_allow_file_browser
                && shared.allow_files.load(Ordering::Acquire)
                && shared.allow_file_browser.load(Ordering::Acquire),
            touch_input_supported: client_touch_input_capable,
            gamepad_supported: client_gamepad_capable,
            gamepad_allowed: client_gamepad_capable
                && shared.allow_gamepad.load(Ordering::Acquire)
                && shared.allow_input.load(Ordering::Acquire),
            gamepad_driver_available: client_gamepad_capable
                && shared.gamepad_manager.driver_available(),
            mobile_abr_supported: host_mobile_abr_supported,
        }))
        .await?;

    let client_ui_automation_capable =
        client_auth.ui_automation_capable && host_ui_automation_supported;
    let client_remote_update_capable =
        client_auth.remote_update_capable && shared.remote_update_eligible;
    let client_cursor_shape_capable =
        negotiate_client_cursor_shape(&client_auth, host_cursor_shape_supported);
    let client_multi_monitor_capable =
        negotiate_client_multi_monitor(&client_auth, host_multi_monitor_supported);
    let client_file_transfer_v2_capable =
        negotiate_client_file_transfer_v2(&client_auth, host_file_transfer_v2_supported);
    let client_power_actions_capable =
        negotiate_client_power_actions(&client_auth, host_power_actions_supported);
    let client_display_mode_capable =
        negotiate_client_display_mode(&client_auth, host_display_resize_supported);
    let client_privacy_curtain_capable =
        negotiate_client_privacy_curtain(&client_auth, host_privacy_curtain_supported);
    let client_video_h264_capable = client_auth.video_h264_capable && host_video_h264_supported;
    let client_video_hevc_capable = client_auth.video_hevc_capable && host_video_hevc_supported;
    let client_video_capable = client_video_h264_capable || client_video_hevc_capable;
    let client_multi_monitor_video_capable = client_multi_monitor_capable
        && client_video_capable
        && negotiate_client_multi_monitor_video(&client_auth, host_multi_monitor_video_supported);
    let client_relative_mouse_capable =
        negotiate_client_relative_mouse(&client_auth, host_relative_mouse_supported);
    let client_pen_input_capable =
        negotiate_client_pen_input(&client_auth, host_pen_input_supported);
    let client_precision_gesture_capable =
        negotiate_client_precision_gesture(&client_auth, host_precision_gesture_supported);
    let scope_allow_attended_support = client_scope.token_role != TokenRole::AiAgent;
    let client_attended_support_capable = client_auth.attended_support_capable;
    let client_remote_update_rx = client_remote_update_capable
        .then(|| shared.remote_update_status_tx.subscribe());
    let client_display_mode_rx = client_display_mode_capable
        .then(|| shared.display_mode_event_tx.subscribe());
    let client_privacy_curtain_rx = client_privacy_curtain_capable
        .then(|| shared.privacy_curtain_status_tx.subscribe());
    let client_power_policy_rx = client_power_actions_capable
        .then(|| shared.power_action_policy_tx.subscribe());
    let client_annotation_status_rx =
        (client_attended_support_capable && scope_allow_attended_support)
            .then(|| shared.annotation_status_tx.subscribe());
    let client_support_chat_rx = (client_attended_support_capable && scope_allow_attended_support)
        .then(|| shared.support_chat_tx.subscribe());
    let client_shell_policy_rx = (client_remote_shell_capable && scope_allow_remote_shell)
        .then(|| shared.shell_policy_tx.subscribe());
    let client_file_browser_policy_rx = (client_file_browser_capable
        && scope_perms.allow_files
        && scope_allow_file_browser)
        .then(|| shared.file_browser_policy_tx.subscribe());
    let client_gamepad_status_rx =
        client_gamepad_capable.then(|| shared.gamepad_status_tx.subscribe());

    let audio_listener_guard = Arc::new(AudioListenerGuard::new(
        shared.audio_listeners.clone(),
        shared.audio_wake.clone(),
    ));
    let client_audio_notify = Arc::new(Notify::new());
    let NegotiatedClientAudio {
        capable: client_audio_capable,
        rx: client_audio_rx,
        status_rx: client_audio_status_rx,
    } = negotiate_client_audio(
        &client_auth,
        host_audio_supported,
        &shared.audio_tx,
        &shared.audio_status_tx,
        &audio_listener_guard,
    );
    if !scope_perms.allow_audio {
        // Never wake host WASAPI loopback capture for audio-disallowed scoped tokens.
        audio_listener_guard.set_listening(false);
    }

    let NegotiatedClientM2 {
        clipboard_image_capable: client_clipboard_image_capable,
        clipboard_image_rx: client_clipboard_image_rx,
        clipboard_image_guard,
        telemetry_capable: _client_telemetry_capable,
        telemetry_rx: client_telemetry_rx,
        telemetry_guard,
        supports_disconnect_notice: client_supports_disconnect_notice,
    } = negotiate_client_m2(
        &client_auth,
        host_clipboard_image_supported && scope_perms.allow_clipboard,
        host_telemetry_supported,
        &shared.clipboard_image_tx,
        &shared.clipboard_image_listeners,
        &shared.telemetry_tx,
        &shared.telemetry_listeners,
        &shared.telemetry_wake,
    );

    // Subscribe to host-wide disconnect/shutdown BEFORE registering as an active client so a
    // concurrent "Disconnect All", revocation, or host shutdown can never slip through the window.
    let mut host_disconnect_rx = shared.disconnect_tx.subscribe();
    if *shared.shutdown_tx.borrow() {
        return Ok(());
    }

    let quality = client_auth.preferred_quality.clamp(40, 95);
    let client_id = shared.next_client_id.fetch_add(1, Ordering::SeqCst);
    let session_started_at = Instant::now();
    {
        let mut list = shared.connected_clients.lock().unwrap();
        list.push(ConnectedClientInfo {
            id: client_id,
            peer,
            client_name: safe_client_name.clone(),
            connected_at: session_started_at,
            token_id: client_scope.token_id.clone(),
            token_label: client_scope.token_label.clone(),
            token_role: client_scope.token_role,
            transport: active_transport_kind,
        });
    }
    let audit_session_id = shared.record_audit_session_start_with_token_and_transport(
        &safe_client_name,
        peer.ip(),
        client_scope.token_label.as_deref(),
        Some(client_scope.token_role),
        Some(active_transport_kind),
    );
    let prev_clients = shared.active_clients.fetch_add(1, Ordering::SeqCst);
    if prev_clients == 0 {
        // Discard items copied locally while idle and wake the parked clipboard watcher thread.
        shared.clipboard.discard_pending_local_change();
        shared.wake_clipboard_watcher();
    }
    let client_num = prev_clients + 1;
    shared.ui_notify.notify_waiters();
    tracing::info!(
        "Client {peer} ({safe_client_name}) authenticated via {} [active clients: {client_num}]",
        active_transport_kind.badge()
    );

    // 6-tier priority outbound queues: disconnect notice > control > audio > clipboard image >
    // video > shell output > bulk file transfer so runaway shell output or 2 GiB file pulls never
    // stall keepalives, 48 kHz Opus audio, or 60 FPS interactive desktop frames, while shell I/O
    // stays snappy during concurrent bulk transfers!
    let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(32);
    let (audio_out_tx, mut audio_out_rx) = mpsc::channel::<NativeMessage>(4);
    let (clip_img_tx, mut clip_img_rx) = mpsc::channel::<NativeMessage>(1);
    let (frame_tx, mut frame_rx) = mpsc::channel::<NativeMessage>(4);
    let (shell_out_tx, mut shell_out_rx) = mpsc::channel::<NativeMessage>(16);
    let (bulk_tx, mut bulk_rx) = mpsc::channel::<NativeMessage>(2);
    let (disconnect_notice_tx, mut disconnect_notice_rx) =
        oneshot::channel::<Option<NativeMessage>>();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let active_file_transfers: Arc<Mutex<HashMap<u64, ActiveHostTransfer>>> =
        Arc::new(Mutex::new(HashMap::new()));

    let active_monitor_idx = Arc::new(AtomicU32::new(initial_mon.info.index));
    let active_monitor_info = Arc::new(Mutex::new(initial_mon.info.clone()));
    let (primary_mon_tx, mut primary_mon_rx) = watch::channel((0u64, initial_mon.info.index));
    let known_monitors = Arc::new(Mutex::new(
        initial_monitors.iter().map(|m| m.info.clone()).collect::<Vec<_>>(),
    ));
    let secondary_captures: Arc<Mutex<HashMap<u32, SecondaryCaptureSlot>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let desired_subscriptions: Arc<Mutex<Vec<u32>>> = Arc::new(Mutex::new(Vec::new()));
    let reconcile_lock = Arc::new(tokio::sync::Mutex::new(()));
    let last_reconciled_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let keyframe_flag = Arc::new(AtomicBool::new(true));
    let (video_config_tx, video_config_rx) = watch::channel::<Option<VideoCodecConfigPayload>>(None);
    let writer_flush_metric = Arc::new(AtomicU64::new(0));
    let quic_abr_metrics = Arc::new(HostQuicAbrMetrics::default());
    let active_secondary_video_monitors = Arc::new(AtomicU32::new(0));
    let secondary_video_cfg = SecondaryVideoConfig {
        host_video_caps: host_video_caps.clone(),
        client_video_h264_capable,
        client_video_hevc_capable,
        multi_monitor_video_enabled: client_multi_monitor_video_capable,
        writer_flush_metric: writer_flush_metric.clone(),
        quic_abr_metrics: quic_abr_metrics.clone(),
        conn_epoch: session_started_at,
        active_secondary_video_monitors: active_secondary_video_monitors.clone(),
    };

    // Optional QUIC bidi send-half handoff channels (populated by inbound bidi acceptor when client
    // opens `QuicLaneId::Shell` / `QuicLaneId::Bulk`, consumed by the matching QUIC lane writers).
    let (quic_shell_send_tx, quic_shell_send_rx) = oneshot::channel::<QuicSendStream>();
    let (quic_bulk_send_tx, quic_bulk_send_rx) = oneshot::channel::<QuicSendStream>();
    let quic_conn_teardown = quic_conn.clone();

    // Task A: Outbound writer — single 6-tier priority stream on TCP-TLS, or 5 independent
    // prioritized lanes on QUIC (Control bidi +30, Audio datagram + fallback uni +20, Media uni
    // +10, Shell bidi 0, Bulk bidi -10) with zero cross-lane head-of-line blocking!
    let writer_shutdown = shutdown_tx.clone();
    let writer_shutdown_rx = shutdown_rx.clone();
    let writer_flush_slot = writer_flush_metric.clone();
    let writer_quic_abr = quic_abr_metrics.clone();
    let writer_epoch = session_started_at;
    let writer_quic_conn = quic_conn.clone();
    let writer_task = tokio::spawn(async move {
        match writer {
            ControlWriteHalf::Tcp(mut tcp_writer) => {
                let mut shell_out_closed = false;
                let mut bulk_closed = false;
                loop {
                    let msg = tokio::select! {
                        biased;
                        res = &mut disconnect_notice_rx => {
                            if let Ok(Some(notice)) = res {
                                let _ = tokio::time::timeout(
                                    Duration::from_millis(250),
                                    write_native_message(&mut tcp_writer, &notice),
                                )
                                .await;
                            }
                            break;
                        }
                        opt = ctrl_rx.recv() => match opt {
                            Some(m) => m,
                            None => break,
                        },
                        opt = audio_out_rx.recv() => match opt {
                            Some(m) => m,
                            None => break,
                        },
                        opt = clip_img_rx.recv() => match opt {
                            Some(m) => m,
                            None => break,
                        },
                        opt = frame_rx.recv() => match opt {
                            Some(m) => m,
                            None => break,
                        },
                        opt = shell_out_rx.recv(), if !shell_out_closed => match opt {
                            Some(m) => m,
                            None => {
                                shell_out_closed = true;
                                continue;
                            }
                        },
                        opt = bulk_rx.recv(), if !bulk_closed => match opt {
                            Some(m) => m,
                            None => {
                                bulk_closed = true;
                                continue;
                            }
                        },
                    };
                    let is_media_pkt = matches!(
                        msg,
                        NativeMessage::VideoFrame(_) | NativeMessage::FrameUpdate(_)
                    );
                    let t_write = is_media_pkt.then(Instant::now);
                    if let Err(err) = write_native_message(&mut tcp_writer, &msg).await {
                        tracing::debug!("Write error to {peer}: {err}");
                        break;
                    }
                    if let Some(t0) = t_write {
                        let ms = t0.elapsed().as_millis().min(u32::MAX as u128) as u32;
                        store_writer_flush_ms(&writer_flush_slot, writer_epoch, ms);
                    }
                }
                let _ = tokio::time::timeout(Duration::from_millis(250), tcp_writer.shutdown())
                    .await;
            }
            ControlWriteHalf::Quic(mut ctrl_send) => {
                let Some(conn) = writer_quic_conn else {
                    let _ = writer_shutdown.send(true);
                    return;
                };
                // Priority forwarding channel for any ShellEvent (e.g. saturated fallback Exited)
                // that arrives on `ctrl_rx` so it always stays on `QuicLaneId::Shell`.
                let (shell_hi_tx, mut shell_hi_rx) = mpsc::channel::<NativeMessage>(16);
                // Signals Control loop immediately if a fatal Media write error occurs (prevents
                // zombie sessions where Media stopped while keepalives keep running on Control).
                let (sub_lane_err_tx, mut sub_lane_err_rx) = mpsc::channel::<()>(2);
                // Graceful stop signal so auxiliary send streams call `.finish()` cleanly instead
                // of sending `RESET_STREAM` while the client is still reading `DisconnectNotice`.
                let (sub_stop_tx, sub_stop_rx) = watch::channel(false);

                let mut sub_lanes = AbortOnDropGuard::new();

                // Lane 3: Media Uni (+10) — FrameUpdate & VideoFrame (zero HOL from bulk/shell)
                {
                    let media_conn = conn.clone();
                    let media_flush_slot = writer_flush_slot.clone();
                    let media_quic_abr = writer_quic_abr.clone();
                    let media_shutdown = writer_shutdown.clone();
                    let media_err_tx = sub_lane_err_tx.clone();
                    let mut stop_rx = sub_stop_rx.clone();
                    sub_lanes.push(tokio::spawn(async move {
                        let mut media_stream: Option<QuicSendStream> = None;
                        let mut had_fatal_err = false;
                        loop {
                            let msg = tokio::select! {
                                biased;
                                _ = wait_watch_true_or_closed(&mut stop_rx) => {
                                    break;
                                }
                                opt = frame_rx.recv() => match opt {
                                    Some(m) => m,
                                    None => break,
                                },
                            };
                            if host_outbound_lane_for_message(&msg) != Some(QuicLaneId::Media) {
                                continue;
                            }
                            if media_stream.is_none() {
                                match media_conn.open_uni().await {
                                    Ok(mut s) => {
                                        if write_lane_header(&mut s, QuicLaneId::Media)
                                            .await
                                            .is_err()
                                        {
                                            had_fatal_err = true;
                                            break;
                                        }
                                        media_stream = Some(s);
                                    }
                                    Err(err) => {
                                        tracing::debug!(
                                            "QUIC open_uni(Media) error to {peer}: {err}"
                                        );
                                        had_fatal_err = true;
                                        break;
                                    }
                                }
                            }
                            let is_media_pkt = matches!(
                                msg,
                                NativeMessage::VideoFrame(_) | NativeMessage::FrameUpdate(_)
                            );
                            let t_write = is_media_pkt.then(Instant::now);
                            if let Some(ref mut s) = media_stream
                                && let Err(err) = write_native_message(s, &msg).await
                            {
                                tracing::debug!("QUIC Media write error to {peer}: {err}");
                                had_fatal_err = true;
                                break;
                            }
                            if let Some(t0) = t_write {
                                let ms = t0.elapsed().as_millis().min(u32::MAX as u128) as u32;
                                store_writer_flush_ms(&media_flush_slot, writer_epoch, ms);
                                media_quic_abr.record(&media_conn);
                            }
                        }
                        if let Some(mut s) = media_stream {
                            let _ = s.finish();
                        }
                        if had_fatal_err {
                            let _ = media_err_tx.try_send(());
                            let _ = media_shutdown.send(true);
                        }
                    }));
                }

                // Lane 4: Audio Datagram (+20 fallback Uni stream if datagrams/MTU unavailable)
                {
                    let audio_conn = conn.clone();
                    let mut stop_rx = sub_stop_rx.clone();
                    sub_lanes.push(tokio::spawn(async move {
                        let mut audio_uni: Option<QuicSendStream> = None;
                        loop {
                            let msg = tokio::select! {
                                biased;
                                _ = wait_watch_true_or_closed(&mut stop_rx) => {
                                    break;
                                }
                                opt = audio_out_rx.recv() => match opt {
                                    Some(m) => m,
                                    None => break,
                                },
                            };
                            let NativeMessage::AudioFrame(af) = msg else {
                                continue;
                            };
                            match try_send_audio_datagram(&audio_conn, &af) {
                                AudioDatagramSendResult::Sent => continue,
                                AudioDatagramSendResult::Error(_) => break,
                                AudioDatagramSendResult::FallbackToStream => {
                                    if audio_uni.is_none() {
                                        match audio_conn.open_uni().await {
                                            Ok(mut s) => {
                                                if write_lane_header(&mut s, QuicLaneId::Audio)
                                                    .await
                                                    .is_err()
                                                {
                                                    break;
                                                }
                                                audio_uni = Some(s);
                                            }
                                            Err(_) => break,
                                        }
                                    }
                                    if let Some(ref mut s) = audio_uni
                                        && write_native_message(s, &NativeMessage::AudioFrame(af))
                                            .await
                                            .is_err()
                                    {
                                        break;
                                    }
                                }
                            }
                        }
                        if let Some(mut s) = audio_uni {
                            let _ = s.finish();
                        }
                    }));
                }

                // Lane 5: Shell Bidi Send (priority 0) — strict FIFO Opened -> Output* -> Exited/Error
                {
                    let mut sh_rx = writer_shutdown_rx.clone();
                    let mut stop_rx = sub_stop_rx.clone();
                    sub_lanes.push(tokio::spawn(async move {
                        let mut send_opt: Option<QuicSendStream> = None;
                        let mut send_waiter = Some(quic_shell_send_rx);
                        let mut hi_closed = false;
                        let mut out_closed = false;
                        loop {
                            if hi_closed && out_closed {
                                break;
                            }
                            let msg = tokio::select! {
                                biased;
                                _ = wait_watch_true_or_closed(&mut stop_rx) => {
                                    break;
                                }
                                _ = wait_watch_true_or_closed(&mut sh_rx) => {
                                    break;
                                }
                                opt = shell_hi_rx.recv(), if !hi_closed => match opt {
                                    Some(m) => m,
                                    None => {
                                        hi_closed = true;
                                        continue;
                                    }
                                },
                                opt = shell_out_rx.recv(), if !out_closed => match opt {
                                    Some(m) => m,
                                    None => {
                                        out_closed = true;
                                        continue;
                                    }
                                },
                            };
                            if host_outbound_lane_for_message(&msg) != Some(QuicLaneId::Shell) {
                                continue;
                            }
                            if send_opt.is_none()
                                && let Some(rx) = send_waiter.take()
                            {
                                let received = tokio::select! {
                                    _ = wait_watch_true_or_closed(&mut stop_rx) => None,
                                    _ = wait_watch_true_or_closed(&mut sh_rx) => None,
                                    res = tokio::time::timeout(Duration::from_secs(10), rx) => {
                                        res.ok().and_then(|r| r.ok())
                                    }
                                };
                                match received {
                                    Some(s) => send_opt = Some(s),
                                    None => break,
                                }
                            }
                            if let Some(ref mut s) = send_opt
                                && write_native_message(s, &msg).await.is_err()
                            {
                                break;
                            }
                        }
                        if let Some(mut s) = send_opt {
                            let _ = s.finish();
                        }
                    }));
                }

                // Lane 6: Bulk Bidi Send (lowest priority -10) — Download Accepted -> Chunks -> Completed
                {
                    let mut sh_rx = writer_shutdown_rx.clone();
                    let mut stop_rx = sub_stop_rx.clone();
                    sub_lanes.push(tokio::spawn(async move {
                        let mut send_opt: Option<QuicSendStream> = None;
                        let mut send_waiter = Some(quic_bulk_send_rx);
                        loop {
                            let msg = tokio::select! {
                                biased;
                                _ = wait_watch_true_or_closed(&mut stop_rx) => {
                                    break;
                                }
                                _ = wait_watch_true_or_closed(&mut sh_rx) => {
                                    break;
                                }
                                opt = bulk_rx.recv() => match opt {
                                    Some(m) => m,
                                    None => break,
                                },
                            };
                            if host_outbound_lane_for_message(&msg) != Some(QuicLaneId::Bulk) {
                                continue;
                            }
                            if send_opt.is_none()
                                && let Some(rx) = send_waiter.take()
                            {
                                let received = tokio::select! {
                                    _ = wait_watch_true_or_closed(&mut stop_rx) => None,
                                    _ = wait_watch_true_or_closed(&mut sh_rx) => None,
                                    res = tokio::time::timeout(Duration::from_secs(10), rx) => {
                                        res.ok().and_then(|r| r.ok())
                                    }
                                };
                                match received {
                                    Some(s) => send_opt = Some(s),
                                    None => break,
                                }
                            }
                            if let Some(ref mut s) = send_opt
                                && write_native_message(s, &msg).await.is_err()
                            {
                                break;
                            }
                        }
                        if let Some(mut s) = send_opt {
                            let _ = s.finish();
                        }
                    }));
                }

                // Lane 1: Control Bidi Send (highest priority +30)
                let mut sent_disconnect_notice = false;
                loop {
                    let msg = tokio::select! {
                        biased;
                        res = &mut disconnect_notice_rx => {
                            if let Ok(Some(notice)) = res {
                                sent_disconnect_notice = matches!(
                                    tokio::time::timeout(
                                        Duration::from_millis(250),
                                        write_native_message(&mut ctrl_send, &notice),
                                    )
                                    .await,
                                    Ok(Ok(()))
                                );
                            }
                            break;
                        }
                        _ = sub_lane_err_rx.recv() => {
                            break;
                        }
                        opt = ctrl_rx.recv() => match opt {
                            Some(m) => m,
                            None => break,
                        },
                        opt = clip_img_rx.recv() => match opt {
                            Some(m) => m,
                            None => break,
                        },
                    };
                    match host_outbound_lane_for_message(&msg) {
                        Some(QuicLaneId::Control) => {
                            if let Err(err) = write_native_message(&mut ctrl_send, &msg).await {
                                tracing::debug!("QUIC Control write error to {peer}: {err}");
                                break;
                            }
                        }
                        Some(QuicLaneId::Shell) => {
                            let _ = shell_hi_tx.try_send(msg);
                        }
                        _ => {}
                    }
                }
                // Signal auxiliary lanes to `.finish()` cleanly BEFORE finishing Control & closing
                // `conn` so we never emit spurious `RESET_STREAM` frames while the client reads
                // `DisconnectNotice`!
                let _ = sub_stop_tx.send(true);
                let _ = ctrl_send.finish();
                if sent_disconnect_notice {
                    let _ = tokio::time::timeout(Duration::from_millis(350), ctrl_send.stopped())
                        .await;
                }
                // Give auxiliary lanes a brief moment to flush FIN before aborting any stalled writer.
                sub_lanes.finish_or_abort(Duration::from_millis(80)).await;
                conn.close(
                    QuicVarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE),
                    b"session closed",
                );
            }
        }
        let _ = writer_shutdown.send(true);
    });

    // Task B: Blocking DXGI / GDI capture loop
    let cap_frame_tx = frame_tx.clone();
    let cap_ctrl_tx = ctrl_tx.clone();
    let cap_shutdown = shutdown_rx.clone();
    let cap_shared = shared.clone();
    let cap_mon_idx = active_monitor_idx.clone();
    let cap_mon_info = active_monitor_info.clone();
    let cap_known_monitors = known_monitors.clone();
    let cap_secondary_captures = secondary_captures.clone();
    let cap_keyframe = keyframe_flag.clone();
    let cap_writer_flush_metric = writer_flush_metric.clone();
    let cap_active_secondary_video = active_secondary_video_monitors.clone();
    let cap_quic_abr_metrics = quic_abr_metrics.clone();
    let target_fps = shared.fps.clamp(5, 120);
    let capture_task = tokio::task::spawn_blocking(move || {
        run_capture_thread(
            cap_frame_tx,
            cap_ctrl_tx,
            cap_shutdown,
            cap_shared,
            cap_mon_idx,
            cap_mon_info,
            primary_mon_tx,
            cap_known_monitors,
            cap_secondary_captures,
            cap_keyframe,
            target_fps,
            quality,
            client_cursor_shape_capable,
            host_video_caps,
            client_video_h264_capable,
            client_video_hevc_capable,
            video_config_rx,
            cap_writer_flush_metric,
            cap_quic_abr_metrics,
            session_started_at,
            cap_active_secondary_video,
        );
    });

    // Task C: Per-client subscriber to the single shared local Windows clipboard broadcast (text + optional PNG image)
    // Strictly skipped when `scope_perms.allow_clipboard == false` so restricted tokens never observe host clipboard data!
    let clip_task = scope_perms.allow_clipboard.then(|| {
        tokio::spawn(run_client_clipboard_task(
            ctrl_tx.clone(),
            clip_img_tx.clone(),
            shared.allow_clipboard.clone(),
            shutdown_rx.clone(),
            shared.clipboard_tx.subscribe(),
            client_clipboard_image_rx,
        ))
    });

    // Task C2: Per-client subscriber to the single shared host WASAPI Opus audio broadcast
    // Never emits `0x15 AudioFrame` or `0x16 AudioStatus` to legacy `<= v0.1.6` clients (`!client_audio_capable`).
    let audio_task = if let (Some(a_rx), Some(a_status_rx)) = (client_audio_rx, client_audio_status_rx)
    {
        Some(tokio::spawn(run_client_audio_task_scoped(
            ctrl_tx.clone(),
            audio_out_tx.clone(),
            shared.allow_audio.clone(),
            scope_perms.allow_audio,
            audio_listener_guard.clone(),
            client_audio_notify.clone(),
            shutdown_rx.clone(),
            a_rx,
            a_status_rx,
        )))
    } else {
        None
    };

    // Task C3: Per-client subscriber to shared host CPU/RAM telemetry (`0x18 HostTelemetry`)
    // Never emits `0x18` to legacy `<= v0.1.7` clients or when `--no-telemetry` is active.
    let telemetry_task = client_telemetry_rx.map(|t_rx| {
        tokio::spawn(run_client_telemetry_task(
            ctrl_tx.clone(),
            shared.allow_telemetry.clone(),
            shutdown_rx.clone(),
            t_rx,
        ))
    });

    // Task C4: Per-client subscriber to host-wide `0x1B HostUpdateStatus` broadcasts
    // Never emits `0x1B` to legacy `<= v0.1.9` clients (`!client_remote_update_capable`).
    let remote_update_task = client_remote_update_rx.map(|u_rx| {
        tokio::spawn(run_client_remote_update_status_task(
            ctrl_tx.clone(),
            shutdown_rx.clone(),
            u_rx,
        ))
    });

    // Task C4b: Per-client subscriber to unsolicited host-wide `0x42 DisplayModeResponse` events
    // (15s rollback timeout / restore notices). Never emits `0x42` to legacy `<= v0.1.16` clients.
    let display_mode_event_task = client_display_mode_rx.map(|d_rx| {
        tokio::spawn(run_client_display_mode_event_task(
            ctrl_tx.clone(),
            shutdown_rx.clone(),
            d_rx,
            scope_perms.allow_display_resize,
        ))
    });

    // Task C4c: Per-client subscriber to host-wide `0x43 PrivacyCurtainStatus` broadcasts
    // (local Ctrl+Alt+Esc exit, Secure Desktop teardown, policy toggle). Legacy-gated.
    let privacy_curtain_event_task = client_privacy_curtain_rx.map(|p_rx| {
        tokio::spawn(run_client_privacy_curtain_event_task(
            ctrl_tx.clone(),
            shutdown_rx.clone(),
            p_rx,
            scope_perms.allow_privacy_curtain,
        ))
    });

    // Task C4d: Per-client subscriber to live `allow_power_actions` policy updates (`request_id: 0`).
    let power_policy_event_task = client_power_policy_rx.map(|p_rx| {
        tokio::spawn(run_client_power_policy_event_task(
            ctrl_tx.clone(),
            shutdown_rx.clone(),
            p_rx,
            scope_perms.allow_power_actions,
        ))
    });

    // Task C4e: Per-client subscriber to `0x47 AnnotationStatus` broadcasts (policy toggle, overlay
    // WDA_EXCLUDEFROMCAPTURE status, auto-fade/clear). Never emits `0x47` to legacy `<= v0.1.26`.
    let annotation_status_event_task = client_annotation_status_rx.map(|a_rx| {
        tokio::spawn(run_client_annotation_status_event_task(
            ctrl_tx.clone(),
            shutdown_rx.clone(),
            a_rx,
            scope_allow_attended_support,
        ))
    });

    // Task C4f: Per-client subscriber to `0x48 SupportChatEvent` broadcasts (human clients only;
    // strictly excluded for `TokenRole::AiAgent` and legacy `<= v0.1.26` clients).
    let support_chat_event_task = client_support_chat_rx.map(|c_rx| {
        tokio::spawn(run_client_support_chat_event_task(
            ctrl_tx.clone(),
            shutdown_rx.clone(),
            c_rx,
        ))
    });

    // Task C4g: Per-client subscriber to live `allow_remote_shell` policy broadcasts (`0x4A`).
    // Strictly excluded for non-Owner tokens and legacy `<= v0.1.27` clients.
    let shell_policy_event_task = client_shell_policy_rx.map(|s_rx| {
        tokio::spawn(run_client_shell_policy_event_task(
            ctrl_tx.clone(),
            shutdown_rx.clone(),
            s_rx,
            shared.allow_remote_shell.clone(),
        ))
    });

    // Task C4h: Per-client subscriber to live `allow_file_browser` policy broadcasts (`0x4B`, `request_id: 0`).
    // Strictly excluded for non-Owner tokens and legacy `<= v0.1.27` clients.
    let file_browser_policy_event_task = client_file_browser_policy_rx.map(|fb_rx| {
        tokio::spawn(run_client_file_browser_policy_event_task(
            ctrl_tx.clone(),
            shutdown_rx.clone(),
            fb_rx,
            shared.clone(),
        ))
    });

    // Task C4i: Per-client subscriber to `0x4C GamepadStatus` policy & rumble broadcasts.
    // Strictly excluded for non-Owner tokens, AI Agents, and legacy `<= v0.2.0` clients.
    let gamepad_status_event_task = client_gamepad_status_rx.map(|gp_rx| {
        tokio::spawn(run_client_gamepad_status_event_task(
            client_id,
            ctrl_tx.clone(),
            shutdown_rx.clone(),
            gp_rx,
            shared.clone(),
        ))
    });

    // Task C5: Autonomous secondary-capture topology reconciler (wakes when `run_capture_thread`
    // detects monitor hot-unplug/replug or primary fallback without placing the inbound TCP reader
    // inside `tokio::select!`). Serialized with `reader_task` via `reconcile_lock`.
    let topology_reconcile_task = if client_multi_monitor_capable {
        let mut topo_primary_rx = primary_mon_rx.clone();
        let mut topo_shutdown_rx = shutdown_rx.clone();
        let topo_reconcile_lock = reconcile_lock.clone();
        let topo_last_reconciled_gen = last_reconciled_gen.clone();
        let topo_secondary = secondary_captures.clone();
        let topo_desired = desired_subscriptions.clone();
        let topo_known = known_monitors.clone();
        let topo_mon_info = active_monitor_info.clone();
        let topo_frame_tx = frame_tx.clone();
        let topo_ctrl_tx = ctrl_tx.clone();
        let topo_shared = shared.clone();
        let topo_video_cfg_rx = video_config_tx.subscribe();
        let topo_secondary_video_cfg = secondary_video_cfg.clone();
        Some(tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = topo_shutdown_rx.changed() => {
                        if *topo_shutdown_rx.borrow() {
                            break;
                        }
                    }
                    res = topo_primary_rx.changed() => {
                        if res.is_err() || *topo_shutdown_rx.borrow() {
                            break;
                        }
                        let _guard = topo_reconcile_lock.lock().await;
                        let (gen_now, effective_primary) = *topo_primary_rx.borrow_and_update();
                        if gen_now == topo_last_reconciled_gen.load(Ordering::SeqCst) {
                            continue;
                        }
                        let desired = topo_desired.lock().unwrap().clone();
                        let has_secondary = !topo_secondary.lock().unwrap().is_empty();
                        if !desired.is_empty() || has_secondary {
                            let available = tokio::task::spawn_blocking(enumerate_monitors)
                                .await
                                .unwrap_or_default();
                            let stopped = reconcile_secondary_captures(
                                &topo_secondary,
                                &available,
                                &desired,
                                effective_primary,
                                &topo_known,
                                &topo_mon_info,
                                &topo_frame_tx,
                                &topo_ctrl_tx,
                                &topo_shutdown_rx,
                                &topo_shared,
                                &topo_video_cfg_rx,
                                &topo_secondary_video_cfg,
                                target_fps,
                                quality,
                            );
                            for t in stopped {
                                let _ = t.await;
                            }
                        }
                        topo_last_reconciled_gen.store(gen_now, Ordering::SeqCst);
                    }
                }
            }
        }))
    } else {
        None
    };

    // Task D: Dedicated cancel-safe inbound reader (never cancelled mid-packet!)
    let session_alive = Arc::new(AtomicBool::new(true));
    let reader_session_alive = session_alive.clone();
    let reader_shared = shared.clone();
    let reader_mon_idx = active_monitor_idx.clone();
    let reader_mon_info = active_monitor_info.clone();
    let reader_known_monitors = known_monitors.clone();
    let reader_secondary_captures = secondary_captures.clone();
    let reader_desired_subs = desired_subscriptions.clone();
    let reader_reconcile_lock = reconcile_lock.clone();
    let reader_last_reconciled_gen = last_reconciled_gen.clone();
    let reader_frame_tx = frame_tx.clone();
    let reader_shell_out_tx = shell_out_tx.clone();
    let reader_bulk_tx = bulk_tx.clone();
    let reader_keyframe = keyframe_flag.clone();
    let reader_ctrl_tx = ctrl_tx.clone();
    let reader_shutdown_tx = shutdown_tx.clone();
    let mut reader_shutdown_rx = shutdown_rx.clone();
    let reader_audio_guard = audio_listener_guard.clone();
    let reader_audio_notify = client_audio_notify.clone();
    let reader_transfers = active_file_transfers.clone();
    let client_uia_sem = Arc::new(Semaphore::new(1));
    let client_uia_fast_err_sem = Arc::new(Semaphore::new(4));
    let client_window_sem = Arc::new(Semaphore::new(1));
    let client_window_fast_err_sem = Arc::new(Semaphore::new(4));
    let client_update_fast_err_sem = Arc::new(Semaphore::new(4));
    let client_power_fast_err_sem = Arc::new(Semaphore::new(4));
    let client_display_mode_sem = Arc::new(Semaphore::new(2));
    let client_display_fast_err_sem = Arc::new(Semaphore::new(4));
    let client_curtain_sem = Arc::new(Semaphore::new(1));
    let client_curtain_fast_err_sem = Arc::new(Semaphore::new(4));
    let client_file_list_sem = Arc::new(Semaphore::new(2));
    let client_shell_open_sem = Arc::new(Semaphore::new(2));
    let client_shell_ctrl_sem = Arc::new(Semaphore::new(2));
    let client_file_browser_sem = Arc::new(Semaphore::new(2));
    enum ClientClipboardJob {
        Text(String),
        Image(versyxdesk_core::desktop::native_proto::NativeClipboardImage),
    }
    let (client_clip_tx, mut client_clip_rx) = mpsc::channel::<ClientClipboardJob>(4);
    {
        let cb = reader_shared.clipboard.clone();
        let allow_clip = reader_shared.allow_clipboard.clone();
        tokio::spawn(async move {
            while let Some(job) = client_clip_rx.recv().await {
                let cb_inner = cb.clone();
                let allow_inner = allow_clip.clone();
                let _ = tokio::task::spawn_blocking(move || match job {
                    ClientClipboardJob::Text(text) => {
                        cb_inner.set_from_remote(&text, || {
                            allow_inner.load(Ordering::Acquire) && !is_input_desktop_secure()
                        });
                    }
                    ClientClipboardJob::Image(img) => {
                        if let Err(err) = cb_inner.set_image_from_remote(&img, || {
                            allow_inner.load(Ordering::Acquire) && !is_input_desktop_secure()
                        }) {
                            tracing::debug!("Ignored inbound clipboard image: {err}");
                        }
                    }
                })
                .await;
            }
        });
    }
    let client_legacy_upload_sem = Arc::new(Semaphore::new(2));
    let reader_client_name = safe_client_name.clone();
    // Assemble unified inbound source (single TCP TLS stream OR 4 validated QUIC lanes).
    let mut inbound_source = match reader {
        ControlReadHalf::Tcp(tcp_reader) => HostInboundSource::Tcp(tcp_reader),
        ControlReadHalf::Quic(mut ctrl_recv) => {
            let conn = quic_conn.expect("quic_conn present for Quic reader");
            let (ctrl_in_tx, ctrl_in_rx) = mpsc::channel::<NativeMessage>(32);
            let (input_in_tx, input_in_rx) = mpsc::channel::<NativeMessage>(64);
            let (shell_in_tx, shell_in_rx) = mpsc::channel::<NativeMessage>(16);
            let (bulk_in_tx, bulk_in_rx) = mpsc::channel::<NativeMessage>(2);
            let (lane_err_tx, lane_err_rx) = mpsc::channel::<String>(4);
            let mut lane_tasks = AbortOnDropGuard::new();

            // Control bidi inbound reader (strictly Control lane allowlist)
            {
                let c_conn = conn.clone();
                let c_err = lane_err_tx.clone();
                lane_tasks.push(tokio::spawn(async move {
                    loop {
                        match read_native_message_or_eof(&mut ctrl_recv).await {
                            Ok(None) => break,
                            Ok(Some(msg)) => {
                                if !is_allowed_on_client_to_host_lane(QuicLaneId::Control, &msg) {
                                    c_conn.close(
                                        QuicVarInt::from_u32(QUIC_ERR_DISALLOWED_MESSAGE),
                                        b"disallowed message on control lane",
                                    );
                                    let _ = c_err
                                        .send("Disallowed message received on QUIC Control lane".into())
                                        .await;
                                    break;
                                }
                                if ctrl_in_tx.send(msg).await.is_err() {
                                    break;
                                }
                            }
                            Err(err) => {
                                if !is_graceful_quic_close(&c_conn) {
                                    let _ = c_err.send(err).await;
                                }
                                break;
                            }
                        }
                    }
                }));
            }

            // Client-initiated bidi lane acceptor (at most one Shell 0x05 and one Bulk 0x06)
            {
                let b_conn = conn.clone();
                let b_err = lane_err_tx.clone();
                lane_tasks.push(tokio::spawn(async move {
                    let mut shell_send_slot = Some(quic_shell_send_tx);
                    let mut bulk_send_slot = Some(quic_bulk_send_tx);
                    let mut child_readers = AbortOnDropGuard::new();
                    loop {
                        let Ok((send, mut recv)) = b_conn.accept_bi().await else {
                            break;
                        };
                        let lane = match tokio::time::timeout(
                            Duration::from_secs(5),
                            read_lane_header(&mut recv),
                        )
                        .await
                        {
                            Ok(Ok(l)) => l,
                            Ok(Err(err)) => {
                                if !is_graceful_quic_close(&b_conn) {
                                    b_conn.close(
                                        QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                                        b"invalid bidi lane header",
                                    );
                                    let _ = b_err.send(err).await;
                                }
                                break;
                            }
                            Err(_) => {
                                b_conn.close(
                                    QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                                    b"bidi lane header timeout",
                                );
                                let _ = b_err
                                    .send("Timed out reading QUIC bidi lane header".into())
                                    .await;
                                break;
                            }
                        };
                        match lane {
                            QuicLaneId::Shell => {
                                let Some(tx_send) = shell_send_slot.take() else {
                                    b_conn.close(
                                        QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                                        b"duplicate shell lane",
                                    );
                                    let _ = b_err
                                        .send("Duplicate QUIC Shell lane rejected".into())
                                        .await;
                                    break;
                                };
                                let _ = send.set_priority(QuicLaneId::Shell.priority());
                                let _ = tx_send.send(send);
                                let s_conn = b_conn.clone();
                                let s_tx = shell_in_tx.clone();
                                let s_err = b_err.clone();
                                child_readers.push(tokio::spawn(async move {
                                    let mut r = BufReader::with_capacity(32 * 1024, recv);
                                    loop {
                                        match read_native_message_or_eof(&mut r).await {
                                            Ok(None) => break,
                                            Ok(Some(msg)) => {
                                                if !is_allowed_on_client_to_host_lane(
                                                    QuicLaneId::Shell,
                                                    &msg,
                                                ) {
                                                    s_conn.close(
                                                        QuicVarInt::from_u32(
                                                            QUIC_ERR_DISALLOWED_MESSAGE,
                                                        ),
                                                        b"disallowed message on shell lane",
                                                    );
                                                    let _ = s_err
                                                        .send(
                                                            "Disallowed message on QUIC Shell lane"
                                                                .into(),
                                                        )
                                                        .await;
                                                    break;
                                                }
                                                if s_tx.send(msg).await.is_err() {
                                                    break;
                                                }
                                            }
                                            Err(err) => {
                                                if !is_graceful_quic_close(&s_conn) {
                                                    let _ = s_err.send(err).await;
                                                }
                                                break;
                                            }
                                        }
                                    }
                                }));
                            }
                            QuicLaneId::Bulk => {
                                let Some(tx_send) = bulk_send_slot.take() else {
                                    b_conn.close(
                                        QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                                        b"duplicate bulk lane",
                                    );
                                    let _ = b_err
                                        .send("Duplicate QUIC Bulk lane rejected".into())
                                        .await;
                                    break;
                                };
                                let _ = send.set_priority(QuicLaneId::Bulk.priority());
                                let _ = tx_send.send(send);
                                let bk_conn = b_conn.clone();
                                let bk_tx = bulk_in_tx.clone();
                                let bk_err = b_err.clone();
                                child_readers.push(tokio::spawn(async move {
                                    let mut r = BufReader::with_capacity(64 * 1024, recv);
                                    loop {
                                        match read_native_message_or_eof(&mut r).await {
                                            Ok(None) => break,
                                            Ok(Some(msg)) => {
                                                if !is_allowed_on_client_to_host_lane(
                                                    QuicLaneId::Bulk,
                                                    &msg,
                                                ) {
                                                    bk_conn.close(
                                                        QuicVarInt::from_u32(
                                                            QUIC_ERR_DISALLOWED_MESSAGE,
                                                        ),
                                                        b"disallowed message on bulk lane",
                                                    );
                                                    let _ = bk_err
                                                        .send(
                                                            "Disallowed message on QUIC Bulk lane"
                                                                .into(),
                                                        )
                                                        .await;
                                                    break;
                                                }
                                                if bk_tx.send(msg).await.is_err() {
                                                    break;
                                                }
                                            }
                                            Err(err) => {
                                                if !is_graceful_quic_close(&bk_conn) {
                                                    let _ = bk_err.send(err).await;
                                                }
                                                break;
                                            }
                                        }
                                    }
                                }));
                            }
                            other => {
                                b_conn.close(
                                    QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                                    b"unexpected client bidi lane",
                                );
                                let _ = b_err
                                    .send(format!(
                                        "Unexpected client-initiated QUIC bidi lane: {other:?}"
                                    ))
                                    .await;
                                break;
                            }
                        }
                    }
                    drop(child_readers);
                }));
            }

            // Client-initiated uni lane acceptor (at most one Input 0x02)
            {
                let u_conn = conn.clone();
                let u_err = lane_err_tx.clone();
                lane_tasks.push(tokio::spawn(async move {
                    let mut input_opened = false;
                    let mut child_readers = AbortOnDropGuard::new();
                    loop {
                        let Ok(mut recv) = u_conn.accept_uni().await else {
                            break;
                        };
                        let lane = match tokio::time::timeout(
                            Duration::from_secs(5),
                            read_lane_header(&mut recv),
                        )
                        .await
                        {
                            Ok(Ok(l)) => l,
                            Ok(Err(err)) => {
                                if !is_graceful_quic_close(&u_conn) {
                                    u_conn.close(
                                        QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                                        b"invalid uni lane header",
                                    );
                                    let _ = u_err.send(err).await;
                                }
                                break;
                            }
                            Err(_) => {
                                u_conn.close(
                                    QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                                    b"uni lane header timeout",
                                );
                                let _ = u_err
                                    .send("Timed out reading QUIC uni lane header".into())
                                    .await;
                                break;
                            }
                        };
                        if lane != QuicLaneId::Input || input_opened {
                            u_conn.close(
                                QuicVarInt::from_u32(QUIC_ERR_INVALID_LANE),
                                b"invalid or duplicate uni lane",
                            );
                            let _ = u_err
                                .send(format!(
                                    "Unexpected or duplicate client QUIC uni lane: {lane:?}"
                                ))
                                .await;
                            break;
                        }
                        input_opened = true;
                        let i_conn = u_conn.clone();
                        let i_tx = input_in_tx.clone();
                        let i_err = u_err.clone();
                        child_readers.push(tokio::spawn(async move {
                            let mut r = BufReader::with_capacity(16 * 1024, recv);
                            loop {
                                match read_native_message_or_eof(&mut r).await {
                                    Ok(None) => break,
                                    Ok(Some(msg)) => {
                                        if !is_allowed_on_client_to_host_lane(
                                            QuicLaneId::Input,
                                            &msg,
                                        ) {
                                            i_conn.close(
                                                QuicVarInt::from_u32(QUIC_ERR_DISALLOWED_MESSAGE),
                                                b"disallowed message on input lane",
                                            );
                                            let _ = i_err
                                                .send(
                                                    "Disallowed message on QUIC Input lane".into(),
                                                )
                                                .await;
                                            break;
                                        }
                                        if i_tx.send(msg).await.is_err() {
                                            break;
                                        }
                                    }
                                    Err(err) => {
                                        if !is_graceful_quic_close(&i_conn) {
                                            let _ = i_err.send(err).await;
                                        }
                                        break;
                                    }
                                }
                            }
                        }));
                    }
                    drop(child_readers);
                }));
            }

            // Reject unsolicited client->host datagrams (v2 audio datagrams are host->client only)
            {
                let d_conn = conn;
                let d_err = lane_err_tx;
                lane_tasks.push(tokio::spawn(async move {
                    if d_conn.read_datagram().await.is_ok() {
                        d_conn.close(
                            QuicVarInt::from_u32(QUIC_ERR_DISALLOWED_MESSAGE),
                            b"unexpected client datagram",
                        );
                        let _ = d_err
                            .send("Rejected unsolicited client-to-host QUIC datagram".into())
                            .await;
                    }
                }));
            }

            HostInboundSource::Quic {
                ctrl_rx: ctrl_in_rx,
                input_rx: input_in_rx,
                shell_rx: shell_in_rx,
                bulk_rx: bulk_in_rx,
                lane_err_rx,
                pending_lane_err: None,
                ctrl_closed: false,
                input_closed: false,
                shell_closed: false,
                bulk_closed: false,
                lane_err_closed: false,
                _lane_tasks: lane_tasks,
            }
        }
    };

    let reader_task = tokio::spawn(async move {
        let last_err: Option<String> = loop {
            if *reader_shutdown_rx.borrow() {
                // Park without dropping `inbound_source` while `writer_task` flushes
                // `0x19 DisconnectNotice` so QUIC `RecvStream::drop` never emits premature
                // `STOP_SENDING(0)` frames on open client-to-host streams!
                std::future::pending::<()>().await;
            }
            let next_msg = match tokio::time::timeout(
                CLIENT_READ_IDLE_TIMEOUT,
                inbound_source.next_message(),
            )
            .await
            {
                Ok(res) => res,
                Err(_) => break Some("Client keepalive timed out (30s idle)".into()),
            };
            if *reader_shutdown_rx.borrow() {
                std::future::pending::<()>().await;
            }
            match next_msg {
                Ok(None) => break None,
                Ok(Some(NativeMessage::MouseEvent {
                    x,
                    y,
                    button_mask,
                    wheel_delta_y,
                    wheel_delta_x,
                })) => {
                    if scope_perms.allow_input && reader_shared.allow_input.load(Ordering::Relaxed)
                    {
                        let mon = reader_mon_info.lock().unwrap().clone();
                        reader_shared.input.send_mouse(
                            mon,
                            x,
                            y,
                            button_mask,
                            wheel_delta_y,
                            wheel_delta_x,
                        );
                    }
                }
                Ok(Some(NativeMessage::MonitorMouseEvent {
                    monitor_index,
                    x,
                    y,
                    button_mask,
                    wheel_delta_y,
                    wheel_delta_x,
                })) => {
                    if client_multi_monitor_capable
                        && scope_perms.allow_input
                        && reader_shared.allow_input.load(Ordering::Relaxed)
                    {
                        let target_mon = reader_known_monitors
                            .lock()
                            .unwrap()
                            .iter()
                            .find(|m| m.index == monitor_index)
                            .cloned();
                        if let Some(mon) = target_mon {
                            reader_shared.input.send_mouse(
                                mon,
                                x,
                                y,
                                button_mask,
                                wheel_delta_y,
                                wheel_delta_x,
                            );
                        }
                    }
                }
                Ok(Some(NativeMessage::RelativeMouseEvent {
                    dx,
                    dy,
                    button_mask,
                    wheel_delta_y,
                    wheel_delta_x,
                })) => {
                    if client_relative_mouse_capable
                        && scope_perms.allow_input
                        && reader_shared.allow_input.load(Ordering::Relaxed)
                    {
                        reader_shared.input.send_relative_mouse(
                            dx,
                            dy,
                            button_mask,
                            wheel_delta_y,
                            wheel_delta_x,
                        );
                    }
                }
                Ok(Some(NativeMessage::PenEvent(pen_ev))) => {
                    if client_pen_input_capable
                        && scope_perms.allow_input
                        && reader_shared.allow_input.load(Ordering::Relaxed)
                    {
                        let target_mon = reader_known_monitors
                            .lock()
                            .unwrap()
                            .iter()
                            .find(|m| m.index == pen_ev.monitor_index)
                            .cloned()
                            .or_else(|| {
                                let cur = reader_mon_info.lock().unwrap().clone();
                                if cur.index == pen_ev.monitor_index
                                    || matches!(
                                        pen_ev.phase,
                                        versyxdesk_core::desktop::native_proto::PenPhase::Cancel
                                            | versyxdesk_core::desktop::native_proto::PenPhase::HoverLeave
                                    )
                                {
                                    Some(cur)
                                } else {
                                    None
                                }
                            });
                        if let Some(mon) = target_mon {
                            reader_shared.input.send_pen(mon, pen_ev);
                        }
                    }
                }
                Ok(Some(NativeMessage::PinchGestureEvent(pinch_ev))) => {
                    if client_precision_gesture_capable
                        && scope_perms.allow_input
                        && reader_shared.allow_input.load(Ordering::Relaxed)
                    {
                        let target_mon = reader_known_monitors
                            .lock()
                            .unwrap()
                            .iter()
                            .find(|m| m.index == pinch_ev.monitor_index)
                            .cloned()
                            .or_else(|| {
                                let cur = reader_mon_info.lock().unwrap().clone();
                                if cur.index == pinch_ev.monitor_index
                                    || matches!(
                                        pinch_ev.phase,
                                        versyxdesk_core::desktop::native_proto::PinchPhase::End
                                            | versyxdesk_core::desktop::native_proto::PinchPhase::Cancel
                                    )
                                {
                                    Some(cur)
                                } else {
                                    None
                                }
                            });
                        if let Some(mon) = target_mon {
                            reader_shared.input.send_pinch(mon, pinch_ev);
                        }
                    }
                }
                Ok(Some(NativeMessage::TouchEvent(touch_ev))) => {
                    if client_touch_input_capable
                        && scope_perms.allow_input
                        && reader_shared.allow_input.load(Ordering::Relaxed)
                    {
                        let all_lifting = !touch_ev.contacts.is_empty()
                            && touch_ev.contacts.iter().all(|c| {
                                matches!(
                                    c.phase,
                                    versyxdesk_core::desktop::native_proto::TouchPhase::Up
                                        | versyxdesk_core::desktop::native_proto::TouchPhase::Cancel
                                )
                            });
                        let target_mon = reader_known_monitors
                            .lock()
                            .unwrap()
                            .iter()
                            .find(|m| m.index == touch_ev.monitor_index)
                            .cloned()
                            .or_else(|| {
                                let cur = reader_mon_info.lock().unwrap().clone();
                                if cur.index == touch_ev.monitor_index || all_lifting {
                                    Some(cur)
                                } else {
                                    None
                                }
                            });
                        if let Some(mon) = target_mon {
                            reader_shared.input.send_touch(mon, touch_ev);
                        }
                    }
                }
                Ok(Some(NativeMessage::GamepadEvent(gp_ev))) => {
                    if client_gamepad_capable {
                        let _ = reader_shared.gamepad_worker.enqueue(
                            &reader_shared.gamepad_manager,
                            GamepadDispatchCmd {
                                client_id,
                                session_alive: reader_session_alive.clone(),
                                allow_gamepad: reader_shared.allow_gamepad.clone(),
                                allow_input: reader_shared.allow_input.clone(),
                                event: gp_ev,
                                ctrl_tx: reader_ctrl_tx.clone(),
                                ui_notify: reader_shared.ui_notify.clone(),
                            },
                        );
                    }
                }
                Ok(Some(NativeMessage::KeyEvent { keysym, pressed })) => {
                    if scope_perms.allow_input && reader_shared.allow_input.load(Ordering::Relaxed)
                    {
                        reader_shared.input.send_key(keysym, pressed);
                    }
                }
                Ok(Some(NativeMessage::ClipboardSet(text))) => {
                    if scope_perms.allow_clipboard
                        && reader_shared.allow_clipboard.load(Ordering::Acquire)
                    {
                        let _ = client_clip_tx.try_send(ClientClipboardJob::Text(text));
                    }
                }
                Ok(Some(NativeMessage::ClipboardImageSet(img))) => {
                    if client_clipboard_image_capable
                        && scope_perms.allow_clipboard
                        && reader_shared.allow_clipboard.load(Ordering::Acquire)
                    {
                        let _ = client_clip_tx.try_send(ClientClipboardJob::Image(img));
                    }
                }
                Ok(Some(NativeMessage::SelectMonitor(monitor_index))) => {
                    let _reconcile_guard = reader_reconcile_lock.lock().await;
                    if client_multi_monitor_capable {
                        // Stop & await any companion capture thread currently holding `monitor_index`
                        // BEFORE promoting it to primary so two threads never duplicate the same output.
                        let existing_task = {
                            let mut map = reader_secondary_captures.lock().unwrap();
                            map.remove(&monitor_index).map(|slot| {
                                let _ = slot.stop_tx.send(true);
                                slot.task
                            })
                        };
                        if let Some(t) = existing_task {
                            let _ = t.await;
                        }
                    }
                    let (gen_before, prev_primary) = *primary_mon_rx.borrow_and_update();
                    reader_mon_idx.store(monitor_index, Ordering::SeqCst);
                    reader_keyframe.store(true, Ordering::SeqCst);
                    if client_multi_monitor_capable {
                        // Wait for `run_capture_thread` to drop the old DXGI capturer before spawning
                        // a secondary capture thread for the previous primary output!
                        let switch_confirmed = if monitor_index != prev_primary {
                            tokio::time::timeout(Duration::from_millis(800), async {
                                while primary_mon_rx.borrow().0 == gen_before {
                                    if *reader_shutdown_rx.borrow() {
                                        return false;
                                    }
                                    if primary_mon_rx.changed().await.is_err() {
                                        return false;
                                    }
                                }
                                true
                            })
                            .await
                            .unwrap_or(false)
                        } else {
                            true
                        };
                        let (gen_after, effective_primary) = *primary_mon_rx.borrow();
                        let desired = reader_desired_subs.lock().unwrap().clone();
                        if switch_confirmed && !desired.is_empty() {
                            let available = tokio::task::spawn_blocking(enumerate_monitors)
                                .await
                                .unwrap_or_default();
                            let stopped = reconcile_secondary_captures(
                                &reader_secondary_captures,
                                &available,
                                &desired,
                                effective_primary,
                                &reader_known_monitors,
                                &reader_mon_info,
                                &reader_frame_tx,
                                &reader_ctrl_tx,
                                &reader_shutdown_rx,
                                &reader_shared,
                                &video_config_tx.subscribe(),
                                &secondary_video_cfg,
                                target_fps,
                                quality,
                            );
                            for t in stopped {
                                let _ = t.await;
                            }
                        }
                        if switch_confirmed {
                            reader_last_reconciled_gen.store(gen_after, Ordering::SeqCst);
                        }
                    }
                }
                Ok(Some(NativeMessage::SubscribeMonitors(payload))) => {
                    if client_multi_monitor_capable {
                        let _reconcile_guard = reader_reconcile_lock.lock().await;
                        let clean = payload.sanitized();
                        *reader_desired_subs.lock().unwrap() = clean.clone();
                        // Always read the monitor ACTUALLY owned by `run_capture_thread` (never the
                        // requested `reader_mon_idx` atomic) so a stalled or out-of-range
                        // `SelectMonitor` can never spawn a duplicate DXGI `OutputDuplication`.
                        let primary_idx = effective_primary_monitor(&mut primary_mon_rx);
                        let available = tokio::task::spawn_blocking(enumerate_monitors)
                            .await
                            .unwrap_or_default();
                        let stopped = reconcile_secondary_captures(
                            &reader_secondary_captures,
                            &available,
                            &clean,
                            primary_idx,
                            &reader_known_monitors,
                            &reader_mon_info,
                            &reader_frame_tx,
                            &reader_ctrl_tx,
                            &reader_shutdown_rx,
                            &reader_shared,
                            &video_config_tx.subscribe(),
                            &secondary_video_cfg,
                            target_fps,
                            quality,
                        );
                        for t in stopped {
                            let _ = t.await;
                        }
                    }
                }
                Ok(Some(NativeMessage::RequestKeyframe)) => {
                    reader_keyframe.store(true, Ordering::SeqCst);
                    if let Ok(map) = reader_secondary_captures.lock() {
                        for slot in map.values() {
                            slot.keyframe.store(true, Ordering::SeqCst);
                        }
                    }
                }
                Ok(Some(NativeMessage::FileUpload { filename, data })) => {
                    if !scope_perms.allow_files || !reader_shared.allow_files.load(Ordering::Relaxed)
                    {
                        let err = if !scope_perms.allow_files {
                            "File transfers are not permitted for this access token."
                        } else {
                            "File transfers are disabled by the host."
                        };
                        let _ = reader_ctrl_tx
                            .send(NativeMessage::FileTransferAck(FileTransferAckPayload {
                                filename,
                                ok: false,
                                saved_path: None,
                                error: Some(err.into()),
                            }))
                            .await;
                        continue;
                    }
                    let Ok(permit) = client_legacy_upload_sem.clone().try_acquire_owned() else {
                        let _ = reader_ctrl_tx
                            .send(NativeMessage::FileTransferAck(FileTransferAckPayload {
                                filename,
                                ok: false,
                                saved_path: None,
                                error: Some("Too many concurrent legacy uploads in flight.".into()),
                            }))
                            .await;
                        continue;
                    };
                    let upload_bytes = data.len() as u64;
                    let save_shared = reader_shared.clone();
                    let ack_ctrl_tx = reader_ctrl_tx.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        let audit_shared = save_shared.clone();
                        let ack = tokio::task::spawn_blocking(move || {
                            let dir = save_shared.current_transfers_dir();
                            save_incoming_file(&dir, &filename, &data)
                        })
                        .await
                        .unwrap_or_else(|e| FileTransferAckPayload {
                            filename: "upload".into(),
                            ok: false,
                            saved_path: None,
                            error: Some(format!("File save task failed: {e}")),
                        });
                        if ack.ok {
                            audit_shared.record_audit_file_received(
                                audit_session_id,
                                &ack.filename,
                                upload_bytes,
                            );
                        }
                        let _ = ack_ctrl_tx.send(NativeMessage::FileTransferAck(ack)).await;
                    });
                }
                Ok(Some(NativeMessage::Ping(seq))) => {
                    let _ = reader_ctrl_tx.try_send(NativeMessage::Pong(seq));
                }
                Ok(Some(NativeMessage::SetAudio(enabled))) => {
                    if client_audio_capable {
                        reader_audio_guard.set_listening(enabled && scope_perms.allow_audio);
                        reader_audio_notify.notify_one();
                    }
                }
                Ok(Some(NativeMessage::UiTreeRequest(req))) => {
                    let mon = reader_mon_info.lock().unwrap().clone();
                    if !scope_perms.allow_ui_automation {
                        if client_ui_automation_capable {
                            let _ = reader_ctrl_tx.try_send(NativeMessage::UiTreeResponse(
                                UiTreeResponsePayload {
                                    request_id: req.request_id,
                                    ok: false,
                                    error: Some(
                                        "UI inspection is not permitted for this access token."
                                            .into(),
                                    ),
                                    desktop_name: None,
                                    monitor_index: mon.index,
                                    window_title: None,
                                    process_name: None,
                                    process_id: None,
                                    focused_node_id: None,
                                    truncated: false,
                                    elapsed_ms: 0,
                                    nodes: Vec::new(),
                                },
                            ));
                        }
                    } else {
                        dispatch_client_ui_tree_request(
                            req,
                            client_ui_automation_capable,
                            &reader_shared.allow_ui_automation,
                            &reader_shared.pause_screen,
                            &reader_shared.uia,
                            &client_uia_sem,
                            &client_uia_fast_err_sem,
                            mon,
                            &reader_ctrl_tx,
                            &reader_shutdown_rx,
                        );
                    }
                }
                Ok(Some(NativeMessage::WindowControlRequest(req))) => {
                    let mon = reader_mon_info.lock().unwrap().clone();
                    let shared_for_in = reader_shared.clone();
                    let allow_input_check: Arc<dyn Fn() -> bool + Send + Sync> =
                        Arc::new(move || shared_for_in.allow_input.load(Ordering::Acquire));
                    dispatch_client_window_control_request(
                        req,
                        host_window_control_supported,
                        allow_input_check,
                        scope_perms.allow_input,
                        &reader_shared.pause_screen,
                        &reader_shared.uia,
                        &client_window_sem,
                        &client_window_fast_err_sem,
                        mon,
                        &reader_ctrl_tx,
                        &reader_shutdown_rx,
                    );
                }
                Ok(Some(NativeMessage::HostUpdateRequest(req))) => {
                    if !scope_perms.allow_remote_update {
                        if client_remote_update_capable {
                            let _ = reader_ctrl_tx.try_send(NativeMessage::HostUpdateStatus(
                                HostUpdateStatusPayload {
                                    phase: HostUpdatePhase::Failed,
                                    target_version: req.target_version,
                                    downloaded_bytes: 0,
                                    total_bytes: None,
                                    message: None,
                                    error: Some(
                                        "Remote host updates are not permitted for this access token."
                                            .into(),
                                    ),
                                }
                                .sanitized(),
                            ));
                        }
                    } else {
                        dispatch_client_remote_update_request(
                            req,
                            client_remote_update_capable,
                            &reader_shared,
                            &reader_ctrl_tx,
                            &client_update_fast_err_sem,
                            &reader_shutdown_rx,
                        );
                    }
                }
                Ok(Some(NativeMessage::FileListRequest(req))) => {
                    if !scope_perms.allow_files {
                        if client_file_transfer_v2_capable {
                            let _ = reader_ctrl_tx.try_send(NativeMessage::FileListResponse(
                                FileListResponsePayload {
                                    request_id: req.request_id,
                                    ok: false,
                                    files: Vec::new(),
                                    transfers_dir: None,
                                    error: Some(
                                        "File transfers are not permitted for this access token."
                                            .into(),
                                    ),
                                },
                            ));
                        }
                    } else {
                        dispatch_client_file_list_request(
                            req,
                            client_file_transfer_v2_capable,
                            &reader_shared,
                            &reader_ctrl_tx,
                            &client_file_list_sem,
                            &reader_shutdown_rx,
                        );
                    }
                }
                Ok(Some(NativeMessage::FileTransferBegin(req))) => {
                    if !scope_perms.allow_files {
                        if client_file_transfer_v2_capable {
                            spawn_transfer_event_reply(
                                &reader_ctrl_tx,
                                &reader_shutdown_rx,
                                FileTransferEventPayload {
                                    transfer_id: req.transfer_id,
                                    direction: req.direction,
                                    phase: FileTransferPhase::Failed,
                                    filename: req.filename,
                                    bytes_transferred: 0,
                                    total_bytes: req.total_bytes,
                                    sha256: None,
                                    saved_path: None,
                                    error: Some(
                                        "File transfers are not permitted for this access token."
                                            .into(),
                                    ),
                                    resume_offset: None,
                                    resume_prefix_sha256: None,
                                },
                            );
                        }
                    } else {
                        dispatch_client_file_transfer_begin_scoped(
                            req,
                            client_file_transfer_v2_capable,
                            scope_allow_file_browser,
                            &reader_shared,
                            Some(audit_session_id),
                            &reader_transfers,
                            &reader_ctrl_tx,
                            &reader_bulk_tx,
                            &reader_shutdown_rx,
                        );
                    }
                }
                Ok(Some(NativeMessage::FileChunkUpload(chunk))) => {
                    if client_file_transfer_v2_capable && scope_perms.allow_files {
                        dispatch_client_file_chunk_upload(
                            chunk,
                            &reader_transfers,
                            &mut reader_shutdown_rx,
                        )
                        .await;
                    }
                }
                Ok(Some(NativeMessage::FileTransferCancel(cancel))) => {
                    if client_file_transfer_v2_capable {
                        dispatch_client_file_transfer_cancel(cancel, &reader_transfers);
                    }
                }
                Ok(Some(NativeMessage::PowerActionRequest(req))) => {
                    if !scope_perms.allow_power_actions {
                        if client_power_actions_capable {
                            let _ = reader_ctrl_tx.try_send(NativeMessage::PowerActionResult(
                                PowerActionResultPayload {
                                    request_id: req.request_id,
                                    action: req.action,
                                    ok: false,
                                    message: String::new(),
                                    error: Some(
                                        "Remote power actions are not permitted for this access token."
                                            .into(),
                                    ),
                                    code: Some(
                                        versyxdesk_core::desktop::native_proto::PowerActionErrorCode::PolicyDisabled,
                                    ),
                                    power_actions_allowed: Some(false),
                                },
                            ));
                        }
                    } else {
                        dispatch_client_power_action_request(
                            req,
                            client_power_actions_capable,
                            &reader_shared,
                            Some(audit_session_id),
                            &reader_ctrl_tx,
                            &reader_shutdown_rx,
                            &client_power_fast_err_sem,
                        );
                    }
                }
                Ok(Some(NativeMessage::DisplayModeRequest(req))) => {
                    dispatch_client_display_mode_request_scoped(
                        req,
                        client_display_mode_capable,
                        scope_perms.allow_display_resize,
                        &reader_shared,
                        &reader_ctrl_tx,
                        &reader_shutdown_rx,
                        &client_display_mode_sem,
                        &client_display_fast_err_sem,
                    );
                }
                Ok(Some(NativeMessage::PrivacyCurtainRequest(req))) => {
                    if !scope_perms.allow_privacy_curtain {
                        // Reject BOTH enable and disable requests from tokens lacking Privacy
                        // Curtain permission so a restricted guest can never disable an owner's curtain.
                        if client_privacy_curtain_capable {
                            let status = reader_shared.curtain_manager.build_status_payload(
                                false,
                                None,
                                Some(
                                    "Privacy Curtain Mode is not permitted for this access token."
                                        .into(),
                                ),
                            );
                            let _ = reader_ctrl_tx
                                .try_send(NativeMessage::PrivacyCurtainStatus(status));
                        }
                    } else {
                        dispatch_client_privacy_curtain_request(
                            req,
                            client_privacy_curtain_capable,
                            &reader_shared,
                            &reader_ctrl_tx,
                            &reader_shutdown_rx,
                            &client_curtain_sem,
                            &client_curtain_fast_err_sem,
                        );
                    }
                }
                Ok(Some(NativeMessage::VideoCodecConfig(cfg))) => {
                    if client_video_capable {
                        // Do not unconditionally force a keyframe here — `video_session.reconfigure`
                        // returns `true` whenever codec mode actually changes, so bitrate-only or
                        // polish-only tweaks never blast an unnecessary full-screen 4:2:0 IDR!
                        let _ = video_config_tx.send(Some(cfg.sanitized()));
                    }
                }
                Ok(Some(NativeMessage::AnnotationEvent(ev))) => {
                    if !client_attended_support_capable {
                        continue;
                    }
                    if !scope_allow_attended_support
                        || !reader_shared.allow_attended_support.load(Ordering::Acquire)
                    {
                        let mut st = reader_shared.annotation_manager.snapshot(false);
                        st.error = Some(if !scope_allow_attended_support {
                            "On-screen annotations are not permitted for AI Agent tokens.".into()
                        } else {
                            "Attended support annotations are disabled on this host.".into()
                        });
                        let _ = reader_ctrl_tx.try_send(NativeMessage::AnnotationStatus(st));
                    } else {
                        reader_shared.annotation_manager.apply_event(ev);
                    }
                }
                Ok(Some(NativeMessage::SupportChatMessage(msg))) => {
                    if !client_attended_support_capable {
                        continue;
                    }
                    let client_msg_id = msg.client_msg_id.clone();
                    if !scope_allow_attended_support
                        || !reader_shared.allow_attended_support.load(Ordering::Acquire)
                    {
                        let notice = SupportChatEventPayload {
                            id: 0,
                            sender: SupportChatSender::System,
                            sender_name: "Host".into(),
                            text: if !scope_allow_attended_support {
                                "Host ↔ Client support chat is not permitted for AI Agent tokens."
                                    .into()
                            } else {
                                "Attended support chat is disabled on this host.".into()
                            },
                            timestamp_ms: chrono::Utc::now().timestamp_millis(),
                            client_msg_id,
                        }
                        .sanitized();
                        let _ = reader_ctrl_tx.try_send(NativeMessage::SupportChatEvent(notice));
                    } else if let Err(err) = reader_shared.receive_client_support_chat(
                        client_id,
                        &reader_client_name,
                        msg,
                    ) {
                        let notice = SupportChatEventPayload {
                            id: 0,
                            sender: SupportChatSender::System,
                            sender_name: "Host".into(),
                            text: err,
                            timestamp_ms: chrono::Utc::now().timestamp_millis(),
                            client_msg_id,
                        }
                        .sanitized();
                        let _ = reader_ctrl_tx.try_send(NativeMessage::SupportChatEvent(notice));
                    }
                }
                Ok(Some(NativeMessage::ShellControl(ctrl))) => {
                    dispatch_client_shell_control(
                        ctrl,
                        client_remote_shell_capable,
                        scope_allow_remote_shell,
                        client_id,
                        audit_session_id,
                        &reader_shared,
                        &reader_ctrl_tx,
                        &reader_shell_out_tx,
                        &client_shell_open_sem,
                        &client_shell_ctrl_sem,
                        &reader_shutdown_rx,
                    );
                }
                Ok(Some(NativeMessage::ShellInput(io))) => {
                    if client_remote_shell_capable
                        && scope_allow_remote_shell
                        && reader_shared.allow_remote_shell.load(Ordering::Acquire)
                        && !io.data.is_empty()
                        && let Some(handle) = reader_shared
                            .shell_registry
                            .get(client_id, io.shell_id)
                    {
                        let _ = handle.try_send_input(io.data);
                    }
                }
                Ok(Some(NativeMessage::FileBrowserRequest(req))) => {
                    dispatch_client_file_browser_request(
                        req,
                        client_file_browser_capable,
                        scope_perms.allow_files,
                        scope_allow_file_browser,
                        &reader_shared,
                        &reader_ctrl_tx,
                        &client_file_browser_sem,
                        &reader_shutdown_rx,
                    );
                }
                Ok(Some(_)) => {}
                Err(err) => break Some(err),
            }
        };
        let _ = reader_shutdown_tx.send(true);
        last_err
    });

    tokio::pin!(reader_task);
    tokio::pin!(writer_task);

    // Optional exact-expiry timer for time-limited guest links.
    let mut expiry_sleep: Option<std::pin::Pin<Box<tokio::time::Sleep>>> =
        client_scope.expires_at.map(|exp| {
            let rem = (exp - chrono::Utc::now())
                .to_std()
                .unwrap_or(Duration::ZERO);
            Box::pin(tokio::time::sleep(rem))
        });

    let (read_err, host_disconnected_kind, writer_finished) = tokio::select! {
        res = &mut reader_task => {
            let _ = shutdown_tx.send(true);
            writer_task.abort();
            (res.ok().flatten(), None, false)
        }
        _ = &mut writer_task => {
            let _ = shutdown_tx.send(true);
            reader_task.abort();
            (None, None, true)
        }
        kind = wait_matching_disconnect(&mut host_disconnect_rx, client_id, &client_scope.token_id) => {
            if matches!(
                kind,
                HostDisconnectKind::OwnerKicked
                    | HostDisconnectKind::TokenRevoked
                    | HostDisconnectKind::TokenExpired
            ) && let Ok(map) = active_file_transfers.lock()
            {
                for slot in map.values() {
                    slot.cancel();
                }
            }
            let _ = shutdown_tx.send(true);
            audio_listener_guard.close();
            // Do NOT abort `reader_task` until `writer_task` finishes flushing `DisconnectNotice`:
            // dropping QUIC `RecvStream`s early emits `STOP_SENDING(0)` and races active client sends.
            let notice = client_supports_disconnect_notice
                .then(|| NativeMessage::DisconnectNotice(disconnect_notice_for_kind(kind)));
            let _ = disconnect_notice_tx.send(notice);
            let done = tokio::time::timeout(Duration::from_millis(800), &mut writer_task)
                .await
                .is_ok();
            if !done {
                writer_task.abort();
            }
            reader_task.abort();
            (None, Some(kind), done)
        }
        _ = async {
            if let Some(ref mut s) = expiry_sleep {
                s.await;
            } else {
                std::future::pending::<()>().await;
            }
        }, if expiry_sleep.is_some() => {
            let kind = HostDisconnectKind::TokenExpired;
            if let Ok(map) = active_file_transfers.lock() {
                for slot in map.values() {
                    slot.cancel();
                }
            }
            let _ = shutdown_tx.send(true);
            audio_listener_guard.close();
            let notice = client_supports_disconnect_notice
                .then(|| NativeMessage::DisconnectNotice(disconnect_notice_for_kind(kind)));
            let _ = disconnect_notice_tx.send(notice);
            let done = tokio::time::timeout(Duration::from_millis(800), &mut writer_task)
                .await
                .is_ok();
            if !done {
                writer_task.abort();
            }
            reader_task.abort();
            (None, Some(kind), done)
        }
    };

    // Unified clean teardown: stop capture/clipboard/audio/telemetry/shells/writer, release all
    // listener guards so idle CPU returns to 0%, and release any held keys or mouse buttons!
    let explicit_kick_or_revoke = matches!(
        host_disconnected_kind,
        Some(
            HostDisconnectKind::OwnerKicked
                | HostDisconnectKind::TokenRevoked
                | HostDisconnectKind::TokenExpired
        )
    );
    if explicit_kick_or_revoke && let Ok(map) = active_file_transfers.lock() {
        for slot in map.values() {
            slot.cancel();
        }
    }
    let _ = shutdown_tx.send(true);
    audio_listener_guard.close();
    drop(clipboard_image_guard);
    drop(telemetry_guard);
    drop(ctrl_tx);
    drop(audio_out_tx);
    drop(clip_img_tx);
    drop(frame_tx);
    drop(shell_out_tx);
    drop(bulk_tx);
    // Deterministically await the aborted `writer_task` BEFORE terminating shells so `ctrl_rx`
    // and `shell_out_rx` are guaranteed dropped (preventing any racing `ShellControl::Open` from
    // queuing `Opened` into a still-live channel or leaking an orphaned shell).
    if !writer_finished {
        let _ = writer_task.await;
    }
    if let Some(conn) = quic_conn_teardown {
        conn.close(
            QuicVarInt::from_u32(QUIC_ERR_GRACEFUL_CLOSE),
            b"session closed",
        );
    }
    let _ = shared
        .shell_registry
        .terminate_client_shells(client_id, "Session closed.");
    // Drain all in-flight chunked file transfers:
    // - Non-resumable `.vxd-part-*.tmp` uploads are ALWAYS deleted by `HostPartFileGuard`.
    // - Resumable `.vxd-resume-<32hex>.part` uploads are preserved cleanly on network drop or
    //   host shutdown so reconnecting clients resume from the last verified 256 KiB chunk, while
    //   explicit host kicks, token revocations, and token expiry cancel & delete them immediately!
    let remaining_transfers: Vec<tokio::task::JoinHandle<()>> = {
        let mut map = active_file_transfers.lock().unwrap();
        map.drain()
            .map(|(_, slot)| {
                if explicit_kick_or_revoke {
                    slot.cancel();
                }
                slot.into_task()
            })
            .collect()
    };
    for mut t in remaining_transfers {
        if tokio::time::timeout(Duration::from_secs(2), &mut t)
            .await
            .is_err()
        {
            t.abort();
            let _ = t.await;
        }
    }
    shared.input.release_all();
    // Mark session closed with SeqCst STRICTLY BEFORE `unplug_client` acquires `GamepadManager`'s
    // mutex so any buffered `GamepadDispatchCmd` in `GamepadWorkerHandle` is guaranteed to observe
    // `session_alive == false` and can NEVER re-plug a zombie virtual controller after disconnect.
    session_alive.store(false, Ordering::SeqCst);
    let unplugged_gamepads = tokio::task::spawn_blocking({
        let gm = shared.gamepad_manager.clone();
        move || gm.unplug_client(client_id)
    })
    .await
    .unwrap_or(0);
    if unplugged_gamepads > 0 {
        tracing::info!(
            "Disconnected {unplugged_gamepads} virtual gamepad(s) for closing client {client_id}"
        );
    }
    if let Some(t) = topology_reconcile_task {
        t.abort();
        let _ = t.await;
    }
    let _ = capture_task.await;
    let remaining_secondary: Vec<tokio::task::JoinHandle<()>> = {
        let mut map = secondary_captures.lock().unwrap();
        map.drain()
            .map(|(_, slot)| {
                let _ = slot.stop_tx.send(true);
                slot.task
            })
            .collect()
    };
    for t in remaining_secondary {
        let _ = t.await;
    }
    if let Some(t) = clip_task {
        t.abort();
    }
    if let Some(t) = audio_task {
        t.abort();
    }
    if let Some(t) = telemetry_task {
        t.abort();
    }
    if let Some(t) = remote_update_task {
        t.abort();
    }
    if let Some(t) = display_mode_event_task {
        t.abort();
    }
    if let Some(t) = privacy_curtain_event_task {
        t.abort();
    }
    if let Some(t) = power_policy_event_task {
        t.abort();
    }
    if let Some(t) = annotation_status_event_task {
        t.abort();
    }
    if let Some(t) = support_chat_event_task {
        t.abort();
    }
    if let Some(t) = shell_policy_event_task {
        t.abort();
    }
    if let Some(t) = file_browser_policy_event_task {
        t.abort();
    }
    if let Some(t) = gamepad_status_event_task {
        t.abort();
    }
    if let Ok(mut chat) = shared.support_chat.lock() {
        chat.remove_client_rate_window(client_id);
    }
    shared.connected_clients.lock().unwrap().retain(|c| c.id != client_id);
    // Record & durably flush session termination BEFORE decrementing `active_clients` and
    // signaling `ui_notify` so graceful host shutdown (`wait_for_clients_drain`) never exits
    // early and UI snapshots never observe an empty client list paired with a stale `Live` row.
    let audit_outcome = match (&host_disconnected_kind, &read_err) {
        (Some(HostDisconnectKind::OwnerKicked), _) => SessionAuditOutcome::HostDisconnected,
        (Some(HostDisconnectKind::HostShutdown), _) => SessionAuditOutcome::HostShutdown,
        (Some(HostDisconnectKind::HostPowerSleep), _) => SessionAuditOutcome::HostPowerSleep,
        (Some(HostDisconnectKind::TokenRevoked), _) => SessionAuditOutcome::TokenRevoked,
        (Some(HostDisconnectKind::TokenExpired), _) => SessionAuditOutcome::TokenExpired,
        (None, None) => SessionAuditOutcome::Closed,
        (None, Some(_)) => SessionAuditOutcome::Error,
    };
    shared
        .record_audit_session_end_and_flush(
            audit_session_id,
            session_started_at.elapsed().as_secs(),
            audit_outcome,
        )
        .await;
    let remaining = shared.active_clients.fetch_sub(1, Ordering::SeqCst).saturating_sub(1);
    if remaining == 0 {
        shared.wake_clipboard_watcher();
        // Auto-disable Privacy Curtain & auto-restore any dynamically resized displays when the
        // last authenticated client disconnects (re-checking `active_clients == 0` inside the
        // blocking worker so a fast reconnect never gets its active curtain/display yanked).
        let dc_shared = shared.clone();
        let dm = shared.display_manager.clone();
        let reinit_gen = shared.display_reinit_gen.clone();
        let restored = tokio::task::spawn_blocking(move || {
            if dc_shared.active_clients.load(Ordering::Acquire) > 0 {
                return 0;
            }
            let _ = dc_shared.disable_privacy_curtain_now("Privacy Curtain disabled on disconnect.");
            let _ = dc_shared.clear_annotations_now(Some("Annotations cleared on disconnect.".into()));
            dc_shared.clear_support_chat();
            let count = dm.restore_on_disconnect_or_shutdown(false);
            if count > 0 {
                let updated_mons = enumerate_monitors();
                dc_shared.update_monitors(updated_mons.into_iter().map(|m| m.info).collect());
            }
            count
        })
        .await
        .unwrap_or(0);
        if restored > 0 {
            reinit_gen.fetch_add(1, Ordering::SeqCst);
        }
    }
    shared.ui_notify.notify_waiters();
    match (host_disconnected_kind, read_err) {
        (Some(HostDisconnectKind::OwnerKicked), _) => {
            tracing::info!("Client {peer} disconnected by host owner [active clients: {remaining}]");
        }
        (Some(HostDisconnectKind::HostShutdown), _) => {
            tracing::info!("Client {peer} closed for host shutdown [active clients: {remaining}]");
        }
        (Some(HostDisconnectKind::HostPowerSleep), _) => {
            tracing::info!("Client {peer} closed for host sleep [active clients: {remaining}]");
        }
        (Some(HostDisconnectKind::TokenRevoked), _) => {
            tracing::info!("Client {peer} disconnected (token revoked/rotated) [active clients: {remaining}]");
        }
        (Some(HostDisconnectKind::TokenExpired), _) => {
            tracing::info!("Client {peer} disconnected (guest token expired) [active clients: {remaining}]");
        }
        (None, None) => {
            tracing::info!("Client {peer} closed cleanly [active clients: {remaining}]");
        }
        (None, Some(err)) => {
            tracing::warn!("Client {peer} disconnected: {err} [active clients: {remaining}]");
        }
    }
    Ok(())
}

fn save_incoming_file(dir: &Path, raw_filename: &str, data: &[u8]) -> FileTransferAckPayload {
    let clean = match sanitize_native_filename(raw_filename) {
        Ok(c) => c,
        Err(err) => {
            return FileTransferAckPayload {
                filename: raw_filename.to_string(),
                ok: false,
                saved_path: None,
                error: Some(err),
            };
        }
    };
    if is_reserved_transfer_temp_name(&clean) {
        return FileTransferAckPayload {
            filename: clean,
            ok: false,
            saved_path: None,
            error: Some("Reserved temporary filename prefix is not permitted.".into()),
        };
    }
    let _imp_guard = match ActiveUserImpersonationGuard::enter_for_transfers_dir(dir) {
        Ok(g) => g,
        Err(err) => {
            return FileTransferAckPayload {
                filename: clean,
                ok: false,
                saved_path: None,
                error: Some(err),
            };
        }
    };
    if let Err(err) = validate_dir_chain_no_disallowed_reparse(dir) {
        return FileTransferAckPayload {
            filename: clean,
            ok: false,
            saved_path: None,
            error: Some(err),
        };
    }
    if let Err(err) = fs::create_dir_all(dir) {
        return FileTransferAckPayload {
            filename: clean,
            ok: false,
            saved_path: None,
            error: Some(format!("Failed creating transfers dir: {err}")),
        };
    }
    if let Err(err) = validate_dir_chain_no_disallowed_reparse(dir) {
        return FileTransferAckPayload {
            filename: clean,
            ok: false,
            saved_path: None,
            error: Some(err),
        };
    }
    let canon_dir = match fs::canonicalize(dir) {
        Ok(c) => c,
        Err(err) => {
            return FileTransferAckPayload {
                filename: clean,
                ok: false,
                saved_path: None,
                error: Some(format!("Failed resolving transfers dir: {err}")),
            };
        }
    };
    let target = canon_dir.join(&clean);
    if let Ok(meta) = fs::symlink_metadata(&target)
        && (is_disallowed_reparse_path(&target).unwrap_or(true) || meta.is_dir())
    {
        return FileTransferAckPayload {
            filename: clean,
            ok: false,
            saved_path: None,
            error: Some("Refusing to overwrite symlink, junction, or directory in transfers folder.".into()),
        };
    }
    if target.parent() != Some(canon_dir.as_path()) {
        return FileTransferAckPayload {
            filename: clean,
            ok: false,
            saved_path: None,
            error: Some("Resolved transfer target outside configured transfers directory.".into()),
        };
    }
    let display_target = dir.join(&clean);
    match atomic_write_file(&target, data) {
        Ok(()) => {
            tracing::info!(
                "Saved incoming file ({} bytes) -> {}",
                data.len(),
                display_target.display()
            );
            FileTransferAckPayload {
                filename: clean,
                ok: true,
                saved_path: Some(display_target.to_string_lossy().to_string()),
                error: None,
            }
        }
        Err(err) => FileTransferAckPayload {
            filename: clean,
            ok: false,
            saved_path: None,
            error: Some(format!("Write failed: {err}")),
        },
    }
}

const HOST_PART_FILE_PREFIX: &str = ".vxd-part-";
const HOST_CHUNK_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// Atomically replaces `target` with `part_path` (single Win32 `MoveFileExW` syscall on Windows so
/// an existing destination file never briefly disappears between remove and rename).
fn replace_file_atomically(part_path: &Path, target: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        };
        use windows::core::PCWSTR;

        let src_wide: Vec<u16> = part_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_wide: Vec<u16> = target
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            MoveFileExW(
                PCWSTR(src_wide.as_ptr()),
                PCWSTR(dst_wide.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
            .map_err(|e| std::io::Error::other(format!("MoveFileExW failed: {e}")))
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        fs::rename(part_path, target)
    }
}

/// Recursively sweeps stale `.vxd-part-*.tmp` and `.vxd-resume-*.part` files older than `max_age`
/// under `root` (bounded by `MAX_RELATIVE_PATH_DEPTH` and 256 directories, strictly skipping
/// symlinks and NTFS junctions).
fn cleanup_stale_transfer_files_recursive(root: &Path, max_age: Duration) -> usize {
    use versyxdesk_core::desktop::native_proto::MAX_RELATIVE_PATH_DEPTH;

    if validate_dir_chain_no_disallowed_reparse(root).is_err() || !root.is_dir() {
        return 0;
    }
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    let mut visited: usize = 0;
    let mut removed: usize = 0;
    while let Some((dir, depth)) = stack.pop() {
        if visited >= 256 {
            break;
        }
        visited += 1;
        removed += cleanup_stale_part_files(&dir, HOST_PART_FILE_PREFIX, max_age);
        removed += cleanup_stale_files_with_affix(
            &dir,
            RESUME_PART_FILE_PREFIX,
            RESUME_PART_FILE_SUFFIX,
            max_age,
        );
        if depth >= MAX_RELATIVE_PATH_DEPTH {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if is_disallowed_reparse_path(&p).unwrap_or(true) {
                continue;
            }
            if fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
                stack.push((p, depth + 1));
            }
        }
    }
    removed
}

/// RAII cleanup guard ensuring partial `.vxd-part-*.tmp` and cancelled/errored `.vxd-resume-*.part`
/// staging files on the host are ALWAYS deleted off the async worker thread unless explicitly
/// disarmed (committed or preserved for network-drop resume).
struct HostPartFileGuard {
    path: Option<PathBuf>,
    transfers_dir: PathBuf,
    use_interactive_impersonation: bool,
}

impl HostPartFileGuard {
    fn new(path: PathBuf, transfers_dir: PathBuf, use_interactive_impersonation: bool) -> Self {
        Self {
            path: Some(path),
            transfers_dir,
            use_interactive_impersonation,
        }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for HostPartFileGuard {
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            let dir = self.transfers_dir.clone();
            let interactive = self.use_interactive_impersonation;
            let cleanup = move || {
                // Fail closed if interactive user impersonation fails — NEVER delete files as
                // `NT AUTHORITY\SYSTEM`, and never delete a symlink/junction/disallowed reparse!
                let Ok(_imp) = (if interactive {
                    ActiveUserImpersonationGuard::enter_for_interactive_user()
                } else {
                    ActiveUserImpersonationGuard::enter_for_transfers_dir(&dir)
                }) else {
                    return;
                };
                if !is_disallowed_reparse_path(&p).unwrap_or(true) {
                    let _ = fs::remove_file(p);
                }
            };
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn_blocking(cleanup);
            } else {
                cleanup();
            }
        }
    }
}

/// Ensures `transfer_id` is removed from `active_transfers` whenever a host upload/download task
/// completes, errors, cancels, or is aborted.
struct ActiveTransferSlotGuard {
    transfers: Arc<Mutex<HashMap<u64, ActiveHostTransfer>>>,
    transfer_id: u64,
}

impl Drop for ActiveTransferSlotGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.transfers.lock() {
            map.remove(&self.transfer_id);
        }
    }
}

enum ActiveHostTransfer {
    Upload {
        chunk_tx: mpsc::Sender<FileChunkPayload>,
        cancel_tx: watch::Sender<bool>,
        cancelling: AtomicBool,
        resume_key: Option<String>,
        task: tokio::task::JoinHandle<()>,
    },
    Download {
        cancel_tx: watch::Sender<bool>,
        cancelling: AtomicBool,
        task: tokio::task::JoinHandle<()>,
    },
}

impl ActiveHostTransfer {
    fn matches_resume_key(&self, key: &str) -> bool {
        match self {
            Self::Upload {
                resume_key: Some(rk),
                ..
            } => rk == key,
            _ => false,
        }
    }

    fn is_finished(&self) -> bool {
        match self {
            Self::Upload { task, .. } | Self::Download { task, .. } => task.is_finished(),
        }
    }

    fn is_cancelling(&self) -> bool {
        match self {
            Self::Upload { cancelling, .. } | Self::Download { cancelling, .. } => {
                cancelling.load(Ordering::Acquire)
            }
        }
    }

    fn cancel(&self) {
        match self {
            Self::Upload {
                cancel_tx,
                cancelling,
                ..
            }
            | Self::Download {
                cancel_tx,
                cancelling,
                ..
            } => {
                cancelling.store(true, Ordering::Release);
                let _ = cancel_tx.send(true);
            }
        }
    }

    fn into_task(self) -> tokio::task::JoinHandle<()> {
        match self {
            Self::Upload { task, .. } | Self::Download { task, .. } => task,
        }
    }
}

async fn send_ctrl_or_shutdown(
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &mut watch::Receiver<bool>,
    msg: NativeMessage,
) -> bool {
    if *shutdown_rx.borrow() {
        return false;
    }
    tokio::select! {
        biased;
        _ = shutdown_rx.changed() => false,
        res = ctrl_tx.send(msg) => res.is_ok(),
    }
}

fn spawn_transfer_event_reply(
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
    ev: FileTransferEventPayload,
) {
    let tx = ctrl_tx.clone();
    let mut sh = shutdown_rx.clone();
    tokio::spawn(async move {
        let _ = send_ctrl_or_shutdown(&tx, &mut sh, NativeMessage::FileTransferEvent(ev)).await;
    });
}

/// Lists regular non-symlink files directly inside `dir` (non-recursive, capped at
/// [`MAX_REMOTE_FILE_LIST_ENTRIES`], sorted newest-first, skipping hidden `.vxd-part-*` temp files).
/// Rejects symlinks and NTFS junctions anywhere along `dir` while permitting OneDrive Cloud Files.
fn list_host_transfer_files(dir: &Path) -> Result<Vec<RemoteFileEntry>, String> {
    let _imp_guard = ActiveUserImpersonationGuard::enter_for_transfers_dir(dir)?;
    validate_dir_chain_no_disallowed_reparse(dir)?;
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let canon_dir =
        fs::canonicalize(dir).map_err(|e| format!("Failed resolving transfers directory: {e}"))?;
    let entries = fs::read_dir(&canon_dir)
        .map_err(|e| format!("Failed reading transfers directory: {e}"))?;
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if is_disallowed_reparse_path(&path).unwrap_or(true) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let raw_name = entry.file_name().to_string_lossy().to_string();
        if is_reserved_transfer_temp_name(&raw_name) {
            continue;
        }
        let Ok(clean_name) = sanitize_native_filename(&raw_name) else {
            continue;
        };
        if clean_name != raw_name || meta.len() > MAX_CHUNKED_FILE_BYTES {
            continue;
        }
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
            .unwrap_or(0);
        out.push(RemoteFileEntry {
            name: clean_name,
            size: meta.len(),
            modified_ms,
        });
    }
    out.sort_by(|a, b| {
        b.modified_ms
            .cmp(&a.modified_ms)
            .then_with(|| a.name.cmp(&b.name))
    });
    out.truncate(MAX_REMOTE_FILE_LIST_ENTRIES);
    Ok(out)
}

/// Opens `candidate` on Windows with `FILE_FLAG_OPEN_REPARSE_POINT` first so a symlink/junction
/// swapped in right before open is NEVER traversed by the kernel; if the file is an allowed
/// OneDrive/Cloud Files placeholder reparse point, reopens normally for hydration.
#[cfg(target_os = "windows")]
fn open_regular_file_reparse_safe(candidate: &Path) -> Result<fs::File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT};

    let probed = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(candidate)
        .map_err(|e| format!("Failed opening file for download: {e}"))?;
    let meta = probed
        .metadata()
        .map_err(|e| format!("Failed reading file metadata: {e}"))?;
    use std::os::windows::fs::MetadataExt;
    let is_reparse = (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0;
    if !is_reparse {
        return Ok(probed);
    }
    drop(probed);
    // Reparse point detected: allow ONLY benign Cloud Files placeholders (e.g. OneDrive),
    // rejecting symlinks/junctions before re-opening without `FILE_FLAG_OPEN_REPARSE_POINT`.
    if is_disallowed_reparse_path(candidate).unwrap_or(true) {
        return Err("Refusing to read symlink, junction, or disallowed reparse point.".into());
    }
    fs::File::open(candidate).map_err(|e| format!("Failed opening file for download: {e}"))
}

#[cfg(not(target_os = "windows"))]
fn open_regular_file_reparse_safe(candidate: &Path) -> Result<fs::File, String> {
    fs::File::open(candidate).map_err(|e| format!("Failed opening file for download: {e}"))
}

#[cfg(target_os = "windows")]
fn open_regular_file_reparse_safe_rw_exclusive(candidate: &Path) -> Result<fs::File, String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    };

    let probed = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(candidate)
        .map_err(|e| format!("Failed opening resumable partial file: {e}"))?;
    let meta = probed
        .metadata()
        .map_err(|e| format!("Failed reading partial file metadata: {e}"))?;
    let is_reparse = (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0;
    if !is_reparse {
        return Ok(probed);
    }
    drop(probed);
    if is_disallowed_reparse_path(candidate).unwrap_or(true) {
        return Err("Refusing to resume over symlink, junction, or disallowed reparse point.".into());
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(candidate)
        .map_err(|e| format!("Failed opening resumable partial file: {e}"))
}

#[cfg(not(target_os = "windows"))]
fn open_regular_file_reparse_safe_rw_exclusive(candidate: &Path) -> Result<fs::File, String> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(candidate)
        .map_err(|e| format!("Failed opening resumable partial file: {e}"))
}

#[cfg(target_os = "windows")]
fn create_staging_file_exclusive(path: &Path) -> std::io::Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(path)
}

#[cfg(not(target_os = "windows"))]
fn create_staging_file_exclusive(path: &Path) -> std::io::Result<fs::File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

fn canonical_path_is_under_base(child: &Path, base: &Path) -> bool {
    let base_s = base
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase();
    let child_s = child
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase();
    if base_s.is_empty() {
        return false;
    }
    child_s == base_s
        || (child_s.starts_with(&base_s) && child_s.as_bytes().get(base_s.len()) == Some(&b'\\'))
}

struct OpenedHostDownload {
    file: fs::File,
    total_bytes: u64,
    display_source: PathBuf,
    resume_offset: u64,
    resume_prefix_sha256: Option<String>,
    hasher: IncrementalSha256,
    resume_negotiated: bool,
}

#[allow(clippy::too_many_arguments)]
fn open_host_transfer_file_for_download_v2(
    base_dir: &Path,
    use_interactive_impersonation: bool,
    clean_name: &str,
    relative_path: Option<&str>,
    req_resume_offset: Option<u64>,
    req_resume_prefix_sha256: Option<&str>,
    allow_files: &AtomicBool,
    allow_file_browser: &AtomicBool,
    cancel_rx: &watch::Receiver<bool>,
    shutdown_rx: &watch::Receiver<bool>,
) -> Result<OpenedHostDownload, String> {
    let _imp_guard = if use_interactive_impersonation {
        ActiveUserImpersonationGuard::enter_for_interactive_user()?
    } else {
        ActiveUserImpersonationGuard::enter_for_transfers_dir(base_dir)?
    };
    validate_dir_chain_no_disallowed_reparse(base_dir)?;
    let canon_base = fs::canonicalize(base_dir)
        .map_err(|_| "Source directory does not exist on the remote host.".to_string())?;

    let (candidate, display_source) = if let Some(rel) = relative_path {
        let segs = sanitize_native_relative_path(rel)?;
        let mut cur_canon = canon_base.clone();
        let mut cur_raw = base_dir.to_path_buf();
        for (idx, seg) in segs.iter().enumerate() {
            if is_reserved_transfer_temp_name(seg) {
                return Err("Cannot download an in-progress temporary transfer file.".into());
            }
            cur_canon.push(seg);
            cur_raw.push(seg);
            if idx + 1 < segs.len() && is_disallowed_reparse_path(&cur_raw).unwrap_or(true) {
                return Err(
                    "Refusing to traverse symlink, junction, or disallowed reparse point.".into(),
                );
            }
        }
        (cur_canon, cur_raw)
    } else {
        if is_reserved_transfer_temp_name(clean_name) {
            return Err("Cannot download an in-progress temporary transfer file.".into());
        }
        (canon_base.join(clean_name), base_dir.join(clean_name))
    };

    if is_disallowed_reparse_path(&candidate)
        .map_err(|_| format!("File '{clean_name}' was not found on the remote host."))?
    {
        return Err("Refusing to read symlink, junction, or disallowed reparse point.".into());
    }
    let mut file = open_regular_file_reparse_safe(&candidate)?;
    let final_path = validate_opened_regular_file_under_base_dir(&file, &canon_base)?;
    #[cfg(target_os = "windows")]
    {
        // Re-check resolved canonical/handle-normalized components after open to defeat NTFS
        // 8.3 short-name aliases of `.vxd-part-*` / `.vxd-resume-*` staging files (using a
        // case-insensitive prefix strip on Windows paths).
        let final_str = final_path.to_string_lossy();
        let base_str = canon_base.to_string_lossy();
        let base_trimmed = base_str.trim_end_matches('\\');
        let final_lower = final_str.to_ascii_lowercase();
        let base_prefix = format!("{}\\", base_trimmed.to_ascii_lowercase());
        let has_reserved = if final_lower.starts_with(&base_prefix) {
            let rel_tail = &final_lower[base_prefix.len()..];
            rel_tail
                .split('\\')
                .any(is_reserved_transfer_temp_name)
        } else {
            final_path
                .file_name()
                .is_some_and(|n| is_reserved_transfer_temp_name(&n.to_string_lossy()))
        };
        if has_reserved {
            return Err("Cannot download an in-progress temporary transfer file.".into());
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = final_path;
    let file_meta = file
        .metadata()
        .map_err(|e| format!("Failed reading file metadata: {e}"))?;
    let total_bytes = file_meta.len();
    if total_bytes > MAX_CHUNKED_FILE_BYTES {
        return Err(format!(
            "File exceeds maximum chunked transfer size of {} MiB.",
            MAX_CHUNKED_FILE_BYTES / (1024 * 1024)
        ));
    }

    let mut hasher = IncrementalSha256::new();
    let mut resume_offset = 0u64;
    let mut resume_prefix_sha256 = None;
    let resume_negotiated = req_resume_offset.is_some();

    if let (Some(req_off), Some(client_sha)) = (req_resume_offset, req_resume_prefix_sha256)
        && req_off > 0
        && req_off <= total_bytes
        && align_resume_offset(req_off) == req_off
    {
        use std::io::{Read, Seek, SeekFrom};
        let mut remaining = req_off;
        let mut buf = vec![0u8; 64 * 1024];
        let mut prefix_ok = true;
        while remaining > 0 {
            if !allow_files.load(Ordering::Acquire) {
                return Err("File transfers were disabled by the host.".into());
            }
            if use_interactive_impersonation && !allow_file_browser.load(Ordering::Acquire) {
                return Err("Remote File Browser was disabled by the host.".into());
            }
            if *cancel_rx.borrow() {
                return Err("Transfer cancelled.".into());
            }
            if *shutdown_rx.borrow() {
                return Err("Session closed.".into());
            }
            let to_read = remaining.min(buf.len() as u64) as usize;
            match file.read(&mut buf[..to_read]) {
                Ok(0) => {
                    prefix_ok = false;
                    break;
                }
                Ok(n) => {
                    hasher.update(&buf[..n]);
                    remaining -= n as u64;
                }
                Err(e) => return Err(format!("Failed reading file prefix for resume: {e}")),
            }
        }
        if prefix_ok {
            let host_prefix_sha = hasher.clone_finalize_hex();
            if constant_time_hex_eq(client_sha, &host_prefix_sha) {
                resume_offset = req_off;
                resume_prefix_sha256 = Some(host_prefix_sha);
            } else {
                // File changed on disk while disconnected: rewind cleanly to byte 0.
                file.seek(SeekFrom::Start(0))
                    .map_err(|e| format!("Failed rewinding source file: {e}"))?;
                hasher = IncrementalSha256::new();
            }
        } else {
            file.seek(SeekFrom::Start(0))
                .map_err(|e| format!("Failed rewinding source file: {e}"))?;
            hasher = IncrementalSha256::new();
        }
    }

    Ok(OpenedHostDownload {
        file,
        total_bytes,
        display_source,
        resume_offset,
        resume_prefix_sha256,
        hasher,
        resume_negotiated,
    })
}

/// Opens a regular non-symlink file strictly inside `dir` for Host -> Client download, enforcing:
/// 1. Active console user impersonation when running as `SYSTEM`.
/// 2. Zero symlinks or NTFS junctions anywhere along `dir` (permitting OneDrive Cloud Files).
/// 3. Handle-level validation (`FileAttributeTagInfo` + `GetFinalPathNameByHandleW`) AFTER opening
///    so no symlink-swap TOCTOU window exists between inspection and open.
#[cfg(test)]
fn open_host_transfer_file_for_download(
    dir: &Path,
    clean_name: &str,
) -> Result<(fs::File, u64, PathBuf), String> {
    let allow = AtomicBool::new(true);
    let allow_fb = AtomicBool::new(true);
    let (_c_tx, c_rx) = watch::channel(false);
    let (_sh_tx, sh_rx) = watch::channel(false);
    let opened = open_host_transfer_file_for_download_v2(
        dir, false, clean_name, None, None, None, &allow, &allow_fb, &c_rx, &sh_rx,
    )?;
    Ok((opened.file, opened.total_bytes, opened.display_source))
}

struct StagedHostUpload {
    file: fs::File,
    part_path: PathBuf,
    target_path: PathBuf,
    raw_parent: PathBuf,
    canon_parent: PathBuf,
    display_target: PathBuf,
    resume_offset: u64,
    resume_prefix_sha256: Option<String>,
    hasher: IncrementalSha256,
    is_resumable: bool,
}

#[allow(clippy::too_many_arguments)]
fn prepare_host_upload_staging_v2(
    base_dir: &Path,
    use_interactive_impersonation: bool,
    clean_name: &str,
    relative_path: Option<&str>,
    transfer_id: u64,
    total_bytes: u64,
    resume_key: Option<&str>,
    force_fresh: bool,
    allow_files: &AtomicBool,
    allow_file_browser: &AtomicBool,
    cancel_rx: &watch::Receiver<bool>,
    shutdown_rx: &watch::Receiver<bool>,
) -> Result<StagedHostUpload, String> {
    let _imp_guard = if use_interactive_impersonation {
        ActiveUserImpersonationGuard::enter_for_interactive_user()?
    } else {
        ActiveUserImpersonationGuard::enter_for_transfers_dir(base_dir)?
    };
    validate_dir_chain_no_disallowed_reparse(base_dir)?;
    if use_interactive_impersonation {
        if !fs::symlink_metadata(base_dir).is_ok_and(|m| m.is_dir()) {
            return Err("Target remote directory does not exist on the host.".into());
        }
    } else {
        fs::create_dir_all(base_dir).map_err(|e| format!("Failed creating transfers dir: {e}"))?;
        validate_dir_chain_no_disallowed_reparse(base_dir)?;
    }
    let canon_base =
        fs::canonicalize(base_dir).map_err(|e| format!("Failed resolving target directory: {e}"))?;

    let (raw_parent, canon_parent, leaf_name) = if let Some(rel) = relative_path {
        let segs = sanitize_native_relative_path(rel)?;
        let (leaf, parent_segs) = segs
            .split_last()
            .ok_or_else(|| "Relative upload path cannot be empty.".to_string())?;
        for seg in &segs {
            if is_reserved_transfer_temp_name(seg) {
                return Err("Reserved temporary filename prefix is not permitted.".into());
            }
        }
        let mut cur_raw = base_dir.to_path_buf();
        for seg in parent_segs {
            cur_raw.push(seg);
            if let Ok(meta) = fs::symlink_metadata(&cur_raw) {
                if is_disallowed_reparse_path(&cur_raw).unwrap_or(true) || !meta.is_dir() {
                    return Err(
                        "Refusing to create or traverse symlink, junction, or non-directory parent."
                            .into(),
                    );
                }
            } else {
                match fs::create_dir(&cur_raw) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        // Concurrent recursive upload worker created this parent folder simultaneously;
                        // verify it is a genuine non-reparse directory before continuing.
                        let meta = fs::symlink_metadata(&cur_raw)
                            .map_err(|me| format!("Failed verifying subfolder '{seg}': {me}"))?;
                        if is_disallowed_reparse_path(&cur_raw).unwrap_or(true) || !meta.is_dir() {
                            return Err(
                                "Refusing to traverse symlink, junction, or non-directory parent."
                                    .into(),
                            );
                        }
                    }
                    Err(e) => return Err(format!("Failed creating subfolder '{seg}': {e}")),
                }
            }
        }
        validate_dir_chain_no_disallowed_reparse(&cur_raw)?;
        let c_parent = fs::canonicalize(&cur_raw)
            .map_err(|e| format!("Failed resolving upload subfolder: {e}"))?;
        if !canonical_path_is_under_base(&c_parent, &canon_base) {
            return Err("Resolved upload subfolder escapes target base directory.".into());
        }
        (cur_raw, c_parent, leaf.clone())
    } else {
        if is_reserved_transfer_temp_name(clean_name) {
            return Err("Reserved temporary filename prefix is not permitted.".into());
        }
        (
            base_dir.to_path_buf(),
            canon_base.clone(),
            clean_name.to_string(),
        )
    };

    let target_path = canon_parent.join(&leaf_name);
    if let Ok(meta) = fs::symlink_metadata(&target_path)
        && (is_disallowed_reparse_path(&target_path).unwrap_or(true) || meta.is_dir())
    {
        return Err("Refusing to overwrite symlink, junction, or directory.".into());
    }
    if target_path.parent() != Some(canon_parent.as_path()) {
        return Err("Resolved upload target escapes configured destination directory.".into());
    }
    let display_target = raw_parent.join(&leaf_name);

    if let Some(rk) = resume_key
        && total_bytes > 0
    {
        let part_path = canon_parent.join(resume_part_filename(rk)?);
        if force_fresh && let Ok(meta) = fs::symlink_metadata(&part_path) {
            if is_disallowed_reparse_path(&part_path).unwrap_or(true) || meta.is_dir() {
                return Err("Refusing to replace symlink, junction, or directory partial.".into());
            }
            // Fail closed if the stale partial cannot be removed so `force_fresh` never silently
            // resumes a corrupted or mismatched `.part` file.
            if let Err(e) = fs::remove_file(&part_path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(format!(
                    "Failed removing stale partial file for fresh upload: {e}"
                ));
            }
        }

        if !force_fresh && let Ok(meta) = fs::symlink_metadata(&part_path) {
            if is_disallowed_reparse_path(&part_path).unwrap_or(true) || meta.is_dir() {
                return Err("Refusing to resume over symlink, junction, or directory.".into());
            }
            let mut std_file = open_regular_file_reparse_safe_rw_exclusive(&part_path)?;
            let final_path = validate_opened_regular_file_in_dir(&std_file, &canon_parent)?;
            #[cfg(target_os = "windows")]
            {
                let expected_name = part_path
                    .file_name()
                    .ok_or_else(|| "Invalid partial filename.".to_string())?;
                let actual_name = final_path
                    .file_name()
                    .ok_or_else(|| "Failed resolving opened partial filename.".to_string())?;
                if !actual_name
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&expected_name.to_string_lossy())
                {
                    return Err(
                        "Opened partial file path does not match expected staging file.".into(),
                    );
                }
            }
            #[cfg(not(target_os = "windows"))]
            let _ = final_path;
            let raw_len = std_file
                .metadata()
                .map_err(|e| format!("Failed reading partial file length: {e}"))?
                .len();
            let aligned = align_resume_offset(raw_len.min(total_bytes));
            if raw_len != aligned {
                std_file
                    .set_len(aligned)
                    .map_err(|e| format!("Failed truncating partial file to chunk boundary: {e}"))?;
            }
            use std::io::{Read, Seek, SeekFrom};
            std_file
                .seek(SeekFrom::Start(0))
                .map_err(|e| format!("Failed seeking partial file: {e}"))?;
            let mut hasher = IncrementalSha256::new();
            let mut remaining = aligned;
            let mut buf = vec![0u8; 64 * 1024];
            while remaining > 0 {
                if !allow_files.load(Ordering::Acquire) {
                    return Err("File transfers were disabled by the host.".into());
                }
                if use_interactive_impersonation && !allow_file_browser.load(Ordering::Acquire) {
                    return Err("Remote File Browser was disabled by the host.".into());
                }
                if *cancel_rx.borrow() {
                    // Explicit cancel during prefix verification: drop exclusive handle and remove
                    // `.vxd-resume-*.part` under active impersonation so no stale partial remains.
                    drop(std_file);
                    if !is_disallowed_reparse_path(&part_path).unwrap_or(true) {
                        let _ = fs::remove_file(&part_path);
                    }
                    return Err("Transfer cancelled.".into());
                }
                if *shutdown_rx.borrow() {
                    return Err("Session closed.".into());
                }
                let to_read = remaining.min(buf.len() as u64) as usize;
                let n = std_file
                    .read(&mut buf[..to_read])
                    .map_err(|e| format!("Failed hashing resumable partial file: {e}"))?;
                if n == 0 {
                    return Err("Resumable partial file shrank during prefix verification.".into());
                }
                hasher.update(&buf[..n]);
                remaining -= n as u64;
            }
            let prefix_sha = if aligned > 0 {
                Some(hasher.clone_finalize_hex())
            } else {
                None
            };
            std_file
                .seek(SeekFrom::Start(aligned))
                .map_err(|e| format!("Failed seeking partial file to resume offset: {e}"))?;
            return Ok(StagedHostUpload {
                file: std_file,
                part_path,
                target_path,
                raw_parent,
                canon_parent,
                display_target,
                resume_offset: aligned,
                resume_prefix_sha256: prefix_sha,
                hasher,
                is_resumable: true,
            });
        }

        let std_file = create_staging_file_exclusive(&part_path)
            .map_err(|e| format!("Failed creating resumable upload staging file: {e}"))?;
        return Ok(StagedHostUpload {
            file: std_file,
            part_path,
            target_path,
            raw_parent,
            canon_parent,
            display_target,
            resume_offset: 0,
            resume_prefix_sha256: None,
            hasher: IncrementalSha256::new(),
            is_resumable: true,
        });
    }

    let mut rand_bytes = [0u8; 6];
    rand::rng().fill_bytes(&mut rand_bytes);
    let rand_hex: String = rand_bytes.iter().map(|b| format!("{b:02x}")).collect();
    let part_path = canon_parent.join(format!(
        "{HOST_PART_FILE_PREFIX}{}-{transfer_id}-{rand_hex}.tmp",
        std::process::id()
    ));
    let std_file = create_staging_file_exclusive(&part_path)
        .map_err(|e| format!("Failed creating temporary upload staging file: {e}"))?;
    Ok(StagedHostUpload {
        file: std_file,
        part_path,
        target_path,
        raw_parent,
        canon_parent,
        display_target,
        resume_offset: 0,
        resume_prefix_sha256: None,
        hasher: IncrementalSha256::new(),
        is_resumable: false,
    })
}

#[cfg(test)]
fn prepare_host_upload_staging(
    dir: &Path,
    clean_name: &str,
    transfer_id: u64,
) -> Result<(fs::File, PathBuf, PathBuf, PathBuf, PathBuf), String> {
    let allow = AtomicBool::new(true);
    let allow_fb = AtomicBool::new(true);
    let (_c_tx, c_rx) = watch::channel(false);
    let (_sh_tx, sh_rx) = watch::channel(false);
    let staged = prepare_host_upload_staging_v2(
        dir, false, clean_name, None, transfer_id, 0, None, false, &allow, &allow_fb, &c_rx,
        &sh_rx,
    )?;
    Ok((
        staged.file,
        staged.part_path,
        staged.target_path,
        staged.canon_parent,
        staged.display_target,
    ))
}

fn dispatch_client_file_list_request(
    req: FileListRequestPayload,
    client_capable: bool,
    shared: &Arc<SharedHostState>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    list_sem: &Arc<Semaphore>,
    shutdown_rx: &watch::Receiver<bool>,
) {
    if !client_capable {
        return;
    }
    if !shared.allow_files.load(Ordering::Acquire) {
        let tx = ctrl_tx.clone();
        let mut sh = shutdown_rx.clone();
        tokio::spawn(async move {
            let _ = send_ctrl_or_shutdown(
                &tx,
                &mut sh,
                NativeMessage::FileListResponse(FileListResponsePayload {
                    request_id: req.request_id,
                    ok: false,
                    files: Vec::new(),
                    transfers_dir: None,
                    error: Some("File transfers are disabled by the host.".into()),
                }),
            )
            .await;
        });
        return;
    }
    let Ok(permit) = list_sem.clone().try_acquire_owned() else {
        let tx = ctrl_tx.clone();
        let mut sh = shutdown_rx.clone();
        tokio::spawn(async move {
            let _ = send_ctrl_or_shutdown(
                &tx,
                &mut sh,
                NativeMessage::FileListResponse(FileListResponsePayload {
                    request_id: req.request_id,
                    ok: false,
                    files: Vec::new(),
                    transfers_dir: None,
                    error: Some("Another remote file list request is already in progress.".into()),
                }),
            )
            .await;
        });
        return;
    };
    let shared_ref = shared.clone();
    let tx = ctrl_tx.clone();
    let mut sh = shutdown_rx.clone();
    tokio::spawn(async move {
        let _permit = permit;
        let dir_shared = shared_ref.clone();
        let listed = tokio::task::spawn_blocking(move || {
            let dir = dir_shared.current_transfers_dir();
            let dir_display = dir.to_string_lossy().to_string();
            list_host_transfer_files(&dir).map(|files| (files, dir_display))
        })
        .await
        .map_err(|e| format!("File list worker failed: {e}"))
        .and_then(|r| r);
        let resp = if !shared_ref.allow_files.load(Ordering::Acquire) {
            FileListResponsePayload {
                request_id: req.request_id,
                ok: false,
                files: Vec::new(),
                transfers_dir: None,
                error: Some("File transfers are disabled by the host.".into()),
            }
        } else {
            match listed {
                Ok((files, dir_display)) => FileListResponsePayload {
                    request_id: req.request_id,
                    ok: true,
                    files,
                    transfers_dir: Some(dir_display),
                    error: None,
                },
                Err(err) => FileListResponsePayload {
                    request_id: req.request_id,
                    ok: false,
                    files: Vec::new(),
                    transfers_dir: None,
                    error: Some(err),
                },
            }
        };
        let _ = send_ctrl_or_shutdown(&tx, &mut sh, NativeMessage::FileListResponse(resp)).await;
    });
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn dispatch_client_file_transfer_begin(
    raw_req: FileTransferBeginPayload,
    client_capable: bool,
    shared: &Arc<SharedHostState>,
    audit_session_id: Option<u64>,
    active_transfers: &Arc<Mutex<HashMap<u64, ActiveHostTransfer>>>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    bulk_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
) {
    dispatch_client_file_transfer_begin_scoped(
        raw_req,
        client_capable,
        true,
        shared,
        audit_session_id,
        active_transfers,
        ctrl_tx,
        bulk_tx,
        shutdown_rx,
    );
}

#[allow(clippy::too_many_arguments)]
fn dispatch_client_file_transfer_begin_scoped(
    raw_req: FileTransferBeginPayload,
    client_capable: bool,
    scope_allow_file_browser: bool,
    shared: &Arc<SharedHostState>,
    audit_session_id: Option<u64>,
    active_transfers: &Arc<Mutex<HashMap<u64, ActiveHostTransfer>>>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    bulk_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
) {
    if !client_capable {
        return;
    }
    let raw_id = raw_req.transfer_id;
    let raw_dir = raw_req.direction;
    let raw_name = raw_req.filename.clone();
    let req = match raw_req.validated() {
        Ok(v) => v,
        Err(err) => {
            spawn_transfer_event_reply(
                ctrl_tx,
                shutdown_rx,
                FileTransferEventPayload {
                    transfer_id: raw_id,
                    direction: raw_dir,
                    phase: FileTransferPhase::Failed,
                    filename: raw_name,
                    bytes_transferred: 0,
                    total_bytes: 0,
                    sha256: None,
                    saved_path: None,
                    error: Some(err),
                    resume_offset: None,
                    resume_prefix_sha256: None,
                },
            );
            return;
        }
    };
    if !shared.allow_files.load(Ordering::Acquire) {
        spawn_transfer_event_reply(
            ctrl_tx,
            shutdown_rx,
            FileTransferEventPayload {
                transfer_id: req.transfer_id,
                direction: req.direction,
                phase: FileTransferPhase::Failed,
                filename: req.filename,
                bytes_transferred: 0,
                total_bytes: req.total_bytes,
                sha256: None,
                saved_path: None,
                error: Some("File transfers are disabled by the host.".into()),
                resume_offset: None,
                resume_prefix_sha256: None,
            },
        );
        return;
    }
    if req.remote_dir.is_some()
        && (!scope_allow_file_browser || !shared.allow_file_browser.load(Ordering::Acquire))
    {
        spawn_transfer_event_reply(
            ctrl_tx,
            shutdown_rx,
            FileTransferEventPayload {
                transfer_id: req.transfer_id,
                direction: req.direction,
                phase: FileTransferPhase::Failed,
                filename: req.filename,
                bytes_transferred: 0,
                total_bytes: req.total_bytes,
                sha256: None,
                saved_path: None,
                error: Some(if !scope_allow_file_browser {
                    "Transfers outside VersyxDesk Transfers are only permitted for Owner tokens."
                        .into()
                } else {
                    "Remote File Browser is disabled on the host. Enable it in Host Card Settings."
                        .into()
                }),
                resume_offset: None,
                resume_prefix_sha256: None,
            },
        );
        return;
    }

    {
        let mut map = active_transfers.lock().unwrap();
        map.retain(|_, slot| !slot.is_finished());
        if map.contains_key(&req.transfer_id) {
            spawn_transfer_event_reply(
                ctrl_tx,
                shutdown_rx,
                FileTransferEventPayload {
                    transfer_id: req.transfer_id,
                    direction: req.direction,
                    phase: FileTransferPhase::Failed,
                    filename: req.filename,
                    bytes_transferred: 0,
                    total_bytes: req.total_bytes,
                    sha256: None,
                    saved_path: None,
                    error: Some("Transfer ID is already active.".into()),
                    resume_offset: None,
                    resume_prefix_sha256: None,
                },
            );
            return;
        }
        if req.direction == FileTransferDirection::Upload
            && let Some(ref rk) = req.resume_key
            && map.values().any(|slot| !slot.is_cancelling() && slot.matches_resume_key(rk))
        {
            spawn_transfer_event_reply(
                ctrl_tx,
                shutdown_rx,
                FileTransferEventPayload {
                    transfer_id: req.transfer_id,
                    direction: req.direction,
                    phase: FileTransferPhase::Failed,
                    filename: req.filename,
                    bytes_transferred: 0,
                    total_bytes: req.total_bytes,
                    sha256: None,
                    saved_path: None,
                    error: Some("Another upload with the same resume key is already active.".into()),
                    resume_offset: None,
                    resume_prefix_sha256: None,
                },
            );
            return;
        }
        let active_count = map.values().filter(|slot| !slot.is_cancelling()).count();
        if active_count >= MAX_CONCURRENT_FILE_TRANSFERS {
            spawn_transfer_event_reply(
                ctrl_tx,
                shutdown_rx,
                FileTransferEventPayload {
                    transfer_id: req.transfer_id,
                    direction: req.direction,
                    phase: FileTransferPhase::Failed,
                    filename: req.filename,
                    bytes_transferred: 0,
                    total_bytes: req.total_bytes,
                    sha256: None,
                    saved_path: None,
                    error: Some(format!(
                        "Maximum of {MAX_CONCURRENT_FILE_TRANSFERS} concurrent file transfers reached."
                    )),
                    resume_offset: None,
                    resume_prefix_sha256: None,
                },
            );
            return;
        }
    }

    match req.direction {
        FileTransferDirection::Upload => {
            start_host_chunked_upload(
                req,
                shared,
                audit_session_id,
                active_transfers,
                ctrl_tx,
                shutdown_rx,
            );
        }
        FileTransferDirection::Download => {
            start_host_chunked_download(
                req,
                shared,
                audit_session_id,
                active_transfers,
                ctrl_tx,
                bulk_tx,
                shutdown_rx,
            );
        }
    }
}

fn start_host_chunked_upload(
    req: FileTransferBeginPayload,
    shared: &Arc<SharedHostState>,
    audit_session_id: Option<u64>,
    active_transfers: &Arc<Mutex<HashMap<u64, ActiveHostTransfer>>>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
) {
    // Deeper bounded buffer (8 x 256 KiB = 2 MiB) so brief NTFS flushes / Defender scans never
    // backpressure inbound mouse/keyboard/keepalive frames on `reader_task`.
    let (chunk_tx, mut chunk_rx) = mpsc::channel::<FileChunkPayload>(8);
    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    let (ready_tx, ready_rx) = oneshot::channel::<()>();
    let transfer_id = req.transfer_id;
    let filename = req.filename.clone();
    let relative_path = req.relative_path.clone();
    let remote_dir = req.remote_dir.clone();
    let use_remote_dir = remote_dir.is_some();
    let resume_key = req.resume_key.clone();
    let force_fresh = req.resume_offset == Some(0);
    let total_bytes = req.total_bytes;
    let expected_sha = req.sha256.clone();
    let shared_ref = shared.clone();
    let tx = ctrl_tx.clone();
    let mut sh = shutdown_rx.clone();
    let transfers_ref = active_transfers.clone();
    let slot_resume_key = resume_key.clone();

    let task = tokio::spawn(async move {
        if ready_rx.await.is_err() {
            return;
        }
        let _slot_guard = ActiveTransferSlotGuard {
            transfers: transfers_ref,
            transfer_id,
        };

        // Resolve destination base dir & open staged `.vxd-part-*.tmp` or `.vxd-resume-*.part`
        // file inside `spawn_blocking` so `reader_task` never blocks on Win32/NTFS I/O!
        let prep_shared = shared_ref.clone();
        let prep_name = filename.clone();
        let prep_rel = relative_path.clone();
        let prep_remote_dir = remote_dir.clone();
        let prep_resume_key = resume_key.clone();
        let prep_cancel = cancel_rx.clone();
        let prep_sh = sh.clone();
        let staged = tokio::task::spawn_blocking(move || {
            let base_dir = match prep_remote_dir {
                Some(rd) => PathBuf::from(rd),
                None => prep_shared.current_transfers_dir(),
            };
            prepare_host_upload_staging_v2(
                &base_dir,
                use_remote_dir,
                &prep_name,
                prep_rel.as_deref(),
                transfer_id,
                total_bytes,
                prep_resume_key.as_deref(),
                force_fresh,
                &prep_shared.allow_files,
                &prep_shared.allow_file_browser,
                &prep_cancel,
                &prep_sh,
            )
            .map(|s| (s, base_dir))
        })
        .await
        .map_err(|e| format!("Upload staging worker failed: {e}"))
        .and_then(|r| r);

        let (staged, raw_base_dir) = match staged {
            Ok(v) => v,
            Err(err) => {
                let phase = if *cancel_rx.borrow() {
                    FileTransferPhase::Cancelled
                } else {
                    FileTransferPhase::Failed
                };
                let _ = send_ctrl_or_shutdown(
                    &tx,
                    &mut sh,
                    NativeMessage::FileTransferEvent(FileTransferEventPayload {
                        transfer_id,
                        direction: FileTransferDirection::Upload,
                        phase,
                        filename,
                        bytes_transferred: 0,
                        total_bytes,
                        sha256: None,
                        saved_path: None,
                        error: Some(err),
                        resume_offset: None,
                        resume_prefix_sha256: None,
                    }),
                )
                .await;
                return;
            }
        };

        let StagedHostUpload {
            file: std_file,
            part_path,
            target_path,
            raw_parent,
            canon_parent,
            display_target,
            resume_offset,
            resume_prefix_sha256,
            mut hasher,
            is_resumable,
        } = staged;

        let mut part_guard =
            HostPartFileGuard::new(part_path.clone(), raw_base_dir.clone(), use_remote_dir);
        let mut file = tokio::fs::File::from_std(std_file);

        let policy_ok = || {
            shared_ref.allow_files.load(Ordering::Acquire)
                && (!use_remote_dir || shared_ref.allow_file_browser.load(Ordering::Acquire))
        };

        // Re-check explicit cancel & session close BEFORE emitting `Accepted` so a cancel during
        // prefix hashing never emits a spurious `Accepted` followed by `Cancelled`.
        if *cancel_rx.borrow() {
            drop(file);
            let _ = send_ctrl_or_shutdown(
                &tx,
                &mut sh,
                NativeMessage::FileTransferEvent(FileTransferEventPayload {
                    transfer_id,
                    direction: FileTransferDirection::Upload,
                    phase: FileTransferPhase::Cancelled,
                    filename,
                    bytes_transferred: resume_offset,
                    total_bytes,
                    sha256: None,
                    saved_path: None,
                    error: Some("Transfer cancelled.".into()),
                    resume_offset: None,
                    resume_prefix_sha256: None,
                }),
            )
            .await;
            return;
        }
        if *sh.borrow() {
            if is_resumable && resume_offset > 0 && policy_ok() {
                part_guard.disarm();
            }
            drop(file);
            return;
        }

        // Re-check host policy immediately after blocking staging (anti-TOCTOU, including 0-byte uploads).
        if !policy_ok() {
            drop(file);
            let _ = send_ctrl_or_shutdown(
                &tx,
                &mut sh,
                NativeMessage::FileTransferEvent(FileTransferEventPayload {
                    transfer_id,
                    direction: FileTransferDirection::Upload,
                    phase: FileTransferPhase::Failed,
                    filename,
                    bytes_transferred: 0,
                    total_bytes,
                    sha256: None,
                    saved_path: None,
                    error: Some(if !shared_ref.allow_files.load(Ordering::Acquire) {
                        "File transfers were disabled by the host.".into()
                    } else {
                        "Remote File Browser was disabled by the host.".into()
                    }),
                    resume_offset: None,
                    resume_prefix_sha256: None,
                }),
            )
            .await;
            return;
        }

        // Emit Accepted only after active_transfers slot & part file exist so chunk #0 can never race.
        if !send_ctrl_or_shutdown(
            &tx,
            &mut sh,
            NativeMessage::FileTransferEvent(FileTransferEventPayload {
                transfer_id,
                direction: FileTransferDirection::Upload,
                phase: FileTransferPhase::Accepted,
                filename: filename.clone(),
                bytes_transferred: resume_offset,
                total_bytes,
                sha256: None,
                saved_path: None,
                error: None,
                resume_offset: is_resumable.then_some(resume_offset),
                resume_prefix_sha256: resume_prefix_sha256.clone(),
            }),
        )
        .await
        {
            if is_resumable && resume_offset > 0 && !*cancel_rx.borrow() && policy_ok() {
                part_guard.disarm();
            }
            drop(file);
            return;
        }

        let mut bytes_written: u64 = resume_offset;
        let mut expected_seq: u32 = (resume_offset / FILE_CHUNK_SIZE as u64) as u32;
        let mut last_progress = Instant::now();
        let mut allow_files_rx = shared_ref.allow_files_tx.subscribe();
        let mut fb_policy_rx = shared_ref.file_browser_policy_tx.subscribe();
        let mut session_dropped_resumable = false;
        let mut cancel_rx_open = true;

        let outcome: Result<String, (FileTransferPhase, String)> = loop {
            if *cancel_rx.borrow() {
                break Err((FileTransferPhase::Cancelled, "Transfer cancelled.".into()));
            }
            if *sh.borrow() {
                session_dropped_resumable = is_resumable && bytes_written > 0 && policy_ok();
                break Err((FileTransferPhase::Cancelled, "Session closed.".into()));
            }
            if !policy_ok() {
                break Err((
                    FileTransferPhase::Failed,
                    if !shared_ref.allow_files.load(Ordering::Acquire) {
                        "File transfers were disabled by the host.".into()
                    } else {
                        "Remote File Browser was disabled by the host.".into()
                    },
                ));
            }

            let next_chunk = tokio::select! {
                biased;
                res = cancel_rx.changed(), if cancel_rx_open => {
                    if res.is_err() {
                        // `cancel_tx` dropped during connection teardown without explicit cancel;
                        // check `sh` so resumable `.part` files are preserved on network drop!
                        cancel_rx_open = false;
                        if *sh.borrow() {
                            session_dropped_resumable =
                                is_resumable && bytes_written > 0 && policy_ok();
                            break Err((FileTransferPhase::Cancelled, "Session closed.".into()));
                        }
                        continue;
                    }
                    if *cancel_rx.borrow() {
                        break Err((FileTransferPhase::Cancelled, "Transfer cancelled.".into()));
                    }
                    continue;
                }
                _ = sh.changed() => {
                    session_dropped_resumable =
                        is_resumable && bytes_written > 0 && !*cancel_rx.borrow() && policy_ok();
                    break Err((FileTransferPhase::Cancelled, "Session closed.".into()));
                }
                _ = allow_files_rx.changed() => {
                    if !*allow_files_rx.borrow() {
                        break Err((
                            FileTransferPhase::Failed,
                            "File transfers were disabled by the host.".into(),
                        ));
                    }
                    continue;
                }
                res = fb_policy_rx.recv(), if use_remote_dir => {
                    if matches!(res, Ok(false)) || !policy_ok() {
                        break Err((
                            FileTransferPhase::Failed,
                            if !shared_ref.allow_files.load(Ordering::Acquire) {
                                "File transfers were disabled by the host.".into()
                            } else {
                                "Remote File Browser was disabled by the host.".into()
                            },
                        ));
                    }
                    continue;
                }
                res = tokio::time::timeout(HOST_CHUNK_IDLE_TIMEOUT, chunk_rx.recv()) => {
                    match res {
                        Ok(Some(c)) => c,
                        Ok(None) => {
                            session_dropped_resumable = is_resumable
                                && bytes_written > 0
                                && !*cancel_rx.borrow()
                                && policy_ok();
                            break Err((FileTransferPhase::Cancelled, "Upload channel closed.".into()));
                        }
                        Err(_) => {
                            session_dropped_resumable = is_resumable
                                && bytes_written > 0
                                && !*cancel_rx.borrow()
                                && policy_ok();
                            break Err((FileTransferPhase::Failed, "Timed out waiting for upload chunk.".into()));
                        }
                    }
                }
            };

            if !policy_ok() {
                break Err((
                    FileTransferPhase::Failed,
                    if !shared_ref.allow_files.load(Ordering::Acquire) {
                        "File transfers were disabled by the host.".into()
                    } else {
                        "Remote File Browser was disabled by the host.".into()
                    },
                ));
            }
            if next_chunk.data.len() > MAX_FILE_CHUNK_BYTES {
                break Err((FileTransferPhase::Failed, "Chunk exceeds maximum size.".into()));
            }
            if next_chunk.data.is_empty() && !next_chunk.eof {
                break Err((
                    FileTransferPhase::Failed,
                    "Empty non-EOF upload chunk is not allowed.".into(),
                ));
            }
            if next_chunk.seq != expected_seq || next_chunk.offset != bytes_written {
                break Err((
                    FileTransferPhase::Failed,
                    format!(
                        "Chunk order mismatch (expected seq {expected_seq} @ {bytes_written}, got {} @ {}).",
                        next_chunk.seq, next_chunk.offset
                    ),
                ));
            }
            let Some(next_total) = bytes_written.checked_add(next_chunk.data.len() as u64) else {
                break Err((FileTransferPhase::Failed, "Upload byte count overflow.".into()));
            };
            if next_total > total_bytes {
                break Err((
                    FileTransferPhase::Failed,
                    "Upload exceeded declared file size.".into(),
                ));
            }
            if !next_chunk.data.is_empty() {
                if let Err(e) = file.write_all(&next_chunk.data).await {
                    break Err((FileTransferPhase::Failed, format!("Disk write failed: {e}")));
                }
                hasher.update(&next_chunk.data);
            }
            bytes_written = next_total;
            expected_seq = expected_seq.wrapping_add(1);

            if next_chunk.eof {
                if bytes_written != total_bytes {
                    break Err((
                        FileTransferPhase::Failed,
                        format!("Incomplete upload ({bytes_written}/{total_bytes} bytes)."),
                    ));
                }
                if let Err(e) = file.flush().await {
                    break Err((FileTransferPhase::Failed, format!("Disk flush failed: {e}")));
                }
                if let Err(e) = file.sync_data().await {
                    break Err((FileTransferPhase::Failed, format!("Disk sync failed: {e}")));
                }
                break Ok(hasher.finalize_hex());
            }

            if last_progress.elapsed() >= Duration::from_millis(250) {
                last_progress = Instant::now();
                let _ = tx.try_send(NativeMessage::FileTransferEvent(FileTransferEventPayload {
                    transfer_id,
                    direction: FileTransferDirection::Upload,
                    phase: FileTransferPhase::Progress,
                    filename: filename.clone(),
                    bytes_transferred: bytes_written,
                    total_bytes,
                    sha256: None,
                    saved_path: None,
                    error: None,
                    resume_offset: None,
                    resume_prefix_sha256: None,
                }));
            }
        };

        if session_dropped_resumable && !*cancel_rx.borrow() && policy_ok() {
            let _ = file.flush().await;
            part_guard.disarm();
        }

        // Close file handle explicitly before Windows rename or delete!
        drop(file);

        match outcome {
            Ok(actual_sha) => {
                if !policy_ok() {
                    let _ = send_ctrl_or_shutdown(
                        &tx,
                        &mut sh,
                        NativeMessage::FileTransferEvent(FileTransferEventPayload {
                            transfer_id,
                            direction: FileTransferDirection::Upload,
                            phase: FileTransferPhase::Failed,
                            filename,
                            bytes_transferred: bytes_written,
                            total_bytes,
                            sha256: None,
                            saved_path: None,
                            error: Some(if !shared_ref.allow_files.load(Ordering::Acquire) {
                                "File transfers were disabled by the host.".into()
                            } else {
                                "Remote File Browser was disabled by the host.".into()
                            }),
                            resume_offset: None,
                            resume_prefix_sha256: None,
                        }),
                    )
                    .await;
                    return;
                }
                if let Some(ref expected) = expected_sha
                    && !constant_time_hex_eq(expected, &actual_sha)
                {
                    let _ = send_ctrl_or_shutdown(
                        &tx,
                        &mut sh,
                        NativeMessage::FileTransferEvent(FileTransferEventPayload {
                            transfer_id,
                            direction: FileTransferDirection::Upload,
                            phase: FileTransferPhase::Failed,
                            filename,
                            bytes_transferred: bytes_written,
                            total_bytes,
                            sha256: None,
                            saved_path: None,
                            error: Some("SHA-256 integrity mismatch on uploaded file.".into()),
                            resume_offset: None,
                            resume_prefix_sha256: None,
                        }),
                    )
                    .await;
                    return;
                }
                let p_move = part_path.clone();
                let t_move = target_path.clone();
                let d_check = canon_parent.clone();
                let raw_parent_commit = raw_parent.clone();
                let raw_base_commit = raw_base_dir.clone();
                let commit_res = tokio::task::spawn_blocking(move || -> Result<(), String> {
                    let _imp_guard = if use_remote_dir {
                        ActiveUserImpersonationGuard::enter_for_interactive_user()?
                    } else {
                        ActiveUserImpersonationGuard::enter_for_transfers_dir(&raw_base_commit)?
                    };
                    validate_dir_chain_no_disallowed_reparse(&raw_base_commit)?;
                    validate_dir_chain_no_disallowed_reparse(&raw_parent_commit)?;
                    if let Ok(meta) = fs::symlink_metadata(&t_move)
                        && (is_disallowed_reparse_path(&t_move).unwrap_or(true) || meta.is_dir())
                    {
                        return Err(
                            "Refusing to overwrite symlink, junction, or directory.".into()
                        );
                    }
                    if t_move.parent() != Some(d_check.as_path()) {
                        return Err("Target escapes destination directory.".into());
                    }
                    replace_file_atomically(&p_move, &t_move)
                        .map_err(|e| format!("Failed finalizing uploaded file: {e}"))
                })
                .await
                .map_err(|e| format!("Finalize worker failed: {e}"))
                .and_then(|r| r);

                match commit_res {
                    Ok(()) => {
                        part_guard.disarm();
                        if let Some(sid) = audit_session_id {
                            let audit_label = relative_path.as_deref().unwrap_or(&filename);
                            shared_ref.record_audit_file_received(sid, audit_label, bytes_written);
                        }
                        let saved_str = display_target.to_string_lossy().to_string();
                        tracing::info!(
                            "Saved chunked incoming file ({bytes_written} bytes, sha256={}) -> {saved_str}",
                            &actual_sha[..12]
                        );
                        let _ = send_ctrl_or_shutdown(
                            &tx,
                            &mut sh,
                            NativeMessage::FileTransferEvent(FileTransferEventPayload {
                                transfer_id,
                                direction: FileTransferDirection::Upload,
                                phase: FileTransferPhase::Completed,
                                filename,
                                bytes_transferred: bytes_written,
                                total_bytes,
                                sha256: Some(actual_sha),
                                saved_path: Some(saved_str),
                                error: None,
                                resume_offset: None,
                                resume_prefix_sha256: None,
                            }),
                        )
                        .await;
                    }
                    Err(err) => {
                        let _ = send_ctrl_or_shutdown(
                            &tx,
                            &mut sh,
                            NativeMessage::FileTransferEvent(FileTransferEventPayload {
                                transfer_id,
                                direction: FileTransferDirection::Upload,
                                phase: FileTransferPhase::Failed,
                                filename,
                                bytes_transferred: bytes_written,
                                total_bytes,
                                sha256: None,
                                saved_path: None,
                                error: Some(err),
                                resume_offset: None,
                                resume_prefix_sha256: None,
                            }),
                        )
                        .await;
                    }
                }
            }
            Err((phase, err)) => {
                let _ = send_ctrl_or_shutdown(
                    &tx,
                    &mut sh,
                    NativeMessage::FileTransferEvent(FileTransferEventPayload {
                        transfer_id,
                        direction: FileTransferDirection::Upload,
                        phase,
                        filename,
                        bytes_transferred: bytes_written,
                        total_bytes,
                        sha256: None,
                        saved_path: None,
                        error: Some(err),
                        resume_offset: None,
                        resume_prefix_sha256: None,
                    }),
                )
                .await;
            }
        }
    });

    active_transfers.lock().unwrap().insert(
        transfer_id,
        ActiveHostTransfer::Upload {
            chunk_tx,
            cancel_tx,
            cancelling: AtomicBool::new(false),
            resume_key: slot_resume_key,
            task,
        },
    );
    let _ = ready_tx.send(());
}

#[allow(clippy::too_many_arguments)]
fn start_host_chunked_download(
    req: FileTransferBeginPayload,
    shared: &Arc<SharedHostState>,
    audit_session_id: Option<u64>,
    active_transfers: &Arc<Mutex<HashMap<u64, ActiveHostTransfer>>>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    bulk_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
) {
    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    let (ready_tx, ready_rx) = oneshot::channel::<()>();
    let transfer_id = req.transfer_id;
    let filename = req.filename.clone();
    let relative_path = req.relative_path.clone();
    let remote_dir = req.remote_dir.clone();
    let use_remote_dir = remote_dir.is_some();
    let req_resume_offset = req.resume_offset;
    let req_resume_prefix_sha256 = req.resume_prefix_sha256.clone();
    let shared_ref = shared.clone();
    let c_tx = ctrl_tx.clone();
    let b_tx = bulk_tx.clone();
    let mut sh = shutdown_rx.clone();
    let transfers_ref = active_transfers.clone();

    let task = tokio::spawn(async move {
        if ready_rx.await.is_err() {
            return;
        }
        let _slot_guard = ActiveTransferSlotGuard {
            transfers: transfers_ref,
            transfer_id,
        };

        // Open, handle-validate, and verify optional resume prefix inside `spawn_blocking` so
        // `reader_task` never blocks on Win32 user-token/folder queries or NTFS/SHA-256 disk I/O!
        let open_shared = shared_ref.clone();
        let open_name = filename.clone();
        let open_rel = relative_path.clone();
        let open_remote_dir = remote_dir.clone();
        let open_cancel = cancel_rx.clone();
        let open_sh = sh.clone();
        let opened = tokio::task::spawn_blocking(move || {
            let base_dir = match open_remote_dir {
                Some(rd) => PathBuf::from(rd),
                None => open_shared.current_transfers_dir(),
            };
            open_host_transfer_file_for_download_v2(
                &base_dir,
                use_remote_dir,
                &open_name,
                open_rel.as_deref(),
                req_resume_offset,
                req_resume_prefix_sha256.as_deref(),
                &open_shared.allow_files,
                &open_shared.allow_file_browser,
                &open_cancel,
                &open_sh,
            )
        })
        .await
        .map_err(|e| format!("Download open worker failed: {e}"))
        .and_then(|r| r);

        let OpenedHostDownload {
            file: std_file,
            total_bytes,
            display_source: source_path,
            resume_offset,
            resume_prefix_sha256,
            mut hasher,
            resume_negotiated,
        } = match opened {
            Ok(v) => v,
            Err(err) => {
                let phase = if *cancel_rx.borrow() {
                    FileTransferPhase::Cancelled
                } else {
                    FileTransferPhase::Failed
                };
                let _ = send_ctrl_or_shutdown(
                    &c_tx,
                    &mut sh,
                    NativeMessage::FileTransferEvent(FileTransferEventPayload {
                        transfer_id,
                        direction: FileTransferDirection::Download,
                        phase,
                        filename,
                        bytes_transferred: 0,
                        total_bytes: 0,
                        sha256: None,
                        saved_path: None,
                        error: Some(err),
                        resume_offset: None,
                        resume_prefix_sha256: None,
                    }),
                )
                .await;
                return;
            }
        };

        let mut file = tokio::fs::File::from_std(std_file);
        let policy_ok = || {
            shared_ref.allow_files.load(Ordering::Acquire)
                && (!use_remote_dir || shared_ref.allow_file_browser.load(Ordering::Acquire))
        };

        // Re-check explicit cancel & session close BEFORE emitting `Accepted` so a cancel during
        // prefix hashing never emits a spurious `Accepted` followed by `Cancelled`.
        if *cancel_rx.borrow() {
            drop(file);
            let _ = send_ctrl_or_shutdown(
                &c_tx,
                &mut sh,
                NativeMessage::FileTransferEvent(FileTransferEventPayload {
                    transfer_id,
                    direction: FileTransferDirection::Download,
                    phase: FileTransferPhase::Cancelled,
                    filename,
                    bytes_transferred: resume_offset,
                    total_bytes,
                    sha256: None,
                    saved_path: None,
                    error: Some("Transfer cancelled.".into()),
                    resume_offset: None,
                    resume_prefix_sha256: None,
                }),
            )
            .await;
            return;
        }
        if *sh.borrow() {
            drop(file);
            return;
        }

        // Re-check host policy immediately after blocking file open (anti-TOCTOU, including 0-byte downloads).
        if !policy_ok() {
            drop(file);
            let _ = send_ctrl_or_shutdown(
                &c_tx,
                &mut sh,
                NativeMessage::FileTransferEvent(FileTransferEventPayload {
                    transfer_id,
                    direction: FileTransferDirection::Download,
                    phase: FileTransferPhase::Failed,
                    filename,
                    bytes_transferred: 0,
                    total_bytes: 0,
                    sha256: None,
                    saved_path: None,
                    error: Some(if !shared_ref.allow_files.load(Ordering::Acquire) {
                        "File transfers were disabled by the host.".into()
                    } else {
                        "Remote File Browser was disabled by the host.".into()
                    }),
                    resume_offset: None,
                    resume_prefix_sha256: None,
                }),
            )
            .await;
            return;
        }

        // CRITICAL FIFO ORDERING: Queue Download `Accepted` onto `b_tx` (`bulk_tx`) right ahead
        // of `FileChunkData` and `Completed` so `Accepted -> Chunks* (eof) -> Completed` share one
        // FIFO stream on both TCP and QUIC (`QuicLaneId::Bulk`) and chunk 0 can never overtake
        // `Accepted` across lanes.
        if !send_ctrl_or_shutdown(
            &b_tx,
            &mut sh,
            NativeMessage::FileTransferEvent(FileTransferEventPayload {
                transfer_id,
                direction: FileTransferDirection::Download,
                phase: FileTransferPhase::Accepted,
                filename: filename.clone(),
                bytes_transferred: resume_offset,
                total_bytes,
                sha256: None,
                saved_path: Some(source_path.to_string_lossy().to_string()),
                error: None,
                resume_offset: resume_negotiated.then_some(resume_offset),
                resume_prefix_sha256,
            }),
        )
        .await
        {
            return;
        }

        let mut buf = vec![0u8; FILE_CHUNK_SIZE];
        let mut offset: u64 = resume_offset;
        let mut seq: u32 = (resume_offset / FILE_CHUNK_SIZE as u64) as u32;
        let mut allow_files_rx = shared_ref.allow_files_tx.subscribe();
        let mut fb_policy_rx = shared_ref.file_browser_policy_tx.subscribe();

        let stream_err: Option<(FileTransferPhase, String)> = if offset >= total_bytes {
            let chunk = FileChunkPayload {
                transfer_id,
                seq,
                offset,
                eof: true,
                data: Vec::new(),
            };
            tokio::select! {
                biased;
                _ = sh.changed() => Some((FileTransferPhase::Cancelled, "Session closed.".into())),
                _ = cancel_rx.changed() => Some((FileTransferPhase::Cancelled, "Transfer cancelled.".into())),
                _ = async {
                    loop {
                        if !*allow_files_rx.borrow() {
                            break;
                        }
                        if allow_files_rx.changed().await.is_err() {
                            std::future::pending::<()>().await;
                        }
                    }
                } => Some((FileTransferPhase::Failed, "File transfers were disabled by the host.".into())),
                _ = async {
                    if !use_remote_dir {
                        std::future::pending::<()>().await;
                    }
                    loop {
                        if !shared_ref.allow_file_browser.load(Ordering::Acquire) {
                            break;
                        }
                        match fb_policy_rx.recv().await {
                            Ok(false) => break,
                            Ok(true) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => {
                                std::future::pending::<()>().await;
                            }
                        }
                    }
                } => Some((
                    FileTransferPhase::Failed,
                    if !shared_ref.allow_files.load(Ordering::Acquire) {
                        "File transfers were disabled by the host.".into()
                    } else {
                        "Remote File Browser was disabled by the host.".into()
                    },
                )),
                res = b_tx.send(NativeMessage::FileChunkData(chunk)) => {
                    if res.is_err() {
                        Some((FileTransferPhase::Cancelled, "Outbound connection closed.".into()))
                    } else {
                        None
                    }
                }
            }
        } else {
            loop {
                if *sh.borrow() {
                    break Some((FileTransferPhase::Cancelled, "Session closed.".into()));
                }
                if *cancel_rx.borrow() {
                    break Some((FileTransferPhase::Cancelled, "Transfer cancelled.".into()));
                }
                if !policy_ok() {
                    break Some((
                        FileTransferPhase::Failed,
                        if !shared_ref.allow_files.load(Ordering::Acquire) {
                            "File transfers were disabled by the host.".into()
                        } else {
                            "Remote File Browser was disabled by the host.".into()
                        },
                    ));
                }
                let remaining = (total_bytes - offset).min(FILE_CHUNK_SIZE as u64) as usize;
                let n = match file.read(&mut buf[..remaining]).await {
                    Ok(0) => {
                        break Some((
                            FileTransferPhase::Failed,
                            "Source file shrank while streaming.".into(),
                        ));
                    }
                    Ok(n) => n,
                    Err(e) => {
                        break Some((
                            FileTransferPhase::Failed,
                            format!("Failed reading source file: {e}"),
                        ));
                    }
                };
                let next_offset = offset + n as u64;
                let eof = next_offset >= total_bytes;
                hasher.update(&buf[..n]);
                let chunk = FileChunkPayload {
                    transfer_id,
                    seq,
                    offset,
                    eof,
                    data: buf[..n].to_vec(),
                };
                let send_outcome = tokio::select! {
                    biased;
                    _ = sh.changed() => Err((FileTransferPhase::Cancelled, "Session closed.".into())),
                    _ = cancel_rx.changed() => Err((FileTransferPhase::Cancelled, "Transfer cancelled.".into())),
                    _ = async {
                        loop {
                            if !*allow_files_rx.borrow() {
                                break;
                            }
                            if allow_files_rx.changed().await.is_err() {
                                std::future::pending::<()>().await;
                            }
                        }
                    } => Err((FileTransferPhase::Failed, "File transfers were disabled by the host.".into())),
                    _ = async {
                        if !use_remote_dir {
                            std::future::pending::<()>().await;
                        }
                        loop {
                            if !shared_ref.allow_file_browser.load(Ordering::Acquire) {
                                break;
                            }
                            match fb_policy_rx.recv().await {
                                Ok(false) => break,
                                Ok(true) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                                Err(broadcast::error::RecvError::Closed) => {
                                    std::future::pending::<()>().await;
                                }
                            }
                        }
                    } => Err((
                        FileTransferPhase::Failed,
                        if !shared_ref.allow_files.load(Ordering::Acquire) {
                            "File transfers were disabled by the host.".into()
                        } else {
                            "Remote File Browser was disabled by the host.".into()
                        },
                    )),
                    res = b_tx.send(NativeMessage::FileChunkData(chunk)) => {
                        if res.is_ok() {
                            Ok(())
                        } else {
                            Err((FileTransferPhase::Cancelled, "Outbound connection closed.".into()))
                        }
                    }
                };
                if let Err(e) = send_outcome {
                    break Some(e);
                }
                offset = next_offset;
                seq = seq.wrapping_add(1);
                if eof {
                    break None;
                }
            }
        };

        drop(file);

        if let Some((phase, err)) = stream_err {
            // Errors/cancels go on high-priority ctrl_tx so client aborts immediately!
            let _ = send_ctrl_or_shutdown(
                &c_tx,
                &mut sh,
                NativeMessage::FileTransferEvent(FileTransferEventPayload {
                    transfer_id,
                    direction: FileTransferDirection::Download,
                    phase,
                    filename,
                    bytes_transferred: offset,
                    total_bytes,
                    sha256: None,
                    saved_path: None,
                    error: Some(err),
                    resume_offset: None,
                    resume_prefix_sha256: None,
                }),
            )
            .await;
            return;
        }

        // Re-check host policy immediately before queuing `Completed` (anti-TOCTOU).
        if !policy_ok() {
            let _ = send_ctrl_or_shutdown(
                &c_tx,
                &mut sh,
                NativeMessage::FileTransferEvent(FileTransferEventPayload {
                    transfer_id,
                    direction: FileTransferDirection::Download,
                    phase: FileTransferPhase::Failed,
                    filename,
                    bytes_transferred: offset,
                    total_bytes,
                    sha256: None,
                    saved_path: None,
                    error: Some(if !shared_ref.allow_files.load(Ordering::Acquire) {
                        "File transfers were disabled by the host.".into()
                    } else {
                        "Remote File Browser was disabled by the host.".into()
                    }),
                    resume_offset: None,
                    resume_prefix_sha256: None,
                }),
            )
            .await;
            return;
        }

        // CRITICAL FIFO ORDERING: Queue `Completed` onto `bulk_tx` right behind the `eof`
        // `FileChunkData` frame so `Completed` can NEVER overtake the final data chunk on the wire!
        let sha256_hex = hasher.finalize_hex();
        tracing::info!(
            "Streamed remote transfer file ({total_bytes} bytes, sha256={}) <- {}",
            &sha256_hex[..12],
            source_path.display()
        );
        let audit_filename = relative_path.clone().unwrap_or_else(|| filename.clone());
        let event_filename = filename.clone();
        let completed_msg = NativeMessage::FileTransferEvent(FileTransferEventPayload {
            transfer_id,
            direction: FileTransferDirection::Download,
            phase: FileTransferPhase::Completed,
            filename,
            bytes_transferred: total_bytes,
            total_bytes,
            sha256: Some(sha256_hex),
            saved_path: Some(source_path.to_string_lossy().to_string()),
            error: None,
            resume_offset: None,
            resume_prefix_sha256: None,
        });
        enum CompletedSendOutcome {
            Sent,
            Disabled,
            CancelledOrClosed,
        }
        let completed_outcome = tokio::select! {
            biased;
            _ = sh.changed() => CompletedSendOutcome::CancelledOrClosed,
            _ = cancel_rx.changed() => CompletedSendOutcome::CancelledOrClosed,
            _ = async {
                loop {
                    if !*allow_files_rx.borrow() {
                        break;
                    }
                    if allow_files_rx.changed().await.is_err() {
                        std::future::pending::<()>().await;
                    }
                }
            } => CompletedSendOutcome::Disabled,
            _ = async {
                if !use_remote_dir {
                    std::future::pending::<()>().await;
                }
                loop {
                    if !shared_ref.allow_file_browser.load(Ordering::Acquire) {
                        break;
                    }
                    match fb_policy_rx.recv().await {
                        Ok(false) => break,
                        Ok(true) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => {
                            std::future::pending::<()>().await;
                        }
                    }
                }
            } => CompletedSendOutcome::Disabled,
            res = b_tx.send(completed_msg) => {
                if res.is_ok() {
                    CompletedSendOutcome::Sent
                } else {
                    CompletedSendOutcome::CancelledOrClosed
                }
            }
        };
        match completed_outcome {
            CompletedSendOutcome::Sent => {
                if let Some(sid) = audit_session_id {
                    shared_ref.record_audit_file_sent(sid, &audit_filename, total_bytes);
                }
            }
            CompletedSendOutcome::Disabled => {
                let _ = send_ctrl_or_shutdown(
                    &c_tx,
                    &mut sh,
                    NativeMessage::FileTransferEvent(FileTransferEventPayload {
                        transfer_id,
                        direction: FileTransferDirection::Download,
                        phase: FileTransferPhase::Failed,
                        filename: event_filename,
                        bytes_transferred: total_bytes,
                        total_bytes,
                        sha256: None,
                        saved_path: None,
                        error: Some(if !shared_ref.allow_files.load(Ordering::Acquire) {
                            "File transfers were disabled by the host.".into()
                        } else {
                            "Remote File Browser was disabled by the host.".into()
                        }),
                        resume_offset: None,
                        resume_prefix_sha256: None,
                    }),
                )
                .await;
            }
            CompletedSendOutcome::CancelledOrClosed => {}
        }
    });

    active_transfers.lock().unwrap().insert(
        transfer_id,
        ActiveHostTransfer::Download {
            cancel_tx,
            cancelling: AtomicBool::new(false),
            task,
        },
    );
    let _ = ready_tx.send(());
}

async fn dispatch_client_file_chunk_upload(
    chunk: FileChunkPayload,
    active_transfers: &Arc<Mutex<HashMap<u64, ActiveHostTransfer>>>,
    shutdown_rx: &mut watch::Receiver<bool>,
) {
    let maybe_tx = {
        let map = active_transfers.lock().unwrap();
        match map.get(&chunk.transfer_id) {
            Some(ActiveHostTransfer::Upload { chunk_tx, .. }) => Some(chunk_tx.clone()),
            _ => None,
        }
    };
    if let Some(tx) = maybe_tx {
        tokio::select! {
            biased;
            _ = shutdown_rx.changed() => {}
            _ = tx.send(chunk) => {}
        }
    }
}

fn dispatch_client_file_transfer_cancel(
    cancel: FileTransferCancelPayload,
    active_transfers: &Arc<Mutex<HashMap<u64, ActiveHostTransfer>>>,
) {
    let clean = cancel.sanitized();
    if let Some(slot) = active_transfers.lock().unwrap().get(&clean.transfer_id) {
        slot.cancel();
    }
}

struct PowerActionInFlightGuard {
    flag: Arc<AtomicBool>,
}

impl PowerActionInFlightGuard {
    fn try_acquire(flag: Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self { flag })
    }
}

impl Drop for PowerActionInFlightGuard {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

fn execute_host_power_action_os(action: PowerActionKind) -> Result<(), String> {
    match action {
        PowerActionKind::Lock => lock_active_console_workstation(),
        PowerActionKind::Sleep => suspend_host_workstation(),
        PowerActionKind::Restart => restart_host_workstation(3),
    }
}

fn dispatch_client_power_action_request(
    req: PowerActionRequestPayload,
    client_capable: bool,
    shared: &Arc<SharedHostState>,
    audit_session_id: Option<u64>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
    fast_err_sem: &Arc<Semaphore>,
) {
    dispatch_client_power_action_request_with_executor(
        req,
        client_capable,
        shared,
        audit_session_id,
        ctrl_tx,
        shutdown_rx,
        fast_err_sem,
        desktop_switch::preflight_suspend_host_workstation,
        execute_host_power_action_os,
    );
}

#[allow(clippy::too_many_arguments)]
fn dispatch_client_power_action_request_with_executor<P, F>(
    req: PowerActionRequestPayload,
    client_capable: bool,
    shared: &Arc<SharedHostState>,
    audit_session_id: Option<u64>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
    fast_err_sem: &Arc<Semaphore>,
    preflight_sleep: P,
    executor: F,
) where
    P: FnOnce() -> Result<(), String> + Send + 'static,
    F: FnOnce(PowerActionKind) -> Result<(), String> + Send + 'static,
{
    use versyxdesk_core::desktop::native_proto::PowerActionErrorCode;

    if !client_capable {
        return;
    }
    let tx = ctrl_tx.clone();
    let mut sh = shutdown_rx.clone();
    if !shared.allow_power_actions.load(Ordering::Acquire) {
        if let Ok(fast_permit) = fast_err_sem.clone().try_acquire_owned() {
            tokio::spawn(async move {
                let _permit = fast_permit;
                let _ = send_ctrl_or_shutdown(
                    &tx,
                    &mut sh,
                    NativeMessage::PowerActionResult(PowerActionResultPayload {
                        request_id: req.request_id,
                        action: req.action,
                        ok: false,
                        message: String::new(),
                        error: Some(
                            "Remote power actions are disabled on this host. Enable \"Remote power actions\" in Host Card Settings."
                                .into(),
                        ),
                        code: Some(PowerActionErrorCode::PolicyDisabled),
                        power_actions_allowed: Some(false),
                    }),
                )
                .await;
            });
        }
        return;
    }
    let Some(in_flight_guard) =
        PowerActionInFlightGuard::try_acquire(shared.power_action_in_progress.clone())
    else {
        if let Ok(fast_permit) = fast_err_sem.clone().try_acquire_owned() {
            tokio::spawn(async move {
                let _permit = fast_permit;
                let _ = send_ctrl_or_shutdown(
                    &tx,
                    &mut sh,
                    NativeMessage::PowerActionResult(PowerActionResultPayload {
                        request_id: req.request_id,
                        action: req.action,
                        ok: false,
                        message: String::new(),
                        error: Some("Another remote power action is already in progress.".into()),
                        code: Some(PowerActionErrorCode::Busy),
                        power_actions_allowed: None,
                    }),
                )
                .await;
            });
        }
        return;
    };

    let shared_ref = shared.clone();
    tokio::spawn(async move {
        let _guard = in_flight_guard;
        // Re-check live policy immediately before executing (anti-TOCTOU).
        if !shared_ref.allow_power_actions.load(Ordering::Acquire) {
            let _ = send_ctrl_or_shutdown(
                &tx,
                &mut sh,
                NativeMessage::PowerActionResult(PowerActionResultPayload {
                    request_id: req.request_id,
                    action: req.action,
                    ok: false,
                    message: String::new(),
                    error: Some("Remote power actions are disabled on this host.".into()),
                    code: Some(PowerActionErrorCode::PolicyDisabled),
                    power_actions_allowed: Some(false),
                }),
            )
            .await;
            return;
        }
        match req.action {
            PowerActionKind::Lock => {
                let exec_res = tokio::task::spawn_blocking(move || executor(PowerActionKind::Lock))
                    .await
                    .map_err(|e| format!("Power action worker failed: {e}"))
                    .and_then(|r| r);
                let reply = match exec_res {
                    Ok(()) => {
                        if let Some(sid) = audit_session_id {
                            shared_ref.record_audit_power_action(sid, PowerActionKind::Lock.label());
                        }
                        tracing::info!("Executed remote power action: Lock");
                        PowerActionResultPayload {
                            request_id: req.request_id,
                            action: PowerActionKind::Lock,
                            ok: true,
                            message: "Remote workstation locked.".into(),
                            error: None,
                            code: None,
                            power_actions_allowed: None,
                        }
                    }
                    Err(err) => {
                        tracing::warn!("Remote Lock failed: {err}");
                        PowerActionResultPayload {
                            request_id: req.request_id,
                            action: PowerActionKind::Lock,
                            ok: false,
                            message: String::new(),
                            error: Some(err),
                            code: Some(PowerActionErrorCode::OsFailed),
                            power_actions_allowed: None,
                        }
                    }
                };
                let _ = send_ctrl_or_shutdown(&tx, &mut sh, NativeMessage::PowerActionResult(reply))
                    .await;
            }
            PowerActionKind::Restart => {
                // Invoke InitiateSystemShutdownExW(..., 3s) FIRST — it returns immediately with a
                // 3-second graceful countdown, so OS/privilege failures report cleanly to the
                // client without kicking active sessions.
                let exec_res =
                    tokio::task::spawn_blocking(move || executor(PowerActionKind::Restart))
                        .await
                        .map_err(|e| format!("Power action worker failed: {e}"))
                        .and_then(|r| r);
                match exec_res {
                    Ok(()) => {
                        if let Some(sid) = audit_session_id {
                            shared_ref
                                .record_audit_power_action_and_flush(
                                    sid,
                                    PowerActionKind::Restart.label(),
                                )
                                .await;
                        }
                        tracing::info!("Initiated remote power action: Restart (3s grace)");
                        let _ = send_ctrl_or_shutdown(
                            &tx,
                            &mut sh,
                            NativeMessage::PowerActionResult(PowerActionResultPayload {
                                request_id: req.request_id,
                                action: PowerActionKind::Restart,
                                ok: true,
                                message: "Restarting remote PC in 3 seconds…".into(),
                                error: None,
                                code: None,
                                power_actions_allowed: None,
                            }),
                        )
                        .await;
                        tokio::time::sleep(Duration::from_millis(150)).await;
                        let _ = shared_ref
                            .disconnect_tx
                            .send(DisconnectSignal::all(HostDisconnectKind::HostShutdown));
                    }
                    Err(err) => {
                        tracing::warn!("Remote Restart failed: {err}");
                        let _ = send_ctrl_or_shutdown(
                            &tx,
                            &mut sh,
                            NativeMessage::PowerActionResult(PowerActionResultPayload {
                                request_id: req.request_id,
                                action: PowerActionKind::Restart,
                                ok: false,
                                message: String::new(),
                                error: Some(err),
                                code: Some(PowerActionErrorCode::OsFailed),
                                power_actions_allowed: None,
                            }),
                        )
                        .await;
                    }
                }
            }
            PowerActionKind::Sleep => {
                // Pre-check privilege + OS suspend support BEFORE acknowledging or disconnecting
                // clients so unsupported/disabled sleep hardware returns a clean error instead of
                // disconnecting the user with `allow_reconnect: false`.
                let pre_res = tokio::task::spawn_blocking(preflight_sleep)
                    .await
                    .map_err(|e| format!("Sleep preflight worker failed: {e}"))
                    .and_then(|r| r);
                if let Err(err) = pre_res {
                    tracing::warn!("Remote Sleep preflight failed: {err}");
                    let _ = send_ctrl_or_shutdown(
                        &tx,
                        &mut sh,
                        NativeMessage::PowerActionResult(PowerActionResultPayload {
                            request_id: req.request_id,
                            action: PowerActionKind::Sleep,
                            ok: false,
                            message: String::new(),
                            error: Some(err),
                            code: Some(PowerActionErrorCode::OsFailed),
                            power_actions_allowed: None,
                        }),
                    )
                    .await;
                    return;
                }
                let _ = send_ctrl_or_shutdown(
                    &tx,
                    &mut sh,
                    NativeMessage::PowerActionResult(PowerActionResultPayload {
                        request_id: req.request_id,
                        action: PowerActionKind::Sleep,
                        ok: true,
                        message: "Putting remote PC to sleep…".into(),
                        error: None,
                        code: None,
                        power_actions_allowed: None,
                    }),
                )
                .await;
                // Brief flush window so 0x40 PowerActionResult reaches the client before DisconnectNotice.
                tokio::time::sleep(Duration::from_millis(150)).await;
                if !shared_ref.allow_power_actions.load(Ordering::Acquire) {
                    tracing::info!(
                        "Aborted pending remote Sleep because host owner disabled power actions before suspend"
                    );
                    return;
                }
                if let Some(sid) = audit_session_id {
                    shared_ref
                        .record_audit_power_action_and_flush(sid, PowerActionKind::Sleep.label())
                        .await;
                }
                let _ = shared_ref
                    .disconnect_tx
                    .send(DisconnectSignal::all(HostDisconnectKind::HostPowerSleep));
                wait_for_clients_drain(&shared_ref, Duration::from_millis(1500)).await;
                shared_ref.flush_audit_persist().await;
                match tokio::task::spawn_blocking(move || executor(PowerActionKind::Sleep)).await {
                    Ok(Ok(())) => tracing::info!("Executed remote power action: Sleep"),
                    Ok(Err(err)) => tracing::warn!("Remote Sleep failed: {err}"),
                    Err(err) => tracing::warn!("Remote Sleep worker panicked: {err}"),
                }
            }
        }
    });
}

async fn run_client_power_policy_event_task(
    ctrl_tx: mpsc::Sender<NativeMessage>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut event_rx: broadcast::Receiver<PowerActionResultPayload>,
    scope_allow_power_actions: bool,
) {
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            res = event_rx.recv() => {
                match res {
                    Ok(mut payload) => {
                        if !scope_allow_power_actions {
                            payload.power_actions_allowed =
                                payload.power_actions_allowed.map(|_| false);
                        }
                        if ctrl_tx
                            .send(NativeMessage::PowerActionResult(payload.sanitized()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

async fn run_client_display_mode_event_task(
    ctrl_tx: mpsc::Sender<NativeMessage>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut event_rx: broadcast::Receiver<DisplayModeResponsePayload>,
    scope_allow_display_resize: bool,
) {
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            res = event_rx.recv() => {
                match res {
                    Ok(mut payload) => {
                        if !scope_allow_display_resize {
                            payload.resize_allowed = payload.resize_allowed.map(|_| false);
                        }
                        if ctrl_tx
                            .send(NativeMessage::DisplayModeResponse(payload.sanitized()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

#[cfg(test)]
fn dispatch_client_display_mode_request(
    req: DisplayModeRequestPayload,
    client_capable: bool,
    shared: &Arc<SharedHostState>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
    display_sem: &Arc<Semaphore>,
    fast_err_sem: &Arc<Semaphore>,
) {
    dispatch_client_display_mode_request_scoped(
        req,
        client_capable,
        true,
        shared,
        ctrl_tx,
        shutdown_rx,
        display_sem,
        fast_err_sem,
    );
}

#[allow(clippy::too_many_arguments)]
fn dispatch_client_display_mode_request_scoped(
    req: DisplayModeRequestPayload,
    client_capable: bool,
    scope_allow_display_resize: bool,
    shared: &Arc<SharedHostState>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
    display_sem: &Arc<Semaphore>,
    fast_err_sem: &Arc<Semaphore>,
) {
    if !client_capable {
        return;
    }
    let tx = ctrl_tx.clone();
    let mut sh = shutdown_rx.clone();
    let req_id = req.request_id;
    let monitor_index = req.op.monitor_index();

    let validated = match req.validated() {
        Ok(v) => v,
        Err(err) => {
            if let Ok(fast_permit) = fast_err_sem.clone().try_acquire_owned() {
                let allow =
                    scope_allow_display_resize && shared.allow_display_resize.load(Ordering::Acquire);
                tokio::spawn(async move {
                    let _permit = fast_permit;
                    let _ = send_ctrl_or_shutdown(
                        &tx,
                        &mut sh,
                        NativeMessage::DisplayModeResponse(DisplayModeResponsePayload {
                            request_id: req_id,
                            ok: false,
                            monitor_index,
                            current_mode: None,
                            current_dpi_scale_pct: None,
                            supported_modes: Vec::new(),
                            modified: false,
                            awaiting_confirm: false,
                            confirm_timeout_secs: 0,
                            resize_allowed: Some(allow),
                            headless_status: None,
                            message: None,
                            error: Some(err),
                            code: Some(DisplayModeErrorCode::UnsupportedMode),
                        }),
                    )
                    .await;
                });
            }
            return;
        }
    };

    // Enforce per-token scope on EVERY mutating display mode op (only read-only `QueryModes` is
    // permitted when `!scope_allow_display_resize`, so a restricted guest can never revert/restore
    // an owner's display). For tokens with `scope_allow_display_resize`, enforce opt-in host-global
    // `allow_display_resize` on `ApplyMode` while keeping `ConfirmMode`/`RevertPending`/`RestoreOriginal`
    // available so an operator can cleanly restore a modified monitor.
    let scope_blocked = !scope_allow_display_resize
        && !matches!(validated.op, DisplayModeOp::QueryModes { .. });
    let host_policy_blocked = matches!(validated.op, DisplayModeOp::ApplyMode { .. })
        && !shared.allow_display_resize.load(Ordering::Acquire);
    if scope_blocked || host_policy_blocked {
        if let Ok(fast_permit) = fast_err_sem.clone().try_acquire_owned() {
            let err_msg = if scope_blocked {
                "Dynamic display resizing is not permitted for this access token."
            } else {
                "Remote display resizing is disabled on this host. Enable \"Dynamic display resize\" in Host Card Settings."
            };
            tokio::spawn(async move {
                let _permit = fast_permit;
                let _ = send_ctrl_or_shutdown(
                    &tx,
                    &mut sh,
                    NativeMessage::DisplayModeResponse(DisplayModeResponsePayload {
                        request_id: req_id,
                        ok: false,
                        monitor_index,
                        current_mode: None,
                        current_dpi_scale_pct: None,
                        supported_modes: Vec::new(),
                        modified: false,
                        awaiting_confirm: false,
                        confirm_timeout_secs: 0,
                        resize_allowed: Some(false),
                        headless_status: None,
                        message: None,
                        error: Some(err_msg.into()),
                        code: Some(DisplayModeErrorCode::PolicyDisabled),
                    }),
                )
                .await;
            });
        }
        return;
    }

    let Ok(permit) = display_sem.clone().try_acquire_owned() else {
        if let Ok(fast_permit) = fast_err_sem.clone().try_acquire_owned() {
            let allow =
                scope_allow_display_resize && shared.allow_display_resize.load(Ordering::Acquire);
            tokio::spawn(async move {
                let _permit = fast_permit;
                let _ = send_ctrl_or_shutdown(
                    &tx,
                    &mut sh,
                    NativeMessage::DisplayModeResponse(DisplayModeResponsePayload {
                        request_id: req_id,
                        ok: false,
                        monitor_index,
                        current_mode: None,
                        current_dpi_scale_pct: None,
                        supported_modes: Vec::new(),
                        modified: false,
                        awaiting_confirm: false,
                        confirm_timeout_secs: 0,
                        resize_allowed: Some(allow),
                        headless_status: None,
                        message: None,
                        error: Some("Another display mode request is already in progress.".into()),
                        code: Some(DisplayModeErrorCode::Busy),
                    }),
                )
                .await;
            });
        }
        return;
    };

    let shared_ref = shared.clone();
    tokio::spawn(async move {
        let _permit = permit;
        let dm = shared_ref.display_manager.clone();
        let allow_flag = shared_ref.allow_display_resize.clone();
        let allow_now = scope_allow_display_resize && allow_flag.load(Ordering::Acquire);
        let op = validated.op;
        let is_state_mutation = matches!(
            op,
            DisplayModeOp::ApplyMode { .. }
                | DisplayModeOp::ConfirmMode { .. }
                | DisplayModeOp::RevertPending { .. }
                | DisplayModeOp::RestoreOriginal { .. }
        );
        let result = tokio::task::spawn_blocking(move || {
            let (resp, changed, pending) = match op {
                DisplayModeOp::QueryModes { monitor_index } => {
                    (dm.query_modes(req_id, monitor_index, allow_now), false, None)
                }
                DisplayModeOp::ApplyMode {
                    monitor_index,
                    width,
                    height,
                    refresh_hz,
                    dpi_scale_pct,
                    auto_restore_on_disconnect,
                } => {
                    let outcome = dm.apply_mode(
                        req_id,
                        monitor_index,
                        width,
                        height,
                        refresh_hz,
                        dpi_scale_pct,
                        auto_restore_on_disconnect,
                        &allow_flag,
                    );
                    (
                        outcome.response,
                        outcome.changed_os_mode,
                        outcome.pending_rollback,
                    )
                }
                DisplayModeOp::ConfirmMode { monitor_index } => {
                    (dm.confirm_mode(req_id, monitor_index, allow_now), false, None)
                }
                DisplayModeOp::RevertPending { monitor_index } => {
                    let (resp, changed) = dm.revert_pending(req_id, monitor_index, allow_now);
                    (resp, changed, None)
                }
                DisplayModeOp::RestoreOriginal { monitor_index } => {
                    let (resp, changed) = dm.restore_original(req_id, monitor_index, allow_now);
                    (resp, changed, None)
                }
            };
            let refreshed_mons = changed.then(|| {
                enumerate_monitors()
                    .into_iter()
                    .map(|m| m.info)
                    .collect::<Vec<_>>()
            });
            (resp, changed, pending, refreshed_mons)
        })
        .await;

        let (resp, changed_os, pending_rollback, refreshed_mons) = match result {
            Ok(tuple) => tuple,
            Err(err) => (
                DisplayModeResponsePayload {
                    request_id: req_id,
                    ok: false,
                    monitor_index,
                    current_mode: None,
                    current_dpi_scale_pct: None,
                    supported_modes: Vec::new(),
                    modified: false,
                    awaiting_confirm: false,
                    confirm_timeout_secs: 0,
                    resize_allowed: Some(shared_ref.allow_display_resize.load(Ordering::Acquire)),
                    headless_status: None,
                    message: None,
                    error: Some(format!("Display mode worker failed: {err}")),
                    code: Some(DisplayModeErrorCode::OsFailed),
                },
                false,
                None,
                None,
            ),
        };

        if let Some(mons) = refreshed_mons {
            shared_ref.update_monitors(mons);
        }
        if let Some(ref headless) = resp.headless_status {
            shared_ref.update_headless_display_status(headless.clone());
        }
        if changed_os {
            shared_ref.display_reinit_gen.fetch_add(1, Ordering::SeqCst);
            shared_ref.curtain_manager.sync_geometry();
            shared_ref.annotation_manager.sync_geometry();
        }
        // Broadcast successful display mode mutations to other connected clients (`request_id: 0`)
        // so multi-operator sessions stay in sync with the host's live resolution/DPI state.
        let broadcast_copy = if is_state_mutation && resp.ok && shared_ref.active_clients.load(Ordering::Acquire) > 1 {
            let mut copy = resp.clone();
            copy.request_id = 0;
            Some(copy)
        } else {
            None
        };
        let _ = send_ctrl_or_shutdown(&tx, &mut sh, NativeMessage::DisplayModeResponse(resp)).await;
        if let Some(copy) = broadcast_copy {
            let _ = shared_ref.display_mode_event_tx.send(copy);
        }

        if let Some((device_name, mon_idx, generation)) = pending_rollback {
            let rollback_shared = shared_ref.clone();
            let mut host_shutdown_rx = rollback_shared.shutdown_tx.subscribe();
            tokio::spawn(async move {
                let sleep_fut =
                    tokio::time::sleep(Duration::from_secs(u64::from(DISPLAY_MODE_CONFIRM_TIMEOUT_SECS)));
                tokio::select! {
                    _ = host_shutdown_rx.changed() => {
                        if *host_shutdown_rx.borrow() {
                            return;
                        }
                    }
                    _ = sleep_fut => {}
                }
                if *host_shutdown_rx.borrow() {
                    return;
                }
                let dm = rollback_shared.display_manager.clone();
                let allow = rollback_shared.allow_display_resize.load(Ordering::Acquire);
                let maybe_reverted = tokio::task::spawn_blocking(move || {
                    let resp = dm.handle_confirm_timeout(&device_name, mon_idx, generation, allow)?;
                    let mons = resp.ok.then(|| {
                        enumerate_monitors()
                            .into_iter()
                            .map(|m| m.info)
                            .collect::<Vec<_>>()
                    });
                    Some((resp, mons))
                })
                .await
                .ok()
                .flatten();
                if let Some((reverted_resp, refreshed_mons)) = maybe_reverted {
                    if let Some(mons) = refreshed_mons {
                        rollback_shared.update_monitors(mons);
                    }
                    if reverted_resp.ok {
                        rollback_shared
                            .display_reinit_gen
                            .fetch_add(1, Ordering::SeqCst);
                        rollback_shared.curtain_manager.sync_geometry();
                        rollback_shared.annotation_manager.sync_geometry();
                    }
                    if let Some(ref headless) = reverted_resp.headless_status {
                        rollback_shared.update_headless_display_status(headless.clone());
                    }
                    let _ = rollback_shared.display_mode_event_tx.send(reverted_resp);
                }
            });
        }
    });
}

async fn run_client_annotation_status_event_task(
    ctrl_tx: mpsc::Sender<NativeMessage>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut status_rx: broadcast::Receiver<AnnotationStatusPayload>,
    scope_allow_attended_support: bool,
) {
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            res = status_rx.recv() => {
                match res {
                    Ok(mut status) => {
                        if !scope_allow_attended_support {
                            status.allowed = false;
                        }
                        if ctrl_tx
                            .send(NativeMessage::AnnotationStatus(status.sanitized()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

async fn run_client_support_chat_event_task(
    ctrl_tx: mpsc::Sender<NativeMessage>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut chat_rx: broadcast::Receiver<SupportChatEventPayload>,
) {
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            res = chat_rx.recv() => {
                match res {
                    Ok(ev) => {
                        if ctrl_tx
                            .send(NativeMessage::SupportChatEvent(ev.sanitized()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

async fn run_client_shell_policy_event_task(
    ctrl_tx: mpsc::Sender<NativeMessage>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut policy_rx: broadcast::Receiver<ShellEventPayload>,
    allow_remote_shell: Arc<AtomicBool>,
) {
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            res = policy_rx.recv() => {
                match res {
                    Ok(ev) => {
                        if ctrl_tx.send(NativeMessage::ShellEvent(ev)).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let allowed = allow_remote_shell.load(Ordering::Acquire);
                        if ctrl_tx
                            .send(NativeMessage::ShellEvent(ShellEventPayload::PolicyChanged {
                                allowed,
                                message: None,
                            }))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

async fn run_client_file_browser_policy_event_task(
    ctrl_tx: mpsc::Sender<NativeMessage>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut policy_rx: broadcast::Receiver<bool>,
    shared: Arc<SharedHostState>,
) {
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            res = policy_rx.recv() => {
                match res {
                    Ok(allowed) => {
                        let resp = FileBrowserResponsePayload {
                            request_id: 0,
                            ok: true,
                            allowed,
                            ..Default::default()
                        };
                        if ctrl_tx
                            .send(NativeMessage::FileBrowserResponse(resp))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let resp = FileBrowserResponsePayload {
                            request_id: 0,
                            ok: true,
                            allowed: shared.allow_files.load(Ordering::Acquire)
                                && shared.allow_file_browser.load(Ordering::Acquire),
                            ..Default::default()
                        };
                        if ctrl_tx
                            .send(NativeMessage::FileBrowserResponse(resp))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

async fn run_client_gamepad_status_event_task(
    client_id: u64,
    ctrl_tx: mpsc::Sender<NativeMessage>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut status_rx: broadcast::Receiver<(Option<u64>, GamepadStatusPayload)>,
    shared: Arc<SharedHostState>,
) {
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            res = status_rx.recv() => {
                match res {
                    Ok((target_cid, payload)) => {
                        if target_cid.is_some_and(|cid| cid != client_id) {
                            continue;
                        }
                        if ctrl_tx
                            .send(NativeMessage::GamepadStatus(payload))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let allowed = shared.allow_gamepad.load(Ordering::Acquire)
                            && shared.allow_input.load(Ordering::Acquire);
                        let payload = shared
                            .gamepad_manager
                            .build_status_payload(allowed, None, None);
                        if ctrl_tx
                            .send(NativeMessage::GamepadStatus(payload))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

fn send_ctrl_fast_or_spawn(
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
    msg: NativeMessage,
) {
    if *shutdown_rx.borrow() {
        return;
    }
    if let Err(mpsc::error::TrySendError::Full(unsent)) = ctrl_tx.try_send(msg) {
        let tx = ctrl_tx.clone();
        let mut sh = shutdown_rx.clone();
        tokio::spawn(async move {
            let _ = send_ctrl_or_shutdown(&tx, &mut sh, unsent).await;
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_client_shell_control(
    raw_ctrl: ShellControlPayload,
    client_capable: bool,
    scope_allow_remote_shell: bool,
    client_id: u64,
    audit_session_id: u64,
    shared: &Arc<SharedHostState>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shell_out_tx: &mpsc::Sender<NativeMessage>,
    open_sem: &Arc<Semaphore>,
    ctrl_sem: &Arc<Semaphore>,
    shutdown_rx: &watch::Receiver<bool>,
) {
    if !client_capable {
        return;
    }
    let raw_shell_id = match &raw_ctrl {
        ShellControlPayload::Open { shell_id, .. }
        | ShellControlPayload::Resize { shell_id, .. }
        | ShellControlPayload::Close { shell_id } => *shell_id,
    };
    let ctrl = match raw_ctrl.validated() {
        Ok(c) => c,
        Err(err) => {
            send_ctrl_fast_or_spawn(
                shell_out_tx,
                shutdown_rx,
                NativeMessage::ShellEvent(ShellEventPayload::Error {
                    shell_id: raw_shell_id,
                    message: err,
                }),
            );
            return;
        }
    };

    match ctrl {
        ShellControlPayload::Open {
            shell_id,
            kind,
            cols,
            rows,
            initial_cwd,
        } => {
            if !scope_allow_remote_shell {
                send_ctrl_fast_or_spawn(
                    shell_out_tx,
                    shutdown_rx,
                    NativeMessage::ShellEvent(ShellEventPayload::Error {
                        shell_id,
                        message: "Remote shell is only permitted for Owner access tokens.".into(),
                    }),
                );
                return;
            }
            if !shared.allow_remote_shell.load(Ordering::Acquire) {
                send_ctrl_fast_or_spawn(
                    shell_out_tx,
                    shutdown_rx,
                    NativeMessage::ShellEvent(ShellEventPayload::Error {
                        shell_id,
                        message: "Remote shell is disabled on this host. Enable it in Host Card Settings."
                            .into(),
                    }),
                );
                return;
            }
            if let Err(err) = shared.shell_registry.check_capacity(client_id, shell_id) {
                send_ctrl_fast_or_spawn(
                    shell_out_tx,
                    shutdown_rx,
                    NativeMessage::ShellEvent(ShellEventPayload::Error {
                        shell_id,
                        message: err,
                    }),
                );
                return;
            }
            let Ok(permit) = open_sem.clone().try_acquire_owned() else {
                send_ctrl_fast_or_spawn(
                    shell_out_tx,
                    shutdown_rx,
                    NativeMessage::ShellEvent(ShellEventPayload::Error {
                        shell_id,
                        message: "Another remote shell open request is already in progress.".into(),
                    }),
                );
                return;
            };
            let shared_ref = shared.clone();
            let tx = ctrl_tx.clone();
            let out_tx = shell_out_tx.clone();
            let err_out_tx = shell_out_tx.clone();
            let mut sh = shutdown_rx.clone();
            tokio::spawn(async move {
                let _permit = permit;
                if *sh.borrow() {
                    return;
                }
                let spawn_shared = shared_ref.clone();
                let spawn_ctrl = tx.clone();
                let spawn_sh = sh.clone();
                let ui_notify = shared_ref.ui_notify.clone();
                let res = tokio::task::spawn_blocking(move || {
                    shell::spawn_conpty_shell(
                        spawn_shared.shell_registry.clone(),
                        spawn_shared.allow_remote_shell.clone(),
                        spawn_sh,
                        client_id,
                        shell_id,
                        kind,
                        cols,
                        rows,
                        initial_cwd,
                        spawn_ctrl,
                        out_tx,
                        Arc::new(move || ui_notify.notify_waiters()),
                    )
                })
                .await
                .map_err(|e| format!("Remote shell spawn worker failed: {e}"))
                .and_then(|r| r);

                match res {
                    Ok((_handle, shell_label, _cwd)) => {
                        // Re-check shutdown right after `spawn_blocking` returns so a client
                        // disconnect racing `CreateProcessW` never leaves an orphaned shell or
                        // records a post-disconnect audit entry!
                        if *sh.borrow() {
                            let _ = shared_ref.shell_registry.close_one(
                                client_id,
                                shell_id,
                                Some("Session closed.".into()),
                            );
                            shared_ref.ui_notify.notify_waiters();
                            return;
                        }
                        shared_ref.record_audit_shell_started(audit_session_id, &shell_label);
                        shared_ref.ui_notify.notify_waiters();
                    }
                    Err(err) => {
                        let _ = send_ctrl_or_shutdown(
                            &err_out_tx,
                            &mut sh,
                            NativeMessage::ShellEvent(ShellEventPayload::Error {
                                shell_id,
                                message: err,
                            }),
                        )
                        .await;
                    }
                }
            });
        }
        ShellControlPayload::Resize {
            shell_id,
            cols,
            rows,
        } => {
            if !scope_allow_remote_shell || !shared.allow_remote_shell.load(Ordering::Acquire) {
                return;
            }
            if let Ok(permit) = ctrl_sem.clone().try_acquire_owned()
                && let Some(handle) = shared.shell_registry.get(client_id, shell_id)
            {
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    if let Err(err) = handle.resize(cols, rows) {
                        tracing::debug!("ConPTY resize({shell_id}, {cols}x{rows}) ignored: {err}");
                    }
                });
            }
        }
        ShellControlPayload::Close { shell_id } => {
            // `close_one` kills Job/Process synchronously (non-blocking) and dispatches
            // `ClosePseudoConsole` off-thread so Tokio never blocks and no unbounded tasks spawn.
            if shared
                .shell_registry
                .close_one(client_id, shell_id, Some("Closed by client.".into()))
            {
                shared.ui_notify.notify_waiters();
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_client_file_browser_request(
    raw_req: FileBrowserRequestPayload,
    client_capable: bool,
    scope_allow_files: bool,
    scope_allow_file_browser: bool,
    shared: &Arc<SharedHostState>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    browser_sem: &Arc<Semaphore>,
    shutdown_rx: &watch::Receiver<bool>,
) {
    if !client_capable {
        return;
    }
    let raw_id = raw_req.request_id;
    let effective_browser_allowed = scope_allow_files
        && scope_allow_file_browser
        && shared.allow_files.load(Ordering::Acquire)
        && shared.allow_file_browser.load(Ordering::Acquire);
    let req = match raw_req.validated() {
        Ok(r) => r,
        Err(err) => {
            send_ctrl_fast_or_spawn(
                ctrl_tx,
                shutdown_rx,
                NativeMessage::FileBrowserResponse(FileBrowserResponsePayload {
                    request_id: raw_id,
                    ok: false,
                    allowed: effective_browser_allowed,
                    error: Some(err),
                    ..Default::default()
                }),
            );
            return;
        }
    };

    let requires_full_browser = !matches!(
        req.op,
        FileBrowserOp::WalkFolder { base_dir: None, .. }
    );
    if !scope_allow_files || !shared.allow_files.load(Ordering::Acquire) {
        let msg = if !scope_allow_files {
            "File transfers are not permitted for this access token."
        } else {
            "File transfers are disabled by the host."
        };
        send_ctrl_fast_or_spawn(
            ctrl_tx,
            shutdown_rx,
            NativeMessage::FileBrowserResponse(FileBrowserResponsePayload {
                request_id: req.request_id,
                ok: false,
                allowed: false,
                error: Some(msg.into()),
                ..Default::default()
            }),
        );
        return;
    }
    if requires_full_browser && !effective_browser_allowed {
        let msg = if !scope_allow_file_browser {
            "Remote File Browser is only permitted for Owner access tokens."
        } else {
            "Remote File Browser is disabled on the host. Enable it in Host Card Settings."
        };
        send_ctrl_fast_or_spawn(
            ctrl_tx,
            shutdown_rx,
            NativeMessage::FileBrowserResponse(FileBrowserResponsePayload {
                request_id: req.request_id,
                ok: false,
                allowed: false,
                error: Some(msg.into()),
                ..Default::default()
            }),
        );
        return;
    }

    let Ok(permit) = browser_sem.clone().try_acquire_owned() else {
        send_ctrl_fast_or_spawn(
            ctrl_tx,
            shutdown_rx,
            NativeMessage::FileBrowserResponse(FileBrowserResponsePayload {
                request_id: req.request_id,
                ok: false,
                allowed: effective_browser_allowed,
                error: Some("Another remote file browser request is already in progress.".into()),
                ..Default::default()
            }),
        );
        return;
    };

    let shared_ref = shared.clone();
    let tx = ctrl_tx.clone();
    let mut sh = shutdown_rx.clone();
    tokio::spawn(async move {
        let _permit = permit;
        let req_id = req.request_id;
        let run_shared = shared_ref.clone();
        let resp = tokio::task::spawn_blocking(move || {
            let dir = run_shared.current_transfers_dir();
            let allow_files = scope_allow_files && run_shared.allow_files.load(Ordering::Acquire);
            let allow_browser = allow_files
                && scope_allow_file_browser
                && run_shared.allow_file_browser.load(Ordering::Acquire);
            file_browser::execute_file_browser_request(req, &dir, allow_files, allow_browser)
        })
        .await
        .unwrap_or_else(|e| FileBrowserResponsePayload {
            request_id: req_id,
            ok: false,
            allowed: false,
            error: Some(format!("Remote file browser worker failed: {e}")),
            ..Default::default()
        });

        // Anti-TOCTOU policy re-check after blocking disk walk/browse.
        let post_allow_files = scope_allow_files && shared_ref.allow_files.load(Ordering::Acquire);
        let post_allow_browser = post_allow_files
            && scope_allow_file_browser
            && shared_ref.allow_file_browser.load(Ordering::Acquire);
        let final_resp = if !post_allow_files || (requires_full_browser && !post_allow_browser) {
            FileBrowserResponsePayload {
                request_id: req_id,
                ok: false,
                allowed: post_allow_browser,
                error: Some(if !post_allow_files {
                    "File transfers were disabled by the host.".into()
                } else {
                    "Remote File Browser was disabled by the host.".into()
                }),
                ..Default::default()
            }
        } else {
            resp
        };
        let _ = send_ctrl_or_shutdown(
            &tx,
            &mut sh,
            NativeMessage::FileBrowserResponse(final_resp),
        )
        .await;
    });
}

async fn run_client_privacy_curtain_event_task(
    ctrl_tx: mpsc::Sender<NativeMessage>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut status_rx: broadcast::Receiver<PrivacyCurtainStatusPayload>,
    scope_allow_privacy_curtain: bool,
) {
    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            res = status_rx.recv() => {
                match res {
                    Ok(mut status) => {
                        if !scope_allow_privacy_curtain {
                            status.allowed = false;
                        }
                        if ctrl_tx
                            .send(NativeMessage::PrivacyCurtainStatus(status.sanitized()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

fn dispatch_client_privacy_curtain_request(
    req: PrivacyCurtainRequestPayload,
    client_capable: bool,
    shared: &Arc<SharedHostState>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
    curtain_sem: &Arc<Semaphore>,
    fast_err_sem: &Arc<Semaphore>,
) {
    if !client_capable {
        return;
    }
    let tx = ctrl_tx.clone();
    let mut sh = shutdown_rx.clone();

    if req.enabled && !shared.allow_privacy_curtain.load(Ordering::Acquire) {
        if let Ok(fast_permit) = fast_err_sem.clone().try_acquire_owned() {
            let status = shared.curtain_manager.build_status_payload(
                false,
                None,
                Some(
                    "Privacy Curtain Mode is disabled on this host. Enable \"Privacy Curtain\" in Host Card Settings."
                        .into(),
                ),
            );
            tokio::spawn(async move {
                let _permit = fast_permit;
                let _ = send_ctrl_or_shutdown(
                    &tx,
                    &mut sh,
                    NativeMessage::PrivacyCurtainStatus(status),
                )
                .await;
            });
        }
        return;
    }

    let Ok(permit) = curtain_sem.clone().try_acquire_owned() else {
        if let Ok(fast_permit) = fast_err_sem.clone().try_acquire_owned() {
            let allow = shared.allow_privacy_curtain.load(Ordering::Acquire);
            let status = shared.curtain_manager.build_status_payload(
                allow,
                None,
                Some("Another Privacy Curtain request is already in progress.".into()),
            );
            tokio::spawn(async move {
                let _permit = fast_permit;
                let _ = send_ctrl_or_shutdown(
                    &tx,
                    &mut sh,
                    NativeMessage::PrivacyCurtainStatus(status),
                )
                .await;
            });
        }
        return;
    };

    let shared_ref = shared.clone();
    tokio::spawn(async move {
        let _permit = permit;
        if req.enabled {
            let enable_shared = shared_ref.clone();
            let auto_exit_shared = shared_ref.clone();
            let lock_local = req.lock_local_input;
            let res = tokio::task::spawn_blocking(move || {
                let on_exit = Arc::new(move |reason: String| {
                    let allow_now = auto_exit_shared
                        .allow_privacy_curtain
                        .load(Ordering::Acquire);
                    let status = PrivacyCurtainStatusPayload {
                        active: false,
                        local_input_locked: false,
                        allowed: allow_now,
                        message: Some(reason),
                        error: None,
                    }
                    .sanitized();
                    let _ = auto_exit_shared.privacy_curtain_status_tx.send(status);
                    auto_exit_shared.ui_notify.notify_waiters();
                });
                enable_shared.curtain_manager.enable(lock_local, on_exit)
            })
            .await
            .map_err(|e| format!("Privacy Curtain worker failed: {e}"))
            .and_then(|r| r);

            match res {
                Ok(snap) => {
                    // Anti-TOCTOU: if host policy was disabled or host/last client disconnected
                    // concurrently while enabling, tear down immediately off the async executor.
                    if !shared_ref.allow_privacy_curtain.load(Ordering::Acquire)
                        || *sh.borrow()
                        || shared_ref.active_clients.load(Ordering::Acquire) == 0
                    {
                        let td_shared = shared_ref.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            td_shared.disable_privacy_curtain_now("Privacy Curtain disabled.")
                        })
                        .await;
                        return;
                    }
                    let msg = if !snap.active {
                        "Privacy Curtain is off."
                    } else if snap.local_input_locked {
                        "Privacy Curtain active · local keyboard & mouse locked (Ctrl+Alt+Del or Ctrl+Alt+Esc unlocks)."
                    } else {
                        "Privacy Curtain active (Ctrl+Alt+Del or Ctrl+Alt+Esc unlocks)."
                    };
                    let status = PrivacyCurtainStatusPayload {
                        active: snap.active,
                        local_input_locked: snap.local_input_locked,
                        allowed: true,
                        message: Some(msg.into()),
                        error: None,
                    }
                    .sanitized();
                    let _ = shared_ref.privacy_curtain_status_tx.send(status);
                    shared_ref.ui_notify.notify_waiters();
                }
                Err(err) => {
                    tracing::warn!("Failed enabling Privacy Curtain: {err}");
                    let allow = shared_ref.allow_privacy_curtain.load(Ordering::Acquire);
                    let status = shared_ref.curtain_manager.build_status_payload(
                        allow,
                        None,
                        Some(err),
                    );
                    let _ = send_ctrl_or_shutdown(
                        &tx,
                        &mut sh,
                        NativeMessage::PrivacyCurtainStatus(status),
                    )
                    .await;
                }
            }
        } else {
            let disable_shared = shared_ref.clone();
            let was_active = tokio::task::spawn_blocking(move || {
                disable_shared.disable_privacy_curtain_now("Privacy Curtain disabled.")
            })
            .await
            .unwrap_or(false);
            if !was_active {
                let allow = shared_ref.allow_privacy_curtain.load(Ordering::Acquire);
                let status = shared_ref.curtain_manager.build_status_payload(
                    allow,
                    Some("Privacy Curtain is off.".into()),
                    None,
                );
                let _ = send_ctrl_or_shutdown(
                    &tx,
                    &mut sh,
                    NativeMessage::PrivacyCurtainStatus(status),
                )
                .await;
            }
        }
    });
}

fn pick_monitor(monitors: &[EnumeratedMonitor], requested: u32) -> EnumeratedMonitor {
    monitors
        .iter()
        .find(|m| m.info.index == requested)
        .or_else(|| monitors.first())
        .cloned()
        .unwrap_or(EnumeratedMonitor {
            info: MonitorInfo {
                index: 0,
                name: "Display 1 (Primary)".into(),
                width: 1280,
                height: 720,
                x: 0,
                y: 0,
                primary: true,
                hdr: false,
            },
            device_name: r"\\.\DISPLAY1".into(),
            adapter_index: 0,
            output_index: 0,
        })
}

struct SecondaryCaptureSlot {
    stop_tx: watch::Sender<bool>,
    keyframe: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}

/// Reconciles active companion capture threads against the client's desired `SubscribeMonitors`
/// set while keeping `primary_idx` owned exclusively by `run_capture_thread`. Also prunes any
/// dead/finished companion slots (e.g. after monitor hot-unplug) so re-plugged displays restart
/// cleanly. Returns JoinHandles for stopped/pruned threads so the caller can await outside locks.
#[allow(clippy::too_many_arguments)]
fn reconcile_secondary_captures_with_spawner<F>(
    slots: &Arc<Mutex<HashMap<u32, SecondaryCaptureSlot>>>,
    available: &[EnumeratedMonitor],
    desired: &[u32],
    primary_idx: u32,
    known_monitors: &Arc<Mutex<Vec<MonitorInfo>>>,
    mut spawn_fn: F,
) -> Vec<tokio::task::JoinHandle<()>>
where
    F: FnMut(EnumeratedMonitor, watch::Receiver<bool>, Arc<AtomicBool>) -> tokio::task::JoinHandle<()>,
{
    *known_monitors.lock().unwrap() = available.iter().map(|m| m.info.clone()).collect();

    let mut wanted_extras: Vec<u32> = Vec::new();
    for &idx in desired {
        if idx != primary_idx
            && !wanted_extras.contains(&idx)
            && available.iter().any(|m| m.info.index == idx)
        {
            wanted_extras.push(idx);
            if wanted_extras.len()
                >= versyxdesk_core::desktop::native_proto::MAX_SUBSCRIBED_MONITORS.saturating_sub(1)
            {
                break;
            }
        }
    }

    let mut stopped_handles = Vec::new();
    let mut map = slots.lock().unwrap();
    // Prune both unsubscribed slots AND already-finished slots (e.g. after display hot-unplug/TDR)
    // so re-plugged monitors can spawn a fresh companion capture thread!
    let to_remove: Vec<u32> = map
        .iter()
        .filter(|(idx, slot)| !wanted_extras.contains(idx) || slot.task.is_finished())
        .map(|(&idx, _)| idx)
        .collect();
    for idx in to_remove {
        if let Some(slot) = map.remove(&idx) {
            let _ = slot.stop_tx.send(true);
            stopped_handles.push(slot.task);
        }
    }

    for mon_idx in wanted_extras {
        if map.contains_key(&mon_idx) {
            continue;
        }
        let Some(mon) = available.iter().find(|m| m.info.index == mon_idx).cloned() else {
            continue;
        };
        let (stop_tx, stop_rx) = watch::channel(false);
        let kf = Arc::new(AtomicBool::new(true));
        let task = spawn_fn(mon, stop_rx, kf.clone());
        map.insert(
            mon_idx,
            SecondaryCaptureSlot {
                stop_tx,
                keyframe: kf,
                task,
            },
        );
    }

    stopped_handles
}

const WRITER_FLUSH_FRESHNESS_MS: u32 = 500;

/// Packs `(conn_elapsed_ms: u32, flush_ms: u32)` into a single lock-free `AtomicU64` so primary
/// and secondary capture threads share live flush latency without clearing each other's samples
/// AND stale spikes from before an idle pause expire cleanly after 500 ms.
fn pack_writer_flush_sample(elapsed_ms: u32, flush_ms: u32) -> u64 {
    (u64::from(elapsed_ms.max(1)) << 32) | u64::from(flush_ms)
}

fn unpack_fresh_writer_flush_ms(packed: u64, now_elapsed_ms: u32) -> u32 {
    if packed == 0 {
        return 0;
    }
    let ts_ms = (packed >> 32) as u32;
    let flush_ms = packed as u32;
    if now_elapsed_ms.saturating_sub(ts_ms) <= WRITER_FLUSH_FRESHNESS_MS {
        flush_ms
    } else {
        0
    }
}

fn store_writer_flush_ms(slot: &AtomicU64, conn_epoch: Instant, flush_ms: u32) {
    let elapsed_ms = conn_epoch.elapsed().as_millis().min(u32::MAX as u128) as u32;
    slot.store(pack_writer_flush_sample(elapsed_ms, flush_ms), Ordering::Relaxed);
}

fn load_fresh_writer_flush_ms(slot: &AtomicU64, conn_epoch: Instant) -> u32 {
    let elapsed_ms = conn_epoch.elapsed().as_millis().min(u32::MAX as u128) as u32;
    unpack_fresh_writer_flush_ms(slot.load(Ordering::Relaxed), elapsed_ms)
}

/// Lock-free QUIC path congestion counters updated by the Media lane writer and sampled by the
/// primary & secondary capture threads to feed real transport signals into ABR.
#[derive(Default)]
struct HostQuicAbrMetrics {
    active: AtomicBool,
    rtt_ms: AtomicU32,
    lost_packets: AtomicU64,
    cwnd_bytes: AtomicU64,
    congestion_events: AtomicU64,
}

impl HostQuicAbrMetrics {
    fn record(&self, conn: &QuicConnection) {
        let tel = read_quic_connection_telemetry(conn);
        self.rtt_ms.store(tel.rtt_ms, Ordering::Relaxed);
        self.lost_packets.store(tel.lost_packets, Ordering::Relaxed);
        self.cwnd_bytes.store(tel.cwnd_bytes, Ordering::Relaxed);
        self.congestion_events
            .store(tel.congestion_events, Ordering::Relaxed);
        self.active.store(true, Ordering::Release);
    }
}

#[derive(Default)]
struct QuicPathAbrSampler {
    min_rtt_ms: u32,
    last_lost_packets: u64,
    last_congestion_events: u64,
    initialized: bool,
}

impl QuicPathAbrSampler {
    fn sample(&mut self, metrics: &HostQuicAbrMetrics) -> Option<video_encode::QuicPathAbrObservation> {
        if !metrics.active.load(Ordering::Acquire) {
            return None;
        }
        let rtt_ms = metrics.rtt_ms.load(Ordering::Relaxed).max(1);
        let lost = metrics.lost_packets.load(Ordering::Relaxed);
        let cong = metrics.congestion_events.load(Ordering::Relaxed);
        let cwnd_bytes = metrics.cwnd_bytes.load(Ordering::Relaxed);
        if !self.initialized {
            self.initialized = true;
            self.min_rtt_ms = rtt_ms;
            self.last_lost_packets = lost;
            self.last_congestion_events = cong;
        } else if rtt_ms < self.min_rtt_ms {
            self.min_rtt_ms = rtt_ms;
        }
        let lost_delta = lost.saturating_sub(self.last_lost_packets);
        let cong_delta = cong.saturating_sub(self.last_congestion_events);
        self.last_lost_packets = lost;
        self.last_congestion_events = cong;
        // BDP rate in kbps = (cwnd_bytes * 8 bits) / (rtt_ms ms) = cwnd_bytes * 8 / rtt_ms
        let bdp_ceiling_kbps = if cwnd_bytes > 0 {
            let kbps = cwnd_bytes.saturating_mul(8) / u64::from(rtt_ms);
            u32::try_from(kbps).ok().filter(|&v| v > 0)
        } else {
            None
        };
        Some(video_encode::QuicPathAbrObservation {
            rtt_ms,
            min_rtt_ms: self.min_rtt_ms,
            lost_packets_delta: lost_delta,
            congestion_events_delta: cong_delta,
            bdp_ceiling_kbps,
        })
    }
}

#[derive(Clone)]
struct SecondaryVideoConfig {
    host_video_caps: versyxdesk_core::desktop::video_codec::HostVideoCapabilities,
    client_video_h264_capable: bool,
    client_video_hevc_capable: bool,
    multi_monitor_video_enabled: bool,
    writer_flush_metric: Arc<AtomicU64>,
    quic_abr_metrics: Arc<HostQuicAbrMetrics>,
    conn_epoch: Instant,
    active_secondary_video_monitors: Arc<AtomicU32>,
}

/// RAII tracker keeping `active_secondary_video_monitors` exact across codec fallbacks & thread exits.
struct SecondaryVideoActiveGuard {
    counter: Arc<AtomicU32>,
    counted: bool,
}

impl SecondaryVideoActiveGuard {
    fn new(counter: Arc<AtomicU32>) -> Self {
        Self {
            counter,
            counted: false,
        }
    }

    fn set_active(&mut self, active: bool) {
        if active && !self.counted {
            self.counter.fetch_add(1, Ordering::AcqRel);
            self.counted = true;
        } else if !active && self.counted {
            self.counter.fetch_sub(1, Ordering::AcqRel);
            self.counted = false;
        }
    }
}

impl Drop for SecondaryVideoActiveGuard {
    fn drop(&mut self) {
        if self.counted {
            self.counter.fetch_sub(1, Ordering::AcqRel);
            self.counted = false;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn reconcile_secondary_captures(
    slots: &Arc<Mutex<HashMap<u32, SecondaryCaptureSlot>>>,
    available: &[EnumeratedMonitor],
    desired: &[u32],
    primary_idx: u32,
    known_monitors: &Arc<Mutex<Vec<MonitorInfo>>>,
    active_monitor_info: &Arc<Mutex<MonitorInfo>>,
    frame_tx: &mpsc::Sender<NativeMessage>,
    ctrl_tx: &mpsc::Sender<NativeMessage>,
    shutdown_rx: &watch::Receiver<bool>,
    shared: &Arc<SharedHostState>,
    video_config_rx: &watch::Receiver<Option<VideoCodecConfigPayload>>,
    secondary_video_cfg: &SecondaryVideoConfig,
    fps: u32,
    quality: u8,
) -> Vec<tokio::task::JoinHandle<()>> {
    reconcile_secondary_captures_with_spawner(
        slots,
        available,
        desired,
        primary_idx,
        known_monitors,
        |mon, stop_rx, kf_c| {
            let ftx = frame_tx.clone();
            let ctx = ctrl_tx.clone();
            let srx = shutdown_rx.clone();
            let sh = shared.clone();
            let km = known_monitors.clone();
            let ami = active_monitor_info.clone();
            let vcfg_rx = video_config_rx.clone();
            let svcfg = secondary_video_cfg.clone();
            tokio::task::spawn_blocking(move || {
                run_secondary_capture_thread(
                    mon, ftx, ctx, srx, stop_rx, sh, km, ami, kf_c, vcfg_rx, svcfg, fps, quality,
                );
            })
        },
    )
}

/// Companion capture loop for secondary subscribed monitors in single-TLS multi-monitor mode.
/// Spawned ONLY when `SubscribeMonitors` includes >1 monitor; 0% idle overhead in single-monitor mode.
/// Modern `v0.1.26+` clients (`multi_monitor_video_enabled == true`) stream zero-copy GPU H.264/HEVC
/// video + 750ms lossless LZ4 text polish independently on each secondary display; legacy `<= v0.1.25`
/// clients stay strictly on `0x10 FrameUpdate` adaptive tiles.
#[allow(clippy::too_many_arguments)]
fn run_secondary_capture_thread(
    initial_mon: EnumeratedMonitor,
    frame_tx: mpsc::Sender<NativeMessage>,
    ctrl_tx: mpsc::Sender<NativeMessage>,
    shutdown_rx: watch::Receiver<bool>,
    stop_rx: watch::Receiver<bool>,
    shared: Arc<SharedHostState>,
    known_monitors: Arc<Mutex<Vec<MonitorInfo>>>,
    active_monitor_info: Arc<Mutex<MonitorInfo>>,
    keyframe_flag: Arc<AtomicBool>,
    mut video_config_rx: watch::Receiver<Option<VideoCodecConfigPayload>>,
    video_cfg: SecondaryVideoConfig,
    fps: u32,
    quality: u8,
) {
    let target_fps = if video_cfg.multi_monitor_video_enabled {
        fps.clamp(5, 120)
    } else {
        fps.clamp(5, 60)
    };
    let frame_interval = Duration::from_micros(1_000_000 / target_fps as u64);
    let pace_timer = versyxdesk_core::desktop::video_codec::HighResTimer::new();
    let mut quic_abr_sampler = QuicPathAbrSampler::default();
    let mon_idx = initial_mon.info.index;

    let mut desktop_tracker = InputDesktopTracker::new();
    let _ = desktop_tracker.sync_to_input_desktop();
    let mut last_desktop_check = Instant::now();

    let mut video_session = video_cfg.multi_monitor_video_enabled.then(|| {
        video_encode::HostVideoSession::new(
            video_cfg.host_video_caps.clone(),
            video_cfg.client_video_h264_capable,
            video_cfg.client_video_hevc_capable,
            target_fps,
        )
    });
    let mut active_video_guard =
        SecondaryVideoActiveGuard::new(video_cfg.active_secondary_video_monitors.clone());
    let mut fallback_tile_scratch = TileEncodeScratch::default();

    let mut current_mon = initial_mon;
    let mut capturer = DesktopCapturer::open_quiet(&current_mon);
    let initial_cfg = *video_config_rx.borrow_and_update();
    if let Some(cfg) = initial_cfg
        && let Some(ref mut vs) = video_session
    {
        let _ = vs.reconfigure(cfg);
    }
    let mut active_hdr_tone_map = initial_cfg.map(|c| c.hdr_tone_map).unwrap_or_default();
    let _ = capturer.set_hdr_tone_map(active_hdr_tone_map);
    if let Some(ref mut vs) = video_session {
        vs.set_hdr_active(capturer.is_hdr_active());
        active_video_guard.set_active(vs.is_video_active());
    }

    let mut last_dxgi_retry = Instant::now();
    let mut dxgi_disabled_for_format = false;
    let mut frame_seq: u64 = 0;
    let mut has_emitted_full_frame = false;
    let mut user_paused_notice_sent = false;
    let mut paused_notice_sent = false;
    let mut seen_display_gen = shared.display_reinit_gen.load(Ordering::Acquire);
    let mut next_frame_deadline = Instant::now();
    let mut last_video_mode_switch: Option<Instant> = None;
    let mut deferred_video_cfg: Option<VideoCodecConfigPayload> = None;

    while !*shutdown_rx.borrow() && !*stop_rx.borrow() {
        if video_config_rx.has_changed().unwrap_or(false)
            && let Some(new_cfg) = *video_config_rx.borrow_and_update()
        {
            active_hdr_tone_map = new_cfg.hdr_tone_map;
            deferred_video_cfg = Some(new_cfg);
        }
        if let Some(pending_cfg) = deferred_video_cfg
            && last_video_mode_switch.is_none_or(|t| t.elapsed() >= Duration::from_millis(250))
        {
            deferred_video_cfg = None;
            if let Some(ref mut vs) = video_session
                && vs.reconfigure(pending_cfg)
            {
                last_video_mode_switch = Some(Instant::now());
                has_emitted_full_frame = false;
                keyframe_flag.store(true, Ordering::SeqCst);
            }
        }

        let cur_display_gen = shared.display_reinit_gen.load(Ordering::Acquire);
        if cur_display_gen != seen_display_gen {
            seen_display_gen = cur_display_gen;
            if let Some(ref mut vs) = video_session {
                vs.reset_encoder();
            }
            has_emitted_full_frame = false;
            drop(capturer);
            let mons = enumerate_monitors();
            let mons_info: Vec<MonitorInfo> = mons.iter().map(|m| m.info.clone()).collect();
            *known_monitors.lock().unwrap() = mons_info.clone();
            let Some(next_mon) = mons.into_iter().find(|m| m.info.index == mon_idx) else {
                let primary = active_monitor_info.lock().unwrap().clone();
                let _ = ctrl_tx.blocking_send(NativeMessage::MonitorsChanged(
                    MonitorsChangedPayload {
                        monitors: mons_info,
                        active_monitor: primary.index,
                        width: primary.width,
                        height: primary.height,
                    },
                ));
                return;
            };
            current_mon = next_mon;
            dxgi_disabled_for_format = false;
            capturer = DesktopCapturer::open_quiet(&current_mon);
            keyframe_flag.store(true, Ordering::SeqCst);
            paused_notice_sent = false;
            let primary = active_monitor_info.lock().unwrap().clone();
            let _ = ctrl_tx.blocking_send(NativeMessage::MonitorsChanged(
                MonitorsChangedPayload {
                    monitors: mons_info,
                    active_monitor: primary.index,
                    width: primary.width,
                    height: primary.height,
                },
            ));
        }
        if last_desktop_check.elapsed() >= Duration::from_millis(250) {
            last_desktop_check = Instant::now();
            if let Ok(true) = desktop_tracker.sync_to_input_desktop() {
                if let Some(ref mut vs) = video_session {
                    vs.reset_encoder();
                }
                has_emitted_full_frame = false;
                drop(capturer);
                let mons = enumerate_monitors();
                if let Some(m) = mons.into_iter().find(|m| m.info.index == mon_idx) {
                    current_mon = m;
                }
                capturer = DesktopCapturer::open_quiet(&current_mon);
                keyframe_flag.store(true, Ordering::SeqCst);
                paused_notice_sent = false;
            }
        }

        if shared.pause_screen.load(Ordering::Relaxed) {
            if !user_paused_notice_sent {
                user_paused_notice_sent = true;
                frame_seq = frame_seq.wrapping_add(1);
                if let Some(placeholder) = render_paused_desktop_frame(
                    frame_seq,
                    current_mon.info.index,
                    current_mon.info.width,
                    current_mon.info.height,
                ) && frame_tx
                    .blocking_send(NativeMessage::FrameUpdate(placeholder))
                    .is_err()
                {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(80));
            continue;
        } else if user_paused_notice_sent {
            user_paused_notice_sent = false;
            if let Some(ref mut vs) = video_session {
                vs.reset_encoder();
            }
            has_emitted_full_frame = false;
            keyframe_flag.store(true, Ordering::SeqCst);
        }

        let now = Instant::now();
        if now < next_frame_deadline && !keyframe_flag.load(Ordering::Relaxed) {
            let wait = (next_frame_deadline - now).min(Duration::from_millis(25));
            pace_timer.sleep(wait);
            continue;
        }
        let eff_fps = video_session
            .as_mut()
            .map_or(target_fps, |vs| vs.effective_target_fps())
            .max(1);
        let cur_frame_interval = if eff_fps == target_fps {
            frame_interval
        } else {
            Duration::from_micros(1_000_000 / eff_fps as u64)
        };
        let frame_timeout_ms = (1000 / eff_fps).clamp(8, 50);
        // Monotonic frame pacing avoids cumulative drift; reset only if >1 frame behind.
        if next_frame_deadline + cur_frame_interval < now {
            next_frame_deadline = now + cur_frame_interval;
        } else {
            next_frame_deadline += cur_frame_interval;
        }

        if !dxgi_disabled_for_format
            && !desktop_tracker.is_secure_desktop()
            && capturer.backend_name() == "GDI"
            && last_dxgi_retry.elapsed() >= Duration::from_secs(5)
        {
            last_dxgi_retry = Instant::now();
            let mons = enumerate_monitors();
            if let Some(m) = mons.into_iter().find(|m| m.info.index == mon_idx) {
                current_mon = m;
                let upgraded = DesktopCapturer::open_quiet(&current_mon);
                if upgraded.is_dxgi() {
                    if let Some(ref mut vs) = video_session {
                        vs.reset_encoder();
                    }
                    has_emitted_full_frame = false;
                    capturer = upgraded;
                    keyframe_flag.store(true, Ordering::SeqCst);
                }
            }
        }

        if capturer.set_hdr_tone_map(active_hdr_tone_map) {
            has_emitted_full_frame = false;
            keyframe_flag.store(true, Ordering::SeqCst);
        }
        if let Some(ref mut vs) = video_session {
            vs.set_hdr_active(capturer.is_hdr_active());
            active_video_guard.set_active(vs.is_video_active());
        } else {
            active_video_guard.set_active(false);
        }

        if *shutdown_rx.borrow() || *stop_rx.borrow() {
            break;
        }
        let force_kf = keyframe_flag.swap(false, Ordering::SeqCst)
            || video_session
                .as_ref()
                .is_some_and(|vs| vs.has_pending_keyframe());
        let next_seq = frame_seq.wrapping_add(1);

        let capture_step_err: Option<CaptureError> = if let Some(ref mut vs) = video_session
            && vs.is_video_active()
        {
            let mut produced_video: Option<(
                versyxdesk_core::desktop::native_proto::ActiveVideoCodec,
                u32,
                u32,
                Vec<video_encode::EncodedVideoUnit>,
            )> = None;
            let mut degraded_tile_frame: Option<NativeFrameUpdate> = None;

            let track_hybrid_baseline = vs.lossless_text_refinement_enabled();
            let lossless_dirty_seq = (track_hybrid_baseline
                && has_emitted_full_frame
                && !force_kf)
                .then_some(next_seq);
            let small_dirty_budget = small_dirty_max_wire_bytes(vs.target_bitrate_kbps());

            #[cfg(target_os = "windows")]
            let cap_res = {
                let d3d11_dev = capturer.d3d11_device();
                let try_zc = vs.prefers_zero_copy_gpu(d3d11_dev.is_some());
                capturer.capture_for_video_gpu(
                    frame_timeout_ms,
                    force_kf,
                    false,
                    lossless_dirty_seq,
                    track_hybrid_baseline,
                    small_dirty_budget,
                    try_zc,
                    |frame, w, h, is_kf| match frame {
                        crate::capture::VideoCaptureFrame::GpuTexture(gpu_tex) => {
                            let Some(ref dev) = d3d11_dev else {
                                return false;
                            };
                            match vs.encode_gpu_texture_with_fallback(gpu_tex, w, h, is_kf, dev) {
                                Ok(Some((codec, units))) => {
                                    produced_video = Some((codec, w, h, units));
                                    true
                                }
                                Ok(None) => true,
                                Err(()) => false,
                            }
                        }
                        crate::capture::VideoCaptureFrame::CpuBgra { bgra, row_pitch } => {
                            if let Some((codec, units)) = vs.encode_frame_with_fallback_d3d11(
                                bgra,
                                row_pitch,
                                w,
                                h,
                                is_kf,
                                d3d11_dev.as_ref(),
                            ) {
                                produced_video = Some((codec, w, h, units));
                            } else if !vs.is_video_active()
                                && let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                                    bgra,
                                    row_pitch,
                                    w,
                                    h,
                                    0,
                                    0,
                                    w,
                                    h,
                                    quality,
                                    &mut fallback_tile_scratch,
                                )
                            {
                                degraded_tile_frame = Some(NativeFrameUpdate {
                                    seq: next_seq,
                                    width: w,
                                    height: h,
                                    monitor_index: mon_idx,
                                    moves: Vec::new(),
                                    tiles: vec![tile],
                                });
                            }
                            true
                        }
                    },
                )
            };
            #[cfg(not(target_os = "windows"))]
            let cap_res = capturer.capture_for_video(
                frame_timeout_ms,
                force_kf,
                false,
                lossless_dirty_seq,
                track_hybrid_baseline,
                small_dirty_budget,
                |bgra, row_pitch, w, h, is_kf| {
                    if let Some((codec, units)) =
                        vs.encode_frame_with_fallback(bgra, row_pitch, w, h, is_kf)
                    {
                        produced_video = Some((codec, w, h, units));
                    } else if !vs.is_video_active()
                        && let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                            bgra,
                            row_pitch,
                            w,
                            h,
                            0,
                            0,
                            w,
                            h,
                            quality,
                            &mut fallback_tile_scratch,
                        )
                    {
                        degraded_tile_frame = Some(NativeFrameUpdate {
                            seq: next_seq,
                            width: w,
                            height: h,
                            monitor_index: mon_idx,
                            moves: Vec::new(),
                            tiles: vec![tile],
                        });
                    }
                },
            );

            match cap_res {
                Ok((_, small_lossless_dirty)) => {
                    vs.set_hdr_active(capturer.is_hdr_active());
                    active_video_guard.set_active(vs.is_video_active());
                    if produced_video.is_none()
                        && let Some(drained) = vs.drain_pending_outputs()
                    {
                        produced_video = Some(drained);
                    }
                    let mut emitted_video = false;
                    if let Some((codec, w, h, units)) = produced_video {
                        paused_notice_sent = false;
                        let mut channel_closed = false;
                        let mut sent_unit = false;
                        for unit in units {
                            frame_seq = frame_seq.wrapping_add(1);
                            let vf = NativeVideoFrame {
                                seq: frame_seq,
                                monitor_index: mon_idx,
                                width: w,
                                height: h,
                                codec,
                                is_keyframe: unit.is_keyframe,
                                bitrate_kbps: vs.target_bitrate_kbps(),
                                data: unit.data,
                            };
                            let send_t0 = Instant::now();
                            if frame_tx.blocking_send(NativeMessage::VideoFrame(vf)).is_err() {
                                channel_closed = true;
                                break;
                            }
                            sent_unit = true;
                            let wait_ms = send_t0.elapsed().as_millis().min(u32::MAX as u128) as u32;
                            let flush_ms = load_fresh_writer_flush_ms(
                                &video_cfg.writer_flush_metric,
                                video_cfg.conn_epoch,
                            );
                            let latency_ms = wait_ms.max(flush_ms);
                            let congested = u32::from(wait_ms >= 80);
                            let quic_obs = quic_abr_sampler.sample(&video_cfg.quic_abr_metrics);
                            vs.tick_abr_with_quic(Instant::now(), latency_ms, congested, quic_obs);
                        }
                        if channel_closed {
                            break;
                        }
                        if sent_unit {
                            has_emitted_full_frame = true;
                            emitted_video = true;
                        }
                    }
                    if let Some(mut tile_payload) = small_lossless_dirty {
                        paused_notice_sent = false;
                        let tile_seq = frame_seq.wrapping_add(1);
                        tile_payload.seq = tile_seq;
                        let payload = if vs.lossless_tracker.should_emit_polish_with_debounce(
                            Instant::now(),
                            vs.lossless_text_refinement_enabled(),
                            vs.lossless_refinement_debounce(),
                        ) {
                            vs.lossless_tracker.on_polish_sent();
                            match polish_max_wire_bytes(
                                vs.target_bitrate_kbps(),
                                vs.is_low_bandwidth_profile(),
                            )
                            .and_then(|cap| capturer.encode_last_frame_lossless_lz4(tile_seq, cap))
                            {
                                Some(polish) => {
                                    has_emitted_full_frame = true;
                                    polish
                                }
                                None => tile_payload,
                            }
                        } else {
                            tile_payload
                        };
                        frame_seq = tile_seq;
                        if frame_tx.blocking_send(NativeMessage::FrameUpdate(payload)).is_err() {
                            break;
                        }
                    } else if !emitted_video
                        && let Some(tile_payload) = degraded_tile_frame
                    {
                        paused_notice_sent = false;
                        frame_seq = next_seq;
                        if frame_tx
                            .blocking_send(NativeMessage::FrameUpdate(tile_payload))
                            .is_err()
                        {
                            break;
                        }
                        has_emitted_full_frame = true;
                    } else if !emitted_video
                        && vs.lossless_tracker.should_emit_polish_with_debounce(
                            Instant::now(),
                            vs.lossless_text_refinement_enabled(),
                            vs.lossless_refinement_debounce(),
                        )
                    {
                        vs.lossless_tracker.on_polish_sent();
                        if let Some(cap) = polish_max_wire_bytes(
                            vs.target_bitrate_kbps(),
                            vs.is_low_bandwidth_profile(),
                        ) && let Some(polish) =
                            capturer.encode_last_frame_lossless_lz4(next_seq, cap)
                        {
                            frame_seq = next_seq;
                            if frame_tx.blocking_send(NativeMessage::FrameUpdate(polish)).is_err() {
                                break;
                            }
                            has_emitted_full_frame = true;
                        }
                    }
                    None
                }
                Err(err) => Some(err),
            }
        } else {
            // Pass `cursor_shape_capable = false` on secondary capture threads — global cursor shapes
            // are already emitted once by the primary capture thread!
            match capturer.capture_frame(next_seq, frame_timeout_ms, quality, force_kf, false) {
                Ok(out) => {
                    if let Some((payload, _)) = out.frame {
                        paused_notice_sent = false;
                        frame_seq = next_seq;
                        if frame_tx.blocking_send(NativeMessage::FrameUpdate(payload)).is_err() {
                            break;
                        }
                    }
                    None
                }
                Err(err) => Some(err),
            }
        };

        if let Some(err) = capture_step_err {
            if let Some(ref mut vs) = video_session {
                vs.reset_encoder();
            }
            has_emitted_full_frame = false;
            match err {
                CaptureError::FallbackToGdi(_) => {
                    dxgi_disabled_for_format = true;
                    capturer = DesktopCapturer::open_gdi(&current_mon);
                    keyframe_flag.store(true, Ordering::SeqCst);
                }
                CaptureError::PromoteToDxgi => {
                    if *shutdown_rx.borrow() || *stop_rx.borrow() {
                        break;
                    }
                    drop(capturer);
                    if shared.display_manager.is_mode_change_recent()
                        || shared.display_reinit_gen.load(Ordering::Acquire) != seen_display_gen
                    {
                        for _ in 0..2 {
                            if *shutdown_rx.borrow() || *stop_rx.borrow() {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(40));
                        }
                    }
                    if *shutdown_rx.borrow() || *stop_rx.borrow() {
                        return;
                    }
                    let _ = desktop_tracker.sync_to_input_desktop();
                    let mons = enumerate_monitors();
                    let mons_info: Vec<MonitorInfo> = mons.iter().map(|m| m.info.clone()).collect();
                    *known_monitors.lock().unwrap() = mons_info.clone();
                    let Some(next_mon) = mons.into_iter().find(|m| m.info.index == mon_idx) else {
                        let primary = active_monitor_info.lock().unwrap().clone();
                        let _ = ctrl_tx.blocking_send(NativeMessage::MonitorsChanged(
                            MonitorsChangedPayload {
                                monitors: mons_info,
                                active_monitor: primary.index,
                                width: primary.width,
                                height: primary.height,
                            },
                        ));
                        return;
                    };
                    let geom_changed = next_mon.info.width != current_mon.info.width
                        || next_mon.info.height != current_mon.info.height
                        || next_mon.info.x != current_mon.info.x
                        || next_mon.info.y != current_mon.info.y
                        || next_mon.info.primary != current_mon.info.primary
                        || next_mon.info.hdr != current_mon.info.hdr
                        || next_mon.info.name != current_mon.info.name;
                    current_mon = next_mon;
                    seen_display_gen = shared.display_reinit_gen.load(Ordering::Acquire);
                    dxgi_disabled_for_format = false;
                    last_dxgi_retry = Instant::now();
                    capturer = DesktopCapturer::open_quiet(&current_mon);
                    keyframe_flag.store(true, Ordering::SeqCst);
                    paused_notice_sent = false;
                    if geom_changed {
                        let primary = active_monitor_info.lock().unwrap().clone();
                        let _ = ctrl_tx.blocking_send(NativeMessage::MonitorsChanged(
                            MonitorsChangedPayload {
                                monitors: mons_info,
                                active_monitor: primary.index,
                                width: primary.width,
                                height: primary.height,
                            },
                        ));
                    }
                }
                CaptureError::ReinitRequired(_) => {
                    if *shutdown_rx.borrow() || *stop_rx.borrow() {
                        break;
                    }
                    let mode_transition = shared.display_manager.is_mode_change_recent()
                        || shared.display_reinit_gen.load(Ordering::Acquire) != seen_display_gen;
                    if !mode_transition && !paused_notice_sent {
                        frame_seq = frame_seq.wrapping_add(1);
                        if let Some(placeholder) = render_paused_desktop_frame(
                            frame_seq,
                            current_mon.info.index,
                            current_mon.info.width,
                            current_mon.info.height,
                        ) && frame_tx
                            .blocking_send(NativeMessage::FrameUpdate(placeholder))
                            .is_err()
                        {
                            break;
                        }
                        paused_notice_sent = true;
                    }
                    let chunks = if mode_transition { 2 } else { 8 };
                    for _ in 0..chunks {
                        if *shutdown_rx.borrow() || *stop_rx.borrow() {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    drop(capturer);
                    if *shutdown_rx.borrow() || *stop_rx.borrow() {
                        return;
                    }
                    let _ = desktop_tracker.sync_to_input_desktop();
                    let mons = enumerate_monitors();
                    let mons_info: Vec<MonitorInfo> = mons.iter().map(|m| m.info.clone()).collect();
                    *known_monitors.lock().unwrap() = mons_info.clone();
                    let Some(next_mon) = mons.into_iter().find(|m| m.info.index == mon_idx) else {
                        // Monitor was hot-unplugged: inform client and stop streaming cleanly.
                        let primary = active_monitor_info.lock().unwrap().clone();
                        let _ = ctrl_tx.blocking_send(NativeMessage::MonitorsChanged(
                            MonitorsChangedPayload {
                                monitors: mons_info,
                                active_monitor: primary.index,
                                width: primary.width,
                                height: primary.height,
                            },
                        ));
                        return;
                    };
                    let geom_changed = next_mon.info.width != current_mon.info.width
                        || next_mon.info.height != current_mon.info.height
                        || next_mon.info.x != current_mon.info.x
                        || next_mon.info.y != current_mon.info.y
                        || next_mon.info.primary != current_mon.info.primary
                        || next_mon.info.hdr != current_mon.info.hdr
                        || next_mon.info.name != current_mon.info.name;
                    current_mon = next_mon;
                    capturer = DesktopCapturer::open_quiet(&current_mon);
                    keyframe_flag.store(true, Ordering::SeqCst);
                    if geom_changed {
                        let primary = active_monitor_info.lock().unwrap().clone();
                        let _ = ctrl_tx.blocking_send(NativeMessage::MonitorsChanged(
                            MonitorsChangedPayload {
                                monitors: mons_info,
                                active_monitor: primary.index,
                                width: primary.width,
                                height: primary.height,
                            },
                        ));
                    }
                }
            }
        }
    }
}

fn effective_primary_monitor(primary_mon_rx: &mut watch::Receiver<(u64, u32)>) -> u32 {
    primary_mon_rx.borrow_and_update().1
}

fn monitors_topology_changed(prev: &[MonitorInfo], next: &[MonitorInfo]) -> bool {
    prev.len() != next.len()
        || prev.iter().zip(next.iter()).any(|(a, b)| {
            a.index != b.index
                || a.width != b.width
                || a.height != b.height
                || a.x != b.x
                || a.y != b.y
                || a.primary != b.primary
                || a.hdr != b.hdr
                || a.name != b.name
        })
}

fn signal_stop_colliding_secondary(
    secondary_captures: &Arc<Mutex<HashMap<u32, SecondaryCaptureSlot>>>,
    monitor_index: u32,
    shutdown_rx: &watch::Receiver<bool>,
) {
    let had_slot = if let Ok(map) = secondary_captures.lock()
        && let Some(slot) = map.get(&monitor_index)
    {
        let _ = slot.stop_tx.send(true);
        true
    } else {
        false
    };
    if !had_slot {
        return;
    }
    // Wait briefly (up to ~100ms) for the secondary thread to exit AcquireNextFrame and release
    // its DXGI IDXGIOutputDuplication so primary capture acquires DXGI immediately on first try.
    for _ in 0..10 {
        if *shutdown_rx.borrow() {
            break;
        }
        let finished = secondary_captures
            .lock()
            .ok()
            .and_then(|map| map.get(&monitor_index).map(|s| s.task.is_finished()))
            .unwrap_or(true);
        if finished {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[allow(clippy::too_many_arguments)]
fn run_capture_thread(
    frame_tx: mpsc::Sender<NativeMessage>,
    ctrl_tx: mpsc::Sender<NativeMessage>,
    shutdown_rx: watch::Receiver<bool>,
    shared: Arc<SharedHostState>,
    active_monitor_idx: Arc<AtomicU32>,
    active_monitor_info: Arc<Mutex<MonitorInfo>>,
    primary_mon_tx: watch::Sender<(u64, u32)>,
    known_monitors: Arc<Mutex<Vec<MonitorInfo>>>,
    secondary_captures: Arc<Mutex<HashMap<u32, SecondaryCaptureSlot>>>,
    keyframe_flag: Arc<AtomicBool>,
    fps: u32,
    quality: u8,
    cursor_shape_capable: bool,
    host_video_caps: versyxdesk_core::desktop::video_codec::HostVideoCapabilities,
    client_video_h264_capable: bool,
    client_video_hevc_capable: bool,
    mut video_config_rx: watch::Receiver<Option<VideoCodecConfigPayload>>,
    writer_flush_metric: Arc<AtomicU64>,
    quic_abr_metrics: Arc<HostQuicAbrMetrics>,
    conn_epoch: Instant,
    active_secondary_video_monitors: Arc<AtomicU32>,
) {
    let mut primary_switch_gen: u64 = 0;
    let target_fps = fps.clamp(5, 120);
    let frame_interval = Duration::from_micros(1_000_000 / target_fps as u64);
    let pace_timer = versyxdesk_core::desktop::video_codec::HighResTimer::new();
    let mut quic_abr_sampler = QuicPathAbrSampler::default();
    let mut video_session = video_encode::HostVideoSession::new(
        host_video_caps,
        client_video_h264_capable,
        client_video_hevc_capable,
        target_fps,
    );
    let mut fallback_tile_scratch = TileEncodeScratch::default();

    // Attach this dedicated capture thread to the active Windows input desktop (`Default` or
    // `Winlogon` for UAC / Lock Screen) before initializing DXGI / GDI.
    let mut desktop_tracker = InputDesktopTracker::new();
    if desktop_tracker.sync_to_input_desktop().is_ok() {
        shared.set_active_desktop_name(desktop_tracker.current_desktop_name());
    }
    let mut last_desktop_check = Instant::now();

    let mut monitors = enumerate_monitors();
    let mut current_idx = active_monitor_idx.load(Ordering::SeqCst);
    let mut current_mon = pick_monitor(&monitors, current_idx);
    current_idx = current_mon.info.index;
    active_monitor_idx.store(current_idx, Ordering::SeqCst);
    *active_monitor_info.lock().unwrap() = current_mon.info.clone();
    let _ = primary_mon_tx.send((primary_switch_gen, current_idx));

    let mut capturer = DesktopCapturer::open(&current_mon);
    video_session.set_hdr_active(capturer.is_hdr_active());
    let mut last_dxgi_retry = Instant::now();
    let mut dxgi_disabled_for_format = false;
    let mut frame_seq: u64 = 0;
    let mut has_emitted_full_frame = false;
    let mut paused_notice_sent = false;
    let mut user_paused_notice_sent = false;
    let mut consecutive_secure_reinits: u32 = 0;
    let mut seen_display_gen = shared.display_reinit_gen.load(Ordering::Acquire);
    let mut next_frame_deadline = Instant::now();
    let mut last_video_mode_switch: Option<Instant> = None;
    let mut deferred_video_cfg: Option<versyxdesk_core::desktop::native_proto::VideoCodecConfigPayload> = None;

    while !*shutdown_rx.borrow() {
        // Apply any live client `0x34 VideoCodecConfig` changes with 250 ms debounce on encoder
        // mode switches so alternating spam cannot thrash GPU Media Foundation teardown/recreate.
        if video_config_rx.has_changed().unwrap_or(false)
            && let Some(new_cfg) = *video_config_rx.borrow_and_update()
        {
            deferred_video_cfg = Some(new_cfg);
        }
        if let Some(pending_cfg) = deferred_video_cfg {
            let can_apply_now = last_video_mode_switch
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(250));
            if can_apply_now {
                deferred_video_cfg = None;
                if video_session.reconfigure(pending_cfg) {
                    last_video_mode_switch = Some(Instant::now());
                    has_emitted_full_frame = false;
                    keyframe_flag.store(true, Ordering::SeqCst);
                }
            }
        }
        if video_session.client_supports_video()
            && let Some(status) = video_session.take_status_if_dirty()
            && ctrl_tx
                .blocking_send(NativeMessage::VideoCodecStatus(status))
                .is_err()
        {
            break;
        }

        let cur_display_gen = shared.display_reinit_gen.load(Ordering::Acquire);
        if cur_display_gen != seen_display_gen {
            seen_display_gen = cur_display_gen;
            video_session.reset_encoder();
            has_emitted_full_frame = false;
            drop(capturer);
            monitors = enumerate_monitors();
            let mons_info: Vec<MonitorInfo> = monitors.iter().map(|m| m.info.clone()).collect();
            *known_monitors.lock().unwrap() = mons_info.clone();
            current_mon = pick_monitor(&monitors, current_idx);
            let prev_idx = current_idx;
            current_idx = current_mon.info.index;
            *active_monitor_info.lock().unwrap() = current_mon.info.clone();
            if current_idx != prev_idx {
                signal_stop_colliding_secondary(&secondary_captures, current_idx, &shutdown_rx);
                active_monitor_idx.store(current_idx, Ordering::SeqCst);
                primary_switch_gen = primary_switch_gen.wrapping_add(1);
                let _ = primary_mon_tx.send((primary_switch_gen, current_idx));
            }
            dxgi_disabled_for_format = false;
            capturer = DesktopCapturer::open_quiet(&current_mon);
            video_session.set_hdr_active(capturer.is_hdr_active());
            keyframe_flag.store(true, Ordering::SeqCst);
            paused_notice_sent = false;
            let msg = NativeMessage::MonitorsChanged(MonitorsChangedPayload {
                monitors: mons_info,
                active_monitor: current_idx,
                width: current_mon.info.width,
                height: current_mon.info.height,
            });
            if ctrl_tx.blocking_send(msg).is_err() {
                break;
            }
        }
        // Proactively detect Windows desktop transitions (Default <-> Winlogon UAC / Lock Screen)
        // when running as SYSTEM so we reattach DXGI/GDI within milliseconds without pausing!
        if last_desktop_check.elapsed() >= Duration::from_millis(250) {
            last_desktop_check = Instant::now();
            if let Ok(true) = desktop_tracker.sync_to_input_desktop() {
                let dname = desktop_tracker.current_desktop_name().to_string();
                shared.set_active_desktop_name(&dname);
                tracing::info!("Capture thread switched to Windows input desktop '{dname}'");
                // Drop previous DXGI duplication BEFORE opening on the new desktop.
                video_session.reset_encoder();
                has_emitted_full_frame = false;
                drop(capturer);
                monitors = enumerate_monitors();
                *known_monitors.lock().unwrap() = monitors.iter().map(|m| m.info.clone()).collect();
                current_mon = pick_monitor(&monitors, current_idx);
                let prev_idx = current_idx;
                current_idx = current_mon.info.index;
                *active_monitor_info.lock().unwrap() = current_mon.info.clone();
                if current_idx != prev_idx {
                    signal_stop_colliding_secondary(&secondary_captures, current_idx, &shutdown_rx);
                    active_monitor_idx.store(current_idx, Ordering::SeqCst);
                    primary_switch_gen = primary_switch_gen.wrapping_add(1);
                    let _ = primary_mon_tx.send((primary_switch_gen, current_idx));
                }
                capturer = DesktopCapturer::open_quiet(&current_mon);
                keyframe_flag.store(true, Ordering::SeqCst);
                paused_notice_sent = false;
            }
        }
        // Check if client requested a different monitor (honored even while `pause_screen` is
        // active so `SelectMonitor` never stalls waiting on the pause loop or leaks DXGI ownership).
        let wanted_idx = active_monitor_idx.load(Ordering::SeqCst);
        if wanted_idx != current_idx {
            // Explicitly drop the previous DXGI OutputDuplication BEFORE opening the new monitor
            // and BEFORE waking `reader_task` to spawn a companion thread on the old primary!
            video_session.reset_encoder();
            has_emitted_full_frame = false;
            drop(capturer);
            monitors = enumerate_monitors();
            *known_monitors.lock().unwrap() = monitors.iter().map(|m| m.info.clone()).collect();
            current_mon = pick_monitor(&monitors, wanted_idx);
            current_idx = current_mon.info.index;
            active_monitor_idx.store(current_idx, Ordering::SeqCst);
            *active_monitor_info.lock().unwrap() = current_mon.info.clone();
            dxgi_disabled_for_format = false;
            capturer = DesktopCapturer::open(&current_mon);
            video_session.set_hdr_active(capturer.is_hdr_active());
            keyframe_flag.store(true, Ordering::SeqCst);
            paused_notice_sent = false;
            user_paused_notice_sent = false;
            primary_switch_gen = primary_switch_gen.wrapping_add(1);
            let _ = primary_mon_tx.send((primary_switch_gen, current_idx));

            let msg = NativeMessage::MonitorsChanged(MonitorsChangedPayload {
                monitors: monitors.iter().map(|m| m.info.clone()).collect(),
                active_monitor: current_idx,
                width: current_mon.info.width,
                height: current_mon.info.height,
            });
            if ctrl_tx.blocking_send(msg).is_err() {
                break;
            }
        }
        // Host-side Pause Screen permission toggle (instant privacy shield without disconnecting)
        if shared.pause_screen.load(Ordering::Relaxed) {
            if !user_paused_notice_sent {
                user_paused_notice_sent = true;
                if cursor_shape_capable {
                    capturer.invalidate_cursor_cache();
                    if ctrl_tx
                        .blocking_send(NativeMessage::CursorShapeUpdate(
                            build_standard_cursor_update(true, StandardCursorKind::Arrow),
                        ))
                        .is_err()
                    {
                        break;
                    }
                }
                frame_seq = frame_seq.wrapping_add(1);
                if let Some(placeholder) = render_paused_desktop_frame(
                    frame_seq,
                    current_mon.info.index,
                    current_mon.info.width,
                    current_mon.info.height,
                ) && frame_tx
                    .blocking_send(NativeMessage::FrameUpdate(placeholder))
                    .is_err()
                {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(80));
            continue;
        } else if user_paused_notice_sent {
            user_paused_notice_sent = false;
            video_session.reset_encoder();
            has_emitted_full_frame = false;
            keyframe_flag.store(true, Ordering::SeqCst);
        }

        // Real sub-ms FPS pacer so 144Hz/240Hz displays never spin past target FPS and 60 FPS
        // pacing never quantizes to Windows' 15.6 ms system clock tick.
        let now = Instant::now();
        if now < next_frame_deadline && !keyframe_flag.load(Ordering::Relaxed) {
            let wait = (next_frame_deadline - now).min(Duration::from_millis(25));
            pace_timer.sleep(wait);
            continue;
        }
        let eff_fps = video_session.effective_target_fps().max(1);
        let cur_frame_interval = if eff_fps == target_fps {
            frame_interval
        } else {
            Duration::from_micros(1_000_000 / eff_fps as u64)
        };
        let frame_timeout_ms = (1000 / eff_fps).clamp(8, 50);
        // Monotonic frame pacing avoids cumulative drift; reset only if >1 frame behind.
        if next_frame_deadline + cur_frame_interval < now {
            next_frame_deadline = now + cur_frame_interval;
        } else {
            next_frame_deadline += cur_frame_interval;
        }

        // Periodically try upgrading GDI fallback back to DXGI once back on Default desktop
        if !dxgi_disabled_for_format
            && !desktop_tracker.is_secure_desktop()
            && capturer.backend_name() == "GDI"
            && last_dxgi_retry.elapsed() >= Duration::from_secs(5)
        {
            last_dxgi_retry = Instant::now();
            monitors = enumerate_monitors();
            *known_monitors.lock().unwrap() = monitors.iter().map(|m| m.info.clone()).collect();
            current_mon = pick_monitor(&monitors, current_idx);
            let upgraded = DesktopCapturer::open_quiet(&current_mon);
            if upgraded.is_dxgi() {
                tracing::info!(
                    "Upgraded capture back to {} ({}×{})",
                    upgraded.backend_name(),
                    current_mon.info.width,
                    current_mon.info.height
                );
                video_session.reset_encoder();
                has_emitted_full_frame = false;
                capturer = upgraded;
                keyframe_flag.store(true, Ordering::SeqCst);
            }
        }

        // Sync the active capturer's HDR tone-mapping operator AFTER all mid-loop `open*`
        // recreations (display resize, desktop switch, SelectMonitor, GDI->DXGI upgrade) so the
        // very first keyframe on a newly opened capturer always uses the operator requested by the
        // client rather than default `Aces`.
        if capturer.set_hdr_tone_map(video_session.hdr_tone_map()) {
            has_emitted_full_frame = false;
            keyframe_flag.store(true, Ordering::SeqCst);
        }
        video_session.set_hdr_active(capturer.is_hdr_active());
        video_session.set_active_video_monitors(
            u32::from(video_session.is_video_active())
                + active_secondary_video_monitors.load(Ordering::Acquire),
        );
        if video_session.client_supports_video()
            && let Some(status) = video_session.take_status_if_dirty()
            && ctrl_tx
                .blocking_send(NativeMessage::VideoCodecStatus(status))
                .is_err()
        {
            break;
        }

        if *shutdown_rx.borrow() {
            break;
        }
        let force_kf =
            keyframe_flag.swap(false, Ordering::SeqCst) || video_session.has_pending_keyframe();
        let next_seq = frame_seq.wrapping_add(1);

        let capture_step_err: Option<CaptureError> = if video_session.is_video_active() {
            let mut produced_video: Option<(
                versyxdesk_core::desktop::native_proto::ActiveVideoCodec,
                u32,
                u32,
                Vec<video_encode::EncodedVideoUnit>,
            )> = None;
            let mut degraded_tile_frame: Option<NativeFrameUpdate> = None;
            let mon_index = current_mon.info.index;

            let track_hybrid_baseline = video_session.lossless_text_refinement_enabled();
            let lossless_dirty_seq = (track_hybrid_baseline
                && has_emitted_full_frame
                && !force_kf)
                .then_some(next_seq);
            let small_dirty_budget = small_dirty_max_wire_bytes(video_session.target_bitrate_kbps());
            #[cfg(target_os = "windows")]
            let cap_res = {
                let d3d11_dev = capturer.d3d11_device();
                let try_zc = video_session.prefers_zero_copy_gpu(d3d11_dev.is_some());
                capturer.capture_for_video_gpu(
                    frame_timeout_ms,
                    force_kf,
                    cursor_shape_capable,
                    lossless_dirty_seq,
                    track_hybrid_baseline,
                    small_dirty_budget,
                    try_zc,
                    |frame, w, h, is_kf| match frame {
                        crate::capture::VideoCaptureFrame::GpuTexture(gpu_tex) => {
                            let Some(ref dev) = d3d11_dev else {
                                return false;
                            };
                            match video_session
                                .encode_gpu_texture_with_fallback(gpu_tex, w, h, is_kf, dev)
                            {
                                Ok(Some((codec, units))) => {
                                    produced_video = Some((codec, w, h, units));
                                    true
                                }
                                Ok(None) => true,
                                Err(()) => false,
                            }
                        }
                        crate::capture::VideoCaptureFrame::CpuBgra { bgra, row_pitch } => {
                            if let Some((codec, units)) = video_session
                                .encode_frame_with_fallback_d3d11(
                                    bgra,
                                    row_pitch,
                                    w,
                                    h,
                                    is_kf,
                                    d3d11_dev.as_ref(),
                                )
                            {
                                produced_video = Some((codec, w, h, units));
                            } else if !video_session.is_video_active()
                                && let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                                    bgra,
                                    row_pitch,
                                    w,
                                    h,
                                    0,
                                    0,
                                    w,
                                    h,
                                    quality,
                                    &mut fallback_tile_scratch,
                                )
                            {
                                degraded_tile_frame = Some(NativeFrameUpdate {
                                    seq: next_seq,
                                    width: w,
                                    height: h,
                                    monitor_index: mon_index,
                                    moves: Vec::new(),
                                    tiles: vec![tile],
                                });
                            }
                            true
                        }
                    },
                )
            };
            #[cfg(not(target_os = "windows"))]
            let cap_res = capturer.capture_for_video(
                frame_timeout_ms,
                force_kf,
                cursor_shape_capable,
                lossless_dirty_seq,
                track_hybrid_baseline,
                small_dirty_budget,
                |bgra, row_pitch, w, h, is_kf| {
                    if let Some((codec, units)) =
                        video_session.encode_frame_with_fallback(bgra, row_pitch, w, h, is_kf)
                    {
                        produced_video = Some((codec, w, h, units));
                    } else if !video_session.is_video_active()
                        && let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                            bgra,
                            row_pitch,
                            w,
                            h,
                            0,
                            0,
                            w,
                            h,
                            quality,
                            &mut fallback_tile_scratch,
                        )
                    {
                        degraded_tile_frame = Some(NativeFrameUpdate {
                            seq: next_seq,
                            width: w,
                            height: h,
                            monitor_index: mon_index,
                            moves: Vec::new(),
                            tiles: vec![tile],
                        });
                    }
                },
            );
            match cap_res {
                Ok((cursor_opt, small_lossless_dirty)) => {
                    if let Some(cursor_upd) = cursor_opt
                        && cursor_shape_capable
                    {
                        match ctrl_tx.try_send(NativeMessage::CursorShapeUpdate(cursor_upd)) {
                            Ok(()) => {}
                            Err(mpsc::error::TrySendError::Full(_)) => {
                                capturer.invalidate_cursor_cache();
                            }
                            Err(mpsc::error::TrySendError::Closed(_)) => break,
                        }
                    }
                    video_session.set_hdr_active(capturer.is_hdr_active());
                    video_session.set_active_video_monitors(
                        u32::from(video_session.is_video_active())
                            + active_secondary_video_monitors.load(Ordering::Acquire),
                    );
                    if let Some(status) = video_session.take_status_if_dirty()
                        && ctrl_tx
                            .blocking_send(NativeMessage::VideoCodecStatus(status))
                            .is_err()
                    {
                        break;
                    }
                    // If no new input frame was encoded this tick (e.g. idle WAIT_TIMEOUT after
                    // a cold-start GPU IDR or final resting frame took >12 ms), poll async MFT
                    // outputs non-blockingly so completed video frames never strand in the MFT.
                    if produced_video.is_none()
                        && let Some(drained) = video_session.drain_pending_outputs()
                    {
                        produced_video = Some(drained);
                    }
                    let mut emitted_primary_video = false;
                    if let Some((codec, w, h, units)) = produced_video {
                        consecutive_secure_reinits = 0;
                        if paused_notice_sent {
                            tracing::info!(
                                "Desktop capture resumed ({} {}×{})",
                                capturer.backend_name(),
                                current_mon.info.width,
                                current_mon.info.height
                            );
                            paused_notice_sent = false;
                        }
                        let mut channel_closed = false;
                        let mut sent_video_unit = false;
                        for unit in units {
                            frame_seq = frame_seq.wrapping_add(1);
                            let vf = NativeVideoFrame {
                                seq: frame_seq,
                                monitor_index: mon_index,
                                width: w,
                                height: h,
                                codec,
                                is_keyframe: unit.is_keyframe,
                                bitrate_kbps: video_session.target_bitrate_kbps(),
                                data: unit.data,
                            };
                            let send_t0 = Instant::now();
                            if frame_tx.blocking_send(NativeMessage::VideoFrame(vf)).is_err() {
                                channel_closed = true;
                                break;
                            }
                            sent_video_unit = true;
                            let wait_ms = send_t0.elapsed().as_millis().min(u32::MAX as u128) as u32;
                            let flush_ms = load_fresh_writer_flush_ms(&writer_flush_metric, conn_epoch);
                            let latency_ms = wait_ms.max(flush_ms);
                            let congested_drop_signal = u32::from(wait_ms >= 80);
                            let quic_obs = quic_abr_sampler.sample(&quic_abr_metrics);
                            video_session.tick_abr_with_quic(
                                Instant::now(),
                                latency_ms,
                                congested_drop_signal,
                                quic_obs,
                            );
                        }
                        if channel_closed {
                            break;
                        }
                        if sent_video_unit {
                            has_emitted_full_frame = true;
                            emitted_primary_video = true;
                        }
                    }
                    // Emit any freshly captured hybrid lossless small-dirty tile update sequentially
                    // AFTER drained older async video units so chronologically newer UI edits are
                    // never silently discarded behind an older drained 4:2:0 frame.
                    if let Some(mut tile_payload) = small_lossless_dirty {
                        consecutive_secure_reinits = 0;
                        paused_notice_sent = false;
                        let tile_seq = frame_seq.wrapping_add(1);
                        tile_payload.seq = tile_seq;
                        // Emit pending post-motion full-screen polish immediately once the debounce
                        // expires even while tiny UI ticks keep arriving on the lossless fast path,
                        // bounded by the live ABR link budget (skipped on mobile data / < 2 Mbps).
                        let payload = if video_session
                            .lossless_tracker
                            .should_emit_polish_with_debounce(
                                Instant::now(),
                                video_session.lossless_text_refinement_enabled(),
                                video_session.lossless_refinement_debounce(),
                            )
                        {
                            video_session.lossless_tracker.on_polish_sent();
                            match polish_max_wire_bytes(
                                video_session.target_bitrate_kbps(),
                                video_session.is_low_bandwidth_profile(),
                            )
                            .and_then(|cap| capturer.encode_last_frame_lossless_lz4(tile_seq, cap))
                            {
                                Some(polish) => {
                                    has_emitted_full_frame = true;
                                    polish
                                }
                                None => tile_payload,
                            }
                        } else {
                            tile_payload
                        };
                        frame_seq = tile_seq;
                        if frame_tx
                            .blocking_send(NativeMessage::FrameUpdate(payload))
                            .is_err()
                        {
                            break;
                        }
                    } else if !emitted_primary_video
                        && let Some(tile_payload) = degraded_tile_frame
                    {
                        consecutive_secure_reinits = 0;
                        paused_notice_sent = false;
                        frame_seq = next_seq;
                        if frame_tx
                            .blocking_send(NativeMessage::FrameUpdate(tile_payload))
                            .is_err()
                        {
                            break;
                        }
                        has_emitted_full_frame = true;
                    } else if !emitted_primary_video
                        && video_session
                            .lossless_tracker
                            .should_emit_polish_with_debounce(
                                Instant::now(),
                                video_session.lossless_text_refinement_enabled(),
                                video_session.lossless_refinement_debounce(),
                            )
                    {
                        video_session.lossless_tracker.on_polish_sent();
                        if let Some(cap) = polish_max_wire_bytes(
                            video_session.target_bitrate_kbps(),
                            video_session.is_low_bandwidth_profile(),
                        ) && let Some(polish) =
                            capturer.encode_last_frame_lossless_lz4(next_seq, cap)
                        {
                            frame_seq = next_seq;
                            if frame_tx
                                .blocking_send(NativeMessage::FrameUpdate(polish))
                                .is_err()
                            {
                                break;
                            }
                            has_emitted_full_frame = true;
                        }
                    }
                    None
                }
                Err(err) => Some(err),
            }
        } else {
            match capturer.capture_frame(
                next_seq,
                frame_timeout_ms,
                quality,
                force_kf,
                cursor_shape_capable,
            ) {
                Ok(out) => {
                    if let Some(cursor_upd) = out.cursor
                        && cursor_shape_capable
                    {
                        match ctrl_tx.try_send(NativeMessage::CursorShapeUpdate(cursor_upd)) {
                            Ok(()) => {}
                            Err(mpsc::error::TrySendError::Full(_)) => {
                                // Never stall capture on a momentarily full control queue; invalidate
                                // cache so the next tick retries cleanly.
                                capturer.invalidate_cursor_cache();
                            }
                            Err(mpsc::error::TrySendError::Closed(_)) => break,
                        }
                    }
                    if let Some((payload, _is_keyframe)) = out.frame {
                        consecutive_secure_reinits = 0;
                        if paused_notice_sent {
                            tracing::info!(
                                "Desktop capture resumed ({} {}×{})",
                                capturer.backend_name(),
                                current_mon.info.width,
                                current_mon.info.height
                            );
                            paused_notice_sent = false;
                        }
                        frame_seq = next_seq;
                        // Natural DXGI backpressure via bounded capacity-4 `frame_tx`: if the network is
                        // momentarily busy, DXGI accumulates dirty rects on the GPU while `blocking_send`
                        // waits — zero dropped deltas and zero congestion keyframe storms!
                        if frame_tx.blocking_send(NativeMessage::FrameUpdate(payload)).is_err() {
                            break;
                        }
                    }
                    None
                }
                Err(err) => Some(err),
            }
        };

        if let Some(err) = capture_step_err {
            video_session.reset_encoder();
            has_emitted_full_frame = false;
            match err {
                CaptureError::FallbackToGdi(reason) => {
                    tracing::warn!("{reason}");
                    dxgi_disabled_for_format = true;
                    capturer = DesktopCapturer::open_gdi(&current_mon);
                    keyframe_flag.store(true, Ordering::SeqCst);
                }
                CaptureError::PromoteToDxgi => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    drop(capturer);
                    if shared.display_manager.is_mode_change_recent()
                        || shared.display_reinit_gen.load(Ordering::Acquire) != seen_display_gen
                    {
                        for _ in 0..2 {
                            if *shutdown_rx.borrow() {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(40));
                        }
                    }
                    if *shutdown_rx.borrow() {
                        return;
                    }
                    if desktop_tracker.sync_to_input_desktop().is_ok() {
                        shared.set_active_desktop_name(desktop_tracker.current_desktop_name());
                    }
                    let prev_monitors_info: Vec<MonitorInfo> =
                        monitors.iter().map(|m| m.info.clone()).collect();
                    monitors = enumerate_monitors();
                    let next_monitors_info: Vec<MonitorInfo> =
                        monitors.iter().map(|m| m.info.clone()).collect();
                    *known_monitors.lock().unwrap() = next_monitors_info.clone();
                    let topology_changed =
                        monitors_topology_changed(&prev_monitors_info, &next_monitors_info);
                    let next_mon = pick_monitor(&monitors, current_idx);
                    let prev_idx = current_idx;
                    let mon_changed = topology_changed
                        || next_mon.info.index != current_mon.info.index
                        || next_mon.info.width != current_mon.info.width
                        || next_mon.info.height != current_mon.info.height
                        || next_mon.info.x != current_mon.info.x
                        || next_mon.info.y != current_mon.info.y;
                    current_mon = next_mon;
                    current_idx = current_mon.info.index;
                    *active_monitor_info.lock().unwrap() = current_mon.info.clone();
                    if current_idx != prev_idx {
                        signal_stop_colliding_secondary(
                            &secondary_captures,
                            current_idx,
                            &shutdown_rx,
                        );
                        active_monitor_idx.store(current_idx, Ordering::SeqCst);
                    }
                    if current_idx != prev_idx || topology_changed {
                        primary_switch_gen = primary_switch_gen.wrapping_add(1);
                        let _ = primary_mon_tx.send((primary_switch_gen, current_idx));
                    }
                    if *shutdown_rx.borrow() {
                        return;
                    }
                    seen_display_gen = shared.display_reinit_gen.load(Ordering::Acquire);
                    dxgi_disabled_for_format = false;
                    last_dxgi_retry = Instant::now();
                    consecutive_secure_reinits = 0;
                    capturer = DesktopCapturer::open_quiet(&current_mon);
                    video_session.set_hdr_active(capturer.is_hdr_active());
                    if capturer.backend_name() == "DXGI" {
                        tracing::info!(
                            "Promoted shared DXGI viewer to direct DXGI Desktop Duplication on {} ({}×{})",
                            current_mon.info.name,
                            current_mon.info.width,
                            current_mon.info.height
                        );
                    }
                    keyframe_flag.store(true, Ordering::SeqCst);
                    paused_notice_sent = false;
                    if mon_changed {
                        let _ = ctrl_tx.blocking_send(NativeMessage::MonitorsChanged(
                            MonitorsChangedPayload {
                                monitors: next_monitors_info,
                                active_monitor: current_idx,
                                width: current_mon.info.width,
                                height: current_mon.info.height,
                            },
                        ));
                    }
                }
                CaptureError::ReinitRequired(reason) => {
                if *shutdown_rx.borrow() {
                    break;
                }
                // If an intentional host-initiated dynamic display mode/DPI change is active or
                // just settled, reattach quietly without logging a false lock-screen/UAC warning
                // or flashing the "REMOTE DISPLAY PAUSED" placeholder frame.
                if shared.display_manager.is_mode_change_recent()
                    || shared.display_reinit_gen.load(Ordering::Acquire) != seen_display_gen
                {
                    tracing::debug!(
                        "Reattaching desktop capture during display mode transition ({reason})"
                    );
                    drop(capturer);
                    for _ in 0..2 {
                        if *shutdown_rx.borrow() {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(40));
                    }
                    monitors = enumerate_monitors();
                    *known_monitors.lock().unwrap() =
                        monitors.iter().map(|m| m.info.clone()).collect();
                    let prev_idx = current_idx;
                    current_mon = pick_monitor(&monitors, current_idx);
                    current_idx = current_mon.info.index;
                    *active_monitor_info.lock().unwrap() = current_mon.info.clone();
                    if current_idx != prev_idx {
                        signal_stop_colliding_secondary(
                            &secondary_captures,
                            current_idx,
                            &shutdown_rx,
                        );
                        active_monitor_idx.store(current_idx, Ordering::SeqCst);
                        primary_switch_gen = primary_switch_gen.wrapping_add(1);
                        let _ = primary_mon_tx.send((primary_switch_gen, current_idx));
                    }
                    if *shutdown_rx.borrow() {
                        return;
                    }
                    capturer = DesktopCapturer::open_quiet(&current_mon);
                    keyframe_flag.store(true, Ordering::SeqCst);
                    paused_notice_sent = false;
                    continue;
                }
                // First attempt immediate desktop reattachment: when running as SYSTEM, Windows
                // triggers DXGI_ERROR_ACCESS_LOST at the exact instant UAC or Lock Screen opens.
                // Switching this thread onto Winlogon and re-opening capture streams UAC seamlessly!
                if let Ok(switched) = desktop_tracker.sync_to_input_desktop() {
                    let dname = desktop_tracker.current_desktop_name().to_string();
                    shared.set_active_desktop_name(&dname);
                    if switched {
                        consecutive_secure_reinits = 0;
                    }
                    if (switched || desktop_tracker.is_secure_desktop())
                        && consecutive_secure_reinits < 2
                    {
                        consecutive_secure_reinits += 1;
                        tracing::info!(
                            "Reattaching desktop capture on '{dname}' after {reason} (attempt {consecutive_secure_reinits})"
                        );
                        drop(capturer);
                        std::thread::sleep(Duration::from_millis(60));
                        if *shutdown_rx.borrow() {
                            return;
                        }
                        monitors = enumerate_monitors();
                        *known_monitors.lock().unwrap() =
                            monitors.iter().map(|m| m.info.clone()).collect();
                        let next_mon = pick_monitor(&monitors, current_idx);
                        let prev_idx = current_idx;
                        current_mon = next_mon;
                        current_idx = current_mon.info.index;
                        *active_monitor_info.lock().unwrap() = current_mon.info.clone();
                        if current_idx != prev_idx {
                            signal_stop_colliding_secondary(
                                &secondary_captures,
                                current_idx,
                                &shutdown_rx,
                            );
                            active_monitor_idx.store(current_idx, Ordering::SeqCst);
                            primary_switch_gen = primary_switch_gen.wrapping_add(1);
                            let _ = primary_mon_tx.send((primary_switch_gen, current_idx));
                        }
                        if *shutdown_rx.borrow() {
                            return;
                        }
                        capturer = if consecutive_secure_reinits == 1 {
                            DesktopCapturer::open_quiet(&current_mon)
                        } else {
                            DesktopCapturer::open_gdi(&current_mon)
                        };
                        keyframe_flag.store(true, Ordering::SeqCst);
                        paused_notice_sent = false;
                        continue;
                    }
                }

                if !paused_notice_sent {
                    tracing::warn!(
                        "Desktop capture paused ({reason}) — lock screen, UAC prompt, or inactive desktop. Waiting to resume..."
                    );
                    if cursor_shape_capable {
                        capturer.invalidate_cursor_cache();
                        if ctrl_tx
                            .blocking_send(NativeMessage::CursorShapeUpdate(
                                build_standard_cursor_update(true, StandardCursorKind::Arrow),
                            ))
                            .is_err()
                        {
                            break;
                        }
                    }
                    frame_seq = frame_seq.wrapping_add(1);
                    if let Some(placeholder) = render_paused_desktop_frame(
                        frame_seq,
                        current_mon.info.index,
                        current_mon.info.width,
                        current_mon.info.height,
                    ) && frame_tx
                        .blocking_send(NativeMessage::FrameUpdate(placeholder))
                        .is_err()
                    {
                        break;
                    }
                    paused_notice_sent = true;
                }
                // Sleep cleanly in short chunks so disconnect/shutdown exits promptly
                let wait_ms = if paused_notice_sent { 600 } else { 250 };
                for _ in 0..(wait_ms / 50) {
                    if *shutdown_rx.borrow() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                drop(capturer);
                let _ = desktop_tracker.sync_to_input_desktop();
                shared.set_active_desktop_name(desktop_tracker.current_desktop_name());
                let prev_monitors_info: Vec<MonitorInfo> =
                    monitors.iter().map(|m| m.info.clone()).collect();
                monitors = enumerate_monitors();
                let next_monitors_info: Vec<MonitorInfo> =
                    monitors.iter().map(|m| m.info.clone()).collect();
                *known_monitors.lock().unwrap() = next_monitors_info.clone();
                let topology_changed =
                    monitors_topology_changed(&prev_monitors_info, &next_monitors_info);
                let next_mon = pick_monitor(&monitors, current_idx);
                let prev_idx = current_idx;
                let mon_changed = topology_changed
                    || next_mon.info.index != current_mon.info.index
                    || next_mon.info.width != current_mon.info.width
                    || next_mon.info.height != current_mon.info.height
                    || next_mon.info.x != current_mon.info.x
                    || next_mon.info.y != current_mon.info.y;
                current_mon = next_mon;
                current_idx = current_mon.info.index;
                *active_monitor_info.lock().unwrap() = current_mon.info.clone();
                if current_idx != prev_idx {
                    // Signal any secondary capture slot holding the fallback primary output to stop
                    // and release DXGI before opening primary capture on `current_idx`.
                    signal_stop_colliding_secondary(&secondary_captures, current_idx, &shutdown_rx);
                    active_monitor_idx.store(current_idx, Ordering::SeqCst);
                }
                if current_idx != prev_idx || topology_changed {
                    primary_switch_gen = primary_switch_gen.wrapping_add(1);
                    let _ = primary_mon_tx.send((primary_switch_gen, current_idx));
                }
                capturer = DesktopCapturer::open_quiet(&current_mon);
                keyframe_flag.store(true, Ordering::SeqCst);
                if mon_changed {
                    let _ = ctrl_tx.blocking_send(NativeMessage::MonitorsChanged(
                        MonitorsChangedPayload {
                            monitors: next_monitors_info,
                            active_monitor: current_idx,
                            width: current_mon.info.width,
                            height: current_mon.info.height,
                        },
                    ));
                }
            }
            }
        }
    }
}

/// Renders a clean dark VersyxDesk placeholder frame when Windows temporarily denies desktop
/// capture (e.g. UAC admin prompt, lock screen, or inactive desktop) so the viewer stays informed
/// and automatically resumes the live stream once the desktop is accessible again.
fn render_paused_desktop_frame(
    seq: u64,
    monitor_index: u32,
    width: u32,
    height: u32,
) -> Option<NativeFrameUpdate> {
    let w = width.clamp(320, 3840);
    let h = height.clamp(240, 2160);
    let mut canvas = RgbaCanvas::new_filled(w, h, [10, 10, 12, 255]);
    let card_w = (w / 2).clamp(320, 680) as i32;
    let card_h = (h / 4).clamp(130, 190) as i32;
    let cx0 = (w as i32 - card_w) / 2;
    let cy0 = (h as i32 - card_h) / 2;

    // Card background, border, and top amber status bar
    canvas.fill_rect(cx0, cy0, card_w, card_h, [20, 20, 24, 255]);
    canvas.fill_rect(cx0, cy0, card_w, 1, [46, 46, 54, 255]);
    canvas.fill_rect(cx0, cy0 + card_h - 1, card_w, 1, [46, 46, 54, 255]);
    canvas.fill_rect(cx0, cy0, 1, card_h, [46, 46, 54, 255]);
    canvas.fill_rect(cx0 + card_w - 1, cy0, 1, card_h, [46, 46, 54, 255]);
    canvas.fill_rect(cx0 + 1, cy0 + 1, card_w - 2, 3, [245, 158, 11, 255]);

    let mid_x = (w / 2) as i32;
    let title_y = cy0 + card_h / 2 - 36;
    canvas.draw_text(
        "REMOTE DISPLAY PAUSED",
        mid_x,
        title_y,
        2,
        [245, 245, 247, 255],
        TextAlign::Center,
    );
    canvas.draw_text(
        "Lock screen, UAC prompt, or inactive desktop",
        mid_x,
        title_y + 32,
        2,
        [168, 168, 178, 255],
        TextAlign::Center,
    );
    canvas.draw_text(
        "VersyxDesk Native Host will resume automatically",
        mid_x,
        title_y + 62,
        2,
        [118, 118, 130, 255],
        TextAlign::Center,
    );

    let tile = encode_dirty_tile_from_rgba(&canvas.data, w, h, 0, 0, w, h, 82)?;
    Some(NativeFrameUpdate {
        seq,
        width: w,
        height: h,
        monitor_index,
        moves: Vec::new(),
        tiles: vec![tile],
    })
}

#[cfg(test)]
mod tests {
    use super::{build_safe_relaunch_args, parse_cli_args_from};
    use std::ffi::OsString;
    use std::path::PathBuf;

    #[test]
    fn parse_cli_args_update_flags_and_safe_relaunch_args() {
        let sha = "a".repeat(64);
        let parsed = parse_cli_args_from([
            "--update-service",
            "--target-version",
            "0.1.5",
            "--staged",
            r"C:\Temp\VersyxDesk-Host.exe",
            "--expected-sha256",
            &sha,
        ]);
        assert!(parsed.update_service);
        assert!(!parsed.show_version);
        assert_eq!(parsed.target_version.as_deref(), Some("0.1.5"));
        assert_eq!(
            parsed.staged_path,
            Some(PathBuf::from(r"C:\Temp\VersyxDesk-Host.exe"))
        );
        assert_eq!(parsed.expected_sha256.as_deref(), Some(sha.as_str()));

        let ver_cli = parse_cli_args_from(["-V"]);
        assert!(ver_cli.show_version);
        assert!(!ver_cli.show_licenses);
        let lic_cli = parse_cli_args_from(["--licenses"]);
        assert!(lic_cli.show_licenses);
        let lic_singular_cli = parse_cli_args_from(["--license"]);
        assert!(lic_singular_cli.show_licenses);
        let check_cli = parse_cli_args_from(["--check-update"]);
        assert!(check_cli.check_update);

        // Safe relaunch args preserve runtime options and strictly drop secrets & one-shot flags.
        let standalone = parse_cli_args_from([
            "--bind",
            "127.0.0.1",
            "--port",
            "14685",
            "--fps",
            "30",
            "--monitor",
            "1",
            "--data-dir",
            r"C:\Temp\host-data",
            "--transfers-dir",
            r"C:\Temp\transfers",
            "--minimized",
            "--no-audio",
            "--no-telemetry",
            "--token",
            "VXD-SECRET-TOKEN-DO-NOT-FORWARD",
            "--reset-token",
            "--post-update-wait-pid",
            "4242",
        ]);
        let relaunch = build_safe_relaunch_args(&standalone);
        assert_eq!(
            relaunch,
            vec![
                OsString::from("--bind"),
                OsString::from("127.0.0.1"),
                OsString::from("--port"),
                OsString::from("14685"),
                OsString::from("--fps"),
                OsString::from("30"),
                OsString::from("--monitor"),
                OsString::from("1"),
                OsString::from("--data-dir"),
                OsString::from(r"C:\Temp\host-data"),
                OsString::from("--transfers-dir"),
                OsString::from(r"C:\Temp\transfers"),
                OsString::from("--minimized"),
                OsString::from("--no-audio"),
                OsString::from("--no-telemetry"),
            ]
        );
        assert!(
            !relaunch
                .iter()
                .any(|a| a.to_string_lossy().contains("SECRET")
                    || a == "--token"
                    || a == "--password"
                    || a == "--reset-token"
                    || a == "--post-update-wait-pid")
        );
    }

    #[test]
    fn audio_listener_guard_is_idempotent_and_cleans_up_on_drop() {
        use super::AudioListenerGuard;
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::{Arc, Condvar, Mutex};

        let listeners = Arc::new(AtomicU64::new(0));
        let wake = Arc::new((Mutex::new(()), Condvar::new()));

        {
            let guard_a = AudioListenerGuard::new(listeners.clone(), wake.clone());
            let guard_b = AudioListenerGuard::new(listeners.clone(), wake.clone());

            guard_a.set_listening(true);
            guard_a.set_listening(true); // idempotent
            assert_eq!(listeners.load(Ordering::SeqCst), 1);

            guard_b.set_listening(true);
            assert_eq!(listeners.load(Ordering::SeqCst), 2);

            guard_a.set_listening(false);
            guard_a.set_listening(false); // idempotent
            assert_eq!(listeners.load(Ordering::SeqCst), 1);

            // Closing prevents late post-teardown SetAudio(true) from re-waking capture.
            guard_a.close();
            guard_a.set_listening(true);
            assert!(!guard_a.is_listening());
            assert_eq!(listeners.load(Ordering::SeqCst), 1);
            // guard_b drops while listening == true -> must decrement to 0
        }
        assert_eq!(listeners.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn client_audio_task_emits_initial_status_and_coalesces_under_backpressure() {
        use super::{AudioListenerGuard, run_client_audio_task};
        use std::sync::atomic::{AtomicBool, AtomicU64};
        use std::sync::{Arc, Condvar, Mutex};
        use tokio::sync::{Notify, broadcast, mpsc, watch};
        use versyxdesk_core::desktop::native_proto::{
            AudioStatusPayload, NativeAudioFrame, NativeMessage,
        };

        let listeners = Arc::new(AtomicU64::new(0));
        let wake = Arc::new((Mutex::new(()), Condvar::new()));
        let guard = Arc::new(AudioListenerGuard::new(listeners, wake));
        guard.set_listening(true);

        let allow_audio = Arc::new(AtomicBool::new(true));
        let notify = Arc::new(Notify::new());
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (audio_tx, audio_rx) = broadcast::channel::<Arc<NativeAudioFrame>>(8);
        let (status_tx, status_rx) = watch::channel(AudioStatusPayload {
            allowed: true,
            active: false,
            message: Some("No active audio output device on host".into()),
        });
        // Tight capacity-1 control channel exercises reliable reserve() delivery under backpressure.
        let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(1);
        let (audio_out_tx, _audio_out_rx) = mpsc::channel::<NativeMessage>(4);

        // Pre-fill ctrl_tx so the initial AudioStatus must wait for permit instead of dropping.
        ctrl_tx.send(NativeMessage::Pong(1)).await.unwrap();

        let task = tokio::spawn(run_client_audio_task(
            ctrl_tx,
            audio_out_tx,
            allow_audio,
            guard.clone(),
            notify.clone(),
            shutdown_rx,
            audio_rx,
            status_rx,
        ));

        // Let the task queue initial status, then publish a newer status while ctrl_tx is still full.
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        let _ = status_tx.send(AudioStatusPayload {
            allowed: false,
            active: false,
            message: Some("System audio blocked on host".into()),
        });
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;

        // Drain pre-filled Pong -> should receive coalesced/reliable AudioStatus messages ending with allowed:false.
        assert!(matches!(ctrl_rx.recv().await, Some(NativeMessage::Pong(1))));
        let mut last_seen = None;
        for _ in 0..2 {
            match tokio::time::timeout(std::time::Duration::from_millis(300), ctrl_rx.recv()).await
            {
                Ok(Some(NativeMessage::AudioStatus(s))) => {
                    let done = !s.allowed;
                    last_seen = Some(s);
                    if done {
                        break;
                    }
                }
                _ => break,
            }
        }
        let final_status = last_seen.expect("must deliver AudioStatus without dropping");
        assert!(!final_status.allowed);
        assert_eq!(
            final_status.message.as_deref(),
            Some("System audio blocked on host")
        );

        drop(audio_tx);
        let _ = shutdown_tx.send(true);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), task).await;
    }

    #[test]
    fn legacy_client_auth_never_wakes_wasapi_or_subscribes_to_audio() {
        use super::{AudioListenerGuard, negotiate_client_audio};
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::{Arc, Condvar, Mutex};
        use tokio::sync::{broadcast, watch};
        use versyxdesk_core::desktop::native_proto::{
            AudioStatusPayload, ClientAuthPayload, NativeAudioFrame,
        };

        let listeners = Arc::new(AtomicU64::new(0));
        let wake = Arc::new((Mutex::new(()), Condvar::new()));
        let (audio_tx, _) = broadcast::channel::<Arc<NativeAudioFrame>>(8);
        let (status_tx, _) = watch::channel(AudioStatusPayload {
            allowed: true,
            active: false,
            message: None,
        });

        // Raw legacy v0.1.6 ClientAuth JSON omits `audioCapable` and `enableAudio`.
        let legacy_json = serde_json::json!({
            "hmacSha256": vec![1u8; 32],
            "clientNonce": vec![2u8; 32],
            "clientName": "VersyxDesk-0.1.6",
            "preferredQuality": 80
        });
        let legacy_auth: ClientAuthPayload =
            serde_json::from_value(legacy_json).expect("legacy ClientAuth deserializes");
        assert!(!legacy_auth.audio_capable);
        assert!(!legacy_auth.enable_audio);

        let guard_legacy = AudioListenerGuard::new(listeners.clone(), wake.clone());
        let neg_legacy =
            negotiate_client_audio(&legacy_auth, true, &audio_tx, &status_tx, &guard_legacy);
        assert!(!neg_legacy.capable);
        assert!(neg_legacy.rx.is_none());
        assert!(neg_legacy.status_rx.is_none());
        assert_eq!(listeners.load(Ordering::SeqCst), 0);

        // Even if a malformed peer sends enableAudio:true without audioCapable:true, never wake audio.
        let malformed_auth = ClientAuthPayload {
            audio_capable: false,
            enable_audio: true,
            ..legacy_auth.clone()
        };
        let guard_malformed = AudioListenerGuard::new(listeners.clone(), wake.clone());
        let neg_malformed = negotiate_client_audio(
            &malformed_auth,
            true,
            &audio_tx,
            &status_tx,
            &guard_malformed,
        );
        assert!(!neg_malformed.capable);
        assert!(neg_malformed.rx.is_none());
        assert!(neg_malformed.status_rx.is_none());
        assert_eq!(listeners.load(Ordering::SeqCst), 0);

        // Modern v0.1.7 client with audioCapable:true & enableAudio:true subscribes and wakes capture.
        let modern_auth = ClientAuthPayload {
            audio_capable: true,
            enable_audio: true,
            ..legacy_auth
        };
        {
            let guard_modern = AudioListenerGuard::new(listeners.clone(), wake.clone());
            let neg_modern =
                negotiate_client_audio(&modern_auth, true, &audio_tx, &status_tx, &guard_modern);
            assert!(neg_modern.capable);
            assert!(neg_modern.rx.is_some());
            assert!(neg_modern.status_rx.is_some());
            assert_eq!(listeners.load(Ordering::SeqCst), 1);
        }
        assert_eq!(listeners.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn host_agent_config_backwards_compat_defaults_allow_audio_true() {
        use super::HostAgentConfig;
        let legacy: HostAgentConfig = serde_json::from_str(
            r#"{"bind":"0.0.0.0","port":4685,"token":"VXD-DEMO-1111-2222-3333","fps":60}"#,
        )
        .expect("legacy host.json deserializes");
        assert!(legacy.allow_audio);
        assert!(legacy.allow_telemetry);
        assert!(legacy.allow_ui_automation);

        let disabled: HostAgentConfig = serde_json::from_str(
            r#"{"bind":"0.0.0.0","port":4685,"token":"VXD-DEMO-1111-2222-3333","fps":60,"allowAudio":false,"allowTelemetry":false,"allowUiAutomation":false}"#,
        )
        .expect("modern host.json deserializes");
        assert!(!disabled.allow_audio);
        assert!(!disabled.allow_telemetry);
        assert!(!disabled.allow_ui_automation);
    }

    #[test]
    fn legacy_v0113_client_never_enables_multi_monitor() {
        use super::negotiate_client_multi_monitor;
        use versyxdesk_core::desktop::native_proto::ClientAuthPayload;

        let legacy_auth: ClientAuthPayload = serde_json::from_value(serde_json::json!({
            "hmacSha256": vec![1u8; 32],
            "clientNonce": vec![2u8; 32],
            "clientName": "VersyxDesk-0.1.13",
            "preferredQuality": 82
        }))
        .expect("legacy ClientAuth deserializes");
        assert!(!legacy_auth.multi_monitor_capable);
        assert!(!negotiate_client_multi_monitor(&legacy_auth, true));

        let modern_auth: ClientAuthPayload = serde_json::from_value(serde_json::json!({
            "hmacSha256": vec![1u8; 32],
            "clientNonce": vec![2u8; 32],
            "clientName": "VersyxDesk-0.1.14",
            "preferredQuality": 82,
            "multiMonitorCapable": true
        }))
        .expect("modern ClientAuth deserializes");
        assert!(modern_auth.multi_monitor_capable);
        assert!(negotiate_client_multi_monitor(&modern_auth, true));
        assert!(!negotiate_client_multi_monitor(&modern_auth, false));
    }

    #[test]
    fn reconcile_secondary_captures_prunes_finished_slots_excludes_primary_and_caps_count() {
        use super::{
            EnumeratedMonitor, SecondaryCaptureSlot, reconcile_secondary_captures_with_spawner,
        };
        use std::collections::HashMap;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::Duration;
        use tokio::sync::watch;
        use versyxdesk_core::types::MonitorInfo;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("rt");
        let make_mon = |idx: u32| EnumeratedMonitor {
            info: MonitorInfo {
                index: idx,
                name: format!("Display {}", idx + 1),
                width: 1920,
                height: 1080,
                x: (idx as i32) * 1920,
                y: 0,
                primary: idx == 0,
                hdr: false,
            },
            device_name: format!(r"\\.\DISPLAY{}", idx + 1),
            adapter_index: 0,
            output_index: idx,
        };
        let available: Vec<EnumeratedMonitor> = (0..5).map(make_mon).collect();
        let slots: Arc<Mutex<HashMap<u32, SecondaryCaptureSlot>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let known: Arc<Mutex<Vec<MonitorInfo>>> = Arc::new(Mutex::new(Vec::new()));
        let spawn_count = Arc::new(AtomicUsize::new(0));

        rt.block_on(async {
            // 1. Primary (0) is never spawned; extras capped at MAX_SUBSCRIBED_MONITORS - 1 (= 3)
            let sc = spawn_count.clone();
            let stopped = reconcile_secondary_captures_with_spawner(
                &slots,
                &available,
                &[0, 1, 2, 3, 4],
                0,
                &known,
                move |_mon, mut stop_rx, _kf| {
                    sc.fetch_add(1, Ordering::SeqCst);
                    tokio::spawn(async move {
                        let _ = stop_rx.wait_for(|v| *v).await;
                    })
                },
            );
            assert!(stopped.is_empty());
            assert_eq!(spawn_count.load(Ordering::SeqCst), 3);
            {
                let map = slots.lock().unwrap();
                assert!(!map.contains_key(&0));
                assert!(map.contains_key(&1) && map.contains_key(&2) && map.contains_key(&3));
                assert!(!map.contains_key(&4));
            }

            // 2. Simulate Display 1 hot-unplugging (task finishes on its own): next reconcile must
            //    prune the finished slot and respawn Display 1 once re-plugged!
            let old_slot = slots.lock().unwrap().remove(&1);
            if let Some(old) = old_slot {
                let _ = old.stop_tx.send(true);
                let _ = old.task.await;
            }
            // Insert an already-finished JoinHandle to simulate hot-unplug exit
            let (dead_tx, _) = watch::channel(false);
            let finished_task = tokio::spawn(async {});
            tokio::task::yield_now().await;
            slots.lock().unwrap().insert(
                1,
                SecondaryCaptureSlot {
                    stop_tx: dead_tx,
                    keyframe: Arc::new(AtomicBool::new(false)),
                    task: finished_task,
                },
            );
            // Give the dummy finished task a tick to reach `is_finished() == true`
            tokio::time::sleep(Duration::from_millis(10)).await;
            assert!(slots.lock().unwrap().get(&1).unwrap().task.is_finished());

            let sc2 = spawn_count.clone();
            let stopped2 = reconcile_secondary_captures_with_spawner(
                &slots,
                &available,
                &[0, 1, 2],
                0,
                &known,
                move |_mon, mut stop_rx, _kf| {
                    sc2.fetch_add(1, Ordering::SeqCst);
                    tokio::spawn(async move {
                        let _ = stop_rx.wait_for(|v| *v).await;
                    })
                },
            );
            // Display 3 stopped + dead Display 1 pruned = 2 handles returned; Display 1 respawned!
            assert_eq!(stopped2.len(), 2);
            for h in stopped2 {
                let _ = h.await;
            }
            assert_eq!(spawn_count.load(Ordering::SeqCst), 4);
            assert!(!slots.lock().unwrap().get(&1).unwrap().task.is_finished());
            assert!(!slots.lock().unwrap().contains_key(&3));

                // 3. `monitors_topology_changed` detects HDR on/off transitions (`Win+Alt+B`)
            let mut hdr_flipped = available[..2].iter().map(|m| m.info.clone()).collect::<Vec<_>>();
            let orig_pair = hdr_flipped.clone();
            assert!(!super::monitors_topology_changed(&orig_pair, &hdr_flipped));
            hdr_flipped[0].hdr = true;
            assert!(super::monitors_topology_changed(&orig_pair, &hdr_flipped));

            // 4. `SubscribeMonitors` must exclude the watch-channel's ACTUAL primary (not a
            //    stalled/out-of-range requested index) so two DXGI capturers never share an output.
            let (pm_tx, mut pm_rx) = watch::channel((0u64, 0u32));
            let active_req = std::sync::atomic::AtomicU32::new(99);
            assert_ne!(
                active_req.load(Ordering::SeqCst),
                super::effective_primary_monitor(&mut pm_rx)
            );
            let sc3 = spawn_count.clone();
            let eff_primary = super::effective_primary_monitor(&mut pm_rx);
            let stopped3 = reconcile_secondary_captures_with_spawner(
                &slots,
                &available,
                &[0, 1],
                eff_primary,
                &known,
                move |_mon, mut stop_rx, _kf| {
                    sc3.fetch_add(1, Ordering::SeqCst);
                    tokio::spawn(async move {
                        let _ = stop_rx.wait_for(|v| *v).await;
                    })
                },
            );
            for h in stopped3 {
                let _ = h.await;
            }
            assert!(!slots.lock().unwrap().contains_key(&0));
            assert!(slots.lock().unwrap().contains_key(&1));
            // Once `run_capture_thread` confirms switching primary to 1, `effective_primary_monitor` updates.
            let _ = pm_tx.send((1, 1));
            assert_eq!(super::effective_primary_monitor(&mut pm_rx), 1);

            // 4. `monitors_topology_changed` detects secondary unplug/replug even when primary is unchanged,
            //    and `signal_stop_colliding_secondary` signals a colliding secondary slot on primary fallback.
            let info_2: Vec<MonitorInfo> = available[0..2].iter().map(|m| m.info.clone()).collect();
            let info_1: Vec<MonitorInfo> = available[0..1].iter().map(|m| m.info.clone()).collect();
            assert!(!super::monitors_topology_changed(&info_2, &info_2));
            assert!(super::monitors_topology_changed(&info_2, &info_1));
            assert!(super::monitors_topology_changed(&info_1, &info_2));
            let (_sd_tx, sd_rx) = watch::channel(false);
            let slots_for_stop = slots.clone();
            tokio::task::spawn_blocking(move || {
                super::signal_stop_colliding_secondary(&slots_for_stop, 1, &sd_rx);
            })
            .await
            .unwrap();
            assert!(slots.lock().unwrap().get(&1).unwrap().task.is_finished());

            // Cleanup
            let cleanup = reconcile_secondary_captures_with_spawner(
                &slots,
                &available,
                &[0],
                0,
                &known,
                |_mon, _srx, _kf| tokio::spawn(async {}),
            );
            for h in cleanup {
                let _ = h.await;
            }
            assert!(slots.lock().unwrap().is_empty());
        });
    }

    #[test]
    fn legacy_v0113_client_never_enables_cursor_shape_sync() {
        use super::negotiate_client_cursor_shape;
        use versyxdesk_core::desktop::native_proto::ClientAuthPayload;

        // Legacy v0.1.13 ClientAuth JSON omits cursorShapeCapable (must default to false).
        let legacy_auth: ClientAuthPayload = serde_json::from_value(serde_json::json!({
            "hmacSha256": vec![1u8; 32],
            "clientNonce": vec![2u8; 32],
            "clientName": "VersyxDesk-0.1.13",
            "preferredQuality": 82,
            "audioCapable": true,
            "enableAudio": false,
            "clipboardImageCapable": true,
            "telemetryCapable": true,
            "uiAutomationCapable": true,
            "remoteUpdateCapable": true
        }))
        .expect("legacy v0.1.13 ClientAuth deserializes");
        assert!(!legacy_auth.cursor_shape_capable);
        assert!(!negotiate_client_cursor_shape(&legacy_auth, true));

        let modern_auth: ClientAuthPayload = serde_json::from_value(serde_json::json!({
            "hmacSha256": vec![1u8; 32],
            "clientNonce": vec![2u8; 32],
            "clientName": "VersyxDesk-0.1.14",
            "preferredQuality": 82,
            "cursorShapeCapable": true
        }))
        .expect("modern v0.1.14 ClientAuth deserializes");
        assert!(modern_auth.cursor_shape_capable);
        assert!(negotiate_client_cursor_shape(&modern_auth, true));
        assert!(!negotiate_client_cursor_shape(&modern_auth, false));
    }

    #[test]
    fn legacy_v017_client_never_receives_m2_tags_or_wakes_telemetry() {
        use super::{HostDisconnectKind, disconnect_notice_for_kind, negotiate_client_m2};
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::{Arc, Condvar, Mutex};
        use tokio::sync::{broadcast, watch};
        use versyxdesk_core::desktop::native_proto::{
            ClientAuthPayload, HostTelemetryPayload, NativeClipboardImage,
        };

        let clip_listeners = Arc::new(AtomicU64::new(0));
        let tel_listeners = Arc::new(AtomicU64::new(0));
        let tel_wake = Arc::new((Mutex::new(()), Condvar::new()));
        let (clip_tx, _) = broadcast::channel::<Arc<NativeClipboardImage>>(4);
        let (tel_tx, _) = watch::channel::<Option<HostTelemetryPayload>>(None);

        // Legacy v0.1.7 ClientAuth JSON omits clipboardImageCapable and telemetryCapable.
        let legacy_auth: ClientAuthPayload = serde_json::from_value(serde_json::json!({
            "hmacSha256": vec![1u8; 32],
            "clientNonce": vec![2u8; 32],
            "clientName": "VersyxDesk-0.1.7",
            "preferredQuality": 82,
            "audioCapable": true,
            "enableAudio": true
        }))
        .unwrap();

        let neg_legacy = negotiate_client_m2(
            &legacy_auth,
            true,
            true,
            &clip_tx,
            &clip_listeners,
            &tel_tx,
            &tel_listeners,
            &tel_wake,
        );
        assert!(!neg_legacy.clipboard_image_capable);
        assert!(neg_legacy.clipboard_image_rx.is_none());
        assert!(!neg_legacy.telemetry_capable);
        assert!(neg_legacy.telemetry_rx.is_none());
        assert!(!neg_legacy.supports_disconnect_notice);
        assert_eq!(clip_listeners.load(Ordering::SeqCst), 0);
        assert_eq!(tel_listeners.load(Ordering::SeqCst), 0);

        // Modern v0.1.8 client with host `--no-telemetry` (host_telemetry_supported == false):
        // clipboard image wakes, telemetry stays parked at 0, DisconnectNotice enabled.
        let modern_auth = ClientAuthPayload {
            clipboard_image_capable: true,
            telemetry_capable: true,
            ..legacy_auth
        };
        {
            let neg_no_tel = negotiate_client_m2(
                &modern_auth,
                true,
                false,
                &clip_tx,
                &clip_listeners,
                &tel_tx,
                &tel_listeners,
                &tel_wake,
            );
            assert!(neg_no_tel.clipboard_image_capable);
            assert!(neg_no_tel.clipboard_image_rx.is_some());
            assert!(!neg_no_tel.telemetry_capable);
            assert!(neg_no_tel.telemetry_rx.is_none());
            assert!(neg_no_tel.supports_disconnect_notice);
            assert_eq!(clip_listeners.load(Ordering::SeqCst), 1);
            assert_eq!(tel_listeners.load(Ordering::SeqCst), 0);
        }
        assert_eq!(clip_listeners.load(Ordering::SeqCst), 0);

        // Modern v0.1.8 client with full host capabilities wakes both and RAII drops back to 0.
        {
            let neg_full = negotiate_client_m2(
                &modern_auth,
                true,
                true,
                &clip_tx,
                &clip_listeners,
                &tel_tx,
                &tel_listeners,
                &tel_wake,
            );
            assert!(neg_full.clipboard_image_capable);
            assert!(neg_full.telemetry_capable);
            assert!(neg_full.supports_disconnect_notice);
            assert_eq!(clip_listeners.load(Ordering::SeqCst), 1);
            assert_eq!(tel_listeners.load(Ordering::SeqCst), 1);
        }
        assert_eq!(clip_listeners.load(Ordering::SeqCst), 0);
        assert_eq!(tel_listeners.load(Ordering::SeqCst), 0);

        // DisconnectNotice maps OwnerKicked -> allow_reconnect:false, HostShutdown -> allow_reconnect:true.
        assert!(!disconnect_notice_for_kind(HostDisconnectKind::OwnerKicked).allow_reconnect);
        assert!(disconnect_notice_for_kind(HostDisconnectKind::HostShutdown).allow_reconnect);
    }

    #[tokio::test]
    async fn client_clipboard_and_telemetry_tasks_coalesce_under_backpressure() {
        use super::{run_client_clipboard_task, run_client_telemetry_task};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::sync::{broadcast, mpsc, watch};
        use versyxdesk_core::desktop::clipboard_image::encode_rgba_to_clipboard_png;
        use versyxdesk_core::desktop::native_proto::{
            HostTelemetryPayload, NativeClipboardImage, NativeMessage,
        };

        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        // 1. Clipboard task coalesces rapid images on tight capacity-1 `clip_img_tx`
        let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(8);
        let (clip_img_tx, mut clip_img_rx) = mpsc::channel::<NativeMessage>(1);
        let (clip_tx, clip_rx) = broadcast::channel::<String>(8);
        let (img_tx, img_rx) = broadcast::channel::<Arc<NativeClipboardImage>>(8);

        let img1 = Arc::new(encode_rgba_to_clipboard_png(2, 2, &[0x11u8; 16]).unwrap());
        let img2 = Arc::new(encode_rgba_to_clipboard_png(3, 2, &[0x99u8; 24]).unwrap());
        // Pre-fill clip_img_tx so the task must buffer/coalesce pending_img until drained.
        clip_img_tx
            .send(NativeMessage::ClipboardImageUpdate((*img1).clone()))
            .await
            .unwrap();

        let allow_clip = Arc::new(AtomicBool::new(true));
        let clip_task = tokio::spawn(run_client_clipboard_task(
            ctrl_tx,
            clip_img_tx.clone(),
            allow_clip,
            shutdown_rx.clone(),
            clip_rx,
            Some(img_rx),
        ));
        let _ = img_tx.send(img1.clone());
        let _ = img_tx.send(img2.clone());
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;

        // First drained item is pre-filled img1; next delivered item must be latest img2 (3x2).
        assert!(matches!(
            clip_img_rx.recv().await,
            Some(NativeMessage::ClipboardImageUpdate(ref m)) if m.width == 2
        ));
        let delivered = tokio::time::timeout(std::time::Duration::from_millis(300), clip_img_rx.recv())
            .await
            .unwrap()
            .unwrap();
        match delivered {
            NativeMessage::ClipboardImageUpdate(m) => assert_eq!((m.width, m.height), (3, 2)),
            other => panic!("expected ClipboardImageUpdate, got {other:?}"),
        }

        // 1b. Newer plain text MUST clear any backpressured stale `pending_img` so old image never
        //     overwrites the newer text on the remote clipboard!
        clip_img_tx
            .send(NativeMessage::ClipboardImageUpdate((*img1).clone()))
            .await
            .unwrap();
        let _ = img_tx.send(img2.clone());
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let _ = clip_tx.send("newer text wins".into());
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(matches!(
            ctrl_rx.recv().await,
            Some(NativeMessage::ClipboardUpdate(ref t)) if t == "newer text wins"
        ));
        // Drain pre-filled img1; the superseded pending img2 must NOT follow it!
        assert!(matches!(
            clip_img_rx.recv().await,
            Some(NativeMessage::ClipboardImageUpdate(ref m)) if m.width == 2
        ));
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(60), clip_img_rx.recv())
                .await
                .is_err(),
            "stale pending_img must be cleared when newer plain text arrives"
        );
        drop(clip_tx);
        drop(clip_img_tx);

        // 2. Telemetry task delivers latest HostTelemetryPayload without dropping under full ctrl_tx,
        //    and respects `allow_telemetry == false` before sending.
        let (tel_ctrl_tx, mut tel_ctrl_rx) = mpsc::channel::<NativeMessage>(1);
        tel_ctrl_tx.send(NativeMessage::Pong(7)).await.unwrap();
        let (tel_tx, tel_rx) = watch::channel(Some(HostTelemetryPayload {
            cpu_percent: 12.5,
            ram_used_mb: 4096,
            ram_total_mb: 16384,
            ram_percent: 25.0,
        }));
        let allow_tel = Arc::new(AtomicBool::new(true));
        let tel_task = tokio::spawn(run_client_telemetry_task(
            tel_ctrl_tx,
            allow_tel.clone(),
            shutdown_rx,
            tel_rx,
        ));
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        let _ = tel_tx.send(Some(HostTelemetryPayload {
            cpu_percent: 64.0,
            ram_used_mb: 8192,
            ram_total_mb: 16384,
            ram_percent: 50.0,
        }));
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;

        assert!(matches!(tel_ctrl_rx.recv().await, Some(NativeMessage::Pong(7))));
        let mut final_cpu = None;
        for _ in 0..2 {
            if let Ok(Some(NativeMessage::HostTelemetry(t))) =
                tokio::time::timeout(std::time::Duration::from_millis(300), tel_ctrl_rx.recv()).await
            {
                final_cpu = Some(t.cpu_percent);
                if t.cpu_percent == 64.0 {
                    break;
                }
            }
        }
        assert_eq!(final_cpu, Some(64.0));

        // Flipping allow_telemetry=false suppresses subsequent snapshots cleanly.
        allow_tel.store(false, Ordering::SeqCst);
        let _ = tel_tx.send(Some(HostTelemetryPayload {
            cpu_percent: 99.0,
            ram_used_mb: 8192,
            ram_total_mb: 16384,
            ram_percent: 50.0,
        }));
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(60), tel_ctrl_rx.recv())
                .await
                .is_err(),
            "telemetry must not be sent when allow_telemetry is false"
        );

        let _ = shutdown_tx.send(true);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), clip_task).await;
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), tel_task).await;
    }

    #[test]
    fn active_listener_guard_is_idempotent_and_cleans_up_on_drop() {
        use super::ActiveListenerGuard;
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::{Arc, Condvar, Mutex};

        let counter = Arc::new(AtomicU64::new(0));
        let wake = Arc::new((Mutex::new(()), Condvar::new()));

        {
            let g1 = ActiveListenerGuard::acquire(counter.clone(), Some(wake.clone()));
            assert_eq!(counter.load(Ordering::SeqCst), 1);
            let g2 = ActiveListenerGuard::acquire(counter.clone(), Some(wake.clone()));
            assert_eq!(counter.load(Ordering::SeqCst), 2);

            // Explicit release is idempotent and does not double-decrement on subsequent Drop.
            g1.release();
            g1.release();
            assert_eq!(counter.load(Ordering::SeqCst), 1);
            drop(g1);
            assert_eq!(counter.load(Ordering::SeqCst), 1);
            drop(g2);
        }
        assert_eq!(counter.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn disconnect_notice_wire_preempts_for_kick_shutdown_and_suppresses_for_legacy() {
        use super::{HostDisconnectKind, disconnect_notice_for_kind};
        use tokio::io::{AsyncWriteExt, BufReader};
        use tokio::sync::oneshot;
        use versyxdesk_core::desktop::native_proto::{
            NativeMessage, read_native_message_or_eof, write_native_message,
        };

        for (kind, supports_notice, expected_allow_reconnect) in [
            (HostDisconnectKind::OwnerKicked, true, Some(false)),
            (HostDisconnectKind::HostShutdown, true, Some(true)),
            (HostDisconnectKind::OwnerKicked, false, None),
        ] {
            let (client_io, mut server_io) = tokio::io::duplex(4096);
            let (tx, rx) = oneshot::channel::<Option<NativeMessage>>();

            let writer_task = tokio::spawn(async move {
                if let Ok(Some(notice)) = rx.await {
                    let _ = write_native_message(&mut server_io, &notice).await;
                }
                let _ = server_io.shutdown().await;
            });

            let notice =
                supports_notice.then(|| NativeMessage::DisconnectNotice(disconnect_notice_for_kind(kind)));
            let _ = tx.send(notice);
            writer_task.await.unwrap();

            let mut reader = BufReader::new(client_io);
            let received = read_native_message_or_eof(&mut reader).await.unwrap();
            match expected_allow_reconnect {
                Some(expected) => match received {
                    Some(NativeMessage::DisconnectNotice(n)) => {
                        assert_eq!(n.allow_reconnect, expected);
                    }
                    other => panic!("expected DisconnectNotice, got {other:?}"),
                },
                None => assert!(
                    received.is_none(),
                    "legacy <= v0.1.7 client must receive clean EOF, never 0x19"
                ),
            }
        }
    }

    #[tokio::test]
    async fn ui_tree_dispatch_enforces_legacy_gating_permission_pause_and_concurrency_cap() {
        use super::{
            UiAutomationHandle, build_safe_relaunch_args, dispatch_client_ui_tree_request,
            parse_cli_args_from,
        };
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::sync::{Semaphore, mpsc, watch};
        use versyxdesk_core::desktop::native_proto::NativeMessage;
        use versyxdesk_core::desktop::ui_tree::{UiInspectScope, UiTreeRequestPayload};
        use versyxdesk_core::types::MonitorInfo;

        // 1. CLI flag --no-ui-automation parses and forwards on safe relaunch
        let cli = parse_cli_args_from(["--port", "14685", "--no-ui-automation"]);
        assert!(cli.no_ui_automation);
        let relaunch = build_safe_relaunch_args(&cli);
        assert!(relaunch.iter().any(|a| a == "--no-ui-automation"));

        let uia = UiAutomationHandle::spawn();
        let allow = Arc::new(AtomicBool::new(true));
        let pause = Arc::new(AtomicBool::new(false));
        let sem = Arc::new(Semaphore::new(1));
        let fast_err_sem = Arc::new(Semaphore::new(4));
        let mon = MonitorInfo {
            index: 0,
            name: "Primary".into(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            primary: true,
            hdr: false,
        };
        let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(8);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let make_req = |id: u64| UiTreeRequestPayload {
            request_id: id,
            scope: UiInspectScope::Desktop,
            max_depth: 1,
            max_nodes: 10,
            include_offscreen: false,
            point_x: None,
            point_y: None,
            region: None,
        };

        // 2. Legacy <= v0.1.8 client (capable == false) MUST NEVER receive 0x1A
        dispatch_client_ui_tree_request(
            make_req(1),
            false,
            &allow,
            &pause,
            &uia,
            &sem,
            &fast_err_sem,
            mon.clone(),
            &ctrl_tx,
            &shutdown_rx,
        );
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(60), ctrl_rx.recv())
                .await
                .is_err(),
            "legacy client must never receive 0x1A UiTreeResponse"
        );

        // 3. Disabled permission immediately returns structured error with zero metadata leakage
        allow.store(false, Ordering::SeqCst);
        dispatch_client_ui_tree_request(
            make_req(2),
            true,
            &allow,
            &pause,
            &uia,
            &sem,
            &fast_err_sem,
            mon.clone(),
            &ctrl_tx,
            &shutdown_rx,
        );
        match ctrl_rx.recv().await {
            Some(NativeMessage::UiTreeResponse(resp)) => {
                assert_eq!(resp.request_id, 2);
                assert!(!resp.ok);
                assert_eq!(resp.desktop_name, None);
                assert_eq!(resp.elapsed_ms, 0);
                assert!(resp.nodes.is_empty());
                assert!(resp.error.as_deref().unwrap_or("").contains("disabled"));
            }
            other => panic!("expected UiTreeResponse error, got {other:?}"),
        }

        // 3b. Fast-path error is still delivered reliably when ctrl_tx is transiently full
        let (bp_tx, mut bp_rx) = mpsc::channel::<NativeMessage>(1);
        bp_tx.send(NativeMessage::Pong(77)).await.unwrap();
        dispatch_client_ui_tree_request(
            make_req(22),
            true,
            &allow,
            &pause,
            &uia,
            &sem,
            &fast_err_sem,
            mon.clone(),
            &bp_tx,
            &shutdown_rx,
        );
        assert!(matches!(bp_rx.recv().await, Some(NativeMessage::Pong(77))));
        match tokio::time::timeout(std::time::Duration::from_secs(1), bp_rx.recv()).await {
            Ok(Some(NativeMessage::UiTreeResponse(resp))) => {
                assert_eq!(resp.request_id, 22);
                assert!(!resp.ok);
                assert!(resp.error.as_deref().unwrap_or("").contains("disabled"));
            }
            other => panic!("expected backpressured fast-path error, got {other:?}"),
        }

        // 4. Pause screen privacy shield blocks UI inspection with zero metadata leakage
        allow.store(true, Ordering::SeqCst);
        pause.store(true, Ordering::SeqCst);
        dispatch_client_ui_tree_request(
            make_req(3),
            true,
            &allow,
            &pause,
            &uia,
            &sem,
            &fast_err_sem,
            mon.clone(),
            &ctrl_tx,
            &shutdown_rx,
        );
        match ctrl_rx.recv().await {
            Some(NativeMessage::UiTreeResponse(resp)) => {
                assert_eq!(resp.request_id, 3);
                assert!(!resp.ok);
                assert_eq!(resp.desktop_name, None);
                assert_eq!(resp.elapsed_ms, 0);
                assert!(resp.nodes.is_empty());
                assert!(resp.error.as_deref().unwrap_or("").contains("paused"));
            }
            other => panic!("expected paused UiTreeResponse error, got {other:?}"),
        }
        pause.store(false, Ordering::SeqCst);

        // 5. Per-client semaphore rejects concurrent overlapping query cleanly
        let held = sem.clone().acquire_owned().await.unwrap();
        dispatch_client_ui_tree_request(
            make_req(4),
            true,
            &allow,
            &pause,
            &uia,
            &sem,
            &fast_err_sem,
            mon.clone(),
            &ctrl_tx,
            &shutdown_rx,
        );
        match ctrl_rx.recv().await {
            Some(NativeMessage::UiTreeResponse(resp)) => {
                assert_eq!(resp.request_id, 4);
                assert!(!resp.ok);
                assert!(resp.error.as_deref().unwrap_or("").contains("already in progress"));
            }
            other => panic!("expected busy UiTreeResponse error, got {other:?}"),
        }
        drop(held);

        // 6. Post-query TOCTOU revocation: flipping allow_ui_automation=false immediately after
        //    dispatching never returns nodes or desktop_name even if worker finishes.
        let (full_tx, mut full_rx) = mpsc::channel::<NativeMessage>(1);
        full_tx.send(NativeMessage::Pong(1)).await.unwrap();
        dispatch_client_ui_tree_request(
            make_req(5),
            true,
            &allow,
            &pause,
            &uia,
            &sem,
            &fast_err_sem,
            mon.clone(),
            &full_tx,
            &shutdown_rx,
        );
        allow.store(false, Ordering::SeqCst);
        // Drain Pong and verify the response (if still in-flight when toggled) is cleanly blocked or sanitized
        assert!(matches!(full_rx.recv().await, Some(NativeMessage::Pong(1))));
        if let Ok(Some(NativeMessage::UiTreeResponse(resp))) =
            tokio::time::timeout(std::time::Duration::from_secs(3), full_rx.recv()).await
            && !resp.ok
        {
            assert_eq!(resp.desktop_name, None);
            assert_eq!(resp.elapsed_ms, 0);
            assert!(resp.nodes.is_empty());
        }

        // 7. shutdown_rx cancellation releases client_uia_sem cleanly while ctrl_tx is full
        allow.store(true, Ordering::SeqCst);
        let (stuck_tx, _stuck_rx) = mpsc::channel::<NativeMessage>(1);
        stuck_tx.send(NativeMessage::Pong(9)).await.unwrap();
        dispatch_client_ui_tree_request(
            make_req(6),
            true,
            &allow,
            &pause,
            &uia,
            &sem,
            &fast_err_sem,
            mon,
            &stuck_tx,
            &shutdown_rx,
        );
        let _ = shutdown_tx.send(true);
        let reacquired = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            sem.clone().acquire_owned(),
        )
        .await;
        assert!(
            reacquired.is_ok(),
            "shutdown_rx cancellation must release client_uia_sem promptly"
        );
    }

    #[tokio::test]
    async fn window_control_dispatch_enforces_pause_input_scope_and_concurrency_cap() {
        use super::{UiAutomationHandle, dispatch_client_window_control_request};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::sync::{Semaphore, mpsc, watch};
        use versyxdesk_core::desktop::native_proto::{
            NativeMessage, WindowControlAction, WindowControlRequestPayload,
        };
        use versyxdesk_core::types::MonitorInfo;

        let uia = UiAutomationHandle::spawn();
        let allow_input = Arc::new(AtomicBool::new(true));
        let pause_screen = Arc::new(AtomicBool::new(false));
        let sem = Arc::new(Semaphore::new(1));
        let fast_err_sem = Arc::new(Semaphore::new(4));
        let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(8);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let mon = MonitorInfo {
            index: 0,
            name: "Primary".into(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            primary: true,
            hdr: false,
        };
        let make_check = |flag: &Arc<AtomicBool>| -> Arc<dyn Fn() -> bool + Send + Sync> {
            let f = flag.clone();
            Arc::new(move || f.load(Ordering::Acquire))
        };

        // 1. ViewOnly token (scope_allow_input=false) blocks Focus but still allows List!
        dispatch_client_window_control_request(
            WindowControlRequestPayload {
                request_id: 1,
                action: WindowControlAction::Focus { hwnd: 42 },
            },
            true,
            make_check(&allow_input),
            false,
            &pause_screen,
            &uia,
            &sem,
            &fast_err_sem,
            mon.clone(),
            &ctrl_tx,
            &shutdown_rx,
        );
        let msg = tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
            .unwrap();
        match msg {
            NativeMessage::WindowControlResponse(resp) => {
                assert!(!resp.ok);
                assert!(resp.error.as_deref().unwrap_or("").contains("access token"));
            }
            other => panic!("expected WindowControlResponse, got {other:?}"),
        }

        // 2. Host live allow_input=false blocks Focus even for full-control token
        allow_input.store(false, Ordering::SeqCst);
        dispatch_client_window_control_request(
            WindowControlRequestPayload {
                request_id: 2,
                action: WindowControlAction::Focus { hwnd: 42 },
            },
            true,
            make_check(&allow_input),
            true,
            &pause_screen,
            &uia,
            &sem,
            &fast_err_sem,
            mon.clone(),
            &ctrl_tx,
            &shutdown_rx,
        );
        let msg = tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
            .unwrap();
        match msg {
            NativeMessage::WindowControlResponse(resp) => {
                assert!(!resp.ok);
                assert!(resp.error.as_deref().unwrap_or("").contains("remote input is disabled"));
            }
            other => panic!("expected WindowControlResponse, got {other:?}"),
        }

        // 3. pause_screen=true blocks List with zero window disclosure
        allow_input.store(true, Ordering::SeqCst);
        pause_screen.store(true, Ordering::SeqCst);
        dispatch_client_window_control_request(
            WindowControlRequestPayload {
                request_id: 3,
                action: WindowControlAction::List,
            },
            true,
            make_check(&allow_input),
            true,
            &pause_screen,
            &uia,
            &sem,
            &fast_err_sem,
            mon.clone(),
            &ctrl_tx,
            &shutdown_rx,
        );
        let msg = tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
            .unwrap();
        match msg {
            NativeMessage::WindowControlResponse(resp) => {
                assert!(!resp.ok);
                assert!(resp.windows.is_empty());
                assert!(resp.error.as_deref().unwrap_or("").contains("paused"));
            }
            other => panic!("expected WindowControlResponse, got {other:?}"),
        }

        // 4. Concurrency cap rejects overlapping request when permit is held
        pause_screen.store(false, Ordering::SeqCst);
        let held = sem.clone().acquire_owned().await.unwrap();
        dispatch_client_window_control_request(
            WindowControlRequestPayload {
                request_id: 4,
                action: WindowControlAction::List,
            },
            true,
            make_check(&allow_input),
            true,
            &pause_screen,
            &uia,
            &sem,
            &fast_err_sem,
            mon,
            &ctrl_tx,
            &shutdown_rx,
        );
        let msg = tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
            .unwrap();
        match msg {
            NativeMessage::WindowControlResponse(resp) => {
                assert!(!resp.ok);
                assert!(resp.error.as_deref().unwrap_or("").contains("already in progress"));
            }
            other => panic!("expected WindowControlResponse, got {other:?}"),
        }
        drop(held);
        let _ = shutdown_tx.send(true);
    }

    #[test]
    fn host_m4_config_cli_flags_and_release_evaluation_enforce_policy() {
        use super::{
            HostAgentConfig, RemoteUpdateDecision, build_safe_relaunch_args,
            evaluate_remote_update_release, parse_cli_args_from,
        };

        // Legacy host.json defaults allowRemoteUpdate=false (opt-in) and allowDiscovery=true
        let legacy: HostAgentConfig = serde_json::from_str(
            r#"{"bind":"0.0.0.0","port":4685,"token":"VXD-DEMO-1111-2222-3333","fps":60}"#,
        )
        .unwrap();
        assert!(!legacy.allow_remote_update);
        assert!(legacy.allow_discovery);

        let modern: HostAgentConfig = serde_json::from_str(
            r#"{"bind":"0.0.0.0","port":4685,"token":"VXD-DEMO-1111-2222-3333","fps":60,"allowRemoteUpdate":true,"allowDiscovery":false}"#,
        )
        .unwrap();
        assert!(modern.allow_remote_update);
        assert!(!modern.allow_discovery);

        // CLI flag precedence + safe relaunch forwarding (including --headless, never secrets)
        let cli = parse_cli_args_from([
            "--headless",
            "--no-remote-update",
            "--allow-remote-update",
            "--allow-discovery",
            "--no-discovery",
            "--token",
            "VXD-SECRET-NEVER-FORWARD",
        ]);
        assert!(cli.headless);
        assert!(cli.allow_remote_update);
        assert!(!cli.no_remote_update);
        assert!(cli.no_discovery);
        assert!(!cli.allow_discovery);
        let relaunch = build_safe_relaunch_args(&cli);
        assert!(relaunch.iter().any(|a| a == "--headless"));
        // Persisted policy flags are NOT forwarded in relaunch args so Host Card toggles in host.json win.
        assert!(!relaunch.iter().any(|a| a == "--allow-remote-update" || a == "--no-remote-update"));
        assert!(!relaunch.iter().any(|a| a == "--allow-discovery" || a == "--no-discovery"));
        assert!(!relaunch.iter().any(|a| a == "--token" || a == "VXD-SECRET-NEVER-FORWARD"));

        // UpToDate outcome classification detects publishing-in-progress & unpublished requests
        let pub_in_progress = super::classify_up_to_date_outcome("0.1.9", Some("0.1.10"), None);
        assert_eq!(pub_in_progress.phase, versyxdesk_core::desktop::native_proto::HostUpdatePhase::Failed);
        assert!(pub_in_progress.error.as_deref().unwrap_or("").contains("still publishing"));

        let unpub_req = super::classify_up_to_date_outcome("0.1.9", Some("0.1.9"), Some("0.2.0"));
        assert_eq!(unpub_req.phase, versyxdesk_core::desktop::native_proto::HostUpdatePhase::Failed);
        assert!(unpub_req.error.as_deref().unwrap_or("").contains("not available"));

        let ok_cur = super::classify_up_to_date_outcome("0.1.10", Some("0.1.10"), None);
        assert_eq!(ok_cur.phase, versyxdesk_core::desktop::native_proto::HostUpdatePhase::UpToDate);

        // Release evaluation enforces stable SemVer & anti-downgrade
        assert_eq!(
            evaluate_remote_update_release("0.1.9", None, "0.1.10"),
            RemoteUpdateDecision::Proceed
        );
        assert_eq!(
            evaluate_remote_update_release("0.1.9", Some("0.1.10"), "0.1.10"),
            RemoteUpdateDecision::Proceed
        );
        assert_eq!(
            evaluate_remote_update_release("0.1.9", Some("0.1.10"), "0.1.11"),
            RemoteUpdateDecision::Proceed
        );
        assert!(matches!(
            evaluate_remote_update_release("0.1.10", None, "0.1.10"),
            RemoteUpdateDecision::AlreadyUpToDate(_)
        ));
        assert!(matches!(
            evaluate_remote_update_release("0.1.10", Some("0.1.9"), "0.1.11"),
            RemoteUpdateDecision::AlreadyUpToDate(_)
        ));
        assert!(matches!(
            evaluate_remote_update_release("0.1.9", Some("0.2.0"), "0.1.10"),
            RemoteUpdateDecision::Rejected(_)
        ));
        assert!(matches!(
            evaluate_remote_update_release("0.1.9", None, "0.1.10-rc.1"),
            RemoteUpdateDecision::Rejected(_)
        ));
    }

    #[test]
    fn host_policy_persistence_roundtrips_to_host_json_atomically() {
        use super::{HostAgentConfig, SharedHostState};

        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-host-m4-persist-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).expect("create temp test dir");

        let mut fixture = SharedHostState::new_test_fixture();
        fixture.data_dir = tmp_dir.clone();
        fixture.persist_config = true;

        fixture.set_allow_remote_update(true);
        fixture.set_allow_discovery(false);

        let raw = std::fs::read_to_string(tmp_dir.join("host.json")).expect("read persisted host.json");
        let parsed: HostAgentConfig = serde_json::from_str(&raw).expect("parse persisted host.json");
        assert!(parsed.allow_remote_update);
        assert!(!parsed.allow_discovery);
        if versyxdesk_core::store::vault::dpapi_supported() {
            assert!(versyxdesk_core::store::vault::is_dpapi_sealed(&parsed.token));
            assert_eq!(
                versyxdesk_core::store::vault::dpapi_unseal_string(
                    &parsed.token,
                    versyxdesk_core::store::vault::HOST_DPAPI_ENTROPY,
                )
                .expect("unseal host token"),
                "VXD-DEMO-1111-2222-3333"
            );
        } else {
            assert_eq!(parsed.token, "VXD-DEMO-1111-2222-3333");
        }

        // Startup CLI flags (--allow-remote-update / --no-discovery) also persist into host.json
        // so standalone self-update relaunches retain them without carrying stale CLI overrides.
        let cli_dir = tmp_dir.join("cli-persist");
        let cli = super::parse_cli_args_from([
            "--allow-remote-update",
            "--no-discovery",
            "--token",
            "VXD-DEMO-AAAA-BBBB-CCCC",
        ]);
        let loaded = super::load_or_create_host_config(&cli_dir, &cli).expect("load_or_create");
        assert!(loaded.allow_remote_update);
        assert!(!loaded.allow_discovery);
        let reloaded_raw = std::fs::read_to_string(cli_dir.join("host.json")).expect("read cli host.json");
        let reloaded: HostAgentConfig = serde_json::from_str(&reloaded_raw).expect("parse cli host.json");
        assert!(reloaded.allow_remote_update);
        assert!(!reloaded.allow_discovery);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[tokio::test]
    async fn remote_update_dispatch_enforces_legacy_policy_and_single_flight_lock() {
        use super::{
            RemoteUpdateInFlightGuard, SharedHostState, dispatch_client_remote_update_request,
        };
        use std::sync::Arc;
        use std::sync::atomic::Ordering;
        use tokio::sync::{Semaphore, mpsc, watch};
        use versyxdesk_core::desktop::native_proto::{
            HostUpdatePhase, HostUpdateRequestPayload, NativeMessage,
        };

        let mut fixture = SharedHostState::new_test_fixture();
        fixture.remote_update_eligible = true;
        let shared = Arc::new(fixture);
        let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(8);
        let fast_err_sem = Arc::new(Semaphore::new(4));
        let (_sh_tx, sh_rx) = watch::channel(false);

        // 1. Legacy client (`client_remote_update_capable == false`) MUST receive zero 0x1B messages
        dispatch_client_remote_update_request(
            HostUpdateRequestPayload {
                target_version: Some("0.1.10".into()),
            },
            false,
            &shared,
            &ctrl_tx,
            &fast_err_sem,
            &sh_rx,
        );
        assert!(ctrl_rx.try_recv().is_err());
        assert!(!shared.remote_update_in_progress.load(Ordering::Acquire));

        // 2. Ineligible install (`remote_update_eligible == false`) notifies capable clients with Failed
        let ineligible_shared = Arc::new(SharedHostState::new_test_fixture());
        dispatch_client_remote_update_request(
            HostUpdateRequestPayload {
                target_version: Some("0.1.10".into()),
            },
            true,
            &ineligible_shared,
            &ctrl_tx,
            &fast_err_sem,
            &sh_rx,
        );
        match ctrl_rx.try_recv() {
            Ok(NativeMessage::HostUpdateStatus(st)) => {
                assert_eq!(st.phase, HostUpdatePhase::Failed);
                assert!(st.error.as_deref().unwrap_or("").contains("does not support"));
            }
            other => panic!("expected Failed status for ineligible host, got {other:?}"),
        }

        // 3. Invalid target_version rejects with Failed immediately
        dispatch_client_remote_update_request(
            HostUpdateRequestPayload {
                target_version: Some("not-semver!".into()),
            },
            true,
            &shared,
            &ctrl_tx,
            &fast_err_sem,
            &sh_rx,
        );
        match ctrl_rx.try_recv() {
            Ok(NativeMessage::HostUpdateStatus(st)) => {
                assert_eq!(st.phase, HostUpdatePhase::Failed);
                assert!(st.error.is_some());
            }
            other => panic!("expected Failed status for invalid target_version, got {other:?}"),
        }

        // 4. Default opt-in policy (`allow_remote_update == false`) rejects with Failed immediately
        dispatch_client_remote_update_request(
            HostUpdateRequestPayload {
                target_version: Some("0.1.10".into()),
            },
            true,
            &shared,
            &ctrl_tx,
            &fast_err_sem,
            &sh_rx,
        );
        match ctrl_rx.try_recv() {
            Ok(NativeMessage::HostUpdateStatus(st)) => {
                assert_eq!(st.phase, HostUpdatePhase::Failed);
                assert!(st.error.as_deref().unwrap_or("").contains("disabled"));
            }
            other => panic!("expected Failed status for disabled policy, got {other:?}"),
        }
        assert!(!shared.remote_update_in_progress.load(Ordering::Acquire));

        // 5. Single-flight lock blocks concurrent update requests and releases cleanly on Drop
        shared.set_allow_remote_update(true);
        let held = RemoteUpdateInFlightGuard::try_acquire(shared.remote_update_in_progress.clone())
            .expect("first lock acquire");
        assert!(
            RemoteUpdateInFlightGuard::try_acquire(shared.remote_update_in_progress.clone())
                .is_none()
        );
        dispatch_client_remote_update_request(
            HostUpdateRequestPayload {
                target_version: Some("0.1.10".into()),
            },
            true,
            &shared,
            &ctrl_tx,
            &fast_err_sem,
            &sh_rx,
        );
        match ctrl_rx.try_recv() {
            Ok(NativeMessage::HostUpdateStatus(st)) => {
                assert_eq!(st.phase, HostUpdatePhase::Failed);
                assert!(st.error.as_deref().unwrap_or("").contains("already in progress"));
            }
            other => panic!("expected Failed status for single-flight conflict, got {other:?}"),
        }

        // 6. Full `ctrl_tx` backpressure still delivers immediate Failed via bounded async fallback
        let (full_tx, mut full_rx) = mpsc::channel::<NativeMessage>(1);
        full_tx.try_send(NativeMessage::Pong(1)).expect("fill channel");
        dispatch_client_remote_update_request(
            HostUpdateRequestPayload {
                target_version: Some("0.1.10".into()),
            },
            true,
            &shared,
            &full_tx,
            &fast_err_sem,
            &sh_rx,
        );
        assert!(matches!(full_rx.recv().await, Some(NativeMessage::Pong(1))));
        let delivered = tokio::time::timeout(std::time::Duration::from_secs(1), full_rx.recv())
            .await
            .expect("bounded fallback delivers Failed after channel drains");
        assert!(matches!(
            delivered,
            Some(NativeMessage::HostUpdateStatus(st)) if st.phase == HostUpdatePhase::Failed
        ));

        drop(held);
        assert!(!shared.remote_update_in_progress.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn chunked_file_transfer_v2_upload_download_cancel_and_policy_work_end_to_end() {
        use super::{
            ActiveHostTransfer, HOST_PART_FILE_PREFIX, SharedHostState,
            dispatch_client_file_chunk_upload, dispatch_client_file_list_request,
            dispatch_client_file_transfer_begin, dispatch_client_file_transfer_cancel,
            list_host_transfer_files, negotiate_client_file_transfer_v2,
        };
        use std::collections::HashMap;
        use std::sync::atomic::Ordering;
        use std::sync::{Arc, Mutex};
        use tokio::sync::{Semaphore, mpsc, watch};
        use versyxdesk_core::desktop::native_proto::{
            ClientAuthPayload, FILE_CHUNK_SIZE, FileChunkPayload, FileListRequestPayload,
            FileTransferBeginPayload, FileTransferCancelPayload, FileTransferDirection,
            FileTransferPhase, IncrementalSha256, MAX_CONCURRENT_FILE_TRANSFERS, NativeMessage,
        };

        // 1. Legacy v0.1.15 ClientAuth omits fileTransferV2Capable -> never emits v2 messages
        let legacy_auth: ClientAuthPayload = serde_json::from_value(serde_json::json!({
            "hmacSha256": vec![1u8; 32],
            "clientNonce": vec![2u8; 32],
            "clientName": "VersyxDesk-0.1.15",
            "preferredQuality": 82
        }))
        .unwrap();
        assert!(!legacy_auth.file_transfer_v2_capable);
        assert!(!negotiate_client_file_transfer_v2(&legacy_auth, true));

        let modern_auth = ClientAuthPayload {
            file_transfer_v2_capable: true,
            ..legacy_auth
        };
        assert!(negotiate_client_file_transfer_v2(&modern_auth, true));
        assert!(!negotiate_client_file_transfer_v2(&modern_auth, false));

        // Set up isolated temporary transfers directory
        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-host-m8-p1-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let mut fixture = SharedHostState::new_test_fixture();
        fixture.transfers_dir = tmp_dir.clone();
        let shared = Arc::new(fixture);
        let active_transfers: Arc<Mutex<HashMap<u64, ActiveHostTransfer>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let list_sem = Arc::new(Semaphore::new(2));
        let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(32);
        let (bulk_tx, mut bulk_rx) = mpsc::channel::<NativeMessage>(4);
        let (_sh_tx, mut sh_rx) = watch::channel(false);

        // Legacy client gets zero replies on FileListRequest
        dispatch_client_file_list_request(
            FileListRequestPayload { request_id: 1 },
            false,
            &shared,
            &ctrl_tx,
            &list_sem,
            &sh_rx,
        );
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(60), ctrl_rx.recv())
                .await
                .is_err()
        );

        // 2. Multi-chunk upload (3 chunks = ~600 KiB) with SHA-256 verification
        let payload: Vec<u8> = (0..(FILE_CHUNK_SIZE * 2 + 12_345))
            .map(|i| ((i * 31 + 7) & 0xFF) as u8)
            .collect();
        let mut h = IncrementalSha256::new();
        h.update(&payload);
        let expected_sha = h.finalize_hex();

        let audit_sid = shared.record_audit_session_start(
            "Transfer-Test-Client",
            std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 77)),
        );

        dispatch_client_file_transfer_begin(
            FileTransferBeginPayload {
                transfer_id: 10,
                direction: FileTransferDirection::Upload,
                filename: "multi-chunk.bin".into(),
                total_bytes: payload.len() as u64,
                sha256: Some(expected_sha.clone()),
                relative_path: None,
                remote_dir: None,
                resume_key: None,
                resume_offset: None,
                resume_prefix_sha256: None,
            },
            true,
            &shared,
            Some(audit_sid),
            &active_transfers,
            &ctrl_tx,
            &bulk_tx,
            &sh_rx,
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::FileTransferEvent(ev)) => {
                assert_eq!(ev.transfer_id, 10);
                assert_eq!(ev.phase, FileTransferPhase::Accepted);
            }
            other => panic!("expected Accepted, got {other:?}"),
        }

        let mut offset = 0usize;
        let mut seq = 0u32;
        while offset < payload.len() {
            let end = (offset + FILE_CHUNK_SIZE).min(payload.len());
            let eof = end == payload.len();
            dispatch_client_file_chunk_upload(
                FileChunkPayload {
                    transfer_id: 10,
                    seq,
                    offset: offset as u64,
                    eof,
                    data: payload[offset..end].to_vec(),
                },
                &active_transfers,
                &mut sh_rx,
            )
            .await;
            offset = end;
            seq += 1;
        }

        let completed = loop {
            match tokio::time::timeout(std::time::Duration::from_secs(3), ctrl_rx.recv())
                .await
                .unwrap()
                .unwrap()
            {
                NativeMessage::FileTransferEvent(ev) if ev.phase == FileTransferPhase::Progress => {
                    continue;
                }
                NativeMessage::FileTransferEvent(ev) => break ev,
                other => panic!("unexpected msg: {other:?}"),
            }
        };
        assert_eq!(completed.phase, FileTransferPhase::Completed);
        assert_eq!(completed.sha256.as_deref(), Some(expected_sha.as_str()));
        assert_eq!(std::fs::read(tmp_dir.join("multi-chunk.bin")).unwrap(), payload);

        // 3. List skips `.vxd-part-*` temp files and includes regular uploaded files
        std::fs::write(tmp_dir.join(format!("{HOST_PART_FILE_PREFIX}stale.tmp")), b"temp").unwrap();
        let listed = list_host_transfer_files(&tmp_dir).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "multi-chunk.bin");
        assert_eq!(listed[0].size, payload.len() as u64);

        dispatch_client_file_list_request(
            FileListRequestPayload { request_id: 42 },
            true,
            &shared,
            &ctrl_tx,
            &list_sem,
            &sh_rx,
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::FileListResponse(resp)) => {
                assert_eq!(resp.request_id, 42);
                assert!(resp.ok);
                assert_eq!(resp.files.len(), 1);
                assert_eq!(resp.files[0].name, "multi-chunk.bin");
            }
            other => panic!("expected FileListResponse, got {other:?}"),
        }

        // 4. Download streams chunks on bulk_tx followed in strict FIFO order by Completed on bulk_tx
        dispatch_client_file_transfer_begin(
            FileTransferBeginPayload {
                transfer_id: 11,
                direction: FileTransferDirection::Download,
                filename: "multi-chunk.bin".into(),
                total_bytes: 0,
                sha256: None,
                relative_path: None,
                remote_dir: None,
                resume_key: None,
                resume_offset: None,
                resume_prefix_sha256: None,
            },
            true,
            &shared,
            Some(audit_sid),
            &active_transfers,
            &ctrl_tx,
            &bulk_tx,
            &sh_rx,
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), bulk_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::FileTransferEvent(ev)) => {
                assert_eq!(ev.transfer_id, 11);
                assert_eq!(ev.phase, FileTransferPhase::Accepted);
                assert_eq!(ev.total_bytes, payload.len() as u64);
            }
            other => panic!("expected Download Accepted, got {other:?}"),
        }
        let mut received = Vec::new();
        let mut saw_eof = false;
        let dl_done = loop {
            match tokio::time::timeout(std::time::Duration::from_secs(3), bulk_rx.recv())
                .await
                .unwrap()
                .unwrap()
            {
                NativeMessage::FileChunkData(ch) => {
                    assert_eq!(ch.transfer_id, 11);
                    assert_eq!(ch.offset, received.len() as u64);
                    received.extend_from_slice(&ch.data);
                    if ch.eof {
                        saw_eof = true;
                    }
                }
                NativeMessage::FileTransferEvent(ev) => break ev,
                other => panic!("unexpected bulk msg: {other:?}"),
            }
        };
        assert!(saw_eof);
        assert_eq!(dl_done.phase, FileTransferPhase::Completed);
        assert_eq!(dl_done.sha256.as_deref(), Some(expected_sha.as_str()));
        assert_eq!(received, payload);

        // 5. Mid-transfer cancellation deletes temporary `.vxd-part-*.tmp` file cleanly
        let _ = std::fs::remove_file(tmp_dir.join(format!("{HOST_PART_FILE_PREFIX}stale.tmp")));
        dispatch_client_file_transfer_begin(
            FileTransferBeginPayload {
                transfer_id: 12,
                direction: FileTransferDirection::Upload,
                filename: "cancelled.bin".into(),
                total_bytes: 1024 * 1024,
                sha256: None,
                relative_path: None,
                remote_dir: None,
                resume_key: None,
                resume_offset: None,
                resume_prefix_sha256: None,
            },
            true,
            &shared,
            Some(audit_sid),
            &active_transfers,
            &ctrl_tx,
            &bulk_tx,
            &sh_rx,
        );
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap();
        dispatch_client_file_chunk_upload(
            FileChunkPayload {
                transfer_id: 12,
                seq: 0,
                offset: 0,
                eof: false,
                data: vec![0xAA; 4096],
            },
            &active_transfers,
            &mut sh_rx,
        )
        .await;
        dispatch_client_file_transfer_cancel(
            FileTransferCancelPayload {
                transfer_id: 12,
                reason: Some("user cancelled".into()),
            },
            &active_transfers,
        );
        let cancel_ev = loop {
            match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
                .await
                .unwrap()
                .unwrap()
            {
                NativeMessage::FileTransferEvent(ev)
                    if ev.transfer_id == 12 && ev.phase != FileTransferPhase::Progress =>
                {
                    break ev;
                }
                _ => {}
            }
        };
        assert_eq!(cancel_ev.phase, FileTransferPhase::Cancelled);
        assert!(!tmp_dir.join("cancelled.bin").exists());
        // Wait briefly for slot guard & HostPartFileGuard drop
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let stray_parts: Vec<_> = std::fs::read_dir(&tmp_dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(HOST_PART_FILE_PREFIX))
            .collect();
        assert!(stray_parts.is_empty(), "stray part files left behind: {stray_parts:?}");

        // Audit log must have recorded the completed upload & download, and NOT the cancelled transfer.
        let audit_snap = shared.recent_audit_sessions_snapshot(5);
        assert_eq!(audit_snap.len(), 1);
        assert_eq!(audit_snap[0].files_received, vec!["multi-chunk.bin"]);
        assert_eq!(audit_snap[0].bytes_received, payload.len() as u64);
        assert_eq!(audit_snap[0].files_sent, vec!["multi-chunk.bin"]);
        assert_eq!(audit_snap[0].bytes_sent, payload.len() as u64);

        // 6. Concurrency cap rejects (MAX_CONCURRENT_FILE_TRANSFERS + 1)th active upload cleanly
        for i in 0..MAX_CONCURRENT_FILE_TRANSFERS {
            let tid = 20 + i as u64;
            dispatch_client_file_transfer_begin(
                FileTransferBeginPayload {
                    transfer_id: tid,
                    direction: FileTransferDirection::Upload,
                    filename: format!("hold-{i}.bin"),
                    total_bytes: 1024,
                    sha256: None,
                    relative_path: None,
                    remote_dir: None,
                    resume_key: None,
                    resume_offset: None,
                    resume_prefix_sha256: None,
                },
                true,
                &shared,
                Some(audit_sid),
                &active_transfers,
                &ctrl_tx,
                &bulk_tx,
                &sh_rx,
            );
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
                .await
                .unwrap();
        }
        dispatch_client_file_transfer_begin(
            FileTransferBeginPayload {
                transfer_id: 99,
                direction: FileTransferDirection::Upload,
                filename: "overflow.bin".into(),
                total_bytes: 1024,
                sha256: None,
                relative_path: None,
                remote_dir: None,
                resume_key: None,
                resume_offset: None,
                resume_prefix_sha256: None,
            },
            true,
            &shared,
            Some(audit_sid),
            &active_transfers,
            &ctrl_tx,
            &bulk_tx,
            &sh_rx,
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::FileTransferEvent(ev)) => {
                assert_eq!(ev.transfer_id, 99);
                assert_eq!(ev.phase, FileTransferPhase::Failed);
                assert!(ev.error.as_deref().unwrap_or("").contains("concurrent"));
            }
            other => panic!("expected concurrency limit Failed, got {other:?}"),
        }

        // 7. Live allow_files=false revocation aborts active uploads & blocks new listings
        shared.allow_files.store(false, Ordering::SeqCst);
        for i in 0..MAX_CONCURRENT_FILE_TRANSFERS {
            dispatch_client_file_chunk_upload(
                FileChunkPayload {
                    transfer_id: 20 + i as u64,
                    seq: 0,
                    offset: 0,
                    eof: true,
                    data: vec![1u8; 1024],
                },
                &active_transfers,
                &mut sh_rx,
            )
            .await;
        }
        let mut saw_failed = 0usize;
        while saw_failed < MAX_CONCURRENT_FILE_TRANSFERS {
            if let Ok(Some(NativeMessage::FileTransferEvent(ev))) =
                tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv()).await
            {
                if ev.transfer_id >= 20 && ev.phase == FileTransferPhase::Failed {
                    assert!(ev.error.as_deref().unwrap_or("").contains("disabled"));
                    saw_failed += 1;
                }
            } else {
                break;
            }
        }
        assert_eq!(saw_failed, MAX_CONCURRENT_FILE_TRANSFERS);

        dispatch_client_file_list_request(
            FileListRequestPayload { request_id: 77 },
            true,
            &shared,
            &ctrl_tx,
            &list_sem,
            &sh_rx,
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::FileListResponse(resp)) => {
                assert_eq!(resp.request_id, 77);
                assert!(!resp.ok);
                assert!(resp.error.as_deref().unwrap_or("").contains("disabled"));
            }
            other => panic!("expected disabled FileListResponse, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn reparse_tag_classification_and_ntfs_junction_rejection_work() {
        use super::{
            HOST_PART_FILE_PREFIX, list_host_transfer_files, open_host_transfer_file_for_download,
            prepare_host_upload_staging, save_incoming_file,
        };
        use versyxdesk_core::desktop::native_proto::{
            cleanup_stale_part_files, is_cloud_files_reparse_tag,
            validate_dir_chain_no_disallowed_reparse,
        };

        // 1. OneDrive Cloud Files tags (IO_REPARSE_TAG_CLOUD..CLOUD_F) are allowed;
        //    symlinks, NTFS junctions, AppExecLinks, and unknown tags are fail-closed rejected.
        assert!(is_cloud_files_reparse_tag(0x9000_001A));
        assert!(is_cloud_files_reparse_tag(0x9000_101A));
        assert!(is_cloud_files_reparse_tag(0x9000_201A));
        assert!(is_cloud_files_reparse_tag(0x9000_F01A));
        assert!(!is_cloud_files_reparse_tag(0xA000_000C)); // IO_REPARSE_TAG_SYMLINK
        assert!(!is_cloud_files_reparse_tag(0xA000_0003)); // IO_REPARSE_TAG_MOUNT_POINT (junction)
        assert!(!is_cloud_files_reparse_tag(0x8000_001B)); // IO_REPARSE_TAG_APPEXECLINK
        assert!(!is_cloud_files_reparse_tag(0x0000_0000));
        assert!(!is_cloud_files_reparse_tag(0x1234_5678));

        // 2. Orphan part-file sweep removes stale `.vxd-part-*.tmp` only
        let tmp_root = std::env::temp_dir().join(format!(
            "versyxdesk-host-m8-junction-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_root);
        let secret_dir = tmp_root.join("secret_target");
        std::fs::create_dir_all(&secret_dir).unwrap();
        std::fs::write(secret_dir.join("host.json"), b"{\"token\":\"VXD-DEMO-SECRET\"}").unwrap();
        std::fs::write(
            secret_dir.join(format!("{HOST_PART_FILE_PREFIX}old.tmp")),
            b"stale",
        )
        .unwrap();
        let removed = cleanup_stale_part_files(
            &secret_dir,
            HOST_PART_FILE_PREFIX,
            std::time::Duration::ZERO,
        );
        assert_eq!(removed, 1);
        assert!(secret_dir.join("host.json").exists());

        // 3. On Windows, creating an unprivileged NTFS junction for `transfers_dir` MUST be
        //    rejected by validate_dir_chain, list, download, upload staging, and legacy save.
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;

            let junction_dir = tmp_root.join("transfers_junction");
            let status = std::process::Command::new("cmd.exe")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &junction_dir.to_string_lossy(),
                    &secret_dir.to_string_lossy(),
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .expect("spawn cmd mklink /J");
            assert!(status.success(), "mklink /J should succeed without admin");

            assert!(validate_dir_chain_no_disallowed_reparse(&junction_dir).is_err());
            assert!(list_host_transfer_files(&junction_dir).is_err());
            assert!(open_host_transfer_file_for_download(&junction_dir, "host.json").is_err());
            assert!(prepare_host_upload_staging(&junction_dir, "pwn.txt", 1).is_err());
            let legacy_ack = save_incoming_file(&junction_dir, "pwn.txt", b"nope");
            assert!(!legacy_ack.ok);
            assert!(!secret_dir.join("pwn.txt").exists());

            // Remove junction safely (remove_dir unlinks the reparse point without deleting target)
            let _ = std::fs::remove_dir(&junction_dir);
        }

        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    #[tokio::test]
    async fn chunked_file_transfer_v2_supports_zero_byte_upload_and_download() {
        use super::{
            ActiveHostTransfer, SharedHostState, dispatch_client_file_chunk_upload,
            dispatch_client_file_transfer_begin,
        };
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};
        use tokio::sync::{mpsc, watch};
        use versyxdesk_core::desktop::native_proto::{
            FileChunkPayload, FileTransferBeginPayload, FileTransferDirection, FileTransferPhase,
            NativeMessage,
        };

        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-host-m8-zero-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let mut fixture = SharedHostState::new_test_fixture();
        fixture.transfers_dir = tmp_dir.clone();
        let shared = Arc::new(fixture);
        let active_transfers: Arc<Mutex<HashMap<u64, ActiveHostTransfer>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(16);
        let (bulk_tx, mut bulk_rx) = mpsc::channel::<NativeMessage>(4);
        let (_sh_tx, mut sh_rx) = watch::channel(false);

        const EMPTY_SHA: &str =
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

        // 0-byte upload
        dispatch_client_file_transfer_begin(
            FileTransferBeginPayload {
                transfer_id: 1,
                direction: FileTransferDirection::Upload,
                filename: "empty.txt".into(),
                total_bytes: 0,
                sha256: Some(EMPTY_SHA.into()),
                relative_path: None,
                remote_dir: None,
                resume_key: None,
                resume_offset: None,
                resume_prefix_sha256: None,
            },
            true,
            &shared,
            None,
            &active_transfers,
            &ctrl_tx,
            &bulk_tx,
            &sh_rx,
        );
        assert!(matches!(
            tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
                .await
                .unwrap(),
            Some(NativeMessage::FileTransferEvent(ev)) if ev.phase == FileTransferPhase::Accepted
        ));
        dispatch_client_file_chunk_upload(
            FileChunkPayload {
                transfer_id: 1,
                seq: 0,
                offset: 0,
                eof: true,
                data: Vec::new(),
            },
            &active_transfers,
            &mut sh_rx,
        )
        .await;
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::FileTransferEvent(ev)) => {
                assert_eq!(ev.phase, FileTransferPhase::Completed);
                assert_eq!(ev.sha256.as_deref(), Some(EMPTY_SHA));
            }
            other => panic!("expected Completed, got {other:?}"),
        }
        assert_eq!(std::fs::read(tmp_dir.join("empty.txt")).unwrap(), Vec::<u8>::new());

        // 0-byte download
        dispatch_client_file_transfer_begin(
            FileTransferBeginPayload {
                transfer_id: 2,
                direction: FileTransferDirection::Download,
                filename: "empty.txt".into(),
                total_bytes: 0,
                sha256: None,
                relative_path: None,
                remote_dir: None,
                resume_key: None,
                resume_offset: None,
                resume_prefix_sha256: None,
            },
            true,
            &shared,
            None,
            &active_transfers,
            &ctrl_tx,
            &bulk_tx,
            &sh_rx,
        );
        assert!(matches!(
            tokio::time::timeout(std::time::Duration::from_secs(2), bulk_rx.recv())
                .await
                .unwrap(),
            Some(NativeMessage::FileTransferEvent(ev)) if ev.phase == FileTransferPhase::Accepted && ev.total_bytes == 0
        ));
        assert!(matches!(
            tokio::time::timeout(std::time::Duration::from_secs(2), bulk_rx.recv())
                .await
                .unwrap(),
            Some(NativeMessage::FileChunkData(ch)) if ch.eof && ch.data.is_empty()
        ));
        assert!(matches!(
            tokio::time::timeout(std::time::Duration::from_secs(2), bulk_rx.recv())
                .await
                .unwrap(),
            Some(NativeMessage::FileTransferEvent(ev))
                if ev.phase == FileTransferPhase::Completed && ev.sha256.as_deref() == Some(EMPTY_SHA)
        ));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn m8_p2_power_policy_defaults_cli_and_disconnect_notice() {
        use super::{
            HostAgentConfig, HostDisconnectKind, disconnect_notice_for_kind,
            negotiate_client_power_actions, parse_cli_args_from,
        };

        // Host config defaults to opt-in disabled (`allow_power_actions = false`)
        let cfg: HostAgentConfig = serde_json::from_str(
            r#"{"token":"VXD-DEMO-1111-2222-3333","bind":"127.0.0.1","port":14685,"fps":30}"#,
        )
        .unwrap();
        assert!(!cfg.allow_power_actions);

        // CLI flag toggles parse cleanly & safe relaunch omits policy override flags
        let enabled = parse_cli_args_from(["versyxdesk-host", "--allow-power-actions"]);
        assert!(enabled.allow_power_actions);
        let relaunch_args = super::build_safe_relaunch_args(&enabled);
        assert!(
            !relaunch_args
                .iter()
                .any(|a| a == "--allow-power-actions" || a == "--no-power-actions")
        );
        let disabled = parse_cli_args_from(["versyxdesk-host", "--no-power-actions"]);
        assert!(!disabled.allow_power_actions);

        // Policy persistence roundtrip to host.json via set_allow_power_actions
        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-host-m8-power-persist-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let mut fixture = super::SharedHostState::new_test_fixture();
        fixture.data_dir = tmp_dir.clone();
        fixture.persist_config = true;
        assert!(!fixture
            .allow_power_actions
            .load(std::sync::atomic::Ordering::Acquire));
        fixture.set_allow_power_actions(true);
        let persisted_raw = std::fs::read_to_string(tmp_dir.join("host.json")).unwrap();
        let persisted: HostAgentConfig = serde_json::from_str(&persisted_raw).unwrap();
        assert!(persisted.allow_power_actions);
        fixture.set_allow_power_actions(false);
        let persisted2: HostAgentConfig =
            serde_json::from_str(&std::fs::read_to_string(tmp_dir.join("host.json")).unwrap())
                .unwrap();
        assert!(!persisted2.allow_power_actions);

        // CLI flag `--allow-power-actions` persists into host.json on load_or_create_host_config
        let cli_dir = tmp_dir.join("cli-power-persist");
        let cli_en = parse_cli_args_from([
            "--allow-power-actions",
            "--token",
            "VXD-DEMO-POWER-CLI-0001",
        ]);
        let loaded = super::load_or_create_host_config(&cli_dir, &cli_en).unwrap();
        assert!(loaded.allow_power_actions);
        let cli_dis = parse_cli_args_from(["--no-power-actions"]);
        let loaded2 = super::load_or_create_host_config(&cli_dir, &cli_dis).unwrap();
        assert!(!loaded2.allow_power_actions);
        let _ = std::fs::remove_dir_all(&tmp_dir);

        // Legacy clients (<= v0.1.15) never negotiate power actions
        let legacy_auth: versyxdesk_core::desktop::native_proto::ClientAuthPayload =
            serde_json::from_value(serde_json::json!({
                "hmacSha256": vec![1u8; 32],
                "clientNonce": vec![2u8; 32],
                "clientName": "Legacy",
                "preferredQuality": 82
            }))
            .unwrap();
        let mut modern_auth = legacy_auth.clone();
        modern_auth.power_actions_capable = true;
        assert!(!negotiate_client_power_actions(&legacy_auth, true));
        assert!(!negotiate_client_power_actions(&legacy_auth, false));
        assert!(!negotiate_client_power_actions(&modern_auth, false));
        assert!(negotiate_client_power_actions(&modern_auth, true));

        // Sleep disconnect notice disables auto-reconnect so client does not hammer sleeping PC
        let sleep_notice = disconnect_notice_for_kind(HostDisconnectKind::HostPowerSleep);
        assert!(!sleep_notice.allow_reconnect);
        assert!(sleep_notice.reason.to_ascii_lowercase().contains("sleep"));
    }

    #[tokio::test]
    async fn m8_p2_power_action_dispatch_enforces_policy_single_flight_and_disconnect_modes() {
        use super::{
            HostDisconnectKind, SharedHostState,
            dispatch_client_power_action_request_with_executor,
        };
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use tokio::sync::{mpsc, watch};
        use versyxdesk_core::desktop::native_proto::{
            NativeMessage, PowerActionKind, PowerActionRequestPayload,
        };

        let fixture = SharedHostState::new_test_fixture();
        let shared = Arc::new(fixture);
        let audit_sid = shared.record_audit_session_start(
            "Power-Test-Client",
            std::net::IpAddr::V4(std::net::Ipv4Addr::new(198, 51, 100, 40)),
        );
        let mut disc_rx = shared.disconnect_tx.subscribe();
        let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(16);
        let (_sh_tx, sh_rx) = watch::channel(false);
        let fast_sem = Arc::new(tokio::sync::Semaphore::new(4));

        // 1. Legacy client (`client_capable = false`) is silently ignored (zero 0x40 emitted)
        let called = Arc::new(AtomicBool::new(false));
        let called_cl = called.clone();
        dispatch_client_power_action_request_with_executor(
            PowerActionRequestPayload {
                request_id: 1,
                action: PowerActionKind::Lock,
            },
            false,
            &shared,
            Some(audit_sid),
            &ctrl_tx,
            &sh_rx,
            &fast_sem,
            || Ok(()),
            move |_| {
                called_cl.store(true, Ordering::SeqCst);
                Ok(())
            },
        );
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        assert!(!called.load(Ordering::SeqCst));
        assert!(ctrl_rx.try_recv().is_err());

        // 2. Default `allow_power_actions = false` rejects cleanly with PolicyDisabled and never calls executor
        let called_dis = Arc::new(AtomicBool::new(false));
        let called_dis_cl = called_dis.clone();
        dispatch_client_power_action_request_with_executor(
            PowerActionRequestPayload {
                request_id: 2,
                action: PowerActionKind::Lock,
            },
            true,
            &shared,
            Some(audit_sid),
            &ctrl_tx,
            &sh_rx,
            &fast_sem,
            || Ok(()),
            move |_| {
                called_dis_cl.store(true, Ordering::SeqCst);
                Ok(())
            },
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::PowerActionResult(res)) => {
                assert_eq!(res.request_id, 2);
                assert!(!res.ok);
                assert_eq!(
                    res.code,
                    Some(versyxdesk_core::desktop::native_proto::PowerActionErrorCode::PolicyDisabled)
                );
            }
            other => panic!("expected rejected PowerActionResult, got {other:?}"),
        }
        assert!(!called_dis.load(Ordering::SeqCst));

        // 3. Enable policy -> Lock executes once and returns ok=true (no host disconnect broadcast)
        shared.allow_power_actions.store(true, Ordering::Release);
        let lock_count = Arc::new(AtomicUsize::new(0));
        let lock_count_cl = lock_count.clone();
        dispatch_client_power_action_request_with_executor(
            PowerActionRequestPayload {
                request_id: 3,
                action: PowerActionKind::Lock,
            },
            true,
            &shared,
            Some(audit_sid),
            &ctrl_tx,
            &sh_rx,
            &fast_sem,
            || Ok(()),
            move |kind| {
                assert_eq!(kind, PowerActionKind::Lock);
                lock_count_cl.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::PowerActionResult(res)) => {
                assert_eq!(res.request_id, 3);
                assert_eq!(res.action, PowerActionKind::Lock);
                assert!(res.ok);
            }
            other => panic!("expected Lock ok PowerActionResult, got {other:?}"),
        }
        assert_eq!(lock_count.load(Ordering::SeqCst), 1);
        assert!(disc_rx.try_recv().is_err());

        // 4. Single-flight concurrency guard rejects overlapping request with Busy code
        shared.power_action_in_progress.store(true, Ordering::Release);
        dispatch_client_power_action_request_with_executor(
            PowerActionRequestPayload {
                request_id: 4,
                action: PowerActionKind::Lock,
            },
            true,
            &shared,
            Some(audit_sid),
            &ctrl_tx,
            &sh_rx,
            &fast_sem,
            || Ok(()),
            |_| panic!("executor must not run when another power action is in progress"),
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::PowerActionResult(res)) => {
                assert_eq!(res.request_id, 4);
                assert!(!res.ok);
                assert_eq!(
                    res.code,
                    Some(versyxdesk_core::desktop::native_proto::PowerActionErrorCode::Busy)
                );
            }
            other => panic!("expected busy PowerActionResult, got {other:?}"),
        }
        shared
            .power_action_in_progress
            .store(false, Ordering::Release);

        // 5a. Sleep preflight failure returns OsFailed and NEVER disconnects clients
        dispatch_client_power_action_request_with_executor(
            PowerActionRequestPayload {
                request_id: 50,
                action: PowerActionKind::Sleep,
            },
            true,
            &shared,
            Some(audit_sid),
            &ctrl_tx,
            &sh_rx,
            &fast_sem,
            || Err("sleep disabled by power policy".into()),
            |_| panic!("executor must not run when sleep preflight fails"),
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::PowerActionResult(res)) => {
                assert_eq!(res.request_id, 50);
                assert!(!res.ok);
                assert_eq!(
                    res.code,
                    Some(versyxdesk_core::desktop::native_proto::PowerActionErrorCode::OsFailed)
                );
            }
            other => panic!("expected Sleep preflight failure, got {other:?}"),
        }
        assert!(disc_rx.try_recv().is_err());

        let dl0 = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        while shared.power_action_in_progress.load(Ordering::Acquire)
            && tokio::time::Instant::now() < dl0
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        // 5b. Sleep with passing preflight emits ok=true, broadcasts HostPowerSleep (allow_reconnect=false), and invokes executor
        let sleep_ran = Arc::new(AtomicBool::new(false));
        let sleep_ran_cl = sleep_ran.clone();
        dispatch_client_power_action_request_with_executor(
            PowerActionRequestPayload {
                request_id: 5,
                action: PowerActionKind::Sleep,
            },
            true,
            &shared,
            Some(audit_sid),
            &ctrl_tx,
            &sh_rx,
            &fast_sem,
            || Ok(()),
            move |kind| {
                assert_eq!(kind, PowerActionKind::Sleep);
                sleep_ran_cl.store(true, Ordering::SeqCst);
                Ok(())
            },
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::PowerActionResult(res)) => {
                assert_eq!(res.request_id, 5);
                assert_eq!(res.action, PowerActionKind::Sleep);
                assert!(res.ok);
            }
            other => panic!("expected Sleep ok PowerActionResult, got {other:?}"),
        }
        let disc_sleep = tokio::time::timeout(std::time::Duration::from_secs(2), disc_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(disc_sleep.kind, HostDisconnectKind::HostPowerSleep);
        let dl = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        while !sleep_ran.load(Ordering::SeqCst) && tokio::time::Instant::now() < dl {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(sleep_ran.load(Ordering::SeqCst));

        // Wait for single-flight guard release before testing Restart
        while shared.power_action_in_progress.load(Ordering::Acquire)
            && tokio::time::Instant::now() < dl
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }

        // 6a. Restart OS failure reports OsFailed and NEVER disconnects clients
        dispatch_client_power_action_request_with_executor(
            PowerActionRequestPayload {
                request_id: 60,
                action: PowerActionKind::Restart,
            },
            true,
            &shared,
            Some(audit_sid),
            &ctrl_tx,
            &sh_rx,
            &fast_sem,
            || Ok(()),
            |_| Err("ACCESS_DENIED".into()),
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::PowerActionResult(res)) => {
                assert_eq!(res.request_id, 60);
                assert!(!res.ok);
                assert_eq!(
                    res.code,
                    Some(versyxdesk_core::desktop::native_proto::PowerActionErrorCode::OsFailed)
                );
            }
            other => panic!("expected Restart OS failure, got {other:?}"),
        }
        assert!(disc_rx.try_recv().is_err());

        let dl_r = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        while shared.power_action_in_progress.load(Ordering::Acquire)
            && tokio::time::Instant::now() < dl_r
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }

        // 6b. Restart succeeds FIRST, then emits ok=true and broadcasts HostShutdown (allow_reconnect=true)
        let restart_ran = Arc::new(AtomicBool::new(false));
        let restart_ran_cl = restart_ran.clone();
        dispatch_client_power_action_request_with_executor(
            PowerActionRequestPayload {
                request_id: 6,
                action: PowerActionKind::Restart,
            },
            true,
            &shared,
            Some(audit_sid),
            &ctrl_tx,
            &sh_rx,
            &fast_sem,
            || Ok(()),
            move |kind| {
                assert_eq!(kind, PowerActionKind::Restart);
                restart_ran_cl.store(true, Ordering::SeqCst);
                Ok(())
            },
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::PowerActionResult(res)) => {
                assert_eq!(res.request_id, 6);
                assert_eq!(res.action, PowerActionKind::Restart);
                assert!(res.ok);
                assert!(
                    restart_ran.load(Ordering::SeqCst),
                    "Restart executor must succeed before acknowledging ok=true"
                );
            }
            other => panic!("expected Restart ok PowerActionResult, got {other:?}"),
        }
        let disc_restart = tokio::time::timeout(std::time::Duration::from_secs(2), disc_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(disc_restart.kind, HostDisconnectKind::HostShutdown);

        // Verify only succeeded power actions (Lock, Sleep, Restart) were logged into the session audit trail.
        let audit_snap = shared.recent_audit_sessions_snapshot(5);
        assert_eq!(audit_snap.len(), 1);
        assert_eq!(audit_snap[0].power_actions, vec!["Lock", "Sleep", "Restart"]);
    }

    #[tokio::test]
    async fn m8_p4_shared_audit_persistence_dedup_coalesce_and_write_before_mutate_clear() {
        use super::SharedHostState;
        use crate::audit::{AUDIT_HISTORY_FILENAME, AuditLog, SessionAuditOutcome};
        use std::net::{IpAddr, Ipv4Addr};
        use std::sync::Arc;
        use std::sync::atomic::Ordering;

        let dir = std::env::temp_dir().join(format!(
            "versyxdesk-host-m8-p4-audit-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp audit dir");

        let mut fixture = SharedHostState::new_test_fixture();
        fixture.data_dir = dir.clone();
        fixture.persist_config = true;
        let shared = Arc::new(fixture);

        // 1. Session lifecycle persists atomically and reloads cleanly
        let sid = shared.record_audit_session_start("Admin-PC", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 15)));
        shared.record_audit_file_received(sid, "deploy.zip", 4096);
        shared
            .record_audit_session_end_and_flush(sid, 90, SessionAuditOutcome::Closed)
            .await;

        let audit_file = dir.join(AUDIT_HISTORY_FILENAME);
        assert!(audit_file.is_file(), "audit-history.json must be created on flush");
        let reloaded = AuditLog::load_from_dir(&dir);
        let snap = reloaded.snapshot_recent(5);
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].id, sid);
        assert_eq!(snap[0].outcome, SessionAuditOutcome::Closed);
        assert_eq!(snap[0].duration_secs, 90);
        assert_eq!(snap[0].files_received, vec!["deploy.zip"]);

        // 2. Redundant persist_audit_log_sync deterministically skips disk I/O when revision is unchanged
        std::fs::remove_file(&audit_file).expect("remove audit file to verify dedup skips write");
        shared.persist_audit_log_sync().expect("dedup persist");
        assert!(
            !audit_file.exists(),
            "unchanged revision must skip disk write completely"
        );

        // 3. Burst of throttled AuthRejected hits never overflows single-flight flag & flushes on shutdown
        let flood_ip = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 88));
        for i in 0..25 {
            shared.record_audit_auth_rejected(flood_ip, "Flooder", i >= 4);
        }
        shared.flush_audit_persist().await;
        let dl = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        while shared.audit_persist_in_flight.load(Ordering::Acquire)
            && tokio::time::Instant::now() < dl
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!shared.audit_persist_in_flight.load(Ordering::Acquire));
        let after_flood = AuditLog::load_from_dir(&dir).snapshot_recent(10);
        assert_eq!(after_flood[0].outcome, SessionAuditOutcome::AuthRejected);
        assert_eq!(after_flood[0].attempt_count, 25);
        assert!(after_flood[0].locked_out);

        // 4. Failed clear_audit_history (write-before-mutate) preserves existing history & live sessions
        let live_sid =
            shared.record_audit_session_start("Live-PC", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 16)));
        // Drain background single-flight persist spawned by `record_audit_session_start` before
        // replacing `audit_file` with a directory so the test never races with disk writes.
        shared.flush_audit_persist().await;
        let dl2 = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        while shared.audit_persist_in_flight.load(Ordering::Acquire)
            && tokio::time::Instant::now() < dl2
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!shared.audit_persist_in_flight.load(Ordering::Acquire));
        let _ = std::fs::remove_file(&audit_file);
        std::fs::create_dir(&audit_file).expect("replace audit file with directory");
        let clear_err = shared.clear_audit_history();
        assert!(clear_err.is_err(), "clearing onto a directory path must fail");
        let after_failed_clear = shared.recent_audit_sessions_snapshot(10);
        assert_eq!(
            after_failed_clear.len(),
            3,
            "failed clear_audit_history must leave all existing and live entries untouched"
        );
        assert!(after_failed_clear.iter().any(|e| e.id == live_sid && e.outcome == SessionAuditOutcome::Active));

        // 5. Once target path is normal again, clear removes completed history while keeping live session
        std::fs::remove_dir(&audit_file).unwrap();
        assert!(shared.clear_audit_history().expect("clear succeeds"));
        let after_clear = shared.recent_audit_sessions_snapshot(10);
        assert_eq!(after_clear.len(), 1);
        assert_eq!(after_clear[0].id, live_sid);
        assert_eq!(after_clear[0].outcome, SessionAuditOutcome::Active);
        assert_eq!(AuditLog::load_from_dir(&dir).snapshot_recent(10).len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn display_resize_policy_defaults_off_persists_and_enforces_legacy_and_policy_gates() {
        use super::{
            HostAgentConfig, SharedHostState, build_safe_relaunch_args,
            dispatch_client_display_mode_request, load_or_create_host_config,
            negotiate_client_display_mode, parse_cli_args_from,
        };
        use std::sync::Arc;
        use tokio::sync::{Semaphore, mpsc, watch};
        use versyxdesk_core::desktop::native_proto::{
            ClientAuthPayload, DisplayModeErrorCode, DisplayModeOp, DisplayModeRequestPayload,
            NativeMessage,
        };

        // 1. Default config has allow_display_resize = false; CLI toggles & safe relaunch args
        let legacy_cfg: HostAgentConfig = serde_json::from_str(
            r#"{"bind":"127.0.0.1","port":4685,"token":"VXD-DEMO-1111-2222-3333","fps":60}"#,
        )
        .expect("legacy host.json");
        assert!(!legacy_cfg.allow_display_resize);

        let cli_allow = parse_cli_args_from(["--allow-display-resize"]);
        assert!(cli_allow.allow_display_resize);
        assert!(!cli_allow.no_display_resize);
        assert!(
            !build_safe_relaunch_args(&cli_allow)
                .iter()
                .any(|a| a == "--allow-display-resize"),
            "policy flags must not override persisted host.json across relaunches"
        );

        let dir = std::env::temp_dir().join(format!(
            "versyxdesk-disp-policy-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = load_or_create_host_config(&dir, &parse_cli_args_from(Vec::<String>::new()))
            .expect("initial config");
        assert!(!cfg.allow_display_resize);
        let cfg_on = load_or_create_host_config(&dir, &cli_allow).expect("enable via cli");
        assert!(cfg_on.allow_display_resize);

        let mut fixture = SharedHostState::new_test_fixture();
        fixture.data_dir = dir.clone();
        fixture.persist_config = true;
        fixture.set_allow_display_resize(true);
        let saved: HostAgentConfig =
            serde_json::from_str(&std::fs::read_to_string(dir.join("host.json")).unwrap())
                .unwrap();
        assert!(saved.allow_display_resize);
        fixture.set_allow_display_resize(false);
        let saved2: HostAgentConfig =
            serde_json::from_str(&std::fs::read_to_string(dir.join("host.json")).unwrap())
                .unwrap();
        assert!(!saved2.allow_display_resize);
        let _ = std::fs::remove_dir_all(&dir);

        // 2. Capability negotiation gates legacy clients
        let legacy_auth: ClientAuthPayload = serde_json::from_value(serde_json::json!({
            "hmacSha256": vec![1u8; 32],
            "clientNonce": vec![2u8; 32],
            "clientName": "Legacy",
            "preferredQuality": 80
        }))
        .unwrap();
        assert!(!negotiate_client_display_mode(&legacy_auth, true));
        let modern_auth = ClientAuthPayload {
            display_mode_capable: true,
            ..legacy_auth
        };
        assert!(negotiate_client_display_mode(&modern_auth, true));
        assert!(!negotiate_client_display_mode(&modern_auth, false));

        // 3. PolicyDisabled enforced on ApplyMode when allow_display_resize == false;
        //    legacy clients receive zero replies.
        let shared = Arc::new(SharedHostState::new_test_fixture());
        let mut policy_rx = shared.display_mode_event_tx.subscribe();
        shared.set_allow_display_resize(true);
        let notice_on = policy_rx.try_recv().expect("live toggle on broadcasts notice");
        assert_eq!(notice_on.request_id, 0);
        assert_eq!(notice_on.resize_allowed, Some(true));
        shared.set_allow_display_resize(false);
        let notice_off = policy_rx.try_recv().expect("live toggle off broadcasts notice");
        assert_eq!(notice_off.resize_allowed, Some(false));

        let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(8);
        let (_sh_tx, sh_rx) = watch::channel(false);
        let sem = Arc::new(Semaphore::new(2));
        let fast_sem = Arc::new(Semaphore::new(4));

        dispatch_client_display_mode_request(
            DisplayModeRequestPayload {
                request_id: 10,
                op: DisplayModeOp::ApplyMode {
                    monitor_index: 0,
                    width: 1920,
                    height: 1080,
                    refresh_hz: Some(60),
                    dpi_scale_pct: None,
                    auto_restore_on_disconnect: true,
                },
            },
            false,
            &shared,
            &ctrl_tx,
            &sh_rx,
            &sem,
            &fast_sem,
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(ctrl_rx.try_recv().is_err(), "legacy client must receive zero 0x42 replies");

        dispatch_client_display_mode_request(
            DisplayModeRequestPayload {
                request_id: 11,
                op: DisplayModeOp::ApplyMode {
                    monitor_index: 0,
                    width: 1920,
                    height: 1080,
                    refresh_hz: Some(60),
                    dpi_scale_pct: None,
                    auto_restore_on_disconnect: true,
                },
            },
            true,
            &shared,
            &ctrl_tx,
            &sh_rx,
            &sem,
            &fast_sem,
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .expect("timeout")
            .expect("response")
        {
            NativeMessage::DisplayModeResponse(resp) => {
                assert_eq!(resp.request_id, 11);
                assert!(!resp.ok);
                assert_eq!(resp.code, Some(DisplayModeErrorCode::PolicyDisabled));
                assert_eq!(resp.resize_allowed, Some(false));
            }
            other => panic!("unexpected message: {other:?}"),
        }
    }

    #[tokio::test]
    async fn privacy_curtain_and_knock_policy_queue_and_dispatch_rules() {
        use super::{
            HostAgentConfig, PendingKnockEnqueueError, PendingKnockManager, SharedHostState,
            build_safe_relaunch_args, dispatch_client_privacy_curtain_request,
            negotiate_client_privacy_curtain, parse_cli_args_from, rejected_auth_result,
        };
        use std::net::{IpAddr, Ipv4Addr, SocketAddr};
        use std::sync::Arc;
        use std::time::Duration;
        use tokio::sync::{Semaphore, mpsc, watch};
        use versyxdesk_core::desktop::native_proto::{
            ClientAuthPayload, NativeMessage, PrivacyCurtainRequestPayload,
        };

        // 1. HostAgentConfig defaults off + CLI flags parsed & omitted from safe relaunch args
        let legacy_cfg: HostAgentConfig = serde_json::from_str(
            r#"{"bind":"127.0.0.1","port":4685,"token":"VXD-DEMO-1111-2222-3333","fps":60}"#,
        )
        .expect("legacy host.json");
        assert!(!legacy_cfg.allow_privacy_curtain);
        assert!(!legacy_cfg.require_approval_to_connect);

        let cli_on = parse_cli_args_from(["--allow-privacy-curtain", "--require-approval"]);
        assert!(cli_on.allow_privacy_curtain);
        assert!(cli_on.require_approval);
        let relaunch = build_safe_relaunch_args(&cli_on);
        assert!(!relaunch.iter().any(|a| a == "--allow-privacy-curtain"));
        assert!(!relaunch.iter().any(|a| a == "--require-approval"));

        let cli_off = parse_cli_args_from(["--no-privacy-curtain", "--no-require-approval"]);
        assert!(cli_off.no_privacy_curtain);
        assert!(cli_off.no_require_approval);

        // 2. rejected_auth_result leaks ZERO post-auth host metadata
        let rej = rejected_auth_result("Denied".into());
        assert!(!rej.ok);
        assert_eq!(rej.server_hmac, [0u8; 32]);
        assert!(rej.host_name.is_empty());
        assert!(rej.host_version.is_empty());
        assert!(rej.monitors.is_empty());
        assert_eq!((rej.width, rej.height), (0, 0));
        assert!(!rej.privacy_curtain_supported);

        // 3. PendingKnockManager enforces per-IP dedup, max queue cap (3), respond, cancel & deny_all
        let mut mgr = PendingKnockManager::default();
        let p1 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)), 40001);
        let p1b = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)), 40002);
        let p2 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2)), 40003);
        let p3 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 3)), 40004);
        let p4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 4)), 40005);

        let (id1, mut rx1) = mgr.enqueue(p1, "C1".into(), Duration::from_secs(30)).unwrap();
        assert_eq!(
            mgr.enqueue(p1b, "C1-dup".into(), Duration::from_secs(30)).unwrap_err(),
            PendingKnockEnqueueError::AlreadyPendingForIp
        );
        let (id2, mut rx2) = mgr.enqueue(p2, "C2".into(), Duration::from_secs(30)).unwrap();
        let (_id3, mut rx3) = mgr.enqueue(p3, "C3".into(), Duration::from_secs(30)).unwrap();
        assert_eq!(
            mgr.enqueue(p4, "C4".into(), Duration::from_secs(30)).unwrap_err(),
            PendingKnockEnqueueError::QueueFull
        );
        assert_eq!(mgr.snapshot().len(), 3);

        assert!(mgr.respond(id1, true));
        assert_eq!(rx1.try_recv(), Ok(true));
        assert!(!mgr.respond(id1, false));

        assert!(mgr.cancel(id2));
        assert!(rx2.try_recv().is_err());

        mgr.deny_all();
        assert_eq!(rx3.try_recv(), Ok(false));
        assert!(mgr.snapshot().is_empty());

        // 3b. Rotating the host access token immediately denies pending knocks from the revoked token
        let tok_shared = Arc::new(SharedHostState::new_test_fixture());
        let (_kid_rot, mut rx_rot) = tok_shared
            .pending_knocks
            .lock()
            .unwrap()
            .enqueue(p1, "OldTokenClient".into(), Duration::from_secs(30))
            .unwrap();
        let _ = tok_shared.rotate_access_token().expect("rotate token");
        assert_eq!(rx_rot.try_recv(), Ok(false));
        assert!(tok_shared.pending_knocks_snapshot().is_empty());

        // 4. Privacy curtain capability negotiation & dispatch_client_privacy_curtain_request
        let legacy_auth: ClientAuthPayload = serde_json::from_value(serde_json::json!({
            "hmacSha256": vec![1u8; 32],
            "clientNonce": vec![2u8; 32],
            "clientName": "Legacy",
            "preferredQuality": 80
        }))
        .unwrap();
        assert!(!negotiate_client_privacy_curtain(&legacy_auth, true));
        let modern_auth = ClientAuthPayload {
            privacy_curtain_capable: true,
            ..legacy_auth
        };
        assert!(negotiate_client_privacy_curtain(&modern_auth, true));
        assert!(!negotiate_client_privacy_curtain(&modern_auth, false));

        let shared = Arc::new(SharedHostState::new_test_fixture());
        let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(8);
        let (_sh_tx, sh_rx) = watch::channel(false);
        let curtain_sem = Arc::new(Semaphore::new(1));
        let fast_sem = Arc::new(Semaphore::new(4));

        // Legacy client gets zero 0x43 replies
        dispatch_client_privacy_curtain_request(
            PrivacyCurtainRequestPayload {
                enabled: true,
                lock_local_input: true,
            },
            false,
            &shared,
            &ctrl_tx,
            &sh_rx,
            &curtain_sem,
            &fast_sem,
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert!(ctrl_rx.try_recv().is_err());

        // Capable client when allow_privacy_curtain == false receives policy rejection status
        dispatch_client_privacy_curtain_request(
            PrivacyCurtainRequestPayload {
                enabled: true,
                lock_local_input: true,
            },
            true,
            &shared,
            &ctrl_tx,
            &sh_rx,
            &curtain_sem,
            &fast_sem,
        );
        match tokio::time::timeout(Duration::from_secs(2), ctrl_rx.recv())
            .await
            .expect("timeout")
            .expect("status")
        {
            NativeMessage::PrivacyCurtainStatus(st) => {
                assert!(!st.allowed);
                assert!(!st.active);
                assert!(!st.local_input_locked);
                assert!(st.error.as_deref().unwrap_or("").contains("disabled"));
            }
            other => panic!("unexpected message: {other:?}"),
        }
    }

    #[test]
    fn knock_cooldown_and_auth_rate_limiter_hard_cap_bound_dos_floods() {
        use super::{
            AuthRateLimiter, MAX_AUTH_LIMITER_ENTRIES, PendingKnockEnqueueError,
            PendingKnockManager,
        };
        use std::net::{IpAddr, Ipv4Addr, SocketAddr};
        use std::time::Duration;

        // 1. Knock deny triggers a 20s per-IP cooldown
        let mut knocks = PendingKnockManager::default();
        let ip_denied = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 70)), 41001);
        let (kid, mut rx) = knocks
            .enqueue(ip_denied, "DeniedClient".into(), Duration::from_secs(30))
            .expect("enqueue");
        assert!(knocks.respond(kid, false));
        assert_eq!(rx.try_recv(), Ok(false));
        assert!(
            matches!(
                knocks.enqueue(ip_denied, "SpamRetry".into(), Duration::from_secs(30)),
                Err(PendingKnockEnqueueError::Cooldown(rem)) if !rem.is_zero()
            ),
            "denied IP must enter knock cooldown immediately"
        );

        // 2. Three rapid knock cancels from one IP also trigger cooldown (prevents tray-flash spam)
        let ip_canceler = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 71)), 41002);
        for i in 0..3 {
            let (id, _rx) = knocks
                .enqueue(ip_canceler, format!("Cancel-{i}"), Duration::from_secs(30))
                .expect("enqueue cancelable knock");
            assert!(knocks.cancel(id));
            knocks.record_cancel_or_timeout(ip_canceler.ip());
        }
        assert!(
            matches!(
                knocks.enqueue(ip_canceler, "Cancel-3".into(), Duration::from_secs(30)),
                Err(PendingKnockEnqueueError::Cooldown(_))
            ),
            "3 rapid knock cancels must activate per-IP cooldown"
        );

        // 3. AuthRateLimiter stays hard-capped at MAX_AUTH_LIMITER_ENTRIES under spoofed-IP floods
        let mut limiter = AuthRateLimiter::default();
        for i in 0..(MAX_AUTH_LIMITER_ENTRIES + 200) {
            let ip = IpAddr::V4(Ipv4Addr::new(
                192,
                0,
                ((i >> 8) & 0xFF) as u8,
                (i & 0xFF) as u8,
            ));
            let _ = limiter.record_failure(ip);
        }
        assert!(
            limiter.entries.len() <= MAX_AUTH_LIMITER_ENTRIES,
            "AuthRateLimiter must remain bounded to {MAX_AUTH_LIMITER_ENTRIES} (got {})",
            limiter.entries.len()
        );
    }

    #[test]
    fn m10_p1_host_config_seals_token_with_dpapi_and_roundtrips() {
        use versyxdesk_core::store::vault::{DPAPI_PREFIX, dpapi_supported};

        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-host-m10-dpapi-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let cli = parse_cli_args_from(["--token", "VXD-DEMO-DPAP-TEST-1234"]);
        let cfg = super::load_or_create_host_config(&tmp_dir, &cli).expect("create host config");
        assert_eq!(cfg.token, "VXD-DEMO-DPAP-TEST-1234");

        let raw = std::fs::read_to_string(tmp_dir.join("host.json")).expect("read host.json");
        if dpapi_supported() {
            assert!(
                !raw.contains("VXD-DEMO-DPAP-TEST-1234"),
                "host.json on disk must not contain plaintext access token"
            );
            assert!(
                raw.contains(DPAPI_PREFIX),
                "host.json on disk must carry DPAPI sealed envelope"
            );
        }

        // Reloading without --token must unseal back to the exact original access token
        let cli_reload = parse_cli_args_from(std::iter::empty::<&str>());
        let reloaded =
            super::load_or_create_host_config(&tmp_dir, &cli_reload).expect("reload host");
        assert_eq!(reloaded.token, "VXD-DEMO-DPAP-TEST-1234");

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[tokio::test]
    async fn m10_p2_multi_token_auth_dpapi_expiry_max_uses_and_targeted_revocation() {
        use super::{
            DisconnectSignal, DisconnectTarget, HostDisconnectKind, OWNER_TOKEN_ID,
            SharedHostState, TokenAuthError, disconnect_notice_for_kind,
        };
        use std::net::{IpAddr, Ipv4Addr, SocketAddr};
        use std::time::Duration;
        use versyxdesk_core::desktop::native_proto::{
            TokenPermissions, TokenRole, compute_client_auth_hmac,
        };
        use versyxdesk_core::store::vault::{DPAPI_PREFIX, dpapi_supported};

        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-host-m10-p2-tokens-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let mut shared = SharedHostState::new_test_fixture();
        shared.data_dir = tmp_dir.clone();
        shared.persist_config = true;
        let mut disc_rx = shared.disconnect_tx.subscribe();

        // 1. Create View-Only & Single-Use Support Guest tokens
        let (view_tok, view_uri) = shared
            .create_scoped_token(
                "Alice View".into(),
                TokenRole::ViewOnly,
                TokenPermissions::view_only(),
                Some(60),
                None,
            )
            .expect("create view-only token");
        assert!(view_uri.starts_with("versyxdesk://pair?"));
        assert!(view_uri.contains(&view_tok.token));

        let (guest_tok, _) = shared
            .create_scoped_token(
                "Bob One-Shot".into(),
                TokenRole::SupportGuest,
                TokenPermissions::support_guest(),
                Some(30),
                Some(1),
            )
            .expect("create single-use guest token");

        // 2. Verify host.json DPAPI-seals scoped token secrets and reloads cleanly
        let raw_disk = std::fs::read_to_string(tmp_dir.join("host.json")).unwrap();
        if dpapi_supported() {
            assert!(!raw_disk.contains(&view_tok.token));
            assert!(!raw_disk.contains(&guest_tok.token));
            assert!(raw_disk.contains(DPAPI_PREFIX));
        }
        let reloaded = super::load_or_create_host_config(
            &tmp_dir,
            &parse_cli_args_from(std::iter::empty::<&str>()),
        )
        .expect("reload scoped tokens");
        assert_eq!(reloaded.scoped_tokens.len(), 2);
        assert!(reloaded.scoped_tokens.iter().any(|t| t.token == view_tok.token));
        assert!(reloaded.scoped_tokens.iter().any(|t| t.token == guest_tok.token));

        // 3. Constant-time multi-token HMAC matching: Owner, ViewOnly, SupportGuest, invalid
        let s_nonce = [0x11u8; 32];
        let c_nonce = [0x22u8; 32];
        let owner_hmac = compute_client_auth_hmac(
            &shared.current_token(),
            &shared.cert_sha256,
            &s_nonce,
            &c_nonce,
        );
        let owner_match = shared
            .authenticate_client_token(&s_nonce, &c_nonce, &owner_hmac)
            .expect("owner auth");
        assert_eq!(owner_match.scope.token_id, OWNER_TOKEN_ID);
        assert_eq!(owner_match.scope.token_role, TokenRole::Owner);
        assert!(owner_match.scope.permissions.allow_input);

        let view_hmac = compute_client_auth_hmac(
            &view_tok.token,
            &shared.cert_sha256,
            &s_nonce,
            &c_nonce,
        );
        let view_match = shared
            .authenticate_client_token(&s_nonce, &c_nonce, &view_hmac)
            .expect("view-only auth");
        assert_eq!(view_match.scope.token_id, view_tok.id);
        assert_eq!(view_match.scope.token_role, TokenRole::ViewOnly);
        assert!(!view_match.scope.permissions.allow_input);
        assert!(!view_match.scope.permissions.allow_clipboard);
        assert!(!view_match.scope.permissions.allow_files);

        let bad_hmac =
            compute_client_auth_hmac("VXD-WRONG-TOKEN-0000", &shared.cert_sha256, &s_nonce, &c_nonce);
        assert_eq!(
            shared
                .authenticate_client_token(&s_nonce, &c_nonce, &bad_hmac)
                .unwrap_err(),
            TokenAuthError::InvalidToken
        );

        // 4. Single-use token consumes cleanly on 1st use and rejects 2nd use with MaxUsesReached
        let guest_hmac = compute_client_auth_hmac(
            &guest_tok.token,
            &shared.cert_sha256,
            &s_nonce,
            &c_nonce,
        );
        let guest_match = shared
            .authenticate_client_token(&s_nonce, &c_nonce, &guest_hmac)
            .expect("first single-use auth");
        assert!(guest_match.scope.permissions.require_approval);
        shared
            .consume_token_use_if_valid(&guest_tok.id, guest_match.owner_epoch)
            .expect("consume 1st use");
        assert!(
            shared
                .consume_token_use_if_valid(&guest_tok.id, guest_match.owner_epoch)
                .is_err()
        );
        assert_eq!(
            shared
                .authenticate_client_token(&s_nonce, &c_nonce, &guest_hmac)
                .unwrap_err(),
            TokenAuthError::MaxUsesReached
        );

        // 5. Expired token rejects cleanly with Expired
        {
            let past = (chrono::Utc::now() - chrono::Duration::seconds(5))
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            let mut live = shared.scoped_tokens.write().unwrap();
            if let Some(t) = live.iter_mut().find(|t| t.id == guest_tok.id) {
                t.use_count = 0;
                t.expires_at = Some(past);
            }
        }
        assert_eq!(
            shared
                .authenticate_client_token(&s_nonce, &c_nonce, &guest_hmac)
                .unwrap_err(),
            TokenAuthError::Expired
        );

        // 6. Targeted revocation denies ONLY that token's knock & emits targeted TokenRevoked signal
        let owner_peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)), 50001);
        let view_peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 11)), 50002);
        let (_k_owner, mut rx_owner) = shared
            .pending_knocks
            .lock()
            .unwrap()
            .enqueue_with_token(
                owner_peer,
                "OwnerPC".into(),
                OWNER_TOKEN_ID.into(),
                None,
                TokenRole::Owner,
                Duration::from_secs(30),
            )
            .unwrap();
        let (_k_view, mut rx_view) = shared
            .pending_knocks
            .lock()
            .unwrap()
            .enqueue_with_token(
                view_peer,
                "AlicePC".into(),
                view_tok.id.clone(),
                Some("Alice View".into()),
                TokenRole::ViewOnly,
                Duration::from_secs(30),
            )
            .unwrap();

        assert!(shared.revoke_scoped_token(&view_tok.id).unwrap());
        assert_eq!(rx_view.try_recv(), Ok(false), "revoked token knock must be denied");
        assert!(rx_owner.try_recv().is_err(), "owner knock must remain pending");
        let sig = disc_rx.try_recv().expect("disconnect signal emitted");
        assert_eq!(
            sig,
            DisconnectSignal {
                target: DisconnectTarget::TokenId(view_tok.id.clone()),
                kind: HostDisconnectKind::TokenRevoked,
            }
        );
        assert!(!sig.matches(1, OWNER_TOKEN_ID));
        assert!(sig.matches(2, &view_tok.id));

        // 7. Rotating primary Owner token disconnects ONLY Owner sessions & denies Owner knocks
        let _ = shared.regenerate_token().expect("rotate owner token");
        assert_eq!(rx_owner.try_recv(), Ok(false));
        let rot_sig = disc_rx.try_recv().expect("owner rotate disconnect signal");
        assert!(rot_sig.matches(1, OWNER_TOKEN_ID));
        assert!(!rot_sig.matches(2, &guest_tok.id));

        // 8. Disconnect notices for TokenRevoked & TokenExpired disable auto-reconnect
        let rev_notice = disconnect_notice_for_kind(HostDisconnectKind::TokenRevoked);
        assert!(!rev_notice.allow_reconnect);
        let exp_notice = disconnect_notice_for_kind(HostDisconnectKind::TokenExpired);
        assert!(!exp_notice.allow_reconnect);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[tokio::test]
    async fn m10_p2_scoped_audio_and_display_enforcement_blocks_disallowed_tokens() {
        use super::{
            AudioListenerGuard, SharedHostState, dispatch_client_display_mode_request_scoped,
            run_client_audio_task_scoped,
        };
        use std::sync::Arc;
        use std::sync::atomic::Ordering;
        use tokio::sync::{Notify, mpsc, watch};
        use versyxdesk_core::desktop::native_proto::{
            DisplayModeErrorCode, DisplayModeOp, DisplayModeRequestPayload, NativeAudioFrame,
            NativeMessage,
        };

        let shared = Arc::new(SharedHostState::new_test_fixture());
        shared.allow_audio.store(true, Ordering::SeqCst);
        shared.allow_display_resize.store(true, Ordering::SeqCst);

        // 1. Scoped audio = false: emits allowed=false AudioStatus & never forwards audio frames
        let (ctrl_tx, mut ctrl_rx) = mpsc::channel(8);
        let (audio_out_tx, mut audio_out_rx) = mpsc::channel(8);
        let (sh_tx, sh_rx) = watch::channel(false);
        let guard = Arc::new(AudioListenerGuard::new(
            shared.audio_listeners.clone(),
            shared.audio_wake.clone(),
        ));
        let notify = Arc::new(Notify::new());
        let task = tokio::spawn(run_client_audio_task_scoped(
            ctrl_tx.clone(),
            audio_out_tx,
            shared.allow_audio.clone(),
            false,
            guard.clone(),
            notify,
            sh_rx.clone(),
            shared.audio_tx.subscribe(),
            shared.audio_status_tx.subscribe(),
        ));

        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::AudioStatus(st)) => {
                assert!(!st.allowed);
                assert!(!st.active);
            }
            other => panic!("expected scoped-blocked AudioStatus, got {other:?}"),
        }
        let _ = shared.audio_tx.send(Arc::new(NativeAudioFrame {
            seq: 1,
            timestamp_ms: 10,
            sample_rate: 48_000,
            channels: 2,
            codec: versyxdesk_core::desktop::native_proto::AudioCodec::Opus,
            payload: vec![1, 2, 3, 4],
        }));
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        assert!(
            audio_out_rx.try_recv().is_err(),
            "audio frames must never leak to tokens with allow_audio=false"
        );

        // 2. Scoped display resize = false: rejects ApplyMode with PolicyDisabled even when host allows resize
        let disp_sem = Arc::new(tokio::sync::Semaphore::new(2));
        let fast_sem = Arc::new(tokio::sync::Semaphore::new(4));
        dispatch_client_display_mode_request_scoped(
            DisplayModeRequestPayload {
                request_id: 77,
                op: DisplayModeOp::ApplyMode {
                    monitor_index: 0,
                    width: 1920,
                    height: 1080,
                    refresh_hz: Some(60),
                    dpi_scale_pct: None,
                    auto_restore_on_disconnect: true,
                },
            },
            true,
            false,
            &shared,
            &ctrl_tx,
            &sh_rx,
            &disp_sem,
            &fast_sem,
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::DisplayModeResponse(resp)) => {
                assert_eq!(resp.request_id, 77);
                assert!(!resp.ok);
                assert_eq!(resp.code, Some(DisplayModeErrorCode::PolicyDisabled));
                assert_eq!(resp.resize_allowed, Some(false));
            }
            other => panic!("expected scoped PolicyDisabled DisplayModeResponse, got {other:?}"),
        }

        // 2b. Scoped display resize = false ALSO rejects RestoreOriginal so guests cannot tamper with owner display
        dispatch_client_display_mode_request_scoped(
            DisplayModeRequestPayload {
                request_id: 78,
                op: DisplayModeOp::RestoreOriginal { monitor_index: 0 },
            },
            true,
            false,
            &shared,
            &ctrl_tx,
            &sh_rx,
            &disp_sem,
            &fast_sem,
        );
        match tokio::time::timeout(std::time::Duration::from_secs(2), ctrl_rx.recv())
            .await
            .unwrap()
        {
            Some(NativeMessage::DisplayModeResponse(resp)) => {
                assert_eq!(resp.request_id, 78);
                assert!(!resp.ok);
                assert_eq!(resp.code, Some(DisplayModeErrorCode::PolicyDisabled));
                assert_eq!(resp.resize_allowed, Some(false));
            }
            other => panic!("expected scoped PolicyDisabled on RestoreOriginal, got {other:?}"),
        }

        let _ = sh_tx.send(true);
        let _ = task.await;
    }

    #[test]
    fn multi_monitor_video_capability_gating_and_secondary_active_guard_raii() {
        use super::{SecondaryVideoActiveGuard, negotiate_client_multi_monitor_video, rejected_auth_result};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU32, Ordering};
        use versyxdesk_core::desktop::native_proto::ClientAuthPayload;

        // Legacy <= v0.1.25 client omits `multiMonitorVideoCapable` -> stays strictly on Tiles
        let legacy_auth: ClientAuthPayload = serde_json::from_value(serde_json::json!({
            "hmacSha256": vec![1u8; 32],
            "clientNonce": vec![2u8; 32],
            "clientName": "VersyxDesk-0.1.25",
            "preferredQuality": 82,
            "multiMonitorCapable": true,
            "videoH264Capable": true
        }))
        .unwrap();
        assert!(!legacy_auth.multi_monitor_video_capable);
        assert!(!negotiate_client_multi_monitor_video(&legacy_auth, true));

        // Modern v0.1.26+ client negotiates multi-monitor video iff host supports it
        let modern_auth = ClientAuthPayload {
            multi_monitor_video_capable: true,
            ..legacy_auth
        };
        assert!(negotiate_client_multi_monitor_video(&modern_auth, true));
        assert!(!negotiate_client_multi_monitor_video(&modern_auth, false));

        // Rejected auth leaks zero multi-monitor video capability
        assert!(!rejected_auth_result("denied".into()).multi_monitor_video_supported);

        // RAII guard stays idempotent across duplicate set_active calls and decrements on drop
        let counter = Arc::new(AtomicU32::new(0));
        {
            let mut g1 = SecondaryVideoActiveGuard::new(counter.clone());
            let mut g2 = SecondaryVideoActiveGuard::new(counter.clone());
            g1.set_active(true);
            g1.set_active(true);
            assert_eq!(counter.load(Ordering::Acquire), 1);
            g2.set_active(true);
            assert_eq!(counter.load(Ordering::Acquire), 2);
            g1.set_active(false);
            g1.set_active(false);
            assert_eq!(counter.load(Ordering::Acquire), 1);
        }
        assert_eq!(counter.load(Ordering::Acquire), 0);

        // Timestamped writer_flush_ms decays cleanly to 0 after 500ms idle so ABR never falsely backs off
        let sample = super::pack_writer_flush_sample(1_000, 150);
        assert_eq!(super::unpack_fresh_writer_flush_ms(sample, 1_000), 150);
        assert_eq!(super::unpack_fresh_writer_flush_ms(sample, 1_500), 150);
        assert_eq!(super::unpack_fresh_writer_flush_ms(sample, 1_501), 0);
        assert_eq!(super::unpack_fresh_writer_flush_ms(0, 1_200), 0);
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn live_end_to_end_multi_monitor_video_decode_primary_swap_and_slot_cap() {
        use crate::video_encode::MfVideoEncoder;
        use std::time::Duration;
        use tokio::net::TcpListener;
        use tokio_rustls::TlsAcceptor;
        use versyxdesk_core::desktop::direct_native::{DirectNativeEvent, connect_direct_native};
        use versyxdesk_core::desktop::native_proto::{
            ActiveVideoCodec, AuthResultPayload, MonitorsChangedPayload, NATIVE_PROTOCOL_VERSION,
            NativeMessage, NativeVideoFrame, ServerHelloPayload, VideoCodecStatusPayload,
            build_server_tls_config, cert_sha256_bytes, compute_server_auth_hmac,
            load_or_generate_host_cert, read_native_message, verify_client_auth_hmac,
            write_native_message,
        };
        use versyxdesk_core::desktop::video_codec::{
            VideoEncoderCandidate, probe_client_video_capabilities, probe_host_video_capabilities,
        };
        use versyxdesk_core::types::{HostConfig, HostProtocol, MonitorInfo};

        let host_caps = probe_host_video_capabilities();
        let client_caps = probe_client_video_capabilities();
        if !host_caps.h264_supported() || !client_caps.h264_decoder {
            return;
        }
        let candidate = if host_caps.h264_sw {
            VideoEncoderCandidate::H264Sw
        } else {
            VideoEncoderCandidate::H264Hw
        };

        let w = 160u32;
        let h = 120u32;
        let stride = (w as usize) * 4;
        let make_solid_h264_units = |b: u8, g: u8, r: u8| -> Vec<(Vec<u8>, bool)> {
            let mut bgra = vec![0u8; stride * (h as usize)];
            for px in bgra.as_chunks_mut::<4>().0 {
                px[0] = b;
                px[1] = g;
                px[2] = r;
                px[3] = 0xFF;
            }
            let mut enc = MfVideoEncoder::new(candidate, w, h, 30, 3_000)
                .or_else(|_| MfVideoEncoder::new(VideoEncoderCandidate::H264Hw, w, h, 30, 3_000))
                .expect("init H.264 encoder for multi-monitor video test");
            let mut out = Vec::new();
            for i in 0..10 {
                let units = enc
                    .encode_bgra(&bgra, stride, w, h, i == 0)
                    .expect("encode H.264 test frame");
                for u in units {
                    out.push((u.data, u.is_keyframe));
                }
            }
            assert!(!out.is_empty(), "encoder must emit at least one H.264 unit");
            out
        };

        // Monitor 0 = Teal (#20B0D0), Monitor 1 = Amber (#E09020)
        let teal_units = make_solid_h264_units(0xD0, 0xB0, 0x20);
        let amber_units = make_solid_h264_units(0x20, 0x90, 0xE0);

        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-host-p2-e2e-mm-video-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let (cert_der, key_der, _) = load_or_generate_host_cert(&tmp_dir).unwrap();
        let cert_sha = cert_sha256_bytes(&cert_der);
        let acceptor = TlsAcceptor::from(build_server_tls_config(cert_der, key_der).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let token = "VXD-DEMO-E2E-MM-VIDEO".to_string();
        let token_srv = token.clone();

        let mons: Vec<MonitorInfo> = (0..5)
            .map(|i| MonitorInfo {
                index: i,
                name: format!("Display {}", i + 1),
                width: w,
                height: h,
                x: (i * w) as i32,
                y: 0,
                primary: i == 0,
                hdr: false,
            })
            .collect();
        let mons_srv = mons.clone();

        let server_task = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut tls = acceptor.accept(stream).await.unwrap();
            let nonce = [0x5Au8; 32];
            write_native_message(
                &mut tls,
                &NativeMessage::ServerHello(ServerHelloPayload {
                    version: NATIVE_PROTOCOL_VERSION,
                    host_name: String::new(),
                    nonce,
                    monitors: Vec::new(),
                    active_monitor: 0,
                    width: 0,
                    height: 0,
                }),
            )
            .await
            .unwrap();
            let client_auth = match read_native_message(&mut tls).await.unwrap() {
                NativeMessage::ClientAuth(a) => a,
                other => panic!("expected ClientAuth, got {other:?}"),
            };
            assert!(verify_client_auth_hmac(
                &token_srv,
                &cert_sha,
                &nonce,
                &client_auth.client_nonce,
                &client_auth.hmac_sha256,
            ));
            assert!(client_auth.multi_monitor_video_capable);
            let server_hmac = compute_server_auth_hmac(
                &token_srv,
                &cert_sha,
                &nonce,
                &client_auth.client_nonce,
            );
            write_native_message(
                &mut tls,
                &NativeMessage::AuthResult(AuthResultPayload {
                    ok: true,
                    message: "OK".into(),
                    server_hmac,
                    host_name: "Demo-Host".into(),
                    host_version: env!("CARGO_PKG_VERSION").into(),
                    monitors: mons_srv.clone(),
                    active_monitor: 0,
                    width: w,
                    height: h,
                    multi_monitor_supported: true,
                    video_h264_supported: true,
                    video_hevc_supported: false,
                    multi_monitor_video_supported: true,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
            write_native_message(
                &mut tls,
                &NativeMessage::VideoCodecStatus(VideoCodecStatusPayload {
                    active_codec: ActiveVideoCodec::H264,
                    hardware_accelerated: true,
                    encoder_name: Some("E2E H.264".into()),
                    target_bitrate_kbps: 3_000,
                    lossless_text_refinement: true,
                    h264_supported: true,
                    hevc_supported: false,
                    hdr_active: false,
                    hdr_tone_map: Default::default(),
                    zero_copy_gpu: true,
                    active_video_monitors: 2,
                    message: None,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();

            // Wait for SubscribeMonitors([0, 1]) from client
            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            while tokio::time::Instant::now() < deadline {
                match read_native_message(&mut tls).await.unwrap() {
                    NativeMessage::SubscribeMonitors(sub) if sub.monitors == vec![0, 1] => break,
                    _ => {}
                }
            }

            let mut seq = 1u64;
            // Phase A: Stream Teal on primary (mon 0) & Amber on subscribed secondary (mon 1)
            for (data, is_kf) in &teal_units {
                write_native_message(
                    &mut tls,
                    &NativeMessage::VideoFrame(NativeVideoFrame {
                        seq,
                        monitor_index: 0,
                        width: w,
                        height: h,
                        codec: ActiveVideoCodec::H264,
                        is_keyframe: *is_kf,
                        bitrate_kbps: 3_000,
                        data: data.clone(),
                    }),
                )
                .await
                .unwrap();
                seq += 1;
            }
            for (data, is_kf) in &amber_units {
                write_native_message(
                    &mut tls,
                    &NativeMessage::VideoFrame(NativeVideoFrame {
                        seq,
                        monitor_index: 1,
                        width: w,
                        height: h,
                        codec: ActiveVideoCodec::H264,
                        is_keyframe: *is_kf,
                        bitrate_kbps: 3_000,
                        data: data.clone(),
                    }),
                )
                .await
                .unwrap();
                seq += 1;
            }

            // Phase B: Swap primary 0 <-> 1 (`MonitorsChanged { active_monitor: 1 }`), then stream
            // fresh Amber on new primary (mon 1) and fresh Teal on new secondary (mon 0)!
            write_native_message(
                &mut tls,
                &NativeMessage::MonitorsChanged(MonitorsChangedPayload {
                    monitors: mons_srv,
                    active_monitor: 1,
                    width: w,
                    height: h,
                }),
            )
            .await
            .unwrap();

            for (data, is_kf) in &amber_units {
                write_native_message(
                    &mut tls,
                    &NativeMessage::VideoFrame(NativeVideoFrame {
                        seq,
                        monitor_index: 1,
                        width: w,
                        height: h,
                        codec: ActiveVideoCodec::H264,
                        is_keyframe: *is_kf,
                        bitrate_kbps: 3_000,
                        data: data.clone(),
                    }),
                )
                .await
                .unwrap();
                seq += 1;
            }
            for (data, is_kf) in &teal_units {
                write_native_message(
                    &mut tls,
                    &NativeMessage::VideoFrame(NativeVideoFrame {
                        seq,
                        monitor_index: 0,
                        width: w,
                        height: h,
                        codec: ActiveVideoCodec::H264,
                        is_keyframe: *is_kf,
                        bitrate_kbps: 3_000,
                        data: data.clone(),
                    }),
                )
                .await
                .unwrap();
                seq += 1;
            }

            // Phase C: Wait for 4 non-primary SubscribeMonitors([0, 2, 3, 4]) while primary is 1;
            // stream on mon 0, 2, 3, 4 + primary mon 1 and verify mon 1 is never starved and mon 4 is dropped.
            let deadline2 = tokio::time::Instant::now() + Duration::from_secs(3);
            while tokio::time::Instant::now() < deadline2 {
                match read_native_message(&mut tls).await.unwrap() {
                    NativeMessage::SubscribeMonitors(sub)
                        if sub.monitors == vec![0, 2, 3, 4] =>
                    {
                        break;
                    }
                    _ => {}
                }
            }
            for mon in [0u32, 2, 3, 4, 1] {
                let src = if mon == 1 { &amber_units } else { &teal_units };
                for (data, is_kf) in src {
                    write_native_message(
                        &mut tls,
                        &NativeMessage::VideoFrame(NativeVideoFrame {
                            seq,
                            monitor_index: mon,
                            width: w,
                            height: h,
                            codec: ActiveVideoCodec::H264,
                            is_keyframe: *is_kf,
                            bitrate_kbps: 3_000,
                            data: data.clone(),
                        }),
                    )
                    .await
                    .unwrap();
                    seq += 1;
                }
            }

            tokio::time::sleep(Duration::from_millis(250)).await;
        });

        let host = HostConfig {
            id: "e2e-mm-video".into(),
            name: "Demo".into(),
            description: None,
            protocol: HostProtocol::Native,
            hostname: "127.0.0.1".into(),
            port,
            username: None,
            password: Some(token),
            domain: None,
            security: None,
            ignore_cert: Some(true),
            pinned_cert_sha256: None,
            width: Some(w),
            height: Some(h),
            dpi: None,
            resize_method: None,
            monitor_preset: None,
            enable_wallpaper: None,
            enable_font_smoothing: None,
            enable_desktop_composition: None,
            enable_audio: Some(false),
            color_depth: None,
            saved_regions: None,
            guardrails: None,
            key_deck: None,
            tags: None,
            mac_address: None,
            wol_broadcast: None,
            ssh_tunnel: None,
            transport_mode: None,
            rdp_monitor_layout: None,
            rdp_drive_redirection: None,
            rdp_shared_dir: None,
            rdp_drive_read_only: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let (handle, mut ev_rx) = connect_direct_native(host);

        let center_rgb = |rgba: &[u8]| -> (u8, u8, u8) {
            let off = ((h as usize / 2) * (w as usize) + (w as usize / 2)) * 4;
            (rgba[off], rgba[off + 1], rgba[off + 2])
        };

        let mut saw_phase_a_primary_teal = false;
        let mut saw_phase_a_sec1_amber = false;
        let mut saw_swap = false;
        let mut saw_phase_b_primary_amber = false;
        let mut saw_phase_b_sec0_teal = false;
        let mut sent_phase_c_sub = false;
        let mut saw_phase_c_primary_after_4_non_primary = false;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        while tokio::time::Instant::now() < deadline && !saw_phase_c_primary_after_4_non_primary {
            let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(500), ev_rx.recv()).await
            else {
                break;
            };
            match ev {
                DirectNativeEvent::Ready { .. } => {
                    handle.subscribe_monitors(vec![0, 1]);
                }
                DirectNativeEvent::MonitorsChanged { active_monitor, .. } => {
                    assert_eq!(active_monitor, 1);
                    saw_swap = true;
                }
                DirectNativeEvent::Frame(frame) => {
                    let (r, g, b) = center_rgb(&frame.data);
                    if !saw_swap {
                        if r.abs_diff(0x20) <= 22 && g.abs_diff(0xB0) <= 22 && b.abs_diff(0xD0) <= 22
                        {
                            saw_phase_a_primary_teal = true;
                        }
                    } else if !sent_phase_c_sub {
                        if r.abs_diff(0xE0) <= 22 && g.abs_diff(0x90) <= 22 && b.abs_diff(0x20) <= 22
                        {
                            saw_phase_b_primary_amber = true;
                            if saw_phase_b_sec0_teal {
                                sent_phase_c_sub = true;
                                handle.subscribe_monitors(vec![0, 2, 3, 4]);
                            }
                        }
                    } else if r.abs_diff(0xE0) <= 22
                        && g.abs_diff(0x90) <= 22
                        && b.abs_diff(0x20) <= 22
                    {
                        saw_phase_c_primary_after_4_non_primary = true;
                    }
                }
                DirectNativeEvent::MonitorFrame {
                    monitor_index,
                    frame,
                } => {
                    assert_ne!(
                        monitor_index, 4,
                        "4th non-primary monitor must be capped by MAX_SECONDARY_MONITORS (3)"
                    );
                    let (r, g, b) = center_rgb(&frame.data);
                    if !saw_swap && monitor_index == 1 {
                        if r.abs_diff(0xE0) <= 22 && g.abs_diff(0x90) <= 22 && b.abs_diff(0x20) <= 22
                        {
                            saw_phase_a_sec1_amber = true;
                        }
                    } else if saw_swap
                        && monitor_index == 0
                        && r.abs_diff(0x20) <= 22
                        && g.abs_diff(0xB0) <= 22
                        && b.abs_diff(0xD0) <= 22
                    {
                        saw_phase_b_sec0_teal = true;
                        if saw_phase_b_primary_amber && !sent_phase_c_sub {
                            sent_phase_c_sub = true;
                            handle.subscribe_monitors(vec![0, 2, 3, 4]);
                        }
                    }
                }
                _ => {}
            }
        }

        assert!(saw_phase_a_primary_teal, "Phase A primary monitor 0 should decode Teal");
        assert!(saw_phase_a_sec1_amber, "Phase A secondary monitor 1 should decode Amber");
        assert!(saw_swap, "expected MonitorsChanged primary swap 0 -> 1");
        assert!(saw_phase_b_primary_amber, "Phase B swapped primary monitor 1 should decode Amber");
        assert!(saw_phase_b_sec0_teal, "Phase B swapped secondary monitor 0 should decode Teal without stale DPB");
        assert!(
            saw_phase_c_primary_after_4_non_primary,
            "Phase C primary monitor 1 must never be starved by 4 non-primary subscriptions"
        );

        handle.close();
        let _ = server_task.await;
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn phase3_relative_mouse_negotiation_and_rejected_auth_isolation() {
        use super::{negotiate_client_relative_mouse, rejected_auth_result};
        use versyxdesk_core::desktop::native_proto::ClientAuthPayload;

        let mut legacy_auth = ClientAuthPayload::default();
        assert!(!negotiate_client_relative_mouse(&legacy_auth, true));
        legacy_auth.relative_mouse_capable = true;
        assert!(negotiate_client_relative_mouse(&legacy_auth, true));
        assert!(!negotiate_client_relative_mouse(&legacy_auth, false));

        let rej = rejected_auth_result("denied".into());
        assert!(!rej.ok);
        assert!(!rej.relative_mouse_supported);
        assert!(!rej.pen_input_supported);
        assert!(!rej.precision_gesture_supported);
    }

    #[test]
    fn phase4_pen_and_pinch_negotiation_and_legacy_isolation() {
        use super::{negotiate_client_pen_input, negotiate_client_precision_gesture};
        use versyxdesk_core::desktop::native_proto::ClientAuthPayload;

        let mut auth = ClientAuthPayload::default();
        assert!(!negotiate_client_pen_input(&auth, true));
        assert!(!negotiate_client_precision_gesture(&auth, true));

        auth.pen_input_capable = true;
        auth.precision_gesture_capable = true;
        assert!(negotiate_client_pen_input(&auth, true));
        assert!(negotiate_client_precision_gesture(&auth, true));
        assert!(!negotiate_client_pen_input(&auth, false));
        assert!(!negotiate_client_precision_gesture(&auth, false));
    }

    #[test]
    fn attended_support_chat_ring_rate_limit_and_rejected_auth_isolation() {
        use super::{
            MAX_SUPPORT_CHAT_HISTORY, SUPPORT_CHAT_MAX_PER_WINDOW, SharedHostState,
            SupportChatMessagePayload, SupportChatState, rejected_auth_result,
        };
        use std::time::{Duration, Instant};

        // 1. Rejected AuthResult must never leak attended support capabilities
        let rej = rejected_auth_result("denied".into());
        assert!(!rej.annotations_supported);
        assert!(!rej.annotations_allowed);
        assert!(!rej.support_chat_supported);
        assert!(!rej.support_chat_allowed);

        // 2. Sliding-window rate limit allows 20 msgs / 10s, rejects #21, recovers after 10s
        let mut st = SupportChatState::default();
        let t0 = Instant::now();
        for _ in 0..SUPPORT_CHAT_MAX_PER_WINDOW {
            assert!(st.check_and_record_client_rate(7, t0));
        }
        assert!(!st.check_and_record_client_rate(7, t0 + Duration::from_secs(1)));
        assert!(st.check_and_record_client_rate(7, t0 + Duration::from_secs(11)));

        // 3. Ephemeral ring buffer caps strictly at MAX_SUPPORT_CHAT_HISTORY (100)
        let host = SharedHostState::new_test_fixture();
        for i in 0..(MAX_SUPPORT_CHAT_HISTORY + 15) {
            let _ = host
                .send_host_support_chat(format!("msg-{i}"))
                .expect("host chat send");
        }
        let (msgs, unread) = host.support_chat_snapshot();
        assert_eq!(msgs.len(), MAX_SUPPORT_CHAT_HISTORY);
        assert_eq!(unread, 0);
        assert_eq!(msgs.first().unwrap().text, "msg-15");
        assert_eq!(
            msgs.last().unwrap().text,
            format!("msg-{}", MAX_SUPPORT_CHAT_HISTORY + 14)
        );

        // 4. Client chat increments unread, policy toggle off blocks client chat
        let ev = host
            .receive_client_support_chat(
                42,
                "Tech-1",
                SupportChatMessagePayload {
                    text: "Click OK".into(),
                    client_msg_id: Some("cid-1".into()),
                    sender_name: None,
                },
            )
            .expect("client chat allowed");
        assert_eq!(ev.sender_name, "Tech-1");
        assert_eq!(host.support_chat_snapshot().1, 1);
        host.mark_support_chat_read();
        assert_eq!(host.support_chat_snapshot().1, 0);

        host.set_allow_attended_support(false);
        assert!(
            host.receive_client_support_chat(
                42,
                "Tech-1",
                SupportChatMessagePayload {
                    text: "Should fail".into(),
                    client_msg_id: None,
                    sender_name: None,
                },
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn attended_support_ai_agent_blocked_and_legacy_client_isolated() {
        use super::{SharedHostState, handle_client};
        use std::sync::Arc;
        use std::time::Duration;
        use tokio::io::AsyncWriteExt;
        use tokio::net::{TcpListener, TcpStream};
        use tokio::sync::Semaphore;
        use tokio_rustls::{TlsAcceptor, TlsConnector};
        use versyxdesk_core::desktop::native_proto::{
            AnnotationEventPayload, AnnotationStatusPayload, ClientAuthPayload, NativeMessage,
            SupportChatMessagePayload, SupportChatSender, TokenPermissions, TokenRole,
            build_client_tls_config, build_server_tls_config, cert_sha256_bytes,
            compute_client_auth_hmac, load_or_generate_host_cert, read_native_message,
            write_native_message,
        };

        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-host-attended-role-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let (cert_der, key_der, _) = load_or_generate_host_cert(&tmp_dir).unwrap();
        let cert_sha256 = cert_sha256_bytes(cert_der.as_ref());
        let acceptor = TlsAcceptor::from(build_server_tls_config(cert_der, key_der).unwrap());

        let mut host = SharedHostState::new_test_fixture();
        host.cert_sha256 = cert_sha256;
        host.pause_screen.store(true, std::sync::atomic::Ordering::Release);
        let shared = Arc::new(host);

        let owner_token = shared.access_token.read().unwrap().clone();
        let (ai_scoped, _) = shared
            .create_scoped_token(
                "AI Bot".into(),
                TokenRole::AiAgent,
                TokenPermissions::for_role(TokenRole::AiAgent),
                None,
                None,
            )
            .expect("create AI agent scoped token");

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let preauth_sem = Arc::new(Semaphore::new(8));

        let srv_shared = shared.clone();
        let srv_acceptor = acceptor.clone();
        let srv_sem = preauth_sem.clone();
        let server_task = tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((stream, peer)) = listener.accept().await else {
                    break;
                };
                let permit = srv_sem.clone().acquire_owned().await.unwrap();
                let s = srv_shared.clone();
                let a = srv_acceptor.clone();
                tokio::spawn(async move {
                    let _ = handle_client(stream, peer, a, s, permit).await;
                });
            }
        });

        let connector = TlsConnector::from(build_client_tls_config());
        let server_name = rustls::pki_types::ServerName::try_from("localhost").unwrap();

        // 1. Connect with `TokenRole::AiAgent` advertising `attended_support_capable: true`
        let tcp1 = TcpStream::connect(addr).await.unwrap();
        let tls1 = connector.connect(server_name.clone(), tcp1).await.unwrap();
        let (mut r1, mut w1) = tokio::io::split(tls1);
        let NativeMessage::ServerHello(hello1) = read_native_message(&mut r1).await.unwrap() else {
            panic!("expected ServerHello");
        };
        let cnonce1 = [0x11u8; 32];
        let hmac1 =
            compute_client_auth_hmac(&ai_scoped.token, &cert_sha256, &hello1.nonce, &cnonce1);
        write_native_message(
            &mut w1,
            &NativeMessage::ClientAuth(ClientAuthPayload {
                client_name: "AI-Client".into(),
                client_nonce: cnonce1,
                hmac_sha256: hmac1,
                attended_support_capable: true,
                ..Default::default()
            }),
        )
        .await
        .unwrap();
        let NativeMessage::AuthResult(res1) = read_native_message(&mut r1).await.unwrap() else {
            panic!("expected AuthResult");
        };
        assert!(res1.ok);
        assert!(!res1.annotations_supported);
        assert!(!res1.annotations_allowed);
        assert!(!res1.support_chat_supported);
        assert!(!res1.support_chat_allowed);

        // Sending 0x39 & 0x3A as AiAgent must be rejected and never activate annotations or store chat
        write_native_message(
            &mut w1,
            &NativeMessage::AnnotationEvent(AnnotationEventPayload::LaserMove {
                monitor_index: 0,
                x: 50,
                y: 50,
                color_rgb: 0x00EF_4444,
            }),
        )
        .await
        .unwrap();
        write_native_message(
            &mut w1,
            &NativeMessage::SupportChatMessage(SupportChatMessagePayload {
                text: "AI should not chat".into(),
                client_msg_id: Some("ai-1".into()),
                sender_name: None,
            }),
        )
        .await
        .unwrap();
        // Now broadcast host annotation status + host chat -> AiAgent MUST NOT receive broadcasts!
        let _ = shared.annotation_status_tx.send(AnnotationStatusPayload {
            allowed: true,
            active: true,
            captured_in_video: false,
            message: Some("Human-only overlay broadcast".into()),
            error: None,
        });
        let _ = shared.send_host_support_chat("Human-only host chat".into());
        write_native_message(&mut w1, &NativeMessage::Ping(777))
            .await
            .unwrap();

        let mut saw_ai_annot_err = false;
        let mut saw_ai_chat_err = false;
        let deadline1 = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline1 {
            let msg = tokio::time::timeout(Duration::from_secs(2), read_native_message(&mut r1))
                .await
                .unwrap()
                .unwrap();
            match msg {
                NativeMessage::AnnotationStatus(st) => {
                    assert!(
                        st.error.as_deref().unwrap_or("").contains("AI Agent"),
                        "AiAgent must never receive human annotation status broadcasts, got: {st:?}"
                    );
                    saw_ai_annot_err = true;
                }
                NativeMessage::SupportChatEvent(ev) => {
                    assert_eq!(ev.sender, SupportChatSender::System);
                    assert!(
                        ev.text.contains("AI Agent"),
                        "AiAgent must never receive human chat broadcasts, got: {ev:?}"
                    );
                    saw_ai_chat_err = true;
                }
                NativeMessage::Pong(777) => break,
                _ => {}
            }
        }
        assert!(saw_ai_annot_err, "AiAgent 0x39 rejection expected");
        assert!(saw_ai_chat_err, "AiAgent 0x3A System error expected");
        assert!(!shared.annotation_manager.is_active());
        assert_eq!(
            shared.support_chat_snapshot().0.len(),
            1,
            "Only host message stored, AI message never stored"
        );
        let _ = w1.shutdown().await;

        // 2. Connect as a legacy `<= v0.1.26` human client (`attended_support_capable: false`)
        let tcp2 = TcpStream::connect(addr).await.unwrap();
        let tls2 = connector.connect(server_name, tcp2).await.unwrap();
        let (mut r2, mut w2) = tokio::io::split(tls2);
        let NativeMessage::ServerHello(hello2) = read_native_message(&mut r2).await.unwrap() else {
            panic!("expected ServerHello");
        };
        let cnonce2 = [0x22u8; 32];
        let hmac2 =
            compute_client_auth_hmac(&owner_token, &cert_sha256, &hello2.nonce, &cnonce2);
        write_native_message(
            &mut w2,
            &NativeMessage::ClientAuth(ClientAuthPayload {
                client_name: "Legacy-Client".into(),
                client_nonce: cnonce2,
                hmac_sha256: hmac2,
                attended_support_capable: false,
                ..Default::default()
            }),
        )
        .await
        .unwrap();
        let NativeMessage::AuthResult(res2) = read_native_message(&mut r2).await.unwrap() else {
            panic!("expected AuthResult");
        };
        assert!(res2.ok);
        assert!(!res2.annotations_supported);
        assert!(!res2.support_chat_supported);

        let _ = shared.annotation_status_tx.send(AnnotationStatusPayload {
            allowed: true,
            active: true,
            captured_in_video: false,
            message: Some("Modern-only broadcast".into()),
            error: None,
        });
        let _ = shared.send_host_support_chat("Modern-only chat".into());
        write_native_message(&mut w2, &NativeMessage::Ping(888))
            .await
            .unwrap();

        let deadline2 = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline2 {
            let msg = tokio::time::timeout(Duration::from_secs(2), read_native_message(&mut r2))
                .await
                .unwrap()
                .unwrap();
            match msg {
                NativeMessage::AnnotationStatus(st) => {
                    panic!("Legacy client MUST NEVER receive 0x47 AnnotationStatus: {st:?}");
                }
                NativeMessage::SupportChatEvent(ev) => {
                    panic!("Legacy client MUST NEVER receive 0x48 SupportChatEvent: {ev:?}");
                }
                NativeMessage::Pong(888) => break,
                _ => {}
            }
        }

        // Verify Disconnect All clears ephemeral host chat
        shared.disconnect_all_clients();
        assert!(shared.support_chat_snapshot().0.is_empty());

        let _ = w2.shutdown().await;
        shared.request_shutdown();
        let _ = tokio::time::timeout(Duration::from_secs(3), server_task).await;
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn m15_config_cli_and_scoped_token_clamping_fail_closed() {
        use super::{
            SharedHostState, build_safe_relaunch_args, parse_cli_args_from, rejected_auth_result,
        };
        use versyxdesk_core::desktop::native_proto::{TokenPermissions, TokenRole};

        let defaults = parse_cli_args_from(["--headless"]);
        assert!(!defaults.allow_remote_shell);
        assert!(!defaults.allow_file_browser);

        let enabled = parse_cli_args_from(["--allow-remote-shell", "--allow-file-browser"]);
        assert!(enabled.allow_remote_shell);
        assert!(enabled.allow_file_browser);
        let relaunch = build_safe_relaunch_args(&enabled);
        assert!(
            !relaunch.iter().any(|a| {
                let s = a.to_string_lossy();
                s.contains("remote-shell") || s.contains("file-browser")
            }),
            "build_safe_relaunch_args must omit persisted policy toggles"
        );

        let toggled_off = parse_cli_args_from([
            "--allow-remote-shell",
            "--no-remote-shell",
            "--allow-file-browser",
            "--no-file-browser",
        ]);
        assert!(!toggled_off.allow_remote_shell);
        assert!(toggled_off.no_remote_shell);
        assert!(!toggled_off.allow_file_browser);
        assert!(toggled_off.no_file_browser);

        let rej = rejected_auth_result("denied".into());
        assert!(!rej.remote_shell_supported);
        assert!(!rej.remote_shell_allowed);
        assert!(!rej.file_browser_supported);
        assert!(!rej.file_browser_allowed);

        // Even if caller passes Owner-level permissions when creating an AI/Guest scoped token,
        // host MUST unconditionally clamp `allow_remote_shell` & `allow_file_browser` to `false`.
        let shared = SharedHostState::new_test_fixture();
        let (ai_tok, _) = shared
            .create_scoped_token(
                "Claude".into(),
                TokenRole::AiAgent,
                TokenPermissions::owner(),
                Some(60),
                None,
            )
            .expect("create ai token");
        assert!(!ai_tok.permissions.allow_remote_shell);
        assert!(!ai_tok.permissions.allow_file_browser);

        let (guest_tok, _) = shared
            .create_scoped_token(
                "Support".into(),
                TokenRole::SupportGuest,
                TokenPermissions::owner(),
                Some(60),
                None,
            )
            .expect("create guest token");
        assert!(!guest_tok.permissions.allow_remote_shell);
        assert!(!guest_tok.permissions.allow_file_browser);
    }

    #[tokio::test]
    async fn m15_remote_shell_and_file_browser_policy_gating_kill_all_and_e2e_tls() {
        use super::{SharedHostState, handle_client};
        use std::sync::Arc;
        use std::time::Duration;
        use tokio::io::AsyncWriteExt;
        use tokio::net::{TcpListener, TcpStream};
        use tokio_rustls::{TlsAcceptor, TlsConnector};
        use versyxdesk_core::desktop::native_proto::{
            ClientAuthPayload, FileBrowserOp, FileBrowserRequestPayload, NativeMessage,
            RemoteShellKind, ShellControlPayload, ShellEventPayload, ShellIoPayload,
            TokenPermissions, TokenRole, build_client_tls_config, build_server_tls_config,
            cert_sha256_bytes, compute_client_auth_hmac, load_or_generate_host_cert,
            read_native_message, write_native_message,
        };

        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-m15-tls-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let (cert_der, key_der, _) = load_or_generate_host_cert(&tmp_dir).unwrap();
        let cert_sha256 = cert_sha256_bytes(&cert_der);
        let acceptor = TlsAcceptor::from(build_server_tls_config(cert_der, key_der).unwrap());
        let connector = TlsConnector::from(build_client_tls_config());
        let server_name = rustls::pki_types::ServerName::try_from("localhost").unwrap();

        let mut shared_val = SharedHostState::new_test_fixture();
        shared_val.cert_sha256 = cert_sha256;
        shared_val.transfers_dir = tmp_dir.clone();
        shared_val
            .pause_screen
            .store(true, std::sync::atomic::Ordering::Release);
        let shared = Arc::new(shared_val);
        let owner_token = shared.current_token();
        let (ai_tok, _) = shared
            .create_scoped_token(
                "AI".into(),
                TokenRole::AiAgent,
                TokenPermissions::for_role(TokenRole::AiAgent),
                Some(60),
                None,
            )
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let preauth_sem = Arc::new(tokio::sync::Semaphore::new(8));
        let server_shared = shared.clone();
        let server_task = tokio::spawn(async move {
            for _ in 0..3 {
                let Ok((stream, peer)) = listener.accept().await else {
                    break;
                };
                let permit = preauth_sem.clone().acquire_owned().await.unwrap();
                let acc = acceptor.clone();
                let sh = server_shared.clone();
                tokio::spawn(async move {
                    let _ = handle_client(stream, peer, acc, sh, permit).await;
                });
            }
        });

        // 1. Legacy client (`remote_shell_capable: false`, `file_browser_capable: false`)
        //    MUST NEVER receive unsolicited 0x4A or 0x4B policy broadcasts!
        let tcp1 = TcpStream::connect(addr).await.unwrap();
        let tls1 = connector.connect(server_name.clone(), tcp1).await.unwrap();
        let (mut r1, mut w1) = tokio::io::split(tls1);
        let NativeMessage::ServerHello(h1) = read_native_message(&mut r1).await.unwrap() else {
            panic!("expected ServerHello");
        };
        let cn1 = [0x11u8; 32];
        let hm1 = compute_client_auth_hmac(&owner_token, &cert_sha256, &h1.nonce, &cn1);
        write_native_message(
            &mut w1,
            &NativeMessage::ClientAuth(ClientAuthPayload {
                client_name: "Legacy-Client".into(),
                client_nonce: cn1,
                hmac_sha256: hm1,
                remote_shell_capable: false,
                file_browser_capable: false,
                ..Default::default()
            }),
        )
        .await
        .unwrap();
        let NativeMessage::AuthResult(ar1) = read_native_message(&mut r1).await.unwrap() else {
            panic!("expected AuthResult");
        };
        assert!(ar1.ok);
        assert!(!ar1.remote_shell_supported);
        assert!(!ar1.remote_shell_allowed);
        assert!(!ar1.file_browser_supported);
        assert!(!ar1.file_browser_allowed);

        shared.set_allow_remote_shell(true);
        shared.set_allow_file_browser(true);
        write_native_message(&mut w1, &NativeMessage::Ping(101))
            .await
            .unwrap();
        loop {
            let msg = tokio::time::timeout(Duration::from_secs(3), read_native_message(&mut r1))
                .await
                .unwrap()
                .unwrap();
            match msg {
                NativeMessage::ShellEvent(ev) => {
                    panic!("Legacy client MUST NEVER receive 0x4A ShellEvent: {ev:?}");
                }
                NativeMessage::FileBrowserResponse(resp) => {
                    panic!("Legacy client MUST NEVER receive 0x4B FileBrowserResponse: {resp:?}");
                }
                NativeMessage::Pong(101) => break,
                _ => {}
            }
        }
        let _ = w1.shutdown().await;

        // 2. AiAgent scoped token MUST be rejected for both ConPTY Shell & File Browser even when
        //    both host policies are enabled!
        let tcp2 = TcpStream::connect(addr).await.unwrap();
        let tls2 = connector.connect(server_name.clone(), tcp2).await.unwrap();
        let (mut r2, mut w2) = tokio::io::split(tls2);
        let NativeMessage::ServerHello(h2) = read_native_message(&mut r2).await.unwrap() else {
            panic!("expected ServerHello");
        };
        let cn2 = [0x22u8; 32];
        let hm2 = compute_client_auth_hmac(&ai_tok.token, &cert_sha256, &h2.nonce, &cn2);
        write_native_message(
            &mut w2,
            &NativeMessage::ClientAuth(ClientAuthPayload {
                client_name: "AI-Client".into(),
                client_nonce: cn2,
                hmac_sha256: hm2,
                remote_shell_capable: true,
                file_browser_capable: true,
                ..Default::default()
            }),
        )
        .await
        .unwrap();
        let NativeMessage::AuthResult(ar2) = read_native_message(&mut r2).await.unwrap() else {
            panic!("expected AuthResult");
        };
        assert!(ar2.ok);
        assert!(!ar2.remote_shell_supported);
        assert!(!ar2.remote_shell_allowed);
        assert!(!ar2.file_browser_allowed);

        write_native_message(
            &mut w2,
            &NativeMessage::ShellControl(ShellControlPayload::Open {
                shell_id: 1,
                kind: RemoteShellKind::Cmd,
                cols: 80,
                rows: 24,
                initial_cwd: None,
            }),
        )
        .await
        .unwrap();
        write_native_message(
            &mut w2,
            &NativeMessage::FileBrowserRequest(FileBrowserRequestPayload {
                request_id: 7,
                op: FileBrowserOp::ListRoots,
            }),
        )
        .await
        .unwrap();
        write_native_message(&mut w2, &NativeMessage::Ping(202))
            .await
            .unwrap();

        let mut saw_shell_err = false;
        let mut saw_fb_err = false;
        let mut saw_pong = false;
        while !(saw_shell_err && saw_fb_err && saw_pong) {
            let msg = tokio::time::timeout(Duration::from_secs(3), read_native_message(&mut r2))
                .await
                .unwrap()
                .unwrap();
            match msg {
                NativeMessage::ShellEvent(ShellEventPayload::Error { shell_id, message }) => {
                    assert_eq!(shell_id, 1);
                    assert!(message.contains("Owner"));
                    saw_shell_err = true;
                }
                NativeMessage::FileBrowserResponse(resp) if resp.request_id == 7 => {
                    assert!(!resp.ok);
                    assert!(!resp.allowed);
                    assert!(resp.error.as_deref().unwrap_or("").contains("Owner"));
                    saw_fb_err = true;
                }
                NativeMessage::Pong(202) => saw_pong = true,
                _ => {}
            }
        }
        assert!(saw_shell_err);
        assert!(saw_fb_err);
        assert_eq!(shared.shell_registry.active_count(), 0);
        let _ = w2.shutdown().await;

        // 3. Owner token: test policy-off denial, live policy enable, ConPTY echo, audit logging,
        //    and live policy disable instant kill-all!
        shared.set_allow_remote_shell(false);
        let tcp3 = TcpStream::connect(addr).await.unwrap();
        let tls3 = connector.connect(server_name, tcp3).await.unwrap();
        let (mut r3, mut w3) = tokio::io::split(tls3);
        let NativeMessage::ServerHello(h3) = read_native_message(&mut r3).await.unwrap() else {
            panic!("expected ServerHello");
        };
        let cn3 = [0x33u8; 32];
        let hm3 = compute_client_auth_hmac(&owner_token, &cert_sha256, &h3.nonce, &cn3);
        write_native_message(
            &mut w3,
            &NativeMessage::ClientAuth(ClientAuthPayload {
                client_name: "Owner-Client".into(),
                client_nonce: cn3,
                hmac_sha256: hm3,
                remote_shell_capable: true,
                file_browser_capable: true,
                ..Default::default()
            }),
        )
        .await
        .unwrap();
        let NativeMessage::AuthResult(ar3) = read_native_message(&mut r3).await.unwrap() else {
            panic!("expected AuthResult");
        };
        assert!(ar3.ok);
        assert!(ar3.remote_shell_supported);
        assert!(!ar3.remote_shell_allowed);
        assert!(ar3.file_browser_supported);
        assert!(ar3.file_browser_allowed);

        // Policy off -> Open rejected
        write_native_message(
            &mut w3,
            &NativeMessage::ShellControl(ShellControlPayload::Open {
                shell_id: 1,
                kind: RemoteShellKind::Cmd,
                cols: 80,
                rows: 24,
                initial_cwd: None,
            }),
        )
        .await
        .unwrap();
        loop {
            let msg = tokio::time::timeout(Duration::from_secs(3), read_native_message(&mut r3))
                .await
                .unwrap()
                .unwrap();
            if let NativeMessage::ShellEvent(ShellEventPayload::Error { shell_id, message }) = msg {
                assert_eq!(shell_id, 1);
                assert!(message.contains("disabled"));
                break;
            }
        }

        // Toggle policy ON -> client receives live PolicyChanged(true)
        shared.set_allow_remote_shell(true);
        loop {
            let msg = tokio::time::timeout(Duration::from_secs(3), read_native_message(&mut r3))
                .await
                .unwrap()
                .unwrap();
            if let NativeMessage::ShellEvent(ShellEventPayload::PolicyChanged { allowed, .. }) = msg
            {
                assert!(allowed);
                break;
            }
        }

        // Open real cmd.exe ConPTY, verify Opened arrives BEFORE ShellOutput, run echo, then kill via policy-off
        write_native_message(
            &mut w3,
            &NativeMessage::ShellControl(ShellControlPayload::Open {
                shell_id: 2,
                kind: RemoteShellKind::Cmd,
                cols: 80,
                rows: 24,
                initial_cwd: None,
            }),
        )
        .await
        .unwrap();

        let mut saw_opened = false;
        let mut captured = Vec::new();
        let mut sent_echo = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            let msg = tokio::time::timeout(Duration::from_secs(3), read_native_message(&mut r3))
                .await
                .unwrap()
                .unwrap();
            match msg {
                NativeMessage::ShellEvent(ShellEventPayload::Opened {
                    shell_id,
                    shell_label,
                    ..
                }) => {
                    assert_eq!(shell_id, 2);
                    assert_eq!(shell_label, "Command Prompt");
                    assert!(
                        captured.is_empty(),
                        "ShellEvent::Opened must arrive before first ShellOutput"
                    );
                    saw_opened = true;
                    if !sent_echo {
                        sent_echo = true;
                        write_native_message(
                            &mut w3,
                            &NativeMessage::ShellInput(ShellIoPayload {
                                shell_id: 2,
                                data: b"echo VXD_M15_E2E_SHELL\r".to_vec(),
                            }),
                        )
                        .await
                        .unwrap();
                    }
                }
                NativeMessage::ShellOutput(io) if io.shell_id == 2 => {
                    assert!(saw_opened, "ShellOutput must not overtake ShellEvent::Opened");
                    captured.extend_from_slice(&io.data);
                    if String::from_utf8_lossy(&captured).contains("VXD_M15_E2E_SHELL") {
                        break;
                    }
                }
                _ => {}
            }
        }
        assert!(saw_opened);
        assert!(String::from_utf8_lossy(&captured).contains("VXD_M15_E2E_SHELL"));

        // Verify audit entry recorded shell kind label ONLY (never typed command!)
        let recent = shared.recent_audit_sessions_snapshot(5);
        let owner_entry = recent
            .iter()
            .find(|e| e.client_name == "Owner-Client")
            .expect("owner audit entry");
        assert!(owner_entry.shell_sessions.iter().any(|s| s == "Command Prompt"));
        let audit_json = serde_json::to_string(owner_entry).unwrap();
        assert!(!audit_json.contains("VXD_M15_E2E_SHELL"));

        // Toggle policy OFF -> active shell MUST be killed immediately!
        shared.set_allow_remote_shell(false);
        assert_eq!(shared.shell_registry.active_count(), 0);
        let mut saw_policy_off = false;
        let mut saw_exited = false;
        let kill_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < kill_deadline && !(saw_policy_off && saw_exited) {
            let msg = tokio::time::timeout(Duration::from_secs(3), read_native_message(&mut r3))
                .await
                .unwrap()
                .unwrap();
            match msg {
                NativeMessage::ShellEvent(ShellEventPayload::PolicyChanged { allowed, .. }) => {
                    if !allowed {
                        saw_policy_off = true;
                    }
                }
                NativeMessage::ShellEvent(ShellEventPayload::Exited { shell_id: 2, .. }) => {
                    saw_exited = true;
                }
                _ => {}
            }
        }
        assert!(saw_policy_off);
        assert!(saw_exited);

        let _ = w3.shutdown().await;
        shared.request_shutdown();
        let _ = tokio::time::timeout(Duration::from_secs(3), server_task).await;
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[tokio::test]
    async fn m15_recursive_folder_resumable_upload_download_and_remote_dir_gating() {
        use super::{
            ActiveHostTransfer, HOST_PART_FILE_PREFIX, SharedHostState,
            cleanup_stale_transfer_files_recursive, dispatch_client_file_chunk_upload,
            dispatch_client_file_transfer_begin_scoped, dispatch_client_file_transfer_cancel,
        };
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};
        use std::time::Duration;
        use tokio::sync::{mpsc, watch};
        use versyxdesk_core::desktop::native_proto::{
            FILE_CHUNK_SIZE, FileChunkPayload, FileTransferBeginPayload, FileTransferCancelPayload,
            FileTransferDirection, FileTransferPhase, IncrementalSha256, NativeMessage,
            RESUME_PART_FILE_PREFIX, compute_upload_resume_key, resume_part_filename,
        };

        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-m15-resume-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let xfer_dir = tmp.join("Transfers");
        let custom_dir = tmp.join("CustomDocs");
        std::fs::create_dir_all(&xfer_dir).unwrap();
        std::fs::create_dir_all(&custom_dir).unwrap();

        let mut shared_val = SharedHostState::new_test_fixture();
        shared_val.transfers_dir = xfer_dir.clone();
        let shared = Arc::new(shared_val);

        // Build a 600 KiB deterministic payload (> 2 chunks of 256 KiB).
        let payload: Vec<u8> = (0..(600 * 1024))
            .map(|i| ((i * 31 + 17) & 0xFF) as u8)
            .collect();
        let mut full_h = IncrementalSha256::new();
        full_h.update(&payload);
        let full_sha = full_h.finalize_hex();
        let mut prefix_h = IncrementalSha256::new();
        prefix_h.update(&payload[..FILE_CHUNK_SIZE]);
        let prefix_sha = prefix_h.finalize_hex();
        let rkey = compute_upload_resume_key(
            "transfers",
            "Proj/sub/report.bin",
            payload.len() as u64,
            &full_sha,
        );

        // --- 1. Interrupted resumable recursive upload preserves .vxd-resume-*.part ---
        let active1: Arc<Mutex<HashMap<u64, ActiveHostTransfer>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (ctrl_tx1, mut ctrl_rx1) = mpsc::channel::<NativeMessage>(32);
        let (bulk_tx1, _bulk_rx1) = mpsc::channel::<NativeMessage>(8);
        let (sh_tx1, mut sh_rx1) = watch::channel(false);

        dispatch_client_file_transfer_begin_scoped(
            FileTransferBeginPayload {
                transfer_id: 1,
                direction: FileTransferDirection::Upload,
                filename: "report.bin".into(),
                total_bytes: payload.len() as u64,
                sha256: Some(full_sha.clone()),
                relative_path: Some("Proj/sub/report.bin".into()),
                remote_dir: None,
                resume_key: Some(rkey.clone()),
                resume_offset: None,
                resume_prefix_sha256: None,
            },
            true,
            true,
            &shared,
            None,
            &active1,
            &ctrl_tx1,
            &bulk_tx1,
            &sh_rx1,
        );

        let ev = tokio::time::timeout(Duration::from_secs(3), ctrl_rx1.recv())
            .await
            .unwrap()
            .unwrap();
        match ev {
            NativeMessage::FileTransferEvent(e) => {
                assert_eq!(e.phase, FileTransferPhase::Accepted);
                assert_eq!(e.resume_offset, Some(0));
                assert!(e.resume_prefix_sha256.is_none());
            }
            other => panic!("expected Accepted, got: {other:?}"),
        }

        // Upload chunk #0 (256 KiB) + partial chunk #1 (10 KiB), then simulate abrupt network drop!
        dispatch_client_file_chunk_upload(
            FileChunkPayload {
                transfer_id: 1,
                seq: 0,
                offset: 0,
                eof: false,
                data: payload[..FILE_CHUNK_SIZE].to_vec(),
            },
            &active1,
            &mut sh_rx1,
        )
        .await;
        dispatch_client_file_chunk_upload(
            FileChunkPayload {
                transfer_id: 1,
                seq: 1,
                offset: FILE_CHUNK_SIZE as u64,
                eof: false,
                data: payload[FILE_CHUNK_SIZE..FILE_CHUNK_SIZE + 10_240].to_vec(),
            },
            &active1,
            &mut sh_rx1,
        )
        .await;
        let part_file = xfer_dir
            .join("Proj")
            .join("sub")
            .join(resume_part_filename(&rkey).unwrap());
        let write_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < write_deadline {
            if std::fs::metadata(&part_file)
                .map(|m| m.len() >= (FILE_CHUNK_SIZE as u64 + 10_240))
                .unwrap_or(false)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let _ = sh_tx1.send(true);
        let tasks1: Vec<_> = active1
            .lock()
            .unwrap()
            .drain()
            .map(|(_, s)| s.into_task())
            .collect();
        for t in tasks1 {
            let _ = t.await;
        }
        assert!(
            part_file.is_file(),
            "resumable .part file MUST survive abrupt network disconnect"
        );
        assert!(
            std::fs::metadata(&part_file).unwrap().len() >= FILE_CHUNK_SIZE as u64,
            "resumable .part file must contain at least 256 KiB before reconnect"
        );

        // --- 2. Reconnect & resume from verified 256 KiB chunk boundary ---
        let active2: Arc<Mutex<HashMap<u64, ActiveHostTransfer>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (ctrl_tx2, mut ctrl_rx2) = mpsc::channel::<NativeMessage>(32);
        let (bulk_tx2, _bulk_rx2) = mpsc::channel::<NativeMessage>(8);
        let (_sh_tx2, mut sh_rx2) = watch::channel(false);

        dispatch_client_file_transfer_begin_scoped(
            FileTransferBeginPayload {
                transfer_id: 2,
                direction: FileTransferDirection::Upload,
                filename: "report.bin".into(),
                total_bytes: payload.len() as u64,
                sha256: Some(full_sha.clone()),
                relative_path: Some("Proj/sub/report.bin".into()),
                remote_dir: None,
                resume_key: Some(rkey.clone()),
                resume_offset: None,
                resume_prefix_sha256: None,
            },
            true,
            true,
            &shared,
            None,
            &active2,
            &ctrl_tx2,
            &bulk_tx2,
            &sh_rx2,
        );
        let ev2 = tokio::time::timeout(Duration::from_secs(3), ctrl_rx2.recv())
            .await
            .unwrap()
            .unwrap();
        match ev2 {
            NativeMessage::FileTransferEvent(e) => {
                assert_eq!(e.phase, FileTransferPhase::Accepted);
                assert_eq!(e.resume_offset, Some(FILE_CHUNK_SIZE as u64));
                assert_eq!(e.resume_prefix_sha256.as_deref(), Some(prefix_sha.as_str()));
            }
            other => panic!("expected resumed Accepted, got: {other:?}"),
        }

        // Send remaining chunks starting at seq=1, offset=256 KiB
        let mut off = FILE_CHUNK_SIZE;
        let mut seq = 1u32;
        while off < payload.len() {
            let end = (off + FILE_CHUNK_SIZE).min(payload.len());
            dispatch_client_file_chunk_upload(
                FileChunkPayload {
                    transfer_id: 2,
                    seq,
                    offset: off as u64,
                    eof: end == payload.len(),
                    data: payload[off..end].to_vec(),
                },
                &active2,
                &mut sh_rx2,
            )
            .await;
            off = end;
            seq += 1;
        }
        loop {
            let msg = tokio::time::timeout(Duration::from_secs(3), ctrl_rx2.recv())
                .await
                .unwrap()
                .unwrap();
            if let NativeMessage::FileTransferEvent(e) = msg {
                if e.phase == FileTransferPhase::Progress {
                    continue;
                }
                assert_eq!(e.phase, FileTransferPhase::Completed);
                assert_eq!(e.sha256.as_deref(), Some(full_sha.as_str()));
                break;
            }
        }
        let final_file = xfer_dir.join("Proj").join("sub").join("report.bin");
        assert_eq!(std::fs::read(&final_file).unwrap(), payload);
        assert!(!part_file.exists(), "committed resume .part must be moved away");

        // --- 3. Resumable Download (matching prefix -> resumes @ 256 KiB; mismatch -> rewinds to 0) ---
        let (ctrl_tx3, mut ctrl_rx3) = mpsc::channel::<NativeMessage>(32);
        let (bulk_tx3, mut bulk_rx3) = mpsc::channel::<NativeMessage>(16);
        let (_sh_tx3, sh_rx3) = watch::channel(false);
        dispatch_client_file_transfer_begin_scoped(
            FileTransferBeginPayload {
                transfer_id: 3,
                direction: FileTransferDirection::Download,
                filename: "report.bin".into(),
                total_bytes: 0,
                sha256: None,
                relative_path: Some("Proj/sub/report.bin".into()),
                remote_dir: None,
                resume_key: None,
                resume_offset: Some(FILE_CHUNK_SIZE as u64),
                resume_prefix_sha256: Some(prefix_sha.clone()),
            },
            true,
            true,
            &shared,
            None,
            &active2,
            &ctrl_tx3,
            &bulk_tx3,
            &sh_rx3,
        );
        let acc3 = tokio::time::timeout(Duration::from_secs(3), bulk_rx3.recv())
            .await
            .unwrap()
            .unwrap();
        match acc3 {
            NativeMessage::FileTransferEvent(e) => {
                assert_eq!(e.phase, FileTransferPhase::Accepted);
                assert_eq!(e.resume_offset, Some(FILE_CHUNK_SIZE as u64));
                assert_eq!(e.total_bytes, payload.len() as u64);
            }
            other => panic!("expected Download Accepted, got: {other:?}"),
        }
        let mut dl_buf = payload[..FILE_CHUNK_SIZE].to_vec();
        let mut first_seq = None;
        loop {
            let msg = tokio::time::timeout(Duration::from_secs(3), bulk_rx3.recv())
                .await
                .unwrap()
                .unwrap();
            match msg {
                NativeMessage::FileChunkData(ch) => {
                    if first_seq.is_none() {
                        first_seq = Some(ch.seq);
                        assert_eq!(ch.offset, FILE_CHUNK_SIZE as u64);
                    }
                    dl_buf.extend_from_slice(&ch.data);
                }
                NativeMessage::FileTransferEvent(e) => {
                    assert_eq!(e.phase, FileTransferPhase::Completed);
                    assert_eq!(e.sha256.as_deref(), Some(full_sha.as_str()));
                    break;
                }
                other => panic!("unexpected bulk msg: {other:?}"),
            }
        }
        assert_eq!(first_seq, Some(1));
        assert_eq!(dl_buf, payload);

        // Mismatched prefix -> cleanly rewinds to 0
        dispatch_client_file_transfer_begin_scoped(
            FileTransferBeginPayload {
                transfer_id: 4,
                direction: FileTransferDirection::Download,
                filename: "report.bin".into(),
                total_bytes: 0,
                sha256: None,
                relative_path: Some("Proj/sub/report.bin".into()),
                remote_dir: None,
                resume_key: None,
                resume_offset: Some(FILE_CHUNK_SIZE as u64),
                resume_prefix_sha256: Some("0".repeat(64)),
            },
            true,
            true,
            &shared,
            None,
            &active2,
            &ctrl_tx3,
            &bulk_tx3,
            &sh_rx3,
        );
        let acc4 = tokio::time::timeout(Duration::from_secs(3), bulk_rx3.recv())
            .await
            .unwrap()
            .unwrap();
        match acc4 {
            NativeMessage::FileTransferEvent(e) => {
                assert_eq!(e.phase, FileTransferPhase::Accepted);
                assert_eq!(e.resume_offset, Some(0));
            }
            other => panic!("expected rewind Accepted(0), got: {other:?}"),
        }
        let mut rewound = Vec::new();
        loop {
            let msg = tokio::time::timeout(Duration::from_secs(3), bulk_rx3.recv())
                .await
                .unwrap()
                .unwrap();
            match msg {
                NativeMessage::FileChunkData(ch) => rewound.extend_from_slice(&ch.data),
                NativeMessage::FileTransferEvent(e)
                    if e.phase == FileTransferPhase::Completed =>
                {
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(rewound, payload);

        // --- 4. Explicit Cancel deletes resumable .part file immediately ---
        let rkey_cancel = compute_upload_resume_key("transfers", "cancel.bin", 300_000, &full_sha);
        dispatch_client_file_transfer_begin_scoped(
            FileTransferBeginPayload {
                transfer_id: 5,
                direction: FileTransferDirection::Upload,
                filename: "cancel.bin".into(),
                total_bytes: 300_000,
                sha256: None,
                relative_path: None,
                remote_dir: None,
                resume_key: Some(rkey_cancel.clone()),
                resume_offset: None,
                resume_prefix_sha256: None,
            },
            true,
            true,
            &shared,
            None,
            &active2,
            &ctrl_tx3,
            &bulk_tx3,
            &sh_rx3,
        );
        let _ = tokio::time::timeout(Duration::from_secs(3), ctrl_rx3.recv())
            .await
            .unwrap()
            .unwrap();
        dispatch_client_file_transfer_cancel(
            FileTransferCancelPayload {
                transfer_id: 5,
                reason: Some("User cancelled".into()),
            },
            &active2,
        );
        let cancel_ev = tokio::time::timeout(Duration::from_secs(3), ctrl_rx3.recv())
            .await
            .unwrap()
            .unwrap();
        match cancel_ev {
            NativeMessage::FileTransferEvent(e) => {
                assert_eq!(e.phase, FileTransferPhase::Cancelled);
            }
            other => panic!("expected Cancelled, got: {other:?}"),
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(
            !xfer_dir
                .join(resume_part_filename(&rkey_cancel).unwrap())
                .exists(),
            "explicit cancel MUST delete resumable .part file"
        );

        // --- 5. remote_dir policy gating (default OFF -> fail; scope=false -> fail; ON+Owner -> ok) ---
        let custom_str = custom_dir.to_string_lossy().to_string();
        dispatch_client_file_transfer_begin_scoped(
            FileTransferBeginPayload {
                transfer_id: 6,
                direction: FileTransferDirection::Upload,
                filename: "note.txt".into(),
                total_bytes: 4,
                sha256: None,
                relative_path: None,
                remote_dir: Some(custom_str.clone()),
                resume_key: None,
                resume_offset: None,
                resume_prefix_sha256: None,
            },
            true,
            true,
            &shared,
            None,
            &active2,
            &ctrl_tx3,
            &bulk_tx3,
            &sh_rx3,
        );
        let denied_ev = tokio::time::timeout(Duration::from_secs(3), ctrl_rx3.recv())
            .await
            .unwrap()
            .unwrap();
        match denied_ev {
            NativeMessage::FileTransferEvent(e) => {
                assert_eq!(e.phase, FileTransferPhase::Failed);
                assert!(e.error.as_deref().unwrap_or("").contains("File Browser"));
            }
            other => panic!("expected policy-denied Failed, got: {other:?}"),
        }

        // Enable host policy, still deny when scope_allow_file_browser == false (Guest/AI)
        shared.set_allow_file_browser(true);
        dispatch_client_file_transfer_begin_scoped(
            FileTransferBeginPayload {
                transfer_id: 7,
                direction: FileTransferDirection::Upload,
                filename: "note.txt".into(),
                total_bytes: 4,
                sha256: None,
                relative_path: None,
                remote_dir: Some(custom_str.clone()),
                resume_key: None,
                resume_offset: None,
                resume_prefix_sha256: None,
            },
            true,
            false,
            &shared,
            None,
            &active2,
            &ctrl_tx3,
            &bulk_tx3,
            &sh_rx3,
        );
        let scope_denied_ev = tokio::time::timeout(Duration::from_secs(3), ctrl_rx3.recv())
            .await
            .unwrap()
            .unwrap();
        match scope_denied_ev {
            NativeMessage::FileTransferEvent(e) => {
                assert_eq!(e.phase, FileTransferPhase::Failed);
                assert!(e.error.as_deref().unwrap_or("").contains("Owner"));
            }
            other => panic!("expected scope-denied Failed, got: {other:?}"),
        }

        // Sweep helper cleans stale .vxd-resume-*.part AND nested .vxd-part-*.tmp in subdirectories
        let nested_stale = xfer_dir
            .join("Proj")
            .join("sub")
            .join(format!("{RESUME_PART_FILE_PREFIX}aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.part"));
        let nested_tmp = xfer_dir
            .join("Proj")
            .join("sub")
            .join(format!("{HOST_PART_FILE_PREFIX}1234-1-abcdef.tmp"));
        std::fs::write(&nested_stale, b"stale").unwrap();
        std::fs::write(&nested_tmp, b"stale-tmp").unwrap();
        let cleaned = cleanup_stale_transfer_files_recursive(&xfer_dir, Duration::ZERO);
        assert!(cleaned >= 2);
        assert!(!nested_stale.exists());
        assert!(!nested_tmp.exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn m15_wire_force_fresh_sha_mismatch_concurrent_folders_and_config_reload_clamp() {
        use super::{
            ActiveHostTransfer, HostAgentConfig, ScopedAccessToken, SharedHostState,
            dispatch_client_file_chunk_upload, dispatch_client_file_transfer_begin_scoped,
            load_or_create_host_config, parse_cli_args_from,
        };
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};
        use std::time::Duration;
        use tokio::sync::{mpsc, watch};
        use versyxdesk_core::desktop::native_proto::{
            FILE_CHUNK_SIZE, FileChunkPayload, FileTransferBeginPayload, FileTransferDirection,
            FileTransferPhase, IncrementalSha256, NativeMessage, TokenPermissions, TokenRole,
            compute_upload_resume_key, read_native_message, resume_part_filename,
            write_native_message,
        };

        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-m15-wire-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let xfer_dir = tmp.join("Transfers");
        let cfg_dir = tmp.join("Config");
        std::fs::create_dir_all(&xfer_dir).unwrap();
        std::fs::create_dir_all(&cfg_dir).unwrap();

        // 1. Reloading hand-edited host.json drops fake `role: owner` scoped token and clamps
        //    `allow_remote_shell` & `allow_file_browser` to `false` on non-Owner tokens.
        let crafted_cfg = HostAgentConfig {
            bind: "127.0.0.1".into(),
            port: 14685,
            token: "VXD-DEMO-1111-2222-3333".into(),
            fps: 60,
            transfers_dir: None,
            allow_audio: true,
            allow_telemetry: true,
            allow_ui_automation: true,
            allow_remote_update: false,
            allow_discovery: true,
            allow_power_actions: false,
            allow_display_resize: false,
            allow_privacy_curtain: false,
            require_approval_to_connect: false,
            allow_attended_support: true,
            allow_remote_shell: false,
            allow_file_browser: false,
            allow_gamepad: false,
            allow_quic: true,
            scoped_tokens: vec![
                ScopedAccessToken {
                    id: "tok-fake-owner".into(),
                    label: "FakeOwner".into(),
                    token: "VXD-DEMO-AAAA-BBBB-CCCC".into(),
                    role: TokenRole::Owner,
                    permissions: TokenPermissions::owner(),
                    created_at: "2026-01-01T00:00:00Z".into(),
                    expires_at: None,
                    max_uses: None,
                    use_count: 0,
                    revoked: false,
                },
                ScopedAccessToken {
                    id: "tok-escalated-guest".into(),
                    label: "Guest".into(),
                    token: "VXD-DEMO-DDDD-EEEE-FFFF".into(),
                    role: TokenRole::SupportGuest,
                    permissions: TokenPermissions::owner(),
                    created_at: "2026-01-01T00:00:00Z".into(),
                    expires_at: None,
                    max_uses: None,
                    use_count: 0,
                    revoked: false,
                },
            ],
            language: versyxdesk_core::i18n::LanguagePreference::System,
        };
        std::fs::write(
            cfg_dir.join("host.json"),
            serde_json::to_string_pretty(&crafted_cfg).unwrap(),
        )
        .unwrap();
        let reloaded =
            load_or_create_host_config(&cfg_dir, &parse_cli_args_from(["--headless"])).unwrap();
        assert_eq!(reloaded.scoped_tokens.len(), 1);
        assert_eq!(reloaded.scoped_tokens[0].id, "tok-escalated-guest");
        assert!(!reloaded.scoped_tokens[0].permissions.allow_remote_shell);
        assert!(!reloaded.scoped_tokens[0].permissions.allow_file_browser);

        // 2. Wire round-trip preserves `resume_offset: Some(0)` on Upload force_fresh AND Event!
        let payload = vec![0x5Au8; FILE_CHUNK_SIZE + 4096];
        let mut h = IncrementalSha256::new();
        h.update(&payload);
        let full_sha = h.finalize_hex();
        let rkey = compute_upload_resume_key("transfers", "fresh.bin", payload.len() as u64, &full_sha);
        let stale_part = xfer_dir.join(resume_part_filename(&rkey).unwrap());
        std::fs::write(&stale_part, vec![0xEEu8; FILE_CHUNK_SIZE]).unwrap();

        let begin_wire_msg = NativeMessage::FileTransferBegin(FileTransferBeginPayload {
            transfer_id: 10,
            direction: FileTransferDirection::Upload,
            filename: "fresh.bin".into(),
            total_bytes: payload.len() as u64,
            sha256: Some(full_sha.clone()),
            relative_path: None,
            remote_dir: None,
            resume_key: Some(rkey.clone()),
            resume_offset: Some(0), // force_fresh!
            resume_prefix_sha256: None,
        });
        let mut wire_buf = Vec::new();
        write_native_message(&mut wire_buf, &begin_wire_msg)
            .await
            .unwrap();
        let NativeMessage::FileTransferBegin(decoded_begin) =
            read_native_message(&mut &wire_buf[..]).await.unwrap()
        else {
            panic!("expected FileTransferBegin");
        };
        assert_eq!(
            decoded_begin.resume_offset,
            Some(0),
            "wire codec must preserve Upload force_fresh resume_offset: Some(0)"
        );

        let mut shared_val = SharedHostState::new_test_fixture();
        shared_val.transfers_dir = xfer_dir.clone();
        let shared = Arc::new(shared_val);
        let active: Arc<Mutex<HashMap<u64, ActiveHostTransfer>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(32);
        let (bulk_tx, _bulk_rx) = mpsc::channel::<NativeMessage>(8);
        let (_sh_tx, mut sh_rx) = watch::channel(false);

        dispatch_client_file_transfer_begin_scoped(
            decoded_begin,
            true,
            true,
            &shared,
            None,
            &active,
            &ctrl_tx,
            &bulk_tx,
            &sh_rx,
        );
        let acc_msg = tokio::time::timeout(Duration::from_secs(3), ctrl_rx.recv())
            .await
            .unwrap()
            .unwrap();
        // Run Accepted through wire encode/decode too and verify `Some(0)` is preserved!
        let mut ev_buf = Vec::new();
        write_native_message(&mut ev_buf, &acc_msg).await.unwrap();
        let NativeMessage::FileTransferEvent(decoded_acc) =
            read_native_message(&mut &ev_buf[..]).await.unwrap()
        else {
            panic!("expected FileTransferEvent");
        };
        assert_eq!(decoded_acc.phase, FileTransferPhase::Accepted);
        assert_eq!(
            decoded_acc.resume_offset,
            Some(0),
            "force_fresh must discard stale partial and wire-preserve resume_offset: Some(0)"
        );

        // Deliberately send corrupted bytes -> SHA-256 mismatch MUST delete `.vxd-resume-*.part`!
        let bad_payload = vec![0x99u8; payload.len()];
        dispatch_client_file_chunk_upload(
            FileChunkPayload {
                transfer_id: 10,
                seq: 0,
                offset: 0,
                eof: false,
                data: bad_payload[..FILE_CHUNK_SIZE].to_vec(),
            },
            &active,
            &mut sh_rx,
        )
        .await;
        dispatch_client_file_chunk_upload(
            FileChunkPayload {
                transfer_id: 10,
                seq: 1,
                offset: FILE_CHUNK_SIZE as u64,
                eof: true,
                data: bad_payload[FILE_CHUNK_SIZE..].to_vec(),
            },
            &active,
            &mut sh_rx,
        )
        .await;
        loop {
            let ev = tokio::time::timeout(Duration::from_secs(3), ctrl_rx.recv())
                .await
                .unwrap()
                .unwrap();
            if let NativeMessage::FileTransferEvent(e) = ev
                && e.phase != FileTransferPhase::Progress
            {
                assert_eq!(e.phase, FileTransferPhase::Failed);
                assert!(e.error.as_deref().unwrap_or("").contains("SHA-256"));
                break;
            }
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while stale_part.exists() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            !stale_part.exists(),
            "SHA-256 mismatch MUST delete .vxd-resume-*.part"
        );

        // 3. Concurrent recursive uploads creating the exact same new subfolder succeed cleanly!
        for (tid, name) in [(20u64, "a.bin"), (21u64, "b.bin")] {
            dispatch_client_file_transfer_begin_scoped(
                FileTransferBeginPayload {
                    transfer_id: tid,
                    direction: FileTransferDirection::Upload,
                    filename: name.into(),
                    total_bytes: 5,
                    sha256: None,
                    relative_path: Some(format!("ConcurrentDir/nested/{name}")),
                    remote_dir: None,
                    resume_key: None,
                    resume_offset: None,
                    resume_prefix_sha256: None,
                },
                true,
                true,
                &shared,
                None,
                &active,
                &ctrl_tx,
                &bulk_tx,
                &sh_rx,
            );
        }
        let mut accepted = 0usize;
        while accepted < 2 {
            let ev = tokio::time::timeout(Duration::from_secs(3), ctrl_rx.recv())
                .await
                .unwrap()
                .unwrap();
            if let NativeMessage::FileTransferEvent(e) = ev {
                assert_eq!(
                    e.phase,
                    FileTransferPhase::Accepted,
                    "concurrent folder upload failed: {:?}",
                    e.error
                );
                accepted += 1;
            }
        }
        for tid in [20u64, 21u64] {
            dispatch_client_file_chunk_upload(
                FileChunkPayload {
                    transfer_id: tid,
                    seq: 0,
                    offset: 0,
                    eof: true,
                    data: b"hello".to_vec(),
                },
                &active,
                &mut sh_rx,
            )
            .await;
        }
        let mut completed = 0usize;
        while completed < 2 {
            let ev = tokio::time::timeout(Duration::from_secs(3), ctrl_rx.recv())
                .await
                .unwrap()
                .unwrap();
            if let NativeMessage::FileTransferEvent(e) = ev
                && e.phase == FileTransferPhase::Completed
            {
                completed += 1;
            }
        }
        assert_eq!(
            std::fs::read(xfer_dir.join("ConcurrentDir/nested/a.bin")).unwrap(),
            b"hello"
        );
        assert_eq!(
            std::fs::read(xfer_dir.join("ConcurrentDir/nested/b.bin")).unwrap(),
            b"hello"
        );

        // 4. Case-insensitive NTFS bypass defense: uppercase `.VXD-RESUME-*` and `.VXD-PART-*`
        //    names must be hidden from `list_host_transfer_files` and rejected for both Upload and
        //    Download (including nested relative paths).
        let secret_part = format!(
            "{}0123456789abcdef0123456789abcdef.part",
            versyxdesk_core::desktop::native_proto::RESUME_PART_FILE_PREFIX
        );
        std::fs::write(xfer_dir.join(&secret_part), b"paused-secret").unwrap();
        let listed = super::list_host_transfer_files(&xfer_dir).unwrap();
        assert!(
            listed.iter().all(|f| !f.name.eq_ignore_ascii_case(&secret_part)),
            "reserved staging files must be hidden from file listing"
        );

        for (tid, dir, fname, rel) in [
            (
                30u64,
                FileTransferDirection::Download,
                secret_part.to_ascii_uppercase(),
                None,
            ),
            (
                31u64,
                FileTransferDirection::Download,
                secret_part.to_ascii_uppercase(),
                Some(secret_part.to_ascii_uppercase()),
            ),
            (
                32u64,
                FileTransferDirection::Upload,
                ".VXD-PART-UPPER.TMP".to_string(),
                None,
            ),
            (
                33u64,
                FileTransferDirection::Upload,
                "a.bin".to_string(),
                Some(".VXD-RESUME-DIR/a.bin".to_string()),
            ),
        ] {
            dispatch_client_file_transfer_begin_scoped(
                FileTransferBeginPayload {
                    transfer_id: tid,
                    direction: dir,
                    filename: fname,
                    total_bytes: 13,
                    sha256: None,
                    relative_path: rel,
                    remote_dir: None,
                    resume_key: None,
                    resume_offset: None,
                    resume_prefix_sha256: None,
                },
                true,
                true,
                &shared,
                None,
                &active,
                &ctrl_tx,
                &bulk_tx,
                &sh_rx,
            );
            let ev = tokio::time::timeout(Duration::from_secs(3), ctrl_rx.recv())
                .await
                .unwrap()
                .unwrap();
            let NativeMessage::FileTransferEvent(e) = ev else {
                panic!("expected FileTransferEvent for tid={tid}");
            };
            assert_eq!(
                e.phase,
                FileTransferPhase::Failed,
                "expected uppercase reserved prefix rejection for tid={tid}, got {:?}",
                e
            );
        }

        // Legacy `0x25 FileUpload` must also reject reserved staging prefixes case-insensitively.
        let legacy_bad_resume = super::save_incoming_file(
            &xfer_dir,
            &secret_part.to_ascii_uppercase(),
            b"overwrite-attempt",
        );
        assert!(
            !legacy_bad_resume.ok,
            "legacy v1 upload must reject reserved .vxd-resume- prefix"
        );
        let legacy_bad_part =
            super::save_incoming_file(&xfer_dir, ".VXD-PART-LEGACY.TMP", b"overwrite-attempt");
        assert!(
            !legacy_bad_part.ok,
            "legacy v1 upload must reject reserved .vxd-part- prefix"
        );
        assert_eq!(
            std::fs::read(xfer_dir.join(&secret_part)).unwrap(),
            b"paused-secret"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Allocates a loopback port guaranteed free and non-excluded on BOTH TCP and UDP (Windows
    /// maintains separate Hyper-V/WSL excluded port ranges for TCP vs UDP, so `TcpListener::bind(":0")`
    /// alone can return a port that fails UDP bind with `WSAEACCES`, and sequential ephemeral probes
    /// can stall inside a 100-port TCP exclusion block).
    async fn bind_loopback_tcp_with_free_udp() -> (tokio::net::TcpListener, std::net::SocketAddr) {
        // Fast path: try an OS ephemeral TCP port if its paired UDP port is also free.
        for _ in 0..8 {
            if let Ok(tcp) = tokio::net::TcpListener::bind("127.0.0.1:0").await
                && let Ok(addr) = tcp.local_addr()
                && let Ok(udp_probe) = std::net::UdpSocket::bind(addr)
            {
                drop(udp_probe);
                return (tcp, addr);
            }
        }
        // Fallback: probe random unprivileged ports outside Windows's 49152-65535 dynamic range
        // where Hyper-V/WSL place excluded port blocks.
        for _ in 0..256 {
            let port: u16 = 20_000 + (rand::random::<u16>() % 29_000);
            let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
            let Ok(udp_probe) = std::net::UdpSocket::bind(addr) else {
                continue;
            };
            if let Ok(tcp) = tokio::net::TcpListener::bind(addr).await {
                drop(udp_probe);
                return (tcp, addr);
            }
        }
        panic!("failed to allocate a loopback port available on both TCP and UDP");
    }

    #[tokio::test]
    async fn m16_phase2_quic_host_e2e_auth_pin_knock_lanes_audio_shell_files_and_toggle() {
        use super::*;
        use crate::ipc;
        use versyxdesk_core::desktop::audio::{AUDIO_SAMPLE_RATE, SessionAudioPacket};
        use versyxdesk_core::desktop::direct_native::RemoteShellUpdate;
        use versyxdesk_core::desktop::native_proto::{
            AudioCodec, IncrementalSha256, RemoteShellKind, compute_client_auth_hmac,
            read_native_message,
        };
        use versyxdesk_core::desktop::quic_transport::{
            ConnectionError as QuicConnectionError, QUIC_ERR_DISALLOWED_MESSAGE,
            QUIC_ERR_PREAUTH_VIOLATION, QuicLaneId, VarInt as QuicVarInt, connect_quic_peer,
            write_lane_header,
        };
        use versyxdesk_core::desktop::session_manager::DesktopSession;
        use versyxdesk_core::types::{
            ActiveTransportKind, FileTransferState, HostConfig, HostProtocol, NativeTransportMode,
        };

        let sha256_hex = |bytes: &[u8]| {
            let mut h = IncrementalSha256::new();
            h.update(bytes);
            h.finalize_hex()
        };
        let test_nonce: u64 = rand::random();

        // 0. CLI flags (`--allow-quic` / `--no-quic`) & IPC PermissionKind::Quic wire roundtrip
        let parsed_no_quic = parse_cli_args_from(["--no-quic"]);
        assert!(parsed_no_quic.no_quic);
        assert!(!parsed_no_quic.allow_quic);
        let parsed_allow_quic = parse_cli_args_from(["--no-quic", "--allow-quic"]);
        assert!(parsed_allow_quic.allow_quic);
        assert!(!parsed_allow_quic.no_quic);
        let ipc_req_bytes = ipc::encode_framed_json(
            &ipc::IpcRequest::SetPermission {
                kind: ipc::PermissionKind::Quic,
                value: false,
            },
            16 * 1024,
        )
        .unwrap();
        let ipc_req_dec: ipc::IpcRequest =
            ipc::decode_framed_json(&ipc_req_bytes, 16 * 1024).unwrap();
        assert!(matches!(
            ipc_req_dec,
            ipc::IpcRequest::SetPermission {
                kind: ipc::PermissionKind::Quic,
                value: false
            }
        ));

        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-host-m16-quic-e2e-{}-{test_nonce:016x}",
            std::process::id()
        ));
        let xfer_dir = tmp.join("transfers");
        let dl_dir = tmp.join("downloads");
        std::fs::create_dir_all(&xfer_dir).unwrap();
        std::fs::create_dir_all(&dl_dir).unwrap();

        let (cert_der, key_der, public_fp) = load_or_generate_host_cert(&tmp).unwrap();
        let cert_sha256 = cert_sha256_bytes(&cert_der);
        let cert_fp_hex: String = cert_sha256.iter().map(|b| format!("{b:02x}")).collect();
        let acceptor = TlsAcceptor::from(
            build_server_tls_config(cert_der.clone(), key_der.clone()).unwrap(),
        );

        let (listener, local_addr) = bind_loopback_tcp_with_free_udp().await;
        let port = local_addr.port();

        let mut shared_val = SharedHostState::new_test_fixture();
        shared_val.cert_sha256 = cert_sha256;
        shared_val.cert_fp = public_fp;
        shared_val.listen_port = port;
        shared_val.listen_addr = local_addr;
        shared_val.transfers_dir = xfer_dir.clone();
        shared_val.pause_screen.store(true, Ordering::Release);
        let (host_sh_tx, host_sh_rx) = watch::channel(false);
        shared_val.shutdown_tx = host_sh_tx.clone();
        let shared = Arc::new(shared_val);
        let token = shared.current_token();

        // Start BOTH TCP and dynamic QUIC server loops on the exact same ephemeral port!
        let quic_task = tokio::spawn(run_quic_server_loop(
            local_addr,
            cert_der,
            zeroize::Zeroizing::new(key_der),
            shared.clone(),
            host_sh_rx.clone(),
            false,
        ));
        let tcp_shared = shared.clone();
        let mut tcp_sh_rx = host_sh_rx.clone();
        let tcp_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tcp_sh_rx.changed() => {
                        if *tcp_sh_rx.borrow() {
                            break;
                        }
                    }
                    acc = listener.accept() => {
                        let Ok((stream, peer)) = acc else { break };
                        let Ok(permit) = tcp_shared.preauth_sem.clone().try_acquire_owned() else {
                            continue;
                        };
                        let a = acceptor.clone();
                        let s = tcp_shared.clone();
                        tokio::spawn(async move {
                            let _ = handle_client(stream, peer, a, s, permit).await;
                        });
                    }
                }
            }
        });

        // Wait for QUIC UDP listener to become active
        tokio::time::timeout(Duration::from_secs(5), async {
            while !shared.quic_active.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("host QUIC listener became active");
        let snap0 = ipc::HostSnapshot::from_shared(&shared);
        assert!(snap0.allow_quic);
        assert!(snap0.quic_active);

        // 1. Pre-auth unsolicited uni stream MUST be rejected with QUIC_ERR_PREAUTH_VIOLATION
        {
            let (ep, conn) = connect_quic_peer("127.0.0.1", port, Duration::from_secs(5))
                .await
                .expect("raw quic dial");
            let mut uni = conn.open_uni().await.unwrap();
            let _ = write_lane_header(&mut uni, QuicLaneId::Input).await;
            let _ = uni.finish();
            let close_err = tokio::time::timeout(Duration::from_secs(3), conn.closed())
                .await
                .expect("host closed pre-auth violator");
            assert!(
                matches!(
                    close_err,
                    QuicConnectionError::ApplicationClosed(ref frame)
                        if frame.error_code == QuicVarInt::from_u32(QUIC_ERR_PREAUTH_VIOLATION)
                ),
                "expected QUIC_ERR_PREAUTH_VIOLATION, got {close_err:?}"
            );
            ep.close(QuicVarInt::from_u32(0), b"done");
        }

        // 2. Wrong access token over QUIC MUST deliver exact AuthResult error before close
        let make_host = |mode: NativeTransportMode, pw: String, pin: Option<String>| HostConfig {
            id: format!("m16-quic-{:016x}", rand::random::<u64>()),
            name: "QUIC Host".into(),
            description: None,
            protocol: HostProtocol::Native,
            hostname: "127.0.0.1".into(),
            port,
            username: None,
            password: Some(pw),
            domain: None,
            security: None,
            ignore_cert: Some(true),
            pinned_cert_sha256: pin,
            width: Some(640),
            height: Some(480),
            dpi: Some(96),
            resize_method: None,
            monitor_preset: None,
            enable_wallpaper: None,
            enable_font_smoothing: None,
            enable_desktop_composition: None,
            enable_audio: Some(true),
            color_depth: None,
            saved_regions: None,
            guardrails: None,
            key_deck: None,
            tags: None,
            mac_address: None,
            wol_broadcast: None,
            ssh_tunnel: None,
            transport_mode: Some(mode),
            rdp_monitor_layout: None,
            rdp_drive_redirection: None,
            rdp_shared_dir: None,
            rdp_drive_read_only: None,
            created_at: String::new(),
            updated_at: String::new(),
        };

        {
            let (handle, mut ev_rx) =
                versyxdesk_core::desktop::direct_native::connect_direct_native(make_host(
                    NativeTransportMode::Quic,
                    "VXD-DEMO-WRONG-TOKEN-9999".into(),
                    Some(cert_fp_hex.clone()),
                ));
            let err_msg = tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(ev) = ev_rx.recv().await {
                    if let versyxdesk_core::desktop::direct_native::DirectNativeEvent::Error(e) = ev
                    {
                        return e;
                    }
                }
                panic!("closed without error");
            })
            .await
            .expect("wrong-token error received");
            assert!(
                err_msg.contains("Invalid VersyxDesk host access token"),
                "expected exact AuthResult rejection over QUIC, got: {err_msg}"
            );
            handle.close();
        }

        // 3. Full multi-lane QUIC E2E via DesktopSession (Auto -> QUIC + Cert Pin + Telemetry +
        //    Audio Datagram + ConPTY Shell + Chunked File Upload & Download)
        shared.set_allow_remote_shell(true);
        let sess = DesktopSession::new(
            make_host(
                NativeTransportMode::Auto,
                token.clone(),
                Some(cert_fp_hex.clone()),
            ),
            None,
            None,
        );
        let (audio_tx, mut audio_rx) = mpsc::channel::<SessionAudioPacket>(8);
        sess.attach_audio_sink(audio_tx, true);
        let mut shell_rx = sess.subscribe_shell_events();

        tokio::time::timeout(Duration::from_secs(5), async {
            while !sess.get_info().connected {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("DesktopSession connected over QUIC");
        let info = sess.get_info();
        assert_eq!(info.active_transport, Some(ActiveTransportKind::Quic));

        // Verify HostSnapshot connected client + AuditLog record `transport == Quic`
        let snap1 = ipc::HostSnapshot::from_shared(&shared);
        assert_eq!(snap1.clients.len(), 1);
        assert_eq!(snap1.clients[0].transport, Some(ActiveTransportKind::Quic));
        assert!(snap1
            .recent_sessions
            .iter()
            .any(|e| e.outcome == SessionAuditOutcome::Active
                && e.transport == Some(ActiveTransportKind::Quic)));

        // Verify Audio Datagram arrives over QUIC (zero-HOL path)
        tokio::time::timeout(Duration::from_secs(3), async {
            while shared.audio_listeners.load(Ordering::Acquire) == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("host audio listener registered");
        let _ = shared.audio_tx.send(Arc::new(NativeAudioFrame {
            seq: 77,
            timestamp_ms: 1540,
            sample_rate: AUDIO_SAMPLE_RATE,
            channels: 2,
            codec: AudioCodec::Opus,
            payload: vec![0xFC, 0xAA, 0xBB, 0xCC, 0xDD],
        }));
        let got_audio = tokio::time::timeout(Duration::from_secs(3), audio_rx.recv())
            .await
            .expect("audio datagram recv timeout")
            .expect("audio frame");
        assert_eq!(got_audio.seq(), 77);

        // Verify QUIC telemetry populates rtt_ms, quic_lost_packets, and quic_cwnd_bytes
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(t) = sess.get_info().telemetry
                    && t.rtt_ms.is_some()
                    && t.quic_lost_packets.is_some()
                    && t.quic_cwnd_bytes.is_some()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("QUIC telemetry populated");

        // Verify ConPTY Remote Shell over `QuicLaneId::Shell` (Opened -> Output -> Exited FIFO)
        let shell_id = sess.open_remote_shell(RemoteShellKind::Cmd, 80, 24, None).unwrap();
        tokio::time::timeout(Duration::from_secs(8), async {
            while let Ok(ev) = shell_rx.recv().await {
                if matches!(ev, RemoteShellUpdate::Opened { shell_id: id, .. } if id == shell_id) {
                    break;
                }
            }
        })
        .await
        .expect("QUIC shell Opened");
        sess.send_shell_input(shell_id, b"echo VXD_QUIC_SHELL_OK_16 && exit 0\r".to_vec())
            .unwrap();
        let mut saw_marker = false;
        let mut saw_exit = false;
        let mut combined_out = String::new();
        tokio::time::timeout(Duration::from_secs(10), async {
            while let Ok(ev) = shell_rx.recv().await {
                match ev {
                    RemoteShellUpdate::Output {
                        shell_id: id,
                        data,
                    } if id == shell_id => {
                        combined_out.push_str(&String::from_utf8_lossy(&data));
                        if combined_out.contains("VXD_QUIC_SHELL_OK_16") {
                            saw_marker = true;
                        }
                    }
                    RemoteShellUpdate::Exited { shell_id: id, .. } if id == shell_id => {
                        saw_exit = true;
                        break;
                    }
                    _ => {}
                }
            }
        })
        .await
        .expect("QUIC shell output + exit");
        assert!(saw_marker, "missing QUIC shell marker in output: {combined_out:?}");
        assert!(saw_exit, "expected QUIC shell Exited");

        // Verify Chunked File Upload + Download over `QuicLaneId::Bulk` (strict FIFO Accepted -> Chunks -> Completed)
        let upload_src = tmp.join("quic-upload.bin");
        let upload_bytes: Vec<u8> = (0..(512 * 1024usize))
            .map(|i| ((i * 31 + 7) & 0xFF) as u8)
            .collect();
        let expected_sha = sha256_hex(&upload_bytes);
        std::fs::write(&upload_src, &upload_bytes).unwrap();
        let up = sess
            .start_chunked_upload_from_path(upload_src.clone())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if sess
                    .list_transfers()
                    .iter()
                    .any(|t| t.transfer_id == up.transfer_id && t.status == FileTransferState::Completed)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("QUIC chunked upload completed");
        assert_eq!(std::fs::read(xfer_dir.join("quic-upload.bin")).unwrap(), upload_bytes);

        let dl = sess
            .start_remote_file_pull("quic-upload.bin", Some(dl_dir.clone()))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if sess
                    .list_transfers()
                    .iter()
                    .any(|t| t.transfer_id == dl.transfer_id && t.status == FileTransferState::Completed)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("QUIC chunked download completed");
        let dl_bytes = std::fs::read(dl_dir.join("quic-upload.bin")).unwrap();
        let dl_sha = sha256_hex(&dl_bytes);
        assert_eq!(dl_sha, expected_sha);

        sess.dispose();
        tokio::time::timeout(Duration::from_secs(3), async {
            while shared.active_clients.load(Ordering::Acquire) > 0 {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("client disconnected cleanly");

        // 4. Knock-to-Connect over QUIC: Approve succeeds; Deny delivers exact reason
        shared.set_require_approval_to_connect(true);
        let knock_sess = DesktopSession::new(
            make_host(NativeTransportMode::Quic, token.clone(), None),
            None,
            None,
        );
        let knock_id = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let pending = shared.pending_knocks_snapshot();
                if let Some(k) = pending.first() {
                    break k.knock_id;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("QUIC knock queued");
        assert!(shared.respond_to_pending_knock(knock_id, true));
        tokio::time::timeout(Duration::from_secs(5), async {
            while !knock_sess.get_info().connected {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("QUIC knock approved & connected");
        assert_eq!(
            knock_sess.get_info().active_transport,
            Some(ActiveTransportKind::Quic)
        );
        knock_sess.dispose();
        tokio::time::timeout(Duration::from_secs(3), async {
            while shared.active_clients.load(Ordering::Acquire) > 0 {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("knock client disconnected");

        // Knock Deny over QUIC
        {
            let (handle, mut ev_rx) =
                versyxdesk_core::desktop::direct_native::connect_direct_native(make_host(
                    NativeTransportMode::Quic,
                    token.clone(),
                    None,
                ));
            let deny_id = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let pending = shared.pending_knocks_snapshot();
                    if let Some(k) = pending.first() {
                        break k.knock_id;
                    }
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            })
            .await
            .expect("deny knock queued");
            assert!(shared.respond_to_pending_knock(deny_id, false));
            let err_msg = tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(ev) = ev_rx.recv().await {
                    if let versyxdesk_core::desktop::direct_native::DirectNativeEvent::Error(e) = ev
                    {
                        return e;
                    }
                }
                panic!("expected deny error");
            })
            .await
            .expect("deny error received");
            assert!(
                err_msg.contains("denied by host owner"),
                "expected exact knock deny message over QUIC, got: {err_msg}"
            );
            handle.close();
        }
        shared.set_require_approval_to_connect(false);
        *shared.pending_knocks.lock().unwrap() = PendingKnockManager::default();

        // 5. Authenticated raw client sending disallowed Ping on Input uni lane -> QUIC_ERR_DISALLOWED_MESSAGE
        {
            let (ep, conn) = connect_quic_peer("127.0.0.1", port, Duration::from_secs(5))
                .await
                .unwrap();
            let (mut c_send, mut c_recv) = conn.open_bi().await.unwrap();
            write_lane_header(&mut c_send, QuicLaneId::Control).await.unwrap();
            let NativeMessage::ServerHello(h) = read_native_message(&mut c_recv).await.unwrap()
            else {
                panic!("expected ServerHello");
            };
            let cn = [0x5Au8; 32];
            let hm = compute_client_auth_hmac(&token, &cert_sha256, &h.nonce, &cn);
            write_native_message(
                &mut c_send,
                &NativeMessage::ClientAuth(ClientAuthPayload {
                    hmac_sha256: hm,
                    client_nonce: cn,
                    client_name: "Smuggler".into(),
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
            let NativeMessage::AuthResult(ar) = read_native_message(&mut c_recv).await.unwrap()
            else {
                panic!("expected AuthResult");
            };
            assert!(ar.ok);
            let mut bad_input = conn.open_uni().await.unwrap();
            write_lane_header(&mut bad_input, QuicLaneId::Input).await.unwrap();
            write_native_message(&mut bad_input, &NativeMessage::Ping(999))
                .await
                .unwrap();
            let close_err = tokio::time::timeout(Duration::from_secs(3), conn.closed())
                .await
                .expect("host closed lane smuggler");
            assert!(
                matches!(
                    close_err,
                    QuicConnectionError::ApplicationClosed(ref frame)
                        if frame.error_code == QuicVarInt::from_u32(QUIC_ERR_DISALLOWED_MESSAGE)
                ),
                "expected QUIC_ERR_DISALLOWED_MESSAGE, got {close_err:?}"
            );
            ep.close(QuicVarInt::from_u32(0), b"done");
        }
        tokio::time::timeout(Duration::from_secs(3), async {
            while shared.active_clients.load(Ordering::Acquire) > 0 {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("smuggler cleaned up");

        // 6. Dynamic `allow_quic = false` toggle stops UDP listener; Auto falls back cleanly to TCP,
        //    and explicit Quic mode fails closed!
        shared.set_allow_quic(false);
        tokio::time::timeout(Duration::from_secs(3), async {
            while shared.quic_active.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("QUIC listener stopped on toggle");

        let fallback_sess = DesktopSession::new(
            make_host(NativeTransportMode::Auto, token.clone(), None),
            None,
            None,
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            while !fallback_sess.get_info().connected {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("Auto mode seamlessly fell back to TCP when QUIC disabled");
        assert_eq!(
            fallback_sess.get_info().active_transport,
            Some(ActiveTransportKind::Tcp)
        );
        fallback_sess.dispose();

        // Explicit Quic mode fails closed when UDP listener is off
        {
            let (handle, mut ev_rx) =
                versyxdesk_core::desktop::direct_native::connect_direct_native(make_host(
                    NativeTransportMode::Quic,
                    token.clone(),
                    None,
                ));
            // Give a bounded timeout — QUIC-only must never connect over TCP
            let res = tokio::time::timeout(Duration::from_secs(12), async {
                while let Some(ev) = ev_rx.recv().await {
                    match ev {
                        versyxdesk_core::desktop::direct_native::DirectNativeEvent::Ready {
                            ..
                        } => panic!("Quic-only mode must never fall back to TCP!"),
                        versyxdesk_core::desktop::direct_native::DirectNativeEvent::Error(e) => {
                            return e;
                        }
                        _ => {}
                    }
                }
                String::from("closed")
            })
            .await;
            assert!(res.is_ok(), "Quic-only dial should fail cleanly");
            handle.close();
        }

        // Shutdown clean up
        let _ = host_sh_tx.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(3), tcp_task).await;
        if let Ok(Ok(Some(ep))) = tokio::time::timeout(Duration::from_secs(3), quic_task).await {
            ep.close(QuicVarInt::from_u32(0), b"test done");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn m16_phase2_quic_regressions_disconnect_notice_legacy_upload_rebind_knock_and_cli_persist()
    {
        use super::*;
        use versyxdesk_core::desktop::direct_native::{DirectNativeEvent, connect_direct_native};
        use versyxdesk_core::desktop::session_manager::{
            DesktopSession, is_non_recoverable_disconnect_error,
        };
        use versyxdesk_core::types::{
            ActiveTransportKind, HostConfig, HostProtocol, NativeTransportMode,
        };

        let test_nonce: u64 = rand::random();
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-host-m16-reg-{}-{test_nonce:016x}",
            std::process::id()
        ));
        let cfg_dir = tmp.join("cfg");
        let xfer_dir = tmp.join("transfers");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::create_dir_all(&xfer_dir).unwrap();

        // 1. CLI `--no-quic` / `--allow-quic` persistence via `load_or_create_host_config` (B4)
        let cfg_default =
            load_or_create_host_config(&cfg_dir, &parse_cli_args_from(std::iter::empty::<&str>()))
                .unwrap();
        assert!(cfg_default.allow_quic, "allow_quic should default to true");

        let cfg_off =
            load_or_create_host_config(&cfg_dir, &parse_cli_args_from(["--no-quic"])).unwrap();
        assert!(!cfg_off.allow_quic, "--no-quic must disable allow_quic");
        let cfg_reloaded_off =
            load_or_create_host_config(&cfg_dir, &parse_cli_args_from(std::iter::empty::<&str>()))
                .unwrap();
        assert!(
            !cfg_reloaded_off.allow_quic,
            "--no-quic must persist allowQuic=false to host.json across restarts"
        );

        let cfg_on =
            load_or_create_host_config(&cfg_dir, &parse_cli_args_from(["--allow-quic"])).unwrap();
        assert!(cfg_on.allow_quic, "--allow-quic must enable allow_quic");
        let cfg_reloaded_on =
            load_or_create_host_config(&cfg_dir, &parse_cli_args_from(std::iter::empty::<&str>()))
                .unwrap();
        assert!(
            cfg_reloaded_on.allow_quic,
            "--allow-quic must persist allowQuic=true to host.json across restarts"
        );

        // Start a dual-stack TCP + QUIC test host
        let (cert_der, key_der, public_fp) = load_or_generate_host_cert(&tmp).unwrap();
        let cert_sha256 = cert_sha256_bytes(&cert_der);
        let acceptor = TlsAcceptor::from(
            build_server_tls_config(cert_der.clone(), key_der.clone()).unwrap(),
        );
        let (listener, local_addr) = bind_loopback_tcp_with_free_udp().await;
        let port = local_addr.port();

        let mut shared_val = SharedHostState::new_test_fixture();
        shared_val.cert_sha256 = cert_sha256;
        shared_val.cert_fp = public_fp;
        shared_val.listen_port = port;
        shared_val.listen_addr = local_addr;
        shared_val.transfers_dir = xfer_dir.clone();
        shared_val.pause_screen.store(true, Ordering::Release);
        let (host_sh_tx, host_sh_rx) = watch::channel(false);
        shared_val.shutdown_tx = host_sh_tx.clone();
        let shared = Arc::new(shared_val);
        let token = shared.current_token();

        let quic_task = tokio::spawn(run_quic_server_loop(
            local_addr,
            cert_der,
            zeroize::Zeroizing::new(key_der),
            shared.clone(),
            host_sh_rx.clone(),
            false,
        ));
        let tcp_shared = shared.clone();
        let mut tcp_sh_rx = host_sh_rx.clone();
        let tcp_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tcp_sh_rx.changed() => {
                        if *tcp_sh_rx.borrow() {
                            break;
                        }
                    }
                    acc = listener.accept() => {
                        let Ok((stream, peer)) = acc else { break };
                        let Ok(permit) = tcp_shared.preauth_sem.clone().try_acquire_owned() else {
                            continue;
                        };
                        let a = acceptor.clone();
                        let s = tcp_shared.clone();
                        tokio::spawn(async move {
                            let _ = handle_client(stream, peer, a, s, permit).await;
                        });
                    }
                }
            }
        });

        tokio::time::timeout(Duration::from_secs(5), async {
            while !shared.quic_active.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("QUIC listener active");

        let make_host = |mode: NativeTransportMode, pw: String| HostConfig {
            id: format!("m16-reg-{:016x}", rand::random::<u64>()),
            name: "QUIC Reg Host".into(),
            description: None,
            protocol: HostProtocol::Native,
            hostname: "127.0.0.1".into(),
            port,
            username: None,
            password: Some(pw),
            domain: None,
            security: None,
            ignore_cert: Some(true),
            pinned_cert_sha256: None,
            width: Some(640),
            height: Some(480),
            dpi: Some(96),
            resize_method: None,
            monitor_preset: None,
            enable_wallpaper: None,
            enable_font_smoothing: None,
            enable_desktop_composition: None,
            enable_audio: Some(false),
            color_depth: None,
            saved_regions: None,
            guardrails: None,
            key_deck: None,
            tags: None,
            mac_address: None,
            wol_broadcast: None,
            ssh_tunnel: None,
            transport_mode: Some(mode),
            rdp_monitor_layout: None,
            rdp_drive_redirection: None,
            rdp_shared_dir: None,
            rdp_drive_read_only: None,
            created_at: String::new(),
            updated_at: String::new(),
        };

        // 2. Legacy `FileUpload` (`0x25` via `send_file`) over QUIC Bulk lane -> FileTransferAck { ok: true } (B1)
        {
            let (handle, mut ev_rx) =
                connect_direct_native(make_host(NativeTransportMode::Quic, token.clone()));
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(ev) = ev_rx.recv().await {
                    if let DirectNativeEvent::Ready {
                        active_transport, ..
                    } = ev
                    {
                        assert_eq!(active_transport, ActiveTransportKind::Quic);
                        break;
                    }
                }
            })
            .await
            .expect("QUIC ready for legacy upload");

            let legacy_payload = b"legacy-0x25-over-quic-bulk-ok".to_vec();
            handle.send_file("legacy-quic.txt".into(), legacy_payload.clone());
            let (ack_ok, ack_err) = tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(ev) = ev_rx.recv().await {
                    if let DirectNativeEvent::FileTransferAck {
                        filename,
                        ok,
                        error,
                        ..
                    } = ev
                        && filename == "legacy-quic.txt"
                    {
                        return (ok, error);
                    }
                }
                panic!("stream ended without legacy FileTransferAck");
            })
            .await
            .expect("legacy FileTransferAck over QUIC");
            assert!(ack_ok, "legacy FileUpload failed: {ack_err:?}");
            assert_eq!(
                std::fs::read(xfer_dir.join("legacy-quic.txt")).unwrap(),
                legacy_payload
            );

            // 3a. Host-initiated Owner Kick DisconnectNotice over QUIC while client is actively
            //     streaming 200 Hz mouse input on the QUIC Input lane (regression for B1/B2!)
            let kick_input_stop = Arc::new(AtomicBool::new(false));
            let kick_input_stop_c = kick_input_stop.clone();
            let kick_input_h = handle.clone();
            let kick_input_task = tokio::spawn(async move {
                let mut x = 10i32;
                while !kick_input_stop_c.load(Ordering::Relaxed) {
                    kick_input_h.send_mouse(x, 20, 0);
                    x = (x + 1) % 300;
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            });
            tokio::time::sleep(Duration::from_millis(40)).await;
            let cid = shared.connected_clients.lock().unwrap()[0].id;
            assert!(shared.disconnect_client(cid));
            let kick_err = tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(ev) = ev_rx.recv().await {
                    if let DirectNativeEvent::Error(e) = ev {
                        return e;
                    }
                }
                panic!("QUIC client closed without DisconnectNotice Error on Owner Kick");
            })
            .await
            .expect("Owner Kick DisconnectNotice over QUIC");
            kick_input_stop.store(true, Ordering::Relaxed);
            let _ = kick_input_task.await;
            assert!(
                kick_err.starts_with("Disconnected by host:")
                    && is_non_recoverable_disconnect_error(&kick_err),
                "expected non-recoverable DisconnectNotice on kick during active input, got: {kick_err:?}"
            );
            handle.close();
        }
        tokio::time::timeout(Duration::from_secs(3), async {
            while shared.active_clients.load(Ordering::Acquire) > 0 {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("kicked client cleaned up");

        // 3b. Host-initiated Token Rotation DisconnectNotice over QUIC (B2)
        let rotated_token = {
            let (handle, mut ev_rx) =
                connect_direct_native(make_host(NativeTransportMode::Quic, token.clone()));
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(ev) = ev_rx.recv().await {
                    if matches!(ev, DirectNativeEvent::Ready { .. }) {
                        break;
                    }
                }
            })
            .await
            .expect("QUIC ready for token rotate");

            let new_tok = shared.rotate_access_token().expect("rotate owner token");
            let rot_err = tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(ev) = ev_rx.recv().await {
                    if let DirectNativeEvent::Error(e) = ev {
                        return e;
                    }
                }
                panic!("QUIC client closed without DisconnectNotice Error on Token Rotate");
            })
            .await
            .expect("Token Rotate DisconnectNotice over QUIC");
            assert!(
                rot_err.starts_with("Disconnected by host:")
                    && is_non_recoverable_disconnect_error(&rot_err),
                "expected non-recoverable DisconnectNotice on token revoke, got: {rot_err:?}"
            );
            handle.close();
            new_tok
        };
        tokio::time::timeout(Duration::from_secs(3), async {
            while shared.active_clients.load(Ordering::Acquire) > 0 {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("revoked client cleaned up");

        // 4. `Auto` mode racing BOTH TCP + QUIC active while Knock-to-Connect is ON must create
        //    at most ONE PendingKnock entry (never duplicate knocks from transport race!)
        shared.set_require_approval_to_connect(true);
        {
            let sess = DesktopSession::new(
                make_host(NativeTransportMode::Auto, rotated_token.clone()),
                None,
                None,
            );
            let knock_id = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let pending = shared.pending_knocks_snapshot();
                    if !pending.is_empty() {
                        break pending[0].knock_id;
                    }
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            })
            .await
            .expect("single Auto knock queued");
            // Wait past the 150 ms Happy-Eyeballs stagger to confirm no second knock appears!
            tokio::time::sleep(Duration::from_millis(250)).await;
            let pending_after_stagger = shared.pending_knocks_snapshot();
            assert_eq!(
                pending_after_stagger.len(),
                1,
                "Auto race with TCP+QUIC active must produce strictly 1 PendingKnock, got: {pending_after_stagger:?}"
            );
            assert!(shared.respond_to_pending_knock(knock_id, true));
            tokio::time::timeout(Duration::from_secs(5), async {
                while !sess.get_info().connected {
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            })
            .await
            .expect("Auto knocked session connected");
            sess.dispose();
        }
        shared.set_require_approval_to_connect(false);
        *shared.pending_knocks.lock().unwrap() = PendingKnockManager::default();
        tokio::time::timeout(Duration::from_secs(3), async {
            while shared.active_clients.load(Ordering::Acquire) > 0 {
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("Auto knock session cleaned up");

        // 5. Rapid `allow_quic` toggle `true -> false -> true` while a QUIC client is connected
        //    must cleanly re-bind UDP without `WSAEADDRINUSE` and accept a fresh QUIC client (W1)
        {
            let (live_h, mut live_rx) =
                connect_direct_native(make_host(NativeTransportMode::Quic, rotated_token.clone()));
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(ev) = live_rx.recv().await {
                    if matches!(ev, DirectNativeEvent::Ready { .. }) {
                        break;
                    }
                }
            })
            .await
            .expect("QUIC client connected prior to toggle");

            shared.set_allow_quic(false);
            tokio::time::timeout(Duration::from_secs(3), async {
                while shared.quic_active.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("QUIC listener stopped on disable");
            live_h.close();

            // Immediately re-enable QUIC — must re-bind UDP cleanly without AddrInUse!
            shared.set_allow_quic(true);
            tokio::time::timeout(Duration::from_secs(4), async {
                while !shared.quic_active.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            })
            .await
            .expect("QUIC listener re-bound cleanly after rapid false->true toggle");

            // 3c. Fresh QUIC client connects after re-bind, then receives Host Shutdown
            //     DisconnectNotice (`allow_reconnect: true`) -> clean `Closed` with zero Error! (B2)
            let (sh_h, mut sh_rx) =
                connect_direct_native(make_host(NativeTransportMode::Quic, rotated_token.clone()));
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(ev) = sh_rx.recv().await {
                    if let DirectNativeEvent::Ready {
                        active_transport, ..
                    } = ev
                    {
                        assert_eq!(active_transport, ActiveTransportKind::Quic);
                        break;
                    }
                }
            })
            .await
            .expect("fresh QUIC client connected after re-bind");

            // Stream 200 Hz mouse input during HostShutdown to ensure active Input sends never
            // convert clean `Closed` into a spurious QUIC write Error (regression for B1!).
            let sh_input_stop = Arc::new(AtomicBool::new(false));
            let sh_input_stop_c = sh_input_stop.clone();
            let sh_input_h = sh_h.clone();
            let sh_input_task = tokio::spawn(async move {
                let mut x = 10i32;
                while !sh_input_stop_c.load(Ordering::Relaxed) {
                    sh_input_h.send_mouse(x, 40, 0);
                    x = (x + 1) % 300;
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            });
            tokio::time::sleep(Duration::from_millis(40)).await;
            shared.request_shutdown();
            let saw_clean_closed = tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(ev) = sh_rx.recv().await {
                    match ev {
                        DirectNativeEvent::Error(e) => {
                            panic!(
                                "HostShutdown (allow_reconnect=true) over QUIC must emit clean Closed, not Error: {e:?}"
                            );
                        }
                        DirectNativeEvent::Closed => return true,
                        _ => {}
                    }
                }
                false
            })
            .await
            .expect("Host Shutdown clean Closed over QUIC");
            sh_input_stop.store(true, Ordering::Relaxed);
            let _ = sh_input_task.await;
            assert!(
                saw_clean_closed,
                "expected clean Closed event on HostShutdown over QUIC"
            );
            sh_h.close();
        }

        let _ = tokio::time::timeout(Duration::from_secs(3), tcp_task).await;
        if let Ok(Ok(Some(ep))) = tokio::time::timeout(Duration::from_secs(3), quic_task).await {
            ep.close(QuicVarInt::from_u32(0), b"test done");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn tcp_reachability_probe_eof_is_clean_and_quic_client_close_flushes_immediately() {
        use super::*;
        use versyxdesk_core::desktop::direct_native::{DirectNativeEvent, connect_direct_native};
        use versyxdesk_core::types::{
            ActiveTransportKind, HostConfig, HostProtocol, NativeTransportMode,
        };

        let test_nonce: u64 = rand::random();
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-phase1-close-probe-{}-{test_nonce:016x}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let (cert_der, key_der, public_fp) = load_or_generate_host_cert(&tmp).unwrap();
        let cert_sha256 = cert_sha256_bytes(&cert_der);
        let cert_fp_hex: String = cert_sha256.iter().map(|b| format!("{b:02x}")).collect();
        let tls_cfg = build_server_tls_config(cert_der.clone(), key_der.clone()).unwrap();
        let acceptor = TlsAcceptor::from(tls_cfg);

        let (listener, addr) = bind_loopback_tcp_with_free_udp().await;
        let mut shared_val = SharedHostState::new_test_fixture();
        shared_val.cert_sha256 = cert_sha256;
        shared_val.cert_fp = public_fp;
        shared_val.listen_port = addr.port();
        shared_val.listen_addr = addr;
        shared_val.pause_screen.store(true, Ordering::Release);
        let (host_sh_tx, host_sh_rx) = watch::channel(false);
        shared_val.shutdown_tx = host_sh_tx;
        let shared = Arc::new(shared_val);
        let token = shared.current_token();
        shared.set_allow_quic(true);

        let preauth_sem = Arc::new(tokio::sync::Semaphore::new(8));
        let tcp_shared = shared.clone();
        let tcp_acc = acceptor.clone();
        let tcp_sem = preauth_sem.clone();
        let tcp_probe_ok = Arc::new(AtomicBool::new(false));
        let tcp_probe_ok_c = tcp_probe_ok.clone();
        let tcp_task = tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((stream, peer)) = listener.accept().await {
                    let permit = tcp_sem.clone().acquire_owned().await.unwrap();
                    let res = handle_client(stream, peer, tcp_acc.clone(), tcp_shared.clone(), permit).await;
                    if !tcp_probe_ok_c.load(Ordering::SeqCst) {
                        tcp_probe_ok_c.store(res.is_ok(), Ordering::SeqCst);
                    }
                }
            }
        });

        let quic_task = tokio::spawn(run_quic_server_loop(
            addr,
            cert_der,
            zeroize::Zeroizing::new(key_der),
            shared.clone(),
            host_sh_rx,
            false,
        ));
        tokio::time::timeout(Duration::from_secs(4), async {
            while !shared.quic_active.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("QUIC listener active");

        // 1. Bare TCP connect + immediate drop (Mission Control reachability probe) must return
        //    Ok(()) cleanly without incrementing auth failure lockout state.
        let probe_stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        drop(probe_stream);
        tokio::time::timeout(Duration::from_secs(3), async {
            while !tcp_probe_ok.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("bare TCP reachability probe EOF must return Ok(()) cleanly");
        assert!(
            shared
                .auth_limiter
                .lock()
                .unwrap()
                .check_locked(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST))
                .is_none()
        );

        // 1b. TCP client connect + close() + wait_closed_blocking() (off-thread) must flush
        //     TLS close_notify and drop host active_clients cleanly.
        let tcp_host_cfg = HostConfig {
            id: "phase1-tcp-close".into(),
            name: "Phase1-TCP".into(),
            description: None,
            protocol: HostProtocol::Native,
            hostname: "127.0.0.1".into(),
            port: addr.port(),
            username: None,
            password: Some(token.clone()),
            domain: None,
            security: None,
            ignore_cert: None,
            pinned_cert_sha256: Some(cert_fp_hex.clone()),
            mac_address: None,
            wol_broadcast: None,
            ssh_tunnel: None,
            transport_mode: Some(NativeTransportMode::Tcp),
            rdp_monitor_layout: None,
            rdp_drive_redirection: None,
            rdp_shared_dir: None,
            rdp_drive_read_only: None,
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
            saved_regions: None,
            guardrails: None,
            key_deck: None,
            tags: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let (tcp_handle, mut tcp_ev_rx) = connect_direct_native(tcp_host_cfg);
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(ev) = tcp_ev_rx.recv().await {
                if let DirectNativeEvent::Ready {
                    active_transport, ..
                } = ev
                {
                    assert_eq!(active_transport, ActiveTransportKind::Tcp);
                    break;
                }
            }
        })
        .await
        .expect("TCP client authenticated");
        assert_eq!(shared.active_clients.load(Ordering::SeqCst), 1);
        tcp_handle.close();
        let tcp_wait_handle = tcp_handle.clone();
        let tcp_closed = tokio::task::spawn_blocking(move || {
            tcp_wait_handle.wait_closed_blocking(Duration::from_secs(2))
        })
        .await
        .unwrap();
        assert!(tcp_closed, "wait_closed_blocking must complete promptly on TCP close()");
        tokio::time::timeout(Duration::from_secs(3), tcp_task)
            .await
            .expect("TCP handler finished cleanly")
            .expect("TCP task joined");
        assert_eq!(shared.active_clients.load(Ordering::SeqCst), 0);

        // 2. QUIC client connect + close() + wait_closed_async() must deliver CONNECTION_CLOSE so
        //    host drops active_clients back to 0 within < 2s (never stalling for 30s idle timeout).
        let host_cfg = HostConfig {
            id: "phase1-quic-close".into(),
            name: "Phase1-QUIC".into(),
            description: None,
            protocol: HostProtocol::Native,
            hostname: "127.0.0.1".into(),
            port: addr.port(),
            username: None,
            password: Some(token),
            domain: None,
            security: None,
            ignore_cert: None,
            pinned_cert_sha256: Some(cert_fp_hex),
            mac_address: None,
            wol_broadcast: None,
            ssh_tunnel: None,
            transport_mode: Some(NativeTransportMode::Quic),
            rdp_monitor_layout: None,
            rdp_drive_redirection: None,
            rdp_shared_dir: None,
            rdp_drive_read_only: None,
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
            saved_regions: None,
            guardrails: None,
            key_deck: None,
            tags: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let (handle, mut ev_rx) = connect_direct_native(host_cfg);
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(ev) = ev_rx.recv().await {
                if let DirectNativeEvent::Ready {
                    active_transport, ..
                } = ev
                {
                    assert_eq!(active_transport, ActiveTransportKind::Quic);
                    break;
                }
            }
        })
        .await
        .expect("QUIC client authenticated");
        assert_eq!(shared.active_clients.load(Ordering::SeqCst), 1);

        handle.close();
        assert!(
            handle.wait_closed_async(Duration::from_secs(2)).await,
            "DirectNativeHandle::wait_closed_async must complete promptly on close()"
        );
        tokio::time::timeout(Duration::from_secs(2), async {
            while shared.active_clients.load(Ordering::SeqCst) > 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("Host must observe QUIC client close immediately without 30s idle timeout");

        shared.request_shutdown();
        if let Ok(Ok(Some(ep))) = tokio::time::timeout(Duration::from_secs(3), quic_task).await {
            ep.close(QuicVarInt::from_u32(0), b"test done");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn m25_gamepad_policy_defaults_cli_flags_and_non_owner_token_clamping() {
        use crate::{
            SharedHostState, load_or_create_host_config, rejected_auth_result,
        };
        use versyxdesk_core::desktop::native_proto::{TokenPermissions, TokenRole};

        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-m25-policy-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // 1. Default host.json has allow_gamepad = false (strictly opt-in).
        let cli_def = parse_cli_args_from(std::iter::empty::<String>());
        let cfg_def = load_or_create_host_config(&tmp, &cli_def).unwrap();
        assert!(!cfg_def.allow_gamepad);

        // 2. --allow-gamepad persists true; --no-gamepad turns it back off.
        let cli_on = parse_cli_args_from(["--allow-gamepad"]);
        let cfg_on = load_or_create_host_config(&tmp, &cli_on).unwrap();
        assert!(cfg_on.allow_gamepad);

        let cli_off = parse_cli_args_from(["--no-gamepad"]);
        let cfg_off = load_or_create_host_config(&tmp, &cli_off).unwrap();
        assert!(!cfg_off.allow_gamepad);

        // 3. Defense-in-depth: create_scoped_token unconditionally clamps allow_gamepad = false
        //    on non-Owner roles even if the caller tries to set it true.
        let shared = SharedHostState::new_test_fixture();
        let mut greedy_perms = TokenPermissions::owner();
        assert!(greedy_perms.allow_gamepad);
        let (ai_tok, _) = shared
            .create_scoped_token("Agent".into(), TokenRole::AiAgent, greedy_perms, None, None)
            .unwrap();
        assert!(!ai_tok.permissions.allow_gamepad);
        let (guest_tok, _) = shared
            .create_scoped_token(
                "Guest".into(),
                TokenRole::SupportGuest,
                greedy_perms,
                None,
                None,
            )
            .unwrap();
        assert!(!guest_tok.permissions.allow_gamepad);
        greedy_perms.allow_gamepad = true;
        let (custom_tok, _) = shared
            .create_scoped_token("Custom".into(), TokenRole::Custom, greedy_perms, None, None)
            .unwrap();
        assert!(!custom_tok.permissions.allow_gamepad);

        // 4. Rejected AuthResult leaks zero M25 post-auth metadata.
        let rej = rejected_auth_result("Denied".into());
        assert!(!rej.ok);
        assert!(!rej.touch_input_supported);
        assert!(!rej.gamepad_supported);
        assert!(!rej.gamepad_allowed);
        assert!(!rej.gamepad_driver_available);
        assert!(!rej.mobile_abr_supported);

        // 5. GamepadWorkerHandle::shutdown permanently closes the worker (never respawns on late enqueue).
        let worker = crate::GamepadWorkerHandle::new();
        worker.shutdown();
        let (ctrl_tx, _ctrl_rx) = tokio::sync::mpsc::channel(4);
        assert!(!worker.enqueue(
            &shared.gamepad_manager,
            crate::GamepadDispatchCmd {
                client_id: 1,
                session_alive: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
                allow_gamepad: shared.allow_gamepad.clone(),
                allow_input: shared.allow_input.clone(),
                event: versyxdesk_core::desktop::native_proto::GamepadEventPayload {
                    slot: 0,
                    connected: true,
                    ..Default::default()
                },
                ctrl_tx,
                ui_notify: shared.ui_notify.clone(),
            },
        ));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn m25_tls13_loopback_enforces_owner_only_gamepad_human_only_touch_and_zero_preauth_leak()
    {
        use crate::{SharedHostState, handle_client};
        use rand::RngCore;
        use std::sync::Arc;
        use std::time::Duration;
        use tokio::net::{TcpListener, TcpStream};
        use tokio_rustls::TlsAcceptor;
        use versyxdesk_core::desktop::native_proto::{
            ClientAuthPayload, GamepadErrorCode, GamepadEventPayload, NATIVE_PROTOCOL_VERSION,
            NativeMessage, TokenPermissions, TokenRole, build_client_tls_config,
            build_server_tls_config, cert_sha256_bytes, compute_client_auth_hmac,
            load_or_generate_host_cert, read_native_message, write_native_message,
        };

        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-m25-loopback-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let (cert_der, key_der, _cert_fp_display) = load_or_generate_host_cert(&tmp).unwrap();
        let cert_sha = cert_sha256_bytes(&cert_der);
        let tls_cfg = build_server_tls_config(cert_der, key_der).unwrap();
        let acceptor = TlsAcceptor::from(tls_cfg);

        let mut shared_raw = SharedHostState::new_test_fixture();
        shared_raw.cert_sha256 = cert_sha;
        let shared = Arc::new(shared_raw);
        let owner_token = shared.current_token();
        let (ai_tok, _) = shared
            .create_scoped_token(
                "AI".into(),
                TokenRole::AiAgent,
                TokenPermissions::for_role(TokenRole::AiAgent),
                None,
                None,
            )
            .unwrap();
        let mut guest_perms = TokenPermissions::for_role(TokenRole::SupportGuest);
        guest_perms.require_approval = false;
        let (guest_tok, _) = shared
            .create_scoped_token(
                "Guest".into(),
                TokenRole::SupportGuest,
                guest_perms,
                None,
                None,
            )
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let client_tls = build_client_tls_config();
        let connector = tokio_rustls::TlsConnector::from(client_tls);

        #[allow(clippy::too_many_arguments)]
        async fn run_handshake(
            secret: String,
            name: &'static str,
            addr: std::net::SocketAddr,
            cert_sha: [u8; 32],
            listener_ref: &TcpListener,
            acceptor_ref: &TlsAcceptor,
            shared_ref: &Arc<SharedHostState>,
            connector_ref: &tokio_rustls::TlsConnector,
        ) -> (
            tokio_rustls::client::TlsStream<TcpStream>,
            versyxdesk_core::desktop::native_proto::AuthResultPayload,
        ) {
            let acceptor_c = acceptor_ref.clone();
            let shared_c = shared_ref.clone();
            let connector_c = connector_ref.clone();
            let server_fut = async move {
                let (sock, peer) = listener_ref.accept().await.unwrap();
                let permit = shared_c.preauth_sem.clone().try_acquire_owned().unwrap();
                tokio::spawn(async move {
                    let _ = handle_client(sock, peer, acceptor_c, shared_c, permit).await;
                });
            };
            let client_fut = async move {
                let tcp = TcpStream::connect(addr).await.unwrap();
                let server_name =
                    rustls::pki_types::ServerName::try_from("localhost".to_string()).unwrap();
                let mut tls = connector_c.connect(server_name, tcp).await.unwrap();
                let hello = match read_native_message(&mut tls).await.unwrap() {
                    NativeMessage::ServerHello(h) => h,
                    other => panic!("expected ServerHello, got {other:?}"),
                };
                assert_eq!(hello.version, NATIVE_PROTOCOL_VERSION);

                let mut client_nonce = [0u8; 32];
                rand::rng().fill_bytes(&mut client_nonce);
                let hmac =
                    compute_client_auth_hmac(&secret, &cert_sha, &hello.nonce, &client_nonce);
                write_native_message(
                    &mut tls,
                    &NativeMessage::ClientAuth(ClientAuthPayload {
                        client_name: name.into(),
                        client_nonce,
                        hmac_sha256: hmac,
                        touch_input_capable: true,
                        gamepad_capable: true,
                        mobile_abr_capable: true,
                        video_h264_capable: true,
                        ..Default::default()
                    }),
                )
                .await
                .unwrap();

                let res = match read_native_message(&mut tls).await.unwrap() {
                    NativeMessage::AuthResult(r) => r,
                    other => panic!("expected AuthResult, got {other:?}"),
                };
                (tls, res)
            };
            let ((), out) = tokio::join!(server_fut, client_fut);
            out
        }

        // 1. Wrong token -> rejected AuthResult leaks ZERO M25 fields.
        let (_tls_bad, bad_res) = run_handshake(
            "VXD-WRONG-TOKEN-0000".into(),
            "Bad",
            addr,
            cert_sha,
            &listener,
            &acceptor,
            &shared,
            &connector,
        )
        .await;
        assert!(!bad_res.ok);
        assert!(!bad_res.touch_input_supported);
        assert!(!bad_res.gamepad_supported);
        assert!(!bad_res.gamepad_allowed);
        assert!(!bad_res.gamepad_driver_available);
        assert!(!bad_res.mobile_abr_supported);

        // 2. AI Agent scoped token -> touch_input_supported & gamepad_* MUST all be false!
        let (tls_ai, ai_res) = run_handshake(
            ai_tok.token.clone(),
            "AI-Client",
            addr,
            cert_sha,
            &listener,
            &acceptor,
            &shared,
            &connector,
        )
        .await;
        assert!(ai_res.ok);
        assert!(
            !ai_res.touch_input_supported,
            "AiAgent must never receive touch_input_supported"
        );
        assert!(
            !ai_res.gamepad_supported,
            "AiAgent must never receive gamepad_supported"
        );
        assert!(!ai_res.gamepad_allowed);
        assert!(!ai_res.gamepad_driver_available);
        drop(tls_ai);

        // 3. SupportGuest scoped token -> human touch allowed, but gamepad_* strictly Owner-only!
        let (tls_guest, guest_res) = run_handshake(
            guest_tok.token.clone(),
            "Guest-Client",
            addr,
            cert_sha,
            &listener,
            &acceptor,
            &shared,
            &connector,
        )
        .await;
        assert!(guest_res.ok);
        assert_eq!(guest_res.touch_input_supported, cfg!(target_os = "windows"));
        assert!(
            !guest_res.gamepad_supported,
            "SupportGuest must never receive gamepad_supported"
        );
        assert!(!guest_res.gamepad_allowed);
        assert!(!guest_res.gamepad_driver_available);
        drop(tls_guest);

        // 4. Primary Owner -> receives touch_input_supported, gamepad_supported, mobile_abr_supported;
        //    sending 0x3E GamepadEvent while allow_gamepad=false receives 0x4C GamepadStatus(PolicyDisabled).
        let (mut tls_owner, owner_res) = run_handshake(
            owner_token,
            "Owner-Mobile",
            addr,
            cert_sha,
            &listener,
            &acceptor,
            &shared,
            &connector,
        )
        .await;
        assert!(owner_res.ok);
        assert_eq!(owner_res.touch_input_supported, cfg!(target_os = "windows"));
        assert_eq!(owner_res.gamepad_supported, cfg!(target_os = "windows"));
        assert!(!owner_res.gamepad_allowed);
        assert_eq!(
            owner_res.mobile_abr_supported,
            owner_res.video_h264_supported || owner_res.video_hevc_supported
        );

        if cfg!(target_os = "windows") {
            write_native_message(
                &mut tls_owner,
                &NativeMessage::GamepadEvent(GamepadEventPayload {
                    slot: 0,
                    connected: true,
                    ..Default::default()
                }),
            )
            .await
            .unwrap();
            let got_gp_status = tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    if let NativeMessage::GamepadStatus(st) =
                        read_native_message(&mut tls_owner).await.unwrap()
                    {
                        break st;
                    }
                }
            })
            .await
            .expect("expected 0x4C GamepadStatus reply for Owner");
            assert!(!got_gp_status.allowed);
            assert_eq!(got_gp_status.code, Some(GamepadErrorCode::PolicyDisabled));
        }

        drop(tls_owner);
        shared.request_shutdown();
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
