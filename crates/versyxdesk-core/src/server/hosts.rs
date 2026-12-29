use crate::desktop::discovery::{
    discover_nearby_hosts, normalize_cert_fingerprint_hex, parse_pairing_uri,
};
use crate::desktop::power::{
    parse_and_normalize_mac, send_wol_magic_packet, validate_wol_broadcast,
};
use crate::desktop::reachability::{MAX_REACHABILITY_HOSTS, probe_hosts_reachability};
use crate::desktop::ssh_tunnel::{
    MAX_SSH_PRIVATE_KEY_BYTES, parse_and_normalize_ssh_host_key_pin, probe_host_transport,
    probe_ssh_host_key,
};
use crate::store::config::{
    CONFIG_STORE, ConfigStore, KeyDeckStoreError, UpsertHostInput,
    sanitize_optional_rdp_shared_dir,
};
use crate::types::{
    HostProtocol, KeyDeckEntry, MonitorPreset, NativeTransportMode, ProtectedZone,
    RdpMonitorLayoutPreset, RdpSecurity, ResizeMethod, SavedRegion, SshAuthMethod, SshTunnelConfig,
};
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

static DISCOVER_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();
static SSH_PROBE_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();
static REACHABILITY_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

fn discover_semaphore() -> &'static Arc<Semaphore> {
    DISCOVER_SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(2)))
}

fn ssh_probe_semaphore() -> &'static Arc<Semaphore> {
    SSH_PROBE_SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(4)))
}

fn reachability_semaphore() -> &'static Arc<Semaphore> {
    REACHABILITY_SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(2)))
}

#[derive(Default)]
struct WolRateLimiter {
    per_host: HashMap<String, Instant>,
    global_window: VecDeque<Instant>,
}

impl WolRateLimiter {
    fn check_and_record(&mut self, host_id: &str) -> Result<(), String> {
        let now = Instant::now();
        self.global_window
            .retain(|ts| now.saturating_duration_since(*ts) < Duration::from_secs(60));
        self.per_host
            .retain(|_, ts| now.saturating_duration_since(*ts) < Duration::from_secs(60));
        if let Some(prev) = self.per_host.get(host_id)
            && now.saturating_duration_since(*prev) < Duration::from_secs(2)
        {
            return Err(
                "Wake-on-LAN rate limited for this host; wait 2 seconds before retrying.".into(),
            );
        }
        if self.global_window.len() >= 10 {
            return Err("Wake-on-LAN global rate limit reached (max 10/minute).".into());
        }
        self.per_host.insert(host_id.to_string(), now);
        self.global_window.push_back(now);
        Ok(())
    }
}

fn wol_rate_limiter() -> &'static Mutex<WolRateLimiter> {
    static LIMITER: OnceLock<Mutex<WolRateLimiter>> = OnceLock::new();
    LIMITER.get_or_init(|| Mutex::new(WolRateLimiter::default()))
}

