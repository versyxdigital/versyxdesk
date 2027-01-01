//! Wire DTOs and channel-bound mutual HMAC-SHA256 primitives for the opt-in
//! Mobile AI Co-Pilot Companion Bridge (`TLS 1.3` + `VXDC-AUTH-V1` / `VXDC-SERVER-V1`).

use crate::types::{
    ActionPreviewMeta, ActiveInputLease, ActiveTransportKind, AgentRunState, AgentStepRecord,
    AutonomyMode, ControlMode, DesktopAction, HostProtocol, McpActivityRecord, McpApprovalMode,
    PendingApprovalKind, RegionWatcherAlert, RegionWatcherInfo, ScreenRegion,
    SessionCoopBoardSnapshot, SessionCoopSnapshot, SessionLeaseSnapshot, SessionTelemetry,
    ThreadMessage, ThreadSummary,
};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::HashMap;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

pub const COMPANION_PROTOCOL_VERSION: u8 = 1;
pub const COMPANION_CLIENT_HMAC_DOMAIN: &[u8] = b"VXDC-AUTH-V1";
pub const COMPANION_SERVER_HMAC_DOMAIN: &[u8] = b"VXDC-SERVER-V1";

pub const COMPANION_WS_CLOSE_VAULT_LOCKED: u16 = 4423;
pub const COMPANION_WS_CLOSE_DEVICE_REVOKED: u16 = 4401;
pub const COMPANION_WS_CLOSE_SESSION_EXPIRED: u16 = 4408;
pub const COMPANION_WS_CLOSE_BRIDGE_SHUTDOWN: u16 = 1001;

/// Computes channel-bound client proof:
/// `HMAC-SHA256(token, "VXDC-AUTH-V1" || cert_sha256[32] || server_nonce[32] || client_nonce[32])`.
pub fn compute_companion_client_hmac(
    secret: &str,
    cert_sha256: &[u8; 32],
    server_nonce: &[u8; 32],
    client_nonce: &[u8; 32],
) -> [u8; 32] {
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(COMPANION_CLIENT_HMAC_DOMAIN);
    mac.update(cert_sha256);
    mac.update(server_nonce);
    mac.update(client_nonce);
    let result = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&result);
    out
}

/// Constant-time verification of the channel-bound Companion client proof.
/// Always rejects empty/whitespace secrets or all-zero `client_nonce`.
pub fn verify_companion_client_hmac(
    secret: &str,
    cert_sha256: &[u8; 32],
    server_nonce: &[u8; 32],
    client_nonce: &[u8; 32],
    candidate: &[u8; 32],
) -> bool {
    if secret.trim().is_empty() || is_all_zero_nonce(client_nonce) {
        return false;
    }
    let expected = compute_companion_client_hmac(secret, cert_sha256, server_nonce, client_nonce);
    bool::from(expected.ct_eq(candidate))
}

/// Computes mutual server proof:
/// `HMAC-SHA256(token, "VXDC-SERVER-V1" || cert_sha256[32] || server_nonce[32] || client_nonce[32])`.
pub fn compute_companion_server_hmac(
    secret: &str,
    cert_sha256: &[u8; 32],
    server_nonce: &[u8; 32],
    client_nonce: &[u8; 32],
) -> [u8; 32] {
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(COMPANION_SERVER_HMAC_DOMAIN);
    mac.update(cert_sha256);
    mac.update(server_nonce);
    mac.update(client_nonce);
    let result = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&result);
    out
}

/// Constant-time verification of the mutual Companion server proof.
pub fn verify_companion_server_hmac(
    secret: &str,
    cert_sha256: &[u8; 32],
    server_nonce: &[u8; 32],
    client_nonce: &[u8; 32],
    candidate: &[u8; 32],
) -> bool {
    if secret.trim().is_empty() || is_all_zero_nonce(client_nonce) {
        return false;
    }
    let expected = compute_companion_server_hmac(secret, cert_sha256, server_nonce, client_nonce);
    bool::from(expected.ct_eq(candidate))
}

/// Returns `true` when every byte of a 32-byte nonce is `0x00`.
pub fn is_all_zero_nonce(nonce: &[u8; 32]) -> bool {
    bool::from(nonce.ct_eq(&[0u8; 32]))
}

