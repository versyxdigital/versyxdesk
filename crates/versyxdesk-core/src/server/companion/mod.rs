//! Opt-in TLS 1.3 Mobile AI Co-Pilot Companion Bridge listener, certificate/DPAPI key
//! lifecycle, runtime supervisor (`COMPANION_BRIDGE`), and generic stream serving.
//!
//! Keeps `127.0.0.1:4680`'s loopback `security_guard_middleware` 100% untouched by serving
//! scoped `/companion/v1/*` routes on a completely separate opt-in (disabled-by-default)
//! TLS 1.3-only listener (`127.0.0.1:4686` default).

pub mod auth;
pub mod events;
pub mod routes;

use crate::companion::proto::CompanionDisconnectReason;
use crate::desktop::discovery::{
    COMPANION_PAIRING_URI_VERSION, CompanionPairingUri, format_companion_pairing_uri,
};
use crate::desktop::native_proto::{
    build_server_tls_config_with_alpn, cert_sha256_bytes, cert_sha256_fingerprint,
    is_disallowed_reparse_path, validate_dir_chain_no_disallowed_reparse,
};
use crate::server::companion::auth::CompanionAuthState;
use crate::server::companion::events::MAX_COMPANION_STREAMS;
use crate::server::companion::routes::build_companion_router;
use crate::store::config::{CONFIG_STORE, ConfigStore, atomic_write_bytes, restrict_path_to_owner};
use crate::store::vault::{
    CLIENT_COMPANION_KEY_DPAPI_ENTROPY, dpapi_seal_bytes, dpapi_supported, dpapi_unseal_bytes,
};
use crate::types::{CompanionDevicePublicInfo, SanitizedCompanionBridgeConfig};
use axum::Router;
use axum::body::Body;
use hyper_util::rt::TokioIo;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio_rustls::TlsAcceptor;
use tower_service::Service as _;
use zeroize::Zeroizing;

pub const MAX_COMPANION_CONNS: usize = 32;
pub const MAX_COMPANION_PREAUTH_CONNS: usize = 16;
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const HTTP_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(15);
const SNAPSHOT_MAX_PER_SEC_PER_DEVICE: usize = 4;

const COMPANION_CERT_FILE: &str = "companion-cert.der";
const COMPANION_KEY_SEALED_FILE: &str = "companion-key.sealed";
const COMPANION_KEY_RAW_FILE: &str = "companion-key.der";

#[derive(Debug, Clone, Copy)]
pub struct CompanionPeerInfo {
    pub peer_addr: SocketAddr,
    pub cert_sha256: [u8; 32],
}

/// Persistent self-signed ECDSA P-256 identity for the desktop Mobile Companion Bridge.
#[derive(Clone)]
pub struct CompanionCertIdentity {
    pub cert_der: Vec<u8>,
    pub key_der: Zeroizing<Vec<u8>>,
    pub sha256_bytes: [u8; 32],
    pub sha256_hex: String,
    pub sha256_colon: String,
}

impl std::fmt::Debug for CompanionCertIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompanionCertIdentity")
            .field("cert_len", &self.cert_der.len())
            .field("key_der", &"[REDACTED]")
            .field("sha256_colon", &self.sha256_colon)
            .finish()
    }
}

#[derive(Clone)]
pub enum CompanionConfigHandle {
    Global,
    Custom(Arc<ConfigStore>),
}

impl CompanionConfigHandle {
    pub fn get(&self) -> &ConfigStore {
        match self {
            Self::Global => &CONFIG_STORE,
            Self::Custom(arc) => arc.as_ref(),
        }
    }
}

#[derive(Default)]
struct SnapshotRateLimiter {
    per_device: HashMap<String, VecDeque<Instant>>,
}

