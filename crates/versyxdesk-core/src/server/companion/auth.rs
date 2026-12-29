//! Authentication, channel-bound mutual HMAC-SHA256 verification, IP brute-force lockout,
//! ephemeral session token store, and fail-closed Vault Lock enforcement for the opt-in
//! Mobile AI Co-Pilot Companion Bridge.

use crate::companion::proto::{
    COMPANION_PROTOCOL_VERSION, CompanionChallengeRequest, CompanionChallengeResponse,
    CompanionDisconnectReason, CompanionVerifyRequest, CompanionVerifyResponse,
    compute_companion_server_hmac, decode_hex32, encode_hex32, is_all_zero_nonce,
    verify_companion_client_hmac,
};
use crate::server::companion::{CompanionBridgeState, CompanionPeerInfo};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::RngCore;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use zeroize::Zeroizing;

pub const AUTH_MAX_FAILURES: u32 = 5;
pub const AUTH_FAILURE_WINDOW: Duration = Duration::from_secs(5 * 60);
pub const AUTH_LOCKOUT_DURATION: Duration = Duration::from_secs(60);
const MAX_AUTH_LIMITER_ENTRIES: usize = 1024;

pub const CHALLENGE_TTL: Duration = Duration::from_secs(30);
const MAX_PENDING_CHALLENGES_GLOBAL: usize = 64;
const MAX_PENDING_CHALLENGES_PER_IP: usize = 4;

pub const SESSION_HARD_TTL: Duration = Duration::from_secs(12 * 60 * 60);
pub const SESSION_IDLE_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_ACTIVE_SESSIONS_GLOBAL: usize = 16;
const MAX_ACTIVE_SESSIONS_PER_DEVICE: usize = 4;

#[derive(Debug, Clone)]
pub struct AuthenticatedCompanionSession {
    pub token_hash: [u8; 32],
    pub device_id: String,
    pub device_label: String,
    pub disconnect_rx: watch::Receiver<Option<CompanionDisconnectReason>>,
}

struct PendingChallenge {
    peer_ip: IpAddr,
    cert_sha256: [u8; 32],
    server_nonce: [u8; 32],
    expires_at: Instant,
}

struct ActiveCompanionSession {
    device_id: String,
    device_label: String,
    vault_epoch: u64,
    created_at: Instant,
    last_activity: Instant,
    disconnect_tx: watch::Sender<Option<CompanionDisconnectReason>>,
}

struct AuthAttemptState {
    failures: u32,
    window_start: Instant,
    locked_until: Option<Instant>,
}

#[derive(Default)]
struct CompanionAuthRateLimiter {
    entries: HashMap<IpAddr, AuthAttemptState>,
}

impl CompanionAuthRateLimiter {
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

    fn record_failure(&mut self, ip: IpAddr) -> Option<Duration> {
        let now = Instant::now();
        if self.entries.len() > 256 {
            self.entries.retain(|_, st| {
                st.locked_until.is_some_and(|u| now < u)
                    || now.duration_since(st.window_start) < AUTH_FAILURE_WINDOW
            });
        }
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
            return Some(AUTH_LOCKOUT_DURATION);
        }
        None
    }

    fn record_success(&mut self, ip: IpAddr) {
        self.entries.remove(&ip);
    }
}

pub struct CompanionAuthState {
    vault_epoch: AtomicU64,
    status_revision: Arc<AtomicU64>,
    challenges: Mutex<HashMap<String, PendingChallenge>>,
    rate_limiter: Mutex<CompanionAuthRateLimiter>,
    sessions: Mutex<HashMap<[u8; 32], ActiveCompanionSession>>,
    active_streams_by_device: Mutex<HashMap<String, usize>>,
}

impl Default for CompanionAuthState {
    fn default() -> Self {
        Self::new()
    }
}

impl CompanionAuthState {
    pub fn new() -> Self {
        Self::with_revision_counter(Arc::new(AtomicU64::new(1)))
    }

    pub fn with_revision_counter(status_revision: Arc<AtomicU64>) -> Self {
        Self {
            vault_epoch: AtomicU64::new(1),
            status_revision,
            challenges: Mutex::new(HashMap::new()),
            rate_limiter: Mutex::new(CompanionAuthRateLimiter::default()),
            sessions: Mutex::new(HashMap::new()),
            active_streams_by_device: Mutex::new(HashMap::new()),
        }
    }

    pub fn revision(&self) -> u64 {
        self.status_revision.load(Ordering::Acquire)
    }

    fn bump_revision(&self) {
        self.status_revision.fetch_add(1, Ordering::AcqRel);
    }

