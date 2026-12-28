use chrono::{DateTime, Local, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::net::IpAddr;
use std::path::Path;
use std::time::{Duration, Instant};
use versyxdesk_core::desktop::native_proto::{
    TokenRole, is_disallowed_reparse_path, validate_dir_chain_no_disallowed_reparse,
};
use versyxdesk_core::i18n::{self, MsgKey, ResolvedLanguage};
use versyxdesk_core::types::ActiveTransportKind;

pub const AUDIT_HISTORY_FILENAME: &str = "audit-history.json";
pub const MAX_AUDIT_ENTRIES: usize = 50;
pub const MAX_SNAPSHOT_AUDIT_ENTRIES: usize = 25;
pub const MAX_AUDIT_FILENAMES_PER_DIR: usize = 16;
pub const MAX_AUDIT_POWER_ACTIONS: usize = 16;

const MAX_AUDIT_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_AUTH_REJECTED_ENTRIES: usize = 10;
const MAX_KNOCK_REJECTED_ENTRIES: usize = 10;
const AUTH_REJECT_COALESCE_WINDOW: Duration = Duration::from_secs(60);
const AUTH_REJECT_NOTIFY_INTERVAL: Duration = Duration::from_secs(5);
const AUTH_REJECT_GLOBAL_NOTIFY_INTERVAL: Duration = Duration::from_secs(2);
const MAX_AUTH_REJECT_TRACKED_IPS: usize = 64;
const MAX_CLIENT_NAME_CHARS: usize = 64;
const MAX_PEER_IP_CHARS: usize = 64;
const MAX_FILENAME_CHARS: usize = 128;
const MAX_POWER_ACTION_CHARS: usize = 32;
const MAX_TOKEN_LABEL_CHARS: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionAuditOutcome {
    Active,
    Closed,
    HostDisconnected,
    HostShutdown,
    HostPowerSleep,
    TokenExpired,
    TokenRevoked,
    AuthRejected,
    ApprovalDenied,
    ApprovalTimedOut,
    Error,
}

impl SessionAuditOutcome {
    pub fn label(self, locked_out: bool) -> &'static str {
        match self {
            Self::Active => "Live",
            Self::Closed => "Closed",
            Self::HostDisconnected => "Disconnected",
            Self::HostShutdown => "Host restart",
            Self::HostPowerSleep => "Host sleep",
            Self::TokenExpired => "Expired",
            Self::TokenRevoked => "Revoked",
            Self::AuthRejected => {
                if locked_out {
                    "Locked out"
                } else {
                    "Auth failed"
                }
            }
            Self::ApprovalDenied => "Denied",
            Self::ApprovalTimedOut => "Timed out",
            Self::Error => "Dropped",
        }
    }

    pub fn localized_label(
        self,
        locked_out: bool,
        lang: ResolvedLanguage,
    ) -> std::borrow::Cow<'static, str> {
        let key = match self {
            Self::Active => MsgKey::HostAuditOutcomeLive,
            Self::Closed => MsgKey::HostAuditOutcomeClosed,
            Self::HostDisconnected => MsgKey::HostAuditOutcomeDisconnected,
            Self::HostShutdown => MsgKey::HostAuditOutcomeHostRestart,
            Self::HostPowerSleep => MsgKey::HostAuditOutcomeHostSleep,
            Self::TokenExpired => MsgKey::HostAuditOutcomeExpired,
            Self::TokenRevoked => MsgKey::HostAuditOutcomeRevoked,
            Self::AuthRejected => {
                if locked_out {
                    MsgKey::HostAuditOutcomeLockedOut
                } else {
                    MsgKey::HostAuditOutcomeAuthFailed
                }
            }
            Self::ApprovalDenied => MsgKey::HostAuditOutcomeDenied,
            Self::ApprovalTimedOut => MsgKey::HostAuditOutcomeTimedOut,
            Self::Error => MsgKey::HostAuditOutcomeDropped,
        };
        i18n::t(lang, key)
    }
}

pub(crate) fn localized_token_role_label(
    role: TokenRole,
    lang: ResolvedLanguage,
) -> std::borrow::Cow<'static, str> {
    let key = match role {
        TokenRole::Owner => MsgKey::CommonTokenRoleOwner,
        TokenRole::SupportGuest => MsgKey::CommonTokenRoleSupportGuest,
        TokenRole::AiAgent => MsgKey::CommonTokenRoleAiAgent,
        TokenRole::ViewOnly => MsgKey::CommonTokenRoleViewOnly,
        TokenRole::Custom => MsgKey::CommonTokenRoleCustom,
    };
    i18n::t(lang, key)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAuditEntry {
    pub id: u64,
    pub client_name: String,
    pub peer_ip: String,
    pub connected_at_iso: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disconnected_at_iso: Option<String>,
    #[serde(default)]
    pub duration_secs: u64,
    pub outcome: SessionAuditOutcome,
    #[serde(default)]
    pub files_received: Vec<String>,
    #[serde(default)]
    pub files_sent: Vec<String>,
    #[serde(default)]
    pub extra_files_received: u32,
    #[serde(default)]
    pub extra_files_sent: u32,
    #[serde(default)]
    pub bytes_received: u64,
    #[serde(default)]
    pub bytes_sent: u64,
    #[serde(default)]
    pub power_actions: Vec<String>,
    #[serde(default)]
    pub extra_power_actions: u32,
    /// Labels of opened ConPTY remote shell sessions (e.g. "PowerShell", "CMD") — NEVER commands or output.
    #[serde(default)]
    pub shell_sessions: Vec<String>,
    #[serde(default)]
    pub extra_shell_sessions: u32,
    #[serde(default)]
    pub attempt_count: u32,
    #[serde(default)]
    pub locked_out: bool,
    /// Optional human-readable label of the scoped/guest token used to authenticate (never raw secret).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_label: Option<String>,
    /// Role of the access token used to authenticate (`Owner`, `ViewOnly`, `SupportGuest`, `AiAgent`, `Custom`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_role: Option<TokenRole>,
    /// Underlying transport used for this connection (`quic` or `tcp`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<ActiveTransportKind>,
}

impl SessionAuditEntry {
    /// Timestamp to display in the Activity list & summary: latest attempt time for coalesced
    /// `AuthRejected` events (so newest-first ordering matches the timestamp), and session start
    /// time for authenticated sessions.
    pub fn display_timestamp_iso(&self) -> &str {
        if self.outcome == SessionAuditOutcome::AuthRejected {
            self.disconnected_at_iso
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&self.connected_at_iso)
        } else {
            &self.connected_at_iso
        }
    }
}

/// Non-mutating disk preview produced by `AuditLog::serialize_cleared_preview_for_disk`.
pub struct ClearedAuditPreview {
    pub pre_rev: u64,
    pub cleared_ids: HashSet<u64>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedAuditLog {
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    entries: Vec<SessionAuditEntry>,
}

/// Bounded in-memory and on-disk ring of recent remote desktop connections,
/// file transfers, remote power actions, and failed authentication events.
///
/// Entries are stored newest-first (`entries[0]` is most recent).
#[derive(Debug)]
pub struct AuditLog {
    next_id: u64,
    revision: u64,
    entries: Vec<SessionAuditEntry>,
    active_started_at: HashMap<u64, Instant>,
    auth_reject_last_mono: HashMap<u64, Instant>,
    last_auth_reject_emit: HashMap<String, Instant>,
    last_global_auth_reject_emit: Option<Instant>,
    throttled_dirty: bool,
}

impl Default for AuditLog {
    fn default() -> Self {
        Self {
            next_id: 1,
            revision: 0,
            entries: Vec::new(),
            active_started_at: HashMap::new(),
            auth_reject_last_mono: HashMap::new(),
            last_auth_reject_emit: HashMap::new(),
            last_global_auth_reject_emit: None,
            throttled_dirty: false,
        }
    }
}

fn is_unsafe_display_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
        )
}