pub fn router() -> Router<()> {
    Router::new()
        .route("/api/hosts", get(list_hosts).post(create_host))
        .route("/api/hosts/discover", get(discover_hosts))
        .route(
            "/api/hosts/reachability",
            post(probe_hosts_reachability_handler).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/hosts/parse-pairing-uri",
            post(parse_pairing_uri_handler).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/hosts/ssh/probe",
            post(probe_ssh_host_key_handler).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/hosts/{id}",
            get(get_host).put(update_host).delete(delete_host),
        )
        .route("/api/hosts/{id}/test", post(test_host))
        .route(
            "/api/hosts/{id}/wake",
            post(wake_host).layer(DefaultBodyLimit::max(1024)),
        )
        .route(
            "/api/hosts/{id}/regions",
            get(list_regions).put(save_region),
        )
        .route(
            "/api/hosts/{id}/regions/{name}",
            axum::routing::delete(delete_region),
        )
        .route(
            "/api/key-deck",
            get(get_global_key_deck)
                .put(update_global_key_deck)
                .layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route(
            "/api/hosts/{id}/guardrails",
            get(get_guardrails).put(update_guardrails),
        )
        .route(
            "/api/hosts/{id}/key-deck",
            get(get_host_key_deck)
                .put(update_host_key_deck)
                .layer(DefaultBodyLimit::max(64 * 1024)),
        )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SshTunnelBody {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    jump_host: String,
    jump_port: Option<u16>,
    #[serde(default)]
    username: String,
    #[serde(default)]
    auth_method: SshAuthMethod,
    private_key_path: Option<String>,
    private_key_pem: Option<String>,
    key_passphrase: Option<String>,
    password: Option<String>,
    pinned_host_key_sha256: Option<String>,
    use_known_hosts: Option<bool>,
}

impl std::fmt::Debug for SshTunnelBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshTunnelBody")
            .field("enabled", &self.enabled)
            .field("jump_host", &self.jump_host)
            .field("jump_port", &self.jump_port)
            .field("username", &self.username)
            .field("auth_method", &self.auth_method)
            .field("private_key_path", &self.private_key_path)
            .field(
                "private_key_pem",
                &self.private_key_pem.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "key_passphrase",
                &self.key_passphrase.as_ref().map(|_| "[REDACTED]"),
            )
            .field("password", &self.password.as_ref().map(|_| "[REDACTED]"))
            .field("pinned_host_key_sha256", &self.pinned_host_key_sha256)
            .field("use_known_hosts", &self.use_known_hosts)
            .finish()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostBody {
    id: Option<String>,
    name: Option<String>,
    description: Option<String>,
    protocol: Option<HostProtocol>,
    hostname: Option<String>,
    port: Option<u16>,
    username: Option<String>,
    password: Option<String>,
    domain: Option<String>,
    security: Option<RdpSecurity>,
    ignore_cert: Option<bool>,
    /// Optional 64-hex SHA-256 TLS certificate pin. On `PUT /api/hosts/{id}`: omitted/`null`
    /// preserves the existing pin, `""` clears it, and a valid 64-hex string replaces it.
    pinned_cert_sha256: Option<String>,
    /// Optional MAC address (`AA:BB:CC:DD:EE:FF`) for Wake-on-LAN (`""` clears on update).
    mac_address: Option<String>,
    /// Optional IPv4 broadcast override for Wake-on-LAN (`""` clears on update).
    wol_broadcast: Option<String>,
    ssh_tunnel: Option<SshTunnelBody>,
    transport_mode: Option<NativeTransportMode>,
    rdp_monitor_layout: Option<RdpMonitorLayoutPreset>,
    rdp_drive_redirection: Option<bool>,
    rdp_shared_dir: Option<String>,
    rdp_drive_read_only: Option<bool>,
    width: Option<u32>,
    height: Option<u32>,
    dpi: Option<u32>,
    resize_method: Option<ResizeMethod>,
    monitor_preset: Option<MonitorPreset>,
    enable_wallpaper: Option<bool>,
    enable_font_smoothing: Option<bool>,
    enable_desktop_composition: Option<bool>,
    enable_audio: Option<bool>,
    color_depth: Option<u8>,
    tags: Option<Vec<String>>,
}

impl HostBody {
    fn into_input(
        self,
        id_override: Option<String>,
        existing_protocol: Option<HostProtocol>,
    ) -> Result<UpsertHostInput, String> {
        let name = self
            .name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Host name is required.".to_string())?;
        let hostname = self
            .hostname
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Hostname is required.".to_string())?;

        let pinned_cert_sha256 = match self.pinned_cert_sha256 {
            None => None,
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    Some(String::new())
                } else {
                    Some(normalize_cert_fingerprint_hex(trimmed).ok_or_else(|| {
                        "Invalid pinnedCertSha256 (expected 64 hex characters).".to_string()
                    })?)
                }
            }
        };
        let is_sandbox = self.protocol.or(existing_protocol) == Some(HostProtocol::Sandbox);
        let mac_address = match self.mac_address {
            None => None,
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    Some(String::new())
                } else if is_sandbox {
                    return Err("Built-in Sandbox hosts cannot store a Wake-on-LAN MAC address.".to_string());
                } else {
                    Some(parse_and_normalize_mac(trimmed)?.1)
                }
            }
        };
        let wol_broadcast = match self.wol_broadcast {
            None => None,
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    Some(String::new())
                } else if is_sandbox {
                    return Err("Built-in Sandbox hosts cannot store a Wake-on-LAN broadcast override.".to_string());
                } else {
                    Some(validate_wol_broadcast(trimmed)?.to_string())
                }
            }
        };

        let ssh_tunnel = match self.ssh_tunnel {
            None => None,
            Some(ssh) => {
                if is_sandbox {
                    return Err(
                        "Built-in Sandbox hosts cannot configure an SSH jump host.".to_string()
                    );
                }
                let jump_host = ssh.jump_host.trim().to_string();
                let username = ssh.username.trim().to_string();
                let jump_port = ssh.jump_port.filter(|&p| p > 0).unwrap_or(22);
                if ssh.enabled {
                    if jump_host.is_empty()
                        || jump_host.chars().any(|c| c.is_whitespace() || c.is_control())
                    {
                        return Err(
                            "SSH jump host address is required when SSH tunnel is enabled."
                                .to_string(),
                        );
                    }
                    if username.is_empty() || username.chars().any(char::is_control) {
                        return Err(
                            "SSH username is required when SSH tunnel is enabled.".to_string()
                        );
                    }
                }
                if let Some(ref pem) = ssh.private_key_pem
                    && pem.len() > MAX_SSH_PRIVATE_KEY_BYTES as usize
                {
                    return Err(format!(
                        "SSH privateKeyPem exceeds maximum supported size ({} bytes).",
                        MAX_SSH_PRIVATE_KEY_BYTES
                    ));
                }
                let pinned_host_key_sha256 = match ssh.pinned_host_key_sha256 {
                    None => None,
                    Some(raw) => {
                        let t = raw.trim();
                        if t.is_empty() {
                            None
                        } else {
                            Some(parse_and_normalize_ssh_host_key_pin(t)?.1)
                        }
                    }
                };
                Some(SshTunnelConfig {
                    enabled: ssh.enabled,
                    jump_host,
                    jump_port,
                    username,
                    auth_method: ssh.auth_method,
                    private_key_path: ssh
                        .private_key_path
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                    private_key_pem: ssh.private_key_pem,
                    key_passphrase: ssh.key_passphrase,
                    password: ssh.password,
                    pinned_host_key_sha256,
                    use_known_hosts: ssh.use_known_hosts.unwrap_or(true),
                })
            }
        };

        let rdp_shared_dir = match self.rdp_shared_dir {
            None => None,
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    Some(String::new())
                } else if is_sandbox {
                    return Err("Built-in Sandbox hosts cannot configure an RDP shared folder.".to_string());
                } else {
                    Some(sanitize_optional_rdp_shared_dir(trimmed).ok_or_else(|| {
                        "Invalid rdpSharedDir (must be an absolute local non-root folder path without traversal or UNC prefix)."
                            .to_string()
                    })?)
                }
            }
        };

        Ok(UpsertHostInput {
            id: id_override.or(self.id),
            name,
            description: self.description,
            protocol: self.protocol,
            hostname,
            port: self.port,
            username: self.username,
            password: self.password,
            domain: self.domain,
            security: self.security,
            ignore_cert: self.ignore_cert,
            pinned_cert_sha256,
            mac_address,
            wol_broadcast,
            ssh_tunnel,
            transport_mode: self.transport_mode,
            rdp_monitor_layout: self.rdp_monitor_layout,
            rdp_drive_redirection: self.rdp_drive_redirection,
            rdp_shared_dir,
            rdp_drive_read_only: self.rdp_drive_read_only,
            width: self.width,
            height: self.height,
            dpi: self.dpi,
            resize_method: self.resize_method,
            monitor_preset: self.monitor_preset,
            enable_wallpaper: self.enable_wallpaper,
            enable_font_smoothing: self.enable_font_smoothing,
            enable_desktop_composition: self.enable_desktop_composition,
            enable_audio: self.enable_audio,
            color_depth: self.color_depth,
            tags: self.tags,
        })
    }
}