    pub fn current_vault_epoch(&self) -> u64 {
        self.vault_epoch.load(Ordering::Acquire)
    }

    /// Fails closed on Vault lock: bumps `vault_epoch`, drops all pending challenges, evicts
    /// every active session, and signals every live WS/SSE stream with `VaultLocked`.
    pub fn on_vault_locked(&self) {
        self.vault_epoch.fetch_add(1, Ordering::AcqRel);
        self.challenges.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.disconnect_all_sessions(CompanionDisconnectReason::VaultLocked);
    }

    /// Immediately invalidates all active sessions for `device_id` and terminates its live streams.
    pub fn revoke_device_sessions(&self, device_id: &str) {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let target_keys: Vec<[u8; 32]> = sessions
            .iter()
            .filter(|(_, s)| s.device_id == device_id)
            .map(|(k, _)| *k)
            .collect();
        for key in target_keys {
            if let Some(sess) = sessions.remove(&key) {
                let _ = sess
                    .disconnect_tx
                    .send(Some(CompanionDisconnectReason::DeviceRevoked));
            }
        }
        self.bump_revision();
    }

    /// Invalidates all active sessions and drops all pending challenges with `reason`.
    pub fn disconnect_all_sessions(&self, reason: CompanionDisconnectReason) {
        self.challenges.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        for (_, sess) in sessions.drain() {
            let _ = sess.disconnect_tx.send(Some(reason));
        }
        self.bump_revision();
    }

