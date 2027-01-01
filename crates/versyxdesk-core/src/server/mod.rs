pub mod companion;
pub mod hosts;
pub mod playbooks;
pub mod providers;
pub mod sessions;

use crate::agent::runner::{
    AGENT_RUNNER, HarnessMcpGrantInfo, StartAgentRunInput, list_all_pending_approvals,
};
use crate::agent::threads::{THREAD_STORE, is_valid_thread_id, thread_to_summary};
use crate::desktop::session_manager::{DesktopSession, SESSION_MANAGER};
use crate::mcp::handle_mcp_json_rpc_with_harness_grant;
use crate::mcp::sse::{MCP_SSE_REGISTRY, MAX_MCP_SSE_SESSIONS, SseAttachError};
use crate::store::backup::{
    BackupExportOptions, BackupImportMode, EncryptedBackupEnvelope, decrypt_and_preview_envelope,
    export_backup_bytes,
};
use crate::store::config::{CONFIG_STORE, is_valid_host_id};
use crate::types::{
    AgentWindowTarget, AutonomyMode, PendingApprovalKind, ProviderId, ScreenRegion,
    SessionStreamEvent,
};
use axum::extract::DefaultBodyLimit;
use axum::extract::rejection::JsonRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::Query;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::sync::broadcast;
use tokio::sync::oneshot;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};

/// Extracts an optional JSON body via Axum's typed `Json<T>` extractor, accepting
/// truly empty request bodies (no body bytes) as `T::default()` while rejecting
/// malformed JSON with `400 Bad Request` and oversized payloads with `413 Payload Too Large`.
pub(crate) fn parse_optional_json_body<T: Default>(
    headers: &HeaderMap,
    body: Result<Json<T>, JsonRejection>,
    invalid_prefix: &str,
) -> Result<T, Response> {
    let header_declares_empty = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|v| v.trim() == "0")
        && headers.get(header::TRANSFER_ENCODING).is_none();
    match body {
        Ok(Json(b)) => Ok(b),
        Err(JsonRejection::MissingJsonContentType(_))
            if headers.get(header::CONTENT_TYPE).is_none() && header_declares_empty =>
        {
            Ok(T::default())
        }
        // Only treat `JsonSyntaxError` as an optional empty body when `serde_json` specifically
        // hit EOF at byte 0 (`line 1 column 0`) — never swallow malformed JSON when `Content-Length`
        // is omitted (HTTP/2, `oneshot`), while cleanly accepting empty chunked bodies.
        Err(JsonRejection::JsonSyntaxError(ref syn_err))
            if syn_err
                .body_text()
                .contains("EOF while parsing a value at line 1 column 0") =>
        {
            Ok(T::default())
        }
        Err(JsonRejection::BytesRejection(rej)) => Err(rej.into_response()),
        Err(err) => Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("{invalid_prefix}: {err}") })),
        )
            .into_response()),
    }
}