/// Encodes 32 raw bytes into canonical 64-char lowercase hexadecimal.
pub fn encode_hex32(bytes: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Decodes a strict 64-char ASCII hex string (no colons/spaces/controls) into 32 bytes.
pub fn decode_hex32(raw: &str) -> Option<[u8; 32]> {
    let bytes = raw.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let decoded: Option<Vec<u8>> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| Some((hex_nibble(chunk[0])? << 4) | hex_nibble(chunk[1])?))
        .collect();
    decoded?.try_into().ok()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionChallengeRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<u8>,
}

/// Pre-auth challenge response — strictly ZERO desktop metadata (no hostname, no version,
/// no sessions, no device names).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionChallengeResponse {
    pub protocol_version: u8,
    pub challenge_id: String,
    pub server_nonce: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionVerifyRequest {
    pub challenge_id: String,
    pub client_nonce: String,
    pub client_hmac: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
}

impl std::fmt::Debug for CompanionVerifyRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompanionVerifyRequest")
            .field("challenge_id", &self.challenge_id)
            .field("client_nonce", &"[REDACTED]")
            .field("client_hmac", &"[REDACTED]")
            .field("device_name", &self.device_name)
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionVerifyResponse {
    pub ok: bool,
    pub server_hmac: String,
    pub session_token: String,
    pub expires_in_secs: u64,
    pub device_id: String,
    pub device_label: String,
    pub desktop_version: String,
    pub desktop_name: String,
}

impl std::fmt::Debug for CompanionVerifyResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompanionVerifyResponse")
            .field("ok", &self.ok)
            .field("server_hmac", &"[REDACTED]")
            .field("session_token", &"[REDACTED]")
            .field("expires_in_secs", &self.expires_in_secs)
            .field("device_id", &self.device_id)
            .field("device_label", &self.device_label)
            .field("desktop_version", &self.desktop_version)
            .field("desktop_name", &self.desktop_name)
            .finish()
    }
}

/// Strictly least-privilege host summary exposed on Companion Bridge (zero IPs, credentials,
/// SSH bastions, or local filesystem paths).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionHostSummary {
    pub id: String,
    pub name: String,
    pub protocol: HostProtocol,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default)]
    pub active_session_ids: Vec<String>,
    pub connected: bool,
}

/// Scoped read-only live session summary exposed on Companion Bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionSessionSummary {
    pub session_id: String,
    pub host_id: String,
    pub host_name: String,
    pub protocol: HostProtocol,
    pub connected: bool,
    pub width: u32,
    pub height: u32,
    pub control_mode: ControlMode,
    pub mcp_approval_mode: McpApprovalMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_transport: Option<ActiveTransportKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<SessionTelemetry>,
    pub active_agent_run_count: usize,
    pub pending_approval_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_lease_holder: Option<ActiveInputLease>,
    pub watcher_count: usize,
}