/// Sanitizes untrusted display strings (client names, peer IPs, filenames, action labels)
/// by stripping all control characters, Unicode line/paragraph separators, and BiDi overrides.
pub fn sanitize_audit_text(raw: &str, max_chars: usize, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| !is_unsafe_display_char(c))
        .take(max_chars)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn now_utc_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn sanitize_loaded_entry(mut entry: SessionAuditEntry) -> (SessionAuditEntry, bool) {
    entry.client_name = sanitize_audit_text(&entry.client_name, MAX_CLIENT_NAME_CHARS, "client");
    entry.peer_ip = sanitize_audit_text(&entry.peer_ip, MAX_PEER_IP_CHARS, "unknown");
    entry.connected_at_iso = sanitize_audit_text(&entry.connected_at_iso, 40, "");
    entry.disconnected_at_iso = entry
        .disconnected_at_iso
        .map(|s| sanitize_audit_text(&s, 40, ""))
        .filter(|s| !s.is_empty());
    entry.token_label = entry
        .token_label
        .map(|s| sanitize_audit_text(&s, MAX_TOKEN_LABEL_CHARS, ""))
        .filter(|s| !s.is_empty());

    let mut clean_recv = Vec::with_capacity(entry.files_received.len().min(MAX_AUDIT_FILENAMES_PER_DIR));
    let mut dropped_recv = 0u32;
    for f in entry.files_received {
        if clean_recv.len() < MAX_AUDIT_FILENAMES_PER_DIR {
            clean_recv.push(sanitize_audit_text(&f, MAX_FILENAME_CHARS, "file"));
        } else {
            dropped_recv = dropped_recv.saturating_add(1);
        }
    }
    entry.files_received = clean_recv;
    entry.extra_files_received = entry.extra_files_received.saturating_add(dropped_recv);

    let mut clean_sent = Vec::with_capacity(entry.files_sent.len().min(MAX_AUDIT_FILENAMES_PER_DIR));
    let mut dropped_sent = 0u32;
    for f in entry.files_sent {
        if clean_sent.len() < MAX_AUDIT_FILENAMES_PER_DIR {
            clean_sent.push(sanitize_audit_text(&f, MAX_FILENAME_CHARS, "file"));
        } else {
            dropped_sent = dropped_sent.saturating_add(1);
        }
    }
    entry.files_sent = clean_sent;
    entry.extra_files_sent = entry.extra_files_sent.saturating_add(dropped_sent);

    let mut clean_power = Vec::with_capacity(entry.power_actions.len().min(MAX_AUDIT_POWER_ACTIONS));
    let mut dropped_power = 0u32;
    for p in entry.power_actions {
        if clean_power.len() < MAX_AUDIT_POWER_ACTIONS {
            clean_power.push(sanitize_audit_text(&p, MAX_POWER_ACTION_CHARS, "action"));
        } else {
            dropped_power = dropped_power.saturating_add(1);
        }
    }
    entry.power_actions = clean_power;
    entry.extra_power_actions = entry.extra_power_actions.saturating_add(dropped_power);

    let mut clean_shells = Vec::new();
    let mut dropped_shells = 0u32;
    for s in entry.shell_sessions {
        if clean_shells.len() < MAX_AUDIT_POWER_ACTIONS {
            clean_shells.push(sanitize_audit_text(&s, MAX_POWER_ACTION_CHARS, "shell"));
        } else {
            dropped_shells = dropped_shells.saturating_add(1);
        }
    }
    entry.shell_sessions = clean_shells;
    entry.extra_shell_sessions = entry.extra_shell_sessions.saturating_add(dropped_shells);

    let mut recovered_orphan = false;
    // Any session still marked `Active` on disk belonged to a previous host process that
    // terminated unexpectedly (power loss, crash, or hard service kill).
    if entry.outcome == SessionAuditOutcome::Active {
        entry.outcome = SessionAuditOutcome::HostShutdown;
        recovered_orphan = true;
    }

    (entry, recovered_orphan)
}

impl AuditLog {
    /// Loads `<data_dir>/audit-history.json` with strict size/reparse bounds.
    /// Returns an empty log if the file is missing, unreadable, or corrupt.
    pub fn load_from_dir(data_dir: &Path) -> Self {
        match std::fs::symlink_metadata(data_dir) {
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => return Self::default(),
            Err(err) => {
                tracing::warn!(
                    "Failed inspecting audit directory {}: {err}",
                    data_dir.display()
                );
                return Self::default();
            }
        }
        if let Err(err) = validate_dir_chain_no_disallowed_reparse(data_dir) {
            tracing::warn!("Refusing to load audit log from {}: {err}", data_dir.display());
            return Self::default();
        }
        let path = data_dir.join(AUDIT_HISTORY_FILENAME);
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(err) if err.kind() == ErrorKind::NotFound => return Self::default(),
            Err(err) => {
                tracing::warn!("Failed inspecting audit history at {}: {err}", path.display());
                return Self::default();
            }
        };
        if is_disallowed_reparse_path(&path).unwrap_or(true) || !meta.is_file() {
            tracing::warn!(
                "Refusing to load audit log from non-regular or disallowed reparse path: {}",
                path.display()
            );
            return Self::default();
        }
        let Ok(file) = File::open(&path) else {
            return Self::default();
        };
        let mut buf = Vec::new();
        if file
            .take(MAX_AUDIT_FILE_BYTES + 1)
            .read_to_end(&mut buf)
            .is_err()
        {
            tracing::warn!("Failed reading audit history at {}", path.display());
            return Self::default();
        }
        if buf.len() as u64 > MAX_AUDIT_FILE_BYTES {
            tracing::warn!(
                "Ignoring oversized audit history (> {MAX_AUDIT_FILE_BYTES} bytes) at {}",
                path.display()
            );
            return Self::default();
        }
        let parsed: PersistedAuditLog = match serde_json::from_slice(&buf) {
            Ok(p) => p,
            Err(err) => {
                tracing::warn!(
                    "Ignoring corrupt audit history at {}: {err}",
                    path.display()
                );
                return Self::default();
            }
        };

        let mut recovered_any_orphan = false;
        let mut entries: Vec<SessionAuditEntry> = parsed
            .entries
            .into_iter()
            .take(MAX_AUDIT_ENTRIES)
            .map(|e| {
                let (clean, recovered) = sanitize_loaded_entry(e);
                recovered_any_orphan |= recovered;
                clean
            })
            .collect();
        // Enforce auth-rejection & knock-rejection caps on loaded files too.
        let mut seen_rejected = 0usize;
        let mut seen_knock_rejected = 0usize;
        entries.retain(|e| {
            if e.outcome == SessionAuditOutcome::AuthRejected {
                seen_rejected += 1;
                seen_rejected <= MAX_AUTH_REJECTED_ENTRIES
            } else if matches!(
                e.outcome,
                SessionAuditOutcome::ApprovalDenied | SessionAuditOutcome::ApprovalTimedOut
            ) {
                seen_knock_rejected += 1;
                seen_knock_rejected <= MAX_KNOCK_REJECTED_ENTRIES
            } else {
                true
            }
        });