impl SnapshotRateLimiter {
    fn allow(&mut self, device_id: &str) -> bool {
        let now = Instant::now();
        let window = Duration::from_secs(1);
        let q = self.per_device.entry(device_id.to_string()).or_default();
        while q
            .front()
            .is_some_and(|ts| now.saturating_duration_since(*ts) >= window)
        {
            q.pop_front();
        }
        if q.len() >= SNAPSHOT_MAX_PER_SEC_PER_DEVICE {
            return false;
        }
        q.push_back(now);
        if self.per_device.len() > 64 {
            self.per_device.retain(|_, v| {
                v.back()
                    .is_some_and(|ts| now.saturating_duration_since(*ts) < Duration::from_secs(30))
            });
        }
        true
    }
}

#[derive(Clone)]
pub struct CompanionBridgeState {
    config: CompanionConfigHandle,
    auth: Arc<CompanionAuthState>,
    stream_sem: Arc<Semaphore>,
    snapshot_limiter: Arc<Mutex<SnapshotRateLimiter>>,
}

impl CompanionBridgeState {
    pub fn new(config: CompanionConfigHandle, auth: Arc<CompanionAuthState>) -> Self {
        Self {
            config,
            auth,
            stream_sem: Arc::new(Semaphore::new(MAX_COMPANION_STREAMS)),
            snapshot_limiter: Arc::new(Mutex::new(SnapshotRateLimiter::default())),
        }
    }

    pub fn config_handle(&self) -> &CompanionConfigHandle {
        &self.config
    }

    pub fn config_store(&self) -> &ConfigStore {
        self.config.get()
    }

    pub fn auth(&self) -> &Arc<CompanionAuthState> {
        &self.auth
    }

    pub fn try_acquire_stream_permit(&self) -> Result<OwnedSemaphorePermit, String> {
        self.stream_sem
            .clone()
            .try_acquire_owned()
            .map_err(|_| "Maximum Companion event streams reached.".to_string())
    }

    pub fn check_snapshot_rate_limit(&self, device_id: &str) -> bool {
        self.snapshot_limiter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .allow(device_id)
    }
}

/// Runtime status snapshot surfaced in `versyxdesk-app` UI and headless logs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompanionBridgeRuntimeStatus {
    pub enabled: bool,
    pub running: bool,
    pub bind: String,
    pub port: u16,
    pub bound_addr: Option<SocketAddr>,
    pub cert_sha256_hex: Option<String>,
    pub cert_sha256_colon: Option<String>,
    pub connected_device_ids: HashSet<String>,
    pub connected_streams: usize,
    pub active_sessions: usize,
    pub last_error: Option<String>,
}

/// Live handle returned by `start_companion_bridge_server` (for isolated tests or manager).
pub struct CompanionBridgeHandle {
    pub local_addr: SocketAddr,
    pub cert: CompanionCertIdentity,
    pub auth: Arc<CompanionAuthState>,
    shutdown_tx: Option<oneshot::Sender<CompanionDisconnectReason>>,
}

impl CompanionBridgeHandle {
    pub fn shutdown(&mut self, reason: CompanionDisconnectReason) {
        self.auth.disconnect_all_sessions(reason);
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(reason);
        }
    }
}

impl Drop for CompanionBridgeHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(CompanionDisconnectReason::BridgeDisabled);
        }
    }
}