async fn list_hosts() -> impl IntoResponse {
    Json(json!({ "hosts": CONFIG_STORE.list_public_hosts() }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiscoverHostsQuery {
    timeout_ms: Option<u64>,
}

async fn discover_hosts(Query(q): Query<DiscoverHostsQuery>) -> impl IntoResponse {
    let timeout_ms = q.timeout_ms.unwrap_or(1500).clamp(300, 4000);
    let timeout = Duration::from_millis(timeout_ms);
    let Ok(Ok(_permit)) =
        tokio::time::timeout(timeout, discover_semaphore().clone().acquire_owned()).await
    else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "Host discovery scan already in progress; try again shortly." })),
        );
    };
    let hosts = discover_nearby_hosts(timeout).await;
    (StatusCode::OK, Json(json!({ "hosts": hosts })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ParsePairingUriBody {
    uri: String,
}

async fn parse_pairing_uri_handler(Json(body): Json<ParsePairingUriBody>) -> impl IntoResponse {
    match parse_pairing_uri(&body.uri) {
        Ok(pairing) => (StatusCode::OK, Json(json!({ "pairing": pairing }))),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProbeSshHostKeyBody {
    jump_host: String,
    jump_port: Option<u16>,
}

async fn probe_ssh_host_key_handler(Json(body): Json<ProbeSshHostKeyBody>) -> impl IntoResponse {
    let Ok(_permit) = ssh_probe_semaphore().clone().try_acquire_owned() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "Too many concurrent SSH host key probes; try again shortly." })),
        );
    };
    let port = body.jump_port.filter(|&p| p > 0).unwrap_or(22);
    match probe_ssh_host_key(&body.jump_host, port, Duration::from_secs(5)).await {
        Ok(probe) => (StatusCode::OK, Json(json!({ "probe": probe }))),
        Err(err) => (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))),
    }
}

