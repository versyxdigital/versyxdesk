use crate::desktop::dvr_export::{
    DvrExportError, export_dvr_replay, is_ffmpeg_available,
};
use crate::desktop::native_proto::PowerActionKind;
use crate::desktop::session_manager::{
    DismissTransferResult, SESSION_MANAGER, SessionRecordingError, SupportChatError,
    TriggerHostUpdateError, TriggerPowerActionError,
};
use crate::desktop::watchers::{
    CreateRegionWatcherInput, REGION_WATCHER_MANAGER, RegionWatcherError, WatcherToggleAction,
};
use crate::types::{
    ActionSequenceStepInput, ActionSource, ControlMode, CoopBoardKind, DesktopAction,
    DvrExportFormat, DvrExportOptions, McpApprovalMode, MonitorPreset, OcrFallbackMode,
    RegionWatcherTrigger, ScreenRegion, SessionRecordingFormat, SessionRecordingOptions,
    UiInspectOptions, UiInspectScope, VisualWaitOptions,
};
use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use tokio::sync::Semaphore;

fn dvr_export_semaphore() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(1)))
}

pub fn router() -> Router<()> {
    Router::new()
        .route("/api/sessions", get(list_sessions).post(create_session))
        .route(
            "/api/sessions/{id}",
            get(get_session).delete(delete_session),
        )
        .route("/api/sessions/{id}/screenshot", get(screenshot))
        .route(
            "/api/sessions/{id}/ui-tree",
            get(ui_tree_get).post(ui_tree_post),
        )
        .route("/api/sessions/{id}/wait-for-change", post(wait_for_change))
        .route("/api/sessions/{id}/action", post(execute_action))
        .route(
            "/api/sessions/{id}/action-sequence",
            post(execute_action_sequence),
        )
        .route("/api/sessions/{id}/control-mode", post(set_control_mode))
        .route(
            "/api/sessions/{id}/mcp-approval-mode",
            post(set_mcp_approval_mode),
        )
        .route(
            "/api/sessions/{id}/mcp-activities",
            get(list_mcp_activities),
        )
        .route(
            "/api/sessions/{id}/mcp-activities/{activityId}/approve",
            post(approve_mcp_activity),
        )
        .route("/api/sessions/{id}/clipboard", post(set_clipboard))
        .route("/api/sessions/{id}/resize", post(resize_session))
        .route("/api/sessions/{id}/monitor", post(select_monitor))
        .route("/api/sessions/{id}/monitor-preset", post(set_monitor_preset))
        .route(
            "/api/sessions/{id}/actions",
            get(list_actions).delete(clear_actions),
        )
        .route(
            "/api/sessions/{id}/timeline",
            get(list_timeline).delete(clear_timeline),
        )
        .route(
            "/api/sessions/{id}/timeline/snapshot",
            post(force_timeline_snapshot),
        )
        .route(
            "/api/sessions/{id}/timeline/export",
            post(export_timeline).layer(DefaultBodyLimit::max(4096)),
        )
        // Human-only Zero-Re-Encode Session Video Recording (MP4 / MKV; strictly excluded from MCP)
        .route("/api/sessions/{id}/recording", get(get_session_recording))
        .route(
            "/api/sessions/{id}/recording/start",
            post(start_session_recording).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/sessions/{id}/recording/stop",
            post(stop_session_recording),
        )
        // Human-only Attended Support Host ↔ Client Chat (strictly excluded from MCP)
        .route(
            "/api/sessions/{id}/chat",
            get(get_session_support_chat)
                .post(post_session_support_chat)
                .layer(DefaultBodyLimit::max(4096)),
        )
        .route("/api/sessions/{id}/files", get(list_files))
        .route("/api/sessions/{id}/files/remote", get(list_remote_files))
        .route(
            "/api/sessions/{id}/files/pull",
            post(pull_remote_file).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/sessions/{id}/files/upload",
            post(upload_file).layer(DefaultBodyLimit::max(36 * 1024 * 1024)),
        )
        .route("/api/sessions/{id}/files/{filename}", get(download_file))
        .route(
            "/api/sessions/{id}/transfers",
            get(list_transfers).delete(clear_finished_transfers),
        )
        .route(
            "/api/sessions/{id}/transfers/{transfer_id}",
            delete(dismiss_transfer),
        )
        .route(
            "/api/sessions/{id}/transfers/{transfer_id}/cancel",
            post(cancel_transfer),
        )
        .route(
            "/api/sessions/{id}/update-host",
            post(trigger_host_update).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/sessions/{id}/power",
            post(trigger_power_action).layer(DefaultBodyLimit::max(1024)),
        )
        // Human-only Visual Region Watchers & Smart Alerts (never exposed on MCP)
        .route("/api/watchers", get(list_all_watchers))
        .route(
            "/api/sessions/{id}/watchers",
            get(list_session_watchers)
                .post(create_session_watcher)
                .layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/api/sessions/{id}/watchers/{watcherId}",
            delete(delete_session_watcher),
        )
        .route(
            "/api/sessions/{id}/watchers/{watcherId}/toggle",
            post(toggle_session_watcher).layer(DefaultBodyLimit::max(4096)),
        )
        // Human-only Multi-Agent Cooperative Window Listing & Shared Board endpoints
        .route("/api/sessions/{id}/windows", get(list_session_windows))
        .route("/api/sessions/{id}/coop", get(get_session_coop))
        .route(
            "/api/sessions/{id}/coop/notes",
            post(post_session_coop_note)
                .delete(clear_session_coop_notes)
                .layer(DefaultBodyLimit::max(4096)),
        )
}

