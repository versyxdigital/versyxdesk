//! Bounded MCP Streamable HTTP SSE session & resource subscription registry.
//!
//! Supports MCP `resources/subscribe`, `resources/unsubscribe`, `GET /mcp` SSE streams
//! (`Accept: text/event-stream` + `Mcp-Session-Id`), and `DELETE /mcp` teardown while strictly
//! bounding concurrent sessions, per-session subscriptions, notification backpressure, and
//! high-frequency screenshot change throttling.

use crate::desktop::session_manager::SESSION_MANAGER;
use crate::store::config::CONFIG_STORE;
use crate::types::SessionStreamEvent;
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

/// Maximum concurrent live `GET /mcp` SSE streams allowed simultaneously.
pub const MAX_MCP_SSE_SESSIONS: usize = 16;
/// Maximum total tracked MCP sessions (including initialized but not-yet-attached records),
/// allowing a 17th initialized client to receive an explicit `429` (`CapacityReached`) when all
/// `MAX_MCP_SSE_SESSIONS` live SSE stream slots are occupied.
const MAX_TRACKED_MCP_SESSIONS: usize = MAX_MCP_SSE_SESSIONS * 2;
/// Maximum active `resources/subscribe` URIs allowed per MCP session.
pub const MAX_SUBSCRIPTIONS_PER_SESSION: usize = 64;

const SSE_CHANNEL_CAPACITY: usize = 64;
const SCREENSHOT_NOTIFY_MIN_INTERVAL: Duration = Duration::from_millis(500);
const SESSION_IDLE_TTL: Duration = Duration::from_secs(30 * 60);

/// Parsed, strictly validated `versyxdesk://` MCP resource URI.
/// Never represents or touches any local filesystem path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersyxResourceUri {
    Hosts,
    Sessions,
    SessionInfo(String),
    SessionActions(String),
    SessionScreenshot(String),
    SessionClipboard(String),
}

impl VersyxResourceUri {
    pub fn canonical_uri(&self) -> String {
        match self {
            Self::Hosts => "versyxdesk://hosts".to_string(),
            Self::Sessions => "versyxdesk://sessions".to_string(),
            Self::SessionInfo(id) => format!("versyxdesk://sessions/{id}/info"),
            Self::SessionActions(id) => format!("versyxdesk://sessions/{id}/actions"),
            Self::SessionScreenshot(id) => format!("versyxdesk://sessions/{id}/screenshot"),
            Self::SessionClipboard(id) => format!("versyxdesk://sessions/{id}/clipboard"),
        }
    }
}

fn is_valid_session_id_segment(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
}