async fn get_host(Path(id): Path<String>) -> impl IntoResponse {
    match CONFIG_STORE.get_host(&id) {
        Some(h) => (StatusCode::OK, Json(json!({ "host": ConfigStore::to_public_host(&h) }))),
        None => (StatusCode::NOT_FOUND, Json(json!({ "error": format!("Host not found: {id}") }))),
    }
}

async fn create_host(Json(body): Json<HostBody>) -> impl IntoResponse {
    match body.into_input(None, None) {
        Ok(mut input) => {
            if let Some(ref id) = input.id {
                let trimmed = id.trim();
                if trimmed.is_empty() {
                    input.id = None;
                } else if !crate::store::config::is_valid_host_id(trimmed) {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({
                            "error": "Invalid host id: must be 1-64 alphanumeric, '-' or '_' characters (no dots or path separators)."
                        })),
                    );
                } else if CONFIG_STORE.get_host(trimmed).is_some() {
                    return (
                        StatusCode::CONFLICT,
                        Json(json!({ "error": format!("Host already exists with id: {trimmed}") })),
                    );
                } else {
                    input.id = Some(trimmed.to_string());
                }
            }
            if input.password.as_deref() == Some("__UNCHANGED__") {
                input.password = None;
            }
            let saved = CONFIG_STORE.upsert_host(input);
            (
                StatusCode::CREATED,
                Json(json!({ "host": ConfigStore::to_public_host(&saved) })),
            )
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn update_host(Path(id): Path<String>, Json(body): Json<HostBody>) -> impl IntoResponse {
    let Some(existing) = CONFIG_STORE.get_host(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Host not found: {id}") })),
        );
    };
    match body.into_input(Some(id), Some(existing.protocol)) {
        Ok(input) => {
            let saved = CONFIG_STORE.upsert_host(input);
            (
                StatusCode::OK,
                Json(json!({ "host": ConfigStore::to_public_host(&saved) })),
            )
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn delete_host(Path(id): Path<String>) -> impl IntoResponse {
    if CONFIG_STORE.delete_host(&id) {
        (StatusCode::OK, Json(json!({ "ok": true })))
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Host not found: {id}") })),
        )
    }
}

async fn test_host(Path(id): Path<String>) -> impl IntoResponse {
    let Some(host) = CONFIG_STORE.get_host(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Host not found: {id}") })),
        );
    };

    if host.protocol == HostProtocol::Sandbox {
        return (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "protocol": "sandbox",
                "transport": "direct",
                "target": { "reachable": true, "host": host.hostname, "port": host.port },
            })),
        );
    }

    let via_ssh = host.ssh_tunnel.as_ref().is_some_and(|s| s.enabled);
    let timeout = if via_ssh {
        Duration::from_secs(8)
    } else {
        Duration::from_millis(2500)
    };
    let (reachable, latency_ms, err) = probe_host_transport(&host, timeout).await;
    let mut payload = json!({
        "ok": reachable,
        "transport": if via_ssh { "ssh-tunnel" } else { "direct" },
        "target": {
            "reachable": reachable,
            "host": host.hostname,
            "port": host.port,
            "latencyMs": latency_ms,
            "error": err,
        }
    });
    if let Some(via) = crate::desktop::ssh_tunnel::format_ssh_jump_via(&host)
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("sshJumpVia".into(), json!(via));
    }
    (StatusCode::OK, Json(payload))
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WakeHostBody {
    #[serde(default)]
    broadcast_ip: Option<String>,
}