pub fn build_router(web_dist: Option<&Path>) -> Router {
    let mut app = Router::new()
        .route("/api/health", get(health_handler))
        .route("/api/config", get(get_config_handler))
        .route(
            "/api/config/ui",
            put(update_ui_preferences_handler).layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route("/api/vault/status", get(vault_status_handler))
        .route("/api/backup/export", post(backup_export_handler))
        .route(
            "/api/backup/preview",
            post(backup_preview_handler).layer(DefaultBodyLimit::max(24 * 1024 * 1024)),
        )
        .route(
            "/api/backup/import",
            post(backup_import_handler).layer(DefaultBodyLimit::max(24 * 1024 * 1024)),
        )
        .merge(hosts::router())
        .merge(playbooks::router())
        .merge(providers::router())
        .merge(sessions::router())
        .route(
            "/api/agent/run",
            get(get_agent_run)
                .post(start_agent_run)
                .layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route("/api/agent/runs", get(list_agent_runs))
        .route(
            "/api/agent/stop",
            post(stop_agent_run).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/agent/approve",
            post(approve_agent_step).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/threads",
            get(list_threads_handler)
                .post(create_thread_handler)
                .layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route(
            "/api/threads/{id}",
            get(get_thread_handler)
                .patch(patch_thread_handler)
                .delete(delete_thread_handler)
                .layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route(
            "/api/threads/{id}/branch",
            post(branch_thread_handler).layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route("/api/approvals", get(list_approvals_handler))
        .route(
            "/api/approvals/resolve",
            post(resolve_approval_handler).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/mcp",
            get(mcp_get_handler)
                .post(mcp_post_handler)
                .delete(mcp_delete_handler),
        )
        .route(
            "/mcp/agent",
            get(mcp_agent_header_get_handler)
                .post(mcp_agent_header_post_handler)
                .delete(mcp_agent_header_delete_handler),
        )
        .route(
            "/mcp/agent/{grant_token}",
            get(mcp_agent_get_handler)
                .post(mcp_agent_post_handler)
                .delete(mcp_agent_delete_handler),
        )
        .route("/ws/stream", get(ws_stream_handler))
        .route("/ws/events", get(ws_events_handler));

    if let Some(dist) = web_dist {
        let index_file = dist.join("index.html");
        if dist.is_dir() && index_file.is_file() {
            let service = ServeDir::new(dist).fallback(ServeFile::new(index_file));
            app = app
                .fallback_service(service)
                .layer(axum::middleware::from_fn(nocache_pwa_middleware));
        }
    }

    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin: &HeaderValue, _req| {
            is_allowed_browser_origin(origin)
        }))
        .allow_methods(Any)
        .allow_headers(Any)
        .expose_headers([
            header::CONTENT_DISPOSITION,
            header::HeaderName::from_static("x-dvr-frame-count"),
            header::HeaderName::from_static("x-dvr-dimensions"),
            header::HeaderName::from_static("mcp-session-id"),
        ]);

    app.layer(axum::middleware::from_fn(security_guard_middleware))
        .layer(cors)
}

fn is_loopback_host_header(raw_host: &str) -> bool {
    let h = raw_host.trim().to_ascii_lowercase();
    if h.is_empty() {
        return false;
    }
    let host_only = if h.starts_with('[') {
        h.split(']').next().map(|s| format!("{s}]")).unwrap_or(h.clone())
    } else {
        h.split(':').next().unwrap_or("").to_string()
    };
    if matches!(host_only.as_str(), "localhost" | "127.0.0.1" | "[::1]") {
        return true;
    }
    if let Ok(extra) = std::env::var("VERSYXDESK_ALLOWED_HOSTS") {
        for allowed in extra.split(',').map(|s| s.trim().to_ascii_lowercase()) {
            if !allowed.is_empty() && (host_only == allowed || h == allowed) {
                return true;
            }
        }
    }
    false
}

fn is_allowed_browser_origin(origin: &HeaderValue) -> bool {
    let Ok(s) = origin.to_str() else {
        return false;
    };
    let Ok(url) = url::Url::parse(s) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    if matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
        return true;
    }
    if let Ok(extra) = std::env::var("VERSYXDESK_ALLOWED_HOSTS") {
        let lower = host.to_ascii_lowercase();
        for allowed in extra.split(',').map(|a| a.trim().to_ascii_lowercase()) {
            if !allowed.is_empty() && lower == allowed {
                return true;
            }
        }
    }
    false
}

/// Guards HTTP, MCP, and WebSocket endpoints against DNS rebinding, cross-site WebSocket
/// hijacking (CSWSH), cross-site simple-POST CSRF, and optional bearer-token enforcement.
async fn security_guard_middleware(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    // 1. DNS Rebinding protection: verify Host header is loopback or explicitly allowlisted.
    if let Some(host_val) = req.headers().get(header::HOST) {
        let ok = host_val
            .to_str()
            .map(is_loopback_host_header)
            .unwrap_or(false);
        if !ok {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "Forbidden Host header (DNS rebinding protection)." })),
            )
                .into_response();
        }
    }

    // 2. Cross-site Origin check for state-changing HTTP methods, WebSocket upgrades & MCP SSE streams.
    let path = req.uri().path();
    let is_ws = path.starts_with("/ws/");
    let is_mcp_sse = (path == "/mcp" || path.starts_with("/mcp/")) && accepts_sse(req.headers());
    let is_mutating = matches!(
        *req.method(),
        axum::http::Method::POST
            | axum::http::Method::PUT
            | axum::http::Method::DELETE
            | axum::http::Method::PATCH
    );
    if (is_ws || is_mutating || is_mcp_sse)
        && let Some(origin) = req.headers().get(header::ORIGIN)
        && !is_allowed_browser_origin(origin)
    {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Cross-origin request blocked by VersyxDesk security policy." })),
        )
            .into_response();
    }

    // 3. Optional bearer token auth when VERSYXDESK_API_TOKEN is configured (recommended for non-loopback).
    if let Ok(expected_token) = std::env::var("VERSYXDESK_API_TOKEN")
        && !expected_token.is_empty()
    {
        let needs_auth = path.starts_with("/api/")
            || path == "/mcp"
            || path.starts_with("/mcp/")
            || path.starts_with("/ws/");
        if needs_auth && path != "/api/health" {
            let provided = req
                .headers()
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.strip_prefix("Bearer ").or_else(|| s.strip_prefix("bearer ")))
                .map(str::to_string)
                .or_else(|| {
                    req.uri().query().and_then(|q| {
                        url::form_urlencoded::parse(q.as_bytes())
                            .find(|(k, _)| k == "token")
                            .map(|(_, v)| v.into_owned())
                    })
                });
            let valid = provided
                .as_deref()
                .map(|p| {
                    p.len() == expected_token.len()
                        && bool::from(p.as_bytes().ct_eq(expected_token.as_bytes()))
                })
                .unwrap_or(false);
            if !valid {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({ "error": "Missing or invalid API bearer token." })),
                )
                    .into_response();
            }
        }
    }

    // 4. Fail-closed Vault Lock gate: while the user's client vault is locked, only `/api/health`
    //    (which discloses zero secrets/hosts) remains reachable; all other `/api/*`, `/mcp`, and
    //    `/ws/*` routes return `423 Locked`.
    if let Some(resp) = vault_lock_gate_response(req.uri().path(), CONFIG_STORE.is_vault_locked()) {
        return resp;
    }

    next.run(req).await
}

pub(crate) fn vault_lock_gate_response(path: &str, locked: bool) -> Option<Response> {
    if !locked {
        return None;
    }
    let protected = path.starts_with("/api/")
        || path == "/mcp"
        || path.starts_with("/mcp/")
        || path.starts_with("/ws/");
    if protected && path != "/api/health" {
        Some(
            (
                StatusCode::LOCKED,
                Json(json!({
                    "error": "VersyxDesk vault is locked. Unlock in the desktop app to continue.",
                    "vaultLocked": true,
                })),
            )
                .into_response(),
        )
    } else {
        None
    }
}