async fn list_sessions() -> impl IntoResponse {
    Json(json!({ "sessions": SESSION_MANAGER.list_sessions() }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateSessionBody {
    host_id: String,
    width: Option<u32>,
    height: Option<u32>,
}

async fn create_session(Json(body): Json<CreateSessionBody>) -> impl IntoResponse {
    match SESSION_MANAGER.create_session(&body.host_id, body.width, body.height) {
        Ok(sess) => (
            StatusCode::CREATED,
            Json(json!({ "session": sess.get_info() })),
        ),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn get_session(Path(id): Path<String>) -> impl IntoResponse {
    match SESSION_MANAGER.get_session(&id) {
        Some(sess) => (StatusCode::OK, Json(json!({ "session": sess.get_info() }))),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        ),
    }
}

async fn delete_session(Path(id): Path<String>) -> impl IntoResponse {
    if SESSION_MANAGER.delete_session(&id) {
        (StatusCode::OK, Json(json!({ "ok": true })))
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TriggerHostUpdateBody {
    target_version: Option<String>,
}

async fn trigger_host_update(
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Result<Json<TriggerHostUpdateBody>, JsonRejection>,
) -> Response {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    let parsed = match super::parse_optional_json_body(
        &headers,
        body,
        "Invalid update-host request body",
    ) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    match sess.trigger_remote_host_update(parsed.target_version) {
        Ok(session) => (
            StatusCode::ACCEPTED,
            Json(json!({ "ok": true, "session": session })),
        )
            .into_response(),
        Err(err) => {
            let status = match err {
                TriggerHostUpdateError::DisabledOnHost => StatusCode::FORBIDDEN,
                TriggerHostUpdateError::AlreadyInProgress => StatusCode::CONFLICT,
                TriggerHostUpdateError::SessionClosed
                | TriggerHostUpdateError::UnsupportedProtocol
                | TriggerHostUpdateError::NotConnected
                | TriggerHostUpdateError::UnsupportedHost
                | TriggerHostUpdateError::InvalidRequest(_)
                | TriggerHostUpdateError::TransportFailed(_) => StatusCode::BAD_REQUEST,
            };
            (status, Json(json!({ "error": err.to_string() }))).into_response()
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScreenshotQuery {
    grid: Option<String>,
    with_grid: Option<String>,
    grid_step: Option<u32>,
    max_width: Option<u32>,
    format: Option<String>,
    region_name: Option<String>,
    x: Option<u32>,
    y: Option<u32>,
    width: Option<u32>,
    height: Option<u32>,
}

fn truthy_flag(v: Option<&str>) -> bool {
    matches!(v, Some("1") | Some("true") | Some("yes"))
}

async fn screenshot(
    Path(id): Path<String>,
    Query(q): Query<ScreenshotQuery>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };

    let with_grid = truthy_flag(q.grid.as_deref()) || truthy_flag(q.with_grid.as_deref());
    let region = match (q.x, q.y, q.width, q.height) {
        (Some(x), Some(y), Some(w), Some(h)) => Some(ScreenRegion {
            x,
            y,
            width: w,
            height: h,
        }),
        (None, None, None, None) => None,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Region query requires all four parameters: x, y, width, and height." })),
            )
                .into_response();
        }
    };

    match sess
        .capture_screenshot(
            with_grid,
            q.max_width,
            region,
            q.region_name.as_deref(),
            q.grid_step,
        )
        .await
    {
        Ok(shot) => {
            if q.format.as_deref() == Some("png") {
                return (
                    StatusCode::OK,
                    [
                        (header::CONTENT_TYPE, "image/png"),
                        (header::CACHE_CONTROL, "no-store"),
                    ],
                    shot.buffer,
                )
                    .into_response();
            }
            let data_url = format!("data:image/png;base64,{}", STANDARD.encode(&shot.buffer));
            (
                StatusCode::OK,
                Json(json!({
                    "dataUrl": data_url,
                    "width": shot.width,
                    "height": shot.height,
                    "imageWidth": shot.image_width,
                    "imageHeight": shot.image_height,
                    "region": shot.region,
                })),
            )
                .into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UiTreeQuery {
    scope: Option<String>,
    max_depth: Option<u8>,
    max_nodes: Option<u16>,
    include_offscreen: Option<String>,
    point_x: Option<i32>,
    point_y: Option<i32>,
    region_name: Option<String>,
    x: Option<u32>,
    y: Option<u32>,
    width: Option<u32>,
    height: Option<u32>,
    ocr_fallback: Option<String>,
    ocr_include_words: Option<String>,
    filter_text: Option<String>,
    roles: Option<String>,
}

async fn ui_tree_get(
    Path(id): Path<String>,
    Query(q): Query<UiTreeQuery>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };

    let scope = match q.scope.as_deref() {
        Some("foreground") | None => UiInspectScope::Foreground,
        Some("desktop") => UiInspectScope::Desktop,
        Some("point") => UiInspectScope::Point,
        Some(other) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid scope \"{other}\"") })),
            )
                .into_response();
        }
    };
    let ocr_fallback = match q.ocr_fallback.as_deref() {
        Some("auto") | None => OcrFallbackMode::Auto,
        Some("always") => OcrFallbackMode::Always,
        Some("off") => OcrFallbackMode::Off,
        Some(other) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid ocrFallback \"{other}\"") })),
            )
                .into_response();
        }
    };
    let region = match (q.x, q.y, q.width, q.height) {
        (Some(x), Some(y), Some(w), Some(h)) => Some(ScreenRegion {
            x,
            y,
            width: w,
            height: h,
        }),
        (None, None, None, None) => None,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Region query requires all four parameters: x, y, width, and height." })),
            )
                .into_response();
        }
    };
    let roles = q.roles.as_deref().map(|csv| {
        csv.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect::<Vec<_>>()
    });
    let opts = UiInspectOptions {
        scope,
        max_depth: q.max_depth,
        max_nodes: q.max_nodes,
        include_offscreen: truthy_flag(q.include_offscreen.as_deref()),
        point_x: q.point_x,
        point_y: q.point_y,
        region,
        region_name: q.region_name,
        ocr_fallback,
        ocr_include_words: truthy_flag(q.ocr_include_words.as_deref()),
        filter_text: q.filter_text.filter(|s| !s.trim().is_empty()),
        roles,
    };

    match sess.inspect_ui(opts).await {
        Ok(res) => (StatusCode::OK, Json(json!(res))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn ui_tree_post(
    Path(id): Path<String>,
    Json(opts): Json<UiInspectOptions>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };

    match sess.inspect_ui(opts).await {
        Ok(res) => (StatusCode::OK, Json(json!(res))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn wait_for_change(
    Path(id): Path<String>,
    Json(opts): Json<VisualWaitOptions>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };

    match sess.wait_for_visual_change(opts).await {
        Ok(res) => {
            let data_url = format!("data:image/png;base64,{}", STANDARD.encode(&res.screenshot.buffer));
            (
                StatusCode::OK,
                Json(json!({
                    "status": res.status,
                    "mode": res.mode,
                    "changed": res.changed,
                    "settled": res.settled,
                    "elapsedMs": res.elapsed_ms,
                    "framesChecked": res.frames_checked,
                    "peakChangePercent": res.peak_change_percent,
                    "lastChangePercent": res.last_change_percent,
                    "changedPixels": res.changed_pixels,
                    "changedBounds": res.changed_bounds,
                    "region": res.region,
                    "desktopWidth": res.desktop_width,
                    "desktopHeight": res.desktop_height,
                    "dataUrl": data_url,
                })),
            )
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ExecuteActionBody {
    Wrapped {
        action: DesktopAction,
        #[serde(default)]
        source: Option<ActionSource>,
    },
    Direct {
        #[serde(flatten)]
        action: DesktopAction,
        #[serde(default)]
        source: Option<ActionSource>,
    },
}

async fn execute_action(
    Path(id): Path<String>,
    body: Result<Json<ExecuteActionBody>, JsonRejection>,
) -> Response {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };

    let parsed = match body {
        Ok(Json(b)) => b,
        Err(JsonRejection::BytesRejection(rej)) => return rej.into_response(),
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid action payload: {e}") })),
            )
                .into_response();
        }
    };

    let (action, requested_source) = match parsed {
        ExecuteActionBody::Wrapped { action, source }
        | ExecuteActionBody::Direct { action, source } => (action, source.unwrap_or(ActionSource::Api)),
    };

    // Never allow untrusted REST callers to claim ActionSource::Human and bypass host guardrails
    let source = match requested_source {
        ActionSource::Human => ActionSource::Api,
        other => other,
    };

    match sess.execute_action(action, source).await {
        Ok(label) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "action": label })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SequenceBody {
    steps: Vec<ActionSequenceStepInput>,
    source: Option<ActionSource>,
    pause_before_submit: Option<bool>,
    settle_ms: Option<u64>,
    checkpoint_with_grid: Option<bool>,
    checkpoint_region: Option<ScreenRegion>,
    checkpoint_region_name: Option<String>,
    checkpoint_max_width: Option<u32>,
}

async fn execute_action_sequence(
    Path(id): Path<String>,
    Json(body): Json<SequenceBody>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };

    let source = match body.source.unwrap_or(ActionSource::Api) {
        ActionSource::Human => ActionSource::Api,
        other => other,
    };
    match sess
        .execute_action_sequence(
            body.steps,
            source,
            body.pause_before_submit.unwrap_or(true),
            body.settle_ms,
            body.checkpoint_with_grid.unwrap_or(true),
            body.checkpoint_region,
            body.checkpoint_region_name.as_deref(),
            body.checkpoint_max_width,
            false,
        )
        .await
    {
        Ok(seq) => {
            let checkpoint_url = seq
                .checkpoint
                .as_ref()
                .map(|c| format!("data:image/png;base64,{}", STANDARD.encode(&c.buffer)));
            (
                StatusCode::OK,
                Json(json!({
                    "ok": seq.ok,
                    "status": seq.status,
                    "pausedBeforeSubmit": seq.paused_before_submit,
                    "completedSteps": seq.completed_steps,
                    "totalSteps": seq.total_steps,
                    "steps": seq.steps,
                    "checkpointDataUrl": checkpoint_url,
                    "checkpointError": seq.checkpoint_error,
                })),
            )
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

#[derive(Debug, Deserialize)]
struct ModeBody<T> {
    mode: T,
}

async fn set_control_mode(
    Path(id): Path<String>,
    Json(body): Json<ModeBody<ControlMode>>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    sess.set_control_mode(body.mode);
    (StatusCode::OK, Json(json!({ "session": sess.get_info() })))
}

async fn set_mcp_approval_mode(
    Path(id): Path<String>,
    Json(body): Json<ModeBody<McpApprovalMode>>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    sess.set_mcp_approval_mode(body.mode);
    (StatusCode::OK, Json(json!({ "session": sess.get_info() })))
}

async fn list_mcp_activities(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    (
        StatusCode::OK,
        Json(json!({ "activities": sess.mcp_activities() })),
    )
}

#[derive(Debug, Deserialize)]
struct ApproveBody {
    approved: bool,
}

async fn approve_mcp_activity(
    Path((id, activity_id)): Path<(String, String)>,
    Json(body): Json<ApproveBody>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    if sess.resolve_mcp_approval(&activity_id, body.approved) {
        (StatusCode::OK, Json(json!({ "ok": true })))
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Pending MCP approval not found." })),
        )
    }
}

#[derive(Debug, Deserialize)]
struct ClipboardBody {
    text: String,
}

async fn set_clipboard(
    Path(id): Path<String>,
    Json(body): Json<ClipboardBody>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    sess.set_clipboard(&body.text);
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "clipboardText": sess.clipboard_text() })),
    )
}