/// Strictly parses a `versyxdesk://` resource URI. Rejects all other schemes, query strings,
/// fragments, percent-encoding, traversal tokens, whitespace, and unknown paths.
pub fn parse_versyx_resource_uri(raw: &str) -> Result<VersyxResourceUri, String> {
    if raw.len() > 256 {
        return Err("Resource URI exceeds maximum length.".into());
    }
    if raw
        .bytes()
        .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return Err("Resource URI must not contain whitespace or control characters.".into());
    }
    let Some(rest) = raw.strip_prefix("versyxdesk://") else {
        return Err(format!("Unsupported resource URI scheme: {raw}"));
    };
    if rest.contains(['?', '#', '\\', '%']) || rest.contains("..") {
        return Err(format!("Invalid characters in resource URI: {raw}"));
    }

    match rest {
        "hosts" => Ok(VersyxResourceUri::Hosts),
        "sessions" => Ok(VersyxResourceUri::Sessions),
        _ => {
            let parts: Vec<&str> = rest.split('/').collect();
            if parts.len() == 3 && parts[0] == "sessions" && is_valid_session_id_segment(parts[1]) {
                let sid = parts[1].to_string();
                match parts[2] {
                    "info" => Ok(VersyxResourceUri::SessionInfo(sid)),
                    "actions" => Ok(VersyxResourceUri::SessionActions(sid)),
                    "screenshot" => Ok(VersyxResourceUri::SessionScreenshot(sid)),
                    "clipboard" => Ok(VersyxResourceUri::SessionClipboard(sid)),
                    _ => Err(format!("Unknown session resource path: {raw}")),
                }
            } else {
                Err(format!("Unknown VersyxDesk resource URI: {raw}"))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SseAttachError {
    NotFound,
    CapacityReached,
}

struct McpSessionEntry {
    last_activity: Instant,
    owner_run_id: Option<String>,
    sse_tx: Option<mpsc::Sender<String>>,
    sse_conn_gen: u64,
    next_sub_gen: u64,
    subscriptions: HashMap<String, (u64, JoinHandle<()>)>,
}

impl McpSessionEntry {
    fn new(now: Instant, owner_run_id: Option<String>) -> Self {
        Self {
            last_activity: now,
            owner_run_id,
            sse_tx: None,
            sse_conn_gen: 0,
            next_sub_gen: 0,
            subscriptions: HashMap::new(),
        }
    }

    fn abort_all_subscriptions(&mut self) {
        for (_, (_, handle)) in self.subscriptions.drain() {
            handle.abort();
        }
    }
}

type SessionsMap = Arc<Mutex<HashMap<String, McpSessionEntry>>>;

fn lock_map(sessions: &SessionsMap) -> MutexGuard<'_, HashMap<String, McpSessionEntry>> {
    sessions.lock().unwrap_or_else(|e| e.into_inner())
}

/// RAII guard held by an active `GET /mcp` SSE stream. Detaches the sender immediately on client
/// disconnect without clobbering a newer reconnected stream for the same `Mcp-Session-Id`.
/// Bound to its originating `McpSseRegistry` instance (never panics in `Drop`).
pub struct SseConnectionGuard {
    sessions: SessionsMap,
    session_id: String,
    conn_gen: u64,
}

impl Drop for SseConnectionGuard {
    fn drop(&mut self) {
        let mut map = lock_map(&self.sessions);
        if let Some(entry) = map.get_mut(&self.session_id)
            && entry.sse_conn_gen == self.conn_gen
        {
            entry.sse_tx = None;
            entry.last_activity = Instant::now();
        }
    }
}

#[derive(Clone, Copy)]
enum SessionEventFilter {
    Info,
    Actions,
    Clipboard,
}

pub struct McpSseRegistry {
    sessions: SessionsMap,
}

impl Default for McpSseRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl McpSseRegistry {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn prune_expired_locked(map: &mut HashMap<String, McpSessionEntry>, now: Instant) {
        let expired: Vec<String> = map
            .iter()
            .filter(|(_, entry)| {
                entry.sse_tx.is_none()
                    && now.saturating_duration_since(entry.last_activity) >= SESSION_IDLE_TTL
            })
            .map(|(k, _)| k.clone())
            .collect();
        for key in expired {
            if let Some(mut entry) = map.remove(&key) {
                entry.abort_all_subscriptions();
            }
        }
    }

    /// Returns an existing `Mcp-Session-Id` (refreshing its idle timer) or allocates a new high-
    /// entropy session ID. Evicts the oldest idle unattached zero-subscription record when at
    /// `MAX_TRACKED_MCP_SESSIONS` so stateless `initialize` callers never starve the registry.
    pub fn ensure_or_create_session(&self, existing_id: Option<&str>) -> Option<String> {
        self.ensure_or_create_session_for_owner(existing_id, None)
    }

    /// Owner-scoped variant of `ensure_or_create_session` binding `/mcp/agent` SSE sessions to
    /// their owning Local Harness `run_id` so cross-owner reuse is prevented and grant revocation
    /// tears down live streams immediately.
    pub fn ensure_or_create_session_for_owner(
        &self,
        existing_id: Option<&str>,
        owner_run_id: Option<&str>,
    ) -> Option<String> {
        let now = Instant::now();
        let mut map = lock_map(&self.sessions);
        Self::prune_expired_locked(&mut map, now);

        if let Some(id) = existing_id
            && let Some(entry) = map.get_mut(id)
            && entry.owner_run_id.as_deref() == owner_run_id
        {
            entry.last_activity = now;
            return Some(id.to_string());
        }

        if map.len() >= MAX_TRACKED_MCP_SESSIONS {
            let key = map
                .iter()
                .filter(|(_, e)| e.sse_tx.is_none() && e.subscriptions.is_empty())
                .min_by_key(|(_, e)| e.last_activity)
                .map(|(k, _)| k.clone())?;
            map.remove(&key);
        }

        let new_id = format!("mcp-{}", uuid::Uuid::new_v4().simple());
        map.insert(
            new_id.clone(),
            McpSessionEntry::new(now, owner_run_id.map(str::to_string)),
        );
        Some(new_id)
    }

    pub fn touch_session(&self, id: &str) -> bool {
        self.touch_session_for_owner(id, None)
    }

    pub fn touch_session_for_owner(&self, id: &str, owner_run_id: Option<&str>) -> bool {
        let now = Instant::now();
        let mut map = lock_map(&self.sessions);
        Self::prune_expired_locked(&mut map, now);
        if let Some(entry) = map.get_mut(id)
            && entry.owner_run_id.as_deref() == owner_run_id
        {
            entry.last_activity = now;
            true
        } else {
            false
        }
    }

    /// Attaches a live `GET /mcp` SSE stream to an existing MCP session, strictly enforcing
    /// `MAX_MCP_SSE_SESSIONS` concurrent live streams and returning an RAII disconnect guard.
    pub fn attach_sse(
        &self,
        id: &str,
    ) -> Result<(mpsc::Receiver<String>, SseConnectionGuard), SseAttachError> {
        self.attach_sse_for_owner(id, None)
    }

    pub fn attach_sse_for_owner(
        &self,
        id: &str,
        owner_run_id: Option<&str>,
    ) -> Result<(mpsc::Receiver<String>, SseConnectionGuard), SseAttachError> {
        let now = Instant::now();
        let mut map = lock_map(&self.sessions);
        Self::prune_expired_locked(&mut map, now);

        let entry_ref = map.get(id).ok_or(SseAttachError::NotFound)?;
        if entry_ref.owner_run_id.as_deref() != owner_run_id {
            return Err(SseAttachError::NotFound);
        }
        let already_attached = entry_ref.sse_tx.is_some();
        if !already_attached {
            let active_streams = map.values().filter(|e| e.sse_tx.is_some()).count();
            if active_streams >= MAX_MCP_SSE_SESSIONS {
                return Err(SseAttachError::CapacityReached);
            }
        }

        let entry = map.get_mut(id).ok_or(SseAttachError::NotFound)?;
        let (tx, rx) = mpsc::channel(SSE_CHANNEL_CAPACITY);
        entry.sse_conn_gen = entry.sse_conn_gen.wrapping_add(1);
        let conn_gen = entry.sse_conn_gen;
        entry.sse_tx = Some(tx);
        entry.last_activity = now;

        Ok((
            rx,
            SseConnectionGuard {
                sessions: self.sessions.clone(),
                session_id: id.to_string(),
                conn_gen,
            },
        ))
    }

    /// Subscribes an MCP session to a validated `versyxdesk://` resource URI and spawns a
    /// lightweight background watcher that pushes `notifications/resources/updated` over SSE.
    pub fn subscribe(
        &self,
        mcp_session_id: &str,
        parsed: VersyxResourceUri,
    ) -> Result<(), (i64, String)> {
        self.subscribe_for_owner(mcp_session_id, parsed, None)
    }

    pub fn subscribe_for_owner(
        &self,
        mcp_session_id: &str,
        parsed: VersyxResourceUri,
        owner_run_id: Option<&str>,
    ) -> Result<(), (i64, String)> {
        let rt_handle = tokio::runtime::Handle::try_current().map_err(|_| {
            (
                -32603,
                "MCP resource subscriptions require an active async runtime.".to_string(),
            )
        })?;
        let canonical = parsed.canonical_uri();

        // 1. Validate MCP session ID, owner binding, & check idempotency / cap BEFORE touching SESSION_MANAGER
        {
            let now = Instant::now();
            let mut map = lock_map(&self.sessions);
            Self::prune_expired_locked(&mut map, now);
            let entry = map
                .get_mut(mcp_session_id)
                .filter(|e| e.owner_run_id.as_deref() == owner_run_id)
                .ok_or_else(|| {
                    (
                        -32602,
                        "Unknown or expired Mcp-Session-Id. Call initialize first.".to_string(),
                    )
                })?;
            entry.last_activity = now;
            if entry.subscriptions.contains_key(&canonical) {
                return Ok(());
            }
            if entry.subscriptions.len() >= MAX_SUBSCRIPTIONS_PER_SESSION {
                return Err((
                    -32602,
                    format!(
                        "Maximum resource subscriptions ({MAX_SUBSCRIPTIONS_PER_SESSION}) reached for this MCP session."
                    ),
                ));
            }
        }

        // 2. Subscribe to sessions_revision BEFORE looking up the target DesktopSession so a
        //    concurrent delete_session cannot slip past the watcher's revision channel.
        //    Never retain a strong `Arc<DesktopSession>` inside the spawned watcher!
        let watcher_source = match &parsed {
            VersyxResourceUri::Hosts => WatcherSource::Hosts {
                hosts_rev: CONFIG_STORE.subscribe_hosts_revision(),
                sess_rev: SESSION_MANAGER.subscribe_sessions_revision(),
            },
            VersyxResourceUri::Sessions => WatcherSource::Sessions {
                sess_rev: SESSION_MANAGER.subscribe_sessions_revision(),
            },
            VersyxResourceUri::SessionInfo(sid) => {
                let sess_rev = SESSION_MANAGER.subscribe_sessions_revision();
                let hosts_rev = Some(CONFIG_STORE.subscribe_hosts_revision());
                let sess = SESSION_MANAGER.get_session(sid).ok_or_else(|| {
                    (-32002, format!("Session not found for resource: {canonical}"))
                })?;
                WatcherSource::SessionEvents {
                    sid: sid.clone(),
                    ev_rx: sess.subscribe_events(),
                    sess_rev,
                    hosts_rev,
                    filter: SessionEventFilter::Info,
                }
            }
            VersyxResourceUri::SessionActions(sid) => {
                let sess_rev = SESSION_MANAGER.subscribe_sessions_revision();
                let sess = SESSION_MANAGER.get_session(sid).ok_or_else(|| {
                    (-32002, format!("Session not found for resource: {canonical}"))
                })?;
                WatcherSource::SessionEvents {
                    sid: sid.clone(),
                    ev_rx: sess.subscribe_events(),
                    sess_rev,
                    hosts_rev: None,
                    filter: SessionEventFilter::Actions,
                }
            }
            VersyxResourceUri::SessionClipboard(sid) => {
                let sess_rev = SESSION_MANAGER.subscribe_sessions_revision();
                let sess = SESSION_MANAGER.get_session(sid).ok_or_else(|| {
                    (-32002, format!("Session not found for resource: {canonical}"))
                })?;
                WatcherSource::SessionEvents {
                    sid: sid.clone(),
                    ev_rx: sess.subscribe_events(),
                    sess_rev,
                    hosts_rev: None,
                    filter: SessionEventFilter::Clipboard,
                }
            }
            VersyxResourceUri::SessionScreenshot(sid) => {
                let sess_rev = SESSION_MANAGER.subscribe_sessions_revision();
                let sess = SESSION_MANAGER.get_session(sid).ok_or_else(|| {
                    (-32002, format!("Session not found for resource: {canonical}"))
                })?;
                WatcherSource::SessionFrames {
                    sid: sid.clone(),
                    frame_rx: sess.subscribe_frames(),
                    sess_rev,
                }
            }
        };

        // 3. Re-check session + cap and reserve the slot under lock, then spawn the watcher.
        let now = Instant::now();
        let mut map = lock_map(&self.sessions);
        Self::prune_expired_locked(&mut map, now);

        let entry = map
            .get_mut(mcp_session_id)
            .filter(|e| e.owner_run_id.as_deref() == owner_run_id)
            .ok_or_else(|| {
                (
                    -32602,
                    "Unknown or expired Mcp-Session-Id. Call initialize first.".to_string(),
                )
            })?;
        entry.last_activity = now;

        if entry.subscriptions.contains_key(&canonical) {
            return Ok(());
        }
        if entry.subscriptions.len() >= MAX_SUBSCRIPTIONS_PER_SESSION {
            return Err((
                -32602,
                format!(
                    "Maximum resource subscriptions ({MAX_SUBSCRIPTIONS_PER_SESSION}) reached for this MCP session."
                ),
            ));
        }

        entry.next_sub_gen = entry.next_sub_gen.wrapping_add(1);
        let sub_gen = entry.next_sub_gen;
        let handle = spawn_resource_watcher(
            &rt_handle,
            self.sessions.clone(),
            mcp_session_id.to_string(),
            canonical.clone(),
            sub_gen,
            watcher_source,
        );
        entry.subscriptions.insert(canonical, (sub_gen, handle));
        Ok(())
    }

    pub fn unsubscribe(
        &self,
        mcp_session_id: &str,
        canonical_uri: &str,
    ) -> Result<(), (i64, String)> {
        self.unsubscribe_for_owner(mcp_session_id, canonical_uri, None)
    }

    pub fn unsubscribe_for_owner(
        &self,
        mcp_session_id: &str,
        canonical_uri: &str,
        owner_run_id: Option<&str>,
    ) -> Result<(), (i64, String)> {
        let now = Instant::now();
        let mut map = lock_map(&self.sessions);
        Self::prune_expired_locked(&mut map, now);

        let entry = map
            .get_mut(mcp_session_id)
            .filter(|e| e.owner_run_id.as_deref() == owner_run_id)
            .ok_or_else(|| {
                (
                    -32602,
                    "Unknown or expired Mcp-Session-Id. Call initialize first.".to_string(),
                )
            })?;
        entry.last_activity = now;

        if let Some((_, handle)) = entry.subscriptions.remove(canonical_uri) {
            handle.abort();
        }
        Ok(())
    }

    /// Removes an MCP session, aborts every subscription watcher, and closes its SSE stream.
    pub fn remove_session(&self, mcp_session_id: &str) -> bool {
        self.remove_session_for_owner(mcp_session_id, None)
    }

    pub fn remove_session_for_owner(
        &self,
        mcp_session_id: &str,
        owner_run_id: Option<&str>,
    ) -> bool {
        let mut map = lock_map(&self.sessions);
        if map
            .get(mcp_session_id)
            .is_some_and(|e| e.owner_run_id.as_deref() != owner_run_id)
        {
            return false;
        }
        if let Some(mut entry) = map.remove(mcp_session_id) {
            entry.abort_all_subscriptions();
            entry.sse_tx = None;
            true
        } else {
            false
        }
    }

    /// Immediately tears down all MCP SSE sessions & resource watchers owned by a Local Harness
    /// agent run (invoked when the run stops, finishes, unwinds, or has its grant revoked).
    pub fn remove_sessions_for_run(&self, run_id: &str) -> usize {
        let mut map = lock_map(&self.sessions);
        let keys: Vec<String> = map
            .iter()
            .filter(|(_, e)| e.owner_run_id.as_deref() == Some(run_id))
            .map(|(k, _)| k.clone())
            .collect();
        let count = keys.len();
        for key in keys {
            if let Some(mut entry) = map.remove(&key) {
                entry.abort_all_subscriptions();
                entry.sse_tx = None;
            }
        }
        count
    }

    /// Immediately tears down all Local Harness agent-owned MCP SSE sessions (e.g. on Vault Lock
    /// or `stop_all_runs`).
    pub fn remove_all_agent_sessions(&self) -> usize {
        let mut map = lock_map(&self.sessions);
        let keys: Vec<String> = map
            .iter()
            .filter(|(_, e)| e.owner_run_id.is_some())
            .map(|(k, _)| k.clone())
            .collect();
        let count = keys.len();
        for key in keys {
            if let Some(mut entry) = map.remove(&key) {
                entry.abort_all_subscriptions();
                entry.sse_tx = None;
            }
        }
        count
    }

    pub fn active_sse_count(&self) -> usize {
        let now = Instant::now();
        let mut map = lock_map(&self.sessions);
        Self::prune_expired_locked(&mut map, now);
        map.values().filter(|e| e.sse_tx.is_some()).count()
    }

    pub fn session_count(&self) -> usize {
        let now = Instant::now();
        let mut map = lock_map(&self.sessions);
        Self::prune_expired_locked(&mut map, now);
        map.len()
    }

    #[cfg(test)]
    fn subscription_count(&self, mcp_session_id: &str) -> usize {
        let map = lock_map(&self.sessions);
        map.get(mcp_session_id)
            .map_or(0, |e| e.subscriptions.len())
    }
}

fn send_resource_updated_in(sessions: &SessionsMap, mcp_session_id: &str, uri: &str) {
    let tx = {
        let map = lock_map(sessions);
        map.get(mcp_session_id).and_then(|e| e.sse_tx.clone())
    };
    if let Some(tx) = tx {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": "notifications/resources/updated",
            "params": { "uri": uri }
        })
        .to_string();
        let _ = tx.try_send(payload);
    }
}