async fn nocache_pwa_middleware(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let p = req.uri().path().to_string();
    let mut resp = next.run(req).await;
    if p == "/"
        || p == "/index.html"
        || p == "/sw.js"
        || p == "/manifest.webmanifest"
    {
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    resp
}

async fn health_handler() -> impl IntoResponse {
    let vault_locked = CONFIG_STORE.is_vault_locked();
    let active_sessions = SESSION_MANAGER.session_count();
    let active_agent_run = if vault_locked {
        None
    } else {
        AGENT_RUNNER.get_active_run().map(|run| {
            json!({
                "runId": run.run_id,
                "sessionId": run.session_id,
                "status": run.status,
                "stepCount": run.steps.len(),
                "goal": run.goal,
            })
        })
    };
    let active_agent_runs: Vec<Value> = if vault_locked {
        Vec::new()
    } else {
        AGENT_RUNNER
            .list_active_runs()
            .into_iter()
            .map(|run| {
                json!({
                    "runId": run.run_id,
                    "sessionId": run.session_id,
                    "status": run.status,
                    "stepCount": run.steps.len(),
                    "goal": run.goal,
                })
            })
            .collect()
    };
    let pending_approvals_count = if vault_locked {
        0
    } else {
        list_all_pending_approvals().len()
    };
    Json(json!({
        "ok": true,
        "engine": "rust",
        "transport": "direct",
        "version": crate::core_version(),
        "vaultLocked": vault_locked,
        "activeSessions": active_sessions,
        "activeAgentRun": active_agent_run,
        "activeAgentRuns": active_agent_runs,
        "pendingApprovals": pending_approvals_count,
    }))
}

async fn vault_status_handler() -> impl IntoResponse {
    Json(CONFIG_STORE.get_vault_status())
}

async fn get_config_handler() -> Response {
    if let Some(resp) = vault_lock_gate_response("/api/config", CONFIG_STORE.is_vault_locked()) {
        return resp;
    }
    match tokio::task::spawn_blocking(|| {
        if CONFIG_STORE.is_vault_locked() {
            return Err(StatusCode::LOCKED);
        }
        Ok(CONFIG_STORE.get_sanitized_config())
    })
    .await
    {
        Ok(Ok(cfg)) => Json(cfg).into_response(),
        Ok(Err(StatusCode::LOCKED)) => vault_lock_gate_response("/api/config", true)
            .unwrap_or_else(|| StatusCode::LOCKED.into_response()),
        Ok(Err(code)) => code.into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Config worker failed: {err}") })),
        )
            .into_response(),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateUiPreferencesRequest {
    #[serde(default)]
    language: Option<crate::i18n::LanguagePreference>,
}

async fn update_ui_preferences_handler(
    body: Result<Json<UpdateUiPreferencesRequest>, JsonRejection>,
) -> Response {
    if let Some(resp) = vault_lock_gate_response("/api/config/ui", CONFIG_STORE.is_vault_locked()) {
        return resp;
    }
    let req = match body {
        Ok(Json(b)) => b,
        Err(JsonRejection::BytesRejection(rej)) => return rej.into_response(),
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid UI preferences payload: {err}") })),
            )
                .into_response();
        }
    };
    let validated_lang = match req.language {
        Some(lang) => match lang.validate_for_write(crate::i18n::is_pseudo_locale_allowed()) {
            Ok(valid) => Some(valid),
            Err(msg) => {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
            }
        },
        None => None,
    };
    match tokio::task::spawn_blocking(move || {
        if CONFIG_STORE.is_vault_locked() {
            return Err(StatusCode::LOCKED);
        }
        let ui = match validated_lang {
            Some(lang) => CONFIG_STORE.set_language(lang),
            None => CONFIG_STORE.get_ui_preferences(),
        };
        let config = CONFIG_STORE.get_sanitized_config();
        Ok((ui, config))
    })
    .await
    {
        Ok(Ok((ui, config))) => (
            StatusCode::OK,
            Json(json!({ "ui": ui, "config": config })),
        )
            .into_response(),
        Ok(Err(StatusCode::LOCKED)) => vault_lock_gate_response("/api/config/ui", true)
            .unwrap_or_else(|| StatusCode::LOCKED.into_response()),
        Ok(Err(code)) => code.into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Config worker failed: {err}") })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupExportRequest {
    passphrase: String,
    #[serde(default)]
    options: BackupExportOptions,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupPreviewRequest {
    passphrase: String,
    backup: EncryptedBackupEnvelope,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupImportRequest {
    passphrase: String,
    backup: EncryptedBackupEnvelope,
    #[serde(default)]
    mode: BackupImportMode,
}

async fn backup_export_handler(Json(req): Json<BackupExportRequest>) -> Response {
    let passphrase = zeroize::Zeroizing::new(req.passphrase);
    let options = req.options;
    let res = tokio::task::spawn_blocking(move || {
        export_backup_bytes(&CONFIG_STORE, &options, passphrase.as_str())
    })
    .await
    .map_err(|e| format!("Backup export worker failed: {e}"))
    .and_then(|r| r);

    match res {
        Ok(bytes) => {
            let stamp = chrono::Utc::now().format("%Y%m%d");
            let disp = format!("attachment; filename=\"versyxdesk-backup-{stamp}.vxdbackup\"");
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "application/json; charset=utf-8".to_string()),
                    (header::CONTENT_DISPOSITION, disp),
                ],
                bytes,
            )
                .into_response()
        }
        Err(err) => (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response(),
    }
}

async fn backup_preview_handler(Json(req): Json<BackupPreviewRequest>) -> Response {
    let passphrase = zeroize::Zeroizing::new(req.passphrase);
    let envelope = req.backup;
    let res = tokio::task::spawn_blocking(move || {
        decrypt_and_preview_envelope(&CONFIG_STORE, &envelope, passphrase.as_str())
            .map(|dec| dec.summary)
    })
    .await
    .map_err(|e| format!("Backup preview worker failed: {e}"))
    .and_then(|r| r);

    match res {
        Ok(summary) => (StatusCode::OK, Json(summary)).into_response(),
        Err(err) => (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response(),
    }
}

async fn backup_import_handler(Json(req): Json<BackupImportRequest>) -> Response {
    let passphrase = zeroize::Zeroizing::new(req.passphrase);
    let envelope = req.backup;
    let mode = req.mode;
    let res = tokio::task::spawn_blocking(move || {
        let dec = decrypt_and_preview_envelope(&CONFIG_STORE, &envelope, passphrase.as_str())?;
        CONFIG_STORE.apply_backup(dec.payload, mode)
    })
    .await
    .map_err(|e| format!("Backup restore worker failed: {e}"))
    .and_then(|r| r);

    match res {
        Ok(result) => (StatusCode::OK, Json(result)).into_response(),
        Err(err) => (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response(),
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct AgentRunQuery {
    session_id: Option<String>,
}

async fn get_agent_run(Query(q): Query<AgentRunQuery>) -> impl IntoResponse {
    let sid = q
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let active_run = match sid {
        Some(s) => AGENT_RUNNER.get_active_run_for_session(s),
        None => AGENT_RUNNER.get_active_run(),
    };
    let active_runs = AGENT_RUNNER.list_active_runs();
    let history: Vec<_> = match sid {
        Some(s) => AGENT_RUNNER
            .get_run_history()
            .into_iter()
            .filter(|r| r.session_id == s)
            .collect(),
        None => AGENT_RUNNER.get_run_history(),
    };
    Json(json!({
        "activeRun": active_run,
        "activeRuns": active_runs,
        "history": history,
    }))
}

async fn list_agent_runs(Query(q): Query<AgentRunQuery>) -> impl IntoResponse {
    let sid = q
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let max_per_session = CONFIG_STORE
        .get_config()
        .agent
        .max_agents_per_session
        .clamp(1, crate::desktop::coop::MAX_AGENTS_PER_SESSION_HARD_CAP);
    let (active_runs, lease) = match sid {
        Some(s) => (
            AGENT_RUNNER.list_active_runs_for_session(s),
            SESSION_MANAGER.get_session(s).map(|sess| sess.coop().snapshot()),
        ),
        None => (AGENT_RUNNER.list_active_runs(), None),
    };
    Json(json!({
        "sessionId": sid,
        "activeRuns": active_runs,
        "maxAgentsPerSession": max_per_session,
        "lease": lease,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartRunBody {
    session_id: Option<String>,
    goal: String,
    provider: Option<ProviderId>,
    autonomy_mode: Option<AutonomyMode>,
    max_steps: Option<u32>,
    grid_overlay: Option<bool>,
    agent_label: Option<String>,
    agent_color: Option<String>,
    workspace_region: Option<ScreenRegion>,
    workspace_region_name: Option<String>,
    target_window: Option<AgentWindowTarget>,
    thread_id: Option<String>,
    reply_to_message_id: Option<String>,
    target_agent_label: Option<String>,
}

async fn start_agent_run(Json(body): Json<StartRunBody>) -> impl IntoResponse {
    let session_id = match body.session_id {
        Some(id) if !id.trim().is_empty() => id,
        _ => match SESSION_MANAGER.get_active_session() {
            Some(s) => s.id.clone(),
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "No active session available." })),
                );
            }
        },
    };

    match AGENT_RUNNER.start_run(StartAgentRunInput {
        session_id,
        goal: body.goal,
        display_goal: None,
        provider: body.provider,
        autonomy_mode: body.autonomy_mode,
        max_steps: body.max_steps,
        grid_overlay: body.grid_overlay,
        parent_run_id: None,
        agent_label: body.agent_label,
        agent_color: body.agent_color,
        workspace_region: body.workspace_region,
        workspace_region_name: body.workspace_region_name,
        target_window: body.target_window,
        thread_id: body.thread_id,
        reply_to_message_id: body.reply_to_message_id,
        target_agent_label: body.target_agent_label,
        skip_thread: false,
    }) {
        Ok(run) => (StatusCode::ACCEPTED, Json(json!({ "run": run }))),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ListThreadsQuery {
    host_id: Option<String>,
    #[serde(default)]
    include_messages: bool,
    #[serde(default)]
    include_archived: bool,
}

async fn list_threads_handler(Query(q): Query<ListThreadsQuery>) -> impl IntoResponse {
    let host_filter = q
        .host_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(String::from);
    if let Some(ref hid) = host_filter
        && !is_valid_host_id(hid)
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid hostId." })),
        );
    }
    let include_archived = q.include_archived;
    let list = tokio::task::spawn_blocking(move || match host_filter {
        Some(hid) => THREAD_STORE.list_threads_for_host_filtered(&hid, include_archived),
        None => THREAD_STORE.list_all_threads_filtered(include_archived),
    })
    .await
    .unwrap_or_default();
    if q.include_messages {
        (StatusCode::OK, Json(json!({ "threads": list })))
    } else {
        let summaries: Vec<_> = list.iter().map(thread_to_summary).collect();
        (StatusCode::OK, Json(json!({ "threads": summaries })))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateThreadBody {
    host_id: String,
    title: Option<String>,
}

async fn create_thread_handler(Json(body): Json<CreateThreadBody>) -> impl IntoResponse {
    let res = tokio::task::spawn_blocking(move || {
        THREAD_STORE.create_thread(&body.host_id, body.title.as_deref())
    })
    .await
    .unwrap_or_else(|e| Err(format!("Failed creating thread: {e}")));
    match res {
        Ok(thread) => (StatusCode::CREATED, Json(json!({ "thread": thread }))),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn get_thread_handler(axum::extract::Path(id): axum::extract::Path<String>) -> impl IntoResponse {
    if !is_valid_thread_id(&id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid thread ID." })),
        );
    }
    let found = tokio::task::spawn_blocking(move || THREAD_STORE.get_thread(&id))
        .await
        .ok()
        .flatten();
    match found {
        Some(thread) => (StatusCode::OK, Json(json!({ "thread": thread }))),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Thread not found." })),
        ),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PatchThreadBody {
    title: Option<String>,
    archived: Option<bool>,
}

async fn patch_thread_handler(
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<PatchThreadBody>,
) -> impl IntoResponse {
    if !is_valid_thread_id(&id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid thread ID." })),
        );
    }
    if body.title.is_none() && body.archived.is_none() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Provide at least one field to update (title or archived)." })),
        );
    }
    let res = tokio::task::spawn_blocking(move || {
        THREAD_STORE.update_thread(&id, body.title.as_deref(), body.archived)
    })
    .await
    .unwrap_or_else(|e| Err(format!("Failed updating thread: {e}")));
    match res {
        Ok(thread) => (StatusCode::OK, Json(json!({ "thread": thread }))),
        Err(e) if e.starts_with("Thread not found:") => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": e })))
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn delete_thread_handler(
    axum::extract::Path(id): axum::extract::Path<String>,
) -> impl IntoResponse {
    if !is_valid_thread_id(&id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid thread ID." })),
        );
    }
    let deleted = tokio::task::spawn_blocking(move || THREAD_STORE.delete_thread(&id))
        .await
        .unwrap_or(false);
    if deleted {
        (StatusCode::OK, Json(json!({ "ok": true })))
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Thread not found." })),
        )
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BranchThreadBody {
    message_id: String,
    title: Option<String>,
}

async fn branch_thread_handler(
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<BranchThreadBody>,
) -> impl IntoResponse {
    if !is_valid_thread_id(&id) || !is_valid_thread_id(&body.message_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid thread or message ID." })),
        );
    }
    let res = tokio::task::spawn_blocking(move || {
        THREAD_STORE.branch_thread(&id, &body.message_id, body.title.as_deref())
    })
    .await
    .unwrap_or_else(|e| Err(format!("Failed branching thread: {e}")));
    match res {
        Ok(thread) => (StatusCode::CREATED, Json(json!({ "thread": thread }))),
        Err(e) if e.contains("not found") => (StatusCode::NOT_FOUND, Json(json!({ "error": e }))),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct StopRunBody {
    session_id: Option<String>,
    run_id: Option<String>,
    #[serde(default)]
    all: bool,
}

async fn stop_agent_run(
    headers: HeaderMap,
    raw_body: Result<Json<StopRunBody>, JsonRejection>,
) -> Response {
    let body: StopRunBody = match parse_optional_json_body(&headers, raw_body, "Invalid JSON body")
    {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    if body.all {
        let stopped = AGENT_RUNNER.stop_all_runs();
        return Json(json!({ "ok": true, "runs": stopped })).into_response();
    }
    if let Some(ref rid) = body.run_id
        && !rid.trim().is_empty()
    {
        let stopped = AGENT_RUNNER.stop_run_and_children_by_id(rid.trim());
        let primary = stopped
            .iter()
            .find(|r| r.run_id == rid.trim())
            .or_else(|| stopped.first())
            .cloned();
        return Json(json!({ "ok": true, "run": primary, "runs": stopped })).into_response();
    }
    if let Some(ref sid) = body.session_id
        && !sid.trim().is_empty()
    {
        let stopped = AGENT_RUNNER.stop_run_for_session(sid.trim());
        let primary = stopped.first().cloned();
        return Json(json!({ "ok": true, "run": primary, "runs": stopped })).into_response();
    }
    let stopped = AGENT_RUNNER.stop_active_session_runs();
    let primary = stopped.first().cloned();
    Json(json!({ "ok": true, "run": primary, "runs": stopped })).into_response()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApproveStepBody {
    step_id: String,
    approved: bool,
}

async fn approve_agent_step(Json(body): Json<ApproveStepBody>) -> impl IntoResponse {
    if AGENT_RUNNER.resolve_approval(&body.step_id, body.approved) {
        (StatusCode::OK, Json(json!({ "ok": true })))
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Pending agent approval step not found." })),
        )
    }
}

async fn list_approvals_handler() -> impl IntoResponse {
    let approvals = list_all_pending_approvals();
    Json(json!({
        "count": approvals.len(),
        "approvals": approvals,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResolveUnifiedApprovalBody {
    kind: PendingApprovalKind,
    session_id: Option<String>,
    item_id: String,
    approved: bool,
}

async fn resolve_approval_handler(Json(body): Json<ResolveUnifiedApprovalBody>) -> impl IntoResponse {
    let item_id = body.item_id.trim();
    if item_id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "itemId is required." })),
        );
    }
    let session_id = body
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let ok = match body.kind {
        PendingApprovalKind::AgentStep => {
            AGENT_RUNNER.resolve_approval_for_session(item_id, session_id, body.approved)
        }
        PendingApprovalKind::McpCall => {
            if let Some(sid) = session_id {
                SESSION_MANAGER
                    .get_session(sid)
                    .is_some_and(|s| s.resolve_mcp_approval(item_id, body.approved))
            } else {
                SESSION_MANAGER
                    .list_sessions()
                    .into_iter()
                    .filter_map(|info| SESSION_MANAGER.get_session(&info.id))
                    .any(|s| s.resolve_mcp_approval(item_id, body.approved))
            }
        }
    };
    if ok {
        (StatusCode::OK, Json(json!({ "ok": true })))
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Pending approval item not found." })),
        )
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct McpQuery {
    session_id: Option<String>,
    mcp_session_id: Option<String>,
}

fn accepts_sse(headers: &HeaderMap) -> bool {
    headers.get_all(header::ACCEPT).iter().any(|val| {
        val.to_str().is_ok_and(|accept| {
            accept.split(',').any(|part| {
                part.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("text/event-stream")
            })
        })
    })
}

fn extract_mcp_session_id<'a>(headers: &'a HeaderMap, q: &'a McpQuery) -> Option<&'a str> {
    headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            q.mcp_session_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
}

fn extract_agent_grant_header(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("x-versyxdesk-agent-grant")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

async fn mcp_get_handler(
    headers: HeaderMap,
    Query(q): Query<McpQuery>,
) -> Response {
    mcp_get_handler_inner(headers, q, None).await
}

async fn mcp_agent_header_get_handler(
    headers: HeaderMap,
    Query(q): Query<McpQuery>,
) -> Response {
    let Some(grant) = extract_agent_grant_header(&headers)
        .and_then(|tok| AGENT_RUNNER.verify_harness_mcp_token(tok))
    else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Invalid or expired VersyxDesk agent MCP grant." })),
        )
            .into_response();
    };
    mcp_get_handler_inner(headers, q, Some(&grant)).await
}

async fn mcp_agent_get_handler(
    axum::extract::Path(grant_token): axum::extract::Path<String>,
    headers: HeaderMap,
    Query(q): Query<McpQuery>,
) -> Response {
    let grant_token = zeroize::Zeroizing::new(grant_token);
    let Some(grant) = AGENT_RUNNER.verify_harness_mcp_token(grant_token.as_str()) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Invalid or expired VersyxDesk agent MCP grant." })),
        )
            .into_response();
    };
    mcp_get_handler_inner(headers, q, Some(&grant)).await
}

async fn mcp_get_handler_inner(
    headers: HeaderMap,
    q: McpQuery,
    harness_grant: Option<&HarnessMcpGrantInfo>,
) -> Response {
    let owner_run_id = harness_grant.map(|g| g.run_id.as_str());
    if accepts_sse(&headers) {
        let Some(mcp_sid) = extract_mcp_session_id(&headers, &q) else {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": "Missing Mcp-Session-Id header (or mcpSessionId query parameter) for MCP SSE stream."
                })),
            )
                .into_response();
        };

        let (rx, guard) = match MCP_SSE_REGISTRY.attach_sse_for_owner(mcp_sid, owner_run_id) {
            Ok(pair) => pair,
            Err(SseAttachError::NotFound) => {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({
                        "error": "Unknown or expired Mcp-Session-Id."
                    })),
                )
                    .into_response();
            }
            Err(SseAttachError::CapacityReached) => {
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    Json(json!({
                        "error": format!("Maximum concurrent MCP SSE sessions ({MAX_MCP_SSE_SESSIONS}) reached.")
                    })),
                )
                    .into_response();
            }
        };

        let stream = futures_util::stream::unfold((rx, guard), |(mut rx, guard)| async move {
            let msg = rx.recv().await?;
            let ev = Event::default().event("message").data(msg);
            Some((Ok::<Event, Infallible>(ev), (rx, guard)))
        });

        let mut resp = Sse::new(stream)
            .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)).text("keep-alive"))
            .into_response();
        if let Ok(hv) = HeaderValue::from_str(mcp_sid) {
            resp.headers_mut()
                .insert(header::HeaderName::from_static("mcp-session-id"), hv);
        }
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        resp.headers_mut().insert(
            header::HeaderName::from_static("x-accel-buffering"),
            HeaderValue::from_static("no"),
        );
        return resp;
    }

    let tool_count = crate::mcp::mcp_tool_definitions_for_grant(harness_grant)
        .as_array()
        .map_or(0, Vec::len);
    let prompt_count = crate::mcp::build_mcp_prompts_list_for_grant(harness_grant).len();
    Json(json!({
        "name": "versyxdesk",
        "version": crate::core_version(),
        "transport": "streamable-http",
        "protocolVersion": "2024-11-05",
        "tools": tool_count,
        "prompts": prompt_count,
        "resources": {
            "subscribe": true,
            "static": if harness_grant.is_some() { 0 } else { 2 },
            "templates": 4,
        },
        "activeSseSessions": MCP_SSE_REGISTRY.active_sse_count(),
    }))
    .into_response()
}