    /// Removes one ephemeral session (called on `/companion/v1/auth/logout`).
    pub fn logout_session(&self, token_hash: &[u8; 32]) {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sess) = sessions.remove(token_hash) {
            let _ = sess
                .disconnect_tx
                .send(Some(CompanionDisconnectReason::SessionExpired));
        }
        self.bump_revision();
    }

    pub fn increment_device_stream(&self, device_id: &str) {
        let mut map = self
            .active_streams_by_device
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *map.entry(device_id.to_string()).or_insert(0) += 1;
        drop(map);
        self.bump_revision();
    }

    pub fn decrement_device_stream(&self, device_id: &str) {
        let mut map = self
            .active_streams_by_device
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(count) = map.get_mut(device_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                map.remove(device_id);
            }
        }
        drop(map);
        self.bump_revision();
    }

    /// Records a malformed `/auth/verify` payload against the per-IP rate limiter so unthrottled
    /// syntax probing cannot bypass lockout.
    pub fn record_malformed_verify(&self, peer_ip: IpAddr) -> Response {
        let mut limiter = self
            .rate_limiter
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(remaining) = limiter.check_locked(peer_ip) {
            return rate_limited_response(remaining);
        }
        if let Some(lock_dur) = limiter.record_failure(peer_ip) {
            return rate_limited_response(lock_dur);
        }
        unauthorized_response()
    }

    pub fn connected_device_ids(&self) -> HashSet<String> {
        self.active_streams_by_device
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect()
    }

    pub fn connected_stream_count(&self) -> usize {
        self.active_streams_by_device
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .sum()
    }

    pub fn active_session_count(&self) -> usize {
        let now = Instant::now();
        let epoch = self.current_vault_epoch();
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.retain(|_, s| {
            s.vault_epoch == epoch
                && now.duration_since(s.created_at) < SESSION_HARD_TTL
                && now.duration_since(s.last_activity) < SESSION_IDLE_TTL
        });
        sessions.len()
    }

    pub fn issue_challenge(
        &self,
        peer_ip: IpAddr,
        cert_sha256: [u8; 32],
    ) -> Result<CompanionChallengeResponse, Response> {
        if let Some(remaining) = self
            .rate_limiter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .check_locked(peer_ip)
        {
            return Err(rate_limited_response(remaining));
        }

        let now = Instant::now();
        let mut challenges = self.challenges.lock().unwrap_or_else(|e| e.into_inner());
        challenges.retain(|_, c| c.expires_at > now);

        let per_ip_count = challenges.values().filter(|c| c.peer_ip == peer_ip).count();
        if per_ip_count >= MAX_PENDING_CHALLENGES_PER_IP {
            // Evict oldest challenge for this IP so a retrying client doesn't wedge itself.
            if let Some(oldest) = challenges
                .iter()
                .filter(|(_, c)| c.peer_ip == peer_ip)
                .min_by_key(|(_, c)| c.expires_at)
                .map(|(k, _)| k.clone())
            {
                challenges.remove(&oldest);
            }
        }
        if challenges.len() >= MAX_PENDING_CHALLENGES_GLOBAL
            && let Some(oldest) = challenges
                .iter()
                .min_by_key(|(_, c)| c.expires_at)
                .map(|(k, _)| k.clone())
        {
            challenges.remove(&oldest);
        }

        let mut id_bytes = [0u8; 16];
        let mut server_nonce = [0u8; 32];
        rand::rng().fill_bytes(&mut id_bytes);
        rand::rng().fill_bytes(&mut server_nonce);
        let challenge_id: String = id_bytes.iter().map(|b| format!("{b:02x}")).collect();

        challenges.insert(
            challenge_id.clone(),
            PendingChallenge {
                peer_ip,
                cert_sha256,
                server_nonce,
                expires_at: now + CHALLENGE_TTL,
            },
        );

        Ok(CompanionChallengeResponse {
            protocol_version: COMPANION_PROTOCOL_VERSION,
            challenge_id,
            server_nonce: encode_hex32(&server_nonce),
        })
    }

    pub fn verify_and_create_session(
        &self,
        state: &CompanionBridgeState,
        peer: CompanionPeerInfo,
        req: CompanionVerifyRequest,
    ) -> Result<CompanionVerifyResponse, Response> {
        let peer_ip = peer.peer_addr.ip();

        if state.config_store().is_vault_locked() {
            return Err(vault_locked_response());
        }
        if let Some(remaining) = self
            .rate_limiter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .check_locked(peer_ip)
        {
            return Err(rate_limited_response(remaining));
        }

        // Single-use atomic removal: prevents challenge replay or repeated guesses against one nonce.
        let now = Instant::now();
        let pending = {
            let mut challenges = self.challenges.lock().unwrap_or_else(|e| e.into_inner());
            challenges.retain(|_, c| c.expires_at > now);
            challenges.remove(req.challenge_id.trim())
        };

        let record_fail_and_401 = || -> Response {
            let maybe_lock = self
                .rate_limiter
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record_failure(peer_ip);
            if let Some(lock_dur) = maybe_lock {
                return rate_limited_response(lock_dur);
            }
            unauthorized_response()
        };

        let Some(challenge) = pending else {
            return Err(record_fail_and_401());
        };
        if challenge.expires_at <= now
            || challenge.peer_ip != peer_ip
            || challenge.cert_sha256 != peer.cert_sha256
        {
            return Err(record_fail_and_401());
        }

        let Some(client_nonce) = decode_hex32(req.client_nonce.trim()) else {
            return Err(record_fail_and_401());
        };
        if is_all_zero_nonce(&client_nonce) {
            return Err(record_fail_and_401());
        }
        let Some(candidate_hmac) = decode_hex32(req.client_hmac.trim()) else {
            return Err(record_fail_and_401());
        };

        let active_devices = state.config_store().list_active_companion_device_tokens();
        if state.config_store().is_vault_locked() {
            return Err(vault_locked_response());
        }

        // Constant-time evaluation across EVERY active paired device token without short-circuiting.
        let mut matched: Option<(String, String, Zeroizing<String>)> = None;
        for (dev_id, dev_label, dev_token) in active_devices {
            let ok = verify_companion_client_hmac(
                dev_token.as_str(),
                &challenge.cert_sha256,
                &challenge.server_nonce,
                &client_nonce,
                &candidate_hmac,
            );
            if ok && matched.is_none() {
                matched = Some((dev_id, dev_label, dev_token));
            }
        }

        let Some((device_id, device_label, matched_token)) = matched else {
            return Err(record_fail_and_401());
        };

        self.rate_limiter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_success(peer_ip);

        // Compute channel-bound mutual server proof (`VXDC-SERVER-V1`).
        let server_hmac = compute_companion_server_hmac(
            matched_token.as_str(),
            &challenge.cert_sha256,
            &challenge.server_nonce,
            &client_nonce,
        );

        // Mint fresh 256-bit ephemeral session token and store only its SHA-256 hash.
        let mut raw_session = Zeroizing::new([0u8; 32]);
        rand::rng().fill_bytes(&mut *raw_session);
        let session_token = Zeroizing::new(URL_SAFE_NO_PAD.encode(*raw_session));
        let token_hash = hash_session_token(session_token.as_str());

        let epoch = self.current_vault_epoch();
        if state.config_store().is_vault_locked() {
            return Err(vault_locked_response());
        }

        let (disconnect_tx, _) = watch::channel(None);
        {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            // Re-verify Vault lock + epoch under the sessions lock so a concurrent `lock_vault()`
            // cannot race between authentication and session insertion.
            if state.config_store().is_vault_locked() || self.current_vault_epoch() != epoch {
                return Err(vault_locked_response());
            }
            sessions.retain(|_, s| {
                s.vault_epoch == epoch
                    && now.duration_since(s.created_at) < SESSION_HARD_TTL
                    && now.duration_since(s.last_activity) < SESSION_IDLE_TTL
            });

            // Enforce per-device cap by evicting oldest session for this device.
            while sessions
                .values()
                .filter(|s| s.device_id == device_id)
                .count()
                >= MAX_ACTIVE_SESSIONS_PER_DEVICE
            {
                if let Some(oldest_key) = sessions
                    .iter()
                    .filter(|(_, s)| s.device_id == device_id)
                    .min_by_key(|(_, s)| s.last_activity)
                    .map(|(k, _)| *k)
                {
                    if let Some(evicted) = sessions.remove(&oldest_key) {
                        let _ = evicted
                            .disconnect_tx
                            .send(Some(CompanionDisconnectReason::SessionExpired));
                    }
                } else {
                    break;
                }
            }

            // Enforce global session cap.
            while sessions.len() >= MAX_ACTIVE_SESSIONS_GLOBAL {
                if let Some(oldest_key) = sessions
                    .iter()
                    .min_by_key(|(_, s)| s.last_activity)
                    .map(|(k, _)| *k)
                {
                    if let Some(evicted) = sessions.remove(&oldest_key) {
                        let _ = evicted
                            .disconnect_tx
                            .send(Some(CompanionDisconnectReason::SessionExpired));
                    }
                } else {
                    break;
                }
            }

            sessions.insert(
                token_hash,
                ActiveCompanionSession {
                    device_id: device_id.clone(),
                    device_label: device_label.clone(),
                    vault_epoch: epoch,
                    created_at: now,
                    last_activity: now,
                    disconnect_tx,
                },
            );
        }
        self.bump_revision();

        // Persist last-used timestamp + IP off the request hot path.
        let cfg_handle = state.config_handle().clone();
        let dev_id_touch = device_id.clone();
        let ip_str = peer_ip.to_string();
        tokio::task::spawn_blocking(move || {
            cfg_handle.get().touch_companion_device_usage(&dev_id_touch, Some(&ip_str));
        });

        Ok(CompanionVerifyResponse {
            ok: true,
            server_hmac: encode_hex32(&server_hmac),
            session_token: session_token.as_str().to_string(),
            expires_in_secs: SESSION_HARD_TTL.as_secs(),
            device_id,
            device_label,
            desktop_version: crate::core_version().to_string(),
            desktop_name: super::desktop_display_name(),
        })
    }

    pub fn authenticate_bearer(
        &self,
        state: &CompanionBridgeState,
        headers: &HeaderMap,
    ) -> Result<AuthenticatedCompanionSession, Response> {
        if state.config_store().is_vault_locked() {
            return Err(vault_locked_response());
        }
        let Some(raw_token) = extract_bearer_header(headers) else {
            return Err(unauthorized_response());
        };
        if raw_token.len() < 16 || raw_token.len() > 256 {
            return Err(unauthorized_response());
        }
        let token_hash = hash_session_token(raw_token);
        let now = Instant::now();
        let epoch = self.current_vault_epoch();

        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let Some(sess) = sessions.get_mut(&token_hash) else {
            return Err(unauthorized_response());
        };

        let expired = sess.vault_epoch != epoch
            || now.duration_since(sess.created_at) >= SESSION_HARD_TTL
            || now.duration_since(sess.last_activity) >= SESSION_IDLE_TTL;
        if expired {
            if let Some(removed) = sessions.remove(&token_hash) {
                let _ = removed
                    .disconnect_tx
                    .send(Some(CompanionDisconnectReason::SessionExpired));
            }
            return Err(unauthorized_response());
        }

        let device_id = sess.device_id.clone();
        if !state.config_store().is_companion_device_active(&device_id) {
            if let Some(removed) = sessions.remove(&token_hash) {
                let _ = removed
                    .disconnect_tx
                    .send(Some(CompanionDisconnectReason::DeviceRevoked));
            }
            return Err(if state.config_store().is_vault_locked() {
                vault_locked_response()
            } else {
                unauthorized_response()
            });
        }

        sess.last_activity = now;
        Ok(AuthenticatedCompanionSession {
            token_hash,
            device_id,
            device_label: sess.device_label.clone(),
            disconnect_rx: sess.disconnect_tx.subscribe(),
        })
    }
}