        let max_existing_id = entries.iter().map(|e| e.id).max().unwrap_or(0);
        let next_id = parsed.next_id.max(max_existing_id.saturating_add(1)).max(1);
        Self {
            next_id,
            revision: u64::from(recovered_any_orphan),
            entries,
            active_started_at: HashMap::new(),
            auth_reject_last_mono: HashMap::new(),
            last_auth_reject_emit: HashMap::new(),
            last_global_auth_reject_emit: None,
            throttled_dirty: false,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Promotes any throttled in-memory `AuthRejected` updates into a new revision so a clean
    /// shutdown flush persists the latest attempt counter before process exit.
    pub fn promote_throttled_dirty(&mut self) {
        if self.throttled_dirty {
            self.throttled_dirty = false;
            self.revision = self.revision.saturating_add(1);
        }
    }

    pub fn clearable_completed_ids(&self) -> HashSet<u64> {
        self.entries
            .iter()
            .filter(|e| e.outcome != SessionAuditOutcome::Active)
            .map(|e| e.id)
            .collect()
    }

    fn serialize_entries_within_budget(
        next_id: u64,
        entries: Vec<SessionAuditEntry>,
    ) -> Result<Vec<u8>, String> {
        let persisted = PersistedAuditLog { next_id, entries };
        let bytes = serde_json::to_vec_pretty(&persisted)
            .map_err(|e| format!("Failed serializing audit history: {e}"))?;
        if bytes.len() as u64 <= MAX_AUDIT_FILE_BYTES {
            return Ok(bytes);
        }
        // Fallback to compact JSON, and if still above cap, trim oldest non-active rows so
        // persisted files can never exceed `MAX_AUDIT_FILE_BYTES` and be dropped on reload.
        let mut trimmed = persisted;
        loop {
            let compact = serde_json::to_vec(&trimmed)
                .map_err(|e| format!("Failed serializing compact audit history: {e}"))?;
            if compact.len() as u64 <= MAX_AUDIT_FILE_BYTES || trimmed.entries.is_empty() {
                return Ok(compact);
            }
            if let Some(idx) = trimmed
                .entries
                .iter()
                .rposition(|e| e.outcome != SessionAuditOutcome::Active)
            {
                trimmed.entries.remove(idx);
            } else {
                trimmed.entries.pop();
            }
        }
    }

    pub fn serialize_for_disk(&self) -> Result<(u64, Vec<u8>), String> {
        let mut snapshot_entries = self.entries.clone();
        for entry in &mut snapshot_entries {
            if entry.outcome == SessionAuditOutcome::Active
                && let Some(started) = self.active_started_at.get(&entry.id)
            {
                entry.duration_secs = started.elapsed().as_secs();
            }
        }
        let bytes = Self::serialize_entries_within_budget(self.next_id, snapshot_entries)?;
        Ok((self.revision, bytes))
    }

    /// Serializes a non-mutating preview of the log with all currently completed entries removed
    /// (retaining only live `Active` sessions). Returns `Ok(None)` when there are no completed
    /// entries to clear. Used by write-before-mutate `clear_audit_history` so a disk-write error
    /// never clobbers concurrent live sessions, transfers, or disconnects.
    pub fn serialize_cleared_preview_for_disk(&self) -> Result<Option<ClearedAuditPreview>, String> {
        let cleared_ids = self.clearable_completed_ids();
        if cleared_ids.is_empty() {
            return Ok(None);
        }
        let active_only: Vec<SessionAuditEntry> = self
            .entries
            .iter()
            .filter(|e| e.outcome == SessionAuditOutcome::Active)
            .cloned()
            .map(|mut entry| {
                if let Some(started) = self.active_started_at.get(&entry.id) {
                    entry.duration_secs = started.elapsed().as_secs();
                }
                entry
            })
            .collect();
        let bytes = Self::serialize_entries_within_budget(self.next_id, active_only)?;
        Ok(Some(ClearedAuditPreview {
            pre_rev: self.revision,
            cleared_ids,
            bytes,
        }))
    }

    /// Removes only non-`Active` entries whose IDs are in `ids`, leaving any newly added live
    /// sessions or concurrent events untouched.
    pub fn clear_completed_ids(&mut self, ids: &HashSet<u64>) -> (bool, u64, bool) {
        let before_len = self.entries.len();
        self.entries
            .retain(|e| e.outcome == SessionAuditOutcome::Active || !ids.contains(&e.id));
        let active_ids: Vec<u64> = self
            .entries
            .iter()
            .filter(|e| e.outcome == SessionAuditOutcome::Active)
            .map(|e| e.id)
            .collect();
        self.active_started_at
            .retain(|id, _| active_ids.contains(id));
        let remaining_ids: HashSet<u64> = self.entries.iter().map(|e| e.id).collect();
        self.auth_reject_last_mono
            .retain(|id, _| remaining_ids.contains(id));
        let has_remaining_rejected = self
            .entries
            .iter()
            .any(|e| e.outcome == SessionAuditOutcome::AuthRejected);
        if !has_remaining_rejected {
            self.last_auth_reject_emit.clear();
            self.last_global_auth_reject_emit = None;
            self.throttled_dirty = false;
        }
        let removed_any = self.entries.len() != before_len;
        if removed_any {
            self.revision = self.revision.saturating_add(1);
        }
        (removed_any, self.revision, self.throttled_dirty)
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        id
    }

    fn trim_ring(&mut self) {
        while self.entries.len() > MAX_AUDIT_ENTRIES {
            // Prefer evicting the oldest completed entry so an active session is never dropped.
            if let Some(idx) = self
                .entries
                .iter()
                .rposition(|e| e.outcome != SessionAuditOutcome::Active)
            {
                let removed = self.entries.remove(idx);
                self.active_started_at.remove(&removed.id);
                self.auth_reject_last_mono.remove(&removed.id);
            } else if let Some(removed) = self.entries.pop() {
                self.active_started_at.remove(&removed.id);
                self.auth_reject_last_mono.remove(&removed.id);
            }
        }
    }

    #[cfg(test)]
    pub fn record_session_start(&mut self, client_name: &str, peer_ip: IpAddr) -> u64 {
        self.record_session_start_with_token_and_transport(client_name, peer_ip, None, None, None)
    }

    #[cfg(test)]
    pub fn record_session_start_with_token(
        &mut self,
        client_name: &str,
        peer_ip: IpAddr,
        token_label: Option<&str>,
        token_role: Option<TokenRole>,
    ) -> u64 {
        self.record_session_start_with_token_and_transport(
            client_name,
            peer_ip,
            token_label,
            token_role,
            None,
        )
    }

    pub fn record_session_start_with_token_and_transport(
        &mut self,
        client_name: &str,
        peer_ip: IpAddr,
        token_label: Option<&str>,
        token_role: Option<TokenRole>,
        transport: Option<ActiveTransportKind>,
    ) -> u64 {
        let id = self.alloc_id();
        let clean_token_label = token_label
            .map(|s| sanitize_audit_text(s, MAX_TOKEN_LABEL_CHARS, ""))
            .filter(|s| !s.is_empty());
        let entry = SessionAuditEntry {
            id,
            client_name: sanitize_audit_text(client_name, MAX_CLIENT_NAME_CHARS, "client"),
            peer_ip: sanitize_audit_text(&peer_ip.to_string(), MAX_PEER_IP_CHARS, "unknown"),
            connected_at_iso: now_utc_iso(),
            disconnected_at_iso: None,
            duration_secs: 0,
            outcome: SessionAuditOutcome::Active,
            files_received: Vec::new(),
            files_sent: Vec::new(),
            extra_files_received: 0,
            extra_files_sent: 0,
            bytes_received: 0,
            bytes_sent: 0,
            power_actions: Vec::new(),
            extra_power_actions: 0,
            shell_sessions: Vec::new(),
            extra_shell_sessions: 0,
            attempt_count: 0,
            locked_out: false,
            token_label: clean_token_label,
            token_role,
            transport,
        };
        self.active_started_at.insert(id, Instant::now());
        self.entries.insert(0, entry);
        self.trim_ring();
        self.revision = self.revision.saturating_add(1);
        id
    }

    pub fn record_file_received(&mut self, session_id: u64, filename: &str, bytes: u64) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == session_id) else {
            return false;
        };
        let clean = sanitize_audit_text(filename, MAX_FILENAME_CHARS, "file");
        if entry.files_received.len() < MAX_AUDIT_FILENAMES_PER_DIR {
            entry.files_received.push(clean);
        } else {
            entry.extra_files_received = entry.extra_files_received.saturating_add(1);
        }
        entry.bytes_received = entry.bytes_received.saturating_add(bytes);
        self.revision = self.revision.saturating_add(1);
        true
    }

    pub fn record_file_sent(&mut self, session_id: u64, filename: &str, bytes: u64) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == session_id) else {
            return false;
        };
        let clean = sanitize_audit_text(filename, MAX_FILENAME_CHARS, "file");
        if entry.files_sent.len() < MAX_AUDIT_FILENAMES_PER_DIR {
            entry.files_sent.push(clean);
        } else {
            entry.extra_files_sent = entry.extra_files_sent.saturating_add(1);
        }
        entry.bytes_sent = entry.bytes_sent.saturating_add(bytes);
        self.revision = self.revision.saturating_add(1);
        true
    }

    pub fn record_power_action(&mut self, session_id: u64, action_label: &str) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == session_id) else {
            return false;
        };
        let clean = sanitize_audit_text(action_label, MAX_POWER_ACTION_CHARS, "action");
        if entry.power_actions.len() < MAX_AUDIT_POWER_ACTIONS {
            entry.power_actions.push(clean);
        } else {
            entry.extra_power_actions = entry.extra_power_actions.saturating_add(1);
        }
        self.revision = self.revision.saturating_add(1);
        true
    }

    pub fn record_shell_started(&mut self, session_id: u64, shell_label: &str) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == session_id) else {
            return false;
        };
        let clean = sanitize_audit_text(shell_label, MAX_POWER_ACTION_CHARS, "shell");
        if entry.shell_sessions.len() < MAX_AUDIT_POWER_ACTIONS {
            entry.shell_sessions.push(clean);
        } else {
            entry.extra_shell_sessions = entry.extra_shell_sessions.saturating_add(1);
        }
        self.revision = self.revision.saturating_add(1);
        true
    }

    pub fn record_session_end(
        &mut self,
        session_id: u64,
        duration_secs: u64,
        outcome: SessionAuditOutcome,
    ) -> bool {
        let elapsed_override = self
            .active_started_at
            .remove(&session_id)
            .map(|started| started.elapsed().as_secs());
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == session_id) else {
            return false;
        };
        entry.duration_secs = elapsed_override.unwrap_or(duration_secs).max(duration_secs);
        entry.disconnected_at_iso = Some(now_utc_iso());
        entry.outcome = if outcome == SessionAuditOutcome::Active {
            SessionAuditOutcome::Closed
        } else {
            outcome
        };
        self.revision = self.revision.saturating_add(1);
        true
    }

    /// Records a failed or rate-limited authentication attempt without ever logging any
    /// caller-supplied access token or secret material.
    ///
    /// Repeated rejections from the same IP within `AUTH_REJECT_COALESCE_WINDOW` are
    /// coalesced into the existing entry, and total `AuthRejected` entries are capped at
    /// `MAX_AUTH_REJECTED_ENTRIES` so brute-force floods can never evict legitimate sessions.
    ///
    /// Returns `true` when the caller should notify the UI and schedule background disk
    /// persistence (immediate on new row creation or first transition to `locked_out = true`,
    /// otherwise throttled to at most once every `AUTH_REJECT_NOTIFY_INTERVAL` per IP so
    /// locked-out TCP floods cannot amplify fsyncs or UI repaints).
    pub fn record_auth_rejected(
        &mut self,
        peer_ip: IpAddr,
        client_name: &str,
        locked_out: bool,
    ) -> bool {
        let now = Utc::now();
        let now_mono = Instant::now();
        let now_iso = now.to_rfc3339_opts(SecondsFormat::Secs, true);
        let peer_str = sanitize_audit_text(&peer_ip.to_string(), MAX_PEER_IP_CHARS, "unknown");
        let clean_name = sanitize_audit_text(
            client_name,
            MAX_CLIENT_NAME_CHARS,
            "Unauthenticated client",
        );

        // Coalesce repeated failures from the same IP within `AUTH_REJECT_COALESCE_WINDOW` using
        // monotonic `Instant` (immune to NTP/wall-clock jumps). Never coalesce a fresh unlocked
        // failure into an older `locked_out` row (which would mislabel a post-lockout failure as
        // "Locked out").
        if let Some(pos) = self.entries.iter().position(|e| {
            if e.outcome != SessionAuditOutcome::AuthRejected || e.peer_ip != peer_str {
                return false;
            }
            if e.locked_out && !locked_out {
                return false;
            }
            self.auth_reject_last_mono
                .get(&e.id)
                .is_some_and(|last| now_mono.duration_since(*last) <= AUTH_REJECT_COALESCE_WINDOW)
        }) {
            let mut existing = self.entries.remove(pos);
            let newly_locked = !existing.locked_out && locked_out;
            existing.attempt_count = existing.attempt_count.saturating_add(1);
            existing.locked_out = existing.locked_out || locked_out;
            existing.disconnected_at_iso = Some(now_iso);
            if existing.client_name == "Unauthenticated client"
                && clean_name != "Unauthenticated client"
            {
                existing.client_name = clean_name;
            }
            let entry_id = existing.id;
            self.auth_reject_last_mono.insert(entry_id, now_mono);
            self.entries.insert(0, existing);
            let per_ip_elapsed = self
                .last_auth_reject_emit
                .get(&peer_str)
                .is_none_or(|last| now_mono.duration_since(*last) >= AUTH_REJECT_NOTIFY_INTERVAL);
            let global_elapsed = self.last_global_auth_reject_emit.is_none_or(|last| {
                now_mono.duration_since(last) >= AUTH_REJECT_GLOBAL_NOTIFY_INTERVAL
            });
            if newly_locked || (per_ip_elapsed && global_elapsed) {
                self.record_auth_reject_emit_time(peer_str, now_mono);
                self.last_global_auth_reject_emit = Some(now_mono);
                self.throttled_dirty = false;
                self.revision = self.revision.saturating_add(1);
                return true;
            }
            self.throttled_dirty = true;
            return false;
        }

        // Cap total AuthRejected rows so distributed brute-force traffic cannot evict real sessions.
        let rejected_count = self
            .entries
            .iter()
            .filter(|e| e.outcome == SessionAuditOutcome::AuthRejected)
            .count();
        if rejected_count >= MAX_AUTH_REJECTED_ENTRIES
            && let Some(oldest_rejected_idx) = self
                .entries
                .iter()
                .rposition(|e| e.outcome == SessionAuditOutcome::AuthRejected)
        {
            let removed = self.entries.remove(oldest_rejected_idx);
            self.auth_reject_last_mono.remove(&removed.id);
        }

        let id = self.alloc_id();
        self.auth_reject_last_mono.insert(id, now_mono);
        self.entries.insert(
            0,
            SessionAuditEntry {
                id,
                client_name: clean_name,
                peer_ip: peer_str.clone(),
                connected_at_iso: now_iso.clone(),
                disconnected_at_iso: Some(now_iso),
                duration_secs: 0,
                outcome: SessionAuditOutcome::AuthRejected,
                files_received: Vec::new(),
                files_sent: Vec::new(),
                extra_files_received: 0,
                extra_files_sent: 0,
                bytes_received: 0,
                bytes_sent: 0,
                power_actions: Vec::new(),
                extra_power_actions: 0,
                shell_sessions: Vec::new(),
                extra_shell_sessions: 0,
                attempt_count: 1,
                locked_out,
                token_label: None,
                token_role: None,
                transport: None,
            },
        );
        self.trim_ring();
        // Global debounce across distinct IPs too so a distributed multi-IP flood cannot trigger
        // unbounded fsyncs or UI repaints.
        let global_elapsed = self.last_global_auth_reject_emit.is_none_or(|last| {
            now_mono.duration_since(last) >= AUTH_REJECT_GLOBAL_NOTIFY_INTERVAL
        });
        if locked_out || global_elapsed {
            self.record_auth_reject_emit_time(peer_str, now_mono);
            self.last_global_auth_reject_emit = Some(now_mono);
            self.throttled_dirty = false;
            self.revision = self.revision.saturating_add(1);
            true
        } else {
            self.record_auth_reject_emit_time(peer_str, now_mono);
            self.throttled_dirty = true;
            false
        }
    }

    fn record_auth_reject_emit_time(&mut self, peer_ip: String, now: Instant) {
        if self.last_auth_reject_emit.len() >= MAX_AUTH_REJECT_TRACKED_IPS {
            self.last_auth_reject_emit
                .retain(|_, ts| now.duration_since(*ts) < Duration::from_secs(120));
            if self.last_auth_reject_emit.len() >= MAX_AUTH_REJECT_TRACKED_IPS {
                self.last_auth_reject_emit.clear();
            }
        }
        self.last_auth_reject_emit.insert(peer_ip, now);
    }

    /// Records an Attended "Knock to Connect" rejection (owner denied or 30s timeout).
    /// Capped at `MAX_KNOCK_REJECTED_ENTRIES` so repeated knocks can never evict real sessions.
    pub fn record_knock_rejected(
        &mut self,
        peer_ip: IpAddr,
        client_name: &str,
        timed_out: bool,
        token_label: Option<&str>,
        token_role: Option<TokenRole>,
    ) {
        let now_iso = now_utc_iso();
        let peer_str = sanitize_audit_text(&peer_ip.to_string(), MAX_PEER_IP_CHARS, "unknown");
        let clean_name = sanitize_audit_text(client_name, MAX_CLIENT_NAME_CHARS, "client");
        let clean_token_label = token_label
            .map(|s| sanitize_audit_text(s, MAX_TOKEN_LABEL_CHARS, ""))
            .filter(|s| !s.is_empty());
        let outcome = if timed_out {
            SessionAuditOutcome::ApprovalTimedOut
        } else {
            SessionAuditOutcome::ApprovalDenied
        };

        let knock_count = self
            .entries
            .iter()
            .filter(|e| {
                matches!(
                    e.outcome,
                    SessionAuditOutcome::ApprovalDenied | SessionAuditOutcome::ApprovalTimedOut
                )
            })
            .count();
        if knock_count >= MAX_KNOCK_REJECTED_ENTRIES
            && let Some(oldest_idx) = self.entries.iter().rposition(|e| {
                matches!(
                    e.outcome,
                    SessionAuditOutcome::ApprovalDenied | SessionAuditOutcome::ApprovalTimedOut
                )
            })
        {
            self.entries.remove(oldest_idx);
        }

        let id = self.alloc_id();
        self.entries.insert(
            0,
            SessionAuditEntry {
                id,
                client_name: clean_name,
                peer_ip: peer_str,
                connected_at_iso: now_iso.clone(),
                disconnected_at_iso: Some(now_iso),
                duration_secs: 0,
                outcome,
                files_received: Vec::new(),
                files_sent: Vec::new(),
                extra_files_received: 0,
                extra_files_sent: 0,
                bytes_received: 0,
                bytes_sent: 0,
                power_actions: Vec::new(),
                extra_power_actions: 0,
                shell_sessions: Vec::new(),
                extra_shell_sessions: 0,
                attempt_count: 1,
                locked_out: false,
                token_label: clean_token_label,
                token_role,
                transport: None,
            },
        );
        self.trim_ring();
        self.revision = self.revision.saturating_add(1);
    }

    pub fn snapshot_recent(&self, limit: usize) -> Vec<SessionAuditEntry> {
        let cap = limit.min(MAX_AUDIT_ENTRIES);
        self.entries
            .iter()
            .take(cap)
            .cloned()
            .map(|mut entry| {
                if entry.outcome == SessionAuditOutcome::Active
                    && let Some(started) = self.active_started_at.get(&entry.id)
                {
                    entry.duration_secs = started.elapsed().as_secs();
                }
                entry
            })
            .collect()
    }

    pub fn clear(&mut self) -> bool {
        // Removing completed & rejected history while preserving any live Active session ensures
        // the host owner never loses visibility of who is currently connected.
        let before_len = self.entries.len();
        self.entries
            .retain(|e| e.outcome == SessionAuditOutcome::Active);
        let active_ids: Vec<u64> = self.entries.iter().map(|e| e.id).collect();
        self.active_started_at
            .retain(|id, _| active_ids.contains(id));
        if self.entries.len() != before_len {
            self.auth_reject_last_mono.clear();
            self.last_auth_reject_emit.clear();
            self.last_global_auth_reject_emit = None;
            self.throttled_dirty = false;
            self.revision = self.revision.saturating_add(1);
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub fn has_clearable_entries(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.outcome != SessionAuditOutcome::Active)
    }
}

