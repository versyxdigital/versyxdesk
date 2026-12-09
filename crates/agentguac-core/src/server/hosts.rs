use crate::guac::bridge::probe_guacd;
use crate::guac::direct_vnc::probe_direct_tcp;
use crate::store::config::{CONFIG_STORE, ConfigStore, UpsertHostInput};
use crate::types::{
    HostProtocol, HostTransport, MonitorPreset, ProtectedZone, RdpSecurity, ResizeMethod,
    SavedRegion,
};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

pub fn router() -> Router<()> {
    Router::new()
        .route("/api/hosts", get(list_hosts).post(create_host))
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
    transport: Option<HostTransport>,
    hostname: Option<String>,
    port: Option<u16>,
    username: Option<String>,
    password: Option<String>,
    domain: Option<String>,
    security: Option<RdpSecurity>,
    ignore_cert: Option<bool>,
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
    guacd_host: Option<String>,
    guacd_port: Option<u16>,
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

        Ok(UpsertHostInput {
            id: id_override.or(self.id),
            name,
            description: self.description,
            protocol: self.protocol,
            transport: self.transport,
            hostname,
            port: self.port,
            username: self.username,
            password: self.password,
            domain: self.domain,
            security: self.security,
            ignore_cert: self.ignore_cert,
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
            guacd_host: self.guacd_host,
            guacd_port: self.guacd_port,
            tags: self.tags,
        })
    }
}

async fn list_hosts() -> impl IntoResponse {
    Json(json!({ "hosts": CONFIG_STORE.list_public_hosts() }))
}

async fn get_host(Path(id): Path<String>) -> impl IntoResponse {
    match CONFIG_STORE.get_host(&id) {
        Some(h) => (StatusCode::OK, Json(json!({ "host": ConfigStore::to_public_host(&h) }))),
        None => (StatusCode::NOT_FOUND, Json(json!({ "error": format!("Host not found: {id}") }))),
    }
}

async fn create_host(Json(body): Json<HostBody>) -> impl IntoResponse {
    match body.into_input(None) {
        Ok(input) => {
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

async fn tcp_reachable(host: &str, port: u16) -> Result<(), String> {
    let addr = format!("{host}:{port}");
    match tokio::time::timeout(Duration::from_millis(2500), tokio::net::TcpStream::connect(&addr))
        .await
    {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(format!("Connection timed out ({addr})")),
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
                "guacd": { "reachable": true, "host": "in-process", "port": 0 },
                "target": { "reachable": true, "host": host.hostname, "port": host.port },
            })),
        );
    }

    if host.effective_transport() == HostTransport::Direct {
        let (reachable, latency_ms, err) = probe_direct_tcp(&host.hostname, host.port, 2500).await;
        return (
            StatusCode::OK,
            Json(json!({
                "ok": reachable,
                "transport": "direct",
                "guacd": {
                    "reachable": true,
                    "host": "direct-native",
                    "port": 0,
                    "error": serde_json::Value::Null,
                },
                "target": {
                    "reachable": reachable,
                    "host": host.hostname,
                    "port": host.port,
                    "latencyMs": latency_ms,
                    "error": err,
                }
            })),
        );
    }

    let g_cfg = CONFIG_STORE.get_guacd_config();
    let gh = host.guacd_host.clone().unwrap_or(g_cfg.host);
    let gp = host.guacd_port.unwrap_or(g_cfg.port);
    let guacd_probe = probe_guacd(&gh, gp, 2500).await;
    let target_res = tcp_reachable(&host.hostname, host.port).await;

    (
        StatusCode::OK,
        Json(json!({
            "ok": guacd_probe.reachable && target_res.is_ok(),
            "transport": "guacd",
            "guacd": {
                "reachable": guacd_probe.reachable,
                "host": gh,
                "port": gp,
                "error": guacd_probe.error,
            },
            "target": {
                "reachable": target_res.is_ok(),
                "host": host.hostname,
                "port": host.port,
                "error": target_res.err(),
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