#[derive(Debug, Deserialize)]
struct ResizeBody {
    width: u32,
    height: u32,
}

async fn resize_session(
    Path(id): Path<String>,
    Json(body): Json<ResizeBody>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    let (w, h) = sess.request_resize(body.width, body.height);
    (
        StatusCode::OK,
        Json(json!({ "width": w, "height": h, "session": sess.get_info() })),
    )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SelectMonitorBody {
    monitor_index: u32,
}

async fn select_monitor(
    Path(id): Path<String>,
    Json(body): Json<SelectMonitorBody>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    let switched = sess.select_monitor(body.monitor_index);
    (
        StatusCode::OK,
        Json(json!({ "ok": switched, "session": sess.get_info() })),
    )
}

#[derive(Debug, Deserialize)]
struct PresetBody {
    preset: MonitorPreset,
}

async fn set_monitor_preset(
    Path(id): Path<String>,
    Json(body): Json<PresetBody>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    sess.set_monitor_preset(body.preset);
    (StatusCode::OK, Json(json!({ "session": sess.get_info() })))
}

async fn list_actions(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    (
        StatusCode::OK,
        Json(json!({ "actions": sess.recorded_actions() })),
    )
}

async fn clear_actions(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    sess.clear_recorded_actions();
    (StatusCode::OK, Json(json!({ "ok": true })))
}

async fn list_timeline(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    let ffmpeg_available = tokio::task::spawn_blocking(is_ffmpeg_available)
        .await
        .unwrap_or(false);
    (
        StatusCode::OK,
        Json(json!({
            "frames": sess.timeline_frames(),
            "ffmpegAvailable": ffmpeg_available,
        })),
    )
}

async fn clear_timeline(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    sess.clear_timeline();
    (StatusCode::OK, Json(json!({ "ok": true })))
}

async fn force_timeline_snapshot(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    let frame = sess
        .record_timeline_snapshot(ActionSource::Api, "snapshot", "Manual Snapshot", true)
        .await;
    (StatusCode::OK, Json(json!({ "frame": frame })))
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportTimelineBody {
    format: Option<DvrExportFormat>,
    frame_delay_ms: Option<u32>,
    include_highlights: Option<bool>,
    include_hud: Option<bool>,
    redact_text_inputs: Option<bool>,
    max_width: Option<u32>,
    region: Option<ScreenRegion>,
    region_name: Option<String>,
}

async fn export_timeline(
    Path(id): Path<String>,
    body: Option<Json<ExportTimelineBody>>,
) -> Response {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };

    let req = body.map(|Json(b)| b).unwrap_or_default();
    let resolved_region = match sess.resolve_region(req.region, req.region_name.as_deref()) {
        Ok(r) => r,
        Err(msg) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
        }
    };

    let Ok(permit) = dvr_export_semaphore().clone().try_acquire_owned() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "A DVR replay export is already in progress; try again shortly." })),
        )
            .into_response();
    };

    let defaults = DvrExportOptions::default();
    let options = DvrExportOptions {
        format: req.format.unwrap_or(defaults.format),
        frame_delay_ms: req.frame_delay_ms.unwrap_or(defaults.frame_delay_ms),
        include_highlights: req.include_highlights.unwrap_or(defaults.include_highlights),
        include_hud: req.include_hud.unwrap_or(defaults.include_hud),
        redact_text_inputs: req.redact_text_inputs.unwrap_or(defaults.redact_text_inputs),
        max_width: req.max_width.unwrap_or(defaults.max_width),
        region: resolved_region,
    };

    let snapshot = sess.dvr_export_snapshot();
    // Move `permit` into the blocking task so an HTTP client disconnect never releases the
    // single-flight concurrency cap while rendering or ffmpeg is still running.
    let export_res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        export_dvr_replay(&snapshot, options, None)
    })
    .await
    .map_err(|e| DvrExportError::EncodeFailed(format!("Export worker failed: {e}")))
    .and_then(|r| r);

    match export_res {
        Ok(artifact) => {
            let mut resp = Response::new(axum::body::Body::from(artifact.bytes));
            *resp.status_mut() = StatusCode::OK;
            let headers = resp.headers_mut();
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(artifact.format.content_type()),
            );
            headers.insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-store"),
            );
            if let Ok(cd) = HeaderValue::from_str(&format!(
                "attachment; filename=\"{}\"",
                artifact.suggested_filename
            )) {
                headers.insert(header::CONTENT_DISPOSITION, cd);
            }
            if let Ok(fc) = HeaderValue::from_str(&artifact.frame_count.to_string()) {
                headers.insert("x-dvr-frame-count", fc);
            }
            if let Ok(dims) = HeaderValue::from_str(&format!("{}x{}", artifact.width, artifact.height))
            {
                headers.insert("x-dvr-dimensions", dims);
            }
            resp
        }
        Err(DvrExportError::EmptyTimeline) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": DvrExportError::EmptyTimeline.to_string() })),
        )
            .into_response(),
        Err(DvrExportError::InvalidOptions(msg)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": msg })),
        )
            .into_response(),
        Err(DvrExportError::FfmpegUnavailable(msg)) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": msg })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn list_files(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    let (dir, files) = tokio::task::spawn_blocking(move || {
        let dir = sess.get_transfers_dir().to_string_lossy().to_string();
        let files = sess.list_transferred_files();
        (dir, files)
    })
    .await
    .unwrap_or_default();
    (
        StatusCode::OK,
        Json(json!({
            "directory": dir,
            "files": files,
        })),
    )
}