/// Unified pending approval item enriched with sanitized, bounds-clamped Ghost Action Preview
/// metadata and a relative viewport snapshot path for mobile Co-Pilot review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionApprovalDetail {
    pub kind: PendingApprovalKind,
    pub session_id: String,
    pub host_id: String,
    pub host_name: String,
    pub item_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_color: Option<String>,
    pub label: String,
    pub action_summary: String,
    pub timestamp: String,
    pub desktop_width: u32,
    pub desktop_height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<DesktopAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_meta: Option<ActionPreviewMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guardrail_violation: Option<String>,
    pub snapshot_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionSummaryResponse {
    pub desktop_version: String,
    pub desktop_name: String,
    pub vault_locked: bool,
    pub hosts: Vec<CompanionHostSummary>,
    pub sessions: Vec<CompanionSessionSummary>,
    pub active_runs: Vec<AgentRunState>,
    pub pending_approvals: Vec<CompanionApprovalDetail>,
    pub watchers: Vec<RegionWatcherInfo>,
    pub recent_alerts: Vec<RegionWatcherAlert>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionSessionDetailResponse {
    pub session: CompanionSessionSummary,
    pub active_runs: Vec<AgentRunState>,
    pub coop: SessionCoopSnapshot,
    pub recent_mcp_activities: Vec<McpActivityRecord>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionSendThreadMessageRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub goal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_agent_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autonomy_mode: Option<AutonomyMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_steps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_overlay: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_region: Option<ScreenRegion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_region_name: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionRunPlaybookRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub params: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autonomy_mode: Option<AutonomyMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_steps: Option<u32>,
    #[serde(default)]
    pub allow_cross_host: bool,
}

impl std::fmt::Debug for CompanionRunPlaybookRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompanionRunPlaybookRequest")
            .field("session_id", &self.session_id)
            .field("thread_id", &self.thread_id)
            .field("param_keys", &self.params.keys().collect::<Vec<_>>())
            .field("autonomy_mode", &self.autonomy_mode)
            .field("max_steps", &self.max_steps)
            .field("allow_cross_host", &self.allow_cross_host)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionResolveApprovalRequest {
    pub kind: PendingApprovalKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub item_id: String,
    pub approved: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionStopRunRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionPostCoopNoteRequest {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionTakeOverResponse {
    pub ok: bool,
    pub stopped_runs: Vec<AgentRunState>,
    pub control_mode: ControlMode,
    pub input_epoch: u64,
}

#[derive(Debug, Clone)]
pub struct CompanionSnapshotImage {
    pub bytes: Vec<u8>,
    pub content_type: String,
    pub desktop_width: u32,
    pub desktop_height: u32,
    pub frame_seq: u64,
    pub input_epoch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompanionDisconnectReason {
    VaultLocked,
    DeviceRevoked,
    BridgeDisabled,
    CertRotated,
    SessionExpired,
}

impl CompanionDisconnectReason {
    pub fn ws_close_code(self) -> u16 {
        match self {
            Self::VaultLocked => COMPANION_WS_CLOSE_VAULT_LOCKED,
            Self::DeviceRevoked => COMPANION_WS_CLOSE_DEVICE_REVOKED,
            Self::SessionExpired => COMPANION_WS_CLOSE_SESSION_EXPIRED,
            Self::BridgeDisabled | Self::CertRotated => COMPANION_WS_CLOSE_BRIDGE_SHUTDOWN,
        }
    }

    pub fn close_text(self) -> &'static str {
        match self {
            Self::VaultLocked => "Desktop Security Vault locked",
            Self::DeviceRevoked => "Mobile device access revoked",
            Self::BridgeDisabled => "Mobile Companion Bridge disabled",
            Self::CertRotated => "Companion Bridge certificate rotated",
            Self::SessionExpired => "Companion session expired",
        }
    }
}

/// Real-time multiplexed JSON events pushed over `/companion/v1/events/ws` and `/companion/v1/events` (SSE).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum CompanionStreamEvent {
    #[serde(rename = "companion_hello", rename_all = "camelCase")]
    CompanionHello {
        sessions: Vec<CompanionSessionSummary>,
        active_runs: Vec<AgentRunState>,
        pending_approvals: Vec<CompanionApprovalDetail>,
        recent_alerts: Vec<RegionWatcherAlert>,
    },
    #[serde(rename = "session_list_changed", rename_all = "camelCase")]
    SessionListChanged {
        sessions: Vec<CompanionSessionSummary>,
    },
    #[serde(rename = "session_update", rename_all = "camelCase")]
    SessionUpdate {
        session_id: String,
        session: Box<CompanionSessionSummary>,
    },
    #[serde(rename = "thread_updated", rename_all = "camelCase")]
    ThreadUpdated {
        thread: ThreadSummary,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        latest_message: Option<Box<ThreadMessage>>,
    },
    #[serde(rename = "thread_deleted", rename_all = "camelCase")]
    ThreadDeleted { thread_id: String },
    #[serde(rename = "agent_run_update", rename_all = "camelCase")]
    AgentRunUpdate {
        session_id: String,
        run: Box<AgentRunState>,
    },
    #[serde(rename = "agent_step_update", rename_all = "camelCase")]
    AgentStepUpdate {
        session_id: String,
        run_id: String,
        step: Box<AgentStepRecord>,
    },
    #[serde(rename = "agent_lease_update", rename_all = "camelCase")]
    AgentLeaseUpdate {
        session_id: String,
        lease: SessionLeaseSnapshot,
    },
    #[serde(rename = "coop_board_update", rename_all = "camelCase")]
    CoopBoardUpdate {
        session_id: String,
        board: SessionCoopBoardSnapshot,
    },
    #[serde(rename = "approval_queue_update", rename_all = "camelCase")]
    ApprovalQueueUpdate {
        approvals: Vec<CompanionApprovalDetail>,
    },
    #[serde(rename = "region_watcher_update", rename_all = "camelCase")]
    RegionWatcherUpdate {
        session_id: String,
        watcher: Box<RegionWatcherInfo>,
    },
    #[serde(rename = "region_watcher_triggered", rename_all = "camelCase")]
    RegionWatcherTriggered {
        session_id: String,
        alert: Box<RegionWatcherAlert>,
    },
    #[serde(rename = "telemetry_update", rename_all = "camelCase")]
    TelemetryUpdate {
        session_id: String,
        telemetry: SessionTelemetry,
    },
    #[serde(rename = "bridge_disconnect", rename_all = "camelCase")]
    BridgeDisconnect { reason: CompanionDisconnectReason },
}

impl CompanionStreamEvent {
    /// Returns `true` for high-frequency, safely droppable telemetry events when a slow mobile
    /// link's bounded outbound queue fills up. Critical approvals, alerts, runs, threads, and
    /// disconnect notices are never downgraded.
    pub fn is_droppable_telemetry(&self) -> bool {
        matches!(self, Self::TelemetryUpdate { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_bound_hmac_verifies_and_rejects_tampering_or_zero_nonce() {
        let cert: [u8; 32] = rand::random();
        let other_cert: [u8; 32] = loop {
            let candidate: [u8; 32] = rand::random();
            if candidate != cert {
                break candidate;
            }
        };
        let sn: [u8; 32] = loop {
            let candidate: [u8; 32] = rand::random();
            if !is_all_zero_nonce(&candidate) {
                break candidate;
            }
        };
        let cn: [u8; 32] = loop {
            let candidate: [u8; 32] = rand::random();
            if !is_all_zero_nonce(&candidate) {
                break candidate;
            }
        };
        let zero = decode_hex32(&"00".repeat(32)).expect("valid all-zero 64-char hex");
        let tok = "VXDC-DEMO-TEST-ABCD-1234-EFGH";

        let c_mac = compute_companion_client_hmac(tok, &cert, &sn, &cn);
        let s_mac = compute_companion_server_hmac(tok, &cert, &sn, &cn);
        assert_ne!(c_mac, s_mac, "client and server domains must be separated");
        assert!(verify_companion_client_hmac(tok, &cert, &sn, &cn, &c_mac));
        assert!(verify_companion_server_hmac(tok, &cert, &sn, &cn, &s_mac));

        // Wrong cert, wrong token, swapped domain, or zero client nonce must fail closed.
        assert!(!verify_companion_client_hmac(tok, &other_cert, &sn, &cn, &c_mac));
        assert!(!verify_companion_client_hmac("VXDC-DEMO-WRNG-0000-0000-0000", &cert, &sn, &cn, &c_mac));
        assert!(!verify_companion_client_hmac(tok, &cert, &sn, &cn, &s_mac));
        assert!(!verify_companion_client_hmac("", &cert, &sn, &cn, &c_mac));
        let zero_mac = compute_companion_client_hmac(tok, &cert, &sn, &zero);
        assert!(!verify_companion_client_hmac(tok, &cert, &sn, &zero, &zero_mac));

        let hex = encode_hex32(&c_mac);
        assert_eq!(decode_hex32(&hex), Some(c_mac));
        assert!(decode_hex32("short").is_none());
        assert!(decode_hex32(&format!("{}:", &hex[..63])).is_none());
    }

    #[test]
    fn secret_bearing_companion_dtos_redact_debug_output() {
        let req = CompanionVerifyRequest {
            challenge_id: "ch-1".into(),
            client_nonce: "aa".repeat(32),
            client_hmac: "bb".repeat(32),
            device_name: Some("Phone".into()),
        };
        let req_dbg = format!("{req:?}");
        assert!(!req_dbg.contains(&"bb".repeat(16)));
        assert!(req_dbg.contains("[REDACTED]"));

        let resp = CompanionVerifyResponse {
            ok: true,
            server_hmac: "cc".repeat(32),
            session_token: "super-secret-session-tok-9999".into(),
            expires_in_secs: 3600,
            device_id: "cdev-12345678".into(),
            device_label: "Phone".into(),
            desktop_version: "0.2.0".into(),
            desktop_name: "PC".into(),
        };
        let resp_dbg = format!("{resp:?}");
        assert!(!resp_dbg.contains("super-secret-session-tok"));
        assert!(resp_dbg.contains("[REDACTED]"));
    }
}