/// Computes a safe desktop display name for post-auth Companion metadata (never disclosed pre-auth).
pub fn desktop_display_name() -> String {
    let raw = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "VersyxDesk".to_string());
    let clean: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(48)
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        "VersyxDesk".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Generates or reloads the persistent ECDSA P-256 TLS 1.3 certificate + DPAPI-protected private
/// key for the Mobile Companion Bridge inside `cert_dir`.
pub fn load_or_generate_companion_cert(cert_dir: &Path) -> Result<CompanionCertIdentity, String> {
    validate_cert_dir_safe(cert_dir)?;
    let cert_path = cert_dir.join(COMPANION_CERT_FILE);
    let sealed_key_path = cert_dir.join(COMPANION_KEY_SEALED_FILE);
    let raw_key_path = cert_dir.join(COMPANION_KEY_RAW_FILE);

    if cert_path.is_file() && !is_disallowed_reparse_path(&cert_path).unwrap_or(true) {
        let loaded_key: Option<Zeroizing<Vec<u8>>> = if dpapi_supported()
            && sealed_key_path.is_file()
            && !is_disallowed_reparse_path(&sealed_key_path).unwrap_or(true)
        {
            fs::read_to_string(&sealed_key_path)
                .ok()
                .and_then(|s| dpapi_unseal_bytes(s.trim(), CLIENT_COMPANION_KEY_DPAPI_ENTROPY).ok())
        } else if raw_key_path.is_file()
            && !is_disallowed_reparse_path(&raw_key_path).unwrap_or(true)
        {
            fs::read(&raw_key_path).ok().map(Zeroizing::new)
        } else {
            None
        };

        if let (Ok(cert_der), Some(key_der)) = (fs::read(&cert_path), loaded_key)
            && !cert_der.is_empty()
            && !key_der.is_empty()
            && build_server_tls_config_with_alpn(
                cert_der.clone(),
                key_der.to_vec(),
                &[b"http/1.1"],
            )
            .is_ok()
        {
            // Migrate any legacy raw DER key to DPAPI-sealed storage on Windows.
            if dpapi_supported()
                && !sealed_key_path.is_file()
                && let Ok(sealed) =
                    dpapi_seal_bytes(key_der.as_slice(), CLIENT_COMPANION_KEY_DPAPI_ENTROPY)
                && atomic_write_bytes(&sealed_key_path, sealed.as_bytes()).is_ok()
            {
                let _ = fs::remove_file(&raw_key_path);
            }
            let _ = restrict_path_to_owner(cert_dir);
            return Ok(build_cert_identity(cert_der, key_der));
        }
    }

    generate_and_persist_companion_cert(cert_dir)
}

/// Atomically rotates the Mobile Companion Bridge ECDSA P-256 certificate & private key,
/// invalidating all previously pinned mobile device certificates.
pub fn rotate_companion_cert(cert_dir: &Path) -> Result<CompanionCertIdentity, String> {
    validate_cert_dir_safe(cert_dir)?;
    generate_and_persist_companion_cert(cert_dir)
}

fn validate_cert_dir_safe(cert_dir: &Path) -> Result<(), String> {
    if cert_dir.exists() {
        validate_dir_chain_no_disallowed_reparse(cert_dir)?;
    } else {
        if let Some(parent) = cert_dir.parent()
            && !parent.as_os_str().is_empty()
            && parent.exists()
        {
            validate_dir_chain_no_disallowed_reparse(parent)?;
        }
        fs::create_dir_all(cert_dir)
            .map_err(|e| format!("Failed creating Companion cert directory: {e}"))?;
        let _ = restrict_path_to_owner(cert_dir);
    }
    Ok(())
}