async fn upload_file(
    Path(id): Path<String>,
    req: axum::extract::Request,
) -> Response {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };

    let content_type = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    if content_type.starts_with("multipart/form-data") {
        let mut mp = match <Multipart as axum::extract::FromRequest<()>>::from_request(req, &()).await
        {
            Ok(m) => m,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("Invalid multipart body: {e}") })),
                )
                    .into_response();
            }
        };
        while let Ok(Some(field)) = mp.next_field().await {
            let is_file_field = field.file_name().is_some() || field.name() == Some("file");
            if !is_file_field {
                continue;
            }
            let fname = field
                .file_name()
                .map(String::from)
                .unwrap_or_else(|| "upload.bin".into());
            let Ok(bytes) = field.bytes().await else {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "Failed reading multipart file bytes" })),
                )
                    .into_response();
            };
            return match sess.save_transferred_file_async(&fname, bytes.to_vec()).await {
                Ok(info) => (StatusCode::CREATED, Json(json!({ "file": info }))).into_response(),
                Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
            };
        }
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "No file field provided in multipart payload" })),
        )
            .into_response();
    }

    if !content_type.starts_with("application/json") {
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Json(json!({
                "error": "Expected Content-Type: application/json or multipart/form-data"
            })),
        )
            .into_response();
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct UploadFileJsonBody {
        filename: Option<String>,
        content_base64: Option<String>,
        content: Option<String>,
    }

    let Json(val) = match <Json<UploadFileJsonBody> as axum::extract::FromRequest<()>>::from_request(
        req,
        &(),
    )
    .await
    {
        Ok(v) => v,
        Err(JsonRejection::BytesRejection(rej)) => return rej.into_response(),
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Expected JSON body { filename, contentBase64 } or multipart form-data" })),
            )
                .into_response();
        }
    };
    let filename = val.filename.as_deref().unwrap_or("upload.bin");
    let data = if let Some(b64) = val.content_base64.as_deref() {
        match STANDARD.decode(b64) {
            Ok(d) => d,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("Invalid contentBase64: {e}") })),
                )
                    .into_response();
            }
        }
    } else if let Some(txt) = val.content.as_deref() {
        txt.as_bytes().to_vec()
    } else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Missing contentBase64 or content field" })),
        )
            .into_response();
    };

    match sess.save_transferred_file_async(filename, data).await {
        Ok(info) => (StatusCode::CREATED, Json(json!({ "file": info }))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn download_file(
    Path((id, filename)): Path<(String, String)>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    let fname_lookup = filename.clone();
    let path_opt = tokio::task::spawn_blocking(move || sess.get_transferred_file_path(&fname_lookup))
        .await
        .ok()
        .flatten();
    let Some(path) = path_opt else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "File not found" })),
        )
            .into_response();
    };
    let safe_disp: String = filename
        .chars()
        .filter(|c| !matches!(c, '"' | '\\' | '\r' | '\n') && (*c as u32) >= 0x20)
        .collect();
    let disp_name = if safe_disp.is_empty() {
        "download.bin".to_string()
    } else {
        safe_disp
    };
    match tokio::fs::metadata(&path).await {
        Ok(meta) if meta.len() > 25 * 1024 * 1024 => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({ "error": "File exceeds maximum transfer size of 25 MB." })),
            )
                .into_response();
        }
        Err(_) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "File not found" })),
            )
                .into_response();
        }
        Ok(_) => {}
    }
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/octet-stream".to_string()),
                (
                    header::CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{disp_name}\""),
                ),
            ],
            bytes,
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Failed reading file: {e}") })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRemoteFileBody {
    filename: String,
}