async fn wake_host(
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Result<Json<WakeHostBody>, JsonRejection>,
) -> Response {
    let parsed_body: WakeHostBody = match super::parse_optional_json_body(
        &headers,
        body,
        "Invalid Wake-on-LAN request body",
    ) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let Some(host) = CONFIG_STORE.get_host(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Host not found: {id}") })),
        )
            .into_response();
    };
    if host.protocol == HostProtocol::Sandbox {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Built-in Sandbox does not use Wake-on-LAN." })),
        )
            .into_response();
    }
    let Some(mac) = host.mac_address.clone().filter(|s| !s.trim().is_empty()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": format!("Host '{}' does not have a Wake-on-LAN MAC address configured.", host.name)
            })),
        )
            .into_response();
    };
    if let Err(err) = parse_and_normalize_mac(&mac) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response();
    }
    let req_broadcast = parsed_body
        .broadcast_ip
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let broadcast_override = req_broadcast.or_else(|| {
        host.wol_broadcast
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
    });
    if let Some(ref bcast) = broadcast_override
        && let Err(err) = validate_wol_broadcast(bcast)
    {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response();
    }
    if let Err(msg) = wol_rate_limiter()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .check_and_record(&id)
    {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": msg })),
        )
            .into_response();
    }
    match tokio::task::spawn_blocking(move || {
        send_wol_magic_packet(&mac, broadcast_override.as_deref())
    })
    .await
    .map_err(|e| format!("Wake-on-LAN worker failed: {e}"))
    .and_then(|r| r)
    {
        Ok(report) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "hostId": host.id,
                "hostName": host.name,
                "macAddress": report.mac_address,
                "packetsSent": report.packets_sent,
                "targets": report.targets,
            })),
        )
            .into_response(),
        Err(err) => (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response(),
    }
}

async fn list_regions(Path(id): Path<String>) -> impl IntoResponse {
    match CONFIG_STORE.get_host(&id) {
        Some(h) => (
            StatusCode::OK,
            Json(json!({ "regions": h.saved_regions.unwrap_or_default() })),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Host not found: {id}") })),
        ),
    }
}