async fn mcp_delete_handler(headers: HeaderMap, Query(q): Query<McpQuery>) -> StatusCode {
    if let Some(mcp_sid) = extract_mcp_session_id(&headers, &q) {
        let _ = MCP_SSE_REGISTRY.remove_session_for_owner(mcp_sid, None);
    }
    StatusCode::NO_CONTENT
}

async fn mcp_agent_header_delete_handler(
    headers: HeaderMap,
    Query(q): Query<McpQuery>,
) -> StatusCode {
    let Some(grant) = extract_agent_grant_header(&headers)
        .and_then(|tok| AGENT_RUNNER.verify_harness_mcp_token(tok))
    else {
        return StatusCode::UNAUTHORIZED;
    };
    if let Some(mcp_sid) = extract_mcp_session_id(&headers, &q) {
        let _ = MCP_SSE_REGISTRY.remove_session_for_owner(mcp_sid, Some(grant.run_id.as_str()));
    }
    StatusCode::NO_CONTENT
}

async fn mcp_agent_delete_handler(
    axum::extract::Path(grant_token): axum::extract::Path<String>,
    headers: HeaderMap,
    Query(q): Query<McpQuery>,
) -> StatusCode {
    let grant_token = zeroize::Zeroizing::new(grant_token);
    let Some(grant) = AGENT_RUNNER.verify_harness_mcp_token(grant_token.as_str()) else {
        return StatusCode::UNAUTHORIZED;
    };
    if let Some(mcp_sid) = extract_mcp_session_id(&headers, &q) {
        let _ = MCP_SSE_REGISTRY.remove_session_for_owner(mcp_sid, Some(grant.run_id.as_str()));
    }
    StatusCode::NO_CONTENT
}