fn generate_and_persist_companion_cert(cert_dir: &Path) -> Result<CompanionCertIdentity, String> {
    use chrono::{Datelike, Duration as ChronoDuration, Utc};
    use rcgen::{CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, KeyPair};

    let mut params = CertificateParams::new(vec![
        "versyxdesk-companion.local".to_string(),
        "localhost".to_string(),
    ])
    .map_err(|e| format!("Failed building Companion TLS certificate params: {e}"))?;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "VersyxDesk Companion Bridge");
    dn.push(DnType::OrganizationName, "Versyx Digital");
    params.distinguished_name = dn;
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];

    let start = Utc::now() - ChronoDuration::days(1);
    let end = Utc::now() + ChronoDuration::days(3650);
    params.not_before = rcgen::date_time_ymd(start.year(), start.month() as u8, start.day() as u8);
    params.not_after = rcgen::date_time_ymd(end.year(), end.month() as u8, end.day() as u8);

    let key_pair = KeyPair::generate()
        .map_err(|e| format!("Failed generating Companion ECDSA P-256 key pair: {e}"))?;
    let cert = params
        .self_signed(&key_pair)
        .map_err(|e| format!("Failed self-signing Companion TLS certificate: {e}"))?;

    let cert_der = cert.der().to_vec();
    let key_der = Zeroizing::new(key_pair.serialize_der());

    let cert_path = cert_dir.join(COMPANION_CERT_FILE);
    let sealed_key_path = cert_dir.join(COMPANION_KEY_SEALED_FILE);
    let raw_key_path = cert_dir.join(COMPANION_KEY_RAW_FILE);

    atomic_write_bytes(&cert_path, &cert_der)
        .map_err(|e| format!("Failed persisting companion-cert.der: {e}"))?;
    if dpapi_supported() {
        let sealed = dpapi_seal_bytes(key_der.as_slice(), CLIENT_COMPANION_KEY_DPAPI_ENTROPY)?;
        atomic_write_bytes(&sealed_key_path, sealed.as_bytes())
            .map_err(|e| format!("Failed persisting DPAPI-sealed companion-key.sealed: {e}"))?;
        let _ = fs::remove_file(&raw_key_path);
    } else {
        atomic_write_bytes(&raw_key_path, key_der.as_slice())
            .map_err(|e| format!("Failed persisting companion-key.der: {e}"))?;
    }

    Ok(build_cert_identity(cert_der, key_der))
}

fn build_cert_identity(cert_der: Vec<u8>, key_der: Zeroizing<Vec<u8>>) -> CompanionCertIdentity {
    let sha256_bytes = cert_sha256_bytes(&cert_der);
    let sha256_hex: String = sha256_bytes.iter().map(|b| format!("{b:02x}")).collect();
    let sha256_colon = cert_sha256_fingerprint(&cert_der);
    CompanionCertIdentity {
        cert_der,
        key_der,
        sha256_bytes,
        sha256_hex,
        sha256_colon,
    }
}

/// Serves a single already-accepted async stream (TCP or in-memory `DuplexStream`) over strict
/// TLS 1.3 (ALPN `http/1.1`) into the scoped Companion Bridge Axum router with WebSocket upgrades.
pub async fn serve_companion_tls_stream<S>(
    stream: S,
    peer_addr: SocketAddr,
    acceptor: TlsAcceptor,
    cert_sha256: [u8; 32],
    router: Router,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    serve_companion_tls_stream_inner(stream, peer_addr, acceptor, cert_sha256, router, None).await;
}

async fn serve_companion_tls_stream_inner<S>(
    stream: S,
    peer_addr: SocketAddr,
    acceptor: TlsAcceptor,
    cert_sha256: [u8; 32],
    router: Router,
    preauth_permit: Option<OwnedSemaphorePermit>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let tls_stream = match tokio::time::timeout(TLS_HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await
    {
        Ok(Ok(s)) => s,
        Ok(Err(err)) => {
            tracing::debug!("Companion Bridge TLS 1.3 handshake rejected from {peer_addr}: {err}");
            return;
        }
        Err(_) => {
            tracing::debug!("Companion Bridge TLS 1.3 handshake timed out from {peer_addr}");
            return;
        }
    };
    // Release the pre-auth TLS handshake permit once TLS 1.3 negotiation succeeds.
    drop(preauth_permit);

    let peer_info = CompanionPeerInfo {
        peer_addr,
        cert_sha256,
    };
    let svc = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
        let mut router = router.clone();
        async move {
            let mut req = req.map(Body::new);
            req.extensions_mut().insert(peer_info);
            router.call(req).await
        }
    });

    let mut builder = hyper::server::conn::http1::Builder::new();
    builder
        .timer(hyper_util::rt::TokioTimer::new())
        .header_read_timeout(HTTP_HEADER_READ_TIMEOUT);
    if let Err(err) = builder
        .serve_connection(TokioIo::new(tls_stream), svc)
        .with_upgrades()
        .await
    {
        tracing::debug!("Companion Bridge connection from {peer_addr} closed: {err}");
    }
}