async fn save_region(
    Path(id): Path<String>,
    Json(region): Json<SavedRegion>,
) -> impl IntoResponse {
    match CONFIG_STORE.upsert_host_region(&id, region) {
        Ok(regions) => (StatusCode::OK, Json(json!({ "regions": regions }))),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn delete_region(Path((id, name)): Path<(String, String)>) -> impl IntoResponse {
    match CONFIG_STORE.delete_host_region(&id, &name) {
        Ok(regions) => (StatusCode::OK, Json(json!({ "regions": regions }))),
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e }))),
    }
}

async fn get_guardrails(Path(id): Path<String>) -> impl IntoResponse {
    match CONFIG_STORE.get_host(&id) {
        Some(h) => (
            StatusCode::OK,
            Json(json!({ "guardrails": ConfigStore::to_public_host(&h).guardrails })),
        ),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Host not found: {id}") })),
        ),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GuardrailsPatch {
    blocked_hotkeys: Option<Vec<String>>,
    protected_zones: Option<Vec<ProtectedZone>>,
}

async fn update_guardrails(
    Path(id): Path<String>,
    Json(patch): Json<GuardrailsPatch>,
) -> impl IntoResponse {
    match CONFIG_STORE.update_host_guardrails(&id, patch.blocked_hotkeys, patch.protected_zones) {
        Ok(guardrails) => (StatusCode::OK, Json(json!({ "guardrails": guardrails }))),
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e }))),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GlobalKeyDeckUpdateBody {
    #[serde(default)]
    entries: Option<Vec<KeyDeckEntry>>,
    #[serde(default)]
    reset: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostKeyDeckUpdateBody {
    entries: Vec<KeyDeckEntry>,
}

fn key_deck_error_response(err: KeyDeckStoreError) -> Response {
    let status = match err {
        KeyDeckStoreError::VaultLocked(_) => StatusCode::LOCKED,
        KeyDeckStoreError::NotFound(_) => StatusCode::NOT_FOUND,
        KeyDeckStoreError::Invalid(_) => StatusCode::BAD_REQUEST,
    };
    (status, Json(json!({ "error": err.to_string() }))).into_response()
}

async fn get_global_key_deck() -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(json!({ "entries": CONFIG_STORE.get_global_key_deck() })),
    )
}

async fn update_global_key_deck(
    body: Result<Json<GlobalKeyDeckUpdateBody>, JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(parsed) => parsed,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid JSON body: {err}") })),
            )
                .into_response();
        }
    };
    if body.reset {
        return match CONFIG_STORE.reset_global_key_deck() {
            Ok(entries) => (StatusCode::OK, Json(json!({ "entries": entries }))).into_response(),
            Err(err) => key_deck_error_response(err),
        };
    }
    let Some(entries) = body.entries else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Provide 'entries' array or 'reset': true." })),
        )
            .into_response();
    };
    match CONFIG_STORE.set_global_key_deck(entries) {
        Ok(saved) => (StatusCode::OK, Json(json!({ "entries": saved }))).into_response(),
        Err(err) => key_deck_error_response(err),
    }
}

async fn get_host_key_deck(Path(id): Path<String>) -> Response {
    match CONFIG_STORE.get_host_key_deck(&id) {
        Ok(entries) => (StatusCode::OK, Json(json!({ "entries": entries }))).into_response(),
        Err(err) => key_deck_error_response(err),
    }
}