async fn mcp_post_handler(
    headers: HeaderMap,
    Query(q): Query<McpQuery>,
    Json(body): Json<Value>,
) -> Response {
    mcp_post_handler_inner(headers, q, body, None, None).await
}

async fn mcp_agent_header_post_handler(
    headers: HeaderMap,
    Query(q): Query<McpQuery>,
    Json(body): Json<Value>,
) -> Response {
    let grant_tok = extract_agent_grant_header(&headers)
        .map(|s| zeroize::Zeroizing::new(s.to_string()));
    let Some(grant) = grant_tok
        .as_deref()
        .and_then(|tok| AGENT_RUNNER.verify_harness_mcp_token(tok.as_str()))
    else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {
                    "code": -32001,
                    "message": "Invalid or expired VersyxDesk agent MCP grant."
                }
            })),
        )
            .into_response();
    };
    mcp_post_handler_inner(
        headers,
        q,
        body,
        Some(&grant),
        grant_tok.as_deref().map(String::as_str),
    )
    .await
}

async fn mcp_agent_post_handler(
    axum::extract::Path(grant_token): axum::extract::Path<String>,
    headers: HeaderMap,
    Query(q): Query<McpQuery>,
    Json(body): Json<Value>,
) -> Response {
    let grant_token = zeroize::Zeroizing::new(grant_token);
    let Some(grant) = AGENT_RUNNER.verify_harness_mcp_token(grant_token.as_str()) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {
                    "code": -32001,
                    "message": "Invalid or expired VersyxDesk agent MCP grant."
                }
            })),
        )
            .into_response();
    };
    mcp_post_handler_inner(headers, q, body, Some(&grant), Some(grant_token.as_str())).await
}