async fn list_remote_files(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    match sess.list_remote_files().await {
        Ok(resp) => {
            if resp.ok {
                (
                    StatusCode::OK,
                    Json(json!({
                        "ok": true,
                        "transfersDir": resp.transfers_dir,
                        "files": resp.files,
                    })),
                )
            } else {
                (
                    StatusCode::FORBIDDEN,
                    Json(json!({
                        "ok": false,
                        "error": resp.error.unwrap_or_else(|| "Remote file listing rejected by host.".into()),
                    })),
                )
            }
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn pull_remote_file(
    Path(id): Path<String>,
    Json(body): Json<PullRemoteFileBody>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    // Always save into the fixed safe VersyxDesk Downloads directory via REST (never allow
    // untrusted callers to specify arbitrary local filesystem write directories).
    match sess.start_remote_file_pull(&body.filename, None).await {
        Ok(transfer) => (
            StatusCode::ACCEPTED,
            Json(json!({ "ok": true, "transfer": transfer })),
        ),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn list_transfers(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    (
        StatusCode::OK,
        Json(json!({
            "downloadsDir": crate::desktop::session_manager::resolve_default_downloads_dir()
                .to_string_lossy()
                .to_string(),
            "transfers": sess.list_transfers(),
        })),
    )
}

async fn cancel_transfer(Path((id, transfer_id)): Path<(String, u64)>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    if sess.cancel_transfer(transfer_id) {
        (StatusCode::OK, Json(json!({ "ok": true, "transferId": transfer_id })))
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Active transfer not found: {transfer_id}") })),
        )
    }
}

async fn dismiss_transfer(Path((id, transfer_id)): Path<(String, u64)>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    match sess.dismiss_transfer(transfer_id) {
        DismissTransferResult::Dismissed => (
            StatusCode::OK,
            Json(json!({ "ok": true, "transferId": transfer_id })),
        ),
        DismissTransferResult::NotTerminal => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "Cannot dismiss an active or paused transfer; cancel it first."
            })),
        ),
        DismissTransferResult::NotFound => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Transfer not found: {transfer_id}") })),
        ),
    }
}