/// Formats a compact local-time display string for an RFC 3339 audit timestamp.
#[cfg(test)]
pub fn format_audit_timestamp(iso: &str) -> String {
    format_audit_timestamp_localized(iso, ResolvedLanguage::ENGLISH)
}

/// Formats a localized compact local-time display string for an RFC 3339 audit timestamp.
pub fn format_audit_timestamp_localized(iso: &str, lang: ResolvedLanguage) -> String {
    let Ok(parsed) = DateTime::parse_from_rfc3339(iso) else {
        return sanitize_audit_text(iso, 19, "");
    };
    let local_dt = parsed.with_timezone(&Local);
    let today = Local::now().date_naive();
    let hm = local_dt.format("%H:%M").to_string();
    if local_dt.date_naive() == today {
        i18n::t_fmt(lang, MsgKey::HostAuditTimeToday, &[("time", &hm)])
    } else if lang.locale == i18n::Locale::En && !lang.pseudo {
        local_dt.format("%b %d %H:%M").to_string()
    } else {
        format!(
            "{} {}",
            i18n::format_date_short(lang.locale, local_dt.date_naive()),
            hm
        )
    }
}

/// Formats a locale-aware compact byte count (`0 B`, `1.2 KB`, `42.5 MB`, `1.4 GB`).
pub fn format_audit_bytes_localized(bytes: u64, lang: ResolvedLanguage) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{} GB", i18n::format_decimal(lang.locale, b / GB, 1))
    } else if b >= MB {
        format!("{} MB", i18n::format_decimal(lang.locale, b / MB, 1))
    } else if b >= KB {
        format!("{} KB", i18n::format_decimal(lang.locale, b / KB, 1))
    } else {
        format!("{} B", i18n::format_integer(lang.locale, bytes))
    }
}

