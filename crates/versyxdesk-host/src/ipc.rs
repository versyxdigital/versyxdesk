use crate::SharedHostState;
use crate::audit::{MAX_SNAPSHOT_AUDIT_ENTRIES, SessionAuditEntry};
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::sync::watch;
use versyxdesk_core::desktop::discovery::{
    PairingAddressOption, PairingUri, format_pairing_uri, normalize_cert_fingerprint_hex,
};
use versyxdesk_core::desktop::native_proto::{
    HeadlessDisplayStatus, SupportChatEventPayload, TokenPermissions, TokenRole,
};
use versyxdesk_core::types::{ActiveTransportKind, MonitorInfo};

pub const CONTROL_PIPE_NAME: &str = r"\\.\pipe\VersyxDeskHostControl";
pub const DEFAULT_LOG_IPC_READ_BYTES: usize = 256 * 1024;
const MAX_LOG_IPC_READ_BYTES: usize = 256 * 1024;
const MAX_IPC_REQUEST_BYTES: usize = 16 * 1024;
const MAX_IPC_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionKind {
    Input,
    Clipboard,
    Files,
    Audio,
    UiAutomation,
    RemoteUpdate,
    Discovery,
    PowerActions,
    DisplayResize,
    PrivacyCurtain,
    RequireApproval,
    AttendedSupport,
    RemoteShell,
    FileBrowser,
    Gamepad,
    Quic,
    PauseScreen,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingKnockDto {
    pub knock_id: u64,
    pub client_name: String,
    pub peer: String,
    pub remaining_secs: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_role: Option<TokenRole>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedClientDto {
    pub id: u64,
    pub peer: String,
    pub client_name: String,
    pub connected_secs: u64,
    #[serde(default)]
    pub token_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_label: Option<String>,
    #[serde(default)]
    pub token_role: TokenRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<ActiveTransportKind>,
}

/// Non-secret metadata for an active scoped / expiring guest access token.
/// Raw token secrets NEVER appear in `HostSnapshot` and only cross IPC on explicit
/// `CreateScopedToken` or `CopyScopedTokenLink` requests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopedTokenDto {
    pub id: String,
    pub label: String,
    pub role: TokenRole,
    pub permissions: TokenPermissions,
    pub token_preview: String,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_uses: Option<u32>,
    #[serde(default)]
    pub use_count: u32,
    #[serde(default)]
    pub active_clients: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSnapshot {
    #[serde(default)]
    pub host_version: String,
    pub host_name: String,
    pub connect_ip: String,
    #[serde(default)]
    pub pairing_addresses: Vec<PairingAddressOption>,
    pub listen_port: u16,
    pub cert_fp: String,
    pub access_token: String,
    pub transfers_dir: String,
    pub log_path: String,
    pub fps: u32,
    pub monitors: Vec<MonitorInfo>,
    pub allow_input: bool,
    pub allow_clipboard: bool,
    pub allow_files: bool,
    #[serde(default = "default_true")]
    pub allow_audio: bool,
    #[serde(default = "default_true")]
    pub allow_ui_automation: bool,
    #[serde(default)]
    pub allow_remote_update: bool,
    #[serde(default = "default_true")]
    pub allow_discovery: bool,
    #[serde(default)]
    pub allow_power_actions: bool,
    #[serde(default = "default_true")]
    pub shutdown_privilege_available: bool,
    #[serde(default)]
    pub allow_display_resize: bool,
    #[serde(default)]
    pub allow_privacy_curtain: bool,
    #[serde(default)]
    pub privacy_curtain_active: bool,
    #[serde(default)]
    pub privacy_curtain_local_input_locked: bool,
    #[serde(default)]
    pub require_approval_to_connect: bool,
    #[serde(default = "default_true")]
    pub allow_attended_support: bool,
    #[serde(default)]
    pub allow_remote_shell: bool,
    #[serde(default)]
    pub allow_file_browser: bool,
    #[serde(default)]
    pub allow_gamepad: bool,
    #[serde(default)]
    pub vigembus_installed: bool,
    #[serde(default)]
    pub active_gamepads: u32,
    #[serde(default = "default_true")]
    pub allow_quic: bool,
    #[serde(default)]
    pub quic_active: bool,
    #[serde(default)]
    pub active_shells: u32,
    #[serde(default)]
    pub annotations_active: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub support_chat_messages: Vec<SupportChatEventPayload>,
    #[serde(default)]
    pub support_chat_unread: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_knocks: Vec<PendingKnockDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headless_display: Option<HeadlessDisplayStatus>,
    #[serde(default)]
    pub remote_update_eligible: bool,
    #[serde(default)]
    pub listen_is_loopback: bool,
    #[serde(default)]
    pub listen_is_non_lan: bool,
    pub pause_screen: bool,
    pub running_as_service: bool,
    pub active_desktop: String,
    pub clients: Vec<ConnectedClientDto>,
    #[serde(default)]
    pub scoped_tokens: Vec<ScopedTokenDto>,
    #[serde(default)]
    pub recent_sessions: Vec<SessionAuditEntry>,
    #[serde(
        default,
        deserialize_with = "versyxdesk_core::i18n::deserialize_language_preference_or_default"
    )]
    pub language: versyxdesk_core::i18n::LanguagePreference,
}

fn is_non_lan_bind_addr(addr: std::net::SocketAddr) -> bool {
    !addr.ip().is_loopback()
        && !addr.ip().is_unspecified()
        && !matches!(
            addr.ip(),
            std::net::IpAddr::V4(v4)
                if versyxdesk_core::desktop::discovery::is_discoverable_lan_ipv4(v4)
        )
}

impl HostSnapshot {
    pub fn from_shared(shared: &SharedHostState) -> Self {
        let clients = shared
            .connected_clients_snapshot()
            .into_iter()
            .map(|c| ConnectedClientDto {
                id: c.id,
                peer: c.peer.to_string(),
                client_name: c.client_name,
                connected_secs: c.connected_at.elapsed().as_secs(),
                token_id: c.token_id,
                token_label: c.token_label,
                token_role: c.token_role,
                transport: Some(c.transport),
            })
            .collect();

        let active_desktop = shared
            .active_desktop_name
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "Default".to_string());