async fn clear_finished_transfers(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    let cleared = sess.clear_finished_transfers();
    (StatusCode::OK, Json(json!({ "ok": true, "cleared": cleared })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PowerActionBody {
    action: PowerActionKind,
    #[serde(default)]
    confirm: bool,
}

async fn trigger_power_action(
    Path(id): Path<String>,
    Json(body): Json<PowerActionBody>,
) -> impl IntoResponse {
    if !body.confirm {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": "Remote power actions require explicit confirmation (`\"confirm\": true`)."
            })),
        );
    }
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    };
    match sess.trigger_remote_power_action(body.action).await {
        Ok(result) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "result": result })),
        ),
        Err(err) => {
            let status = match err {
                TriggerPowerActionError::DisabledOnHost => StatusCode::FORBIDDEN,
                TriggerPowerActionError::SessionClosed
                | TriggerPowerActionError::NotConnected
                | TriggerPowerActionError::AlreadyInProgress => StatusCode::CONFLICT,
                TriggerPowerActionError::UnsupportedProtocol
                | TriggerPowerActionError::UnsupportedHost
                | TriggerPowerActionError::Rejected(_) => StatusCode::BAD_REQUEST,
                TriggerPowerActionError::Transport(_) => StatusCode::BAD_GATEWAY,
            };
            (status, Json(json!({ "error": err.to_string() })))
        }
    }
}