pub fn hash_session_token(token: &str) -> [u8; 32] {
    let digest = Sha256::digest(token.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn extract_bearer_header(headers: &HeaderMap) -> Option<&str> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let tok = raw
        .strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))?
        .trim();
    if tok.is_empty() { None } else { Some(tok) }
}

pub fn vault_locked_response() -> Response {
    (
        StatusCode::LOCKED,
        axum::Json(json!({
            "error": "Desktop Security Vault is locked. Unlock in VersyxDesk to continue.",
            "vaultLocked": true,
        })),
    )
        .into_response()
}

pub fn unauthorized_response() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        axum::Json(json!({ "error": "Authentication failed." })),
    )
        .into_response()
}

pub fn rate_limited_response(remaining: Duration) -> Response {
    let secs = remaining.as_secs().max(1);
    let mut resp = (
        StatusCode::TOO_MANY_REQUESTS,
        axum::Json(json!({
            "error": format!("Too many failed authentication attempts. Retry after {secs}s."),
            "retryAfterSecs": secs,
        })),
    )
        .into_response();
    if let Ok(hv) = HeaderValue::from_str(&secs.to_string()) {
        resp.headers_mut().insert(header::RETRY_AFTER, hv);
    }
    resp
}

/// Global Companion Bridge perimeter middleware (runs on ALL `/companion/v1/*` routes including
/// `/auth/*`): rejects browser `Origin` headers (`403`), enforces fail-closed `423 Locked` Vault
/// gate, and attaches strict security response headers.
pub async fn companion_perimeter_middleware(
    State(state): State<CompanionBridgeState>,
    req: Request,
    next: Next,
) -> Response {
    if req.headers().contains_key(header::ORIGIN) {
        return attach_security_headers(
            (
                StatusCode::FORBIDDEN,
                axum::Json(json!({
                    "error": "Browser Origin headers are not permitted on the Mobile Companion Bridge."
                })),
            )
                .into_response(),
        );
    }

    if state.config_store().is_vault_locked() {
        return attach_security_headers(vault_locked_response());
    }

    let resp = next.run(req).await;
    attach_security_headers(resp)
}

