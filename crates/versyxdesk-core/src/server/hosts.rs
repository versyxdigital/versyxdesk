use crate::desktop::direct_vnc::probe_direct_tcp;
use crate::desktop::discovery::{
    discover_nearby_hosts, normalize_cert_fingerprint_hex, parse_pairing_uri,
};
use crate::store::config::{CONFIG_STORE, ConfigStore, UpsertHostInput};
use crate::types::{
    HostProtocol, MonitorPreset, ProtectedZone, RdpSecurity, ResizeMethod, SavedRegion,
};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Semaphore;

static DISCOVER_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

fn discover_semaphore() -> &'static Arc<Semaphore> {
    DISCOVER_SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(2)))
}

pub fn router() -> Router<()> {
    Router::new()
        .route("/api/hosts", get(list_hosts).post(create_host))
        .route("/api/hosts/discover", get(discover_hosts))
        .route(
            "/api/hosts/parse-pairing-uri",
            post(parse_pairing_uri_handler).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/hosts/{id}",
            get(get_host).put(update_host).delete(delete_host),
        )
        .route("/api/hosts/{id}/test", post(test_host))
        .route(
            "/api/hosts/{id}/regions",
            get(list_regions).put(save_region),
        )
        .route(
            "/api/hosts/{id}/regions/{name}",
            axum::routing::delete(delete_region),
        )
        .route(
            "/api/hosts/{id}/guardrails",
            get(get_guardrails).put(update_guardrails),
        )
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
    fn into_input(self, id_override: Option<String>) -> Result<UpsertHostInput, String> {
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

async fn get_host(Path(id): Path<String>) -> impl IntoResponse {
    match CONFIG_STORE.get_host(&id) {
        Some(h) => (StatusCode::OK, Json(json!({ "host": ConfigStore::to_public_host(&h) }))),
        None => (StatusCode::NOT_FOUND, Json(json!({ "error": format!("Host not found: {id}") }))),
    }
}

async fn create_host(Json(body): Json<HostBody>) -> impl IntoResponse {
    match body.into_input(None) {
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
    if CONFIG_STORE.get_host(&id).is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Host not found: {id}") })),
        );
    }
    match body.into_input(Some(id)) {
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

    let (reachable, latency_ms, err) = probe_direct_tcp(&host.hostname, host.port, 2500).await;
    (
        StatusCode::OK,
        Json(json!({
            "ok": reachable,
            "transport": "direct",
            "target": {
                "reachable": reachable,
                "host": host.hostname,
                "port": host.port,
                "latencyMs": latency_ms,
                "error": err,
            }
        })),
    )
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

// Keep State import alive cleanly if future hooks need it
#[allow(dead_code)]
fn _unused_markers(_: State<()>) {}