        let curtain_snap = shared.curtain_manager.snapshot();
        let (support_chat_messages, support_chat_unread) = shared.support_chat_snapshot();
        Self {
            host_version: env!("CARGO_PKG_VERSION").to_string(),
            host_name: shared.host_name.clone(),
            connect_ip: shared.current_connect_ip(),
            pairing_addresses: shared.pairing_addresses_snapshot(),
            listen_port: shared.listen_port,
            cert_fp: shared.cert_fp.clone(),
            access_token: shared.current_token(),
            transfers_dir: shared.current_transfers_dir().to_string_lossy().to_string(),
            log_path: shared.log_path.to_string_lossy().to_string(),
            fps: shared.fps,
            monitors: shared.monitors_snapshot(),
            allow_input: shared.allow_input.load(Ordering::Relaxed),
            allow_clipboard: shared.allow_clipboard.load(Ordering::Relaxed),
            allow_files: shared.allow_files.load(Ordering::Relaxed),
            allow_audio: shared.allow_audio.load(Ordering::Relaxed),
            allow_ui_automation: shared.allow_ui_automation.load(Ordering::Relaxed),
            allow_remote_update: shared.allow_remote_update.load(Ordering::Relaxed),
            allow_discovery: shared.allow_discovery.load(Ordering::Relaxed),
            allow_power_actions: shared.allow_power_actions.load(Ordering::Relaxed),
            shutdown_privilege_available: shared.shutdown_privilege_available,
            allow_display_resize: shared.allow_display_resize.load(Ordering::Relaxed),
            allow_privacy_curtain: shared.allow_privacy_curtain.load(Ordering::Relaxed),
            privacy_curtain_active: curtain_snap.active,
            privacy_curtain_local_input_locked: curtain_snap.local_input_locked,
            require_approval_to_connect: shared
                .require_approval_to_connect
                .load(Ordering::Relaxed),
            allow_attended_support: shared.allow_attended_support.load(Ordering::Relaxed),
            allow_remote_shell: shared.allow_remote_shell.load(Ordering::Relaxed),
            allow_file_browser: shared.allow_file_browser.load(Ordering::Relaxed),
            allow_gamepad: shared.allow_gamepad.load(Ordering::Relaxed),
            vigembus_installed: shared.gamepad_manager.driver_available(),
            active_gamepads: shared.gamepad_manager.active_count(),
            allow_quic: shared.allow_quic.load(Ordering::Relaxed),
            quic_active: shared.quic_active.load(Ordering::Relaxed),
            active_shells: shared.shell_registry.active_count(),
            annotations_active: shared.annotation_manager.is_active(),
            support_chat_messages,
            support_chat_unread,
            pending_knocks: shared.pending_knocks_snapshot(),
            headless_display: shared
                .headless_display
                .read()
                .ok()
                .map(|g| g.clone()),
            remote_update_eligible: shared.remote_update_eligible,
            listen_is_loopback: shared.listen_addr.ip().is_loopback(),
            listen_is_non_lan: is_non_lan_bind_addr(shared.listen_addr),
            pause_screen: shared.pause_screen.load(Ordering::Relaxed),
            running_as_service: shared.running_as_service,
            active_desktop,
            clients,
            scoped_tokens: shared.scoped_tokens_snapshot(),
            recent_sessions: shared.recent_audit_sessions_snapshot(MAX_SNAPSHOT_AUDIT_ENTRIES),
            language: shared.current_language(),
        }
    }

    pub fn connect_address(&self) -> String {
        if self.connect_ip.contains(':') && !self.connect_ip.starts_with('[') {
            format!("[{}]:{}", self.connect_ip, self.listen_port)
        } else {
            format!("{}:{}", self.connect_ip, self.listen_port)
        }
    }

    /// Formats a full 1-click `versyxdesk://pair?...` link containing the host address, port,
    /// display name, current Access Token, and pinned TLS SHA-256 certificate fingerprint.
    pub fn pairing_uri(&self) -> Result<String, String> {
        format_pairing_uri(&PairingUri {
            host: self.connect_ip.clone(),
            port: self.listen_port,
            name: Some(self.host_name.clone()),
            token: Some(self.access_token.clone()),
            fingerprint: normalize_cert_fingerprint_hex(&self.cert_fp),
            ..Default::default()
        })
    }

    /// Formats a QR-code `versyxdesk://pair?...` URI for a chosen host IP, token secret, and
    /// optional advisory scope metadata (`role`, `expires_at_unix`).
    ///
    /// Fails closed if the host's pinned TLS SHA-256 certificate fingerprint is missing or invalid
    /// so QR codes NEVER omit mandatory certificate pinning (`fp=`).
    pub fn qr_pairing_uri(
        &self,
        host_ip: &str,
        token: &str,
        role: Option<TokenRole>,
        expires_at_unix: Option<i64>,
    ) -> Result<String, String> {
        if token.trim().is_empty() {
            return Err("Host access token is unavailable for QR code pairing.".to_string());
        }
        let fp = normalize_cert_fingerprint_hex(&self.cert_fp).ok_or_else(|| {
            "Host TLS certificate fingerprint is unavailable for QR code pinning.".to_string()
        })?;
        format_pairing_uri(&PairingUri {
            host: host_ip.to_string(),
            port: self.listen_port,
            name: Some(self.host_name.clone()),
            token: Some(token.to_string()),
            fingerprint: Some(fp),
            role,
            expires_at_unix,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    GetState,
    SetPermission { kind: PermissionKind, value: bool },
    RotateToken,
    DisconnectAll,
    ClearAuditHistory,
    RespondKnock {
        knock_id: u64,
        approve: bool,
    },
    DisablePrivacyCurtain,
    ClearAnnotations,
    SendSupportChat {
        text: String,
    },
    ClearSupportChat,
    MarkSupportChatRead,
    CreateScopedToken {
        label: String,
        role: TokenRole,
        permissions: TokenPermissions,
        #[serde(default)]
        ttl_minutes: Option<u64>,
        #[serde(default)]
        max_uses: Option<u32>,
    },
    RevokeScopedToken {
        token_id: String,
    },
    CopyScopedTokenLink {
        token_id: String,
    },
    DisconnectClient {
        client_id: u64,
    },
    ReadLog {
        #[serde(default)]
        max_bytes: usize,
    },
    ClearLog,
    SetLanguage {
        language: versyxdesk_core::i18n::LanguagePreference,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpcResponse {
    State {
        snapshot: Box<HostSnapshot>,
        #[serde(default)]
        message: Option<String>,
    },
    PairingLink {
        snapshot: Box<HostSnapshot>,
        token_id: String,
        uri: String,
        token: String,
        #[serde(default)]
        message: Option<String>,
    },
    Log {
        content: String,
        path: String,
        truncated: bool,
    },
    Error {
        message: String,
    },
}

pub fn encode_framed_json<T: Serialize>(value: &T, max_bytes: usize) -> Result<Vec<u8>, String> {
    let body = serde_json::to_vec(value).map_err(|e| format!("IPC serialize failed: {e}"))?;
    if body.len() > max_bytes {
        return Err(format!(
            "IPC frame exceeds limit ({} bytes > {max_bytes} bytes)",
            body.len()
        ));
    }
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

#[cfg(test)]
pub fn decode_framed_json<T: for<'de> Deserialize<'de>>(
    buf: &[u8],
    max_bytes: usize,
) -> Result<T, String> {
    if buf.len() < 4 {
        return Err("Truncated IPC header".into());
    }
    let len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len == 0 || len > max_bytes {
        return Err(format!("Invalid IPC payload length: {len}"));
    }
    if buf.len() < 4 + len {
        return Err("Truncated IPC body".into());
    }
    serde_json::from_slice(&buf[4..4 + len]).map_err(|e| format!("IPC JSON decode failed: {e}"))
}

fn dispatch_ipc_request(shared: &SharedHostState, req: IpcRequest) -> IpcResponse {
    match req {
        IpcRequest::GetState => IpcResponse::State {
            snapshot: Box::new(HostSnapshot::from_shared(shared)),
            message: None,
        },
        IpcRequest::SetPermission { kind, value } => {
            match kind {
                PermissionKind::Input => shared.set_allow_input(value),
                PermissionKind::Clipboard => shared.set_allow_clipboard(value),
                PermissionKind::Files => shared.set_allow_files(value),
                PermissionKind::Audio => shared.set_allow_audio(value),
                PermissionKind::UiAutomation => shared.set_allow_ui_automation(value),
                PermissionKind::RemoteUpdate => shared.set_allow_remote_update(value),
                PermissionKind::Discovery => shared.set_allow_discovery(value),
                PermissionKind::PowerActions => shared.set_allow_power_actions(value),
                PermissionKind::DisplayResize => shared.set_allow_display_resize(value),
                PermissionKind::PrivacyCurtain => shared.set_allow_privacy_curtain(value),
                PermissionKind::RequireApproval => shared.set_require_approval_to_connect(value),
                PermissionKind::AttendedSupport => shared.set_allow_attended_support(value),
                PermissionKind::RemoteShell => shared.set_allow_remote_shell(value),
                PermissionKind::FileBrowser => shared.set_allow_file_browser(value),
                PermissionKind::Gamepad => shared.set_allow_gamepad(value),
                PermissionKind::Quic => shared.set_allow_quic(value),
                PermissionKind::PauseScreen => shared.set_pause_screen(value),
            }
            shared.ui_notify.notify_waiters();
            IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: None,
            }
        }
        IpcRequest::RotateToken => match shared.rotate_access_token() {
            Ok(_) => IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: Some("Rotated access token & saved".into()),
            },
            Err(err) => IpcResponse::Error {
                message: format!("Token rotate failed: {err}"),
            },
        },
        IpcRequest::DisconnectAll => {
            shared.disconnect_all_clients();
            IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: Some("Disconnected remote client(s)".into()),
            }
        }
        IpcRequest::ClearAuditHistory => match shared.clear_audit_history() {
            Ok(cleared) => IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: Some(if cleared {
                    "Cleared connection history".into()
                } else {
                    "No completed history to clear".into()
                }),
            },
            Err(err) => IpcResponse::Error {
                message: format!("Failed clearing connection history: {err}"),
            },
        },
        IpcRequest::RespondKnock { knock_id, approve } => {
            let handled = shared.respond_to_pending_knock(knock_id, approve);
            IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: Some(if !handled {
                    "Connection request already expired or cancelled".into()
                } else if approve {
                    "Approved incoming connection".into()
                } else {
                    "Denied incoming connection".into()
                }),
            }
        }
        IpcRequest::DisablePrivacyCurtain => {
            let disabled = shared.disable_privacy_curtain_now(
                "Privacy Curtain disabled by host owner.",
            );
            IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: Some(if disabled {
                    "Disabled Privacy Curtain".into()
                } else {
                    "Privacy Curtain is already off".into()
                }),
            }
        }
        IpcRequest::ClearAnnotations => {
            let cleared =
                shared.clear_annotations_now(Some("Annotations cleared by host owner.".into()));
            IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: Some(if cleared {
                    "Cleared on-screen annotations".into()
                } else {
                    "No active annotations to clear".into()
                }),
            }
        }
        IpcRequest::SendSupportChat { text } => match shared.send_host_support_chat(text) {
            Ok(_) => IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: None,
            },
            Err(err) => IpcResponse::Error { message: err },
        },
        IpcRequest::ClearSupportChat => {
            let cleared = shared.clear_support_chat();
            IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: Some(if cleared {
                    "Cleared support chat history".into()
                } else {
                    "Chat history is already empty".into()
                }),
            }
        }
        IpcRequest::MarkSupportChatRead => {
            shared.mark_support_chat_read();
            IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: None,
            }
        }
        IpcRequest::CreateScopedToken {
            label,
            role,
            permissions,
            ttl_minutes,
            max_uses,
        } => match shared.create_scoped_token(label, role, permissions, ttl_minutes, max_uses) {
            Ok((created, uri)) => IpcResponse::PairingLink {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                token_id: created.id,
                uri,
                token: created.token,
                message: Some(format!("Created scoped token \"{}\"", created.label)),
            },
            Err(err) => IpcResponse::Error { message: err },
        },
        IpcRequest::RevokeScopedToken { token_id } => match shared.revoke_scoped_token(&token_id) {
            Ok(revoked) => IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: Some(if revoked {
                    "Revoked scoped access token".into()
                } else {
                    "Scoped access token already revoked or expired".into()
                }),
            },
            Err(err) => IpcResponse::Error { message: err },
        },
        IpcRequest::CopyScopedTokenLink { token_id } => {
            match shared.scoped_token_pairing_uri(&token_id) {
                Ok((uri, token)) => IpcResponse::PairingLink {
                    snapshot: Box::new(HostSnapshot::from_shared(shared)),
                    token_id,
                    uri,
                    token,
                    message: Some("Copied scoped pairing link".into()),
                },
                Err(err) => IpcResponse::Error { message: err },
            }
        }
        IpcRequest::DisconnectClient { client_id } => {
            let disconnected = shared.disconnect_client(client_id);
            IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: Some(if disconnected {
                    "Disconnected client".into()
                } else {
                    "Client already disconnected".into()
                }),
            }
        }
        IpcRequest::ReadLog { max_bytes } => match read_log_tail(&shared.log_path, max_bytes) {
            Ok((content, truncated)) => IpcResponse::Log {
                content,
                path: shared.log_path.to_string_lossy().to_string(),
                truncated,
            },
            Err(err) => IpcResponse::Error {
                message: format!("Failed reading host log: {err}"),
            },
        },
        IpcRequest::ClearLog => match shared.clear_host_log() {
            Ok(()) => IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: Some("Cleared host log".into()),
            },
            Err(err) => IpcResponse::Error {
                message: format!("Failed clearing host log: {err}"),
            },
        },
        IpcRequest::SetLanguage { language } => match shared.set_language(language) {
            Ok(_) => IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: None,
            },
            Err(err) => IpcResponse::Error { message: err },
        },
    }
}

pub(crate) fn read_log_tail(path: &Path, max_bytes: usize) -> Result<(String, bool), String> {
    let cap = if max_bytes == 0 {
        DEFAULT_LOG_IPC_READ_BYTES
    } else {
        max_bytes.min(MAX_LOG_IPC_READ_BYTES)
    };
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok((String::new(), false));
        }
        Err(err) => return Err(err.to_string()),
    };
    let file_len = file
        .metadata()
        .map_err(|e| format!("metadata failed: {e}"))?
        .len();
    let truncated = file_len > cap as u64;
    if truncated {
        file.seek(SeekFrom::Start(file_len - cap as u64))
            .map_err(|e| format!("seek failed: {e}"))?;
    }
    let mut buf = Vec::with_capacity((file_len.min(cap as u64)) as usize);
    file.take(cap as u64)
        .read_to_end(&mut buf)
        .map_err(|e| format!("read failed: {e}"))?;

    let slice = if truncated {
        match buf.iter().position(|&b| b == b'\n') {
            Some(pos) if pos + 1 < buf.len() => &buf[pos + 1..],
            _ => {
                // Skip any leading UTF-8 continuation bytes (`10xxxxxx`) left by seeking into the
                // middle of a multi-byte character when no earlier newline was present.
                let start = buf
                    .iter()
                    .position(|&b| (b & 0xC0) != 0x80)
                    .unwrap_or(buf.len());
                &buf[start..]
            }
        }
    } else {
        &buf[..]
    };
    Ok((String::from_utf8_lossy(slice).into_owned(), truncated))
}

/// Spawns the local-only Windows Named Pipe server (`\\.\pipe\VersyxDeskHostControl`) so the
/// interactive user's GPUI Host Card can view status, copy/rotate the token, and toggle live
/// permissions while the streaming worker runs as `NT AUTHORITY\SYSTEM`.
pub fn spawn_ipc_server(shared: Arc<SharedHostState>, shutdown: watch::Receiver<bool>) {
    #[cfg(target_os = "windows")]
    {
        let rt_handle = tokio::runtime::Handle::try_current().ok();
        std::thread::Builder::new()
            .name("versyxdesk-host-ipc".into())
            .spawn(move || {
                win_pipe::run_server(shared, shutdown, rt_handle);
            })
            .ok();
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (shared, shutdown);
    }
}

/// Returns `true` if a live `VersyxDesk-Host` service/worker IPC pipe responds to `GetState`.
pub fn probe_service_ipc() -> Option<HostSnapshot> {
    match send_ipc_request(&IpcRequest::GetState) {
        Ok(IpcResponse::State { snapshot, .. }) => Some(*snapshot),
        _ => None,
    }
}

pub fn send_ipc_request(req: &IpcRequest) -> Result<IpcResponse, String> {
    #[cfg(target_os = "windows")]
    {
        win_pipe::client_roundtrip(req)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = req;
        Err("Named pipe IPC is only supported on Windows".into())
    }
}