async fn update_host_key_deck(
    Path(id): Path<String>,
    body: Result<Json<HostKeyDeckUpdateBody>, JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(parsed) => parsed,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid JSON body: {err}") })),
            )
                .into_response();
        }
    };
    match CONFIG_STORE.set_host_key_deck(&id, body.entries) {
        Ok(saved) => (StatusCode::OK, Json(json!({ "entries": saved }))).into_response(),
        Err(err) => key_deck_error_response(err),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReachabilityProbeBody {
    #[serde(default)]
    host_ids: Option<Vec<String>>,
}

async fn probe_hosts_reachability_handler(
    headers: HeaderMap,
    body: Result<Json<ReachabilityProbeBody>, JsonRejection>,
) -> Response {
    let req: ReachabilityProbeBody = match super::parse_optional_json_body(
        &headers,
        body,
        "Invalid host reachability request body",
    ) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let Ok(_permit) = reachability_semaphore().clone().try_acquire_owned() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "Host reachability probe already in flight; try again shortly." })),
        )
            .into_response();
    };
    let all_hosts = CONFIG_STORE.get_config().hosts;
    let selected = match req.host_ids {
        Some(ids) if !ids.is_empty() => {
            let mut filtered = Vec::new();
            for id in ids.into_iter().take(MAX_REACHABILITY_HOSTS) {
                if let Some(h) = all_hosts.iter().find(|h| h.id == id)
                    && !filtered.iter().any(|existing: &crate::types::HostConfig| existing.id == h.id)
                {
                    filtered.push(h.clone());
                }
            }
            filtered
        }
        _ => all_hosts.into_iter().take(MAX_REACHABILITY_HOSTS).collect(),
    };
    let results = probe_hosts_reachability(selected).await;
    (StatusCode::OK, Json(json!({ "results": results }))).into_response()
}

// Keep State import alive cleanly if future hooks need it
#[allow(dead_code)]
fn _unused_markers(_: State<()>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_tunnel_body_debug_redacts_secrets_and_rejects_oversized_pem() {
        let secret_pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nDEMO-HOSTBODY-PEM\n-----END OPENSSH PRIVATE KEY-----";
        let secret_passphrase = "demo-hostbody-passphrase";
        let secret_password = "demo-hostbody-password";
        let ssh_body = SshTunnelBody {
            enabled: true,
            jump_host: "198.51.100.10".into(),
            jump_port: Some(22),
            username: "ops".into(),
            auth_method: SshAuthMethod::PrivateKey,
            private_key_path: None,
            private_key_pem: Some(secret_pem.into()),
            key_passphrase: Some(secret_passphrase.into()),
            password: Some(secret_password.into()),
            pinned_host_key_sha256: None,
            use_known_hosts: Some(true),
        };
        let rendered = format!("{ssh_body:?}");
        assert!(!rendered.contains("DEMO-HOSTBODY-PEM"));
        assert!(!rendered.contains(secret_passphrase));
        assert!(!rendered.contains(secret_password));
        assert!(rendered.contains("[REDACTED]"));

        let oversized_pem = "A".repeat(MAX_SSH_PRIVATE_KEY_BYTES as usize + 1);
        let body: HostBody = serde_json::from_value(json!({
            "name": "Oversized PEM Host",
            "protocol": "native",
            "hostname": "192.0.2.40",
            "port": 4685,
            "sshTunnel": {
                "enabled": true,
                "jumpHost": "198.51.100.10",
                "username": "ops",
                "authMethod": "private_key",
                "privateKeyPem": oversized_pem
            }
        }))
        .expect("deserialize HostBody");
        let err = body
            .into_input(None, None)
            .expect_err("oversized privateKeyPem must be rejected");
        assert!(
            err.contains("privateKeyPem"),
            "unexpected error message: {err}"
        );

        let exact_limit_pem = "A".repeat(MAX_SSH_PRIVATE_KEY_BYTES as usize);
        let ok_body: HostBody = serde_json::from_value(json!({
            "name": "Exact Limit PEM Host",
            "protocol": "native",
            "hostname": "192.0.2.40",
            "port": 4685,
            "sshTunnel": {
                "enabled": true,
                "jumpHost": "198.51.100.10",
                "username": "ops",
                "authMethod": "private_key",
                "privateKeyPem": exact_limit_pem
            }
        }))
        .expect("deserialize valid HostBody");
        let input = ok_body
            .into_input(None, None)
            .expect("1 MiB privateKeyPem must be accepted");
        assert_eq!(
            input
                .ssh_tunnel
                .as_ref()
                .and_then(|s| s.private_key_pem.as_deref())
                .map(str::len),
            Some(MAX_SSH_PRIVATE_KEY_BYTES as usize)
        );
    }
}