fn prune_dead_subscription_in(
    sessions: &SessionsMap,
    mcp_session_id: &str,
    canonical_uri: &str,
    sub_gen: u64,
) {
    let mut map = lock_map(sessions);
    if let Some(entry) = map.get_mut(mcp_session_id)
        && entry
            .subscriptions
            .get(canonical_uri)
            .is_some_and(|(g, _)| *g == sub_gen)
    {
        entry.subscriptions.remove(canonical_uri);
    }
}

enum WatcherSource {
    Hosts {
        hosts_rev: watch::Receiver<u64>,
        sess_rev: watch::Receiver<u64>,
    },
    Sessions {
        sess_rev: watch::Receiver<u64>,
    },
    SessionEvents {
        sid: String,
        ev_rx: broadcast::Receiver<SessionStreamEvent>,
        sess_rev: watch::Receiver<u64>,
        hosts_rev: Option<watch::Receiver<u64>>,
        filter: SessionEventFilter,
    },
    SessionFrames {
        sid: String,
        frame_rx: watch::Receiver<Arc<crate::types::RgbaFrame>>,
        sess_rev: watch::Receiver<u64>,
    },
}

async fn wait_optional_rev(rx: &mut Option<watch::Receiver<u64>>) -> Option<Result<(), watch::error::RecvError>> {
    match rx {
        Some(r) => Some(r.changed().await),
        None => std::future::pending().await,
    }
}