#[cfg(target_os = "windows")]
mod win_pipe {
    use super::{
        CONTROL_PIPE_NAME, IpcRequest, IpcResponse, MAX_IPC_REQUEST_BYTES, MAX_IPC_RESPONSE_BYTES,
        dispatch_ipc_request, encode_framed_json,
    };
    use crate::SharedHostState;
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use tokio::sync::watch;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, ERROR_SUCCESS,
        GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
        SE_KERNEL_OBJECT,
    };
    use windows::Win32::Security::{
        IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        SECURITY_ATTRIBUTES, WinBuiltinAdministratorsSid, WinLocalSystemSid,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE,
        OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION,
        SECURITY_SQOS_PRESENT, WriteFile,
    };
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects, WaitForSingleObject,
    };
    use windows::core::{PCWSTR, w};

    const IPC_CONNECT_POLL_MS: u32 = 500;
    const IPC_IO_TIMEOUT_MS: u32 = 3_000;
    const IPC_DRAIN_TIMEOUT_MS: u32 = 1_000;

    struct OwnedEvent(HANDLE);

    // SAFETY: Win32 kernel Event handles are safe to signal, wait on, and close from any thread.
    unsafe impl Send for OwnedEvent {}
    unsafe impl Sync for OwnedEvent {}

    impl OwnedEvent {
        fn new_manual_reset() -> Result<Self, String> {
            unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
                .map(Self)
                .map_err(|e| format!("CreateEventW failed: {e}"))
        }

        fn handle(&self) -> HANDLE {
            self.0
        }

        fn signal(&self) {
            unsafe {
                let _ = SetEvent(self.0);
            }
        }
    }

    impl Drop for OwnedEvent {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn wait_overlapped_or_cancel(
        h: HANDLE,
        ov: &mut OVERLAPPED,
        event: HANDLE,
        timeout_ms: u32,
        op_label: &str,
    ) -> Result<u32, String> {
        let wait = unsafe { WaitForSingleObject(event, timeout_ms) };
        if wait == WAIT_OBJECT_0 {
            let mut transferred = 0u32;
            unsafe { GetOverlappedResult(h, ov, &mut transferred, false) }
                .map_err(|e| format!("Pipe {op_label} failed: {e}"))?;
            return Ok(transferred);
        }

        // Cancel pending kernel I/O and wait synchronously for completion BEFORE returning so the
        // stack-allocated OVERLAPPED and caller buffer are never touched after unwind/return.
        unsafe {
            let _ = CancelIoEx(h, Some(ov));
            let mut ignored = 0u32;
            let _ = GetOverlappedResult(h, ov, &mut ignored, true);
        }

        if wait == WAIT_TIMEOUT {
            Err(format!("Pipe {op_label} timed out after {timeout_ms}ms"))
        } else {
            Err(format!("Pipe {op_label} wait failed ({wait:?})"))
        }
    }

    fn read_exact_overlapped(h: HANDLE, buf: &mut [u8], timeout_ms: u32) -> Result<(), String> {
        let event = OwnedEvent::new_manual_reset()?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
        let mut offset = 0usize;

        while offset < buf.len() {
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(u32::MAX as u128) as u32;
            if remaining == 0 {
                return Err(format!("Pipe ReadFile timed out after {timeout_ms}ms"));
            }

            unsafe {
                let _ = ResetEvent(event.handle());
            }
            let mut ov = OVERLAPPED {
                hEvent: event.handle(),
                ..Default::default()
            };

            let read = match unsafe {
                ReadFile(h, Some(&mut buf[offset..]), None, Some(&mut ov))
            } {
                Ok(()) => {
                    let mut transferred = 0u32;
                    unsafe { GetOverlappedResult(h, &ov, &mut transferred, true) }
                        .map_err(|e| format!("Pipe ReadFile completion failed: {e}"))?;
                    transferred
                }
                Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                    wait_overlapped_or_cancel(h, &mut ov, event.handle(), remaining, "ReadFile")?
                }
                Err(e) => return Err(format!("Pipe ReadFile failed: {e}")),
            };

            if read == 0 {
                return Err("Pipe EOF".into());
            }
            offset += read as usize;
        }
        Ok(())
    }

    fn write_all_overlapped(h: HANDLE, mut buf: &[u8], timeout_ms: u32) -> Result<(), String> {
        let event = OwnedEvent::new_manual_reset()?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);

        while !buf.is_empty() {
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(u32::MAX as u128) as u32;
            if remaining == 0 {
                return Err(format!("Pipe WriteFile timed out after {timeout_ms}ms"));
            }

            unsafe {
                let _ = ResetEvent(event.handle());
            }
            let mut ov = OVERLAPPED {
                hEvent: event.handle(),
                ..Default::default()
            };

            let written = match unsafe { WriteFile(h, Some(buf), None, Some(&mut ov)) } {
                Ok(()) => {
                    let mut transferred = 0u32;
                    unsafe { GetOverlappedResult(h, &ov, &mut transferred, true) }
                        .map_err(|e| format!("Pipe WriteFile completion failed: {e}"))?;
                    transferred
                }
                Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                    wait_overlapped_or_cancel(h, &mut ov, event.handle(), remaining, "WriteFile")?
                }
                Err(e) => return Err(format!("Pipe WriteFile failed: {e}")),
            };

            if written == 0 {
                return Err("Pipe WriteFile wrote 0 bytes".into());
            }
            buf = &buf[written as usize..];
        }
        Ok(())
    }

    /// Bounded replacement for `FlushFileBuffers` on a named-pipe server: waits briefly for the
    /// client to finish reading the response and close its handle (`ERROR_BROKEN_PIPE`) without
    /// ever letting a non-reading client wedge the single-instance pipe indefinitely.
    fn wait_for_client_drain_or_close(pipe: HANDLE, timeout_ms: u32) {
        let Ok(event) = OwnedEvent::new_manual_reset() else {
            return;
        };
        let mut ov = OVERLAPPED {
            hEvent: event.handle(),
            ..Default::default()
        };
        let mut scratch = [0u8; 1];
        match unsafe { ReadFile(pipe, Some(&mut scratch), None, Some(&mut ov)) } {
            Ok(()) => {
                let mut ignored = 0u32;
                let _ = unsafe { GetOverlappedResult(pipe, &ov, &mut ignored, true) };
            }
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                let _ =
                    wait_overlapped_or_cancel(pipe, &mut ov, event.handle(), timeout_ms, "drain");
            }
            Err(e) if e.code() == ERROR_BROKEN_PIPE.to_hresult() => {}
            Err(_) => {}
        }
    }

    fn connect_named_pipe_overlapped(
        pipe: HANDLE,
        shutdown: &watch::Receiver<bool>,
        shutdown_event: Option<HANDLE>,
    ) -> Result<bool, String> {
        let event = OwnedEvent::new_manual_reset()?;
        let mut ov = OVERLAPPED {
            hEvent: event.handle(),
            ..Default::default()
        };

        match unsafe { ConnectNamedPipe(pipe, Some(&mut ov)) } {
            Ok(()) => Ok(true),
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => Ok(true),
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                loop {
                    if *shutdown.borrow() {
                        unsafe {
                            let _ = CancelIoEx(pipe, Some(&ov));
                            let mut ignored = 0u32;
                            let _ = GetOverlappedResult(pipe, &ov, &mut ignored, true);
                        }
                        return Ok(false);
                    }
                    let wait = if let Some(sh_ev) = shutdown_event {
                        let handles = [event.handle(), sh_ev];
                        unsafe { WaitForMultipleObjects(&handles, false, INFINITE) }
                    } else {
                        unsafe { WaitForSingleObject(event.handle(), IPC_CONNECT_POLL_MS) }
                    };
                    if wait == WAIT_OBJECT_0 {
                        let mut ignored = 0u32;
                        return unsafe { GetOverlappedResult(pipe, &ov, &mut ignored, false) }
                            .map(|()| true)
                            .map_err(|e| format!("ConnectNamedPipe completion failed: {e}"));
                    }
                    if shutdown_event.is_some() && wait == windows::Win32::Foundation::WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
                        unsafe {
                            let _ = CancelIoEx(pipe, Some(&ov));
                            let mut ignored = 0u32;
                            let _ = GetOverlappedResult(pipe, &ov, &mut ignored, true);
                        }
                        return Ok(false);
                    }
                    if wait != WAIT_TIMEOUT {
                        unsafe {
                            let _ = CancelIoEx(pipe, Some(&ov));
                            let mut ignored = 0u32;
                            let _ = GetOverlappedResult(pipe, &ov, &mut ignored, true);
                        }
                        return Err(format!("ConnectNamedPipe wait failed ({wait:?})"));
                    }
                }
            }
            Err(e) => Err(format!("ConnectNamedPipe failed: {e}")),
        }
    }

    fn read_framed_handle<T: for<'de> serde::Deserialize<'de>>(
        h: HANDLE,
        max_bytes: usize,
        timeout_ms: u32,
    ) -> Result<T, String> {
        let mut hdr = [0u8; 4];
        read_exact_overlapped(h, &mut hdr, timeout_ms)?;
        let len = u32::from_be_bytes(hdr) as usize;
        if len == 0 || len > max_bytes {
            return Err(format!("Invalid IPC payload size: {len}"));
        }
        let mut body = vec![0u8; len];
        read_exact_overlapped(h, &mut body, timeout_ms)?;
        serde_json::from_slice(&body).map_err(|e| format!("IPC decode error: {e}"))
    }

    pub(super) fn handle_pipe_client_with_timeout<F>(
        pipe: HANDLE,
        io_timeout_ms: u32,
        handler: F,
    ) -> Result<(), String>
    where
        F: FnOnce(IpcRequest) -> IpcResponse,
    {
        let req = read_framed_handle::<IpcRequest>(pipe, MAX_IPC_REQUEST_BYTES, io_timeout_ms)?;
        let resp = handler(req);
        let framed = encode_framed_json(&resp, MAX_IPC_RESPONSE_BYTES)?;
        write_all_overlapped(pipe, &framed, io_timeout_ms)?;
        wait_for_client_drain_or_close(pipe, io_timeout_ms.min(IPC_DRAIN_TIMEOUT_MS));
        Ok(())
    }

    pub(super) fn handle_pipe_client<F>(pipe: HANDLE, handler: F) -> Result<(), String>
    where
        F: FnOnce(IpcRequest) -> IpcResponse,
    {
        handle_pipe_client_with_timeout(pipe, IPC_IO_TIMEOUT_MS, handler)
    }

    pub fn run_server(
        shared: Arc<SharedHostState>,
        shutdown: watch::Receiver<bool>,
        rt_handle: Option<tokio::runtime::Handle>,
    ) {
        let wide_name = to_wide_null(CONTROL_PIPE_NAME);
        // Explicit SYSTEM owner (`O:SY`) + Protected local-only DACL (`D:P`):
        // SYSTEM (Full), Built-in Administrators (Full), Interactive console users (R/W).
        // Combined with PIPE_REJECT_REMOTE_CLIENTS so network logons are unconditionally denied.
        let sddl = w!("O:SYD:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)");

        let mut sd = PSECURITY_DESCRIPTOR::default();
        let sd_ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl,
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .is_ok()
        };
        if !sd_ok {
            tracing::warn!("Failed to build IPC named-pipe SDDL; falling back to default DACL");
        }

        let mut pipe_handle: Option<HANDLE> = None;

        // Bridge `shutdown: watch::Receiver<bool>` to an `Arc<OwnedEvent>` Win32 manual-reset
        // event so `ConnectNamedPipe` parks at 0 wakeups/sec (`INFINITE`) while idle. Prefer
        // reusing the host's Tokio runtime (zero extra thread/runtime); fall back to a dedicated
        // thread only when invoked outside Tokio, never signaling unless shutdown actually fires.
        let shutdown_ev = OwnedEvent::new_manual_reset().ok().map(Arc::new);
        let mut shutdown_task: Option<tokio::task::JoinHandle<()>> = None;
        let mut shutdown_bridge: Option<std::thread::JoinHandle<()>> = None;
        let mut bridge_active = false;
        if let Some(ref ev) = shutdown_ev {
            if let Some(rt) = rt_handle {
                let mut sh_rx = shutdown.clone();
                let ev_c = Arc::clone(ev);
                shutdown_task = Some(rt.spawn(async move {
                    while !*sh_rx.borrow() {
                        if sh_rx.changed().await.is_err() {
                            break;
                        }
                    }
                    ev_c.signal();
                }));
                bridge_active = true;
            } else if let Ok(fallback_rt) = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
            {
                let mut sh_rx = shutdown.clone();
                let ev_c = Arc::clone(ev);
                if let Ok(th) = std::thread::Builder::new()
                    .name("versyxdesk-ipc-shutdown".into())
                    .spawn(move || {
                        fallback_rt.block_on(async move {
                            while !*sh_rx.borrow() {
                                if sh_rx.changed().await.is_err() {
                                    break;
                                }
                            }
                        });
                        ev_c.signal();
                    })
                {
                    shutdown_bridge = Some(th);
                    bridge_active = true;
                }
            }
        }
        let shutdown_ev_handle = shutdown_ev
            .as_ref()
            .filter(|_| bridge_active)
            .map(|e| e.handle());

        while !*shutdown.borrow() {
            let pipe = match pipe_handle {
                Some(h) if !h.is_invalid() => h,
                _ => {
                    let sa = SECURITY_ATTRIBUTES {
                        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                        lpSecurityDescriptor: if sd_ok {
                            sd.0
                        } else {
                            std::ptr::null_mut::<c_void>()
                        },
                        bInheritHandle: false.into(),
                    };

                    // Claim exclusive first-instance ownership (`FILE_FLAG_FIRST_PIPE_INSTANCE`,
                    // `nMaxInstances = 1`), enable overlapped I/O for bounded timeouts/shutdown,
                    // and keep the handle open across connections so a local unprivileged process
                    // can never squat `\\.\pipe\VersyxDeskHostControl`.
                    let created = unsafe {
                        CreateNamedPipeW(
                            PCWSTR(wide_name.as_ptr()),
                            PIPE_ACCESS_DUPLEX
                                | FILE_FLAG_FIRST_PIPE_INSTANCE
                                | FILE_FLAG_OVERLAPPED,
                            PIPE_TYPE_BYTE
                                | PIPE_READMODE_BYTE
                                | PIPE_WAIT
                                | PIPE_REJECT_REMOTE_CLIENTS,
                            1,
                            64 * 1024,
                            64 * 1024,
                            500,
                            Some(&sa),
                        )
                    };

                    if created.is_invalid() {
                        std::thread::sleep(Duration::from_millis(300));
                        continue;
                    }
                    pipe_handle = Some(created);
                    created
                }
            };

            match connect_named_pipe_overlapped(pipe, &shutdown, shutdown_ev_handle) {
                Ok(true) if !*shutdown.borrow() => {
                    let _ = handle_pipe_client(pipe, |req| dispatch_ipc_request(&shared, req));
                    unsafe {
                        let _ = DisconnectNamedPipe(pipe);
                    }
                }
                Ok(_) => break,
                Err(_) => {
                    unsafe {
                        let _ = DisconnectNamedPipe(pipe);
                        let _ = CloseHandle(pipe);
                    }
                    pipe_handle = None;
                }
            }
        }

        if let Some(ev) = &shutdown_ev {
            ev.signal();
        }
        if let Some(task) = shutdown_task {
            task.abort();
        }
        if let Some(bridge) = shutdown_bridge {
            let _ = bridge.join();
        }

        if let Some(h) = pipe_handle.take()
            && !h.is_invalid()
        {
            unsafe {
                let _ = DisconnectNamedPipe(h);
                let _ = CloseHandle(h);
            }
        }

        if sd_ok && !sd.0.is_null() {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(sd.0)));
            }
        }
    }

    /// Verifies the connected control pipe is owned by `NT AUTHORITY\SYSTEM` (`S-1-5-18`) or
    /// `BUILTIN\Administrators` (`S-1-5-32-544`).
    ///
    /// Both SIDs are accepted because `LocalSystem`'s default `TokenOwner` on Windows is
    /// `BUILTIN\Administrators` (including legacy pre-0.1.5 service workers whose SDDL omitted
    /// `O:SY`), whereas standard users and unelevated split-token admins always own objects under
    /// their individual user SID (`S-1-5-21-...`) and cannot spoof either privileged SID.
    fn verify_pipe_owned_by_privileged_account(handle: HANDLE) -> Result<(), String> {
        unsafe {
            let mut owner_sid = PSID::default();
            let mut sd = PSECURITY_DESCRIPTOR::default();
            let err = GetSecurityInfo(
                handle,
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                Some(&mut owner_sid),
                None,
                None,
                None,
                Some(&mut sd),
            );
            let is_privileged = err == ERROR_SUCCESS
                && !owner_sid.0.is_null()
                && (IsWellKnownSid(owner_sid, WinLocalSystemSid).as_bool()
                    || IsWellKnownSid(owner_sid, WinBuiltinAdministratorsSid).as_bool());
            if !sd.0.is_null() {
                let _ = LocalFree(Some(HLOCAL(sd.0)));
            }
            if is_privileged {
                Ok(())
            } else {
                Err(
                    "Refusing IPC connection: control pipe is not owned by NT AUTHORITY\\SYSTEM or BUILTIN\\Administrators"
                        .into(),
                )
            }
        }
    }

    fn client_roundtrip_on_pipe_inner(
        pipe_name: &str,
        req: &IpcRequest,
        require_privileged_owner: bool,
    ) -> Result<IpcResponse, String> {
        let wide_name = to_wide_null(pipe_name);
        let framed = encode_framed_json(req, MAX_IPC_REQUEST_BYTES)?;
        // Prevent any rogue pipe server from impersonating the calling user/admin token, and use
        // overlapped I/O so client calls have bounded read/write timeouts.
        let open_flags = SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION | FILE_FLAG_OVERLAPPED;

        let handle = unsafe {
            match CreateFileW(
                PCWSTR(wide_name.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                open_flags,
                None,
            ) {
                Ok(h) => h,
                Err(_) => {
                    let _ = WaitNamedPipeW(PCWSTR(wide_name.as_ptr()), 500);
                    CreateFileW(
                        PCWSTR(wide_name.as_ptr()),
                        GENERIC_READ.0 | GENERIC_WRITE.0,
                        FILE_SHARE_NONE,
                        None,
                        OPEN_EXISTING,
                        open_flags,
                        None,
                    )
                    .map_err(|e| format!("Could not connect to VersyxDesk Host service: {e}"))?
                }
            }
        };

        let result = (|| {
            if require_privileged_owner {
                verify_pipe_owned_by_privileged_account(handle)?;
            }
            write_all_overlapped(handle, &framed, IPC_IO_TIMEOUT_MS)?;
            read_framed_handle::<IpcResponse>(handle, MAX_IPC_RESPONSE_BYTES, IPC_IO_TIMEOUT_MS)
        })();

        unsafe {
            let _ = CloseHandle(handle);
        }
        result
    }

    #[cfg(test)]
    pub(super) fn client_roundtrip_on_pipe(
        pipe_name: &str,
        req: &IpcRequest,
    ) -> Result<IpcResponse, String> {
        client_roundtrip_on_pipe_inner(pipe_name, req, false)
    }

    #[cfg(test)]
    pub(super) fn client_roundtrip_on_pipe_requiring_privileged(
        pipe_name: &str,
        req: &IpcRequest,
    ) -> Result<IpcResponse, String> {
        client_roundtrip_on_pipe_inner(pipe_name, req, true)
    }

    pub fn client_roundtrip(req: &IpcRequest) -> Result<IpcResponse, String> {
        client_roundtrip_on_pipe_inner(CONTROL_PIPE_NAME, req, true)
    }

    #[cfg(test)]
    pub(super) fn serve_one_test_connection<F>(
        pipe_name: &str,
        ready: std::sync::mpsc::Sender<()>,
        handler: F,
    ) -> Result<(), String>
    where
        F: FnOnce(IpcRequest) -> IpcResponse,
    {
        let wide_name = to_wide_null(pipe_name);
        let pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide_name.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64 * 1024,
                64 * 1024,
                500,
                None,
            )
        };
        if pipe.is_invalid() {
            return Err("CreateNamedPipeW failed in test".into());
        }
        let _ = ready.send(());

        let (_tx, shutdown_rx) = watch::channel(false);
        let res = match connect_named_pipe_overlapped(pipe, &shutdown_rx, None) {
            Ok(true) => handle_pipe_client(pipe, handler),
            Ok(false) => Err("ConnectNamedPipe cancelled in test".into()),
            Err(e) => Err(e),
        };
        unsafe {
            let _ = DisconnectNamedPipe(pipe);
            let _ = CloseHandle(pipe);
        }
        res
    }

    #[cfg(test)]
    pub(super) fn serve_two_test_connections_with_timeout<F>(
        pipe_name: &str,
        io_timeout_ms: u32,
        ready: std::sync::mpsc::Sender<()>,
        mut handler: F,
    ) -> (Result<(), String>, Result<(), String>)
    where
        F: FnMut(IpcRequest) -> IpcResponse,
    {
        let wide_name = to_wide_null(pipe_name);
        let pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide_name.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                64 * 1024,
                64 * 1024,
                500,
                None,
            )
        };
        if pipe.is_invalid() {
            return (
                Err("CreateNamedPipeW failed in test".into()),
                Err("CreateNamedPipeW failed in test".into()),
            );
        }
        let _ = ready.send(());

        let (_tx, shutdown_rx) = watch::channel(false);
        let first = match connect_named_pipe_overlapped(pipe, &shutdown_rx, None) {
            Ok(true) => handle_pipe_client_with_timeout(pipe, io_timeout_ms, &mut handler),
            Ok(false) => Err("cancelled".into()),
            Err(e) => Err(e),
        };
        unsafe {
            let _ = DisconnectNamedPipe(pipe);
        }

        let second = match connect_named_pipe_overlapped(pipe, &shutdown_rx, None) {
            Ok(true) => handle_pipe_client_with_timeout(pipe, io_timeout_ms, &mut handler),
            Ok(false) => Err("cancelled".into()),
            Err(e) => Err(e),
        };
        unsafe {
            let _ = DisconnectNamedPipe(pipe);
            let _ = CloseHandle(pipe);
        }
        (first, second)
    }

    #[cfg(test)]
    pub(super) fn open_stalled_test_client(pipe_name: &str) -> Result<HANDLE, String> {
        let wide_name = to_wide_null(pipe_name);
        unsafe {
            let _ = WaitNamedPipeW(PCWSTR(wide_name.as_ptr()), 1000);
            CreateFileW(
                PCWSTR(wide_name.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
            .map_err(|e| format!("stalled test CreateFileW failed: {e}"))
        }
    }

    #[cfg(test)]
    pub(super) fn close_test_handle(handle: HANDLE) {
        unsafe {
            let _ = CloseHandle(handle);
        }
    }

    #[cfg(test)]
    pub(super) fn write_raw_to_test_pipe(pipe_name: &str, raw: &[u8]) -> Result<(), String> {
        let wide_name = to_wide_null(pipe_name);
        let handle = unsafe {
            let _ = WaitNamedPipeW(PCWSTR(wide_name.as_ptr()), 1000);
            CreateFileW(
                PCWSTR(wide_name.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
            .map_err(|e| format!("test CreateFileW failed: {e}"))?
        };
        let res = write_all_overlapped(handle, raw, IPC_IO_TIMEOUT_MS);
        unsafe {
            let _ = CloseHandle(handle);
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_request_frame_roundtrip() {
        let req = IpcRequest::SetPermission {
            kind: PermissionKind::PauseScreen,
            value: true,
        };
        let bytes = encode_framed_json(&req, MAX_IPC_REQUEST_BYTES).expect("encode");
        let decoded: IpcRequest =
            decode_framed_json(&bytes, MAX_IPC_REQUEST_BYTES).expect("decode");
        match decoded {
            IpcRequest::SetPermission { kind, value } => {
                assert_eq!(kind, PermissionKind::PauseScreen);
                assert!(value);
            }
            other => panic!("unexpected variant: {other:?}"),
        }

        let audio_req = IpcRequest::SetPermission {
            kind: PermissionKind::Audio,
            value: false,
        };
        let abytes = encode_framed_json(&audio_req, MAX_IPC_REQUEST_BYTES).expect("encode audio");
        let adec: IpcRequest =
            decode_framed_json(&abytes, MAX_IPC_REQUEST_BYTES).expect("decode audio");
        match adec {
            IpcRequest::SetPermission { kind, value } => {
                assert_eq!(kind, PermissionKind::Audio);
                assert!(!value);
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn ipc_rejects_oversized_or_zero_frame_and_enforces_split_limits() {
        assert!(decode_framed_json::<IpcRequest>(&[0, 0, 0, 0], MAX_IPC_REQUEST_BYTES).is_err());
        assert!(
            decode_framed_json::<IpcRequest>(&[0xFF, 0xFF, 0xFF, 0xFF], MAX_IPC_REQUEST_BYTES)
                .is_err()
        );

        // Request cap (16 KiB) rejects payloads exceeding MAX_IPC_REQUEST_BYTES.
        let over_req_len = ((MAX_IPC_REQUEST_BYTES + 1) as u32).to_be_bytes();
        assert!(decode_framed_json::<IpcRequest>(&over_req_len, MAX_IPC_REQUEST_BYTES).is_err());

        // Response cap (2 MiB) accepts large log responses that exceed the 16 KiB request cap.
        let big_log = IpcResponse::Log {
            content: "x".repeat(DEFAULT_LOG_IPC_READ_BYTES),
            path: r"C:\ProgramData\VersyxDesk-Host\host.log".into(),
            truncated: true,
        };
        assert!(encode_framed_json(&big_log, MAX_IPC_REQUEST_BYTES).is_err());
        let encoded = encode_framed_json(&big_log, MAX_IPC_RESPONSE_BYTES).expect("encode 256 KiB");
        let decoded: IpcResponse =
            decode_framed_json(&encoded, MAX_IPC_RESPONSE_BYTES).expect("decode 256 KiB");
        match decoded {
            IpcResponse::Log { content, .. } => assert_eq!(content.len(), DEFAULT_LOG_IPC_READ_BYTES),
            other => panic!("unexpected variant: {other:?}"),
        }

        // Response cap rejects payloads over MAX_IPC_RESPONSE_BYTES.
        let over_resp_len = ((MAX_IPC_RESPONSE_BYTES + 1) as u32).to_be_bytes();
        assert!(decode_framed_json::<IpcResponse>(&over_resp_len, MAX_IPC_RESPONSE_BYTES).is_err());
    }

    #[test]
    fn ipc_read_log_frame_roundtrip() {
        let req = IpcRequest::ReadLog { max_bytes: 8192 };
        let bytes = encode_framed_json(&req, MAX_IPC_REQUEST_BYTES).expect("encode req");
        let decoded: IpcRequest =
            decode_framed_json(&bytes, MAX_IPC_REQUEST_BYTES).expect("decode req");
        assert!(matches!(decoded, IpcRequest::ReadLog { max_bytes: 8192 }));

        let resp = IpcResponse::Log {
            content: "line 1\nline 2\n".into(),
            path: r"C:\ProgramData\VersyxDesk-Host\host.log".into(),
            truncated: true,
        };
        let rbytes = encode_framed_json(&resp, MAX_IPC_RESPONSE_BYTES).expect("encode resp");
        let rdec: IpcResponse =
            decode_framed_json(&rbytes, MAX_IPC_RESPONSE_BYTES).expect("decode resp");
        match rdec {
            IpcResponse::Log {
                content,
                path,
                truncated,
            } => {
                assert_eq!(content, "line 1\nline 2\n");
                assert!(path.ends_with("host.log"));
                assert!(truncated);
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn read_log_tail_handles_missing_small_and_truncated_files() {
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-ipc-log-basic-{}.log",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);

        let (empty, trunc) = read_log_tail(&tmp, 128).expect("missing file ok");
        assert!(empty.is_empty());
        assert!(!trunc);

        std::fs::write(&tmp, "alpha\nbeta\ngamma\n").expect("write small");
        let (small, trunc) = read_log_tail(&tmp, 128).expect("small file ok");
        assert_eq!(small, "alpha\nbeta\ngamma\n");
        assert!(!trunc);

        let mut big = String::new();
        for i in 0..40 {
            big.push_str(&format!("2026-12-10T00:00:{i:02}Z INFO entry-{i:02}\n"));
        }
        std::fs::write(&tmp, &big).expect("write big");
        let (tail, trunc) = read_log_tail(&tmp, 120).expect("truncated file ok");
        assert!(trunc);
        assert!(tail.ends_with("entry-39\n"));
        assert!(tail.starts_with("2026-12-10T"));

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn read_log_tail_handles_zero_and_clamps_above_max_bytes() {
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-ipc-log-cap-{}.log",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);

        // Small file with max_bytes == 0 defaults to DEFAULT_LOG_IPC_READ_BYTES (not truncated).
        std::fs::write(&tmp, "short-line\n").expect("write short");
        let (small, trunc) = read_log_tail(&tmp, 0).expect("zero max_bytes small");
        assert_eq!(small, "short-line\n");
        assert!(!trunc);

        // File larger than MAX_LOG_IPC_READ_BYTES (256 KiB).
        let line = "2026-12-10T00:00:00Z INFO padding-entry-0123456789abcdef\n";
        let repeats = (MAX_LOG_IPC_READ_BYTES / line.len()) + 200;
        let mut oversized = String::with_capacity(repeats * line.len() + 32);
        for _ in 0..repeats {
            oversized.push_str(line);
        }
        oversized.push_str("2026-12-10T00:00:59Z INFO final-line\n");
        std::fs::write(&tmp, &oversized).expect("write oversized");

        // max_bytes == 0 uses DEFAULT_LOG_IPC_READ_BYTES.
        let (tail_zero, trunc_zero) = read_log_tail(&tmp, 0).expect("zero max_bytes big");
        assert!(trunc_zero);
        assert!(tail_zero.len() <= DEFAULT_LOG_IPC_READ_BYTES);
        assert!(tail_zero.ends_with("final-line\n"));

        // max_bytes > MAX_LOG_IPC_READ_BYTES is clamped to MAX_LOG_IPC_READ_BYTES.
        let (tail_clamped, trunc_clamped) =
            read_log_tail(&tmp, MAX_LOG_IPC_READ_BYTES * 8).expect("clamped max_bytes");
        assert!(trunc_clamped);
        assert!(tail_clamped.len() <= MAX_LOG_IPC_READ_BYTES);
        assert!(tail_clamped.ends_with("final-line\n"));

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn read_log_tail_handles_truncated_multibyte_utf8_boundaries() {
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-ipc-log-utf8-{}.log",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);

        // 1. Single-line file with 4-byte UTF-8 emojis (no interior newlines).
        //    Pick a cap that lands in the middle of a 4-byte sequence (not a multiple of 4).
        let single_line = "🚀".repeat(20); // 80 bytes
        std::fs::write(&tmp, &single_line).expect("write single-line utf8");
        for cap in [13usize, 14, 15, 17, 18, 19] {
            let (tail, trunc) = read_log_tail(&tmp, cap).expect("single-line utf8 tail");
            assert!(trunc);
            assert!(
                !tail.contains('\u{FFFD}'),
                "unexpected replacement char for cap={cap}: {tail:?}"
            );
            assert!(!tail.is_empty());
            assert!(tail.chars().all(|c| c == '🚀'));
        }

        // 1b. Single-line file with trailing '\n' split mid-emoji (no earlier '\n' in slice).
        let single_line_nl = format!("{}\n", "🚀".repeat(20)); // 81 bytes
        std::fs::write(&tmp, &single_line_nl).expect("write single-line utf8 with nl");
        for cap in [14usize, 15, 16, 18] {
            let (tail, trunc) = read_log_tail(&tmp, cap).expect("single-line nl utf8 tail");
            assert!(trunc);
            assert!(
                !tail.contains('\u{FFFD}'),
                "unexpected replacement char for nl cap={cap}: {tail:?}"
            );
            assert!(tail.ends_with('\n'));
            assert!(tail.trim_end_matches('\n').chars().all(|c| c == '🚀'));
        }

        // 1c. Tiny cap smaller than a single 4-byte emoji (all continuation bytes -> empty, no panic).
        std::fs::write(&tmp, &single_line).expect("rewrite single-line utf8");
        for cap in [1usize, 2, 3] {
            let (tail, trunc) = read_log_tail(&tmp, cap).expect("tiny utf8 tail");
            assert!(trunc);
            assert!(tail.is_empty(), "expected empty tail for cap={cap}, got {tail:?}");
        }

        // 2. Multi-line file with 3-byte CJK characters truncated mid-character before a newline.
        let multi_line = "日本語ログ行1\n日本語ログ行2\n最終行OK\n";
        std::fs::write(&tmp, multi_line).expect("write multi-line utf8");
        let last_line_len = "最終行OK\n".len();
        // Cut right inside "日本語ログ行2" (several bytes before its '\n').
        let (tail, trunc) = read_log_tail(&tmp, last_line_len + 5).expect("multi-line utf8 tail");
        assert!(trunc);
        assert_eq!(tail, "最終行OK\n");

        let _ = std::fs::remove_file(&tmp);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn live_windows_named_pipe_enforces_split_request_and_response_caps() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let pid = std::process::id();

        // 1. Live 256 KiB ReadLog response (> 16 KiB request cap, < 2 MiB response cap) succeeds.
        let pipe_ok = format!(r"\\.\pipe\VersyxDeskHostIpcTest-{pid}-ok");
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let pipe_ok_srv = pipe_ok.clone();
        let srv = std::thread::spawn(move || {
            win_pipe::serve_one_test_connection(&pipe_ok_srv, ready_tx, |req| match req {
                IpcRequest::ReadLog { max_bytes } => IpcResponse::Log {
                    content: "L".repeat(max_bytes.min(MAX_LOG_IPC_READ_BYTES)),
                    path: r"C:\ProgramData\VersyxDesk-Host\host.log".into(),
                    truncated: true,
                },
                other => panic!("unexpected request: {other:?}"),
            })
        });
        ready_rx.recv().expect("server pipe created");
        let resp = win_pipe::client_roundtrip_on_pipe(
            &pipe_ok,
            &IpcRequest::ReadLog {
                max_bytes: DEFAULT_LOG_IPC_READ_BYTES,
            },
        )
        .expect("256 KiB named pipe response should succeed");
        srv.join().expect("server thread").expect("server ok");
        match resp {
            IpcResponse::Log {
                content,
                truncated,
                ..
            } => {
                assert_eq!(content.len(), DEFAULT_LOG_IPC_READ_BYTES);
                assert!(truncated);
            }
            other => panic!("unexpected response: {other:?}"),
        }

        // 2. Live server rejects oversized (> 16 KiB) and 0-byte inbound frames before invoking handler.
        for bad_len in [0u32, (MAX_IPC_REQUEST_BYTES + 1) as u32] {
            let pipe_bad = format!(r"\\.\pipe\VersyxDeskHostIpcTest-{pid}-bad-{bad_len}");
            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            let handler_called = Arc::new(AtomicBool::new(false));
            let handler_called_c = handler_called.clone();
            let pipe_bad_srv = pipe_bad.clone();
            let srv = std::thread::spawn(move || {
                win_pipe::serve_one_test_connection(&pipe_bad_srv, ready_tx, |_req| {
                    handler_called_c.store(true, Ordering::SeqCst);
                    IpcResponse::Error {
                        message: "should not run".into(),
                    }
                })
            });
            ready_rx.recv().expect("server bad-len pipe created");
            let hdr = bad_len.to_be_bytes();
            let _ = win_pipe::write_raw_to_test_pipe(&pipe_bad, &hdr);
            let srv_res = srv.join().expect("server bad-len thread");
            assert!(
                srv_res.is_err(),
                "expected server to reject frame length {bad_len}"
            );
            assert!(
                !handler_called.load(Ordering::SeqCst),
                "handler must not be invoked for rejected length {bad_len}"
            );
        }

        // 3. Production privileged-owner verification rejects unprivileged / split-token pipe squatters.
        if !crate::desktop_switch::is_elevated_admin() {
            let pipe_squat = format!(r"\\.\pipe\VersyxDeskHostIpcTest-{pid}-squat");
            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            let pipe_squat_srv = pipe_squat.clone();
            let srv = std::thread::spawn(move || {
                win_pipe::serve_one_test_connection(&pipe_squat_srv, ready_tx, |_req| {
                    IpcResponse::Error {
                        message: "squatter should never receive request".into(),
                    }
                })
            });
            ready_rx.recv().expect("squatter pipe created");
            let err = win_pipe::client_roundtrip_on_pipe_requiring_privileged(
                &pipe_squat,
                &IpcRequest::GetState,
            )
            .expect_err("non-privileged pipe must be rejected");
            assert!(
                err.contains("NT AUTHORITY\\SYSTEM") && err.contains("BUILTIN\\Administrators"),
                "unexpected owner verification error: {err}"
            );
            let _ = srv.join();
        }

        // 4. Stalled client on the single-instance pipe times out cleanly and the next client succeeds.
        let pipe_stall = format!(r"\\.\pipe\VersyxDeskHostIpcTest-{pid}-stall");
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let pipe_stall_srv = pipe_stall.clone();
        let srv = std::thread::spawn(move || {
            win_pipe::serve_two_test_connections_with_timeout(
                &pipe_stall_srv,
                250,
                ready_tx,
                |req| match req {
                    IpcRequest::ReadLog { .. } => IpcResponse::Log {
                        content: "recovered-after-stall\n".into(),
                        path: r"C:\ProgramData\VersyxDesk-Host\host.log".into(),
                        truncated: false,
                    },
                    other => panic!("unexpected request: {other:?}"),
                },
            )
        });
        ready_rx.recv().expect("stall test pipe created");

        // First client opens pipe and hangs without sending any bytes.
        let stalled_client = win_pipe::open_stalled_test_client(&pipe_stall).expect("open stalled");
        std::thread::sleep(std::time::Duration::from_millis(350));

        // Second client connects while the stalled handle is still open and completes cleanly.
        let recovered = win_pipe::client_roundtrip_on_pipe(
            &pipe_stall,
            &IpcRequest::ReadLog { max_bytes: 1024 },
        )
        .expect("second client must succeed after stalled client times out");
        win_pipe::close_test_handle(stalled_client);

        let (first_res, second_res) = srv.join().expect("stall server thread");
        assert!(
            first_res
                .as_ref()
                .is_err_and(|e| e.to_ascii_lowercase().contains("timed out")),
            "expected first stalled client to time out, got: {first_res:?}"
        );
        assert!(second_res.is_ok(), "second connection failed: {second_res:?}");
        match recovered {
            IpcResponse::Log { content, .. } => assert_eq!(content, "recovered-after-stall\n"),
            other => panic!("unexpected response after stall recovery: {other:?}"),
        }
    }

    #[test]
    fn host_snapshot_host_version_backwards_compat_and_roundtrip() {
        // Legacy pre-0.1.5 IPC payload without `hostVersion` must deserialize cleanly.
        let legacy_json = r#"{
            "hostName": "WORKSTATION-01",
            "connectIp": "192.0.2.10",
            "listenPort": 4685,
            "certFp": "AA:BB:CC",
            "accessToken": "VXD-DEMO-DEMO-DEMO-DEMO",
            "transfersDir": "C:\\Transfers",
            "logPath": "C:\\ProgramData\\VersyxDesk-Host\\host.log",
            "fps": 60,
            "monitors": [],
            "allowInput": true,
            "allowClipboard": true,
            "allowFiles": true,
            "pauseScreen": false,
            "runningAsService": true,
            "activeDesktop": "Default",
            "clients": []
        }"#;
        let legacy: HostSnapshot =
            serde_json::from_str(legacy_json).expect("legacy HostSnapshot deserializes");
        assert!(legacy.host_version.is_empty());
        assert_eq!(legacy.host_name, "WORKSTATION-01");
        assert!(legacy.allow_audio, "legacy snapshot without allowAudio must default to true");
        assert!(
            legacy.allow_ui_automation,
            "legacy snapshot without allowUiAutomation must default to true"
        );
        assert!(
            !legacy.allow_remote_update,
            "legacy snapshot without allowRemoteUpdate must default to false (opt-in)"
        );
        assert!(
            legacy.allow_discovery,
            "legacy snapshot without allowDiscovery must default to true"
        );
        assert!(
            !legacy.remote_update_eligible,
            "legacy snapshot without remoteUpdateEligible must default to false"
        );
        assert!(
            !legacy.listen_is_loopback,
            "legacy snapshot without listenIsLoopback must default to false"
        );
        assert!(
            !legacy.listen_is_non_lan,
            "legacy snapshot without listenIsNonLan must default to false"
        );

        // Verify non-LAN bind classifier distinguishes Tailscale/WAN binds from wildcard,
        // loopback, and private LAN binds.
        assert!(is_non_lan_bind_addr("100.64.0.10:4685".parse().unwrap()));
        assert!(!is_non_lan_bind_addr("0.0.0.0:4685".parse().unwrap()));
        assert!(!is_non_lan_bind_addr("127.0.0.1:4685".parse().unwrap()));
        assert!(!is_non_lan_bind_addr("192.168.1.20:4685".parse().unwrap()));

        // Modern payload with `hostVersion`, `allowAudio: false`, and `allowUiAutomation: false` round-trips cleanly.
        let mut modern = legacy;
        modern.host_version = "0.1.9".to_string();
        modern.allow_audio = false;
        modern.allow_ui_automation = false;
        let resp = IpcResponse::State {
            snapshot: Box::new(modern),
            message: None,
        };
        let encoded = encode_framed_json(&resp, MAX_IPC_RESPONSE_BYTES).expect("encode state");
        let decoded: IpcResponse =
            decode_framed_json(&encoded, MAX_IPC_RESPONSE_BYTES).expect("decode state");
        match decoded {
            IpcResponse::State { snapshot, .. } => {
                assert_eq!(snapshot.host_version, "0.1.9");
                assert!(!snapshot.allow_audio);
                assert!(!snapshot.allow_ui_automation);
            }
            other => panic!("unexpected variant: {other:?}"),
        }

        // PermissionKind::UiAutomation IPC request round-trips cleanly
        let perm_req = IpcRequest::SetPermission {
            kind: PermissionKind::UiAutomation,
            value: false,
        };
        let perm_bytes = encode_framed_json(&perm_req, MAX_IPC_REQUEST_BYTES).expect("encode perm");
        let decoded_req: IpcRequest =
            decode_framed_json(&perm_bytes, MAX_IPC_REQUEST_BYTES).expect("decode perm");
        assert!(matches!(
            decoded_req,
            IpcRequest::SetPermission {
                kind: PermissionKind::UiAutomation,
                value: false
            }
        ));
    }

    #[test]
    fn dispatch_ipc_request_toggles_ui_automation_and_reflects_in_snapshot() {
        let shared = SharedHostState::new_test_fixture();
        assert!(HostSnapshot::from_shared(&shared).allow_ui_automation);

        match dispatch_ipc_request(
            &shared,
            IpcRequest::SetPermission {
                kind: PermissionKind::UiAutomation,
                value: false,
            },
        ) {
            IpcResponse::State { snapshot, .. } => {
                assert!(!snapshot.allow_ui_automation);
                assert!(!shared.allow_ui_automation.load(Ordering::Acquire));
            }
            other => panic!("expected State response, got {other:?}"),
        }

        match dispatch_ipc_request(
            &shared,
            IpcRequest::SetPermission {
                kind: PermissionKind::UiAutomation,
                value: true,
            },
        ) {
            IpcResponse::State { snapshot, .. } => {
                assert!(snapshot.allow_ui_automation);
                assert!(shared.allow_ui_automation.load(Ordering::Acquire));
            }
            other => panic!("expected State response, got {other:?}"),
        }
    }

    #[test]
    fn dispatch_ipc_request_toggles_remote_update_discovery_and_builds_pairing_uri() {
        let mut fixture = SharedHostState::new_test_fixture();
        fixture.cert_fp = vec!["AB"; 32].join(":");
        let snap0 = HostSnapshot::from_shared(&fixture);
        assert!(!snap0.allow_remote_update);
        assert!(snap0.allow_discovery);

        let uri = snap0.pairing_uri().expect("format pairing uri");
        let parsed = versyxdesk_core::desktop::discovery::parse_pairing_uri(&uri)
            .expect("parse host snapshot pairing uri");
        assert_eq!(parsed.host, "192.0.2.10");
        assert_eq!(parsed.port, 14685);
        assert_eq!(parsed.name.as_deref(), Some("TEST-HOST"));
        assert_eq!(parsed.token.as_deref(), Some("VXD-DEMO-1111-2222-3333"));
        assert_eq!(parsed.fingerprint.as_deref(), Some("ab".repeat(32).as_str()));

        // IPv6 connect_ip round-trips cleanly through pairing_uri() and bracketed connect_address()
        let mut ipv6_snap = snap0.clone();
        ipv6_snap.connect_ip = "2001:db8::42".to_string();
        assert_eq!(ipv6_snap.connect_address(), "[2001:db8::42]:14685");
        let v6_uri = ipv6_snap.pairing_uri().expect("format IPv6 pairing uri");
        let parsed_v6 = versyxdesk_core::desktop::discovery::parse_pairing_uri(&v6_uri)
            .expect("parse IPv6 pairing uri");
        assert_eq!(parsed_v6.host, "2001:db8::42");
        assert_eq!(parsed_v6.port, 14685);

        match dispatch_ipc_request(
            &fixture,
            IpcRequest::SetPermission {
                kind: PermissionKind::RemoteUpdate,
                value: true,
            },
        ) {
            IpcResponse::State { snapshot, .. } => {
                assert!(snapshot.allow_remote_update);
                assert!(fixture.allow_remote_update.load(Ordering::Acquire));
            }
            other => panic!("expected State response, got {other:?}"),
        }

        match dispatch_ipc_request(
            &fixture,
            IpcRequest::SetPermission {
                kind: PermissionKind::Discovery,
                value: false,
            },
        ) {
            IpcResponse::State { snapshot, .. } => {
                assert!(!snapshot.allow_discovery);
                assert!(!fixture.allow_discovery.load(Ordering::Acquire));
            }
            other => panic!("expected State response, got {other:?}"),
        }
    }

    #[test]
    fn dispatch_ipc_request_toggles_power_actions_and_legacy_snapshot_defaults_false() {
        let fixture = SharedHostState::new_test_fixture();
        // Default must be opt-in disabled (false)
        let snap0 = HostSnapshot::from_shared(&fixture);
        assert!(!snap0.allow_power_actions);

        // Wire roundtrip for PermissionKind::PowerActions
        let req = IpcRequest::SetPermission {
            kind: PermissionKind::PowerActions,
            value: true,
        };
        let bytes = encode_framed_json(&req, MAX_IPC_REQUEST_BYTES).expect("encode power perm");
        let decoded: IpcRequest =
            decode_framed_json(&bytes, MAX_IPC_REQUEST_BYTES).expect("decode power perm");
        assert!(matches!(
            decoded,
            IpcRequest::SetPermission {
                kind: PermissionKind::PowerActions,
                value: true
            }
        ));

        match dispatch_ipc_request(&fixture, req) {
            IpcResponse::State { snapshot, .. } => {
                assert!(snapshot.allow_power_actions);
                assert!(fixture.allow_power_actions.load(Ordering::Acquire));
            }
            other => panic!("expected State response, got {other:?}"),
        }

        // Legacy v0.1.15 snapshot JSON missing allowPowerActions & recentSessions deserializes safely
        let mut legacy_val = serde_json::to_value(&snap0).unwrap();
        legacy_val
            .as_object_mut()
            .unwrap()
            .remove("allowPowerActions");
        legacy_val
            .as_object_mut()
            .unwrap()
            .remove("recentSessions");
        let legacy_snap: HostSnapshot = serde_json::from_value(legacy_val).unwrap();
        assert!(!legacy_snap.allow_power_actions);
        assert!(legacy_snap.recent_sessions.is_empty());
    }

    #[test]
    fn dispatch_ipc_request_exposes_and_clears_audit_history() {
        use std::net::{IpAddr, Ipv4Addr};
        use std::sync::Arc;

        let shared = Arc::new(SharedHostState::new_test_fixture());
        let done_id =
            shared.record_audit_session_start("Desk-Alpha", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 11)));
        shared.record_audit_file_received(done_id, "spec.pdf", 8192);
        shared.record_audit_session_end(done_id, 75, crate::audit::SessionAuditOutcome::Closed);

        let live_id =
            shared.record_audit_session_start("Desk-Live", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 12)));
        shared.record_audit_power_action(live_id, "Lock");

        // Snapshot includes both entries newest-first and round-trips through framed JSON
        let snap = HostSnapshot::from_shared(&shared);
        assert_eq!(snap.recent_sessions.len(), 2);
        assert_eq!(snap.recent_sessions[0].id, live_id);
        assert_eq!(snap.recent_sessions[0].power_actions, vec!["Lock"]);
        assert_eq!(snap.recent_sessions[1].id, done_id);
        assert_eq!(snap.recent_sessions[1].files_received, vec!["spec.pdf"]);

        let req = IpcRequest::ClearAuditHistory;
        let wire = encode_framed_json(&req, MAX_IPC_REQUEST_BYTES).expect("encode clear audit");
        let decoded: IpcRequest =
            decode_framed_json(&wire, MAX_IPC_REQUEST_BYTES).expect("decode clear audit");
        assert!(matches!(decoded, IpcRequest::ClearAuditHistory));

        match dispatch_ipc_request(&shared, decoded) {
            IpcResponse::State { snapshot, message } => {
                assert_eq!(message.as_deref(), Some("Cleared connection history"));
                assert_eq!(
                    snapshot.recent_sessions.len(),
                    1,
                    "active session must be preserved when clearing history"
                );
                assert_eq!(snapshot.recent_sessions[0].id, live_id);
            }
            other => panic!("expected State response, got {other:?}"),
        }
    }

    #[test]
    fn dispatch_ipc_request_toggles_display_resize_and_handles_legacy_snapshot() {
        let fixture = SharedHostState::new_test_fixture();
        let snap0 = HostSnapshot::from_shared(&fixture);
        assert!(!snap0.allow_display_resize);

        let req = IpcRequest::SetPermission {
            kind: PermissionKind::DisplayResize,
            value: true,
        };
        let wire = encode_framed_json(&req, MAX_IPC_REQUEST_BYTES).expect("encode display resize");
        let decoded: IpcRequest =
            decode_framed_json(&wire, MAX_IPC_REQUEST_BYTES).expect("decode display resize");
        match dispatch_ipc_request(&fixture, decoded) {
            IpcResponse::State { snapshot, .. } => {
                assert!(snapshot.allow_display_resize);
                assert!(fixture.allow_display_resize.load(Ordering::Acquire));
            }
            other => panic!("expected State response, got {other:?}"),
        }

        // Legacy v0.1.16 snapshot JSON missing allowDisplayResize & headlessDisplay deserializes cleanly
        let mut legacy_val = serde_json::to_value(&snap0).unwrap();
        legacy_val
            .as_object_mut()
            .unwrap()
            .remove("allowDisplayResize");
        legacy_val
            .as_object_mut()
            .unwrap()
            .remove("headlessDisplay");
        let legacy_snap: HostSnapshot = serde_json::from_value(legacy_val).unwrap();
        assert!(!legacy_snap.allow_display_resize);
        assert!(legacy_snap.headless_display.is_none());
    }

    #[test]
    fn dispatch_ipc_request_handles_privacy_curtain_and_knock_controls() {
        use std::net::{IpAddr, Ipv4Addr, SocketAddr};

        let fixture = SharedHostState::new_test_fixture();
        let snap0 = HostSnapshot::from_shared(&fixture);
        assert!(!snap0.allow_privacy_curtain);
        assert!(!snap0.privacy_curtain_active);
        assert!(!snap0.privacy_curtain_local_input_locked);
        assert!(!snap0.require_approval_to_connect);
        assert!(snap0.pending_knocks.is_empty());

        // Toggle PrivacyCurtain & RequireApproval via framed IPC
        for (kind, expect_curtain, expect_knock) in [
            (PermissionKind::PrivacyCurtain, true, false),
            (PermissionKind::RequireApproval, true, true),
        ] {
            let req = IpcRequest::SetPermission { kind, value: true };
            let wire = encode_framed_json(&req, MAX_IPC_REQUEST_BYTES).expect("encode perm");
            let decoded: IpcRequest =
                decode_framed_json(&wire, MAX_IPC_REQUEST_BYTES).expect("decode perm");
            match dispatch_ipc_request(&fixture, decoded) {
                IpcResponse::State { snapshot, .. } => {
                    assert_eq!(snapshot.allow_privacy_curtain, expect_curtain);
                    assert_eq!(snapshot.require_approval_to_connect, expect_knock);
                }
                other => panic!("expected State, got {other:?}"),
            }
        }

        // Enqueue a pending knock and approve it via RespondKnock IPC
        let peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 44)), 54321);
        let (knock_id, mut decision_rx) = fixture
            .pending_knocks
            .lock()
            .unwrap()
            .enqueue(peer, "Laptop-A".into(), std::time::Duration::from_secs(30))
            .expect("enqueue knock");
        let snap_pending = HostSnapshot::from_shared(&fixture);
        assert_eq!(snap_pending.pending_knocks.len(), 1);
        assert_eq!(snap_pending.pending_knocks[0].knock_id, knock_id);
        assert_eq!(snap_pending.pending_knocks[0].client_name, "Laptop-A");

        let resp_req = IpcRequest::RespondKnock {
            knock_id,
            approve: true,
        };
        let wire = encode_framed_json(&resp_req, MAX_IPC_REQUEST_BYTES).expect("encode respond");
        let decoded: IpcRequest =
            decode_framed_json(&wire, MAX_IPC_REQUEST_BYTES).expect("decode respond");
        match dispatch_ipc_request(&fixture, decoded) {
            IpcResponse::State { snapshot, message } => {
                assert!(snapshot.pending_knocks.is_empty());
                assert!(message.as_deref().unwrap_or("").contains("Approved"));
            }
            other => panic!("expected State, got {other:?}"),
        }
        assert_eq!(decision_rx.try_recv(), Ok(true));

        // Responding again to an already-consumed knock returns State with fresh snapshot & expiry notice
        match dispatch_ipc_request(
            &fixture,
            IpcRequest::RespondKnock {
                knock_id,
                approve: true,
            },
        ) {
            IpcResponse::State { snapshot, message } => {
                assert!(snapshot.pending_knocks.is_empty());
                assert!(message.as_deref().unwrap_or("").contains("expired"));
            }
            other => panic!("expected State, got {other:?}"),
        }

        // DisablePrivacyCurtain IPC roundtrip
        let dis_req = IpcRequest::DisablePrivacyCurtain;
        let wire = encode_framed_json(&dis_req, MAX_IPC_REQUEST_BYTES).expect("encode disable");
        let decoded: IpcRequest =
            decode_framed_json(&wire, MAX_IPC_REQUEST_BYTES).expect("decode disable");
        match dispatch_ipc_request(&fixture, decoded) {
            IpcResponse::State { snapshot, .. } => {
                assert!(!snapshot.privacy_curtain_active);
            }
            other => panic!("expected State, got {other:?}"),
        }

        // Legacy v0.1.16 snapshot JSON missing M9 Phase 3 fields deserializes safely
        let mut legacy_val = serde_json::to_value(&snap0).unwrap();
        for key in [
            "allowPrivacyCurtain",
            "privacyCurtainActive",
            "privacyCurtainLocalInputLocked",
            "requireApprovalToConnect",
            "pendingKnocks",
        ] {
            legacy_val.as_object_mut().unwrap().remove(key);
        }
        let legacy_snap: HostSnapshot = serde_json::from_value(legacy_val).unwrap();
        assert!(!legacy_snap.allow_privacy_curtain);
        assert!(!legacy_snap.require_approval_to_connect);
        assert!(legacy_snap.pending_knocks.is_empty());
    }

    #[test]
    fn m10_p2_ipc_scoped_token_lifecycle_never_leaks_raw_secrets_in_snapshot() {
        use versyxdesk_core::desktop::native_proto::{TokenPermissions, TokenRole};

        let fixture = SharedHostState::new_test_fixture();

        // 1. CreateScopedToken via framed IPC returns PairingLink with raw token + sanitized snapshot
        let create_req = IpcRequest::CreateScopedToken {
            label: "Vendor Support".into(),
            role: TokenRole::SupportGuest,
            permissions: TokenPermissions::support_guest(),
            ttl_minutes: Some(60),
            max_uses: Some(1),
        };
        let wire = encode_framed_json(&create_req, MAX_IPC_REQUEST_BYTES).expect("encode create");
        let decoded: IpcRequest =
            decode_framed_json(&wire, MAX_IPC_REQUEST_BYTES).expect("decode create");
        let (created_id, raw_secret) = match dispatch_ipc_request(&fixture, decoded) {
            IpcResponse::PairingLink {
                snapshot,
                token_id,
                uri,
                token,
                ..
            } => {
                assert!(uri.starts_with("versyxdesk://pair?"));
                assert!(uri.contains(&token));
                assert_eq!(snapshot.scoped_tokens.len(), 1);
                assert_eq!(snapshot.scoped_tokens[0].id, token_id);
                assert_eq!(snapshot.scoped_tokens[0].label, "Vendor Support");
                assert_eq!(snapshot.scoped_tokens[0].role, TokenRole::SupportGuest);
                assert_eq!(snapshot.scoped_tokens[0].max_uses, Some(1));
                let snap_json = serde_json::to_string(&snapshot.scoped_tokens).unwrap();
                assert!(
                    !snap_json.contains(&token),
                    "HostSnapshot.scoped_tokens must NEVER expose raw scoped token secrets"
                );
                (token_id, token)
            }
            other => panic!("expected PairingLink response, got {other:?}"),
        };

        // 2. CopyScopedTokenLink retrieves exact matching pairing link on explicit request
        let copy_wire = encode_framed_json(
            &IpcRequest::CopyScopedTokenLink {
                token_id: created_id.clone(),
            },
            MAX_IPC_REQUEST_BYTES,
        )
        .unwrap();
        let copy_dec: IpcRequest = decode_framed_json(&copy_wire, MAX_IPC_REQUEST_BYTES).unwrap();
        match dispatch_ipc_request(&fixture, copy_dec) {
            IpcResponse::PairingLink { uri, token, .. } => {
                assert_eq!(token, raw_secret);
                assert!(uri.contains(&raw_secret));
            }
            other => panic!("expected PairingLink on copy, got {other:?}"),
        }

        // 3. RevokeScopedToken removes token from snapshot and rejects subsequent CopyScopedTokenLink
        let rev_wire = encode_framed_json(
            &IpcRequest::RevokeScopedToken {
                token_id: created_id.clone(),
            },
            MAX_IPC_REQUEST_BYTES,
        )
        .unwrap();
        let rev_dec: IpcRequest = decode_framed_json(&rev_wire, MAX_IPC_REQUEST_BYTES).unwrap();
        match dispatch_ipc_request(&fixture, rev_dec) {
            IpcResponse::State { snapshot, .. } => {
                assert!(snapshot.scoped_tokens.is_empty());
            }
            other => panic!("expected State on revoke, got {other:?}"),
        }
        assert!(matches!(
            dispatch_ipc_request(
                &fixture,
                IpcRequest::CopyScopedTokenLink {
                    token_id: created_id,
                }
            ),
            IpcResponse::Error { .. }
        ));

        // 4. DisconnectClient handles nonexistent client gracefully
        assert!(matches!(
            dispatch_ipc_request(&fixture, IpcRequest::DisconnectClient { client_id: 9999 }),
            IpcResponse::State { .. }
        ));

        // 5. Attended Support IPC round-trip: SendSupportChat, ClearAnnotations, MarkSupportChatRead, ClearSupportChat, SetPermission
        let chat_wire = encode_framed_json(
            &IpcRequest::SendSupportChat {
                text: "Hello from Host Card!".into(),
            },
            MAX_IPC_REQUEST_BYTES,
        )
        .unwrap();
        let chat_dec: IpcRequest = decode_framed_json(&chat_wire, MAX_IPC_REQUEST_BYTES).unwrap();
        match dispatch_ipc_request(&fixture, chat_dec) {
            IpcResponse::State { snapshot, .. } => {
                assert_eq!(snapshot.support_chat_messages.len(), 1);
                assert_eq!(snapshot.support_chat_messages[0].text, "Hello from Host Card!");
                assert!(snapshot.allow_attended_support);
            }
            other => panic!("expected State on SendSupportChat, got {other:?}"),
        }

        // Toggle AttendedSupport off -> SendSupportChat returns Error
        let off_wire = encode_framed_json(
            &IpcRequest::SetPermission {
                kind: PermissionKind::AttendedSupport,
                value: false,
            },
            MAX_IPC_REQUEST_BYTES,
        )
        .unwrap();
        let off_dec: IpcRequest = decode_framed_json(&off_wire, MAX_IPC_REQUEST_BYTES).unwrap();
        match dispatch_ipc_request(&fixture, off_dec) {
            IpcResponse::State { snapshot, .. } => assert!(!snapshot.allow_attended_support),
            other => panic!("expected State on AttendedSupport toggle, got {other:?}"),
        }
        assert!(matches!(
            dispatch_ipc_request(
                &fixture,
                IpcRequest::SendSupportChat {
                    text: "Blocked while off".into(),
                }
            ),
            IpcResponse::Error { .. }
        ));

        // ClearSupportChat & ClearAnnotations succeed cleanly
        match dispatch_ipc_request(&fixture, IpcRequest::ClearSupportChat) {
            IpcResponse::State { snapshot, .. } => {
                assert!(snapshot.support_chat_messages.is_empty());
                assert_eq!(snapshot.support_chat_unread, 0);
            }
            other => panic!("expected State on ClearSupportChat, got {other:?}"),
        }
        assert!(matches!(
            dispatch_ipc_request(&fixture, IpcRequest::ClearAnnotations),
            IpcResponse::State { .. }
        ));

        // 6. Milestone 15 IPC round-trip: RemoteShell & FileBrowser opt-in toggles + legacy snapshot fallback
        let snap_initial = HostSnapshot::from_shared(&fixture);
        assert!(!snap_initial.allow_remote_shell);
        assert!(!snap_initial.allow_file_browser);
        assert_eq!(snap_initial.active_shells, 0);

        let sh_on = encode_framed_json(
            &IpcRequest::SetPermission {
                kind: PermissionKind::RemoteShell,
                value: true,
            },
            MAX_IPC_REQUEST_BYTES,
        )
        .unwrap();
        let sh_on_dec: IpcRequest = decode_framed_json(&sh_on, MAX_IPC_REQUEST_BYTES).unwrap();
        match dispatch_ipc_request(&fixture, sh_on_dec) {
            IpcResponse::State { snapshot, .. } => assert!(snapshot.allow_remote_shell),
            other => panic!("expected State on RemoteShell toggle, got {other:?}"),
        }

        let fb_on = encode_framed_json(
            &IpcRequest::SetPermission {
                kind: PermissionKind::FileBrowser,
                value: true,
            },
            MAX_IPC_REQUEST_BYTES,
        )
        .unwrap();
        let fb_on_dec: IpcRequest = decode_framed_json(&fb_on, MAX_IPC_REQUEST_BYTES).unwrap();
        match dispatch_ipc_request(&fixture, fb_on_dec) {
            IpcResponse::State { snapshot, .. } => assert!(snapshot.allow_file_browser),
            other => panic!("expected State on FileBrowser toggle, got {other:?}"),
        }

        // Backward-compatible HostSnapshot JSON without M15 fields defaults to false / 0
        let mut legacy_val = serde_json::to_value(HostSnapshot::from_shared(&fixture)).unwrap();
        let obj = legacy_val.as_object_mut().unwrap();
        obj.remove("allowRemoteShell");
        obj.remove("allowFileBrowser");
        obj.remove("activeShells");
        let legacy_snap: HostSnapshot = serde_json::from_value(legacy_val).unwrap();
        assert!(!legacy_snap.allow_remote_shell);
        assert!(!legacy_snap.allow_file_browser);
        assert_eq!(legacy_snap.active_shells, 0);

        // 7. ClearLog IPC round-trip truncates host.log and removes rotated host.log.1
        let tmp_log_dir = std::env::temp_dir().join(format!(
            "versyxdesk-ipc-clear-log-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_log_dir);
        std::fs::create_dir_all(&tmp_log_dir).unwrap();
        let log_file = tmp_log_dir.join("host.log");
        let rotated_file = tmp_log_dir.join("host.log.1");
        std::fs::write(&log_file, b"2026-12-26T00:00:00Z  INFO sample entry\n").unwrap();
        std::fs::write(&rotated_file, b"old rotated entry\n").unwrap();

        let mut log_fixture = SharedHostState::new_test_fixture();
        log_fixture.log_path = log_file.clone();

        let clear_bytes = encode_framed_json(&IpcRequest::ClearLog, MAX_IPC_REQUEST_BYTES).unwrap();
        let clear_dec: IpcRequest = decode_framed_json(&clear_bytes, MAX_IPC_REQUEST_BYTES).unwrap();
        match dispatch_ipc_request(&log_fixture, clear_dec) {
            IpcResponse::State { message, .. } => {
                assert_eq!(message.as_deref(), Some("Cleared host log"));
            }
            other => panic!("expected State on ClearLog, got {other:?}"),
        }
        assert!(!rotated_file.exists(), "ClearLog must remove rotated host.log.1");
        match dispatch_ipc_request(&log_fixture, IpcRequest::ReadLog { max_bytes: 4096 }) {
            IpcResponse::Log {
                content, truncated, ..
            } => {
                assert!(content.is_empty(), "host.log must be empty after ClearLog");
                assert!(!truncated);
            }
            other => panic!("expected Log on ReadLog after ClearLog, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&tmp_log_dir);
    }

    #[test]
    fn ipc_set_language_and_backwards_compatible_snapshot() {
        use versyxdesk_core::i18n::{LanguagePreference, Locale};
        use versyxdesk_core::store::vault::{DPAPI_PREFIX, dpapi_supported};

        struct TempDirGuard(std::path::PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-ipc-lang-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let _cleanup = TempDirGuard(tmp_dir.clone());

        let mut fixture = SharedHostState::new_test_fixture();
        fixture.data_dir = tmp_dir.clone();
        fixture.persist_config = true;

        // Default is System.
        assert_eq!(fixture.current_language(), LanguagePreference::System);
        assert_eq!(
            HostSnapshot::from_shared(&fixture).language,
            LanguagePreference::System
        );

        // Framed SetLanguage IPC updates snapshot & persists host.json cleanly.
        let set_bytes = encode_framed_json(
            &IpcRequest::SetLanguage {
                language: LanguagePreference::Locale(Locale::De),
            },
            MAX_IPC_REQUEST_BYTES,
        )
        .unwrap();
        let set_dec: IpcRequest = decode_framed_json(&set_bytes, MAX_IPC_REQUEST_BYTES).unwrap();
        match dispatch_ipc_request(&fixture, set_dec) {
            IpcResponse::State { snapshot, .. } => {
                assert_eq!(snapshot.language, LanguagePreference::Locale(Locale::De));
            }
            other => panic!("expected State on SetLanguage, got {other:?}"),
        }

        // Verify persisted host.json stores "de", DPAPI-seals the token on Windows, and never
        // writes the plaintext fixture token.
        let saved_raw = std::fs::read_to_string(tmp_dir.join("host.json")).unwrap();
        let saved_json: serde_json::Value = serde_json::from_str(&saved_raw).unwrap();
        assert_eq!(saved_json["language"], "de");
        let saved_token = saved_json["token"].as_str().unwrap_or("");
        assert!(!saved_token.is_empty());
        if dpapi_supported() {
            assert!(
                saved_token.starts_with(DPAPI_PREFIX),
                "host.json token must stay DPAPI-sealed after set_language"
            );
            assert!(
                !saved_raw.contains("VXD-DEMO-1111-2222-3333"),
                "plaintext token must never appear in host.json"
            );
        }

        // Reloading via `load_or_create_host_config` preserves `"de"` and token, and malformed
        // `"language"` falls back cleanly to `System` without rotating the token.
        let cli = crate::parse_cli_args_from(std::iter::empty::<String>());
        let reloaded = crate::load_or_create_host_config(&tmp_dir, &cli).unwrap();
        assert_eq!(reloaded.language, LanguagePreference::Locale(Locale::De));
        assert_eq!(reloaded.token, "VXD-DEMO-1111-2222-3333");

        let mut corrupt_lang_json = saved_json.clone();
        corrupt_lang_json["language"] = serde_json::Value::String("xx-CORRUPT".into());
        std::fs::write(
            tmp_dir.join("host.json"),
            serde_json::to_string_pretty(&corrupt_lang_json).unwrap(),
        )
        .unwrap();
        let fallback_loaded = crate::load_or_create_host_config(&tmp_dir, &cli).unwrap();
        assert_eq!(fallback_loaded.language, LanguagePreference::System);
        assert_eq!(
            fallback_loaded.token, "VXD-DEMO-1111-2222-3333",
            "unknown language tag must never trigger token rotation"
        );

        // Disk persistence failure rolls back both `config_snapshot.language` and `self.language`.
        let blocking_file = tmp_dir.join("not-a-directory");
        std::fs::write(&blocking_file, b"x").unwrap();
        fixture.data_dir = blocking_file;
        let err = fixture
            .set_language(LanguagePreference::Locale(Locale::Ja))
            .expect_err("persisting under a regular file must fail");
        assert!(err.contains("Failed saving host.json"), "got: {err}");
        assert_eq!(
            fixture.current_language(),
            LanguagePreference::Locale(Locale::De),
            "in-memory language must roll back on disk failure"
        );
        assert_eq!(
            fixture.config_snapshot.lock().unwrap().language,
            LanguagePreference::Locale(Locale::De),
            "config_snapshot.language must roll back on disk failure"
        );

        // Backwards-compatible HostSnapshot JSON without `language` or with unknown tag -> System.
        let mut legacy_val = serde_json::to_value(HostSnapshot::from_shared(&fixture)).unwrap();
        let obj = legacy_val.as_object_mut().unwrap();
        obj.remove("language");
        let legacy_snap: HostSnapshot = serde_json::from_value(legacy_val.clone()).unwrap();
        assert_eq!(legacy_snap.language, LanguagePreference::System);

        legacy_val["language"] = serde_json::Value::String("xx-FUTURE".into());
        let future_snap: HostSnapshot = serde_json::from_value(legacy_val).unwrap();
        assert_eq!(future_snap.language, LanguagePreference::System);
    }

    #[test]
    fn ipc_m25_gamepad_permission_qr_uri_and_legacy_snapshot_compat() {
        let mut fixture = SharedHostState::new_test_fixture();
        fixture.cert_fp =
            "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99"
                .into();

        // Default opt-in gamepad policy is false; snapshot exposes pairing_addresses.
        let snap0 = HostSnapshot::from_shared(&fixture);
        assert!(!snap0.allow_gamepad);
        assert_eq!(snap0.active_gamepads, 0);
        assert!(!snap0.pairing_addresses.is_empty());

        // qr_pairing_uri includes pinned fp, chosen host IP, role, and exp.
        let qr_uri = snap0
            .qr_pairing_uri(
                "192.0.2.10",
                &snap0.access_token,
                Some(TokenRole::SupportGuest),
                Some(1_800_000_000),
            )
            .expect("qr uri");
        assert!(qr_uri.contains("host=192.0.2.10"));
        assert!(qr_uri.contains("fp=aabbccddeeff"));
        assert!(qr_uri.contains("role=support_guest"));
        assert!(qr_uri.contains("exp=1800000000"));

        // Fail closed when cert_fp is missing/malformed or token is empty/whitespace.
        assert!(snap0.qr_pairing_uri("192.0.2.10", "", None, None).is_err());
        assert!(snap0.qr_pairing_uri("192.0.2.10", "   ", None, None).is_err());
        let mut no_fp = snap0.clone();
        no_fp.cert_fp.clear();
        assert!(no_fp.qr_pairing_uri("192.0.2.10", "VXD-DEMO-1111-2222-3333", None, None).is_err());

        // Framed SetPermission(Gamepad, true/false) IPC round-trip.
        let on_wire = encode_framed_json(
            &IpcRequest::SetPermission {
                kind: PermissionKind::Gamepad,
                value: true,
            },
            MAX_IPC_REQUEST_BYTES,
        )
        .unwrap();
        let on_dec: IpcRequest = decode_framed_json(&on_wire, MAX_IPC_REQUEST_BYTES).unwrap();
        match dispatch_ipc_request(&fixture, on_dec) {
            IpcResponse::State { snapshot, .. } => assert!(snapshot.allow_gamepad),
            other => panic!("expected State on Gamepad toggle on, got {other:?}"),
        }

        // Legacy HostSnapshot JSON without M25 fields deserializes cleanly with safe defaults.
        let mut legacy_val = serde_json::to_value(HostSnapshot::from_shared(&fixture)).unwrap();
        let obj = legacy_val.as_object_mut().unwrap();
        obj.remove("pairingAddresses");
        obj.remove("allowGamepad");
        obj.remove("vigembusInstalled");
        obj.remove("activeGamepads");
        let legacy_snap: HostSnapshot = serde_json::from_value(legacy_val).unwrap();
        assert!(legacy_snap.pairing_addresses.is_empty());
        assert!(!legacy_snap.allow_gamepad);
        assert!(!legacy_snap.vigembus_installed);
        assert_eq!(legacy_snap.active_gamepads, 0);
    }
}