/// Starts a standalone TLS 1.3 Companion Bridge listener bound to `(bind_ip, port)` backed by
/// `config_handle`. Used both by `COMPANION_BRIDGE` and isolated unit/integration tests.
pub async fn start_companion_bridge_server(
    config_handle: CompanionConfigHandle,
    bind_ip: &str,
    port: u16,
    cert_override: Option<CompanionCertIdentity>,
) -> Result<CompanionBridgeHandle, String> {
    start_companion_bridge_server_with_revision(
        config_handle,
        bind_ip,
        port,
        cert_override,
        Arc::new(AtomicU64::new(1)),
    )
    .await
}

async fn start_companion_bridge_server_with_revision(
    config_handle: CompanionConfigHandle,
    bind_ip: &str,
    port: u16,
    cert_override: Option<CompanionCertIdentity>,
    status_revision: Arc<AtomicU64>,
) -> Result<CompanionBridgeHandle, String> {
    crate::ensure_rustls_crypto_provider();
    let cert = match cert_override {
        Some(c) => c,
        None => load_or_generate_companion_cert(&config_handle.get().get_data_dir())?,
    };
    let tls_cfg = build_server_tls_config_with_alpn(
        cert.cert_der.clone(),
        cert.key_der.to_vec(),
        &[b"http/1.1"],
    )?;
    let acceptor = TlsAcceptor::from(tls_cfg);

    let bind_addr = if bind_ip.contains(':') && !bind_ip.starts_with('[') {
        format!("[{bind_ip}]:{port}")
    } else {
        format!("{bind_ip}:{port}")
    };
    let listener = TcpListener::bind(&bind_addr)
        .await
        .map_err(|e| format!("Failed binding Companion Bridge on {bind_addr}: {e}"))?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| format!("Failed reading Companion Bridge local addr: {e}"))?;

    let auth = Arc::new(CompanionAuthState::with_revision_counter(status_revision));
    let state = CompanionBridgeState::new(config_handle.clone(), auth.clone());
    let router = build_companion_router(state);
    let cert_sha256 = cert.sha256_bytes;
    let conn_sem = Arc::new(Semaphore::new(MAX_COMPANION_CONNS));
    let preauth_sem = Arc::new(Semaphore::new(MAX_COMPANION_PREAUTH_CONNS));

    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<CompanionDisconnectReason>();
    let mut vault_rx = config_handle.get().subscribe_vault_locked();
    let auth_for_loop = auth.clone();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                reason = &mut shutdown_rx => {
                    let disc = reason.unwrap_or(CompanionDisconnectReason::BridgeDisabled);
                    auth_for_loop.disconnect_all_sessions(disc);
                    break;
                }
                res = vault_rx.changed() => {
                    match res {
                        Ok(()) if *vault_rx.borrow() => auth_for_loop.on_vault_locked(),
                        Ok(()) => {}
                        Err(_) => break,
                    }
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, peer_addr)) => {
                            let Ok(permit) = conn_sem.clone().try_acquire_owned() else {
                                drop(stream);
                                continue;
                            };
                            let Ok(preauth_permit) = preauth_sem.clone().try_acquire_owned() else {
                                drop(permit);
                                drop(stream);
                                continue;
                            };
                            let _ = stream.set_nodelay(true);
                            let acceptor = acceptor.clone();
                            let router = router.clone();
                            tokio::spawn(async move {
                                let _permit = permit;
                                serve_companion_tls_stream_inner(
                                    stream,
                                    peer_addr,
                                    acceptor,
                                    cert_sha256,
                                    router,
                                    Some(preauth_permit),
                                )
                                .await;
                            });
                        }
                        Err(err) => {
                            tracing::warn!("Companion Bridge accept error: {err}");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                    }
                }
            }
        }
    });

    Ok(CompanionBridgeHandle {
        local_addr,
        cert,
        auth,
        shutdown_tx: Some(shutdown_tx),
    })
}