fn format_duration_hms(total: u64) -> String {
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

/// Builds a sanitized, human-readable plain-text audit summary for the clipboard in English.
/// Never includes access tokens, certificates, or raw OS paths.
#[cfg(test)]
pub fn format_plain_audit_summary(host_name: &str, entries: &[SessionAuditEntry]) -> String {
    format_plain_audit_summary_localized(host_name, entries, ResolvedLanguage::ENGLISH)
}

/// Builds a sanitized, localized plain-text audit summary for the clipboard while keeping the
/// on-disk `audit-history.json` schema strictly canonical English.
pub fn format_plain_audit_summary_localized(
    host_name: &str,
    entries: &[SessionAuditEntry],
    lang: ResolvedLanguage,
) -> String {
    let safe_host = sanitize_audit_text(host_name, 64, "VersyxDesk-Host");
    let mut out = String::new();
    out.push_str(&i18n::t_fmt(
        lang,
        MsgKey::HostAuditSummaryHeader,
        &[("host", &safe_host), ("version", env!("CARGO_PKG_VERSION"))],
    ));
    out.push('\n');
    let exported_ts = now_utc_iso();
    out.push_str(&i18n::t_fmt(
        lang,
        MsgKey::HostAuditSummaryExported,
        &[("timestamp", &exported_ts)],
    ));
    out.push('\n');
    if entries.is_empty() {
        out.push('\n');
        out.push_str(&i18n::t(lang, MsgKey::HostAuditSummaryEmpty));
        out.push('\n');
        return out;
    }
    out.push('\n');
    for entry in entries {
        let name = sanitize_audit_text(&entry.client_name, MAX_CLIENT_NAME_CHARS, "client");
        let ip = sanitize_audit_text(&entry.peer_ip, MAX_PEER_IP_CHARS, "unknown");
        let ts = sanitize_audit_text(entry.display_timestamp_iso(), 40, "unknown");
        let outcome = entry.outcome.localized_label(entry.locked_out, lang);
        let token_attr = match (entry.token_role, entry.token_label.as_deref()) {
            (Some(role), Some(label)) if !label.is_empty() => {
                let role_lbl = localized_token_role_label(role, lang);
                let safe_label = sanitize_audit_text(label, MAX_TOKEN_LABEL_CHARS, "");
                if safe_label.is_empty() {
                    format!(" [{role_lbl}]")
                } else {
                    format!(" [{role_lbl}: {safe_label}]")
                }
            }
            (Some(role), _) if role != TokenRole::Owner => {
                format!(" [{}]", localized_token_role_label(role, lang))
            }
            _ => String::new(),
        };
        if entry.outcome == SessionAuditOutcome::AuthRejected {
            let attempts = entry.attempt_count.max(1);
            out.push_str(&i18n::t_plural(
                lang,
                MsgKey::HostAuditSummaryAuthRejected,
                attempts as u64,
                &[("ts", &ts), ("name", &name), ("ip", &ip), ("outcome", &outcome)],
            ));
            out.push('\n');
        } else if matches!(
            entry.outcome,
            SessionAuditOutcome::ApprovalDenied | SessionAuditOutcome::ApprovalTimedOut
        ) {
            out.push_str(&i18n::t_fmt(
                lang,
                MsgKey::HostAuditSummaryKnockRejected,
                &[
                    ("ts", &ts),
                    ("name", &name),
                    ("ip", &ip),
                    ("token", &token_attr),
                    ("outcome", &outcome),
                ],
            ));
            out.push('\n');
        } else {
            let dur = format_duration_hms(entry.duration_secs);
            out.push_str(&i18n::t_fmt(
                lang,
                MsgKey::HostAuditSummarySession,
                &[
                    ("ts", &ts),
                    ("name", &name),
                    ("ip", &ip),
                    ("token", &token_attr),
                    ("outcome", &outcome),
                    ("duration", &dur),
                ],
            ));
            out.push('\n');
        }

        if !entry.files_received.is_empty() || entry.extra_files_received > 0 {
            let mut list = entry
                .files_received
                .iter()
                .map(|f| sanitize_audit_text(f, MAX_FILENAME_CHARS, "file"))
                .collect::<Vec<_>>()
                .join(", ");
            if entry.extra_files_received > 0 {
                if !list.is_empty() {
                    list.push_str(", ");
                }
                let more_s = i18n::format_integer(lang.locale, entry.extra_files_received as u64);
                list.push_str(&i18n::t_fmt(
                    lang,
                    MsgKey::HostAuditSummaryMore,
                    &[("count", &more_s)],
                ));
            }
            let bytes_s = format_audit_bytes_localized(entry.bytes_received, lang);
            out.push_str(&i18n::t_fmt(
                lang,
                MsgKey::HostAuditSummaryReceived,
                &[("bytes", &bytes_s), ("files", &list)],
            ));
            out.push('\n');
        }
        if !entry.files_sent.is_empty() || entry.extra_files_sent > 0 {
            let mut list = entry
                .files_sent
                .iter()
                .map(|f| sanitize_audit_text(f, MAX_FILENAME_CHARS, "file"))
                .collect::<Vec<_>>()
                .join(", ");
            if entry.extra_files_sent > 0 {
                if !list.is_empty() {
                    list.push_str(", ");
                }
                let more_s = i18n::format_integer(lang.locale, entry.extra_files_sent as u64);
                list.push_str(&i18n::t_fmt(
                    lang,
                    MsgKey::HostAuditSummaryMore,
                    &[("count", &more_s)],
                ));
            }
            let bytes_s = format_audit_bytes_localized(entry.bytes_sent, lang);
            out.push_str(&i18n::t_fmt(
                lang,
                MsgKey::HostAuditSummarySent,
                &[("bytes", &bytes_s), ("files", &list)],
            ));
            out.push('\n');
        }
        if !entry.power_actions.is_empty() || entry.extra_power_actions > 0 {
            let mut list = entry
                .power_actions
                .iter()
                .map(|a| sanitize_audit_text(a, MAX_POWER_ACTION_CHARS, "action"))
                .collect::<Vec<_>>()
                .join(", ");
            if entry.extra_power_actions > 0 {
                if !list.is_empty() {
                    list.push_str(", ");
                }
                let more_s = i18n::format_integer(lang.locale, entry.extra_power_actions as u64);
                list.push_str(&i18n::t_fmt(
                    lang,
                    MsgKey::HostAuditSummaryMore,
                    &[("count", &more_s)],
                ));
            }
            out.push_str(&i18n::t_fmt(
                lang,
                MsgKey::HostAuditSummaryPowerActions,
                &[("actions", &list)],
            ));
            out.push('\n');
        }
        if !entry.shell_sessions.is_empty() || entry.extra_shell_sessions > 0 {
            let mut list = entry
                .shell_sessions
                .iter()
                .map(|s| sanitize_audit_text(s, MAX_POWER_ACTION_CHARS, "shell"))
                .collect::<Vec<_>>()
                .join(", ");
            if entry.extra_shell_sessions > 0 {
                if !list.is_empty() {
                    list.push_str(", ");
                }
                let more_s = i18n::format_integer(lang.locale, entry.extra_shell_sessions as u64);
                list.push_str(&i18n::t_fmt(
                    lang,
                    MsgKey::HostAuditSummaryMore,
                    &[("count", &more_s)],
                ));
            }
            out.push_str(&i18n::t_fmt(
                lang,
                MsgKey::HostAuditSummaryRemoteShells,
                &[("shells", &list)],
            ));
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_test_dir(label: &str) -> std::path::PathBuf {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "versyxdesk-audit-test-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp audit dir");
        dir
    }

    #[test]
    fn sanitize_audit_text_strips_controls_bidi_and_truncates() {
        let raw = "  Work\u{202E}station\r\n\t\u{2028}Admin\u{2066}\u{0007}  ";
        assert_eq!(sanitize_audit_text(raw, 64, "fallback"), "WorkstationAdmin");
        assert_eq!(sanitize_audit_text("\r\n\u{202E}   ", 64, "client"), "client");
        assert_eq!(sanitize_audit_text("abcdefghij", 4, "x"), "abcd");
    }

    #[test]
    fn ring_caps_at_max_entries_and_preserves_active_sessions() {
        let mut log = AuditLog::default();
        let active_id = log.record_session_start("ActiveAdmin", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)));
        for i in 0..(MAX_AUDIT_ENTRIES + 15) {
            let id = log.record_session_start(
                &format!("Client-{i}"),
                IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)),
            );
            log.record_session_end(id, i as u64, SessionAuditOutcome::Closed);
        }
        let all = log.snapshot_recent(MAX_AUDIT_ENTRIES + 10);
        assert_eq!(all.len(), MAX_AUDIT_ENTRIES);
        assert!(
            all.iter().any(|e| e.id == active_id && e.outcome == SessionAuditOutcome::Active),
            "active session must never be evicted by completed sessions"
        );
    }

    #[test]
    fn filenames_and_power_actions_enforce_bounds_with_overflow_counters() {
        let mut log = AuditLog::default();
        let sid = log.record_session_start("Workstation", IpAddr::V4(Ipv4Addr::new(198, 51, 100, 5)));
        for i in 0..(MAX_AUDIT_FILENAMES_PER_DIR + 4) {
            assert!(log.record_file_received(sid, &format!("in-{i}.bin"), 1024));
            assert!(log.record_file_sent(sid, &format!("out-{i}.zip"), 2048));
        }
        for i in 0..(MAX_AUDIT_POWER_ACTIONS + 3) {
            assert!(log.record_power_action(sid, if i % 2 == 0 { "Lock" } else { "Restart" }));
        }
        let snap = log.snapshot_recent(5);
        assert_eq!(snap.len(), 1);
        let e = &snap[0];
        assert_eq!(e.files_received.len(), MAX_AUDIT_FILENAMES_PER_DIR);
        assert_eq!(e.extra_files_received, 4);
        assert_eq!(e.bytes_received, (MAX_AUDIT_FILENAMES_PER_DIR as u64 + 4) * 1024);
        assert_eq!(e.files_sent.len(), MAX_AUDIT_FILENAMES_PER_DIR);
        assert_eq!(e.extra_files_sent, 4);
        assert_eq!(e.bytes_sent, (MAX_AUDIT_FILENAMES_PER_DIR as u64 + 4) * 2048);
        assert_eq!(e.power_actions.len(), MAX_AUDIT_POWER_ACTIONS);
        assert_eq!(e.extra_power_actions, 3);
    }

    #[test]
    fn auth_rejected_coalesces_same_ip_and_cannot_evict_legitimate_sessions() {
        let mut log = AuditLog::default();
        let legit_id = log.record_session_start("Trusted", IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9)));
        log.record_session_end(legit_id, 42, SessionAuditOutcome::Closed);

        // 5 rapid failures from same IP coalesce into 1 row:
        // - 1st creates row (notify=true)
        // - 2nd..4th within 5s are throttled (notify=false)
        // - 5th transitions locked_out false -> true (notify=true)
        // - 6th while already locked out within 5s is throttled (notify=false)
        let attacker = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 99));
        assert!(log.record_auth_rejected(attacker, "BadClient", false));
        assert!(!log.record_auth_rejected(attacker, "BadClient", false));
        assert!(!log.record_auth_rejected(attacker, "BadClient", false));
        assert!(!log.record_auth_rejected(attacker, "BadClient", false));
        assert!(log.record_auth_rejected(attacker, "BadClient", true));
        assert!(!log.record_auth_rejected(attacker, "BadClient", true));
        let snap1 = log.snapshot_recent(10);
        assert_eq!(snap1.len(), 2);
        assert_eq!(snap1[0].outcome, SessionAuditOutcome::AuthRejected);
        assert_eq!(snap1[0].attempt_count, 6);
        assert!(snap1[0].locked_out);

        // Spray 60 distinct attacker IPs — AuthRejected is capped at 10, so legit session survives!
        for octet in 1..=60u8 {
            log.record_auth_rejected(
                IpAddr::V4(Ipv4Addr::new(192, 0, 2, octet)),
                "Scanner",
                false,
            );
        }
        let all = log.snapshot_recent(MAX_AUDIT_ENTRIES);
        let rejected_total = all
            .iter()
            .filter(|e| e.outcome == SessionAuditOutcome::AuthRejected)
            .count();
        assert_eq!(rejected_total, MAX_AUTH_REJECTED_ENTRIES);
        assert!(
            all.iter().any(|e| e.id == legit_id),
            "legitimate session must survive brute-force auth rejection flood"
        );
    }

    #[test]
    fn persist_and_reload_recovers_orphaned_active_sessions_as_host_shutdown() {
        let dir = temp_test_dir("roundtrip");
        let mut log = AuditLog::default();
        let done_id = log.record_session_start("Desk-A", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 20)));
        log.record_file_received(done_id, "report.pdf", 4096);
        log.record_session_end(done_id, 125, SessionAuditOutcome::HostDisconnected);

        let orphan_id = log.record_session_start("Desk-B", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 21)));
        log.record_power_action(orphan_id, "Lock");

        let (_, bytes) = log.serialize_for_disk().expect("serialize");
        versyxdesk_core::store::config::atomic_write_bytes(&dir.join(AUDIT_HISTORY_FILENAME), &bytes)
            .expect("atomic write");

        let reloaded = AuditLog::load_from_dir(&dir);
        let snap = reloaded.snapshot_recent(10);
        assert_eq!(snap.len(), 2);
        assert_eq!(snap[0].id, orphan_id);
        assert_eq!(
            snap[0].outcome,
            SessionAuditOutcome::HostShutdown,
            "persisted Active session from crashed process must become HostShutdown on reload"
        );
        assert_eq!(snap[0].power_actions, vec!["Lock"]);
        assert_eq!(snap[1].id, done_id);
        assert_eq!(snap[1].outcome, SessionAuditOutcome::HostDisconnected);
        assert_eq!(snap[1].duration_secs, 125);
        assert_eq!(snap[1].files_received, vec!["report.pdf"]);

        // Next session gets monotonically higher ID without colliding.
        let mut reloaded_mut = reloaded;
        let next_id = reloaded_mut.record_session_start("Desk-C", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 22)));
        assert!(next_id > orphan_id);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_removes_history_but_preserves_live_active_session() {
        let mut log = AuditLog::default();
        let old_id = log.record_session_start("Past", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 5)));
        log.record_session_end(old_id, 10, SessionAuditOutcome::Closed);
        let live_id = log.record_session_start("LiveNow", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 6)));

        assert!(log.has_clearable_entries());
        assert!(log.clear());
        assert!(!log.has_clearable_entries());
        assert!(!log.clear());

        let snap = log.snapshot_recent(10);
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].id, live_id);
        assert_eq!(snap[0].outcome, SessionAuditOutcome::Active);

        // Selective `clear_completed_ids` preserves concurrently added completed/active entries
        let old2 = log.record_session_start("Past-2", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7)));
        log.record_session_end(old2, 15, SessionAuditOutcome::Closed);
        let preview = log
            .serialize_cleared_preview_for_disk()
            .unwrap()
            .expect("clearable completed entry");
        let captured_ids = preview.cleared_ids;
        assert!(captured_ids.contains(&old2));
        assert!(!captured_ids.contains(&live_id));
        // Simulate a concurrent session starting & ending after preview capture
        let concurrent_id =
            log.record_session_start("Concurrent", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 8)));
        log.record_session_end(concurrent_id, 3, SessionAuditOutcome::Closed);
        let (removed, _, _) = log.clear_completed_ids(&captured_ids);
        assert!(removed);
        let remaining = log.snapshot_recent(10);
        assert_eq!(remaining.len(), 2);
        assert!(remaining.iter().any(|e| e.id == live_id));
        assert!(remaining.iter().any(|e| e.id == concurrent_id));
        assert!(!remaining.iter().any(|e| e.id == old2));
    }

    #[test]
    fn plain_summary_formats_cleanly_without_secrets() {
        let mut log = AuditLog::default();
        let sid = log.record_session_start("Studio-PC", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 50)));
        log.record_file_received(sid, "deck.pdf", 1_500_000);
        log.record_file_sent(sid, "build.zip", 512_000);
        log.record_power_action(sid, "Lock");
        log.record_session_end(sid, 3665, SessionAuditOutcome::Closed);
        log.record_auth_rejected(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7)), "Probe", true);

        let entries = log.snapshot_recent(10);
        let summary = format_plain_audit_summary("WORKSTATION-01", &entries);
        assert!(summary.contains("VersyxDesk Host Session Audit — WORKSTATION-01"));
        assert!(summary.contains("Studio-PC (192.0.2.50) | Closed | duration 01:01:05"));
        assert!(summary.contains("Received (1.4 MB): deck.pdf"));
        assert!(summary.contains("Sent (500.0 KB): build.zip"));
        assert!(summary.contains("Power actions: Lock"));
        assert!(summary.contains("Probe (198.51.100.7) | Locked out (1 attempt)"));
        assert!(!summary.contains("VXD-"));

        // Fallback timestamp sanitization & latest-timestamp display on coalesced AuthRejected
        assert_eq!(
            format_audit_timestamp("2026\u{202E}bad\r\ntime"),
            "2026badtime"
        );
        let mut custom = entries[0].clone();
        custom.connected_at_iso = "2026-01-01T00:00:00Z".into();
        custom.disconnected_at_iso = Some("2026-01-01T00:00:45Z".into());
        assert_eq!(custom.display_timestamp_iso(), "2026-01-01T00:00:45Z");
        custom.disconnected_at_iso = Some("2026-01-01\u{202E}\r\nT00:00:45Z".into());
        let custom_summary = format_plain_audit_summary("HOST", &[custom]);
        assert!(custom_summary.contains("[2026-01-01T00:00:45Z]"));
        assert!(!custom_summary.contains('\u{202E}'));
    }

    #[test]
    fn load_from_dir_handles_corrupt_oversized_clamped_and_reparse_files() {
        // 1. Corrupt JSON returns empty cleanly
        let corrupt_dir = temp_test_dir("corrupt");
        std::fs::write(corrupt_dir.join(AUDIT_HISTORY_FILENAME), b"{not valid json").unwrap();
        assert!(AuditLog::load_from_dir(&corrupt_dir).snapshot_recent(10).is_empty());
        let _ = std::fs::remove_dir_all(&corrupt_dir);

        // 2. Oversized file (> MAX_AUDIT_FILE_BYTES) is ignored safely
        let oversized_dir = temp_test_dir("oversized");
        let giant = vec![b' '; (MAX_AUDIT_FILE_BYTES + 128) as usize];
        std::fs::write(oversized_dir.join(AUDIT_HISTORY_FILENAME), &giant).unwrap();
        assert!(AuditLog::load_from_dir(&oversized_dir).snapshot_recent(10).is_empty());
        let _ = std::fs::remove_dir_all(&oversized_dir);

        // 3. Hand-crafted file exceeding per-session filename/power/AuthRejected caps is clamped
        let crafted_dir = temp_test_dir("crafted");
        let mut entries = Vec::new();
        entries.push(SessionAuditEntry {
            id: 100,
            client_name: "Crafted\u{202E}Name\r\n".into(),
            peer_ip: "192.0.2.9".into(),
            connected_at_iso: "2026-01-01T00:00:00Z".into(),
            disconnected_at_iso: Some("2026-01-01T00:05:00Z".into()),
            duration_secs: 300,
            outcome: SessionAuditOutcome::Closed,
            files_received: (0..22).map(|i| format!("r-{i}.bin")).collect(),
            files_sent: (0..20).map(|i| format!("s-{i}.bin")).collect(),
            extra_files_received: 1,
            extra_files_sent: 2,
            bytes_received: 100,
            bytes_sent: 200,
            power_actions: (0..19).map(|_| "Lock".to_string()).collect(),
            extra_power_actions: 0,
            shell_sessions: Vec::new(),
            extra_shell_sessions: 0,
            attempt_count: 0,
            locked_out: false,
            token_label: None,
            token_role: None,
            transport: None,
        });
        for i in 0..15u64 {
            entries.push(SessionAuditEntry {
                id: 1 + i,
                client_name: format!("Scanner-{i}"),
                peer_ip: format!("198.51.100.{}", i + 1),
                connected_at_iso: "2026-01-01T00:00:00Z".into(),
                disconnected_at_iso: Some("2026-01-01T00:00:00Z".into()),
                duration_secs: 0,
                outcome: SessionAuditOutcome::AuthRejected,
                files_received: Vec::new(),
                files_sent: Vec::new(),
                extra_files_received: 0,
                extra_files_sent: 0,
                bytes_received: 0,
                bytes_sent: 0,
                power_actions: Vec::new(),
                extra_power_actions: 0,
                shell_sessions: Vec::new(),
                extra_shell_sessions: 0,
                attempt_count: 1,
                locked_out: false,
                token_label: None,
                token_role: None,
                transport: None,
            });
        }
        let persisted = PersistedAuditLog {
            next_id: 5, // deliberately lower than max id 100 to verify next_id self-heal
            entries,
        };
        std::fs::write(
            crafted_dir.join(AUDIT_HISTORY_FILENAME),
            serde_json::to_vec(&persisted).unwrap(),
        )
        .unwrap();
        let mut loaded = AuditLog::load_from_dir(&crafted_dir);
        let snap = loaded.snapshot_recent(50);
        assert_eq!(snap[0].client_name, "CraftedName");
        assert_eq!(snap[0].files_received.len(), MAX_AUDIT_FILENAMES_PER_DIR);
        assert_eq!(snap[0].extra_files_received, 1 + (22 - MAX_AUDIT_FILENAMES_PER_DIR as u32));
        assert_eq!(snap[0].files_sent.len(), MAX_AUDIT_FILENAMES_PER_DIR);
        assert_eq!(snap[0].extra_files_sent, 2 + (20 - MAX_AUDIT_FILENAMES_PER_DIR as u32));
        assert_eq!(snap[0].power_actions.len(), MAX_AUDIT_POWER_ACTIONS);
        assert_eq!(snap[0].extra_power_actions, 19 - MAX_AUDIT_POWER_ACTIONS as u32);
        let rejected_count = snap
            .iter()
            .filter(|e| e.outcome == SessionAuditOutcome::AuthRejected)
            .count();
        assert_eq!(rejected_count, MAX_AUTH_REJECTED_ENTRIES);
        assert!(loaded.record_session_start("Next", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))) > 100);
        let _ = std::fs::remove_dir_all(&crafted_dir);

        // 4. Windows NTFS junction at data_dir or audit-history.json is refused
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let root = temp_test_dir("junction");
            let real_dir = root.join("real");
            let junc_dir = root.join("junc");
            std::fs::create_dir_all(&real_dir).unwrap();
            let mut valid = AuditLog::default();
            let sid = valid.record_session_start("Real", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 3)));
            valid.record_session_end(sid, 12, SessionAuditOutcome::Closed);
            let (_, bytes) = valid.serialize_for_disk().unwrap();
            std::fs::write(real_dir.join(AUDIT_HISTORY_FILENAME), &bytes).unwrap();
            let status = std::process::Command::new("cmd.exe")
                .creation_flags(CREATE_NO_WINDOW)
                .args(["/C", "mklink", "/J"])
                .arg(&junc_dir)
                .arg(&real_dir)
                .status()
                .expect("spawn mklink");
            assert!(status.success(), "mklink /J must succeed");
            assert!(
                AuditLog::load_from_dir(&junc_dir).snapshot_recent(5).is_empty(),
                "load_from_dir must refuse NTFS junction data_dir"
            );
            let _ = std::fs::remove_dir(&junc_dir);
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn knock_rejected_audit_entries_format_cap_and_preserve_real_sessions() {
        let mut log = AuditLog::default();
        let real_id = log.record_session_start("Workstation", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10)));
        log.record_session_end(real_id, 42, SessionAuditOutcome::Closed);

        for i in 0..(MAX_KNOCK_REJECTED_ENTRIES + 4) {
            log.record_knock_rejected(
                IpAddr::V4(Ipv4Addr::new(198, 51, 100, (i + 1) as u8)),
                &format!("Knocker-{i}"),
                i % 2 == 1,
                None,
                None,
            );
        }

        let snap = log.snapshot_recent(50);
        let knock_rows: Vec<_> = snap
            .iter()
            .filter(|e| {
                matches!(
                    e.outcome,
                    SessionAuditOutcome::ApprovalDenied | SessionAuditOutcome::ApprovalTimedOut
                )
            })
            .collect();
        assert_eq!(knock_rows.len(), MAX_KNOCK_REJECTED_ENTRIES);
        assert!(
            snap.iter().any(|e| e.id == real_id && e.outcome == SessionAuditOutcome::Closed),
            "knock rejections must never evict real sessions"
        );
        assert_eq!(SessionAuditOutcome::ApprovalDenied.label(false), "Denied");
        assert_eq!(SessionAuditOutcome::ApprovalTimedOut.label(false), "Timed out");

        let plain = format_plain_audit_summary("Office-PC", &snap);
        assert!(plain.contains("| Denied\n"), "plain summary: {plain}");
        assert!(plain.contains("| Timed out\n"), "plain summary: {plain}");

        // Verify load_from_dir also clamps oversized knock-rejection lists on disk
        let dir = temp_test_dir("knock-cap-load");
        let mut persisted_entries = Vec::new();
        for i in 0..15u64 {
            persisted_entries.push(SessionAuditEntry {
                id: 100 + i,
                client_name: format!("K-{i}"),
                peer_ip: format!("203.0.113.{}", i + 1),
                connected_at_iso: "2026-01-01T00:00:00Z".into(),
                disconnected_at_iso: Some("2026-01-01T00:00:00Z".into()),
                duration_secs: 0,
                outcome: if i % 2 == 0 {
                    SessionAuditOutcome::ApprovalDenied
                } else {
                    SessionAuditOutcome::ApprovalTimedOut
                },
                files_received: Vec::new(),
                files_sent: Vec::new(),
                extra_files_received: 0,
                extra_files_sent: 0,
                bytes_received: 0,
                bytes_sent: 0,
                power_actions: Vec::new(),
                extra_power_actions: 0,
                shell_sessions: Vec::new(),
                extra_shell_sessions: 0,
                attempt_count: 1,
                locked_out: false,
                token_label: None,
                token_role: None,
                transport: None,
            });
        }
        let persisted = PersistedAuditLog {
            next_id: 200,
            entries: persisted_entries,
        };
        std::fs::write(
            dir.join(AUDIT_HISTORY_FILENAME),
            serde_json::to_vec(&persisted).unwrap(),
        )
        .unwrap();
        let loaded = AuditLog::load_from_dir(&dir);
        assert_eq!(loaded.snapshot_recent(50).len(), MAX_KNOCK_REJECTED_ENTRIES);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auth_rejected_breaks_coalesce_after_lockout_and_globally_throttles_distributed_flood() {
        let mut log = AuditLog::default();
        let ip_a = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 50));
        let ip_b = IpAddr::V4(Ipv4Addr::new(198, 51, 100, 51));

        // 1. First failure from IP A persists immediately; second distinct IP B within the 2s
        // global debounce window updates in memory but returns `false` (throttled disk persist).
        assert!(log.record_auth_rejected(ip_a, "ScannerA", true));
        assert!(
            !log.record_auth_rejected(ip_b, "ScannerB", false),
            "distributed multi-IP flood must be globally persist-throttled"
        );
        assert_eq!(log.snapshot_recent(10).len(), 2);

        // 2. Post-lockout unlocked failure (`locked_out = false`) from IP A must NOT coalesce
        // into the previous `locked_out = true` row (otherwise a fresh single failure gets
        // mislabeled "Locked out"!).
        let _ = log.record_auth_rejected(ip_a, "ScannerA-Fresh", false);
        let rows_a: Vec<_> = log
            .snapshot_recent(10)
            .into_iter()
            .filter(|e| e.peer_ip == "192.0.2.50")
            .collect();
        assert_eq!(rows_a.len(), 2, "unlocked failure must start a fresh audit row");
        assert!(!rows_a[0].locked_out);
        assert!(rows_a[1].locked_out);

        // 3. Promoting throttled dirty updates revision so shutdown/trailing flush persists them.
        let rev_before = log.revision();
        log.promote_throttled_dirty();
        assert!(log.revision() > rev_before);
    }

    #[test]
    fn m10_p2_audit_token_attribution_and_expiry_revoked_outcomes() {
        let mut log = AuditLog::default();
        let s1 = log.record_session_start_with_token(
            "GuestLaptop",
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 80)),
            Some("Alice\u{202E}\r\nSupport"),
            Some(TokenRole::SupportGuest),
        );
        log.record_session_end(s1, 90, SessionAuditOutcome::TokenExpired);

        let s2 = log.record_session_start_with_token(
            "ObserverPC",
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 81)),
            Some("Demo Viewer"),
            Some(TokenRole::ViewOnly),
        );
        log.record_session_end(s2, 15, SessionAuditOutcome::TokenRevoked);

        assert_eq!(SessionAuditOutcome::TokenExpired.label(false), "Expired");
        assert_eq!(SessionAuditOutcome::TokenRevoked.label(false), "Revoked");

        let snap = log.snapshot_recent(10);
        assert_eq!(snap[0].token_label.as_deref(), Some("Demo Viewer"));
        assert_eq!(snap[0].token_role, Some(TokenRole::ViewOnly));
        assert_eq!(snap[1].token_label.as_deref(), Some("AliceSupport"));
        assert_eq!(snap[1].token_role, Some(TokenRole::SupportGuest));

        let plain = format_plain_audit_summary("WORKSTATION", &snap);
        assert!(plain.contains("[Support Guest: AliceSupport] | Expired"));
        assert!(plain.contains("[View-Only: Demo Viewer] | Revoked"));
        assert!(!plain.contains('\u{202E}'));
    }

    #[test]
    fn m15_audit_shell_sessions_sanitize_overflow_and_format_plain_summary() {
        let mut log = AuditLog::default();
        let sid = log.record_session_start("OperatorPC", IpAddr::V4(Ipv4Addr::new(192, 0, 2, 91)));
        assert!(log.record_shell_started(sid, "PowerShell 7\u{202E}\r\n"));
        for _ in 0..17 {
            assert!(log.record_shell_started(sid, "Command Prompt"));
        }
        log.record_session_end(sid, 45, SessionAuditOutcome::Closed);

        let snap = log.snapshot_recent(5);
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].shell_sessions.len(), MAX_AUDIT_POWER_ACTIONS);
        assert_eq!(snap[0].shell_sessions[0], "PowerShell 7");
        assert_eq!(
            snap[0].extra_shell_sessions,
            18 - MAX_AUDIT_POWER_ACTIONS as u32
        );

        let plain = format_plain_audit_summary("DEV-HOST", &snap);
        assert!(plain.contains("Remote shells: PowerShell 7"));
        assert!(plain.contains(&format!("+{} more", 18 - MAX_AUDIT_POWER_ACTIONS)));
        assert!(!plain.contains('\u{202E}'));

        let pseudo = ResolvedLanguage::pseudo();
        let plain_pseudo = format_plain_audit_summary_localized("DEV-HOST", &snap, pseudo);
        assert!(plain_pseudo.contains("DEV-HOST"));
        assert!(plain_pseudo.contains("PowerShell 7"));
        assert!(plain_pseudo.contains('[') && plain_pseudo.contains(']'));
        assert!(!plain_pseudo.contains('{') && !plain_pseudo.contains('}'));
        assert_ne!(plain, plain_pseudo);

        let de = ResolvedLanguage::new(i18n::Locale::De);
        assert_eq!(format_audit_bytes_localized(1536, de), "1,5 KB");
    }
}