/// Bearer session middleware for all authenticated `/companion/v1/*` routes.
pub async fn companion_auth_middleware(
    State(state): State<CompanionBridgeState>,
    mut req: Request,
    next: Next,
) -> Response {
    match state.auth().authenticate_bearer(&state, req.headers()) {
        Ok(session) => {
            req.extensions_mut().insert(session);
            next.run(req).await
        }
        Err(resp) => resp,
    }
}

fn attach_security_headers(mut resp: Response) -> Response {
    let hdrs = resp.headers_mut();
    hdrs.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    hdrs.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    hdrs.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    resp
}

pub async fn challenge_handler(
    State(state): State<CompanionBridgeState>,
    headers: HeaderMap,
    peer: axum::Extension<CompanionPeerInfo>,
    body: Result<axum::Json<CompanionChallengeRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let parsed: CompanionChallengeRequest = match crate::server::parse_optional_json_body(
        &headers,
        body,
        "Invalid challenge request",
    ) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    if let Some(v) = parsed.protocol_version
        && v != COMPANION_PROTOCOL_VERSION
    {
        return (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({
                "error": format!("Unsupported protocolVersion {v} (expected {COMPANION_PROTOCOL_VERSION}).")
            })),
        )
            .into_response();
    }
    match state
        .auth()
        .issue_challenge(peer.peer_addr.ip(), peer.cert_sha256)
    {
        Ok(ch) => (StatusCode::OK, axum::Json(ch)).into_response(),
        Err(resp) => resp,
    }
}

pub async fn verify_handler(
    State(state): State<CompanionBridgeState>,
    peer: axum::Extension<CompanionPeerInfo>,
    body: Result<axum::Json<CompanionVerifyRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let req = match body {
        Ok(axum::Json(v)) => v,
        Err(axum::extract::rejection::JsonRejection::BytesRejection(rej)) => {
            return rej.into_response();
        }
        Err(_) => return state.auth().record_malformed_verify(peer.peer_addr.ip()),
    };
    match state.auth().verify_and_create_session(&state, peer.0, req) {
        Ok(resp) => (StatusCode::OK, axum::Json(resp)).into_response(),
        Err(resp) => resp,
    }
}

pub async fn logout_handler(
    State(state): State<CompanionBridgeState>,
    session: axum::Extension<AuthenticatedCompanionSession>,
) -> Response {
    state.auth().logout_session(&session.token_hash);
    (StatusCode::OK, axum::Json(json!({ "ok": true }))).into_response()
}