fn spawn_resource_watcher(
    rt_handle: &tokio::runtime::Handle,
    sessions: SessionsMap,
    mcp_sid: String,
    uri: String,
    sub_gen: u64,
    source: WatcherSource,
) -> JoinHandle<()> {
    match source {
        WatcherSource::Hosts {
            mut hosts_rev,
            mut sess_rev,
        } => rt_handle.spawn(async move {
            // `versyxdesk://hosts` embeds `activeSessionIds` / `connectedSessionCount` /
            // `activeSessionId`, so watch both host config changes and session lifecycle changes.
            loop {
                tokio::select! {
                    res = hosts_rev.changed() => {
                        if res.is_err() {
                            break;
                        }
                        send_resource_updated_in(&sessions, &mcp_sid, &uri);
                    }
                    res = sess_rev.changed() => {
                        if res.is_err() {
                            break;
                        }
                        send_resource_updated_in(&sessions, &mcp_sid, &uri);
                    }
                }
            }
            prune_dead_subscription_in(&sessions, &mcp_sid, &uri, sub_gen);
        }),
        WatcherSource::Sessions { mut sess_rev } => rt_handle.spawn(async move {
            while sess_rev.changed().await.is_ok() {
                send_resource_updated_in(&sessions, &mcp_sid, &uri);
            }
            prune_dead_subscription_in(&sessions, &mcp_sid, &uri, sub_gen);
        }),
        WatcherSource::SessionEvents {
            sid,
            mut ev_rx,
            mut sess_rev,
            mut hosts_rev,
            filter,
        } => rt_handle.spawn(async move {
            if SESSION_MANAGER.get_session(&sid).is_none() {
                prune_dead_subscription_in(&sessions, &mcp_sid, &uri, sub_gen);
                return;
            }
            let mut was_active = matches!(filter, SessionEventFilter::Info)
                && SESSION_MANAGER.active_session_id().as_deref() == Some(sid.as_str());
            loop {
                tokio::select! {
                    res = ev_rx.recv() => {
                        match res {
                            Ok(ev) => {
                                let matches = match filter {
                                    SessionEventFilter::Info => {
                                        matches!(ev, SessionStreamEvent::SessionUpdate { .. })
                                    }
                                    SessionEventFilter::Actions => matches!(
                                        ev,
                                        SessionStreamEvent::RecordedAction { .. }
                                            | SessionStreamEvent::McpActivity { .. }
                                    ),
                                    SessionEventFilter::Clipboard => {
                                        matches!(ev, SessionStreamEvent::ClipboardUpdate { .. })
                                    }
                                };
                                if matches {
                                    send_resource_updated_in(&sessions, &mcp_sid, &uri);
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => {
                                send_resource_updated_in(&sessions, &mcp_sid, &uri);
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                    rev = sess_rev.changed() => {
                        if rev.is_err() || SESSION_MANAGER.get_session(&sid).is_none() {
                            break;
                        }
                        if matches!(filter, SessionEventFilter::Info) {
                            let is_active =
                                SESSION_MANAGER.active_session_id().as_deref() == Some(sid.as_str());
                            if is_active != was_active {
                                was_active = is_active;
                                send_resource_updated_in(&sessions, &mcp_sid, &uri);
                            }
                        }
                    }
                    Some(hrev) = wait_optional_rev(&mut hosts_rev) => {
                        if hrev.is_err() || SESSION_MANAGER.get_session(&sid).is_none() {
                            break;
                        }
                        send_resource_updated_in(&sessions, &mcp_sid, &uri);
                    }
                }
            }
            prune_dead_subscription_in(&sessions, &mcp_sid, &uri, sub_gen);
        }),
        WatcherSource::SessionFrames {
            sid,
            mut frame_rx,
            mut sess_rev,
        } => rt_handle.spawn(async move {
            if SESSION_MANAGER.get_session(&sid).is_none() {
                prune_dead_subscription_in(&sessions, &mcp_sid, &uri, sub_gen);
                return;
            }
            let mut last_notified: Option<Instant> = None;
            loop {
                tokio::select! {
                    res = frame_rx.changed() => {
                        if res.is_err() || SESSION_MANAGER.get_session(&sid).is_none() {
                            break;
                        }
                        if let Some(prev) = last_notified {
                            let deadline = tokio::time::Instant::from_std(
                                prev + SCREENSHOT_NOTIFY_MIN_INTERVAL,
                            );
                            if tokio::time::Instant::now() < deadline {
                                let mut session_gone = false;
                                loop {
                                    tokio::select! {
                                        _ = tokio::time::sleep_until(deadline) => break,
                                        rev = sess_rev.changed() => {
                                            if rev.is_err()
                                                || SESSION_MANAGER.get_session(&sid).is_none()
                                            {
                                                session_gone = true;
                                                break;
                                            }
                                        }
                                    }
                                }
                                if session_gone {
                                    break;
                                }
                                let _ = frame_rx.borrow_and_update();
                                if SESSION_MANAGER.get_session(&sid).is_none() {
                                    break;
                                }
                            }
                        }
                        last_notified = Some(Instant::now());
                        send_resource_updated_in(&sessions, &mcp_sid, &uri);
                    }
                    rev = sess_rev.changed() => {
                        if rev.is_err() || SESSION_MANAGER.get_session(&sid).is_none() {
                            break;
                        }
                    }
                }
            }
            prune_dead_subscription_in(&sessions, &mcp_sid, &uri, sub_gen);
        }),
    }
}

pub static MCP_SSE_REGISTRY: LazyLock<McpSseRegistry> = LazyLock::new(McpSseRegistry::new);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_uri_parser_accepts_valid_and_rejects_traversal_or_foreign_schemes() {
        assert_eq!(
            parse_versyx_resource_uri("versyxdesk://hosts").unwrap(),
            VersyxResourceUri::Hosts
        );
        assert_eq!(
            parse_versyx_resource_uri("versyxdesk://sessions").unwrap(),
            VersyxResourceUri::Sessions
        );
        assert_eq!(
            parse_versyx_resource_uri("versyxdesk://sessions/sess-1a2b/info").unwrap(),
            VersyxResourceUri::SessionInfo("sess-1a2b".into())
        );
        assert_eq!(
            parse_versyx_resource_uri("versyxdesk://sessions/sess-1a2b/actions").unwrap(),
            VersyxResourceUri::SessionActions("sess-1a2b".into())
        );
        assert_eq!(
            parse_versyx_resource_uri("versyxdesk://sessions/sess-1a2b/screenshot").unwrap(),
            VersyxResourceUri::SessionScreenshot("sess-1a2b".into())
        );
        assert_eq!(
            parse_versyx_resource_uri("versyxdesk://sessions/sess-1a2b/clipboard").unwrap(),
            VersyxResourceUri::SessionClipboard("sess-1a2b".into())
        );

        for bad in [
            "file:///C:/Windows/win.ini",
            "http://127.0.0.1:4680/api/hosts",
            "versyxdesk://",
            "versyxdesk://hosts?foo=bar",
            "versyxdesk://sessions/../hosts",
            "versyxdesk://sessions/sess-1/unknown",
            "versyxdesk://sessions/sess%2F1/info",
            "versyxdesk://sessions/-bad/info",
            "versyxdesk://sessions/sess-1/info#frag",
            "versyxdesk://sessions/sess 1/info",
        ] {
            assert!(
                parse_versyx_resource_uri(bad).is_err(),
                "expected URI parser to reject: {bad}"
            );
        }
    }

    #[test]
    fn registry_enforces_sse_capacity_idle_eviction_and_guard_drop_safety() {
        let reg = McpSseRegistry::new();

        // 1. Stateless initialize beyond MAX_TRACKED_MCP_SESSIONS LRU-evicts idle unattached entries
        let mut idle_ids = Vec::new();
        for _ in 0..(MAX_TRACKED_MCP_SESSIONS + 4) {
            let sid = reg
                .ensure_or_create_session(None)
                .expect("idle unattached sessions should LRU-evict cleanly");
            idle_ids.push(sid);
        }
        assert_eq!(reg.session_count(), MAX_TRACKED_MCP_SESSIONS);

        for sid in &idle_ids {
            reg.remove_session(sid);
        }
        assert_eq!(reg.session_count(), 0);

        // 2. Pin all MAX_MCP_SSE_SESSIONS (16) live SSE stream slots
        let mut live = Vec::new();
        for _ in 0..MAX_MCP_SSE_SESSIONS {
            let sid = reg.ensure_or_create_session(None).expect("slot available");
            let (rx, guard) = reg.attach_sse(&sid).expect("attach SSE");
            live.push((sid, rx, guard));
        }
        assert_eq!(reg.active_sse_count(), MAX_MCP_SSE_SESSIONS);

        // 17th initialized session gets explicit CapacityReached (429) on attach_sse
        let extra_sid = reg
            .ensure_or_create_session(None)
            .expect("tracked record still available for 17th client");
        assert_eq!(
            reg.attach_sse(&extra_sid).err(),
            Some(SseAttachError::CapacityReached)
        );
        reg.remove_session(&extra_sid);

        // 3. Reconnecting an existing live session bumps conn_gen; dropping superseded old guard
        //    must NOT detach the new stream, while dropping the new guard detaches cleanly.
        let first_sid = live[0].0.clone();
        let (_new_rx, new_guard) = reg
            .attach_sse(&first_sid)
            .expect("reconnect existing session");
        assert_eq!(reg.active_sse_count(), MAX_MCP_SSE_SESSIONS);
        let (_, _old_rx, old_guard) = live.remove(0);
        drop(old_guard);
        assert_eq!(
            reg.active_sse_count(),
            MAX_MCP_SSE_SESSIONS,
            "dropping superseded SSE guard must not detach reconnected stream"
        );

        drop(new_guard);
        assert_eq!(reg.active_sse_count(), MAX_MCP_SSE_SESSIONS - 1);

        // Dropping all remaining guards brings active_sse_count back to 0 cleanly
        drop(live);
        assert_eq!(reg.active_sse_count(), 0);
    }

    #[tokio::test]
    async fn registry_enforces_subscription_cap_auto_prunes_and_preserves_screenshot_throttle() {
        let reg = McpSseRegistry::new();
        let mcp_sid = reg.ensure_or_create_session(None).unwrap();
        let (mut rx, _guard) = reg.attach_sse(&mcp_sid).unwrap();

        // 1. Verify subscription cap (MAX_SUBSCRIPTIONS_PER_SESSION = 64)
        {
            let mut map = lock_map(&reg.sessions);
            let entry = map.get_mut(&mcp_sid).unwrap();
            for i in 0..MAX_SUBSCRIPTIONS_PER_SESSION {
                let h = tokio::spawn(std::future::pending::<()>());
                entry
                    .subscriptions
                    .insert(format!("versyxdesk://sessions/dummy-{i}/info"), (i as u64, h));
            }
        }
        let cap_err = reg
            .subscribe(&mcp_sid, VersyxResourceUri::Hosts)
            .unwrap_err();
        assert_eq!(cap_err.0, -32602);
        assert!(cap_err.1.contains("Maximum resource subscriptions"));
        // Clear dummy subscriptions cleanly
        {
            let mut map = lock_map(&reg.sessions);
            map.get_mut(&mcp_sid).unwrap().abort_all_subscriptions();
        }
        assert_eq!(reg.subscription_count(&mcp_sid), 0);

        // 2. Verify screenshot 500ms trailing-edge throttle is NOT bypassed by unrelated session bumps
        struct SessionsCleanup(Vec<String>);
        impl Drop for SessionsCleanup {
            fn drop(&mut self) {
                for id in &self.0 {
                    SESSION_MANAGER.delete_session(id);
                }
            }
        }
        let mut sess_cleanup = SessionsCleanup(Vec::new());

        let s1 = SESSION_MANAGER
            .create_session("sandbox-win11", Some(640), Some(360))
            .expect("s1");
        let s1_id = s1.id.clone();
        sess_cleanup.0.push(s1_id.clone());
        reg.subscribe(&mcp_sid, VersyxResourceUri::SessionScreenshot(s1_id.clone()))
            .expect("subscribe screenshot");
        assert_eq!(reg.subscription_count(&mcp_sid), 1);

        // Trigger first frame change via a sandbox click (notifies immediately)
        let _ = s1
            .execute_action(
                crate::types::DesktopAction::Click {
                    x: 100,
                    y: 100,
                    button: Some(crate::types::MouseButton::Left),
                },
                crate::types::ActionSource::Api,
            )
            .await;
        let first = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("first screenshot notification")
            .expect("channel open");
        assert!(first.contains(&format!("versyxdesk://sessions/{s1_id}/screenshot")));

        // Trigger a second frame change immediately, AND create/delete an unrelated session
        // during the 500ms throttle window. The second notification must NOT arrive early (< 350ms).
        let t_second_start = Instant::now();
        let _ = s1
            .execute_action(
                crate::types::DesktopAction::Click {
                    x: 120,
                    y: 120,
                    button: Some(crate::types::MouseButton::Left),
                },
                crate::types::ActionSource::Api,
            )
            .await;
        let unrelated = SESSION_MANAGER
            .create_session("sandbox-win11", Some(640), Some(360))
            .expect("unrelated session");
        let unrelated_id = unrelated.id.clone();
        sess_cleanup.0.push(unrelated_id.clone());
        SESSION_MANAGER.delete_session(&unrelated_id);

        let second = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("trailing screenshot notification")
            .expect("channel open");
        assert!(second.contains(&format!("versyxdesk://sessions/{s1_id}/screenshot")));
        assert!(
            t_second_start.elapsed() >= Duration::from_millis(350),
            "500ms screenshot throttle was bypassed early ({:?}) by unrelated session revision!",
            t_second_start.elapsed()
        );

        // 3. Deleting the target DesktopSession auto-prunes the watcher & drops strong refs promptly
        drop(s1);
        SESSION_MANAGER.delete_session(&s1_id);
        let deadline = Instant::now() + Duration::from_secs(2);
        while reg.subscription_count(&mcp_sid) > 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            reg.subscription_count(&mcp_sid),
            0,
            "watcher must exit and prune itself immediately after delete_session"
        );

        reg.remove_session(&mcp_sid);
    }
}