struct CompanionManagerInner {
    handle: Option<CompanionBridgeHandle>,
    cached_cert_hex: Option<String>,
    cached_cert_colon: Option<String>,
    last_error: Option<String>,
    /// Tracks `(bind, port)` of the currently running listener to avoid redundant restarts.
    active_bind: Option<(String, u16)>,
}

/// Global supervisor managing the desktop Mobile Companion Bridge lifecycle for both
/// `versyxdesk-app` and `versyxdesk-server`.
pub struct CompanionBridgeManager {
    inner: Mutex<CompanionManagerInner>,
    /// Serializes async start/stop/restart/rotate transitions so concurrent UI toggles or API
    /// calls can never race on socket rebinding or orphan a newly bound listener.
    lifecycle_lock: tokio::sync::Mutex<()>,
    status_revision: Arc<AtomicU64>,
}

impl Default for CompanionBridgeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl CompanionBridgeManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(CompanionManagerInner {
                handle: None,
                cached_cert_hex: None,
                cached_cert_colon: None,
                last_error: None,
                active_bind: None,
            }),
            lifecycle_lock: tokio::sync::Mutex::new(()),
            status_revision: Arc::new(AtomicU64::new(1)),
        }
    }

    /// Lock-free monotonic revision counter bumped whenever Companion Bridge runtime state,
    /// connected streams, sessions, paired devices, certificate, or Vault lock state changes.
    pub fn revision(&self) -> u64 {
        self.status_revision.load(Ordering::Acquire)
    }

    fn bump_revision(&self) {
        self.status_revision.fetch_add(1, Ordering::AcqRel);
    }

    /// Synchronous Vault-lock hook called directly from `ConfigStore::lock_vault()` so live
    /// Companion sessions and WS/SSE streams terminate immediately without waiting for async polls.
    pub fn on_vault_locked(&self) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref handle) = inner.handle {
            handle.auth.on_vault_locked();
        }
        drop(inner);
        self.bump_revision();
    }

    /// Synchronizes the running TLS 1.3 listener with `CONFIG_STORE.get_companion_bridge_config()`.
    /// Safe to call on startup and whenever the operator toggles enable/bind/port in the UI.
    pub async fn sync_with_config(&self) -> CompanionBridgeRuntimeStatus {
        let cfg = CONFIG_STORE.get_companion_bridge_config();
        self.apply_explicit_config(cfg.enabled, cfg.bind, cfg.port, false)
            .await
    }

    /// Starts, restarts, or stops the Companion Bridge with explicit `(enabled, bind, port)`
    /// settings (used by both `sync_with_config` and `versyxdesk-server` CLI overrides).
    pub async fn apply_explicit_config(
        &self,
        enabled: bool,
        bind: String,
        port: u16,
        force_restart: bool,
    ) -> CompanionBridgeRuntimeStatus {
        let _lifecycle = self.lifecycle_lock.lock().await;
        self.apply_explicit_config_locked(enabled, bind, port, force_restart)
            .await
    }

    async fn apply_explicit_config_locked(
        &self,
        enabled: bool,
        bind: String,
        port: u16,
        force_restart: bool,
    ) -> CompanionBridgeRuntimeStatus {
        if !enabled {
            let old = {
                let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.active_bind = None;
                inner.last_error = None;
                inner.handle.take()
            };
            if let Some(mut h) = old {
                h.shutdown(CompanionDisconnectReason::BridgeDisabled);
            }
            self.bump_revision();
            return self.status();
        }

        // Fast path: already bound on exact target `(bind, port)`.
        if !force_restart {
            let already_ok = {
                let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.handle.is_some()
                    && inner.active_bind.as_ref() == Some(&(bind.clone(), port))
            };
            if already_ok {
                return self.status();
            }
        }

        // Stop previous listener before rebinding (releases socket on Windows immediately).
        let old = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.active_bind = None;
            inner.handle.take()
        };
        if let Some(mut h) = old {
            h.shutdown(if force_restart {
                CompanionDisconnectReason::CertRotated
            } else {
                CompanionDisconnectReason::BridgeDisabled
            });
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        match start_companion_bridge_server_with_revision(
            CompanionConfigHandle::Global,
            &bind,
            port,
            None,
            self.status_revision.clone(),
        )
        .await
        {
            Ok(handle) => {
                tracing::info!(
                    "VersyxDesk Mobile Companion Bridge (TLS 1.3) listening on https://{} (SHA-256: {})",
                    handle.local_addr,
                    handle.cert.sha256_colon
                );
                let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.cached_cert_hex = Some(handle.cert.sha256_hex.clone());
                inner.cached_cert_colon = Some(handle.cert.sha256_colon.clone());
                inner.last_error = None;
                inner.active_bind = Some((bind, port));
                inner.handle = Some(handle);
            }
            Err(err) => {
                tracing::error!("Failed starting Mobile Companion Bridge: {err}");
                let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.last_error = Some(err);
                inner.active_bind = None;
            }
        }
        self.bump_revision();

        self.status()
    }

    /// Ensures the Companion Bridge certificate exists on disk and returns its SHA-256 `(hex, colon)`.
    pub fn ensure_cert_fingerprint(&self) -> Result<(String, String), String> {
        let cert = load_or_generate_companion_cert(&CONFIG_STORE.get_data_dir())?;
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.cached_cert_hex = Some(cert.sha256_hex.clone());
        inner.cached_cert_colon = Some(cert.sha256_colon.clone());
        Ok((cert.sha256_hex, cert.sha256_colon))
    }

    /// Rotates the Companion Bridge TLS 1.3 certificate, disconnecting all live mobile clients
    /// and restarting the listener if currently enabled.
    pub async fn rotate_certificate(&self) -> Result<CompanionBridgeRuntimeStatus, String> {
        let _lifecycle = self.lifecycle_lock.lock().await;
        let cert = rotate_companion_cert(&CONFIG_STORE.get_data_dir())?;
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.cached_cert_hex = Some(cert.sha256_hex.clone());
            inner.cached_cert_colon = Some(cert.sha256_colon.clone());
        }
        let cfg = CONFIG_STORE.get_companion_bridge_config();
        Ok(self
            .apply_explicit_config_locked(cfg.enabled, cfg.bind, cfg.port, true)
            .await)
    }

    /// Revokes one paired mobile device in `CONFIG_STORE` and immediately disconnects its live sessions.
    pub fn revoke_device(&self, device_id: &str) -> Result<bool, String> {
        let removed = CONFIG_STORE.revoke_companion_device(device_id)?;
        if removed {
            let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ref handle) = inner.handle {
                handle.auth.revoke_device_sessions(device_id);
            }
            drop(inner);
            self.bump_revision();
        }
        Ok(removed)
    }

    /// Revokes all paired mobile devices in `CONFIG_STORE` and disconnects all active mobile streams.
    pub fn revoke_all_devices(&self) -> Result<usize, String> {
        let count = CONFIG_STORE.revoke_all_companion_devices()?;
        if count > 0 {
            let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ref handle) = inner.handle {
                handle
                    .auth
                    .disconnect_all_sessions(CompanionDisconnectReason::DeviceRevoked);
            }
            drop(inner);
            self.bump_revision();
        }
        Ok(count)
    }

    /// Mints a new revocable mobile device token and returns `(public_info, formatted_uri)`.
    pub fn pair_new_device(
        &self,
        device_label: &str,
        pairing_host: &str,
    ) -> Result<(CompanionDevicePublicInfo, Zeroizing<String>), String> {
        let cfg = CONFIG_STORE.get_companion_bridge_config();
        let tunnel_ssh = cfg.bind == "127.0.0.1" || cfg.bind == "::1";
        self.pair_new_device_with_target(device_label, pairing_host, cfg.port, tunnel_ssh)
    }

    /// Mints a new revocable mobile device token using an explicit `(pairing_host, port, tunnel_ssh)`.
    pub fn pair_new_device_with_target(
        &self,
        device_label: &str,
        pairing_host: &str,
        port: u16,
        tunnel_ssh: bool,
    ) -> Result<(CompanionDevicePublicInfo, Zeroizing<String>), String> {
        if CONFIG_STORE.is_vault_locked() {
            return Err("Unlock the Security Vault before pairing a mobile device.".into());
        }
        let (fp_hex, _) = self.ensure_cert_fingerprint()?;
        let (info, token) = CONFIG_STORE.add_companion_device(device_label)?;
        let uri_struct = CompanionPairingUri {
            host: pairing_host.to_string(),
            port,
            fingerprint: fp_hex,
            token: token.as_str().to_string(),
            name: Some(desktop_display_name()),
            device: Some(info.label.clone()),
            version: COMPANION_PAIRING_URI_VERSION,
            tunnel_ssh,
        };
        let uri_str = format_companion_pairing_uri(&uri_struct).inspect_err(|_| {
            // Roll back the minted token if formatting failed.
            let _ = CONFIG_STORE.revoke_companion_device(&info.id);
        })?;
        self.bump_revision();
        Ok((info, Zeroizing::new(uri_str)))
    }

    /// Returns a sanitized config snapshot enriched with live `connected` flags per device.
    pub fn sanitized_config_with_live_status(&self) -> SanitizedCompanionBridgeConfig {
        let mut cfg = CONFIG_STORE.get_sanitized_companion_bridge_config();
        let connected = self.connected_device_ids();
        for dev in &mut cfg.devices {
            dev.connected = connected.contains(&dev.id);
        }
        cfg
    }

    pub fn connected_device_ids(&self) -> HashSet<String> {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .handle
            .as_ref()
            .map(|h| h.auth.connected_device_ids())
            .unwrap_or_default()
    }

    pub fn connected_device_count(&self) -> usize {
        self.connected_device_ids().len()
    }

    pub fn status(&self) -> CompanionBridgeRuntimeStatus {
        let cfg = CONFIG_STORE.get_companion_bridge_config();
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (running, bound_addr, cert_hex, cert_colon, connected_ids, streams, sessions) =
            if let Some(ref handle) = inner.handle {
                (
                    true,
                    Some(handle.local_addr),
                    Some(handle.cert.sha256_hex.clone()),
                    Some(handle.cert.sha256_colon.clone()),
                    handle.auth.connected_device_ids(),
                    handle.auth.connected_stream_count(),
                    handle.auth.active_session_count(),
                )
            } else {
                (
                    false,
                    None,
                    inner.cached_cert_hex.clone(),
                    inner.cached_cert_colon.clone(),
                    HashSet::new(),
                    0,
                    0,
                )
            };
        CompanionBridgeRuntimeStatus {
            enabled: cfg.enabled,
            running,
            bind: cfg.bind,
            port: cfg.port,
            bound_addr,
            cert_sha256_hex: cert_hex,
            cert_sha256_colon: cert_colon,
            connected_device_ids: connected_ids,
            connected_streams: streams,
            active_sessions: sessions,
            last_error: inner.last_error.clone(),
        }
    }

    pub fn shutdown(&self) {
        let old = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.active_bind = None;
            inner.handle.take()
        };
        if let Some(mut h) = old {
            h.shutdown(CompanionDisconnectReason::BridgeDisabled);
        }
        self.bump_revision();
    }
}

pub static COMPANION_BRIDGE: LazyLock<CompanionBridgeManager> =
    LazyLock::new(CompanionBridgeManager::new);