async fn list_all_watchers() -> impl IntoResponse {
    Json(json!({
        "watchers": REGION_WATCHER_MANAGER.list_all_watchers(),
        "alerts": REGION_WATCHER_MANAGER.list_recent_alerts(),
    }))
}

async fn list_session_watchers(Path(id): Path<String>) -> impl IntoResponse {
    if SESSION_MANAGER.get_session(&id).is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        );
    }
    (
        StatusCode::OK,
        Json(json!({
            "watchers": REGION_WATCHER_MANAGER.list_session_watchers(&id),
        })),
    )
}

fn default_notify_toast() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateRegionWatcherBody {
    name: String,
    #[serde(default)]
    region: Option<ScreenRegion>,
    #[serde(default)]
    region_name: Option<String>,
    trigger: RegionWatcherTrigger,
    #[serde(default)]
    poll_interval_ms: Option<u64>,
    #[serde(default)]
    cooldown_ms: Option<u64>,
    #[serde(default)]
    repeating: bool,
    #[serde(default = "default_notify_toast")]
    notify_toast: bool,
    #[serde(default)]
    trigger_playbook_id: Option<String>,
    #[serde(default)]
    playbook_params: HashMap<String, String>,
}

async fn create_session_watcher(
    Path(id): Path<String>,
    Json(body): Json<CreateRegionWatcherBody>,
) -> impl IntoResponse {
    match REGION_WATCHER_MANAGER.create_watcher(
        &id,
        CreateRegionWatcherInput {
            name: body.name,
            region: body.region,
            region_name: body.region_name,
            trigger: body.trigger,
            poll_interval_ms: body.poll_interval_ms,
            cooldown_ms: body.cooldown_ms,
            repeating: body.repeating,
            notify_toast: body.notify_toast,
            trigger_playbook_id: body.trigger_playbook_id,
            playbook_params: body.playbook_params,
        },
    ) {
        Ok(watcher) => (
            StatusCode::CREATED,
            Json(json!({ "ok": true, "watcher": watcher })),
        ),
        Err(err) => {
            let status = match err {
                RegionWatcherError::Locked(_) => StatusCode::LOCKED,
                RegionWatcherError::NotFound(_) => StatusCode::NOT_FOUND,
                RegionWatcherError::LimitReached(_) => StatusCode::CONFLICT,
                RegionWatcherError::Invalid(_) => StatusCode::BAD_REQUEST,
            };
            (status, Json(json!({ "error": err.to_string() })))
        }
    }
}

async fn delete_session_watcher(
    Path((id, watcher_id)): Path<(String, String)>,
) -> impl IntoResponse {
    if REGION_WATCHER_MANAGER.delete_watcher(&id, &watcher_id) {
        (StatusCode::OK, Json(json!({ "ok": true })))
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Region watcher not found." })),
        )
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToggleWatcherBody {
    #[serde(default)]
    action: Option<String>,
}

async fn toggle_session_watcher(
    Path((id, watcher_id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Result<Json<ToggleWatcherBody>, JsonRejection>,
) -> Response {
    let parsed = match crate::server::parse_optional_json_body(
        &headers,
        body,
        "Invalid watcher toggle body",
    ) {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let action = match parsed
        .action
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None | Some("toggle") => WatcherToggleAction::Toggle,
        Some("pause") => WatcherToggleAction::Pause,
        Some("resume") => WatcherToggleAction::Resume,
        Some("rearm") => WatcherToggleAction::Rearm,
        Some(other) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": format!("Unsupported action \"{other}\" (expected toggle, pause, resume, or rearm).")
                })),
            )
                .into_response();
        }
    };
    match REGION_WATCHER_MANAGER.toggle_watcher(&id, &watcher_id, action) {
        Some(watcher) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "watcher": watcher })),
        )
            .into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Region watcher not found." })),
        )
            .into_response(),
    }
}

async fn list_session_windows(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    let supported = sess.get_info().window_control_supported;
    match sess.list_remote_windows().await {
        Ok(windows) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "windowControlSupported": supported,
                "windows": windows,
            })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::OK,
            Json(json!({
                "ok": false,
                "windowControlSupported": supported,
                "windows": [],
                "error": err,
            })),
        )
            .into_response(),
    }
}

async fn get_session_coop(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    let snap = sess.coop().full_snapshot();
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "inputEpoch": snap.input_epoch,
            "revision": snap.revision,
            "lease": snap.lease,
            "board": snap.board,
        })),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PostCoopNoteBody {
    text: String,
    #[serde(default)]
    author: Option<String>,
}