async fn mcp_post_handler_inner(
    headers: HeaderMap,
    q: McpQuery,
    body: Value,
    harness_grant: Option<&HarnessMcpGrantInfo>,
    grant_token: Option<&str>,
) -> Response {
    const MAX_MCP_BATCH_LEN: usize = 32;
    if let Some(arr) = body.as_array()
        && arr.len() > MAX_MCP_BATCH_LEN
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {
                    "code": -32600,
                    "message": format!("JSON-RPC batch exceeds maximum of {MAX_MCP_BATCH_LEN} requests.")
                }
            })),
        )
            .into_response();
    }

    let header_session = headers
        .get("x-versyxdesk-session")
        .and_then(|v| v.to_str().ok());
    let query_session = q.session_id.as_deref();
    let incoming_mcp_sid = extract_mcp_session_id(&headers, &q);

    let is_init_req = |val: &Value| {
        val.get("id").is_some()
            && val.get("method").and_then(|v| v.as_str()) == Some("initialize")
    };
    let has_initialize = if let Some(arr) = body.as_array() {
        arr.iter().any(is_init_req)
    } else {
        is_init_req(&body)
    };

    let owner_run_id = harness_grant.map(|g| g.run_id.as_str());
    let allocated_mcp_sid = if has_initialize {
        MCP_SSE_REGISTRY.ensure_or_create_session_for_owner(incoming_mcp_sid, owner_run_id)
    } else {
        if let Some(sid) = incoming_mcp_sid {
            let _ = MCP_SSE_REGISTRY.touch_session_for_owner(sid, owner_run_id);
        }
        None
    };
    let effective_mcp_sid = allocated_mcp_sid.as_deref().or(incoming_mcp_sid);

    let attach_session_header = |mut resp: axum::response::Response| -> axum::response::Response {
        if let Some(ref sid) = allocated_mcp_sid
            && let Ok(hv) = HeaderValue::from_str(sid)
        {
            resp.headers_mut()
                .insert(header::HeaderName::from_static("mcp-session-id"), hv);
        }
        resp
    };

    if let Some(arr) = body.as_array() {
        let mut responses = Vec::new();
        for item in arr {
            // Re-verify per-run agent grant & Vault Lock state before every item in a batch so a
            // stop/revocation or Vault Lock during an earlier blocking item fails closed immediately.
            let fresh_grant = if let Some(tok) = grant_token {
                match AGENT_RUNNER.verify_harness_mcp_token(tok) {
                    Some(g) => Some(g),
                    None => {
                        if let Some(req_id) = item.get("id").cloned() {
                            responses.push(json!({
                                "jsonrpc": "2.0",
                                "id": req_id,
                                "error": {
                                    "code": -32001,
                                    "message": "Invalid or expired VersyxDesk agent MCP grant."
                                }
                            }));
                        }
                        continue;
                    }
                }
            } else {
                if CONFIG_STORE.is_vault_locked() {
                    if let Some(req_id) = item.get("id").cloned() {
                        responses.push(json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "error": {
                                "code": -32001,
                                "message": "VersyxDesk vault is locked. Unlock in the desktop app to continue."
                            }
                        }));
                    }
                    continue;
                }
                None
            };
            if let Some(resp) = handle_mcp_json_rpc_with_harness_grant(
                item,
                header_session,
                query_session,
                effective_mcp_sid,
                fresh_grant.as_ref().or(harness_grant),
            )
            .await
            {
                responses.push(resp);
            }
        }
        if responses.is_empty() {
            return attach_session_header(StatusCode::NO_CONTENT.into_response());
        }
        return attach_session_header((StatusCode::OK, Json(Value::Array(responses))).into_response());
    }

    match handle_mcp_json_rpc_with_harness_grant(
        &body,
        header_session,
        query_session,
        effective_mcp_sid,
        harness_grant,
    )
    .await
    {
        Some(resp) => attach_session_header((StatusCode::OK, Json(resp)).into_response()),
        None => attach_session_header(StatusCode::NO_CONTENT.into_response()),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WsSessionQuery {
    session_id: String,
}

async fn ws_stream_handler(
    ws: WebSocketUpgrade,
    Query(q): Query<WsSessionQuery>,
) -> impl IntoResponse {
    let Some(session) = SESSION_MANAGER.get_session(&q.session_id) else {
        return (StatusCode::NOT_FOUND, "Session not found").into_response();
    };

    ws.max_message_size(2 * 1024 * 1024)
        .max_frame_size(512 * 1024)
        .protocols(["versyxdesk"])
        .on_upgrade(move |socket| handle_stream_ws(socket, session))
        .into_response()
}

async fn handle_stream_ws(socket: WebSocket, session: std::sync::Arc<DesktopSession>) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (mut out_rx, in_tx, _drop_guard) = session.attach_stream_tunnel();

    let send_task = tokio::spawn(async move {
        while let Some(instr) = out_rx.recv().await {
            if ws_tx.send(Message::Text(instr.into())).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = ws_rx.next().await {
        match msg {
            Message::Text(txt) => {
                if in_tx.send(txt.to_string()).await.is_err() {
                    break;
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    send_task.abort();
}

async fn ws_events_handler(
    ws: WebSocketUpgrade,
    Query(q): Query<WsSessionQuery>,
) -> impl IntoResponse {
    let Some(session) = SESSION_MANAGER.get_session(&q.session_id) else {
        return (StatusCode::NOT_FOUND, "Session not found").into_response();
    };

    ws.max_message_size(2 * 1024 * 1024)
        .max_frame_size(512 * 1024)
        .on_upgrade(move |socket| handle_events_ws(socket, session))
        .into_response()
}

async fn handle_events_ws(
    socket: WebSocket,
    session: std::sync::Arc<DesktopSession>,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let mut rx = session.subscribe_events();

    // Send initial state snapshot
    let initial = [
        SessionStreamEvent::SessionUpdate {
            session: Box::new(session.get_info()),
        },
    ];
    for evt in initial {
        if let Ok(txt) = serde_json::to_string(&evt)
            && ws_tx.send(Message::Text(txt.into())).await.is_err() {
                return;
            }
    }
    for act in session.mcp_activities() {
        let evt = SessionStreamEvent::McpActivity { activity: act };
        if let Ok(txt) = serde_json::to_string(&evt)
            && ws_tx.send(Message::Text(txt.into())).await.is_err() {
                return;
            }
    }
    for run in AGENT_RUNNER.list_active_runs_for_session(&session.id) {
        let evt = SessionStreamEvent::AgentRunUpdate { run };
        if let Ok(txt) = serde_json::to_string(&evt)
            && ws_tx.send(Message::Text(txt.into())).await.is_err()
        {
            return;
        }
    }
    let lease_evt = SessionStreamEvent::AgentLeaseUpdate {
        session_id: session.id.clone(),
        lease: session.coop().snapshot(),
    };
    if let Ok(txt) = serde_json::to_string(&lease_evt)
        && ws_tx.send(Message::Text(txt.into())).await.is_err()
    {
        return;
    }
    let board_evt = SessionStreamEvent::CoopBoardUpdate {
        session_id: session.id.clone(),
        board: session.coop().board_snapshot(),
    };
    if let Ok(txt) = serde_json::to_string(&board_evt)
        && ws_tx.send(Message::Text(txt.into())).await.is_err()
    {
        return;
    }

    let send_task = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(evt) => {
                    if let Ok(txt) = serde_json::to_string(&evt)
                        && ws_tx.send(Message::Text(txt.into())).await.is_err() {
                            break;
                        }
                }
                Err(broadcast::error::RecvError::Closed) => break,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
            }
        }
    });

    while let Some(Ok(msg)) = ws_rx.next().await {
        match msg {
            Message::Text(txt) => {
                if let Ok(val) = serde_json::from_str::<Value>(txt.as_str()) {
                    session.handle_event_client_message(&val);
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    send_task.abort();
}

pub struct ServerHandle {
    pub local_addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl ServerHandle {
    pub fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

pub async fn start_server(
    host: &str,
    port: u16,
    web_dist: Option<PathBuf>,
) -> anyhow::Result<ServerHandle> {
    let bind_addr = format!("{host}:{port}");
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    let local_addr = listener.local_addr()?;
    AGENT_RUNNER.set_server_port(local_addr.port());

    let app = build_router(web_dist.as_deref());
    let (tx, rx) = oneshot::channel::<()>();

    tokio::spawn(async move {
        let server = axum::serve(listener, app).with_graceful_shutdown(async move {
            let _ = rx.await;
        });
        if let Err(err) = server.await {
            tracing::error!("Embedded HTTP server exited: {err}");
        }
    });

    Ok(ServerHandle {
        local_addr,
        shutdown_tx: Some(tx),
    })
}

#[cfg(test)]
mod vault_gate_tests {
    use super::*;

    #[test]
    fn vault_lock_gate_blocks_api_mcp_ws_with_423_and_allows_health() {
        assert!(vault_lock_gate_response("/api/hosts", false).is_none());
        assert!(vault_lock_gate_response("/api/health", true).is_none());

        for path in [
            "/api/config",
            "/api/config/ui",
            "/api/vault/status",
            "/api/backup/export",
            "/api/backup/preview",
            "/api/backup/import",
            "/api/hosts",
            "/api/hosts/reachability",
            "/api/key-deck",
            "/api/hosts/host-1/key-deck",
            "/api/sessions",
            "/api/providers",
            "/api/playbooks",
            "/api/playbooks/fleet",
            "/api/playbooks/builtin-inspect-desktop/fleet-run",
            "/api/approvals",
            "/api/approvals/resolve",
            "/api/watchers",
            "/api/sessions/sess-1/watchers",
            "/api/sessions/sess-1/windows",
            "/api/sessions/sess-1/coop",
            "/api/sessions/sess-1/coop/notes",
            "/api/sessions/sess-1/recording",
            "/api/sessions/sess-1/recording/start",
            "/api/sessions/sess-1/recording/stop",
            "/api/sessions/sess-1/chat",
            "/api/sessions/sess-1/transfers",
            "/api/sessions/sess-1/transfers/1",
            "/api/agent/run",
            "/api/agent/runs",
            "/api/agent/stop",
            "/api/threads",
            "/api/threads/thr-1",
            "/api/threads/thr-1/branch",
            "/mcp",
            "/mcp/agent",
            "/mcp/agent/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "/ws/events",
            "/ws/stream",
        ] {
            let resp = vault_lock_gate_response(path, true)
                .unwrap_or_else(|| panic!("expected 423 Locked for {path}"));
            assert_eq!(resp.status(), StatusCode::LOCKED);
        }
    }
}