async fn post_session_coop_note(
    Path(id): Path<String>,
    body: Result<Json<PostCoopNoteBody>, JsonRejection>,
) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    let body = match body {
        Ok(Json(b)) => b,
        Err(JsonRejection::BytesRejection(rej)) => return rej.into_response(),
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid coordination note body: {err}") })),
            )
                .into_response();
        }
    };
    let author = body.author.as_deref().unwrap_or("Operator");
    match sess.coop().post_board_note(
        None,
        author,
        "#38bdf8",
        CoopBoardKind::Operator,
        None,
        &body.text,
    ) {
        Ok(note) => {
            sess.broadcast_coop_board_update();
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "note": note,
                    "board": sess.coop().board_snapshot(),
                })),
            )
                .into_response()
        }
        Err(err) => (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response(),
    }
}

async fn clear_session_coop_notes(Path(id): Path<String>) -> impl IntoResponse {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    sess.coop().clear_board();
    sess.broadcast_coop_board_update();
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "board": sess.coop().board_snapshot(),
        })),
    )
        .into_response()
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartRecordingBody {
    #[serde(default)]
    format: Option<SessionRecordingFormat>,
    #[serde(default)]
    include_audio: Option<bool>,
}

async fn get_session_recording(Path(id): Path<String>) -> Response {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    (
        StatusCode::OK,
        Json(json!({
            "recording": sess.video_recording_status().unwrap_or_default(),
        })),
    )
        .into_response()
}

async fn start_session_recording(
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Result<Json<StartRecordingBody>, JsonRejection>,
) -> Response {
    let parsed = match crate::server::parse_optional_json_body(
        &headers,
        body,
        "Invalid recording options",
    ) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    let opts = SessionRecordingOptions {
        format: parsed.format.unwrap_or_default(),
        include_audio: parsed.include_audio.unwrap_or(true),
    };
    match tokio::task::spawn_blocking(move || sess.start_video_recording(opts, None)).await {
        Ok(Ok(status)) => (StatusCode::OK, Json(json!({ "ok": true, "recording": status })))
            .into_response(),
        Ok(Err(SessionRecordingError::Unsupported(msg))) => {
            (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response()
        }
        Ok(Err(SessionRecordingError::Conflict(msg))) => {
            (StatusCode::CONFLICT, Json(json!({ "error": msg }))).into_response()
        }
        Ok(Err(SessionRecordingError::Failed(msg))) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": msg }))).into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Recording worker failed: {err}") })),
        )
            .into_response(),
    }
}

async fn stop_session_recording(Path(id): Path<String>) -> Response {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    match tokio::task::spawn_blocking(move || sess.stop_video_recording()).await {
        Ok(Ok(status)) => (StatusCode::OK, Json(json!({ "ok": true, "recording": status })))
            .into_response(),
        Ok(Err(SessionRecordingError::Conflict(msg))) => {
            (StatusCode::CONFLICT, Json(json!({ "error": msg }))).into_response()
        }
        Ok(Err(SessionRecordingError::Unsupported(msg))) => {
            (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response()
        }
        Ok(Err(SessionRecordingError::Failed(msg))) => {
            (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": msg }))).into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Recording stop worker failed: {err}") })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SupportChatPostBody {
    text: String,
    #[serde(default)]
    client_msg_id: Option<String>,
}

async fn get_session_support_chat(Path(id): Path<String>) -> Response {
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    let info = sess.get_info();
    let messages = sess.support_chat_messages();
    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "supported": info.support_chat_supported,
            "allowed": info.support_chat_allowed,
            "messages": messages,
        })),
    )
        .into_response()
}

async fn post_session_support_chat(
    Path(id): Path<String>,
    body: Result<Json<SupportChatPostBody>, JsonRejection>,
) -> Response {
    let Json(parsed) = match body {
        Ok(b) => b,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid JSON body: {err}") })),
            )
                .into_response();
        }
    };
    let Some(sess) = SESSION_MANAGER.get_session(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Session not found: {id}") })),
        )
            .into_response();
    };
    match sess.send_support_chat(parsed.text, parsed.client_msg_id) {
        Ok(sent) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "sent": sent })),
        )
            .into_response(),
        Err(SupportChatError::Invalid(msg)) | Err(SupportChatError::Unsupported(msg)) => {
            (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response()
        }
        Err(SupportChatError::Forbidden(msg)) => {
            (StatusCode::FORBIDDEN, Json(json!({ "error": msg }))).into_response()
        }
        Err(SupportChatError::Conflict(msg)) => {
            (StatusCode::CONFLICT, Json(json!({ "error": msg }))).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn export_timeline_returns_429_when_single_flight_permit_is_held() {
        let sess = SESSION_MANAGER
            .create_session("sandbox-win11", Some(320), Some(180))
            .expect("create sandbox session for 429 test");

        let held = dvr_export_semaphore()
            .clone()
            .acquire_owned()
            .await
            .expect("acquire export semaphore");

        let resp = export_timeline(Path(sess.id.clone()), None).await;
        assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);

        drop(held);
        SESSION_MANAGER.delete_session(&sess.id);
    }
}
